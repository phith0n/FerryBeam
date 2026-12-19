#include "notifications.h"

#include <string.h>

namespace {

constexpr char kService[] = "org.freedesktop.Notifications";
constexpr char kPath[] = "/org/freedesktop/Notifications";
constexpr char kInterface[] = "org.freedesktop.Notifications";
constexpr glong kMaxTitle = 200;
constexpr glong kMaxBody = 1000;
// `with:` and a 64-character device id fit with room to spare.
constexpr gsize kMaxTarget = 80;
// Notifications the server may still report on; older ones are forgotten.
constexpr guint kMaxRemembered = 64;

// A notification on screen: our id (a conversation), the server's id, and
// what a click on it opens.
struct Shown {
  gboolean has_id;
  gint64 id;
  guint32 server_id;
  gchar* target;
  gchar* activation_token;
};

void shown_free(gpointer data) {
  Shown* shown = static_cast<Shown*>(data);
  g_free(shown->target);
  g_free(shown->activation_token);
  g_free(shown);
}

// A notification on its way to the server.
struct Outgoing {
  // Not a reference: the calls that carry an Outgoing are cancelled when
  // [self] is disposed.
  FbNotifications* self;
  gboolean has_id;
  gint64 id;
  gchar* title;
  gchar* body;
  gchar* target;
  gchar* action_label;
};

void outgoing_free(gpointer data) {
  Outgoing* outgoing = static_cast<Outgoing*>(data);
  if (outgoing == nullptr) return;
  g_free(outgoing->title);
  g_free(outgoing->body);
  g_free(outgoing->target);
  g_free(outgoing->action_label);
  g_free(outgoing);
}

}  // namespace

struct _FbNotifications {
  GObject parent_instance;

  GDBusConnection* bus;
  gchar* app_name;
  gchar* app_id;
  gchar* icon_path;
  FbNotificationActivated activated;
  gpointer user_data;

  // Cancelled on dispose; every asynchronous call uses it, so no callback
  // touches a disposed object.
  GCancellable* cancellable;
  guint signal_subscription;

  // The server's capabilities are asked once, before the first notification;
  // notifications wait in `waiting` until the answer is in.
  gboolean asked;
  gboolean known;
  gboolean body_markup;
  GPtrArray* waiting;

  // Shown*, oldest first.
  GPtrArray* shown;
  gboolean logged_no_server;
};

G_DEFINE_TYPE(FbNotifications, fb_notifications, G_TYPE_OBJECT)

static Shown* find_by_server_id(FbNotifications* self, guint32 server_id) {
  for (guint i = 0; i < self->shown->len; i++) {
    Shown* shown = static_cast<Shown*>(g_ptr_array_index(self->shown, i));
    if (shown->server_id == server_id) return shown;
  }
  return nullptr;
}

// Null for a notification without an id: it never replaces another.
static Shown* find_by_id(FbNotifications* self, const Outgoing* outgoing) {
  if (!outgoing->has_id) return nullptr;
  for (guint i = 0; i < self->shown->len; i++) {
    Shown* shown = static_cast<Shown*>(g_ptr_array_index(self->shown, i));
    if (shown->has_id && shown->id == outgoing->id) return shown;
  }
  return nullptr;
}

static void log_no_server(FbNotifications* self, const GError* error) {
  if (self->logged_no_server) return;
  self->logged_no_server = TRUE;
  g_message("No notifications: %s", error != nullptr ? error->message
                                                     : "no session bus");
}

static void notify_done(GObject* source, GAsyncResult* result,
                        gpointer user_data) {
  Outgoing* outgoing = static_cast<Outgoing*>(user_data);
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) reply = g_dbus_connection_call_finish(
      G_DBUS_CONNECTION(source), result, &error);
  if (g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED)) {
    outgoing_free(outgoing);
    return;
  }
  FbNotifications* self = outgoing->self;
  if (reply == nullptr) {
    log_no_server(self, error);
    outgoing_free(outgoing);
    return;
  }
  guint32 server_id = 0;
  g_variant_get(reply, "(u)", &server_id);

  Shown* shown = find_by_id(self, outgoing);
  if (shown == nullptr) {
    shown = g_new0(Shown, 1);
    shown->has_id = outgoing->has_id;
    shown->id = outgoing->id;
    g_ptr_array_add(self->shown, shown);
    if (self->shown->len > kMaxRemembered) {
      g_ptr_array_remove_index(self->shown, 0);
    }
  }
  shown->server_id = server_id;
  g_free(shown->target);
  shown->target = g_strdup(outgoing->target);
  g_clear_pointer(&shown->activation_token, g_free);
  outgoing_free(outgoing);
}

