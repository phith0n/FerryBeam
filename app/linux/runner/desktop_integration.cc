#include "desktop_integration.h"

#include <libayatana-appindicator/app-indicator.h>

#include "autostart.h"
#include "notifications.h"
#include "received_files.h"

namespace {

constexpr char kTrayHostName[] = "org.kde.StatusNotifierWatcher";

const gchar* string_arg(FlValue* args, const gchar* key) {
  if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_MAP) {
    return nullptr;
  }
  FlValue* value = fl_value_lookup_string(args, key);
  if (value == nullptr || fl_value_get_type(value) != FL_VALUE_TYPE_STRING) {
    return nullptr;
  }
  return fl_value_get_string(value);
}

void respond(FlMethodCall* method_call, FlValue* result) {
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond_success(method_call, result, &error)) {
    g_warning("Failed to send a response: %s", error->message);
  }
}

void respond_bool(FlMethodCall* method_call, gboolean value) {
  g_autoptr(FlValue) result = fl_value_new_bool(value);
  respond(method_call, result);
}

void respond_error(FlMethodCall* method_call, const gchar* code,
                   const gchar* message) {
  g_autoptr(GError) error = nullptr;
  if (!fl_method_call_respond_error(method_call, code, message, nullptr,
                                    &error)) {
    g_warning("Failed to send a response: %s", error->message);
  }
}

GAppLaunchContext* launch_context() {
  return G_APP_LAUNCH_CONTEXT(
      gdk_display_get_app_launch_context(gdk_display_get_default()));
}

// "Show in folder", waiting for the file manager or the folder's handler.
struct Reveal {
  FlMethodCall* method_call;
  gchar* path;
};

void reveal_free(Reveal* reveal) {
  g_object_unref(reveal->method_call);
  g_free(reveal->path);
  g_free(reveal);
}

void open_folder_done_cb(GObject*, GAsyncResult* result, gpointer data) {
  Reveal* reveal = static_cast<Reveal*>(data);
  g_autoptr(GError) error = nullptr;
  gboolean opened = g_app_info_launch_default_for_uri_finish(result, &error);
  if (!opened) g_warning("Could not open the folder: %s", error->message);
  respond_bool(reveal->method_call, opened);
  reveal_free(reveal);
}

// The fallback when no file manager answers ShowItems: the folder opens
// with its default handler, without the file selected.
void open_folder(Reveal* reveal) {
  g_autofree gchar* folder = g_path_get_dirname(reveal->path);
  g_autofree gchar* uri = g_filename_to_uri(folder, nullptr, nullptr);
  if (uri == nullptr) {
    respond_bool(reveal->method_call, FALSE);
    reveal_free(reveal);
    return;
  }
  g_autoptr(GAppLaunchContext) context = launch_context();
  g_app_info_launch_default_for_uri_async(uri, context, nullptr,
                                          open_folder_done_cb, reveal);
}

void show_items_done_cb(GObject* source, GAsyncResult* result,
                        gpointer data) {
  Reveal* reveal = static_cast<Reveal*>(data);
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) reply = g_dbus_connection_call_finish(
      G_DBUS_CONNECTION(source), result, &error);
  if (reply != nullptr) {
    respond_bool(reveal->method_call, TRUE);
    reveal_free(reveal);
    return;
  }
  open_folder(reveal);
}

void launch_uri_done_cb(GObject*, GAsyncResult* result, gpointer) {
  g_autoptr(GError) error = nullptr;
  if (!g_app_info_launch_default_for_uri_finish(result, &error)) {
    g_warning("Could not open a link: %s", error->message);
  }
}

}  // namespace

struct _FbDesktopIntegration {
  GObject parent_instance;

  // Weak: cleared when the window is destroyed.
  GtkWindow* window;
  FlMethodChannel* channel;
  GDBusConnection* bus;

  guint tray_host_watch;
  gboolean tray_host;
  AppIndicator* indicator;
  GtkWidget* menu;
  GtkWidget* show_item;
  GtkWidget* quit_item;

