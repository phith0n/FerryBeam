import Foundation

/// What a pushed envelope's notification says, decided the way the app's
/// own notifications are (`lib/ui/shell.dart`, `_onNotice`): titled with the
/// sending device's name; the text itself or the file name for one item,
/// "N new items" for several. A tap opens the conversation
/// (`AppController.conversationOf`): with fewer than two other devices the
/// only one there is, otherwise "all devices" or the one with the sender.
///
/// Returns nil when nothing here is worth more than the generic text: the
/// sender is not one of this device's known members, or the envelope held
/// only bookkeeping (membership changes, retractions).
struct NotificationText: Equatable {
  var title: String
  var body: String
  /// `NotificationTaps.targetKey` value: `everything`, `all`, `with:<id>`.
  var target: String
  var countOfItems: Int

  /// Longer texts are cut here (the system shows a few lines anyway).
  static let maxBody = 300

  static func make(
    items: [EnvelopeOpener.Item], from: Data, names: [String: String],
    several: (Int) -> String = { "\($0)" }
  ) -> NotificationText? {
    guard let name = names[from.hexString], !name.isEmpty else { return nil }
    let shown = items.filter { item in
      guard item.author == from else { return false }
      if case .other = item.kind { return false }
      return true
    }
    guard let last = shown.last else { return nil }
    let body: String
    if shown.count == 1 {
      switch last.kind {
      case let .text(text):
        body = text.count > maxBody ? String(text.prefix(maxBody)) + "…" : text
      case let .file(fileName):
        body = fileName
      case .other:
        return nil
      }
    } else {
      body = several(shown.count)
    }
    let target: String
    if names.count < 2 {
      target = "everything"
    } else {
      target = last.toAll ? "all" : "with:\(from.hexString)"
    }
    return NotificationText(title: name, body: body, target: target, countOfItems: shown.count)
  }
}
