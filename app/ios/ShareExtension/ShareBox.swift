import Foundation

/// Where the share extension leaves what the user shared, for FerryBeam to
/// pick up. Compiled into both targets: the extension writes
/// (`ShareViewController.swift`), the app takes (`Runner/SharedItems.swift`).
///
/// In the App Group container (`group.app.ferrybeam`, the `dev` flavor
/// `group.app.ferrybeam.dev`; Info.plist key `FBAppGroup`):
///
///     ShareInbox/pending/<id>/   being written by the extension
///     ShareInbox/ready/<id>/     complete: `share.json` plus the files
///
/// An entry is built under `pending/` and renamed into `ready/` in one step,
/// so the app never sees half of a share. Each file sits in a folder of its
/// own (`0/IMG_0001.HEIC`, `1/IMG_0001.HEIC`), so equal names do not
/// collide. The app moves the files into its outbox and deletes the entry;
/// it also deletes `pending/` entries an extension left behind (killed while
/// copying). Nothing here is kept: the container only passes things on.
enum ShareBox {
  /// The manifest of a ready entry.
  struct Manifest: Codable {
    /// Shared text or web address, when nothing else was shared.
    var text: String?
    /// The files, relative to the entry (`<n>/<name>`).
    var files: [String]
  }

  static let manifestName = "share.json"

  /// URL scheme the extension opens FerryBeam with (Info.plist `FBURLScheme`,
  /// `ferrybeam` / `ferrybeam-dev`). The URL carries nothing: the app looks
  /// at `ready/` whenever it comes to the front.
  static var urlScheme: String? {
    Bundle.main.object(forInfoDictionaryKey: "FBURLScheme") as? String
  }

  static func inbox() -> URL? {
    guard let group = Bundle.main.object(forInfoDictionaryKey: "FBAppGroup") as? String,
      !group.isEmpty,
      let container = FileManager.default.containerURL(
        forSecurityApplicationGroupIdentifier: group)
    else { return nil }
    return container.appendingPathComponent("ShareInbox", isDirectory: true)
  }

  static func pending(_ inbox: URL) -> URL {
    inbox.appendingPathComponent("pending", isDirectory: true)
  }

  static func ready(_ inbox: URL) -> URL {
    inbox.appendingPathComponent("ready", isDirectory: true)
  }

  /// A plain file name: no folders, never empty, `.` or `..`.
  static func safeName(_ name: String) -> String {
    let base = (name as NSString).lastPathComponent
      .replacingOccurrences(of: "/", with: "_")
      .replacingOccurrences(of: ":", with: "_")
    if base.isEmpty || base == "." || base == ".." { return "file" }
    return base
  }
}
