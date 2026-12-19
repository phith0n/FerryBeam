#include "desktop_integration.h"

#include <flutter/standard_method_codec.h>

#include "resource.h"
#include "utils.h"

namespace {

constexpr UINT kTrayCallback = WM_APP + 1;
constexpr UINT kTrayIconId = 1;
constexpr UINT_PTR kMenuShow = 1;
constexpr UINT_PTR kMenuQuit = 2;
constexpr wchar_t kRunKey[] =
    L"Software\\Microsoft\\Windows\\CurrentVersion\\Run";
constexpr const wchar_t* kRunValue = DesktopIntegration::kAppName;
// `with:` and a 64-character device id fit with room to spare.
constexpr size_t kMaxTarget = 80;

std::wstring Utf16FromUtf8(const std::string& utf8) {
  if (utf8.empty()) {
    return std::wstring();
  }
  int length = ::MultiByteToWideChar(CP_UTF8, 0, utf8.data(),
                                     static_cast<int>(utf8.size()), nullptr, 0);
  std::wstring utf16(length, L'\0');
  ::MultiByteToWideChar(CP_UTF8, 0, utf8.data(), static_cast<int>(utf8.size()),
                        utf16.data(), length);
  return utf16;
}

// "<path to this exe>" --minimized
std::wstring AutostartCommand() {
  wchar_t path[MAX_PATH];
  DWORD length = ::GetModuleFileNameW(nullptr, path, MAX_PATH);
  return L"\"" + std::wstring(path, length) + L"\" --minimized";
}

}  // namespace

DesktopIntegration::DesktopIntegration(HWND window,
                                       flutter::BinaryMessenger* messenger)
    : window_(window), files_(window) {
  show_message_ = ::RegisterWindowMessageW(kShowMessage);
  // Sent by the shell when the taskbar is recreated (Explorer restart); tray
  // icons have to be added again.
  taskbar_created_message_ = ::RegisterWindowMessageW(L"TaskbarCreated");

  channel_ = std::make_unique<flutter::MethodChannel<flutter::EncodableValue>>(
      messenger, "app.ferrybeam/desktop",
      &flutter::StandardMethodCodec::GetInstance());
  channel_->SetMethodCallHandler([this](const auto& call, auto result) {
    HandleMethodCall(call, std::move(result));
  });

  AddTrayIcon();
}

DesktopIntegration::~DesktopIntegration() { RemoveTrayIcon(); }

bool DesktopIntegration::HandOverToRunningInstance() {
  // The mutex is intentionally never released: it lives as long as the
  // process and the OS frees it on exit.
  ::CreateMutexW(nullptr, TRUE, kInstanceMutex);
  if (::GetLastError() != ERROR_ALREADY_EXISTS) {
    return false;
  }
  HWND existing = ::FindWindowW(L"FLUTTER_RUNNER_WIN32_WINDOW", kAppName);
  if (existing) {
    // Let the first instance take the foreground when it shows itself.
    DWORD process_id = 0;
    ::GetWindowThreadProcessId(existing, &process_id);
    ::AllowSetForegroundWindow(process_id);
    ::PostMessageW(existing, ::RegisterWindowMessageW(kShowMessage), 0, 0);
  }
  return true;
}

void DesktopIntegration::ShowWindowToFront() {
  if (::IsIconic(window_)) {
    ::ShowWindow(window_, SW_RESTORE);
  } else {
    ::ShowWindow(window_, SW_SHOW);
  }
  ::SetForegroundWindow(window_);
}

void DesktopIntegration::AddTrayIcon() {
  tray_ = {};
  tray_.cbSize = sizeof(tray_);
  tray_.hWnd = window_;
  tray_.uID = kTrayIconId;
  tray_.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
  tray_.uCallbackMessage = kTrayCallback;
  tray_.hIcon = static_cast<HICON>(::LoadImageW(
      ::GetModuleHandleW(nullptr), MAKEINTRESOURCEW(IDI_APP_ICON), IMAGE_ICON,
      ::GetSystemMetrics(SM_CXSMICON), ::GetSystemMetrics(SM_CYSMICON),
      LR_DEFAULTCOLOR));
  wcsncpy_s(tray_.szTip, kAppName, _TRUNCATE);
  tray_added_ = ::Shell_NotifyIconW(NIM_ADD, &tray_) != FALSE;
  if (tray_added_) {
    tray_.uVersion = NOTIFYICON_VERSION_4;
    ::Shell_NotifyIconW(NIM_SETVERSION, &tray_);
  }
}

