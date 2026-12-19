#ifndef RUNNER_RECEIVED_FILES_H_
#define RUNNER_RECEIVED_FILES_H_

#include <flutter_linux/flutter_linux.h>
#include <gtk/gtk.h>

// What Linux can do with a file FerryBeam keeps
// (lib/ui/files/file_actions.dart), on the `app.ferrybeam/desktop` channel:
//
//  * previewFile: the default application for the file's content type;
//    "noApp" when there is none. Files that would run something (see
//    file_safety.h) are never opened from here: both previewFile and
//    openWith answer "dangerous" and the UI explains and offers "Show in
//    folder".
//  * openWith: the system's application chooser, then the chosen app.
//  * copyOut: copy to the place picked in "Save as", off the UI thread, with
//    default permissions (never the executable bit).
//  * copyImage: "Copy image". Dart decodes the picture and sends it as PNG;
//    it goes on the clipboard as an image.
//
// Applications are started through GAppInfo with GFile objects: no shell,
// and no file name ever becomes part of a command line.
//
// Every path must pass file_safety::CheckedPath against `<data dir>/files`
// (setFilesRoot, first call wins).
typedef struct _ReceivedFiles ReceivedFiles;

// [window] parents the application chooser and must outlive the object.
ReceivedFiles* received_files_new(GtkWindow* window);

void received_files_free(ReceivedFiles* files);

// Handles the received-file methods; returns FALSE (and leaves [method_call]
// alone) for any other method.
gboolean received_files_handle_method_call(ReceivedFiles* files,
                                           FlMethodCall* method_call);

#endif  // RUNNER_RECEIVED_FILES_H_
