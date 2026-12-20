import ImageIO
import UIKit
import UniformTypeIdentifiers

/// "Share → FerryBeam" in any app (Photos, Files, Safari, Notes …).
///
/// The extension only hands things over: it copies what was shared into the
/// App Group container (`ShareBox`), then opens FerryBeam, which asks where
/// it goes and sends it the usual way (the same dialog as a share on
/// Android). No FerryBeam core in here: extensions get little memory and
/// time, and the app is the one that keeps offering a file until the other
/// devices have it.
///
/// Files are copied with `FileManager.copyItem`, which clones on APFS
/// (no bytes read, nearly instant even for a long video) and otherwise
/// copies in chunks; nothing is read into memory whole. When FerryBeam
/// cannot be opened from here, the card says what to do instead.
final class ShareViewController: UIViewController {
  private let card = UIView()
  private let spinner = UIActivityIndicatorView(style: .medium)
  private let titleLabel = UILabel()
  private let bodyLabel = UILabel()
  private let button = UIButton(type: .system)

  private var started = false
  private var cancelled = false
  private var entry: URL?
  private var buttonAction: (() -> Void)?

  // MARK: Card

  override func viewDidLoad() {
    super.viewDidLoad()
    view.backgroundColor = .clear

    card.backgroundColor = .secondarySystemGroupedBackground
    card.layer.cornerRadius = 16
    card.translatesAutoresizingMaskIntoConstraints = false
    view.addSubview(card)

    titleLabel.font = .preferredFont(forTextStyle: .headline)
    titleLabel.adjustsFontForContentSizeCategory = true
    titleLabel.textAlignment = .center
    titleLabel.numberOfLines = 0
    bodyLabel.font = .preferredFont(forTextStyle: .subheadline)
    bodyLabel.adjustsFontForContentSizeCategory = true
    bodyLabel.textColor = .secondaryLabel
    bodyLabel.textAlignment = .center
    bodyLabel.numberOfLines = 0
    button.titleLabel?.font = .preferredFont(forTextStyle: .body)
    button.titleLabel?.adjustsFontForContentSizeCategory = true
    button.addTarget(self, action: #selector(buttonTapped), for: .touchUpInside)
    spinner.hidesWhenStopped = true

    let stack = UIStackView(arrangedSubviews: [spinner, titleLabel, bodyLabel, button])
    stack.axis = .vertical
    stack.alignment = .fill
    stack.spacing = 10
    stack.setCustomSpacing(16, after: bodyLabel)
    stack.translatesAutoresizingMaskIntoConstraints = false
    card.addSubview(stack)

    NSLayoutConstraint.activate([
      card.centerXAnchor.constraint(equalTo: view.centerXAnchor),
      card.centerYAnchor.constraint(equalTo: view.centerYAnchor),
      card.widthAnchor.constraint(equalToConstant: 280),
      stack.topAnchor.constraint(equalTo: card.topAnchor, constant: 22),
      stack.bottomAnchor.constraint(equalTo: card.bottomAnchor, constant: -14),
      stack.leadingAnchor.constraint(equalTo: card.leadingAnchor, constant: 20),
      stack.trailingAnchor.constraint(equalTo: card.trailingAnchor, constant: -20),
    ])

    show(
      busy: true, title: Self.text("share.preparing"), body: nil,
      button: Self.text("share.cancel")
    ) { [weak self] in self?.cancel() }
  }

  override func viewDidAppear(_ animated: Bool) {
    super.viewDidAppear(animated)
    guard !started else { return }
    started = true
    collect()
  }

  private func show(
    busy: Bool, title: String, body: String?, button label: String,
    action: @escaping () -> Void
  ) {
    if busy { spinner.startAnimating() } else { spinner.stopAnimating() }
    titleLabel.text = title
    bodyLabel.text = body
    bodyLabel.isHidden = body == nil
    button.setTitle(label, for: .normal)
    buttonAction = action
  }

  @objc private func buttonTapped() { buttonAction?() }

  private static func text(_ key: String) -> String {
    NSLocalizedString(key, comment: "")
  }

  private func finish() {
    extensionContext?.completeRequest(returningItems: nil, completionHandler: nil)
  }

  private func cancel() {
    cancelled = true
    if let entry = entry { try? FileManager.default.removeItem(at: entry) }
    extensionContext?.cancelRequest(
      withError: NSError(domain: NSCocoaErrorDomain, code: NSUserCancelledError))
  }

  private func failed(outOfSpace: Bool) {
    if let entry = entry { try? FileManager.default.removeItem(at: entry) }
    show(
      busy: false, title: Self.text("share.failed.title"),
      body: Self.text(outOfSpace ? "share.failed.space" : "share.failed.body"),
      button: Self.text("share.ok")
    ) { [weak self] in self?.finish() }
  }

  // MARK: Collecting what was shared

  private enum Loaded {
    case file(String)
    case text(String)
    case nothing(outOfSpace: Bool)
  }

  private func collect() {
    let fm = FileManager.default
    guard let inbox = ShareBox.inbox() else {
      NSLog("FerryBeam share: no App Group container")
      failed(outOfSpace: false)
      return
    }
    let id = UUID().uuidString
    let entry = ShareBox.pending(inbox).appendingPathComponent(id, isDirectory: true)
    self.entry = entry
    do {
      try fm.createDirectory(at: entry, withIntermediateDirectories: true)
    } catch {
      NSLog("FerryBeam share: %@", "\(error)")
      failed(outOfSpace: Self.isOutOfSpace(error))
      return
    }

    let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? [])
      .flatMap { $0.attachments ?? [] }
    var results = [Loaded?](repeating: nil, count: providers.count)
    let lock = NSLock()
    let group = DispatchGroup()
    for (index, provider) in providers.enumerated() {
      group.enter()
      load(provider, index: index, into: entry) { loaded in
        lock.lock()
        results[index] = loaded
        lock.unlock()
        group.leave()
      }
    }
    group.notify(queue: .main) { [weak self] in
      guard let self = self, !self.cancelled else { return }
      self.commit(results.compactMap { $0 }, entry: entry, ready: ShareBox.ready(inbox))
    }
  }