// Hands [outgoing] to the server; takes ownership.
static void send(FbNotifications* self, Outgoing* outgoing) {
  Shown* previous = find_by_id(self, outgoing);
  // Body text may contain <, & and the like; a server that reads markup
  // gets it escaped, so it shows as written.
  g_autofree gchar* body = self->body_markup
                               ? g_markup_escape_text(outgoing->body, -1)
                               : g_strdup(outgoing->body);

  GVariantBuilder actions;
  g_variant_builder_init(&actions, G_VARIANT_TYPE("as"));
  g_variant_builder_add(&actions, "s", "default");
  g_variant_builder_add(&actions, "s", outgoing->action_label);
  GVariantBuilder hints;
  g_variant_builder_init(&hints, G_VARIANT_TYPE("a{sv}"));
  g_variant_builder_add(&hints, "{sv}", "desktop-entry",
                        g_variant_new_string(self->app_id));
  g_variant_builder_add(&hints, "{sv}", "urgency", g_variant_new_byte(1));

  g_dbus_connection_call(
      self->bus, kService, kPath, kInterface, "Notify",
      g_variant_new("(susssasa{sv}i)", self->app_name,
                    previous != nullptr ? previous->server_id : 0,
                    self->icon_path, outgoing->title, body, &actions, &hints,
                    -1),
      G_VARIANT_TYPE("(u)"), G_DBUS_CALL_FLAGS_NONE, -1, self->cancellable,
      notify_done, outgoing);
}

static void capabilities_done(GObject* source, GAsyncResult* result,
                              gpointer user_data) {
  g_autoptr(GError) error = nullptr;
  g_autoptr(GVariant) reply = g_dbus_connection_call_finish(
      G_DBUS_CONNECTION(source), result, &error);
  if (g_error_matches(error, G_IO_ERROR, G_IO_ERROR_CANCELLED)) return;
  FbNotifications* self = FB_NOTIFICATIONS(user_data);
  if (reply == nullptr) {
    // No server (yet): drop what waited and ask again next time.
    log_no_server(self, error);
    self->asked = FALSE;
    g_ptr_array_set_size(self->waiting, 0);
    return;
  }
  self->known = TRUE;
  g_autofree const gchar** capabilities = nullptr;
  g_variant_get(reply, "(^a&s)", &capabilities);
  for (const gchar** c = capabilities; c != nullptr && *c != nullptr; c++) {
    if (g_strcmp0(*c, "body-markup") == 0) self->body_markup = TRUE;
  }
  for (guint i = 0; i < self->waiting->len; i++) {
    send(self, static_cast<Outgoing*>(g_ptr_array_index(self->waiting, i)));
    // send() owns it now.
    g_ptr_array_index(self->waiting, i) = nullptr;
  }
  g_ptr_array_set_size(self->waiting, 0);
}

static void signal_cb(GDBusConnection* connection,
                      const gchar* sender_name,
                      const gchar* object_path,
                      const gchar* interface_name,
                      const gchar* signal_name,
                      GVariant* parameters,
                      gpointer user_data) {
  FbNotifications* self = FB_NOTIFICATIONS(user_data);
  if (g_strcmp0(signal_name, "ActivationToken") == 0 &&
      g_variant_is_of_type(parameters, G_VARIANT_TYPE("(us)"))) {
    guint32 server_id = 0;
    const gchar* token = nullptr;
    g_variant_get(parameters, "(u&s)", &server_id, &token);
    Shown* shown = find_by_server_id(self, server_id);
    if (shown != nullptr) {
      g_free(shown->activation_token);
      shown->activation_token = g_strdup(token);
    }
  } else if (g_strcmp0(signal_name, "ActionInvoked") == 0 &&
             g_variant_is_of_type(parameters, G_VARIANT_TYPE("(us)"))) {
    guint32 server_id = 0;
    const gchar* action = nullptr;
    g_variant_get(parameters, "(u&s)", &server_id, &action);
    Shown* shown = find_by_server_id(self, server_id);
    if (shown == nullptr || g_strcmp0(action, "default") != 0) return;
    // Copied: the callback may show another notification, which can move
    // or free `shown`.
    g_autofree gchar* target = g_strdup(shown->target);
    g_autofree gchar* token = g_strdup(shown->activation_token);
    self->activated(target, token, self->user_data);
  } else if (g_strcmp0(signal_name, "NotificationClosed") == 0 &&
             g_variant_is_of_type(parameters, G_VARIANT_TYPE("(uu)"))) {
    guint32 server_id = 0;
    guint32 reason = 0;
    g_variant_get(parameters, "(uu)", &server_id, &reason);
    Shown* shown = find_by_server_id(self, server_id);
    if (shown != nullptr) g_ptr_array_remove(self->shown, shown);
  }
}