void DesktopIntegration::RemoveTrayIcon() {
  if (tray_added_) {
    ::Shell_NotifyIconW(NIM_DELETE, &tray_);
    tray_added_ = false;
  }
}

void DesktopIntegration::ShowTrayMenu() {
  HMENU menu = ::CreatePopupMenu();
  ::AppendMenuW(menu, MF_STRING, kMenuShow, show_label_.c_str());
  ::AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
  ::AppendMenuW(menu, MF_STRING, kMenuQuit, quit_label_.c_str());
  ::SetMenuDefaultItem(menu, static_cast<UINT>(kMenuShow), FALSE);

  POINT cursor;
  ::GetCursorPos(&cursor);
  // Required so the menu closes when the user clicks elsewhere.
  ::SetForegroundWindow(window_);
  UINT_PTR command = ::TrackPopupMenu(
      menu, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
      cursor.x, cursor.y, 0, window_, nullptr);
  ::DestroyMenu(menu);

  if (command == kMenuShow) {
    ShowWindowToFront();
  } else if (command == kMenuQuit) {
    Quit();
  }
}

void DesktopIntegration::Notify(const std::wstring& title,
                                const std::wstring& body,
                                const std::string& target) {
  if (!tray_added_) {
    return;
  }
  balloon_target_ = target.size() <= kMaxTarget ? target : std::string();
  NOTIFYICONDATAW data = tray_;
  data.uFlags |= NIF_INFO;
  data.dwInfoFlags = NIIF_USER | NIIF_LARGE_ICON | NIIF_RESPECT_QUIET_TIME;
  data.hBalloonIcon = static_cast<HICON>(::LoadImageW(
      ::GetModuleHandleW(nullptr), MAKEINTRESOURCEW(IDI_APP_ICON), IMAGE_ICON,
      ::GetSystemMetrics(SM_CXICON), ::GetSystemMetrics(SM_CYICON),
      LR_DEFAULTCOLOR | LR_SHARED));
  wcsncpy_s(data.szInfoTitle, title.c_str(), _TRUNCATE);
  wcsncpy_s(data.szInfo, body.c_str(), _TRUNCATE);
  ::Shell_NotifyIconW(NIM_MODIFY, &data);
}

void DesktopIntegration::Quit() {
  quitting_ = true;
  RemoveTrayIcon();
  // Posted rather than destroyed here: Quit can be reached from inside a
  // method-channel callback, and the engine must not be torn down under it.
  ::PostMessageW(window_, WM_CLOSE, 0, 0);
}

std::optional<LRESULT> DesktopIntegration::HandleMessage(HWND hwnd,
                                                         UINT message,
                                                         WPARAM wparam,
                                                         LPARAM lparam) {
  if (files_.HandleMessage(message, wparam, lparam)) {
    return 0;
  }
  if (message == show_message_ && show_message_ != 0) {
    ShowWindowToFront();
    return 0;
  }
  if (message == taskbar_created_message_ && taskbar_created_message_ != 0) {
    tray_added_ = false;
    AddTrayIcon();
    return 0;
  }
  switch (message) {
    case WM_CLOSE:
      if (!quitting_ && tray_added_) {
        // Stay resident: the close button hides the window, the tray menu's
        // Quit ends the process.
        ::ShowWindow(hwnd, SW_HIDE);
        return 0;
      }
      break;
    case kTrayCallback:
      // With NOTIFYICON_VERSION_4 the event is in the low word of lparam.
      switch (LOWORD(lparam)) {
        case NIN_BALLOONUSERCLICK:
          ShowWindowToFront();
          // The notification was about a conversation: Dart opens it (if
          // it is one it knows).
          if (!balloon_target_.empty() && channel_) {
            channel_->InvokeMethod(
                "notificationTapped",
                std::make_unique<flutter::EncodableValue>(flutter::EncodableMap{
                    {flutter::EncodableValue("target"),
                     flutter::EncodableValue(balloon_target_)}}));
          }
          balloon_target_.clear();
          break;
        case NIN_BALLOONTIMEOUT:
          balloon_target_.clear();
          break;
        case NIN_SELECT:
        case NIN_KEYSELECT:
        case WM_LBUTTONDBLCLK:
          ShowWindowToFront();
          break;
        case WM_CONTEXTMENU:
          ShowTrayMenu();
          break;
      }
      return 0;
  }
  return std::nullopt;
}