  // Set by quit: the close button no longer hides the window.
  gboolean quitting;

  FbNotifications* notifications;
  ReceivedFiles* files;
};

G_DEFINE_TYPE(FbDesktopIntegration, fb_desktop_integration, G_TYPE_OBJECT)

gchar* fb_app_icon_path() {
  g_autofree gchar* executable = g_file_read_link("/proc/self/exe", nullptr);
  g_autofree gchar* folder =
      executable != nullptr ? g_path_get_dirname(executable) : g_strdup(".");
  return g_build_filename(folder, "data", "icons", APPLICATION_ID ".png",
                          nullptr);
}

gboolean fb_desktop_integration_has_tray_host(FbDesktopIntegration* self) {
  return self->tray_host;
}

// Asks GTK to give [widget] and everything inside it a size again.
static void queue_resize_cb(GtkWidget* widget, gpointer) {
  gtk_widget_queue_resize(widget);
  if (GTK_IS_CONTAINER(widget)) {
    gtk_container_forall(GTK_CONTAINER(widget), queue_resize_cb, nullptr);
  }
}

void fb_desktop_integration_show_window(FbDesktopIntegration* self,
                                        const gchar* activation_token) {
  if (self->window == nullptr) return;
  // Before presenting: on Wayland the compositor only lets a window come
  // forward with a token from what the user just clicked.
  if (activation_token != nullptr && activation_token[0] != '\0') {
    gtk_window_set_startup_id(self->window, activation_token);
  }
  const gboolean was_hidden = !gtk_widget_get_visible(GTK_WIDGET(self->window));
  gtk_widget_show(GTK_WIDGET(self->window));
  if (was_hidden) {
    // On Wayland a hidden window has no surface, and showing it makes a new
    // one. Flutter draws on a subsurface of the window's surface and looks
    // for a new one when its widget is mapped or given a size; but GTK maps
    // the widget before it makes the window's new surface, and a window that
    // comes back at the size it had is not given a size again. It would stay
    // empty until the user resized it. The new surface exists by the time
    // the queued sizes are handed out.
    queue_resize_cb(GTK_WIDGET(self->window), nullptr);
  }
  gtk_window_present(self->window);
}

static gboolean quit_idle_cb(gpointer data) {
  FbDesktopIntegration* self = FB_DESKTOP_INTEGRATION(data);
  // The application ends with its last window. Destroying the window from
  // an idle callback, not from inside a method-channel callback, so the
  // engine is not torn down under the caller.
  if (self->window != nullptr) {
    gtk_widget_destroy(GTK_WIDGET(self->window));
  }
  return G_SOURCE_REMOVE;
}

static void quit(FbDesktopIntegration* self) {
  self->quitting = TRUE;
  g_idle_add_full(G_PRIORITY_DEFAULT, quit_idle_cb, g_object_ref(self),
                  g_object_unref);
}

static void show_item_activate_cb(GtkMenuItem*, gpointer data) {
  fb_desktop_integration_show_window(FB_DESKTOP_INTEGRATION(data), nullptr);
}

static void quit_item_activate_cb(GtkMenuItem*, gpointer data) {
  quit(FB_DESKTOP_INTEGRATION(data));
}

static void tray_host_appeared_cb(GDBusConnection*, const gchar*,
                                  const gchar*, gpointer data) {
  FB_DESKTOP_INTEGRATION(data)->tray_host = TRUE;
}

static void tray_host_vanished_cb(GDBusConnection*, const gchar*,
                                  gpointer data) {
  FB_DESKTOP_INTEGRATION(data)->tray_host = FALSE;
}

