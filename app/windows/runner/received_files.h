#ifndef RUNNER_RECEIVED_FILES_H_
#define RUNNER_RECEIVED_FILES_H_

#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <filesystem>
#include <memory>
#include <optional>
#include <string>
#include <vector>

// What Windows can do with a file FerryBeam keeps (lib/ui/files/file_actions.dart),
// on the `app.ferrybeam/desktop` channel:
//
//  * previewFile: the default program (ShellExecuteEx); "noApp" when there
//    is none. Files that would run something (exe, bat, lnk, ...; see
//    file_safety::IsDangerous) are never started from here: both
//    previewFile and openWith answer "dangerous" and the UI explains and
//    offers "Show in folder".
//  * openWith: the system "Open with" dialog.
//  * copyOut: copy to the place picked in "Save as", off the UI thread; the
//    copy gets the "from the Internet" mark (Zone.Identifier, ZoneId=3).
//    Answers "marked", or "unmarked: error N" when the destination cannot
//    hold the mark (FAT32 / exFAT); the copy is kept either way.
//  * dragOut: drag the file out of the window (shell data object, copy
//    only). The shell's copy keeps the mark the core put on the file.
//  * copyImage: "Copy image". Dart decodes the picture and sends it as a
//    CF_DIB bitmap (laid on white) and as PNG ("PNG" clipboard format);
//    both go on the clipboard. No path: nothing here reads a file.
//  * clipboardPng: pasting a picture. The bytes on the clipboard under the
//    "PNG" format (browsers, most current apps and copyImage put it there;
//    it keeps transparency), or null when there is none, the clipboard
//    cannot be opened or it is over 64 MiB; Dart then falls back to the
//    clipboard plugin's CF_DIB. Only reads: never writes or empties the
//    clipboard.
//
// Every path must be a finished regular file inside `<data dir>\files`
// (setFilesRoot, first call wins), never a partial download (.fbpart).
class ReceivedFiles {
 public:
  // Posted to the window when a background copy has finished.
  static constexpr UINT kCopyDone = WM_APP + 2;

  explicit ReceivedFiles(HWND window);

  // Handles the received-file methods; returns false (and leaves [result]
  // alone) for any other method.
  bool HandleMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>>& result);

  // Called for every top-level window message; true if it was kCopyDone.
  bool HandleMessage(UINT message, WPARAM wparam, LPARAM lparam);

 private:
  std::optional<std::filesystem::path> Checked(const std::string& utf8,
                                               bool own = false) const;
  std::string Preview(const std::filesystem::path& file) const;
  std::string OpenWith(const std::filesystem::path& file) const;
  void CopyOut(
      const std::filesystem::path& source, const std::wstring& destination,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);
  bool DragOut(const std::filesystem::path& file);
  bool CopyImage(const std::vector<uint8_t>& png,
                 const std::vector<uint8_t>& dib) const;
  std::optional<std::vector<uint8_t>> ClipboardPng() const;

  HWND window_;
  std::optional<std::filesystem::path> root_;
};

#endif  // RUNNER_RECEIVED_FILES_H_
