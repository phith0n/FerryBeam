import Flutter
import UIKit

@main
@objc class AppDelegate: FlutterAppDelegate, FlutterImplicitEngineDelegate {
  private let networkWatcher = NetworkWatcher()

  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    networkWatcher.start()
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

  func didInitializeImplicitFlutterEngine(_ engineBridge: FlutterImplicitEngineBridge) {
    GeneratedPluginRegistrant.register(with: engineBridge.pluginRegistry)
    if let registrar = engineBridge.pluginRegistry.registrar(forPlugin: "FerryBeamPhone") {
      PhoneIntegration.register(with: registrar)
    }
  }
}
