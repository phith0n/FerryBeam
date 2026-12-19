#ifndef RUNNER_AUTOSTART_H_
#define RUNNER_AUTOSTART_H_

#include <glib.h>

// "Start with the computer": a Desktop Entry in the user's autostart folder,
// $XDG_CONFIG_HOME/autostart/<application ID>.desktop (~/.config/autostart
// when the variable is unset or not absolute), which the desktop session
// starts at login with --minimized. GLib only, so linux/runner/test/ can test
// it on its own.

namespace autostart {

// Where the entry for [app_id] lives. Free with g_free.
gchar* FilePath(const gchar* app_id);

// True when the entry exists and does not say Hidden=true (how desktops'
// own startup settings switch an entry off without deleting it).
gboolean IsEnabled(const gchar* app_id);

// Writes the entry (Exec runs [executable] with --minimized) or deletes it;
// deleting an entry that is not there succeeds.
gboolean SetEnabled(const gchar* app_id, const gchar* app_name,
                    const gchar* executable, gboolean enabled,
                    GError** error);

// [argument] quoted for an Exec line (Desktop Entry Specification, "The Exec
// key"): in double quotes, with ", `, $ and \ escaped by a backslash and %
// doubled. This is the value before the key file's own escaping, which
// GKeyFile adds when the line is written. Free with g_free.
gchar* QuoteExecArgument(const gchar* argument);

}  // namespace autostart

#endif  // RUNNER_AUTOSTART_H_