std::optional<bool> DesktopIntegration::ReadAutostart() {
  HKEY key;
  if (::RegOpenKeyExW(HKEY_CURRENT_USER, kRunKey, 0, KEY_QUERY_VALUE, &key) !=
      ERROR_SUCCESS) {
    return std::nullopt;
  }
  LSTATUS status =
      ::RegQueryValueExW(key, kRunValue, nullptr, nullptr, nullptr, nullptr);
  ::RegCloseKey(key);
  return status == ERROR_SUCCESS;
}

bool DesktopIntegration::WriteAutostart(bool enabled) {
  HKEY key;
  if (::RegOpenKeyExW(HKEY_CURRENT_USER, kRunKey, 0, KEY_SET_VALUE, &key) !=
      ERROR_SUCCESS) {
    return false;
  }
  LSTATUS status;
  if (enabled) {
    std::wstring command = AutostartCommand();
    status = ::RegSetValueExW(
        key, kRunValue, 0, REG_SZ,
        reinterpret_cast<const BYTE*>(command.c_str()),
        static_cast<DWORD>((command.size() + 1) * sizeof(wchar_t)));
  } else {
    status = ::RegDeleteValueW(key, kRunValue);
    if (status == ERROR_FILE_NOT_FOUND) {
      status = ERROR_SUCCESS;
    }
  }
  ::RegCloseKey(key);
  return status == ERROR_SUCCESS;
}

void DesktopIntegration::HandleMethodCall(
    const flutter::MethodCall<flutter::EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<flutter::EncodableValue>> result) {
  const std::string& method = call.method_name();

  if (files_.HandleMethodCall(call, result)) {
    return;
  }
  if (method == "getAutostart") {
    result->Success(flutter::EncodableValue(ReadAutostart().value_or(false)));
  } else if (method == "setAutostart") {
    const bool* enabled = std::get_if<bool>(call.arguments());
    if (!enabled) {
      result->Error("bad_args", "setAutostart expects a bool");
      return;
    }
    if (WriteAutostart(*enabled)) {
      result->Success();
    } else {
      result->Error("registry", "Could not update the Run registry key");
    }
  } else if (method == "configureTray") {
    const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
    if (args) {
      auto text = [&](const char* key) -> std::optional<std::wstring> {
        auto it = args->find(flutter::EncodableValue(key));
        if (it == args->end()) return std::nullopt;
        const auto* value = std::get_if<std::string>(&it->second);
        if (!value) return std::nullopt;
        return Utf16FromUtf8(*value);
      };
      if (auto v = text("show")) show_label_ = *v;
      if (auto v = text("quit")) quit_label_ = *v;
      if (auto v = text("tooltip"); v && tray_added_) {
        wcsncpy_s(tray_.szTip, v->c_str(), _TRUNCATE);
        ::Shell_NotifyIconW(NIM_MODIFY, &tray_);
      }
    }
    result->Success();
  } else if (method == "notify") {
    const auto* args = std::get_if<flutter::EncodableMap>(call.arguments());
    std::wstring title, body;
    std::string target;
    if (args) {
      auto it = args->find(flutter::EncodableValue("title"));
      if (it != args->end()) {
        if (const auto* v = std::get_if<std::string>(&it->second)) {
          title = Utf16FromUtf8(*v);
        }
      }
      it = args->find(flutter::EncodableValue("body"));
      if (it != args->end()) {
        if (const auto* v = std::get_if<std::string>(&it->second)) {
          body = Utf16FromUtf8(*v);
        }
      }
      it = args->find(flutter::EncodableValue("target"));
      if (it != args->end()) {
        if (const auto* v = std::get_if<std::string>(&it->second)) {
          target = *v;
        }
      }
    }
    Notify(title, body, target);
    result->Success();
  } else if (method == "showWindow") {
    ShowWindowToFront();
    result->Success();
  } else if (method == "quit") {
    result->Success();
    Quit();
  } else {
    result->NotImplemented();
  }
}