static gboolean window_delete_event_cb(GtkWidget* window, GdkEvent*,
                                       gpointer data) {
  FbDesktopIntegration* self = FB_DESKTOP_INTEGRATION(data);
  // Without a tray host (GNOME without the AppIndicator extension, for
  // example) a hidden window could not be brought back, and the UI has no
  // "Quit" of its own: the close button then quits like any window's.
  if (self->quitting || !self->tray_host) return FALSE;
  // Stay resident: the close button hides the window, the tray menu's Quit
  // ends the process.
  gtk_widget_hide(window);
  fl_method_channel_invoke_method(self->channel, "windowHidden", nullptr,
                                  nullptr, nullptr, nullptr);
  return TRUE;
}

static void notification_activated_cb(const gchar* target,
                                      const gchar* activation_token,
                                      gpointer data) {
  FbDesktopIntegration* self = FB_DESKTOP_INTEGRATION(data);
  fb_desktop_integration_show_window(self, activation_token);
  if (target == nullptr) return;
  // The notification was about a conversation: Dart opens it (if it is one
  // it knows).
  g_autoptr(FlValue) args = fl_value_new_map();
  fl_value_set_string_take(args, "target", fl_value_new_string(target));
  fl_method_channel_invoke_method(self->channel, "notificationTapped", args,
                                  nullptr, nullptr, nullptr);
}

static void add_tray_icon(FbDesktopIntegration* self) {
  g_autofree gchar* icon = fb_app_icon_path();
  g_autofree gchar* icons = g_path_get_dirname(icon);
  // The icon is looked up by name in the bundle's own folder: nothing from
  // the icon theme, nothing installed.
  self->indicator = app_indicator_new_with_path(
      APPLICATION_ID, APPLICATION_ID, APP_INDICATOR_CATEGORY_COMMUNICATIONS,
      icons);
  app_indicator_set_title(self->indicator, FB_APP_NAME);

  // Our own reference: the indicator lets go of the menu (and destroys it)
  // when it is disposed.
  self->menu = GTK_WIDGET(g_object_ref_sink(gtk_menu_new()));
  self->show_item = gtk_menu_item_new_with_label("Open FerryBeam");
  self->quit_item = gtk_menu_item_new_with_label("Quit");
  g_signal_connect(self->show_item, "activate",
                   G_CALLBACK(show_item_activate_cb), self);
  g_signal_connect(self->quit_item, "activate",
                   G_CALLBACK(quit_item_activate_cb), self);
  gtk_menu_shell_append(GTK_MENU_SHELL(self->menu), self->show_item);
  gtk_menu_shell_append(GTK_MENU_SHELL(self->menu),
                        gtk_separator_menu_item_new());
  gtk_menu_shell_append(GTK_MENU_SHELL(self->menu), self->quit_item);
  gtk_widget_show_all(self->menu);
  app_indicator_set_menu(self->indicator, GTK_MENU(self->menu));
  // A middle click on the icon opens the window (hosts open the menu on
  // the other clicks).
  app_indicator_set_secondary_activate_target(self->indicator,
                                              self->show_item);
  app_indicator_set_status(self->indicator, APP_INDICATOR_STATUS_ACTIVE);
}

static void configure_tray(FbDesktopIntegration* self, FlValue* args) {
  const gchar* show = string_arg(args, "show");
  const gchar* quit_label = string_arg(args, "quit");
  const gchar* tooltip = string_arg(args, "tooltip");
  if (show != nullptr) {
    gtk_menu_item_set_label(GTK_MENU_ITEM(self->show_item), show);
  }
  if (quit_label != nullptr) {
    gtk_menu_item_set_label(GTK_MENU_ITEM(self->quit_item), quit_label);
  }
  if (tooltip != nullptr) app_indicator_set_title(self->indicator, tooltip);
}

