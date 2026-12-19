#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>

#include <cwchar>

#include "desktop_integration.h"
#include "flutter_window.h"
#include "utils.h"

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  // Single instance: a second launch only brings the first one forward.
  // Exception, in test-hook builds only (FB_TEST_HOOKS, see
  // runner/CMakeLists.txt): `--data-dir=PATH` (or FERRYBEAM_DATA_DIR) runs a
  // separate node from its own directory, so two instances can pair with
  // each other on one PC. The core's directory lock still stops two
  // processes from sharing one data directory.
#ifdef FB_TEST_HOOKS
  const bool separate_node =
      wcsstr(::GetCommandLineW(), L"--data-dir=") != nullptr ||
      ::GetEnvironmentVariableW(L"FERRYBEAM_DATA_DIR", nullptr, 0) > 0;
#else
  const bool separate_node = false;
#endif
  if (!separate_node && DesktopIntegration::HandOverToRunningInstance()) {
    return EXIT_SUCCESS;
  }

  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }

  // Initialize COM (single-threaded apartment), so that it is available for
  // use in the library and/or plugins; through OLE, which dragging a file
  // out of the window (SHDoDragDrop, received_files.cpp) needs.
  ::OleInitialize(nullptr);

  flutter::DartProject project(L"data");

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();

  bool start_hidden = false;
  // Logical size of the window; in test-hook builds `--window=420x800`
  // overrides it (used to look at the phone layout on a desktop).
  int width = 1080;
  int height = 720;
  for (const std::string& argument : command_line_arguments) {
    if (argument == "--minimized") {
      start_hidden = true;
    }
#ifdef FB_TEST_HOOKS
    else if (argument.rfind("--window=", 0) == 0) {
      int w = 0;
      int h = 0;
      if (sscanf_s(argument.c_str() + 9, "%dx%d", &w, &h) == 2 && w >= 320 &&
          h >= 320) {
        width = w;
        height = h;
      }
    }
#endif
  }

  project.set_dart_entrypoint_arguments(std::move(command_line_arguments));

  FlutterWindow window(project);
  window.SetStartHidden(start_hidden);
  Win32Window::Point origin(80, 60);
  Win32Window::Size size(width, height);
  if (!window.Create(DesktopIntegration::kWindowTitle, origin, size)) {
    return EXIT_FAILURE;
  }
  window.SetQuitOnClose(true);

  ::MSG msg;
  while (::GetMessage(&msg, nullptr, 0, 0)) {
    ::TranslateMessage(&msg);
    ::DispatchMessage(&msg);
  }

  ::OleUninitialize();
  return EXIT_SUCCESS;
}
