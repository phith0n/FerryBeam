import Cocoa
import FlutterMacOS
import Quartz
import UniformTypeIdentifiers

/// What the Mac can do with a file FerryBeam keeps (`lib/ui/files/file_actions.dart`):
/// Quick Look, "open with" another app, copy it out after a "Save as"
/// dialog, and drag it out of the window to the desktop or a folder.
///
/// Quick Look always shows an APFS clone, never FerryBeam's own copy (see
/// `previewCopy`): macOS has no switch to turn Markup off.
///
/// Every path is checked against `<data dir>/files` (`setFilesRoot`, first
/// call wins): it must be a finished regular file below it, never a partial
/// download (`.fbpart`). The exception is a file this Mac sent (`own`): it
/// is the user's own file where they keep it, and can only be looked at
/// (Quick Look, "open with").
///
/// Copies keep the quarantine mark the core put on a received file
/// (`com.apple.quarantine`, docs/architecture/file-transfer.md,
/// "Operating-system marks"): `FileManager.copyItem`
/// copies extended attributes unchanged (checked on this Mac: the value was
/// identical, while `copyfile(COPYFILE_ALL)` rewrote it), and the copy is
/// checked afterwards; if the mark went missing it is set again from the
/// original.
final class ReceivedFiles: NSObject, QLPreviewPanelDataSource, QLPreviewPanelDelegate {
  private weak var window: NSWindow?
  private var root: URL?
  /// The file Quick Look shows; the window hands the panel to this object
  /// while it is set (`MainFlutterWindow`).
  private(set) var previewURL: URL?
  private var lastMouseEvent: NSEvent?
  private var activeDrag: DragOut?
  private var monitor: Any?