static void reveal(FbDesktopIntegration* self, FlMethodCall* method_call,
                   const gchar* path) {
  if (path == nullptr || !g_path_is_absolute(path) ||
      !g_file_test(path, G_FILE_TEST_IS_REGULAR)) {
    respond_bool(method_call, FALSE);
    return;
  }
  Reveal* job = g_new0(Reveal, 1);
  job->method_call = FL_METHOD_CALL(g_object_ref(method_call));
  job->path = g_strdup(path);
  g_autofree gchar* uri = g_filename_to_uri(path, nullptr, nullptr);
  if (self->bus == nullptr || uri == nullptr) {
    open_folder(job);
    return;
  }
  const gchar* uris[] = {uri, nullptr};
  // The file manager opens the folder with the file selected (Nautilus,
  // Dolphin, Nemo, Caja, Thunar and others implement this interface).
  g_dbus_connection_call(
      self->bus, "org.freedesktop.FileManager1",
      "/org/freedesktop/FileManager1", "org.freedesktop.FileManager1",
      "ShowItems", g_variant_new("(^ass)", uris, ""), nullptr,
      G_DBUS_CALL_FLAGS_NONE, -1, nullptr, show_items_done_cb, job);
}

// openUrl (https only) and openLink (also http): the default browser.
// Anything else (file:, javascript:, other apps' schemes) is refused.
static void open_url(FlMethodCall* method_call, const gchar* url,
                     gboolean allow_http) {
  const gchar* scheme =
      url != nullptr && g_uri_is_valid(url, G_URI_FLAGS_NONE, nullptr)
          ? g_uri_peek_scheme(url)
          : nullptr;
  if (g_strcmp0(scheme, "https") != 0 &&
      !(allow_http && g_strcmp0(scheme, "http") == 0)) {
    respond_error(method_call, "refused", "not a web address");
    return;
  }
  g_autoptr(GAppLaunchContext) context = launch_context();
  g_app_info_launch_default_for_uri_async(url, context, nullptr,
                                          launch_uri_done_cb, nullptr);
  respond(method_call, nullptr);
}

static void method_call_cb(FlMethodChannel*, FlMethodCall* method_call,
                           gpointer data) {
  FbDesktopIntegration* self = FB_DESKTOP_INTEGRATION(data);
  if (received_files_handle_method_call(self->files, method_call)) return;

  const gchar* method = fl_method_call_get_name(method_call);
  FlValue* args = fl_method_call_get_args(method_call);
  if (g_strcmp0(method, "getAutostart") == 0) {
    respond_bool(method_call, autostart::IsEnabled(APPLICATION_ID));
  } else if (g_strcmp0(method, "setAutostart") == 0) {
    if (args == nullptr || fl_value_get_type(args) != FL_VALUE_TYPE_BOOL) {
      respond_error(method_call, "bad_args", "setAutostart expects a bool");
      return;
    }
    g_autofree gchar* executable =
        g_file_read_link("/proc/self/exe", nullptr);
    g_autoptr(GError) error = nullptr;
    if (executable != nullptr &&
        autostart::SetEnabled(APPLICATION_ID, FB_APP_NAME, executable,
                              fl_value_get_bool(args), &error)) {
      respond(method_call, nullptr);
    } else {
      respond_error(method_call, "autostart",
                    error != nullptr ? error->message
                                     : "cannot find this program's path");
    }
  } else if (g_strcmp0(method, "configureTray") == 0) {
    configure_tray(self, args);
    respond(method_call, nullptr);
  } else if (g_strcmp0(method, "notify") == 0) {
    // The id is an int (AppNotification.id). Without one the notification
    // is still shown, as a new one.
    FlValue* id = args != nullptr &&
                          fl_value_get_type(args) == FL_VALUE_TYPE_MAP
                      ? fl_value_lookup_string(args, "id")
                      : nullptr;
    gboolean has_id =
        id != nullptr && fl_value_get_type(id) == FL_VALUE_TYPE_INT;
    fb_notifications_show(
        self->notifications, has_id, has_id ? fl_value_get_int(id) : 0,
        string_arg(args, "title"),
        string_arg(args, "body"), string_arg(args, "target"),
        gtk_menu_item_get_label(GTK_MENU_ITEM(self->show_item)));
    respond(method_call, nullptr);
  } else if (g_strcmp0(method, "showWindow") == 0) {
    fb_desktop_integration_show_window(self, nullptr);
    respond(method_call, nullptr);
  } else if (g_strcmp0(method, "quit") == 0) {
    respond(method_call, nullptr);
    quit(self);
  } else if (g_strcmp0(method, "reveal") == 0) {
    reveal(self, method_call, string_arg(args, "path"));
  } else if (g_strcmp0(method, "openUrl") == 0) {
    open_url(method_call, string_arg(args, "url"), FALSE);
  } else if (g_strcmp0(method, "openLink") == 0) {
    open_url(method_call, string_arg(args, "url"), TRUE);
  } else {
    g_autoptr(GError) error = nullptr;
    if (!fl_method_call_respond_not_implemented(method_call, &error)) {
      g_warning("Failed to send a response: %s", error->message);
    }
  }
}

