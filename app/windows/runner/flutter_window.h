#ifndef RUNNER_FLUTTER_WINDOW_H_
#define RUNNER_FLUTTER_WINDOW_H_

#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>

#include <memory>

#include "ble_link.h"
#include "desktop_integration.h"
#include "wifi_link.h"
#include "win32_window.h"

// A window that does nothing but host a Flutter view.
class FlutterWindow : public Win32Window {
 public:
  // Creates a new FlutterWindow hosting a Flutter view running |project|.
  explicit FlutterWindow(const flutter::DartProject& project);
  virtual ~FlutterWindow();

  // Keeps the window hidden after the first frame (started with --minimized,
  // i.e. by the autostart entry); the tray icon is the way in.
  void SetStartHidden(bool start_hidden) { start_hidden_ = start_hidden; }

 protected:
  // Win32Window:
  bool OnCreate() override;
  void OnDestroy() override;
  LRESULT MessageHandler(HWND window, UINT const message, WPARAM const wparam,
                         LPARAM const lparam) noexcept override;

 private:
  // The project to run.
  flutter::DartProject project_;

  // The Flutter instance hosted by this window.
  std::unique_ptr<flutter::FlutterViewController> flutter_controller_;

  // Tray, single instance, autostart. Created after the Flutter view.
  std::unique_ptr<DesktopIntegration> desktop_;

  // Bluetooth LE for the core library (app.ferrybeam/ble).
  std::unique_ptr<BleLink> ble_;

  // Temporary Wi-Fi network for the core library (app.ferrybeam/wifi_link).
  std::unique_ptr<WifiLink> wifi_link_;

  bool start_hidden_ = false;
};

#endif  // RUNNER_FLUTTER_WINDOW_H_
