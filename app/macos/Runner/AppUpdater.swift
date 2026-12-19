import Cocoa
import FlutterMacOS
import Sparkle

/// Installs a newer FerryBeam in place with Sparkle, reached through
/// `canSelfUpdate` and `updateApp` on the `app.ferrybeam/desktop` channel
/// (`DesktopIntegration.swift`). FerryBeam's own check against the signed
/// `latest.json` decides whether an update is offered; Sparkle only runs
/// after the user clicked "Update": it reads the appcast (`SUFeedURL`),
/// verifies the feed and the archive with `SUPublicEDKey`, and shows its own
/// windows (found, download, install, relaunch). It never checks by itself
/// (`SUEnableAutomaticChecks` is false, and scheduled checks are refused
/// below). See docs/development/app.md ("Updates").
final class AppUpdater: NSObject, SPUUpdaterDelegate {
  private var updater: SPUUpdater?
  private var startFailed = false
  /// Test builds only: the appcast to read instead of `SUFeedURL`, for the
  /// cycle that is running.
  private var feedOverride: String?
  /// Calls waiting for the running cycle to end. Never answered when Sparkle
  /// quits the app to install; the engine goes away with them.
  private var waiting: [FlutterResult] = []

  /// This copy can be replaced where it is: not on a read-only volume (the
  /// disk image), not translocated (opened from where it was downloaded),
  /// and Sparkle started.
  var canSelfUpdate: Bool {
    let bundle = Bundle.main.bundleURL
    if bundle.path.contains("/AppTranslocation/") { return false }
    let readOnly = (try? bundle.resourceValues(forKeys: [.volumeIsReadOnlyKey]))?.volumeIsReadOnly
    if readOnly ?? true { return false }
    return startedUpdater() != nil
  }

  /// Starts a user-initiated check and answers `result` with how the cycle
  /// ended: "finished", "cancelled", "notFound" or "failed". A call while a
  /// cycle runs joins it and brings Sparkle's window forward.
  func update(feedURL: String?, result: @escaping FlutterResult) {
    guard let updater = startedUpdater() else {
      result("failed")
      return
    }
    let joining = !waiting.isEmpty || updater.sessionInProgress
    waiting.append(result)
    if !joining { feedOverride = feedURL }
    // With a session running this only brings its window forward.
    updater.checkForUpdates()
    if !joining && !updater.sessionInProgress {
      // Sparkle refused to start a session; no cycle will end.
      NSLog("FerryBeam: Sparkle did not start an update check")
      finish("failed")
    }
  }

  /// Created and started on first use, once. A failed start is logged and
  /// leaves the app updating through the browser.
  private func startedUpdater() -> SPUUpdater? {
    if let updater = updater { return updater }
    if startFailed { return nil }
    let bundle = Bundle.main
    let driver = SPUStandardUserDriver(hostBundle: bundle, delegate: nil)
    let updater = SPUUpdater(
      hostBundle: bundle, applicationBundle: bundle, userDriver: driver, delegate: self)
    do {
      try updater.start()
    } catch {
      NSLog("FerryBeam: Sparkle did not start: %@", "\(error)")
      startFailed = true
      return nil
    }
    self.updater = updater
    return updater
  }

  private func finish(_ outcome: String) {
    feedOverride = nil
    let results = waiting
    waiting = []
    for result in results { result(outcome) }
  }

  // MARK: SPUUpdaterDelegate

  @objc(feedURLStringForUpdater:)
  func feedURLString(for updater: SPUUpdater) -> String? {
    feedOverride
  }

  /// Only checks the user asked for (`checkForUpdates`); never scheduled or
  /// background ones.
  @objc(updater:mayPerformUpdateCheck:error:)
  func updater(_ updater: SPUUpdater, mayPerform updateCheck: SPUUpdateCheck) throws {
    if updateCheck != .updates {
      throw NSError(
        domain: SUSparkleErrorDomain, code: Int(SUError.incorrectAPIUsageError.rawValue),
        userInfo: [NSLocalizedDescriptionKey: "FerryBeam checks for updates itself"])
    }
  }

  @objc(updater:didFinishUpdateCycleForUpdateCheck:error:)
  func updater(
    _ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck, error: Error?
  ) {
    let outcome: String
    if let error = error as NSError? {
      NSLog("FerryBeam: Sparkle cycle ended: %@ %ld", error.domain, error.code)
      if error.domain != SUSparkleErrorDomain {
        outcome = "failed"
      } else {
        switch SUError(rawValue: OSStatus(error.code)) {
        case .noUpdateError: outcome = "notFound"
        case .installationCanceledError, .installationAuthorizeLaterError: outcome = "cancelled"
        default: outcome = "failed"
        }
      }
    } else {
      outcome = "finished"
    }
    finish(outcome)
  }
}
