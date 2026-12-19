#include "my_application.h"

#include <flutter_linux/flutter_linux.h>
#include <stdio.h>

#include "ble_channel.h"
#include "desktop_integration.h"
#include "flutter/generated_plugin_registrant.h"

struct _MyApplication {
  GtkApplication parent_instance;
  char** dart_entrypoint_arguments;
  // The one window; null before the first activation and after it closed.
  GtkWindow* window;
  FbDesktopIntegration* desktop;
  // --minimized (autostart): do not show the window at the first frame.
  gboolean start_minimized;
  // Logical size of the window; in test-hook builds `--window=420x800`
  // overrides it (used to look at the phone layout on a desktop).
  int width;
  int height;
};

G_DEFINE_TYPE(MyApplication, my_application, GTK_TYPE_APPLICATION)

// Called when first Flutter frame received.
static void first_frame_cb(MyApplication* self, FlView* view) {
  GtkWidget* window = gtk_widget_get_toplevel(GTK_WIDGET(view));
  if (!self->start_minimized) {
    gtk_widget_show(window);
    return;
  }
  // Started at login: stay in the tray. Without a tray host the window
  // starts minimized instead, so it can still be reached from the taskbar
  // or dock.
  if (self->desktop != nullptr &&
      fb_desktop_integration_has_tray_host(self->desktop)) {
    return;
  }
  // Before showing for X11 (the window maps iconic), after showing for
  // Wayland (a surface can only be minimized once it exists).
  gtk_window_iconify(GTK_WINDOW(window));
  gtk_widget_show(window);
  gtk_window_iconify(GTK_WINDOW(window));
}

static void window_destroy_cb(MyApplication* self) {
  fb_ble_channel_stop();
  g_clear_object(&self->desktop);
  self->window = nullptr;
}

// Implements GApplication::activate.
static void my_application_activate(GApplication* application) {
  MyApplication* self = MY_APPLICATION(application);

  // Single instance: a second launch activates this one, which brings its
  // window forward.
  if (self->window != nullptr) {
    self->start_minimized = FALSE;
    fb_desktop_integration_show_window(self->desktop, nullptr);
    return;
  }

  GtkWindow* window =
      GTK_WINDOW(gtk_application_window_new(GTK_APPLICATION(application)));
  self->window = window;
  g_signal_connect_swapped(window, "destroy", G_CALLBACK(window_destroy_cb),
                           self);
  gtk_window_set_default_size(window, self->width, self->height);
  gtk_window_set_title(window, FB_APP_NAME);
  // X11 window managers show this one; on Wayland the shell takes the icon
  // from the desktop file that matches the application ID, if there is one.
  g_autofree gchar* icon = fb_app_icon_path();
  gtk_window_set_icon_from_file(window, icon, nullptr);

  g_autoptr(FlDartProject) project = fl_dart_project_new();
  fl_dart_project_set_dart_entrypoint_arguments(
      project, self->dart_entrypoint_arguments);
  // Flutter's older renderer (Skia), not Impeller, its default on Linux. On
  // the virtual graphics card of VMware and VirtualBox guests (Mesa's SVGA3D
  // driver) Impeller's frames reach the window with only the app's
  // background colour in them (https://github.com/flutter/flutter/issues/192915);
  // with Skia every frame is right on the same card.
  fl_dart_project_set_enable_impeller(project, FALSE);

  FlView* view = fl_view_new(project);
  GdkRGBA background_color;
  // White like the app's own background, so the window does not flash
  // black before the first frame.
  gdk_rgba_parse(&background_color, "#FFFFFF");
  fl_view_set_background_color(view, &background_color);
  gtk_widget_show(GTK_WIDGET(view));
  gtk_container_add(GTK_CONTAINER(window), GTK_WIDGET(view));

  // Before the engine starts, so the channel is there when Dart first
  // calls it.
  self->desktop = fb_desktop_integration_new(
      window, fl_engine_get_binary_messenger(fl_view_get_engine(view)),
      g_application_get_dbus_connection(application));
  fb_ble_channel_start(
      fl_engine_get_binary_messenger(fl_view_get_engine(view)));

  // Show the window when Flutter renders.
  // Requires the view to be realized so we can start rendering.
  g_signal_connect_swapped(view, "first-frame", G_CALLBACK(first_frame_cb),
                           self);
  gtk_widget_realize(GTK_WIDGET(view));

  fl_register_plugins(FL_PLUGIN_REGISTRY(view));

  gtk_widget_grab_focus(GTK_WIDGET(view));
}

