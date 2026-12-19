#include "file_safety.h"

#include <shlwapi.h>

#include <algorithm>
#include <cwctype>

namespace file_safety {

namespace {

// Lower-case extension of the last path component, with the dot ("" when
// there is none). Alternate stream names cannot reach here: callers pass
// paths the core produced, and those never contain ':' after the drive.
std::wstring Extension(const std::wstring& path) {
  const size_t slash = path.find_last_of(L"\\/");
  const size_t dot = path.find_last_of(L'.');
  if (dot == std::wstring::npos ||
      (slash != std::wstring::npos && dot < slash)) {
    return std::wstring();
  }
  std::wstring ext = path.substr(dot);
  std::transform(ext.begin(), ext.end(), ext.begin(), [](wchar_t c) {
    return static_cast<wchar_t>(std::towlower(c));
  });
  return ext;
}

// Keep in step with _programExtensions in lib/ui/files/file_kind.dart.
constexpr const wchar_t* kPrograms[] = {
    // Programs and installers.
    L".exe", L".com", L".scr", L".pif", L".cpl", L".msi", L".msp", L".mst",
    L".msix", L".msixbundle", L".appx", L".appxbundle", L".appinstaller",
    L".application", L".appref-ms", L".xbap", L".vsto", L".gadget", L".jar",
    L".jnlp",
    // Scripts run by a script host (cmd, PowerShell, Windows Script Host,
    // mshta, Python, Git Bash).
    L".bat", L".cmd", L".ps1", L".psm1", L".psd1", L".ps1xml", L".psc1",
    L".pssc", L".vb", L".vbs", L".vbe", L".js", L".jse", L".ws", L".wsf",
    L".wsc", L".wsh", L".sct", L".hta", L".py", L".pyw", L".pyz", L".pyzw",
    L".pyc", L".sh",
    // Shortcuts and shell files that point somewhere else or run something.
    L".lnk", L".url", L".website", L".scf", L".shs", L".shb",
    L".settingcontent-ms", L".library-ms", L".search-ms",
    L".searchconnector-ms", L".rdp", L".wsb",
    // Change the system when opened.
    L".reg", L".inf", L".ins", L".isp", L".msc", L".theme", L".themepack",
    L".deskthemepack", L".diagcab", L".diagcfg", L".diagpkg",
    // Help files and add-ins that can run code.
    L".chm", L".hlp", L".xll", L".ade", L".adp", L".mde",
    // Disk images: opening one mounts it, and on older systems the files
    // inside lose the "from the Internet" mark.
    L".iso", L".img", L".vhd", L".vhdx",
};

}  // namespace

bool IsListedProgram(const std::wstring& path) {
  const std::wstring ext = Extension(path);
  if (ext.empty()) return false;
  for (const wchar_t* program : kPrograms) {
    if (ext == program) return true;
  }
  return false;
}

bool IsDangerous(const std::wstring& path) {
  if (IsListedProgram(path)) return true;
  const std::wstring ext = Extension(path);
  // A file without an extension has no default program; the system's
  // "Open with" handles it.
  if (ext.empty()) return false;
  return ::AssocIsDangerous(ext.c_str()) != FALSE;
}

bool HasDefaultProgram(const std::wstring& path) {
  const std::wstring ext = Extension(path);
  if (ext.empty()) return false;
  // The ProgID is there for classic programs and Store apps alike (the
  // command line is not: Store apps have none). IGNOREUNKNOWN: no fallback
  // to the "Unknown" class, which is the picker itself.
  wchar_t progid[MAX_PATH];
  DWORD size = MAX_PATH;
  return SUCCEEDED(::AssocQueryStringW(ASSOCF_INIT_IGNOREUNKNOWN,
                                       ASSOCSTR_PROGID, ext.c_str(), nullptr,
                                       progid, &size));
}

DWORD MarkFromInternet(const std::wstring& path) {
  const std::wstring stream = path + L":Zone.Identifier";
  HANDLE file = ::CreateFileW(stream.c_str(), GENERIC_WRITE, 0, nullptr,
                              CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (file == INVALID_HANDLE_VALUE) return ::GetLastError();
  const DWORD size = static_cast<DWORD>(sizeof(kZoneIdentifier) - 1);
  DWORD written = 0;
  DWORD error = ERROR_SUCCESS;
  if (!::WriteFile(file, kZoneIdentifier, size, &written, nullptr)) {
    error = ::GetLastError();
  } else if (written != size) {
    error = ERROR_WRITE_FAULT;
  }
  ::CloseHandle(file);
  return error;
}

std::optional<std::string> ReadZoneIdentifier(const std::wstring& path) {
  const std::wstring stream = path + L":Zone.Identifier";
  HANDLE file =
      ::CreateFileW(stream.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                    OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
  if (file == INVALID_HANDLE_VALUE) return std::nullopt;
  std::string contents;
  char buffer[512];
  DWORD read = 0;
  while (::ReadFile(file, buffer, sizeof(buffer), &read, nullptr) && read > 0) {
    contents.append(buffer, read);
    if (contents.size() > 64 * 1024) break;  // A real mark is tiny.
  }
  ::CloseHandle(file);
  return contents;
}

}  // namespace file_safety
