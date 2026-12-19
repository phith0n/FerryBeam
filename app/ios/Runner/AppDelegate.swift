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
