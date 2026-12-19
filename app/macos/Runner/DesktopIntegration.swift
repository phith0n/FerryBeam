import Cocoa
import FlutterMacOS
import ServiceManagement
import UserNotifications

/// The macOS side of the `app.ferrybeam/desktop` channel, the counterpart of
/// `windows/runner/desktop_integration.cpp`: menu bar icon, closing the
/// window keeps FerryBeam running, single instance, login item,
/// notifications, where the node lives (data directory, downloads,
/// device name, key-encryption key from the keychain), what can be done
/// with received files (`ReceivedFiles.swift`), and installing an update in
/// place (`AppUpdater.swift`).
final class DesktopIntegration: NSObject, UNUserNotificationCenterDelegate {
  private let window: NSWindow
  private let channel: FlutterMethodChannel
  private var statusItem: NSStatusItem?
  private var showLabel = "Show FerryBeam"
  private var quitLabel = "Quit FerryBeam"
  private var tooltip = "FerryBeam"
  private var settingsLabel = "Settings…"
  private var fileMenuLabel = "File"
  private var closeWindowLabel = "Close Window"
  private weak var settingsItem: NSMenuItem?
  private weak var fileMenuItem: NSMenuItem?
  private weak var closeWindowItem: NSMenuItem?
  private var notificationsAuthorized: Bool?
  /// A notification tap that came before Dart asked (`takeNotificationTap`),
  /// e.g. the one that launched FerryBeam.
  private var pendingTap: String?
  /// True once Dart has called `takeNotificationTap`; later taps are pushed.
  private var tapListening = false
  /// Received files: Quick Look, open with, save as, drag out.
  let files: ReceivedFiles
  /// Updates with Sparkle; created here, started on first use.
  private let updater = AppUpdater()

  /// Another FerryBeam process was already running when this one started.
  let otherInstanceAtLaunch: NSRunningApplication?
  /// Started hidden: `--minimized`, or opened as a login item.
  let startHidden: Bool
  private var instanceClaimed = false

