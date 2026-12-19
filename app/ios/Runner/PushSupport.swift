import UIKit

/// The APNs device token for Dart (`apnsToken` on the `app.ferrybeam/ios`
/// channel, `lib/platform/ios_push.dart`).
///
/// `registerForRemoteNotifications` asks the user nothing: the token arrives
/// whether or not notifications are allowed (they are still asked for the
/// first time one is due, `PhoneIntegration.notify`). Without permission
/// the alert pushes are simply not shown; the server sending them costs
/// nothing here.
///
/// The answer: `{"token": "<hex>", "sandbox": Bool, "topic": "<bundle id>"}`,
/// or nil when iOS gives no token (no network for the first registration,
/// or a simulator without APNs) within a minute.
final class PushRegistrar {
  static let shared = PushRegistrar()

  private var waiting: [([String: Any]?) -> Void] = []
  private var timeout: DispatchWorkItem?

  /// Main thread.
  func token(_ done: @escaping ([String: Any]?) -> Void) {
    waiting.append(done)
    guard waiting.count == 1 else { return }
    UIApplication.shared.registerForRemoteNotifications()
    let timeout = DispatchWorkItem { [weak self] in
      FbLog.warn("no APNs token within a minute")
      self?.finish(nil)
    }
    self.timeout = timeout
    DispatchQueue.main.asyncAfter(deadline: .now() + 60, execute: timeout)
  }

  /// `AppDelegate`, main thread.
  func registered(_ deviceToken: Data) {
    guard let topic = Bundle.main.bundleIdentifier else {
      finish(nil)
      return
    }
    FbLog.info("APNs token received (sandbox: \(Self.sandbox))")
    finish([
      "token": deviceToken.map { String(format: "%02x", $0) }.joined(),
      "sandbox": Self.sandbox,
      "topic": topic,
    ])
  }

  /// `AppDelegate`, main thread.
  func failed(_ error: Error) {
    FbLog.warn("no APNs token: \(error.localizedDescription)")
    finish(nil)
  }

  private func finish(_ answer: [String: Any]?) {
    timeout?.cancel()
    timeout = nil
    let waiting = self.waiting
    self.waiting = []
    for done in waiting { done(answer) }
  }

  /// Whether this build's token belongs to APNs' development environment.
  /// The signing profile says so (`aps-environment` in the
  /// `embedded.mobileprovision` Xcode puts into development and ad hoc
  /// builds); App Store builds carry no profile and use production. The
  /// simulator talks to the development environment.
  static let sandbox: Bool = {
    #if targetEnvironment(simulator)
      return true
    #else
      guard
        let url = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision"),
        let raw = try? Data(contentsOf: url),
        // The profile is a CMS envelope around a plain XML property list.
        let start = raw.range(of: Data("<?xml".utf8)),
        let end = raw.range(of: Data("</plist>".utf8), in: start.lowerBound..<raw.endIndex),
        let plist = try? PropertyListSerialization.propertyList(
          from: raw.subdata(in: start.lowerBound..<end.upperBound), format: nil)
          as? [String: Any],
        let entitlements = plist["Entitlements"] as? [String: Any]
      else { return false }
      return entitlements["aps-environment"] as? String == "development"
    #endif
  }()
}
