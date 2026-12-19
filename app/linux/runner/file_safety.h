#ifndef RUNNER_FILE_SAFETY_H_
#define RUNNER_FILE_SAFETY_H_

#include <glib.h>

// Which paths the desktop channel accepts, and which received files are
// never opened from FerryBeam on Linux (docs/development/app.md, "Received
// files"). GIO only, no GTK or Flutter, so linux/runner/test/ can test it on
// its own (tool/test_linux_native.sh).

namespace file_safety {

// The files-root check: [path] after resolving links, if it is a regular
// file inside [root] (a real path, as setFilesRoot keeps it) and not a
// partial download (.fbpart, any case). [own] (a file this computer sent,
// where the user keeps it) skips the "inside the root" part only. Null when
// the path is refused or [root] is not set yet. Free with g_free.
gchar* CheckedPath(const gchar* path, const gchar* root, gboolean own);

// True when [path]'s name ends in an extension on FerryBeam's Linux list of
// programs, installers and scripts (the same list as
// lib/ui/files/file_kind.dart).
gboolean IsListedProgram(const gchar* path);

// True when a file of GIO content type [type] would run code, install
// something or start a program when opened.
gboolean IsProgramType(const gchar* type);

// GIO's content type for the file at [path] (standard::content-type: from
// the name, and from the first bytes when the name does not settle it).
// Null when the file cannot be read. Free with g_free.
gchar* ContentType(const gchar* path);

// IsListedProgram(path) or IsProgramType(content_type).
gboolean IsDangerous(const gchar* path, const gchar* content_type);

}  // namespace file_safety

#endif  // RUNNER_FILE_SAFETY_H_