  private func commit(_ results: [Loaded], entry: URL, ready: URL) {
    var files: [String] = []
    var texts: [String] = []
    var outOfSpace = false
    for result in results {
      switch result {
      case .file(let path): files.append(path)
      case .text(let text): texts.append(text)
      case .nothing(let space): outOfSpace = outOfSpace || space
      }
    }
    // As on Android: a text next to files is a caption, not the thing shared.
    let text = texts.joined(separator: "\n").trimmingCharacters(in: .whitespacesAndNewlines)
    let manifest = ShareBox.Manifest(text: files.isEmpty && !text.isEmpty ? text : nil, files: files)
    if manifest.files.isEmpty && manifest.text == nil {
      failed(outOfSpace: outOfSpace)
      return
    }
    do {
      let data = try JSONEncoder().encode(manifest)
      try data.write(to: entry.appendingPathComponent(ShareBox.manifestName), options: .atomic)
      try FileManager.default.createDirectory(at: ready, withIntermediateDirectories: true)
      try FileManager.default.moveItem(
        at: entry, to: ready.appendingPathComponent(entry.lastPathComponent, isDirectory: true))
      self.entry = nil
    } catch {
      NSLog("FerryBeam share: %@", "\(error)")
      failed(outOfSpace: Self.isOutOfSpace(error))
      return
    }
    openApp { [weak self] opened in
      guard let self = self else { return }
      if opened {
        self.finish()
      } else {
        self.show(
          busy: false, title: Self.text("share.ready.title"),
          body: Self.text("share.ready.body"), button: Self.text("share.ok")
        ) { [weak self] in self?.finish() }
      }
    }
  }

