import UIKit

/// What the share extension left for FerryBeam (`ShareExtension/ShareBox.swift`),
/// handed to Dart like a share on Android: `takeInitialShare` once Dart is
/// ready, then `onShare` whenever FerryBeam comes to the front with more.
///
/// Taking a share moves its files into the outbox (`FilePicker.outboxRoot`,
/// one folder per file, as for files picked with "+"), so the outbox rules in
/// `lib/state/outbox.dart` clean them up, and deletes the entry from the App
/// Group container. Dart deletes the copies when the user does not send them
/// (`_discardShareCopies` in `lib/ui/shell.dart`).
final class SharedItems {
  private let queue = DispatchQueue(label: "app.ferrybeam.shared-items")
  private var deliver: (([String: Any]) -> Void)?

  /// An entry still under `pending/` after this long belongs to an extension
  /// that was stopped while copying.
  private static let abandonedAfter: TimeInterval = 60 * 60

  init() {
    NotificationCenter.default.addObserver(
      forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main
    ) { [weak self] _ in self?.check() }
  }

  /// Dart listens from now on; answers what is waiting (or nil).
  func listen(
    _ deliver: @escaping ([String: Any]) -> Void, result: @escaping (Any?) -> Void
  ) {
    self.deliver = deliver
    take { share in result(share) }
  }

  private func check() {
    guard let deliver = deliver else { return }
    take { share in
      if let share = share { deliver(share) }
    }
  }

  /// Everything ready in the inbox as one share (`text`, `paths`), on the
  /// main thread.
  private func take(_ done: @escaping ([String: Any]?) -> Void) {
    queue.async {
      let share = Self.takeAll()
      DispatchQueue.main.async { done(share) }
    }
  }

  private static func takeAll() -> [String: Any]? {
    guard let inbox = ShareBox.inbox() else { return nil }
    let fm = FileManager.default
    removeAbandoned(in: ShareBox.pending(inbox))

    let ready = ShareBox.ready(inbox)
    let entries =
      (try? fm.contentsOfDirectory(
        at: ready, includingPropertiesForKeys: [.creationDateKey], options: [.skipsHiddenFiles]))
      ?? []
    let ordered = entries.sorted { created($0) < created($1) }
    var texts: [String] = []
    var paths: [String] = []
    for entry in ordered {
      defer { try? fm.removeItem(at: entry) }
      guard
        let data = try? Data(contentsOf: entry.appendingPathComponent(ShareBox.manifestName)),
        let manifest = try? JSONDecoder().decode(ShareBox.Manifest.self, from: data)
      else { continue }
      if let text = manifest.text, !text.isEmpty { texts.append(text) }
      for relative in manifest.files {
        let source = entry.appendingPathComponent(relative, isDirectory: false).standardizedFileURL
        // Only files inside this entry.
        guard source.path.hasPrefix(entry.standardizedFileURL.path + "/") else { continue }
        if let path = intoOutbox(source) { paths.append(path) }
      }
    }
    if texts.isEmpty && paths.isEmpty { return nil }
    NSLog("FerryBeam: took %d shared file(s) and %d text(s)", paths.count, texts.count)
    return [
      // As on Android: text only when it is the thing being shared.
      "text": paths.isEmpty ? texts.joined(separator: "\n") : NSNull(),
      "paths": paths,
    ]
  }

  /// `Library/Caches/outbox/<n>/<name>`: moved (same volume, so a rename),
  /// copied if that fails.
  private static func intoOutbox(_ source: URL) -> String? {
    let fm = FileManager.default
    let dir = FilePicker.outboxRoot().appendingPathComponent(UUID().uuidString, isDirectory: true)
    let target = dir.appendingPathComponent(
      ShareBox.safeName(source.lastPathComponent), isDirectory: false)
    do {
      try fm.createDirectory(at: dir, withIntermediateDirectories: true)
      do {
        try fm.moveItem(at: source, to: target)
      } catch {
        try fm.copyItem(at: source, to: target)
      }
      return target.path
    } catch {
      NSLog("FerryBeam: could not take a shared file: %@", "\(error)")
      try? fm.removeItem(at: dir)
      return nil
    }
  }

  private static func removeAbandoned(in pending: URL) {
    let fm = FileManager.default
    let cutoff = Date().addingTimeInterval(-abandonedAfter)
    let entries =
      (try? fm.contentsOfDirectory(
        at: pending, includingPropertiesForKeys: [.contentModificationDateKey], options: []))
      ?? []
    for entry in entries {
      let modified =
        (try? entry.resourceValues(forKeys: [.contentModificationDateKey]))?
        .contentModificationDate ?? .distantPast
      if modified < cutoff { try? fm.removeItem(at: entry) }
    }
  }

  private static func created(_ url: URL) -> Date {
    (try? url.resourceValues(forKeys: [.creationDateKey]))?.creationDate ?? .distantPast
  }
}
