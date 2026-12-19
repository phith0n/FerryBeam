#include "file_safety.h"

#include <gio/gio.h>
#include <stdlib.h>
#include <sys/stat.h>

namespace file_safety {

namespace {

// Opened from a file manager or with its default program, a file with one of
// these extensions runs code, installs something or starts a program (the
// desktop's own launchers included), connects this computer to a remote
// desktop the file names (such a file can share local folders with it), or
// is a disk image the desktop mounts. Lower case, without the dot; matched
// against the end of the name, so "pkg.tar.zst" works like the others.
// Keep in step with the Linux list in lib/ui/files/file_kind.dart; a Dart
// test compares the two, reading the strings between the markers.
constexpr const char* kProgramExtensions[] = {
    // BEGIN program-extensions
    "desktop", "sh", "bash", "zsh", "csh", "ksh", "fish", "run", "bin", "out",
    "elf", "appimage", "so", "ko", "deb", "rpm", "snap", "flatpak",
    "flatpakref", "flatpakrepo", "pkg.tar.zst", "jar", "jnlp", "exe", "msi",
    "com", "scr", "bat", "cmd", "lnk", "service", "py", "pyc", "pl", "rb",
    "remmina", "rdp", "rdpx", "ica", "iso", "img",
    // END program-extensions
};

// Content types of programs, scripts, packages, remote-desktop connection
// files and disk images, for files whose name does not give them away (no
// extension, or one not on the list above).
constexpr const char* kProgramTypes[] = {
    "application/x-executable",
    "application/x-pie-executable",
    "application/x-sharedlib",
    "application/x-shellscript",
    "application/x-desktop",
    "application/vnd.appimage",
    "application/x-iso9660-appimage",
    "application/x-ms-dos-executable",
    "application/x-msdownload",
    "application/x-msi",
    "application/x-ms-shortcut",
    "application/x-java-archive",
    "application/vnd.debian.binary-package",
    "application/x-deb",
    "application/x-rpm",
    "application/x-redhat-package-manager",
    "application/vnd.snap",
    "application/vnd.flatpak",
    "application/vnd.flatpak.ref",
    "application/vnd.flatpak.repo",
    // Scripts whose extensions are on the list above, when the name hides
    // them (the type then comes from the "#!" line).
    "text/x-python",
    "text/x-python3",
    "application/x-perl",
    "application/x-ruby",
    // Remote-desktop connection files (Remmina's type derives from
    // text/plain, so it has to be named) and disk images.
    "application/x-remmina",
    "application/x-ica",
    "application/x-cd-image",
    "application/x-raw-disk-image",
};

}  // namespace

gchar* CheckedPath(const gchar* path, const gchar* root, gboolean own) {
  if (root == nullptr || path == nullptr || !g_path_is_absolute(path)) {
    return nullptr;
  }
  char* resolved = realpath(path, nullptr);
  if (resolved == nullptr) return nullptr;
  g_autofree gchar* real = g_strdup(resolved);
  free(resolved);

  struct stat info;
  if (stat(real, &info) != 0 || !S_ISREG(info.st_mode)) return nullptr;
  // The trailing slash keeps "<root>-other/x" out.
  g_autofree gchar* prefix = g_strconcat(root, "/", nullptr);
  if (!own && !g_str_has_prefix(real, prefix)) return nullptr;
  g_autofree gchar* lower = g_ascii_strdown(real, -1);
  if (g_str_has_suffix(lower, ".fbpart")) return nullptr;
  return g_steal_pointer(&real);
}

gboolean IsListedProgram(const gchar* path) {
  if (path == nullptr) return FALSE;
  g_autofree gchar* name = g_path_get_basename(path);
  g_autofree gchar* lower = g_ascii_strdown(name, -1);
  for (const char* extension : kProgramExtensions) {
    g_autofree gchar* suffix = g_strconcat(".", extension, nullptr);
    if (g_str_has_suffix(lower, suffix)) return TRUE;
  }
  return FALSE;
}

gboolean IsProgramType(const gchar* type) {
  if (type == nullptr) return FALSE;
  for (const char* program : kProgramTypes) {
    if (g_strcmp0(type, program) == 0) return TRUE;
  }
  // GIO's own judgement covers types the list above does not name. It also
  // says yes for text/plain and every type derived from it (Markdown, CSV,
  // JSON, HTML, calendar entries ...), since any text file with the
  // executable bit can be a script; received files never have that bit, and
  // those are documents people send, so text types count only when listed.
  return g_content_type_can_be_executable(type) &&
         !g_content_type_is_a(type, "text/plain");
}

gchar* ContentType(const gchar* path) {
  g_autoptr(GFile) file = g_file_new_for_path(path);
  g_autoptr(GFileInfo) info =
      g_file_query_info(file, G_FILE_ATTRIBUTE_STANDARD_CONTENT_TYPE,
                        G_FILE_QUERY_INFO_NONE, nullptr, nullptr);
  if (info == nullptr) return nullptr;
  const gchar* type = g_file_info_get_content_type(info);
  return type != nullptr ? g_strdup(type) : nullptr;
}

gboolean IsDangerous(const gchar* path, const gchar* content_type) {
  return IsListedProgram(path) || IsProgramType(content_type);
}

}  // namespace file_safety
