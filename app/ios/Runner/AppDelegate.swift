import Flutter
import UIKit
import UserNotifications

@main
@objc class AppDelegate: FlutterAppDelegate, FlutterImplicitEngineDelegate {
  private let networkWatcher = NetworkWatcher()

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    networkWatcher.start()
    // Kept in memory until the node opens its log.
    FbLog.info("launched (\(Self.launchReason(launchOptions)))")
    // Set before launching finishes, so the tap that launched FerryBeam is
    // delivered too (NotificationTaps in PhoneIntegration.swift).
    UNUserNotificationCenter.current().delegate = self
    NotificationCenter.default.addObserver(
      forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.networkWatcher.poke() }
    #if FB_DEV_FLAVOR
      // Test-hooks build only: keep the phone from auto-locking while
      // FerryBeam Dev is in front, so a slow scripted transfer is not cut
      // short by suspension. The real app never does this.
      let center = NotificationCenter.default
      center.addObserver(
        forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main
      ) { _ in UIApplication.shared.isIdleTimerDisabled = true }
      center.addObserver(
        forName: UIApplication.willResignActiveNotification, object: nil, queue: .main
      ) { _ in UIApplication.shared.isIdleTimerDisabled = false }
    #endif
    return super.application(application, didFinishLaunchingWithOptions: launchOptions)
  }

  // MARK: Push (PushSupport.swift)

  override func application(
    _ application: UIApplication,
    didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data
  ) {
    PushRegistrar.shared.registered(deviceToken)
  }

  override func application(
    _ application: UIApplication,
    didFailToRegisterForRemoteNotificationsWithError error: Error
  ) {
    PushRegistrar.shared.failed(error)
  }

  /// A background push: another device asked this one to come online
  /// (`wake`, e.g. to fetch a file it sent). If FerryBeam was suspended it
  /// now runs for a few seconds; the core re-checks its connections at once
  /// and the normal sync does the rest. Alert pushes (`mail`) do not come
  /// here: the notification service extension shows them.
  override func application(
    _ application: UIApplication,
    didReceiveRemoteNotification userInfo: [AnyHashable: Any],
    fetchCompletionHandler completionHandler: @escaping (UIBackgroundFetchResult) -> Void
  ) {
    guard userInfo["t"] as? String == "wake" else {
      completionHandler(.noData)
      return
    }
    // `from` is a device id; the log keeps its first 8 characters.
    let from = userInfo["from"] as? String ?? "?"
    let state = application.applicationState == .background ? "background" : "foreground"
    FbLog.info("wake push received (from \(from), app in \(state))")
    networkWatcher.poke()
    // Time for a connection to come up; iOS allows about 30 seconds.
    DispatchQueue.main.asyncAfter(deadline: .now() + 20) { completionHandler(.newData) }
  }

  /// Why iOS started FerryBeam: tapped by the user, or in the background
  /// for a push or Bluetooth.
  private static func launchReason(_ options: [UIApplication.LaunchOptionsKey: Any]?) -> String {
    guard let options else { return "by the user" }
    if options[.remoteNotification] != nil { return "by a push" }
    if options[.bluetoothCentrals] != nil || options[.bluetoothPeripherals] != nil {
      return "by Bluetooth"
    }
    if options[.url] != nil { return "to open a link" }
    return "with options \(options.keys.map { $0.rawValue }.sorted())"
  }

  // FerryBeam only notifies while it is not in front (Dart checks); one
  // that lands just as it comes forward is not shown as a banner.
  override func userNotificationCenter(
    _ center: UNUserNotificationCenter, willPresent notification: UNNotification,
    withCompletionHandler completionHandler:
      @escaping (UNNotificationPresentationOptions) -> Void
  ) {
    completionHandler([])
  }

  override func userNotificationCenter(
    _ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse,
    withCompletionHandler completionHandler: @escaping () -> Void
  ) {
    let userInfo = response.notification.request.content.userInfo
    DispatchQueue.main.async { NotificationTaps.shared.tapped(userInfo) }
    completionHandler()
  }

  func didInitializeImplicitFlutterEngine(_ engineBridge: FlutterImplicitEngineBridge) {
    GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)
    if let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "FerryBeamPhone") {
      PhoneIntegration.register(with: registrar)
    }
    if let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "FerryBeamBle") {
      BleLink.register(with: registrar.messenger())
    }
  }
}
