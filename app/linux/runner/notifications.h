#ifndef RUNNER_NOTIFICATIONS_H_
#define RUNNER_NOTIFICATIONS_H_

#include <gio/gio.h>

// System notifications through org.freedesktop.Notifications on the session
// bus, called directly (no libnotify, no GNotification: both rely on an
// installed desktop file, which a copied bundle does not have). One
// notification per conversation: a new one for the same id replaces the
// previous one. All D-Bus calls are asynchronous. GIO only, so
// linux/runner/test/ can test it against a stand-in server.

G_DECLARE_FINAL_TYPE(FbNotifications,
                     fb_notifications,
                     FB,
                     NOTIFICATIONS,
                     GObject)

// Called when the user activates one of our notifications. [target] is the
// one given to fb_notifications_show (null for none); [activation_token] is
// what the server sent for bringing a window forward (null for none).
typedef void (*FbNotificationActivated)(const gchar* target,
                                        const gchar* activation_token,
                                        gpointer user_data);

// [bus] may be null (no session bus): nothing is shown then.
// [app_name] is shown by the server, [app_id] goes in the desktop-entry hint,
// [icon_path] is the icon file's absolute path.
FbNotifications* fb_notifications_new(GDBusConnection* bus,
                                      const gchar* app_name,
                                      const gchar* app_id,
                                      const gchar* icon_path,
                                      FbNotificationActivated activated,
                                      gpointer user_data);

// Shows a notification. [id] (a conversation; only when [has_id]) is what
// makes a new notification replace the previous one for the same id;
// without one it is always a new notification. [title] and [body] are text
// from another device:
// cut to 200 and 1000 characters, never read as markup. [target] (null or
// empty for none) comes back through `activated` when the user clicks it.
// [action_label] names the default action for servers that show it.
void fb_notifications_show(FbNotifications* self,
                           gboolean has_id,
                           gint64 id,
                           const gchar* title,
                           const gchar* body,
                           const gchar* target,
                           const gchar* action_label);

// [text] as valid UTF-8 (invalid bytes replaced), cut to at most
// [max_chars] whole characters. Free with g_free.
gchar* fb_cut_utf8(const gchar* text, glong max_chars);

#endif  // RUNNER_NOTIFICATIONS_H_