  /// One attachment, in the order people expect: a photo or video as the
  /// original file; a file as a file; a web page as its address; text as
  /// text; anything else as a file.
  private func load(
    _ provider: NSItemProvider, index: Int, into entry: URL,
    done: @escaping (Loaded) -> Void
  ) {
    let types = provider.registeredTypeIdentifiers.compactMap { UTType($0) }
    if let media = types.first(where: { $0.conforms(to: .image) || $0.conforms(to: .audiovisualContent) }) {
      loadFile(provider, type: media, index: index, into: entry, done: done)
    } else if types.contains(.fileURL) {
      provider.loadItem(forTypeIdentifier: UTType.fileURL.identifier) { item, _ in
        guard let url = Self.url(from: item), url.isFileURL else { return done(.nothing(outOfSpace: false)) }
        done(self.keep(url, name: url.lastPathComponent, index: index, into: entry, scoped: true))
      }
    } else if types.contains(where: { $0.conforms(to: .url) }) {
      provider.loadItem(forTypeIdentifier: UTType.url.identifier) { item, _ in
        guard let url = Self.url(from: item) else { return done(.nothing(outOfSpace: false)) }
        if url.isFileURL {
          done(self.keep(url, name: url.lastPathComponent, index: index, into: entry, scoped: true))
        } else {
          done(.text(url.absoluteString))
        }
      }
    } else if let plain = types.first(where: { $0.conforms(to: .plainText) }),
      !Self.looksLikeFile(provider)
    {
      provider.loadItem(forTypeIdentifier: UTType.plainText.identifier) { item, _ in
        switch item {
        case let text as String: done(.text(text))
        case let text as NSAttributedString: done(.text(text.string))
        case let data as Data: done(String(data: data, encoding: .utf8).map(Loaded.text) ?? .nothing(outOfSpace: false))
        case let url as URL where url.isFileURL:
          done(self.keep(url, name: url.lastPathComponent, index: index, into: entry, scoped: true))
        default:
          self.loadFile(provider, type: plain, index: index, into: entry, done: done)
        }
      }
    } else if let any = types.first(where: { $0.conforms(to: .data) }) ?? types.first {
      loadFile(provider, type: any, index: index, into: entry, done: done)
    } else {
      done(.nothing(outOfSpace: false))
    }
  }

  /// A text file shared from Files comes as plain text with a file name:
  /// it is sent as the file.
  private static func looksLikeFile(_ provider: NSItemProvider) -> Bool {
    guard let name = provider.suggestedName else { return false }
    return !(name as NSString).pathExtension.isEmpty
  }

