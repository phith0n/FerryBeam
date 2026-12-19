import Flutter
import UIKit
import UserNotifications

/// The `app.ferrybeam/ios` channel (`lib/platform/real_platform_services.dart`),
/// the iOS counterpart of `MainActivity.kt` on Android and
/// `DesktopIntegration.swift` on macOS:
///
/// * `nodeEnvironment`: data directory, download directory, device name and
///   the key-encryption key from the keychain (`KeyVault.swift`).
/// * `pickPhotos`, `pickFiles`: the photo picker or the document picker
///   (`FilePicker.swift`); `preparePhotos`: picked photos made smaller
///   before sending (`PhotoPreparer`, same file).
/// * `notify`: a local notification (only sent while FerryBeam is not in
///   front; permission is asked the first time, not at first launch).
/// * `takeNotificationTap` / `notificationTapped`: a tap on one of them
///   opens its conversation (`NotificationTaps`).
/// * `setTransfersActive`: whether files are moving, which decides how long
///   FerryBeam asks iOS for time after going to the background
///   (`BackgroundTime`).
/// * `setFilesRoot`, `previewFile`, `openWith`, `saveToPhone`:
///   received files (`ReceivedFiles.swift`).
/// * `copyImage`: a picture (PNG bytes) onto the general pasteboard.
/// * `takeInitialShare` / `onShare`: what was shared to FerryBeam from
///   another app through the share extension (`SharedItems.swift`).
/// * `apnsToken`, `setNotificationKeys`: push (`PushSupport.swift`).
/// * `launchArgs`: the process arguments, only in the `dev` flavor (test
///   hooks); compiled out of the real app.
final class PhoneIntegration: NSObject, FlutterPlugin {
  private let registrar: FlutterPluginRegistrar
  private let picker = FilePicker()
  private let files = ReceivedFiles()
  private let background = BackgroundTime()
  private let shared = SharedItems()
  private var notificationsAuthorized: Bool?

  private init(registrar: FlutterPluginRegistrar) {
    self.registrar = registrar
    super.init()
    UNUserNotificationCenter.current().setNotificationCategories([Self.itemCategory])
  }

  /// Every FerryBeam notification is in this category. When the user has
  /// set notification previews to be hidden (Settings > Notifications >
  /// Show Previews, e.g. "When Unlocked"), iOS shows this placeholder
  /// instead of the title and text, which can contain a file name or a
  /// message. No setting of our own: the system choice decides.
  private static let itemCategory = UNNotificationCategory(
    identifier: "app.ferrybeam.item", actions: [], intentIdentifiers: [],
    hiddenPreviewsBodyPlaceholder: NSLocalizedString("notify.hidden", comment: ""),
    options: [])

  private var channel: FlutterMethodChannel?

  static func register(with registrar: FlutterPluginRegistrar) {
    let channel = FlutterMethodChannel(
      name: "app.ferrybeam/ios", binaryMessenger: registrar.messenger())
    let instance = PhoneIntegration(registrar: registrar)
    instance.channel = channel
    registrar.addMethodCallDelegate(instance, channel: channel)
  }

