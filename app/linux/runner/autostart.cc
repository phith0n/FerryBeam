#include "autostart.h"

#include <errno.h>
#include <gio/gio.h>
#include <glib/gstdio.h>

namespace autostart {

namespace {

constexpr char kGroup[] = "Desktop Entry";

}  // namespace

gchar* FilePath(const gchar* app_id) {
  // Read on every call rather than through g_get_user_config_dir(), which
  // keeps the first value and does not check that it is absolute (the
  // XDG Base Directory Specification says to ignore a relative one).
  const gchar* config = g_getenv("XDG_CONFIG_HOME");
  g_autofree gchar* name = g_strconcat(app_id, ".desktop", nullptr);
  if (config != nullptr && g_path_is_absolute(config)) {
    return g_build_filename(config, "autostart", name, nullptr);
  }
  return g_build_filename(g_get_home_dir(), ".config", "autostart", name,
                          nullptr);
}

gboolean IsEnabled(const gchar* app_id) {
  g_autofree gchar* path = FilePath(app_id);
  if (!g_file_test(path, G_FILE_TEST_IS_REGULAR)) return FALSE;
  g_autoptr(GKeyFile) entry = g_key_file_new();
  if (!g_key_file_load_from_file(entry, path, G_KEY_FILE_NONE, nullptr)) {
    return TRUE;
  }
  return !g_key_file_get_boolean(entry, kGroup, "Hidden", nullptr);
}

gboolean SetEnabled(const gchar* app_id, const gchar* app_name,
                    const gchar* executable, gboolean enabled,
                    GError** error) {
  g_autofree gchar* path = FilePath(app_id);
  if (!enabled) {
    if (g_unlink(path) != 0 && errno != ENOENT) {
      int saved = errno;
      g_set_error(error, G_IO_ERROR, g_io_error_from_errno(saved),
                  "cannot delete %s: %s", path, g_strerror(saved));
      return FALSE;
    }
    return TRUE;
  }

  g_autofree gchar* folder = g_path_get_dirname(path);
  if (g_mkdir_with_parents(folder, 0700) != 0) {
    int saved = errno;
    g_set_error(error, G_IO_ERROR, g_io_error_from_errno(saved),
                "cannot create %s: %s", folder, g_strerror(saved));
    return FALSE;
  }
  g_autofree gchar* program = QuoteExecArgument(executable);
  g_autofree gchar* exec = g_strconcat(program, " --minimized", nullptr);
  g_autoptr(GKeyFile) entry = g_key_file_new();
  g_key_file_set_string(entry, kGroup, "Type", "Application");
  g_key_file_set_string(entry, kGroup, "Name", app_name);
  g_key_file_set_string(entry, kGroup, "Exec", exec);
  g_key_file_set_string(entry, kGroup, "Icon", app_id);
  g_key_file_set_boolean(entry, kGroup, "X-GNOME-Autostart-enabled", TRUE);
  return g_key_file_save_to_file(entry, path, error);
}

gchar* QuoteExecArgument(const gchar* argument) {
  GString* quoted = g_string_new("\"");
  for (const gchar* c = argument; *c != '\0'; ++c) {
    switch (*c) {
      case '"':
      case '`':
      case '$':
      case '\\':
        g_string_append_c(quoted, '\\');
        g_string_append_c(quoted, *c);
        break;
      case '%':
        // Field codes (%f, %u, ...) are expanded inside quotes too.
        g_string_append(quoted, "%%");
        break;
      default:
        g_string_append_c(quoted, *c);
    }
  }
  g_string_append_c(quoted, '"');
  return g_string_free(quoted, FALSE);
}

}  // namespace autostart
