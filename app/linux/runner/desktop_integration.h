#ifndef RUNNER_DESKTOP_INTEGRATION_H_
#define RUNNER_DESKTOP_INTEGRATION_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

// FerryBeam's Linux desktop integration, kept in the runner so it has no
// plugin dependencies:
//
//  * tray icon (StatusNotifierItem through libayatana-appindicator) with a
//    small menu; while a tray host exists, closing the window hides it,
//  * start-with-the-computer entry (autostart.h),
//  * system notifications (notifications.h),
//  * the `app.ferrybeam/desktop` method channel that exposes the above to
//    Dart, and what can be done with received files (received_files.h).

// The window title, the tray title and the name notifications show.
// Test-hook builds are a separate app, "FerryBeam Dev" (application ID
// app.ferrybeam.dev, see CMakeLists.txt), that runs next to an installed
// FerryBeam (its data directory is chosen in lib/main.dart).
#ifdef FB_TEST_HOOKS
#define FB_APP_NAME "FerryBeam Dev"
#else
#define FB_APP_NAME "FerryBeam"
#endif

G_DECLARE_FINAL_TYPE(FbDesktopIntegration,
                     fb_desktop_integration,
                     FB,
                     DESKTOP_INTEGRATION,
                     GObject)

// [bus] is the application's session bus connection (null without one).
FbDesktopIntegration* fb_desktop_integration_new(GtkWindow* window,
                                                 FlBinaryMessenger* messenger,
                                                 GDBusConnection* bus);

// True while the session has a tray host (the bus name
// org.kde.StatusNotifierWatcher has an owner). Kept up to date by a watch on
// that name, so it is current whenever it is asked.
gboolean fb_desktop_integration_has_tray_host(FbDesktopIntegration* self);

// Shows the window and brings it forward. [activation_token] (null for none)
// is a Wayland activation or X11 startup token from whatever asked for it.
void fb_desktop_integration_show_window(FbDesktopIntegration* self,
                                        const gchar* activation_token);

// The app's icon file, installed with the bundle in data/icons/ and named
// after the application ID. Free with g_free.
gchar* fb_app_icon_path();

#endif  // RUNNER_DESKTOP_INTEGRATION_H_