  func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    switch call.method {
    case "takeNotificationTap":
      result(
        NotificationTaps.shared.listen { [weak self] target in
          self?.channel?.invokeMethod("notificationTapped", arguments: ["target": target])
        })
    case "takeInitialShare":
      shared.listen(
        { [weak self] share in self?.channel?.invokeMethod("onShare", arguments: share) },
        result: result)
    case "launchArgs":
      #if FB_DEV_FLAVOR
        // `xcrun devicectl device process launch ... app.ferrybeam.dev -- ARGS`
        // (devicectl passes the `--` on). `home` is the data container, which
        // relative test paths are resolved against; `$HOME` is not set for
        // iOS apps.
        var args = Array(ProcessInfo.processInfo.arguments.dropFirst())
        if args.first == "--" { args.removeFirst() }
        result(["args": args, "home": NSHomeDirectory()])
      #else
        result(nil)
      #endif
    case "nodeEnvironment":
      let deviceName = UIDevice.current.name
      // Keychain calls can block; keep them off the main thread.
      DispatchQueue.global(qos: .userInitiated).async {
        let env = Self.nodeEnvironment(deviceName: deviceName)
        DispatchQueue.main.async { result(env) }
      }
    case "pickPhotos", "pickFiles":
      // Arguments, if any, are not used: the menu is Dart's.
      guard let presenter = topPresenter() else {
        result([String]())
        return
      }
      if call.method == "pickPhotos" {
        picker.pickPhotos(from: presenter) { paths in result(paths) }
      } else {
        picker.pickFiles(from: presenter) { paths in result(paths) }
      }
    case "preparePhotos":
      guard let paths = (call.arguments as? [String: Any])?["paths"] as? [String] else {
        result(FlutterError(code: "invalid_argument", message: "paths missing", details: nil))
        return
      }
      PhotoPreparer.prepare(paths) { prepared in result(prepared) }
    case "notify":
      let args = call.arguments as? [String: Any] ?? [:]
      notify(
        id: args["id"] as? Int ?? 1,
        title: args["title"] as? String ?? "FerryBeam",
        body: args["body"] as? String ?? "",
        important: args["important"] as? Bool ?? false,
        target: args["target"] as? String)
      result(nil)
    case "requestNotificationPermission":
      // Asked once the first device is paired (docs/development/app.md): iOS
      // shows its question only the first time; later calls just answer.
      UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound]) {
        granted, _ in
        DispatchQueue.main.async {
          self.notificationsAuthorized = granted
          result(granted)
        }
      }
    case "apnsToken":
      PushRegistrar.shared.token { result($0) }
    case "setNotificationKeys":
      let args = call.arguments as? [String: Any] ?? [:]
      guard let me = args["me"] as? String,
        let key = (args["key"] as? FlutterStandardTypedData)?.data,
        let names = args["names"] as? [String: String]
      else {
        result(FlutterError(code: "invalid_argument", message: "bad keys", details: nil))
        return
      }
      // Keychain calls can block; keep them off the main thread.
      DispatchQueue.global(qos: .utility).async {
        let error = NotificationKeyStore.save(me: me, openKey: key, names: names)
        DispatchQueue.main.async {
          result(
            error.map { FlutterError(code: "keychain", message: $0, details: nil) })
        }
      }
    case "setFilesRoot":
      files.setRoot((call.arguments as? [String: Any])?["root"] as? String ?? "")
      result(nil)
    case "previewFile", "openWith", "saveToPhone":
      let args = call.arguments as? [String: Any] ?? [:]
      guard let url = files.checked(args["path"] as? String), let presenter = topPresenter() else {
        if call.method == "saveToPhone" {
          result(FlutterError(code: "refused", message: "not a received file", details: nil))
        } else {
          result("failed")
        }
        return
      }
      switch call.method {
      case "previewFile":
        result(files.preview(url, from: presenter))
      case "openWith":
        files.openWith(url, from: presenter)
        result("opened")
      default:
        files.save(url, kind: args["kind"] as? String ?? "file", from: presenter) { outcome in
          switch outcome {
          case .success(let destination): result(destination)
          case .failure(let error):
            result(FlutterError(code: "save_failed", message: "\(error)", details: nil))
          }
        }
      }
    case "copyImage":
      // "Copy image": PNG made by Dart from whatever the file is.
      guard let png = (call.arguments as? [String: Any])?["png"] as? FlutterStandardTypedData
      else {
        result(false)
        return
      }
      UIPasteboard.general.setData(png.data, forPasteboardType: "public.png")
      result(true)
    case "setTransfersActive":
      background.setTransfersActive(call.arguments as? Bool ?? false)
      result(nil)
    case "openUrl":
      // "Update": the app's App Store page, nothing else.
      guard let text = (call.arguments as? [String: Any])?["url"] as? String,
        let url = URL(string: text), url.scheme == "https", url.host == "apps.apple.com"
      else {
        result(
          FlutterError(code: "invalid_argument", message: "not an App Store page", details: nil))
        return
      }
      UIApplication.shared.open(url, options: [:]) { ok in
        result(ok ? nil : FlutterError(code: "open_failed", message: "not opened", details: nil))
      }
    case "openLink":
      // A web address in a message: Safari, or the app that takes it.
      guard let text = (call.arguments as? [String: Any])?["url"] as? String,
        let url = URL(string: text), url.scheme == "https" || url.scheme == "http",
        !(url.host ?? "").isEmpty
      else {
        result(
          FlutterError(code: "invalid_argument", message: "not a web address", details: nil))
        return
      }
      UIApplication.shared.open(url, options: [:]) { ok in
        result(ok ? nil : FlutterError(code: "open_failed", message: "not opened", details: nil))
      }
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  /// The view controller on top, which a new sheet is presented from.
  private func topPresenter() -> UIViewController? {
    var top = registrar.viewController
    while let presented = top?.presentedViewController, !presented.isBeingDismissed {
      top = presented
    }
    return top
  }

  // MARK: Where the node lives

  /// Data in `Library/Application Support/FerryBeam` (not visible in the
  /// Files app, excluded from backups). Received files live inside it
  /// (`files/received/`, docs/architecture/file-transfer.md); the user saves copies out
  /// through Photos or "Save to Files". FerryBeam has no folder of its own
  /// in the Files app (no `UIFileSharingEnabled`).
  ///
  /// Why no backup of the data directory: the key-encryption key is
  /// `...ThisDeviceOnly` and does not move to a new phone, so a restored
  /// identity there could not be opened (`identity_key_mismatch`). Without
  /// the data in the backup a new phone simply starts as a new device.
  ///
  /// `keyEncryptionKey` is missing (and `keychainError` says why) when the
  /// keychain refused; Rust then refuses to start.
  private static func nodeEnvironment(deviceName: String) -> [String: Any?] {
    let fm = FileManager.default
    let support = fm.urls(for: .applicationSupportDirectory, in: .userDomainMask).first!
    var data = support.appendingPathComponent("FerryBeam", isDirectory: true)
    do {
      try fm.createDirectory(
        at: data, withIntermediateDirectories: true,
        attributes: [.posixPermissions: 0o700])
      var values = URLResourceValues()
      values.isExcludedFromBackup = true
      try data.setResourceValues(values)
    } catch {
      NSLog("FerryBeam: preparing the data directory: %@", "\(error)")
    }
    var env: [String: Any?] = [
      "dataDir": data.path,
      "deviceName": deviceName,
      // Where FilePicker keeps copies of picked files; Dart cleans it up
      // (lib/state/outbox.dart).
      "outboxDir": FilePicker.outboxRoot().path,
    ]
    do {
      env["keyEncryptionKey"] = FlutterStandardTypedData(bytes: try KeyVault.keyEncryptionKey())
    } catch {
      NSLog("FerryBeam: keychain unavailable: %@", "\(error)")
      env["keychainError"] = "\(error)"
    }
    return env
  }

  // MARK: Notifications

  private func notify(id: Int, title: String, body: String, important: Bool, target: String?) {
    let center = UNUserNotificationCenter.current()
    let post = {
      let content = UNMutableNotificationContent()
      content.title = title
      content.body = body
      // The conversation a tap opens (`NotificationTaps`).
      if let target = target { content.userInfo = [NotificationTaps.targetKey: target] }
      content.categoryIdentifier = Self.itemCategory.identifier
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
}

/// Taps on FerryBeam's notifications. `AppDelegate` is the notification
/// center's delegate from launch, so a tap that launched the app is caught
/// before the Flutter engine and this channel exist; it waits here until
/// Dart asks (`takeNotificationTap`), later taps are pushed to Dart as
/// `notificationTapped`. Dart opens the conversation only if it knows it.
final class NotificationTaps {
  static let shared = NotificationTaps()
  static let targetKey = "target"

  private var pending: String?
  private var deliver: ((String) -> Void)?

  /// Main thread.
  func tapped(_ userInfo: [AnyHashable: Any]) {
    guard let target = userInfo[Self.targetKey] as? String, !target.isEmpty, target.count <= 80
    else { return }
    if let deliver = deliver {
      deliver(target)
    } else {
      pending = target
    }
  }

  /// Dart listens from now on; returns the tap that came before, once.
  func listen(_ deliver: @escaping (String) -> Void) -> String? {
    self.deliver = deliver
    defer { pending = nil }
    return pending
  }
}

/// Asks iOS for a little time after FerryBeam goes to the background
/// (`beginBackgroundTask`), so a transfer in progress can finish, or at
/// least a text just sent can reach the other devices.
///
/// iOS grants roughly half a minute. When it runs out, the task is ended and
/// iOS suspends the app: transfers stop where they are, the partial file
/// (`.fbpart`) stays, and the core resumes it when FerryBeam is opened again
/// (`NetworkWatcher.poke` makes it re-check its connections at once).
/// Without active transfers the time is given back after a short grace
/// period instead of being held until it expires.
final class BackgroundTime {
  private var task: UIBackgroundTaskIdentifier = .invalid
  private var transfersActive = false
  private var pendingEnd: DispatchWorkItem?

  /// Time to finish syncing a text or a pairing that just happened.
  private static let idleGrace: TimeInterval = 5

  init() {
    let center = NotificationCenter.default
    center.addObserver(
      forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.enteredBackground() }
    center.addObserver(
      forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.end(reason: "back in the foreground") }
  }

  func setTransfersActive(_ active: Bool) {
    transfersActive = active
    guard task != .invalid else { return }
    if active {
      pendingEnd?.cancel()
      pendingEnd = nil
    } else {
      scheduleEnd(after: 2)
    }
  }

  private func enteredBackground() {
    if task == .invalid {
      task = UIApplication.shared.beginBackgroundTask(withName: "FerryBeam transfers") {
        [weak self] in
        self?.end(reason: "background time is over; transfers pause until FerryBeam is opened")
      }
      NSLog(
        "FerryBeam: in the background, %.0f s granted (transfers active: %@)",
        UIApplication.shared.backgroundTimeRemaining, transfersActive ? "yes" : "no")
    }
    if !transfersActive { scheduleEnd(after: Self.idleGrace) }
  }

  private func scheduleEnd(after seconds: TimeInterval) {
    pendingEnd?.cancel()
    let work = DispatchWorkItem { [weak self] in
      guard let self = self, !self.transfersActive else { return }
      self.end(reason: "nothing left to transfer")
    }
    pendingEnd = work
    DispatchQueue.main.asyncAfter(deadline: .now() + seconds, execute: work)
  }

  private func end(reason: String) {
    pendingEnd?.cancel()
    pendingEnd = nil
    guard task != .invalid else { return }
    NSLog("FerryBeam: ending background time (%@)", reason)
    UIApplication.shared.endBackgroundTask(task)
    task = .invalid
  }
}
