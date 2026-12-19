#include <flutter/dart_project.h>
#include <flutter/flutter_view_controller.h>
#include <windows.h>

#include "desktop_integration.h"
#include "flutter_window.h"
#include "utils.h"

int APIENTRY wWinMain(_In_ HINSTANCE instance, _In_opt_ HINSTANCE prev,
                      _In_ wchar_t *command_line, _In_ int show_command) {
  // Single instance: a second launch only brings the first one forward.
  if (DesktopIntegration::HandOverToRunningInstance()) {
    return EXIT_SUCCESS;
  }

  // Attach to console when present (e.g., 'flutter run') or create a
  // new console when running with a debugger.
  if (!::AttachConsole(ATTACH_PARENT_PROCESS) && ::IsDebuggerPresent()) {
    CreateAndAttachConsole();
  }

  // Initialize COM, so that it is available for use in the library and/or
  // plugins.
  ::CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);

  flutter::DartProject project(L"data");

  std::vector<std::string> command_line_arguments =
      GetCommandLineArguments();

  bool start_hidden = false;
  // Logical size of the window; `--window=420x800` overrides it (used to
  // look at the phone layout on a desktop).
  int width = 1080;
  int height = 720;
  for (const std::string& argument : command_line_arguments) {
    if (argument == "--minimized") {
      start_hidden = true;
    } else if (argument.rfind("--window=", 0) == 0) {
      int w = 0;
      int h = 0;
      if (sscanf_s(argument.c_str() + 9, "%dx%d", &w, &h) == 2 && w >= 320 &&
          h >= 320) {
        width = w;
        height = h;
      }
    }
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

  ::CoUninitialize();
  return EXIT_SUCCESS;
}