  private func loadFile(
    _ provider: NSItemProvider, type: UTType, index: Int, into entry: URL,
    done: @escaping (Loaded) -> Void
  ) {
    provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, error in
      let name = Self.fileName(suggested: provider.suggestedName, type: type, fallback: url)
      if let url = url {
        // The file is deleted when this callback returns: copy it now. An
        // in-memory image is written to such a file as it was handed over,
        // which on some iOS versions is an archived `UIImage`.
        if type.conforms(to: .image), let picture = Self.archivedPicture(at: url) {
          done(self.save(picture.data, name: Self.fileName(name, as: picture.type), index: index, into: entry))
          return
        }
        done(self.keep(url, name: name, index: index, into: entry, scoped: false))
        return
      }
      NSLog("FerryBeam share: no file for an item: %@", "\(String(describing: error))")
      // Things that exist only in memory (an edited screenshot): their data.
      provider.loadDataRepresentation(forTypeIdentifier: type.identifier) { data, _ in
        guard let data = data else { return done(.nothing(outOfSpace: false)) }
        if type.conforms(to: .image), let picture = Self.picture(from: data) {
          return done(self.save(picture.data, name: Self.fileName(name, as: picture.type), index: index, into: entry))
        }
        done(self.save(data, name: name, index: index, into: entry))
      }
    }
  }

  /// Writes [data] to `<entry>/<index>/<name>`.
  private func save(_ data: Data, name: String, index: Int, into entry: URL) -> Loaded {
    if cancelled { return .nothing(outOfSpace: false) }
    do {
      let target = try Self.slot(index: index, name: name, in: entry)
      try data.write(to: target)
      return .file("\(index)/\(target.lastPathComponent)")
    } catch {
      NSLog("FerryBeam share: %@", "\(error)")
      return .nothing(outOfSpace: Self.isOutOfSpace(error))
    }
  }

  /// Copies [source] to `<entry>/<index>/<name>`.
  private func keep(_ source: URL, name: String, index: Int, into entry: URL, scoped: Bool) -> Loaded {
    if cancelled { return .nothing(outOfSpace: false) }
    let access = scoped && source.startAccessingSecurityScopedResource()
    defer { if access { source.stopAccessingSecurityScopedResource() } }
    do {
      let target = try Self.slot(index: index, name: name, in: entry)
      try FileManager.default.copyItem(at: source, to: target)
      return .file("\(index)/\(target.lastPathComponent)")
    } catch {
      NSLog("FerryBeam share: could not keep a shared file: %@", "\(error)")
      return .nothing(outOfSpace: Self.isOutOfSpace(error))
    }
  }

  private static func slot(index: Int, name: String, in entry: URL) throws -> URL {
    let dir = entry.appendingPathComponent(String(index), isDirectory: true)
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir.appendingPathComponent(ShareBox.safeName(name), isDirectory: false)
  }

  private static func fileName(suggested: String?, type: UTType, fallback: URL?) -> String {
    guard let base = suggested, !base.isEmpty else {
      return fallback?.lastPathComponent ?? "file"
    }
    if let ext = type.preferredFilenameExtension, (base as NSString).pathExtension.isEmpty {
      return base + "." + ext
    }
    return base
  }

  /// The picture in an image's data, with its real format. Some apps hand
  /// over an in-memory image (an edited screenshot) as an archived `UIImage`
  /// instead of image data: it is turned back into a PNG. Nil when the data
  /// is neither, and it is then kept as it came.
  private static func picture(from data: Data) -> (data: Data, type: UTType)? {
    if let source = CGImageSourceCreateWithData(data as CFData, nil),
      let id = CGImageSourceGetType(source), let type = UTType(id as String)
    {
      return (data, type)
    }
    guard let image = try? NSKeyedUnarchiver.unarchivedObject(ofClass: UIImage.self, from: data),
      let png = image.pngData()
    else { return nil }
    return (png, .png)
  }

  /// The picture in an image file that holds an archived `UIImage` instead
  /// of image data. Nil for a file ImageIO can read (it is copied byte for
  /// byte) and for anything that is not a keyed archive; only such an
  /// archive is read into memory.
  private static func archivedPicture(at url: URL) -> (data: Data, type: UTType)? {
    if let source = CGImageSourceCreateWithURL(url as CFURL, nil), CGImageSourceGetType(source) != nil {
      return nil
    }
    guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
    let head = try? handle.read(upToCount: 8)
    try? handle.close()
    guard head == Data("bplist00".utf8), let data = try? Data(contentsOf: url) else { return nil }
    return picture(from: data)
  }

  /// [name] with the extension of [type]: a wrong image extension is
  /// replaced, a missing one added.
  private static func fileName(_ name: String, as type: UTType) -> String {
    guard let ext = type.preferredFilenameExtension else { return name }
    let current = (name as NSString).pathExtension
    guard let had = UTType(filenameExtension: current), !current.isEmpty else {
      return name + "." + ext
    }
    if had == type { return name }
    if had.conforms(to: .image) {
      return (name as NSString).deletingPathExtension + "." + ext
    }
    return name + "." + ext
  }

  private static func url(from item: NSSecureCoding?) -> URL? {
    switch item {
    case let url as URL: return url
    case let url as NSURL: return url as URL
    case let data as Data: return URL(dataRepresentation: data, relativeTo: nil)
    case let text as String: return URL(string: text)
    default: return nil
    }
  }

  private static func isOutOfSpace(_ error: Error) -> Bool {
    let ns = error as NSError
    if ns.domain == NSCocoaErrorDomain && ns.code == NSFileWriteOutOfSpaceError { return true }
    if ns.domain == NSPOSIXErrorDomain && ns.code == Int(ENOSPC) { return true }
    if let underlying = ns.userInfo[NSUnderlyingErrorKey] as? Error { return isOutOfSpace(underlying) }
    return false
  }

  // MARK: Opening FerryBeam

  /// `UIScene.open` on the extension's own window scene: public API that
  /// the SDK does not mark unavailable to extensions, and on iOS 26 it opens
  /// FerryBeam from a share extension. `NSExtensionContext.open` is the
  /// documented call, but Apple limits it to widgets and iMessage apps (it
  /// answers no here); it stays as a second try. We do not walk the
  /// responder chain to reach `UIApplication` (a common workaround that App
  /// Review can reject). When neither opens FerryBeam, the card tells the
  /// user to open it; what was shared waits in the App Group container.
  private func openApp(_ done: @escaping (Bool) -> Void) {
    guard let scheme = ShareBox.urlScheme, let url = URL(string: "\(scheme)://share") else {
      return done(false)
    }
    let viaContext = {
      guard let context = self.extensionContext else { return done(false) }
      context.open(url) { ok in
        NSLog("FerryBeam share: extensionContext.open -> %@", ok ? "yes" : "no")
        DispatchQueue.main.async { done(ok) }
      }
    }
    guard let scene = view.window?.windowScene else {
      NSLog("FerryBeam share: no window scene")
      return viaContext()
    }
    scene.open(url, options: nil) { ok in
      NSLog("FerryBeam share: windowScene.open -> %@", ok ? "yes" : "no")
      if ok { done(true) } else { viaContext() }
    }
  }
}
