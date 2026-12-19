// Unit tests for windows/runner/file_safety.cpp. Built and run by
// tool/test_windows_native.ps1 (plain cl.exe, no Flutter, no test
// framework). Exit code 0 = all passed.

#include "../file_safety.h"

#include <shlwapi.h>

#include <cstdio>
#include <cstring>
#include <string>

namespace {

int failures = 0;

void Check(bool ok, const char* what) {
  std::printf("%s  %s\n", ok ? "ok  " : "FAIL", what);
  if (!ok) ++failures;
}

std::wstring TempDir() {
  wchar_t base[MAX_PATH];
  ::GetTempPathW(MAX_PATH, base);
  std::wstring dir = std::wstring(base) + L"fb-file-safety-" +
                     std::to_wstring(::GetCurrentProcessId());
  ::CreateDirectoryW(dir.c_str(), nullptr);
  return dir;
}

void WriteFile(const std::wstring& path, const char* text) {
  HANDLE f = ::CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr,
                           CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
  DWORD n = 0;
  ::WriteFile(f, text, static_cast<DWORD>(strlen(text)), &n, nullptr);
  ::CloseHandle(f);
}

}  // namespace

int main() {
  using namespace file_safety;

  // Every extension the task and design.md 14.8 name, in any case, and
  // through the system's judgement alone where it has one.
  const wchar_t* dangerous[] = {
      L"a.exe",  L"a.com",  L"a.scr",  L"a.bat",  L"a.cmd",  L"a.ps1",
      L"a.vbs",  L"a.js",   L"a.jse",  L"a.wsf",  L"a.hta",  L"a.msi",
      L"a.msix", L"a.appx", L"a.lnk",  L"a.url",  L"a.reg",  L"a.cpl",
      L"a.jar",  L"A.EXE",  L"setup.Msi", L"C:\\x.y\\run.BAT",
      L"invoice.pdf.exe", L"a.iso", L"a.vhdx", L"a.settingcontent-ms",
      L"a.py",   L"a.rdp",  L"a.chm",  L"a.appinstaller"};
  for (const wchar_t* name : dangerous) {
    std::string label = "dangerous: ";
    for (const wchar_t* c = name; *c; ++c) label += static_cast<char>(*c);
    Check(IsDangerous(name), label.c_str());
  }
  const wchar_t* harmless[] = {L"a.txt",  L"a.pdf",  L"photo.jpg",
                               L"a.docx", L"a.zip",  L"a.mp4",
                               L"README", L"C:\\dir.exe\\notes.txt",
                               L"a.exe.txt"};
  for (const wchar_t* name : harmless) {
    std::string label = "not dangerous: ";
    for (const wchar_t* c = name; *c; ++c) label += static_cast<char>(*c);
    Check(!IsDangerous(name), label.c_str());
  }
  // The system's own judgement agrees on the classic programs (so the
  // list is a fallback, not the only line).
  Check(::AssocIsDangerous(L".exe") != FALSE, "AssocIsDangerous(.exe)");
  Check(::AssocIsDangerous(L".txt") == FALSE, "!AssocIsDangerous(.txt)");
  Check(!IsListedProgram(L"a.txt"), "list: .txt not listed");

  // A default program: built-in types have one (zip: Explorer's compressed
  // folders), a made-up type has none (ShellExecuteEx would start the
  // system's picker instead of failing).
  Check(HasDefaultProgram(L"C:\\x\\a.zip"), "default program: .zip");
  Check(!HasDefaultProgram(L"C:\\x\\a.fbnoapp-7c1d"),
        "no default program: made-up type");
  Check(!HasDefaultProgram(L"C:\\x\\README"), "no default program: no type");

  // The mark: written, read back, replaces an older one, leaves the
  // content alone; a missing file is an error, not a crash.
  const std::wstring dir = TempDir();
  const std::wstring file = dir + L"\\received.txt";
  WriteFile(file, "hello");
  Check(!ReadZoneIdentifier(file).has_value(), "no mark at first");
  Check(MarkFromInternet(file) == ERROR_SUCCESS, "mark written");
  auto mark = ReadZoneIdentifier(file);
  Check(mark && *mark == kZoneIdentifier, "mark is ZoneId=3");
  WriteFile(file + L":Zone.Identifier", "[ZoneTransfer]\r\nZoneId=0\r\n");
  Check(MarkFromInternet(file) == ERROR_SUCCESS, "mark rewritten");
  mark = ReadZoneIdentifier(file);
  Check(mark && *mark == kZoneIdentifier, "older mark replaced");
  HANDLE f = ::CreateFileW(file.c_str(), GENERIC_READ, FILE_SHARE_READ,
                           nullptr, OPEN_EXISTING, 0, nullptr);
  char buf[16] = {};
  DWORD n = 0;
  ::ReadFile(f, buf, sizeof(buf) - 1, &n, nullptr);
  ::CloseHandle(f);
  Check(std::string(buf, n) == "hello", "content unchanged");
  Check(MarkFromInternet(dir + L"\\missing\\x.txt") != ERROR_SUCCESS,
        "missing file: error returned");

  ::DeleteFileW(file.c_str());
  ::RemoveDirectoryW(dir.c_str());
  std::printf("%s (%d failed)\n", failures ? "FAILED" : "PASSED", failures);
  return failures ? 1 : 0;
}