static void fb_notifications_dispose(GObject* object) {
  FbNotifications* self = FB_NOTIFICATIONS(object);
  if (self->cancellable != nullptr) g_cancellable_cancel(self->cancellable);
  g_clear_object(&self->cancellable);
  if (self->bus != nullptr && self->signal_subscription != 0) {
    g_dbus_connection_signal_unsubscribe(self->bus, self->signal_subscription);
    self->signal_subscription = 0;
  }
  g_clear_object(&self->bus);
  g_clear_pointer(&self->waiting, g_ptr_array_unref);
  g_clear_pointer(&self->shown, g_ptr_array_unref);
  g_clear_pointer(&self->app_name, g_free);
  g_clear_pointer(&self->app_id, g_free);
  g_clear_pointer(&self->icon_path, g_free);
  G_OBJECT_CLASS(fb_notifications_parent_class)->dispose(object);
}

static void fb_notifications_class_init(FbNotificationsClass* klass) {
  G_OBJECT_CLASS(klass)->dispose = fb_notifications_dispose;
}

static void fb_notifications_init(FbNotifications* self) {
  self->cancellable = g_cancellable_new();
  self->waiting = g_ptr_array_new_with_free_func(outgoing_free);
  self->shown = g_ptr_array_new_with_free_func(shown_free);
}

FbNotifications* fb_notifications_new(GDBusConnection* bus,
                                      const gchar* app_name,
                                      const gchar* app_id,
                                      const gchar* icon_path,
                                      FbNotificationActivated activated,
                                      gpointer user_data) {
  FbNotifications* self =
      FB_NOTIFICATIONS(g_object_new(fb_notifications_get_type(), nullptr));
  self->app_name = g_strdup(app_name);
  self->app_id = g_strdup(app_id);
  self->icon_path = g_strdup(icon_path);
  self->activated = activated;
  self->user_data = user_data;
  if (bus != nullptr) {
    self->bus = G_DBUS_CONNECTION(g_object_ref(bus));
    self->signal_subscription = g_dbus_connection_signal_subscribe(
        bus, kService, kInterface, nullptr, kPath, nullptr,
        G_DBUS_SIGNAL_FLAGS_NONE, signal_cb, self, nullptr);
  }
  return self;
}

void fb_notifications_show(FbNotifications* self,
                           gboolean has_id,
                           gint64 id,
                           const gchar* title,
                           const gchar* body,
                           const gchar* target,
                           const gchar* action_label) {
  if (self->bus == nullptr) {
    log_no_server(self, nullptr);
    return;
  }
  Outgoing* outgoing = g_new0(Outgoing, 1);
  outgoing->self = self;
  outgoing->has_id = has_id;
  outgoing->id = id;
  outgoing->title = fb_cut_utf8(title, kMaxTitle);
  outgoing->body = fb_cut_utf8(body, kMaxBody);
  if (target != nullptr && target[0] != '\0' &&
      strlen(target) <= kMaxTarget) {
    outgoing->target = g_strdup(target);
  }
  outgoing->action_label = fb_cut_utf8(action_label, kMaxTitle);

  if (self->known) {
    send(self, outgoing);
    return;
  }
  g_ptr_array_add(self->waiting, outgoing);
  if (self->asked) return;
  self->asked = TRUE;
  g_dbus_connection_call(self->bus, kService, kPath, kInterface,
                         "GetCapabilities", nullptr, G_VARIANT_TYPE("(as)"),
                         G_DBUS_CALL_FLAGS_NONE, -1, self->cancellable,
                         capabilities_done, self);
}

gchar* fb_cut_utf8(const gchar* text, glong max_chars) {
  if (text == nullptr) return g_strdup("");
  g_autofree gchar* valid = g_utf8_make_valid(text, -1);
  if (g_utf8_strlen(valid, -1) <= max_chars) return g_steal_pointer(&valid);
  return g_utf8_substring(valid, 0, max_chars);
}