  init(window: NSWindow, messenger: FlutterBinaryMessenger, startHidden: Bool) {
    self.window = window
    self.startHidden = startHidden
    files = ReceivedFiles(window: window)
    let me = NSRunningApplication.current
    otherInstanceAtLaunch = NSRunningApplication.runningApplications(
      withBundleIdentifier: Bundle.main.bundleIdentifier ?? "app.ferrybeam"
    ).first {
      $0.processIdentifier != me.processIdentifier && !$0.isTerminated
        && Self.isGenuineFerryBeam(pid: $0.processIdentifier)
    }
    channel = FlutterMethodChannel(name: "app.ferrybeam/desktop", binaryMessenger: messenger)
    super.init()
    channel.setMethodCallHandler { [weak self] call, result in
      self?.handle(call, result: result)
    }
    UNUserNotificationCenter.current().delegate = self
    addStatusItem()
    // A second FerryBeam asks the running one to show its window (its own
    // window may be closed, so activating the app alone shows nothing).
    // Anyone can post this; all it does is show the window.
    DistributedNotificationCenter.default().addObserver(
      self, selector: #selector(showRequested), name: Self.showRequest, object: nil)
  }

  /// Per bundle identifier, so the real app and the test-hooks build
  /// (app.ferrybeam.dev) never bring each other's window forward.
  private static let showRequest = Notification.Name(
    (Bundle.main.bundleIdentifier ?? "app.ferrybeam") + ".show-window")

  /// A running process only counts as "another FerryBeam" when its code
  /// satisfies this build's own designated requirement (same identifier,
  /// same signing certificate). Anything can claim our bundle identifier;
  /// an impostor must not make FerryBeam hand over and exit. When in doubt,
  /// it does not count, and the core's data-directory lock still keeps two
  /// processes off one directory.
  private static func isGenuineFerryBeam(pid: pid_t) -> Bool {
    guard let me = try? OwnSignature.current() else { return false }
    var code: SecCode?
    let attributes = [kSecGuestAttributePid: NSNumber(value: pid)] as CFDictionary
    guard SecCodeCopyGuestWithAttributes(nil, attributes, [], &code) == errSecSuccess,
      let code = code
    else { return false }
    return SecCodeCheckValidity(code, [], me.requirement) == errSecSuccess
  }

  @objc private func showRequested() {
    DispatchQueue.main.async { self.showWindow() }
  }

  /// Whether the window may be shown right away. With another instance
  /// running it waits for `claimInstance` from Dart.
  var showWindowAtLaunch: Bool { !startHidden && otherInstanceAtLaunch == nil }

  // MARK: Window

  func showWindow() {
    NSApp.activate(ignoringOtherApps: true)
    window.makeKeyAndOrderFront(nil)
  }

  func quit() {
    NSApp.terminate(nil)
  }

  // MARK: Menu bar icon

  private func addStatusItem() {
    let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
    if let button = item.button {
      button.image = Self.menuBarImage()
      button.toolTip = tooltip
    }
    statusItem = item
    rebuildMenu()
  }

  private func rebuildMenu() {
    let menu = NSMenu()
    let show = NSMenuItem(title: showLabel, action: #selector(menuShow), keyEquivalent: "")
    show.target = self
    menu.addItem(show)
    menu.addItem(.separator())
    let quit = NSMenuItem(title: quitLabel, action: #selector(menuQuit), keyEquivalent: "q")
    quit.target = self
    menu.addItem(quit)
    statusItem?.menu = menu
    statusItem?.button?.toolTip = tooltip
  }

  /// The app icon's glyph (two points joined by a beam) as a template
  /// image, so the menu bar tints it for light and dark mode.
  private static func menuBarImage() -> NSImage {
    let image = NSImage(size: NSSize(width: 18, height: 18), flipped: false) { _ in
      let a = NSPoint(x: 4.5, y: 5.5)
      let b = NSPoint(x: 13.5, y: 12.5)
      let beam = NSBezierPath()
      beam.move(to: a)
      beam.line(to: b)
      beam.lineWidth = 1.6
      beam.lineCapStyle = .round
      NSColor.black.setStroke()
      beam.stroke()
      NSColor.black.setFill()
      NSBezierPath(ovalIn: NSRect(x: a.x - 2.4, y: a.y - 2.4, width: 4.8, height: 4.8)).fill()
      let far = NSBezierPath(ovalIn: NSRect(x: b.x - 2.4, y: b.y - 2.4, width: 4.8, height: 4.8))
      far.lineWidth = 1.4
      far.stroke()
      return true
    }
    image.isTemplate = true
    image.accessibilityDescription = "FerryBeam"
    return image
  }

  @objc private func menuShow() { showWindow() }
  @objc private func menuQuit() { quit() }

  // MARK: App menu

  /// Called once the main menu (MainMenu.xib) is loaded. The app menu's
  /// "Settings…" (Command-comma) opens FerryBeam's settings page, and a
  /// File menu gets "Close Window" (Command-W), which hides the window like
  /// its close button: FerryBeam keeps running in the menu bar. The
  /// standard items (About, Services, Hide, Quit…) stay as they are.
  func installAppMenuItems() {
    guard let main = NSApp.mainMenu else { return }
    if let appMenu = main.items.first?.submenu,
      let item = appMenu.items.first(where: { $0.keyEquivalent == "," })
    {
      item.target = self
      item.action = #selector(menuSettings)
      settingsItem = item
    }
    if fileMenuItem == nil {
      let file = NSMenuItem(title: fileMenuLabel, action: nil, keyEquivalent: "")
      let submenu = NSMenu(title: fileMenuLabel)
      // Sent to the key window (nil target), like every app's Close.
      let close = NSMenuItem(
        title: closeWindowLabel, action: #selector(NSWindow.performClose(_:)), keyEquivalent: "w")
      submenu.addItem(close)
      file.submenu = submenu
      main.insertItem(file, at: min(1, main.items.count))
      fileMenuItem = file
      closeWindowItem = close
    }
    applyMenuLabels()
  }

  private func applyMenuLabels() {
    settingsItem?.title = settingsLabel
    fileMenuItem?.title = fileMenuLabel
    fileMenuItem?.submenu?.title = fileMenuLabel
    closeWindowItem?.title = closeWindowLabel
  }

  @objc private func menuSettings() {
    showWindow()
    channel.invokeMethod("openSettings", arguments: nil)
  }

  // MARK: Channel

  private func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    if files.handle(call, result: result) { return }
    switch call.method {
    case "claimInstance":
      let separate = (call.arguments as? [String: Any])?["separate"] as? Bool ?? false
      result(claimInstance(separateNode: separate))
    case "nodeEnvironment":
      // Keychain calls can block (e.g. while the keychain daemon starts);
      // keep them off the main thread.
      DispatchQueue.global(qos: .userInitiated).async {
        let env = Self.nodeEnvironment()
        DispatchQueue.main.async { result(env) }
      }
    case "notify":
      let args = call.arguments as? [String: Any] ?? [:]
      notify(
        id: args["id"] as? Int ?? 1,
        title: args["title"] as? String ?? "FerryBeam",
        body: args["body"] as? String ?? "",
        important: args["important"] as? Bool ?? false,
        target: args["target"] as? String)
      result(nil)
    case "takeNotificationTap":
      tapListening = true
      result(pendingTap)
      pendingTap = nil
    case "configureTray":
      let args = call.arguments as? [String: Any] ?? [:]
      showLabel = args["show"] as? String ?? showLabel
      quitLabel = args["quit"] as? String ?? quitLabel
      tooltip = args["tooltip"] as? String ?? tooltip
      settingsLabel = args["settings"] as? String ?? settingsLabel
      fileMenuLabel = args["fileMenu"] as? String ?? fileMenuLabel
      closeWindowLabel = args["closeWindow"] as? String ?? closeWindowLabel
      rebuildMenu()
      applyMenuLabels()
      result(nil)
    case "getAutostart":
      result(Self.autostartEnabled())
    case "setAutostart":
      guard let enabled = call.arguments as? Bool else {
        result(FlutterError(code: "bad_args", message: "setAutostart expects a bool", details: nil))
        return
      }
      do {
        try Self.setAutostart(enabled)
        result(nil)
      } catch {
        result(FlutterError(code: "login_item", message: "\(error)", details: nil))
      }
    case "canSelfUpdate":
      result(updater.canSelfUpdate)
    case "updateApp":
      // Answered when Sparkle's cycle ends; never if it quits the app to
      // install the update.
      let feedURL = (call.arguments as? [String: Any])?["feedUrl"] as? String
      updater.update(feedURL: feedURL, result: result)
    case "quit":
      result(nil)
      // Let the reply reach Dart before the engine goes away.
      DispatchQueue.main.async { self.quit() }
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  /// Single instance. Dart calls this before it starts the node, saying
  /// whether this process runs a separate node from its own data directory
  /// (`--data-dir`, honoured only by builds with test hooks: in other builds
  /// Dart always says false). Otherwise a second FerryBeam brings the first
  /// one forward and exits. Returns whether this process should carry on.
  private func claimInstance(separateNode: Bool) -> Bool {
    if instanceClaimed { return true }
    NSLog("FerryBeam: instance claim (separate node: %@)", separateNode ? "yes" : "no")
    if let other = otherInstanceAtLaunch, !other.isTerminated, !separateNode {
      NSLog("FerryBeam: already running (pid %d); handing over", other.processIdentifier)
      DistributedNotificationCenter.default().postNotificationName(
        Self.showRequest, object: nil, userInfo: nil, deliverImmediately: true)
      other.activate(options: [.activateAllWindows])
      // Nothing has started in this process yet. NSApp.terminate would wait
      // for Flutter's exit handshake, so leave directly.
      DispatchQueue.main.async { exit(0) }
      return false
    }
    instanceClaimed = true
    if otherInstanceAtLaunch != nil && !startHidden {
      window.center()
      showWindow()
    }
    return true
  }

  // MARK: Where the node lives

  /// Data directory `~/Library/Application Support/FerryBeam` (`FerryBeam-dev`
  /// in the hooks build; received files live inside it), the computer's
  /// name as the device name, and
  /// the key-encryption key. `keyEncryptionKey` is missing (and
  /// `keychainError` says why) when the keychain refused; Rust then refuses
  /// to start rather than store the identity key unprotected.
  private static func nodeEnvironment() -> [String: Any?] {
    let fm = FileManager.default
    let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
    let folder = directoryName()
    var env: [String: Any?] = [
      "dataDir": support.appendingPathComponent(folder, isDirectory: true).path,
      "deviceName": Host.current().localizedName ?? ProcessInfo.processInfo.hostName,
    ]
    do {
      env["keyEncryptionKey"] = FlutterStandardTypedData(bytes: try KeyVault.keyEncryptionKey())
    } catch {
      NSLog("FerryBeam: keychain unavailable: %@", "\(error)")
      env["keychainError"] = "\(error)"
    }
    return env
  }

  /// The folder name under Application Support: "FerryBeam",
  /// "FerryBeam-dev" in the test-hooks build (FBDirectoryName in
  /// Info.plist). When that is missing or not a plain name, it is derived
  /// from the bundle identifier, so a misconfigured build of anything but
  /// the real app never lands in the real app's folders.
  private static func directoryName() -> String {
    let bundleID = Bundle.main.bundleIdentifier ?? ""
    let configured = Bundle.main.object(forInfoDictionaryKey: "FBDirectoryName") as? String ?? ""
    if isPlainName(configured) { return configured }
    if bundleID == "app.ferrybeam" { return "FerryBeam" }
    let derived = "FerryBeam-" + (bundleID.isEmpty ? "unknown" : bundleID)
    return isPlainName(derived) ? derived : "FerryBeam-unknown"
  }

  /// One path component: not empty, not "." or "..", no "/" or NUL, not
  /// starting with "." (no hidden or relative names).
  private static func isPlainName(_ name: String) -> Bool {
    !name.isEmpty && !name.hasPrefix(".") && !name.contains("/") && !name.contains("\u{0}")
      && !name.contains("..")
  }

  // MARK: Login item

  private static func autostartEnabled() -> Bool {
    if #available(macOS 13.0, *) {
      return SMAppService.mainApp.status == .enabled
    }
    return false
  }

  private static func setAutostart(_ enabled: Bool) throws {
    guard #available(macOS 13.0, *) else { return }
    if enabled {
      try SMAppService.mainApp.register()
    } else {
      try SMAppService.mainApp.unregister()
    }
  }

  // MARK: Notifications

  /// Asks for permission the first time there is something to show, not at
  /// first launch.
  private func notify(id: Int, title: String, body: String, important: Bool, target: String?) {
    let center = UNUserNotificationCenter.current()
    let post = {
      let content = UNMutableNotificationContent()
      content.title = title
      content.body = body
      // The conversation a tap opens (`didReceive` below).
      if let target = target { content.userInfo = [Self.tapTargetKey: target] }
      if important { content.sound = .default }
      center.add(
        UNNotificationRequest(identifier: "fb-\(id)", content: content, trigger: nil)
      ) { error in
        if let error = error { NSLog("FerryBeam: notification not shown: %@", "\(error)") }
      }
    }
    if notificationsAuthorized == true {
      post()
      return
    }
    center.requestAuthorization(options: [.alert, .sound]) { granted, _ in
      DispatchQueue.main.async {
        self.notificationsAuthorized = granted
        if granted { post() }
      }
    }
  }

  private static let tapTargetKey = "target"

  /// A tap on one of FerryBeam's notifications (only the app's own reach
  /// this delegate): brings the window forward and hands the conversation
  /// to Dart, which opens it only if it is one it knows. A tap that launched
  /// FerryBeam arrives before Dart listens and waits for
  /// `takeNotificationTap`.
  func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    let target =
      response.notification.request.content.userInfo[Self.tapTargetKey] as? String
    DispatchQueue.main.async {
      self.showWindow()
      guard let target = target, !target.isEmpty, target.count <= 80 else { return }
      if self.tapListening {
        self.channel.invokeMethod("notificationTapped", arguments: ["target": target])
      } else {
        self.pendingTap = target
      }
    }
    completionHandler()
  }
}