static void fb_desktop_integration_dispose(GObject* object) {
  FbDesktopIntegration* self = FB_DESKTOP_INTEGRATION(object);
  if (self->channel != nullptr) {
    fl_method_channel_set_method_call_handler(self->channel, nullptr, nullptr,
                                              nullptr);
  }
  g_clear_object(&self->channel);
  if (self->tray_host_watch != 0) {
    g_bus_unwatch_name(self->tray_host_watch);
    self->tray_host_watch = 0;
  }
  // The tray icon goes away with the indicator.
  g_clear_object(&self->indicator);
  if (self->menu != nullptr) {
    gtk_widget_destroy(self->menu);
    g_clear_object(&self->menu);
  }
  g_clear_object(&self->notifications);
  g_clear_pointer(&self->files, received_files_free);
  if (self->window != nullptr) {
    g_signal_handlers_disconnect_by_data(self->window, self);
    g_object_remove_weak_pointer(G_OBJECT(self->window),
                                 reinterpret_cast<gpointer*>(&self->window));
    self->window = nullptr;
  }
  g_clear_object(&self->bus);
  G_OBJECT_CLASS(fb_desktop_integration_parent_class)->dispose(object);
}

static void fb_desktop_integration_class_init(
    FbDesktopIntegrationClass* klass) {
  G_OBJECT_CLASS(klass)->dispose = fb_desktop_integration_dispose;
}

static void fb_desktop_integration_init(FbDesktopIntegration* self) {}

FbDesktopIntegration* fb_desktop_integration_new(GtkWindow* window,
                                                 FlBinaryMessenger* messenger,
                                                 GDBusConnection* bus) {
  FbDesktopIntegration* self = FB_DESKTOP_INTEGRATION(
      g_object_new(fb_desktop_integration_get_type(), nullptr));
  self->window = window;
  g_object_add_weak_pointer(G_OBJECT(window),
                            reinterpret_cast<gpointer*>(&self->window));
  g_signal_connect(window, "delete-event", G_CALLBACK(window_delete_event_cb),
                   self);
  if (bus != nullptr) self->bus = G_DBUS_CONNECTION(g_object_ref(bus));

  g_autoptr(FlStandardMethodCodec) codec = fl_standard_method_codec_new();
  self->channel = fl_method_channel_new(messenger, "app.ferrybeam/desktop",
                                        FL_METHOD_CODEC(codec));
  fl_method_channel_set_method_call_handler(self->channel, method_call_cb,
                                            self, nullptr);

  self->files = received_files_new(window);
  g_autofree gchar* icon = fb_app_icon_path();
  self->notifications =
      fb_notifications_new(bus, FB_APP_NAME, APPLICATION_ID, icon,
                           notification_activated_cb, self);
  if (bus != nullptr) {
    self->tray_host_watch = g_bus_watch_name_on_connection(
        bus, kTrayHostName, G_BUS_NAME_WATCHER_FLAGS_NONE,
        tray_host_appeared_cb, tray_host_vanished_cb, self, nullptr);
  }
  add_tray_icon(self);
  return self;
}
