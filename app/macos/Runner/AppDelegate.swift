import Cocoa
import FlutterMacOS

@main
class AppDelegate: FlutterAppDelegate {
  private let networkWatcher = NetworkWatcher()

  private var desktop: DesktopIntegration? {
    (mainFlutterWindow as? MainFlutterWindow)?.desktop
  }

  override func applicationDidFinishLaunching(_ notification: Notification) {
    // FlutterAppDelegate does not implement this one; no super call.
    networkWatcher.start()
    desktop?.installAppMenuItems()
    // The window is not visible at launch (MainMenu.xib). It stays hidden
    // for `--minimized` / a login item, and while another FerryBeam is
    // running until Dart has claimed the instance (DesktopIntegration).
    if desktop?.showWindowAtLaunch ?? true {
      mainFlutterWindow?.center()
      desktop?.showWindow() ?? mainFlutterWindow?.makeKeyAndOrderFront(nil)
    }
  }

  // Like closing to the tray on Windows: FerryBeam keeps running (and
  // receiving) with the window closed. Quit from the menu bar icon, the app
  // menu or Command-Q.
  override func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
    return false
  }

  // Clicking the Dock icon brings the window back.
  override func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool)
    -> Bool
  {
    if !flag { desktop?.showWindow() }
    return true
  }

  override func applicationSupportsSecureRestorableState(_ app: NSApplication) -> Bool {
    return true
  }
}
