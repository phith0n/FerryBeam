#ifndef RUNNER_FILE_SAFETY_H_
#define RUNNER_FILE_SAFETY_H_

#include <windows.h>

#include <optional>
#include <string>

// How FerryBeam keeps files that came from other devices from being run by
// accident on Windows (docs/development/app.md, "Received files: preview,
// export and clipboard"). No Flutter here, so that
// windows/runner/test/file_safety_test.cpp can test it on its own
// (tool/test_windows_native.ps1).

namespace file_safety {

// Contents of the Zone.Identifier stream: the "Mark of the Web" for the
// Internet zone, as browsers write it (without the optional URLs).
inline constexpr char kZoneIdentifier[] = "[ZoneTransfer]\r\nZoneId=3\r\n";

// True when opening [path] with its default program would run code rather
// than show a document: the system's own judgement (AssocIsDangerous, which
// covers the built-in high-risk list and types the registry marks as
// always unsafe) or FerryBeam's list (IsListedProgram).
bool IsDangerous(const std::wstring& path);

// FerryBeam's own list of extensions Windows runs, or hands to a script host
// or installer, when the file is opened (the same list as
// lib/ui/files/file_kind.dart). A fallback for when the system's judgement
// misses one (for example a type whose registration was changed).
bool IsListedProgram(const std::wstring& path);

// True when the file's type has a default program (a classic one or a
// Store app). Without one, Windows 11's ShellExecuteEx does not fail even
// with SEE_MASK_FLAG_NO_UI: it starts the system's "How do you want to open
// this file?" picker (OpenWith.exe), and with SEE_MASK_NOASYNC it can hold
// the calling (UI) thread for half a minute. Measured on Windows 11.
bool HasDefaultProgram(const std::wstring& path);

// Writes `<path>:Zone.Identifier` = kZoneIdentifier. Returns ERROR_SUCCESS
// or the Windows error (e.g. ERROR_INVALID_PARAMETER / ERROR_INVALID_NAME on
// FAT32 or exFAT, which have no alternate data streams).
//
// Never use it on a file inside FerryBeam's storage: writing a stream
// changes the file's modification time, and the core then no longer trusts
// its copy. The core marks received files itself, before it records the
// time (crates/ferrybeam-core/src/quarantine.rs).
DWORD MarkFromInternet(const std::wstring& path);

// The Zone.Identifier stream's contents, if there is one.
std::optional<std::string> ReadZoneIdentifier(const std::wstring& path);

}  // namespace file_safety

#endif  // RUNNER_FILE_SAFETY_H_
