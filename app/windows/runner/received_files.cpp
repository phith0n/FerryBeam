#include "received_files.h"

#include "file_safety.h"

#include <shellapi.h>
#include <shlguid.h>
#include <shlobj.h>
#include <shobjidl.h>

#include <algorithm>
#include <cstring>
#include <cwctype>
#include <thread>

namespace {

using flutter::EncodableMap;
using flutter::EncodableValue;

std::wstring Wide(const std::string& utf8) {
  if (utf8.empty()) return std::wstring();
  int length = ::MultiByteToWideChar(CP_UTF8, 0, utf8.data(),
                                     static_cast<int>(utf8.size()), nullptr, 0);
  std::wstring wide(length, L'\0');
  ::MultiByteToWideChar(CP_UTF8, 0, utf8.data(), static_cast<int>(utf8.size()),
                        wide.data(), length);
  return wide;
}

std::wstring Lower(std::wstring text) {
  std::transform(text.begin(), text.end(), text.begin(),
                 [](wchar_t c) { return static_cast<wchar_t>(std::towlower(c)); });
  return text;
}

const std::string* StringArg(const EncodableMap* args, const char* key) {
  if (!args) return nullptr;
  auto it = args->find(EncodableValue(key));
  if (it == args->end()) return nullptr;
  return std::get_if<std::string>(&it->second);
}

bool BoolArg(const EncodableMap* args, const char* key) {
  if (!args) return false;
  auto it = args->find(EncodableValue(key));
  if (it == args->end()) return false;
  const bool* value = std::get_if<bool>(&it->second);
  return value && *value;
}

const std::vector<uint8_t>* BytesArg(const EncodableMap* args, const char* key) {
  if (!args) return nullptr;
  auto it = args->find(EncodableValue(key));
  if (it == args->end()) return nullptr;
  return std::get_if<std::vector<uint8_t>>(&it->second);
}

// [bytes] in movable global memory, as SetClipboardData wants it; null on
// failure.
HGLOBAL GlobalCopy(const std::vector<uint8_t>& bytes) {
  HGLOBAL handle = ::GlobalAlloc(GMEM_MOVEABLE, bytes.size());
  if (!handle) return nullptr;
  void* data = ::GlobalLock(handle);
  if (!data) {
    ::GlobalFree(handle);
    return nullptr;
  }
  std::memcpy(data, bytes.data(), bytes.size());
  ::GlobalUnlock(handle);
  return handle;
}

// Puts [bytes] on the open clipboard as [format]; the clipboard owns the
// memory once this succeeds.
bool SetClipboardBytes(UINT format, const std::vector<uint8_t>& bytes) {
  HGLOBAL handle = GlobalCopy(bytes);
  if (!handle) return false;
  if (!::SetClipboardData(format, handle)) {
    ::GlobalFree(handle);
    return false;
  }
  return true;
}

// A background copy's outcome, handed to the UI thread through kCopyDone.
struct CopyDone {
  std::unique_ptr<flutter::MethodResult<EncodableValue>> result;
  DWORD error = ERROR_SUCCESS;
  // Writing the "from the Internet" mark on the copy (ERROR_SUCCESS: done).
  DWORD mark_error = ERROR_SUCCESS;
};

}  // namespace

ReceivedFiles::ReceivedFiles(HWND window) : window_(window) {}

std::optional<std::filesystem::path> ReceivedFiles::Checked(
    const std::string& utf8, bool own) const {
  if (!root_ || utf8.empty()) return std::nullopt;
  std::error_code error;
  const std::filesystem::path file =
      std::filesystem::canonical(std::filesystem::path(Wide(utf8)), error);
  if (error || !std::filesystem::is_regular_file(file, error) || error) {
    return std::nullopt;
  }
  const std::wstring base = Lower(root_->wstring()) + L"\\";
  const std::wstring path = Lower(file.wstring());
  // `own`: a file this computer sent, where the user keeps it.
  if ((!own && path.compare(0, base.size(), base) != 0) ||
      Lower(file.extension().wstring()) == L".fbpart") {
    return std::nullopt;
  }
  return file;
}

