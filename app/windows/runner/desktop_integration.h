#ifndef RUNNER_DESKTOP_INTEGRATION_H_
#define RUNNER_DESKTOP_INTEGRATION_H_

#include <flutter/binary_messenger.h>
#include <flutter/encodable_value.h>
#include <flutter/method_channel.h>
#include <windows.h>

#include <shellapi.h>

#include <memory>
#include <optional>
#include <string>

#include "received_files.h"

// FerryBeam's Windows shell integration, kept in the runner so it has no
// plugin dependencies:
//
//  * tray icon with a small menu; closing the window hides it to the tray,
//  * "show yourself" message from a second instance (single instance),
//  * start-with-Windows registry entry,
//  * system notifications (shown through the tray icon, which Windows 10 and
//    11 present as ordinary toasts),
//  * the `app.ferrybeam/desktop` method channel that exposes the above to Dart,
//    and what can be done with received files (received_files.h).
class DesktopIntegration {
 public:
  // Name of the mutex that marks the running instance, and of the window
  // message a second instance posts to bring the first one forward.
  // kAppName is the window title (a second instance finds the first by it),
  // the tray tooltip and the start-with-Windows entry. Test-hook builds are a
  // separate app, "FerryBeam Dev", that runs next to an installed FerryBeam
  // (its data directory is chosen in lib/main.dart).
#ifdef FB_TEST_HOOKS
  static constexpr wchar_t kInstanceMutex[] =
      L"Local\\app.ferrybeam.dev.instance";
  static constexpr wchar_t kShowMessage[] = L"app.ferrybeam.dev.show";
  static constexpr wchar_t kAppName[] = L"FerryBeam Dev";
#else
  static constexpr wchar_t kInstanceMutex[] = L"Local\\app.ferrybeam.instance";
  static constexpr wchar_t kShowMessage[] = L"app.ferrybeam.show";
  static constexpr wchar_t kAppName[] = L"FerryBeam";
#endif

  DesktopIntegration(HWND window, flutter::BinaryMessenger* messenger);
  ~DesktopIntegration();

  DesktopIntegration(const DesktopIntegration&) = delete;
  DesktopIntegration& operator=(const DesktopIntegration&) = delete;

  // Called first for every top-level window message. Returns a value when
  // the message was consumed.
  std::optional<LRESULT> HandleMessage(HWND hwnd, UINT message, WPARAM wparam,
                                       LPARAM lparam);

  // If another instance is running, asks it to show its window and returns
  // true; the caller should then exit.
  static bool HandOverToRunningInstance();

  void ShowWindowToFront();

 private:
  void AddTrayIcon();
  void RemoveTrayIcon();
  void ShowTrayMenu();
  // Shows a notification. `target` (a conversation, from Dart) is handed
  // back to Dart when the user clicks it; empty for none.
  void Notify(const std::wstring& title, const std::wstring& body,
              const std::string& target);
  void Quit();

  static std::optional<bool> ReadAutostart();
  static bool WriteAutostart(bool enabled);

  void HandleMethodCall(
      const flutter::MethodCall<flutter::EncodableValue>& call,
      std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result);

  HWND window_;
  NOTIFYICONDATAW tray_ = {};
  bool tray_added_ = false;
  bool quitting_ = false;
  UINT show_message_ = 0;
  UINT taskbar_created_message_ = 0;
  std::wstring show_label_ = L"Open FerryBeam";
  std::wstring quit_label_ = L"Quit";
  // What the notification on screen opens when clicked (only one balloon
  // shows at a time; a new one replaces it).
  std::string balloon_target_;
  ReceivedFiles files_;
  std::unique_ptr<flutter::MethodChannel<flutter::EncodableValue>> channel_;
};

#endif  // RUNNER_DESKTOP_INTEGRATION_H_
