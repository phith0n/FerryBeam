import UserNotifications

/// Shows "<device>: <text>" for a pushed envelope while FerryBeam is not
/// running (docs/development/app.md, "iOS background time, push and the notification service extension").
///
/// The server's `mail` push carries the envelope itself when it is small
/// (`p`, at most 2250 bytes) and a generic alert ("New item"). This
/// extension opens the envelope with the key the app left in the shared
/// keychain (`NotificationKeyStore`), checks every message's signature and
/// that its sender is one of this device's known members, and words the
/// notification like the app does (`NotificationText`). Anything else
/// leaves the generic text: no envelope in the push, keys not readable
/// (before the first unlock after a restart, or the app never started),
/// an unknown sender, an envelope that does not open, only bookkeeping
/// inside. It never shows an error.
///
/// Nothing is fetched and nothing is stored: the app still receives the
/// message through its normal sync when it runs next. Everything is local
/// and takes milliseconds; the memory limit (about 24 MB) and the 30-second
/// limit are far away.
final class NotificationService: UNNotificationServiceExtension {
  private var contentHandler: ((UNNotificationContent) -> Void)?
  private var generic: UNMutableNotificationContent?

  /// The app's notification category (`PhoneIntegration.itemCategory`): when
  /// previews are hidden, iOS shows its placeholder ("New item").
  private static let category = "app.ferrybeam.item"

  override func didReceive(
    _ request: UNNotificationRequest,
    withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
  ) {
    let generic =
      (request.content.mutableCopy() as? UNMutableNotificationContent)
      ?? UNMutableNotificationContent()
    generic.categoryIdentifier = Self.category
    generic.title = ""
    generic.body = NSLocalizedString("notify.hidden", comment: "")
    self.contentHandler = contentHandler
    self.generic = generic

    guard let text = Self.text(for: request.content.userInfo) else {
      contentHandler(generic)
      return
    }
    let content = (generic.mutableCopy() as? UNMutableNotificationContent) ?? generic
    content.title = text.title
    content.body = text.body
    content.threadIdentifier = text.target
    // A tap opens this conversation (`NotificationTaps` in the app).
    var info = content.userInfo
    info["target"] = text.target
    // The envelope is no longer needed in the delivered notification.
    info.removeValue(forKey: "p")
    content.userInfo = info
    contentHandler(content)
  }

  override func serviceExtensionTimeWillExpire() {
    if let handler = contentHandler, let generic = generic {
      handler(generic)
    }
  }

  private static func text(for userInfo: [AnyHashable: Any]) -> NotificationText? {
    guard userInfo["t"] as? String == "mail",
      let from = (userInfo["from"] as? String).flatMap({ Data(hex: $0) }), from.count == 32,
      let p = userInfo["p"] as? String, let envelope = Data(base64Encoded: p),
      let keys = NotificationKeyStore.load(),
      let items = try? EnvelopeOpener.open(envelope, me: keys.me, openKey: keys.openKey)
    else { return nil }
    return NotificationText.make(items: items, from: from, names: keys.names) { count in
      String(format: NSLocalizedString("notify.items", comment: ""), count)
    }
  }
}