bool ReceivedFiles::HandleMethodCall(
    const flutter::MethodCall<EncodableValue>& call,
    std::unique_ptr<flutter::MethodResult<EncodableValue>>& result) {
  const std::string& method = call.method_name();
  const auto* args = std::get_if<EncodableMap>(call.arguments());

  if (method == "setFilesRoot") {
    if (const std::string* root = StringArg(args, "root"); root && !root_) {
      std::error_code error;
      std::filesystem::path dir = std::filesystem::path(Wide(*root));
      // The directory may not exist before the first download.
      std::filesystem::create_directories(dir, error);
      auto canonical = std::filesystem::canonical(dir, error);
      if (!error) root_ = canonical;
    }
    result->Success();
  } else if (method == "previewFile" || method == "openWith") {
    const std::string* path = StringArg(args, "path");
    auto file = path ? Checked(*path, BoolArg(args, "own")) : std::nullopt;
    if (!file) {
      result->Success(EncodableValue("failed"));
    } else if (file_safety::IsDangerous(file->wstring())) {
      // Never started from here, whatever the UI decided: the UI explains
      // and offers to show the file in its folder instead.
      result->Success(EncodableValue("dangerous"));
    } else if (method == "previewFile") {
      result->Success(EncodableValue(Preview(*file)));
    } else {
      result->Success(EncodableValue(OpenWith(*file)));
    }
  } else if (method == "copyOut") {
    const std::string* source = StringArg(args, "source");
    const std::string* destination = StringArg(args, "destination");
    auto file = source ? Checked(*source) : std::nullopt;
    if (!file || !destination || destination->empty()) {
      result->Error("refused", "not a received file");
    } else {
      CopyOut(*file, Wide(*destination), std::move(result));
    }
  } else if (method == "dragOut") {
    const std::string* path = StringArg(args, "path");
    auto file = path ? Checked(*path) : std::nullopt;
    result->Success(EncodableValue(file ? DragOut(*file) : false));
  } else if (method == "copyImage") {
    const std::vector<uint8_t>* png = BytesArg(args, "png");
    const std::vector<uint8_t>* dib = BytesArg(args, "dib");
    result->Success(EncodableValue(png && dib && CopyImage(*png, *dib)));
  } else if (method == "clipboardPng") {
    auto png = ClipboardPng();
    result->Success(png ? EncodableValue(std::move(*png)) : EncodableValue());
  } else {
    return false;
  }
  return true;
}

bool ReceivedFiles::CopyImage(const std::vector<uint8_t>& png,
                              const std::vector<uint8_t>& dib) const {
  // "PNG" is the name Office, browsers and most image programs use for
  // PNG on the clipboard; it keeps transparency, which CF_DIB loses.
  static const UINT png_format = ::RegisterClipboardFormatW(L"PNG");
  if (!::OpenClipboard(window_)) return false;
  bool copied = false;
  if (::EmptyClipboard()) {
    copied = SetClipboardBytes(CF_DIB, dib);
    if (png_format) SetClipboardBytes(png_format, png);
  }
  ::CloseClipboard();
  return copied;
}

std::optional<std::vector<uint8_t>> ReceivedFiles::ClipboardPng() const {
  // Larger than any real picture; the caller falls back to CF_DIB.
  constexpr SIZE_T kMaxBytes = 64 * 1024 * 1024;
  static const UINT png_format = ::RegisterClipboardFormatW(L"PNG");
  if (!png_format || !::IsClipboardFormatAvailable(png_format)) {
    return std::nullopt;
  }
  if (!::OpenClipboard(window_)) return std::nullopt;
  std::optional<std::vector<uint8_t>> png;
  // The clipboard keeps owning the handle: read it, never free or empty.
  if (HANDLE handle = ::GetClipboardData(png_format)) {
    const SIZE_T size = ::GlobalSize(handle);
    if (size > 0 && size <= kMaxBytes) {
      if (const void* data = ::GlobalLock(handle)) {
        const auto* bytes = static_cast<const uint8_t*>(data);
        png.emplace(bytes, bytes + size);
        ::GlobalUnlock(handle);
      }
    }
  }
  ::CloseClipboard();
  return png;
}

std::string ReceivedFiles::Preview(const std::filesystem::path& file) const {
  const std::wstring path = file.wstring();
  // No "How do you want to open this?" box from here: without a program the
  // UI offers "Open with" itself. SEE_MASK_FLAG_NO_UI alone does not stop
  // Windows 11 from showing that picker, so ask first.
  if (!file_safety::HasDefaultProgram(path)) return "noApp";
  SHELLEXECUTEINFOW info = {sizeof(info)};
  info.fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
  info.hwnd = window_;
  info.lpVerb = L"open";
  info.lpFile = path.c_str();
  info.nShow = SW_SHOWNORMAL;
  if (::ShellExecuteExW(&info)) return "opened";
  const DWORD error = ::GetLastError();
  return error == ERROR_NO_ASSOCIATION ? "noApp" : "failed";
}