  init(window: NSWindow) {
    self.window = window
    super.init()
    // Left over from a run that ended while a preview was open.
    Self.clearPreviewCopies()
    // A drag out of the window has to start from a real mouse event; Dart
    // asks for it a moment after the mouse started moving.
    monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .leftMouseDragged]) {
      [weak self] event in
      self?.lastMouseEvent = event
      return event
    }
  }

  deinit {
    if let monitor = monitor { NSEvent.removeMonitor(monitor) }
  }

  // MARK: Channel

  /// Handles the received-file methods of `app.ferrybeam/desktop`; false
  /// for any other method.
  func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) -> Bool {
    let args = call.arguments as? [String: Any] ?? [:]
    switch call.method {
    case "setFilesRoot":
      setRoot(args["root"] as? String ?? "")
      result(nil)
    case "previewFile":
      let own = args["own"] as? Bool ?? false
      guard let url = checked(args["path"] as? String, own: own) else {
        result("failed")
        return true
      }
      result(preview(url, own: own))
    case "openWith":
      guard let url = checked(args["path"] as? String, own: args["own"] as? Bool ?? false) else {
        result("failed")
        return true
      }
      openWith(url, otherLabel: args["other"] as? String ?? "Other…", result: result)
    case "copyOut":
      guard let source = checked(args["source"] as? String),
        let dest = args["destination"] as? String, dest.hasPrefix("/")
      else {
        result(FlutterError(code: "refused", message: "not a received file", details: nil))
        return true
      }
      DispatchQueue.global(qos: .userInitiated).async {
        do {
          try Self.copyKeepingQuarantine(source, to: URL(fileURLWithPath: dest), replace: true)
          DispatchQueue.main.async { result(nil) }
        } catch {
          DispatchQueue.main.async {
            result(FlutterError(code: "copy_failed", message: "\(error)", details: nil))
          }
        }
      }
    case "dragOut":
      guard let url = checked(args["path"] as? String) else {
        result(false)
        return true
      }
      // The core's cleaned name of the file on disk, never the name the
      // other device declared (it may hold "/", ".." or direction controls).
      dragOut(url, name: url.lastPathComponent, result: result)
    case "copyImage":
      guard let png = (args["png"] as? FlutterStandardTypedData)?.data else {
        result(false)
        return true
      }
      Self.copyImage(png, result: result)
    default:
      return false
    }
    return true
  }

  // MARK: Copy image

  /// "Copy image": the picture (PNG, made by Dart from whatever the file
  /// is) on the general pasteboard as PNG and as TIFF, the type older Mac
  /// apps read. The TIFF is made off the main thread.
  private static func copyImage(_ png: Data, result: @escaping FlutterResult) {
    DispatchQueue.global(qos: .userInitiated).async {
      let tiff = NSBitmapImageRep(data: png)?.tiffRepresentation
      DispatchQueue.main.async {
        let board = NSPasteboard.general
        board.clearContents()
        var copied = board.setData(png, forType: .png)
        if let tiff = tiff {
          copied = board.setData(tiff, forType: .tiff) && copied
        }
        result(copied)
      }
    }
  }

  // MARK: Paths

  private func setRoot(_ path: String) {
    guard root == nil, path.hasPrefix("/") else { return }
    root = URL(fileURLWithPath: path, isDirectory: true).resolvingSymlinksInPath()
      .standardizedFileURL
  }

  /// [path] if it is a finished file inside FerryBeam's storage; with [own]
  /// (a file this Mac sent) a finished file anywhere.
  private func checked(_ path: String?, own: Bool = false) -> URL? {
    guard let root = root, let path = path, path.hasPrefix("/") else { return nil }
    let url = URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL
    let base = root.path.hasSuffix("/") ? root.path : root.path + "/"
    guard own || url.path.hasPrefix(base), !url.lastPathComponent.hasSuffix(".fbpart") else {
      NSLog("FerryBeam: refused a file outside FerryBeam's storage")
      return nil
    }
    var isDirectory: ObjCBool = false
    guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory),
      !isDirectory.boolValue
    else { return nil }
    return url
  }

  // MARK: Quick Look

  /// Where Quick Look's copies live: a folder of FerryBeam's own in the
  /// user's temporary directory, emptied when a preview ends and at launch.
  private static let previewDirectory = FileManager.default.temporaryDirectory
    .appendingPathComponent("FerryBeam-preview", isDirectory: true)

  /// Quick Look shows a clone of the file, not the file itself. On macOS
  /// there is no way to switch Markup off for `QLPreviewPanel` (iOS has
  /// `editingModeFor`; the macOS SDK's QuickLookUI headers have nothing
  /// similar), and Markup saves into the file it shows. Changing FerryBeam's
  /// copy would make it fail the hash check when another device fetches it,
  /// and change the user's file behind their back. An APFS clone
  /// (`clonefile`) costs no space and keeps the extended attributes, so the
  /// quarantine mark is there too; on a volume without clones it is copied.
  ///
  /// With [cloneOnly] (the user's own file, which may be huge and on
  /// another disk) there is no copying: nil when it cannot be cloned.
  private func previewCopy(of url: URL, cloneOnly: Bool = false) -> URL? {
    let fm = FileManager.default
    let dir = Self.previewDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
    do {
      try fm.createDirectory(at: dir, withIntermediateDirectories: true)
      let copy = dir.appendingPathComponent(url.lastPathComponent)
      if clonefile(url.path, copy.path, 0) != 0 {
        if cloneOnly {
          try? fm.removeItem(at: dir)
          return nil
        }
        try Self.copyKeepingQuarantine(url, to: copy, replace: false)
      }
      return copy
    } catch {
      NSLog("FerryBeam: could not prepare a preview copy: %@", "\(error)")
      try? fm.removeItem(at: dir)
      return nil
    }
  }

  /// Deletes every preview copy.
  private static func clearPreviewCopies() {
    try? FileManager.default.removeItem(at: previewDirectory)
  }

  private func preview(_ url: URL, own: Bool = false) -> String {
    guard let panel = QLPreviewPanel.shared() else { return "failed" }
    guard let copy = previewCopy(of: url, cloneOnly: own) else {
      guard own else { return "failed" }
      // The user's own file on a disk that cannot clone: Finder shows it.
      NSWorkspace.shared.activateFileViewerSelecting([url])
      return "opened"
    }
    if let previous = previewURL, previous != copy {
      try? FileManager.default.removeItem(at: previous.deletingLastPathComponent())
    }
    previewURL = copy
    if QLPreviewPanel.sharedPreviewPanelExists() && panel.isVisible {
      panel.reloadData()
    } else {
      window?.makeKeyAndOrderFront(nil)
      panel.makeKeyAndOrderFront(nil)
    }
    return "opened"
  }

  /// Called by the window when it takes over the panel.
  func beginPreview(_ panel: QLPreviewPanel) {
    panel.dataSource = self
    panel.delegate = self
    panel.reloadData()
  }

  func endPreview(_ panel: QLPreviewPanel) {
    panel.dataSource = nil
    panel.delegate = nil
    previewURL = nil
    Self.clearPreviewCopies()
  }

  func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int {
    previewURL == nil ? 0 : 1
  }

  func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> QLPreviewItem! {
    previewURL as NSURL?
  }

  // MARK: Open with

  /// A menu of the apps that say they open this kind of file (the default
  /// one first), and "Other…" to pick any app. Completes with "opened",
  /// "cancelled" or "failed".
  private func openWith(_ url: URL, otherLabel: String, result: @escaping FlutterResult) {
    guard let window = window, let view = window.contentView else {
      result("failed")
      return
    }
    let workspace = NSWorkspace.shared
    var apps = workspace.urlsForApplications(toOpen: url)
    if let preferred = workspace.urlForApplication(toOpen: url) {
      apps.removeAll { $0 == preferred }
      apps.insert(preferred, at: 0)
    }
    let menu = NSMenu()
    let picker = OpenWithMenu(file: url, result: result)
    for app in apps.prefix(15) {
      let item = NSMenuItem(
        title: FileManager.default.displayName(atPath: app.path),
        action: #selector(OpenWithMenu.open(_:)), keyEquivalent: "")
      item.target = picker
      item.representedObject = app
      let icon = workspace.icon(forFile: app.path)
      icon.size = NSSize(width: 16, height: 16)
      item.image = icon
      menu.addItem(item)
    }
    if !apps.isEmpty { menu.addItem(.separator()) }
    let other = NSMenuItem(
      title: otherLabel, action: #selector(OpenWithMenu.other(_:)), keyEquivalent: "")
    other.target = picker
    menu.addItem(other)
    let at = view.convert(window.mouseLocationOutsideOfEventStream, from: nil)
    // popUp runs its own loop and returns once the menu is closed.
    menu.popUp(positioning: nil, at: at, in: view)
    picker.menuClosed()
  }

  // MARK: Copies

  /// Copies [source] to [dest] with its extended attributes. With
  /// [replace], an existing [dest] (the user agreed in the save dialog) is
  /// replaced only once the copy is complete.
  static func copyKeepingQuarantine(_ source: URL, to dest: URL, replace: Bool) throws {
    let fm = FileManager.default
    let dir = dest.deletingLastPathComponent()
    let temp = dir.appendingPathComponent(".ferrybeam-\(UUID().uuidString).tmp")
    try fm.copyItem(at: source, to: temp)
    do {
      try restoreQuarantine(from: source, to: temp)
      if fm.fileExists(atPath: dest.path) {
        guard replace else { throw CocoaError(.fileWriteFileExists) }
        _ = try fm.replaceItemAt(dest, withItemAt: temp)
      } else {
        try fm.moveItem(at: temp, to: dest)
      }
    } catch {
      try? fm.removeItem(at: temp)
      throw error
    }
  }

  private static let quarantine = "com.apple.quarantine"

  /// If [source] carries a quarantine mark and [copy] does not, gives the
  /// copy the same mark.
  private static func restoreQuarantine(from source: URL, to copy: URL) throws {
    guard let mark = xattr(quarantine, of: source) else { return }
    if xattr(quarantine, of: copy) != nil { return }
    let ok = mark.withUnsafeBytes { bytes in
      setxattr(copy.path, quarantine, bytes.baseAddress, mark.count, 0, 0) == 0
    }
    if !ok { throw POSIXError(.init(rawValue: errno) ?? .EIO) }
  }

  private static func xattr(_ name: String, of url: URL) -> Data? {
    let size = getxattr(url.path, name, nil, 0, 0, 0)
    guard size > 0 else { return nil }
    var data = Data(count: size)
    let read = data.withUnsafeMutableBytes { getxattr(url.path, name, $0.baseAddress, size, 0, 0) }
    return read == size ? data : nil
  }

  // MARK: Drag out

  private func dragOut(_ url: URL, name: String, result: @escaping FlutterResult) {
    guard activeDrag == nil,
      let window = window,
      let controller = window.contentViewController as? FlutterViewController,
      let event = lastMouseEvent,
      event.window === window,
      NSEvent.pressedMouseButtons & 1 != 0
    else {
      result(false)
      return
    }
    let view = controller.view
    let drag = DragOut(source: url, name: name) { [weak self] copied in
      self?.activeDrag = nil
      result(copied)
    }
    drag.onSessionEnd = { [weak controller] in
      // AppKit kept the mouse-up for the drag; Flutter still thinks the
      // button is down. Tell it the button went up.
      guard let controller = controller, let window = controller.view.window,
        let up = NSEvent.mouseEvent(
          with: .leftMouseUp, location: window.mouseLocationOutsideOfEventStream,
          modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
          windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
          pressure: 0)
      else { return }
      controller.mouseUp(with: up)
    }
    activeDrag = drag
    let type = UTType(filenameExtension: url.pathExtension) ?? .data
    let provider = NSFilePromiseProvider(fileType: type.identifier, delegate: drag)
    let item = NSDraggingItem(pasteboardWriter: provider)
    let icon = NSWorkspace.shared.icon(forFile: url.path)
    icon.size = NSSize(width: 48, height: 48)
    let at = view.convert(event.locationInWindow, from: nil)
    item.setDraggingFrame(
      NSRect(x: at.x - 24, y: at.y - 24, width: 48, height: 48), contents: icon)
    view.beginDraggingSession(with: [item], event: event, source: drag)
  }
}

/// The "Open with" menu's targets.
private final class OpenWithMenu: NSObject {
  private let file: URL
  private var result: FlutterResult?
  private var chosen = false

  init(file: URL, result: @escaping FlutterResult) {
    self.file = file
    self.result = result
  }

  @objc func open(_ sender: NSMenuItem) {
    guard let app = sender.representedObject as? URL else { return }
    chosen = true
    launch(app)
  }

  @objc func other(_ sender: NSMenuItem) {
    chosen = true
    // After the menu has closed.
    DispatchQueue.main.async {
      let panel = NSOpenPanel()
      panel.directoryURL = URL(fileURLWithPath: "/Applications", isDirectory: true)
      panel.allowedContentTypes = [.applicationBundle]
      panel.allowsMultipleSelection = false
      panel.canChooseDirectories = false
      if panel.runModal() == .OK, let app = panel.url {
        self.launch(app)
      } else {
        self.finish("cancelled")
      }
    }
  }

  func menuClosed() {
    // The item's action runs before popUp returns; nothing chosen = closed.
    if !chosen { finish("cancelled") }
  }

  private func launch(_ app: URL) {
    let configuration = NSWorkspace.OpenConfiguration()
    NSWorkspace.shared.open([file], withApplicationAt: app, configuration: configuration) {
      _, error in
      DispatchQueue.main.async {
        if let error = error { NSLog("FerryBeam: open with failed: %@", "\(error)") }
        self.finish(error == nil ? "opened" : "failed")
      }
    }
  }

  private func finish(_ value: String) {
    let done = result
    result = nil
    done?(value)
  }
}

/// One drag of a file out of the window, as a file promise: the place it
/// is dropped (Finder, the desktop, another app) tells us where, and we
/// make the copy ourselves, so it always carries the quarantine mark.
private final class DragOut: NSObject, NSFilePromiseProviderDelegate, NSDraggingSource {
  private let source: URL
  private let name: String
  private let completion: (Bool) -> Void
  var onSessionEnd: (() -> Void)?
  private var ended = false
  private var dropped = false
  private var written: Bool?
  private var finished = false
  private let queue: OperationQueue = {
    let queue = OperationQueue()
    queue.qualityOfService = .userInitiated
    return queue
  }()

  init(source: URL, name: String, completion: @escaping (Bool) -> Void) {
    self.source = source
    self.name = name
    self.completion = completion
  }

  func filePromiseProvider(_ provider: NSFilePromiseProvider, fileNameForType fileType: String)
    -> String
  {
    name
  }

  func operationQueue(for provider: NSFilePromiseProvider) -> OperationQueue { queue }

  func filePromiseProvider(
    _ provider: NSFilePromiseProvider, writePromiseTo url: URL,
    completionHandler: @escaping (Error?) -> Void
  ) {
    do {
      try ReceivedFiles.copyKeepingQuarantine(source, to: Self.free(url), replace: false)
      completionHandler(nil)
      DispatchQueue.main.async { self.wrote(true) }
    } catch {
      NSLog("FerryBeam: drag out failed: %@", "\(error)")
      completionHandler(error)
      DispatchQueue.main.async { self.wrote(false) }
    }
  }

  /// [url], or "name (1).ext" and so on if something is already there.
  private static func free(_ url: URL) -> URL {
    let fm = FileManager.default
    guard fm.fileExists(atPath: url.path) else { return url }
    let dir = url.deletingLastPathComponent()
    let base = url.deletingPathExtension().lastPathComponent
    let ext = url.pathExtension
    for n in 1..<1000 {
      let candidate = dir.appendingPathComponent(
        ext.isEmpty ? "\(base) (\(n))" : "\(base) (\(n)).\(ext)")
      if !fm.fileExists(atPath: candidate.path) { return candidate }
    }
    return dir.appendingPathComponent("\(base) \(UUID().uuidString).\(ext)")
  }

  func draggingSession(
    _ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext
  ) -> NSDragOperation {
    // Always a copy; FerryBeam keeps its own.
    context == .outsideApplication ? .copy : []
  }

  func draggingSession(
    _ session: NSDraggingSession, endedAt screenPoint: NSPoint, operation: NSDragOperation
  ) {
    ended = true
    dropped = !operation.isEmpty
    onSessionEnd?()
    check()
  }

  private func wrote(_ ok: Bool) {
    written = ok
    check()
  }

  /// Reports once the drag is over and, if it was dropped somewhere, the
  /// copy is done.
  private func check() {
    guard !finished, ended else { return }
    if let written = written {
      finished = true
      completion(written)
    } else if !dropped {
      finished = true
      completion(false)
    }
  }
}