// Implements GApplication::local_command_line.
static gboolean my_application_local_command_line(GApplication* application,
                                                  gchar*** arguments,
                                                  int* exit_status) {
  MyApplication* self = MY_APPLICATION(application);
  // Strip out the first argument as it is the binary name. Dart gets the
  // rest unchanged.
  self->dart_entrypoint_arguments = g_strdupv(*arguments + 1);

  // Exception to the single instance, in test-hook builds only
  // (FB_TEST_HOOKS, see CMakeLists.txt): `--data-dir=PATH` (or
  // FERRYBEAM_DATA_DIR) runs a separate node from its own directory, so two
  // instances can pair with each other on one computer. The core's
  // directory lock still stops two processes from sharing one data
  // directory.
  gboolean separate_node = FALSE;
#ifdef FB_TEST_HOOKS
  separate_node = g_getenv("FERRYBEAM_DATA_DIR") != nullptr;
#endif
  for (gchar** argument = *arguments + 1; *argument != nullptr; argument++) {
    if (g_strcmp0(*argument, "--minimized") == 0) {
      self->start_minimized = TRUE;
    }
#ifdef FB_TEST_HOOKS
    else if (g_str_has_prefix(*argument, "--data-dir=")) {
      separate_node = TRUE;
    } else if (g_str_has_prefix(*argument, "--window=")) {
      int width = 0;
      int height = 0;
      if (sscanf(*argument + 9, "%dx%d", &width, &height) == 2 &&
          width >= 320 && height >= 320) {
        self->width = width;
        self->height = height;
      }
    }
#endif
  }
  if (separate_node) {
    g_application_set_flags(application, static_cast<GApplicationFlags>(
                                             g_application_get_flags(
                                                 application) |
                                             G_APPLICATION_NON_UNIQUE));
  }

  g_autoptr(GError) error = nullptr;
  if (!g_application_register(application, nullptr, &error)) {
    g_warning("Failed to register: %s", error->message);
    *exit_status = 1;
    return TRUE;
  }

  // In a second instance this asks the first one to activate, and the
  // process ends.
  g_application_activate(application);
  *exit_status = 0;

  return TRUE;
}

// Implements GApplication::startup.
static void my_application_startup(GApplication* application) {
  G_APPLICATION_CLASS(my_application_parent_class)->startup(application);
}

// Implements GApplication::shutdown.
static void my_application_shutdown(GApplication* application) {
  G_APPLICATION_CLASS(my_application_parent_class)->shutdown(application);
}

// Implements GObject::dispose.
static void my_application_dispose(GObject* object) {
  MyApplication* self = MY_APPLICATION(object);
  g_clear_pointer(&self->dart_entrypoint_arguments, g_strfreev);
  g_clear_object(&self->desktop);
  G_OBJECT_CLASS(my_application_parent_class)->dispose(object);
}

static void my_application_class_init(MyApplicationClass* klass) {
  G_APPLICATION_CLASS(klass)->activate = my_application_activate;
  G_APPLICATION_CLASS(klass)->local_command_line =
      my_application_local_command_line;
  G_APPLICATION_CLASS(klass)->startup = my_application_startup;
  G_APPLICATION_CLASS(klass)->shutdown = my_application_shutdown;
  G_OBJECT_CLASS(klass)->dispose = my_application_dispose;
}

static void my_application_init(MyApplication* self) {
  self->width = 1080;
  self->height = 720;
}

MyApplication* my_application_new() {
  // Set the program name to the application ID, which helps various systems
  // like GTK and desktop environments map this running application to its
  // corresponding .desktop file. This ensures better integration by allowing
  // the application to be recognized beyond its binary name.
  g_set_prgname(APPLICATION_ID);

  // Unique (single instance) unless local_command_line says otherwise.
  return MY_APPLICATION(g_object_new(my_application_get_type(),
                                     "application-id", APPLICATION_ID, "flags",
                                     G_APPLICATION_FLAGS_NONE, nullptr));
}