std::string ReceivedFiles::OpenWith(const std::filesystem::path& file) const {
  const std::wstring path = file.wstring();
  OPENASINFO info = {};
  info.pcszFile = path.c_str();
  info.oaifInFlags = OAIF_ALLOW_REGISTRATION | OAIF_EXEC;
  const HRESULT hr = ::SHOpenWithDialog(window_, &info);
  if (SUCCEEDED(hr)) return "opened";
  return hr == HRESULT_FROM_WIN32(ERROR_CANCELLED) ? "cancelled" : "failed";
}

void ReceivedFiles::CopyOut(
    const std::filesystem::path& source, const std::wstring& destination,
    std::unique_ptr<flutter::MethodResult<EncodableValue>> result) {
  auto done = new CopyDone{std::move(result)};
  HWND window = window_;
  std::thread([source, destination, done, window]() {
    // Copy next to the destination first, then put it in place, so an
    // existing file (the user agreed to replace it) is only replaced by a
    // complete copy.
    const std::wstring temp = destination + L".ferrybeam-partial";
    if (!::CopyFileW(source.wstring().c_str(), temp.c_str(), FALSE)) {
      done->error = ::GetLastError();
      ::DeleteFileW(temp.c_str());
    } else {
      // CopyFileW already carries the core's mark over from the source; it
      // is written again so the copy is marked even when the source had
      // none. Before the move, so the final name never holds an unmarked
      // copy. A volume without alternate data streams (FAT32, exFAT)
      // cannot hold it: the copy still counts as saved.
      done->mark_error = file_safety::MarkFromInternet(temp);
      if (!::MoveFileExW(temp.c_str(), destination.c_str(),
                         MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)) {
        done->error = ::GetLastError();
        ::DeleteFileW(temp.c_str());
      }
    }
    if (!::PostMessageW(window, ReceivedFiles::kCopyDone, 0,
                        reinterpret_cast<LPARAM>(done))) {
      // The window is gone; nobody is waiting any more.
      delete done;
    }
  }).detach();
}

bool ReceivedFiles::HandleMessage(UINT message, WPARAM, LPARAM lparam) {
  if (message != kCopyDone) return false;
  std::unique_ptr<CopyDone> done(reinterpret_cast<CopyDone*>(lparam));
  if (done->error == ERROR_SUCCESS) {
    // "marked", or why the mark is missing (the Dart side logs it).
    done->result->Success(EncodableValue(
        done->mark_error == ERROR_SUCCESS
            ? std::string("marked")
            : "unmarked: error " + std::to_string(done->mark_error)));
  } else {
    done->result->Error("copy_failed",
                        "CopyFile failed: " + std::to_string(done->error));
  }
  return true;
}

bool ReceivedFiles::DragOut(const std::filesystem::path& file) {
  // Only while the left button is still down (the drag started in Flutter).
  if ((::GetKeyState(VK_LBUTTON) & 0x8000) == 0) return false;
  IShellItem* item = nullptr;
  if (FAILED(::SHCreateItemFromParsingName(file.wstring().c_str(), nullptr,
                                           IID_PPV_ARGS(&item)))) {
    return false;
  }
  IDataObject* data = nullptr;
  HRESULT hr = item->BindToHandler(nullptr, BHID_DataObject, IID_PPV_ARGS(&data));
  item->Release();
  if (FAILED(hr)) return false;
  DWORD effect = DROPEFFECT_NONE;
  // Copy only: FerryBeam keeps its own. Runs a modal loop until the drop.
  hr = ::SHDoDragDrop(window_, data, nullptr, DROPEFFECT_COPY, &effect);
  data->Release();

  // OLE swallowed the button-up; tell the Flutter view the button is up so
  // it does not think it is still being dragged.
  if (HWND view = ::GetWindow(window_, GW_CHILD)) {
    POINT at;
    ::GetCursorPos(&at);
    ::ScreenToClient(view, &at);
    ::PostMessageW(view, WM_LBUTTONUP, 0, MAKELPARAM(at.x, at.y));
  }
  return hr == DRAGDROP_S_DROP && (effect & DROPEFFECT_COPY) != 0;
}
