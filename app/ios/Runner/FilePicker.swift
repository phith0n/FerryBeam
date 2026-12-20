import ImageIO
import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// "Send a file" on iPhone: the system photo picker (`pickPhotos`) or the
/// document picker (`pickFiles`); the menu choosing between them is drawn by
/// Dart. Neither needs a permission: the photo picker runs out of process and
/// hands over only what the user picked.
///
/// The core reads files by path, and keeps offering a sent file to the other
/// devices until they have downloaded it, so whatever the pickers hand over
/// (temporary copies iOS deletes soon after) is moved into
/// `Library/Caches/outbox/<n>/<name>`, like Android's `cache/outbox`. iOS may
/// clear Caches when storage runs low while FerryBeam is not running; a file
/// sent long ago and not yet downloaded then cannot be fetched any more.
final class FilePicker: NSObject, PHPickerViewControllerDelegate,
  UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate
{
  private var completion: (([String]) -> Void)?

  /// Photos and videos from the photo library, as outbox paths.
  func pickPhotos(from presenter: UIViewController, completion: @escaping ([String]) -> Void) {
    guard begin(completion) else { return }
    showPhotos(from: presenter)
  }

  /// Any files from the Files app, as outbox paths.
  func pickFiles(from presenter: UIViewController, completion: @escaping ([String]) -> Void) {
    guard begin(completion) else { return }
    showFiles(from: presenter)
  }

  /// False (and an empty answer) when a picker is already open.
  private func begin(_ completion: @escaping ([String]) -> Void) -> Bool {
    if self.completion != nil {
      completion([])
      return false
    }
    self.completion = completion
    return true
  }

  private func finish(_ paths: [String]) {
    let done = completion
    completion = nil
    done?(paths)
  }

  // MARK: Photos

  private func showPhotos(from presenter: UIViewController) {
    var config = PHPickerConfiguration()
    config.selectionLimit = 0
    config.filter = .any(of: [.images, .videos])
    // The original file (HEIC stays HEIC), not a converted copy; converting
    // is `PhotoPreparer`'s step, asked for by Dart.
    config.preferredAssetRepresentationMode = .current
    let picker = PHPickerViewController(configuration: config)
    picker.delegate = self
    picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
    picker.dismiss(animated: true)
    if results.isEmpty {
      finish([])
      return
    }
    let group = DispatchGroup()
    var paths = [String?](repeating: nil, count: results.count)
    let lock = NSLock()
    for (index, result) in results.enumerated() {
      let provider = result.itemProvider
      guard let type = Self.mediaType(of: provider) else { continue }
      group.enter()
      provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { url, error in
        defer { group.leave() }
        guard let url = url else {
          NSLog("FerryBeam: could not load a picked item: %@", "\(String(describing: error))")
          return
        }
        // The file is deleted when this callback returns: copy it now.
        let name = Self.fileName(suggested: provider.suggestedName, type: type, fallback: url)
        let copied = Self.intoOutbox(url, name: name, move: false)
        lock.lock()
        paths[index] = copied
        lock.unlock()
      }
    }
    group.notify(queue: .main) { [weak self] in
      self?.finish(paths.compactMap { $0 })
    }
  }

  /// The first type the item offers that is an image or a movie, so the
  /// original format is kept.
  private static func mediaType(of provider: NSItemProvider) -> UTType? {
    for id in provider.registeredTypeIdentifiers {
      if let type = UTType(id), type.conforms(to: .image) || type.conforms(to: .movie) {
        return type
      }
    }
    return nil
  }

  private static func fileName(suggested: String?, type: UTType, fallback: URL) -> String {
    guard let base = suggested, !base.isEmpty else { return fallback.lastPathComponent }
    if let ext = type.preferredFilenameExtension, (base as NSString).pathExtension.isEmpty {
      return base + "." + ext
    }
    return base
  }

  // MARK: Files

  private func showFiles(from presenter: UIViewController) {
    let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: true)
    picker.allowsMultipleSelection = true
    picker.delegate = self
    picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
    // `asCopy`: these are copies in the app's temporary Inbox, ours to move.
    finish(urls.compactMap { Self.intoOutbox($0, name: $0.lastPathComponent, move: true) })
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    finish([])
  }

  /// Swiping a picker down.
  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
    finish([])
  }

  // MARK: Outbox

  /// `Library/Caches/outbox`. Dart deletes a copy when its timeline entry is
  /// deleted, when the device starts over, and at start for copies no entry
  /// points at (`lib/state/outbox.dart`).
  static func outboxRoot() -> URL {
    FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first!
      .appendingPathComponent("outbox", isDirectory: true)
  }

  private static func intoOutbox(_ source: URL, name: String, move: Bool) -> String? {
    let fm = FileManager.default
    let dir = outboxRoot().appendingPathComponent(UUID().uuidString, isDirectory: true)
    // A plain file name only.
    var safe = (name as NSString).lastPathComponent
    if safe.isEmpty || safe == "." || safe == ".." { safe = "file" }
    let target = dir.appendingPathComponent(safe, isDirectory: false)
    do {
      try fm.createDirectory(at: dir, withIntermediateDirectories: true)
      if move {
        try fm.moveItem(at: source, to: target)
      } else {
        try fm.copyItem(at: source, to: target)
      }
      return target.path
    } catch {
      NSLog("FerryBeam: could not keep a picked file: %@", "\(error)")
      return nil
    }
  }
}

/// Makes photos in the outbox smaller, and readable everywhere, before they
/// are sent (`preparePhotos`). Same rule as `PhotoPreparer.kt` on Android.
/// The format is read from the file's content, not its name.
///
/// Size limit: a picture whose short edge is over [maxShortEdge] is scaled
/// down to that short edge; a smaller one keeps its size (long screenshots
/// and panoramas are not shrunk by their length).
///
/// * HEIC / HEIF always becomes a JPEG, `<name>.jpg`, within the size limit;
/// * a JPEG whose short edge is over [maxShortEdge] is scaled and re-encoded
///   under its own name; a smaller JPEG is never re-encoded;
/// * a PNG with no transparent pixel becomes a JPEG, `<name>.jpg`, within
///   the size limit; a PNG with any pixel that is not fully opaque, and an
///   animated PNG, is left as it is;
/// * a converted JPEG or PNG is used only if it is smaller in bytes than the
///   source, otherwise the source is kept; HEIC / HEIF is converted whatever
///   the size, as many devices cannot show it;
/// * everything else (GIF, WebP, AVIF, RAW, videos, other files) is left as
///   it is;
/// * a picture that would need more than [maxPixels] pixels in memory is
///   left as it is: a PNG counts at its full size (it may be decoded whole),
///   JPEG and HEIC at the target size (their decoders sample down while
///   reading).
///
/// A prepared photo is a JPEG at [jpegQuality], with the orientation applied
/// to the pixels (written as "up"), in sRGB (Display P3 colours are
/// converted), and keeps the source's metadata (capture time, camera) except
/// location: the GPS and IPTC dictionaries are dropped. It is written next to
/// the original in the same outbox folder and the original is deleted.
/// Whatever goes wrong, the original is kept and its path returned: preparing
/// never makes a send fail.
///
/// One log line per photo, without file names, so real sizes can be read
/// from the device log:
/// `FerryBeam: photo prepared: public.heic 4032x3024 1234567 B -> public.jpeg 2048x1536 456789 B`
/// or `FerryBeam: photo kept: public.png 1170x2532 345678 B (transparent)`.
enum PhotoPreparer {
  /// Short edge of a prepared photo at most, in pixels.
  static let maxShortEdge = 1536
  /// JPEG quality of a prepared photo, 0...1.
  static let jpegQuality = 0.8
  /// Pictures that would need more pixels than this in memory (400 MB at 4
  /// bytes a pixel, held about twice while converting) are sent as they
  /// are: iOS ends an app that uses too much memory instead of reporting a
  /// failure. The same limit as `maxDecodePixels` in
  /// `lib/ui/files/safe_image.dart`. A 1080 x 12000 long screenshot is 13 M.
  static let maxPixels = 100_000_000

  /// One photo at a time, off the main thread.
  private static let queue = DispatchQueue(
    label: "app.ferrybeam.photo-preparer", qos: .userInitiated)

  /// [done] gets, on the main thread, a list of the same length and order as
  /// [paths]: each path unchanged, or the path of its converted file.
  static func prepare(_ paths: [String], done: @escaping ([String]) -> Void) {
    queue.async {
      let prepared = paths.map { path in autoreleasepool { Self.prepareOne(path) } }
      DispatchQueue.main.async { done(prepared) }
    }
  }

  private struct Failure: Error {
    let reason: String
  }

  /// Not converted by the rule (not a failure): the original is sent.
  private struct Skipped: Error {
    let reason: String
  }

  private static func prepareOne(_ path: String) -> String {
    let original = URL(fileURLWithPath: path).standardizedFileURL
    // Only copies FerryBeam made itself.
    guard original.path.hasPrefix(FilePicker.outboxRoot().standardizedFileURL.path + "/") else {
      return path
    }
    let bytes = fileSize(original)
    guard
      let source = CGImageSourceCreateWithURL(
        original as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
      let sourceType = CGImageSourceGetType(source)
    else {
      // Not an image (a video, a document): the log names it by extension.
      let named = UTType(filenameExtension: original.pathExtension)?.identifier ?? "unknown"
      NSLog("FerryBeam: photo kept: %@ 0x0 %ld B", named, bytes)
      return path
    }
    let type = sourceType as String
    let index = CGImageSourceGetPrimaryImageIndex(source)
    let properties =
      CGImageSourceCopyPropertiesAtIndex(source, index, nil) as? [String: Any] ?? [:]
    // As stored, before the orientation is applied.
    let width = properties[kCGImagePropertyPixelWidth as String] as? Int ?? 0
    let height = properties[kCGImagePropertyPixelHeight as String] as? Int ?? 0
    let longEdge = max(width, height)
    let shortEdge = min(width, height)
    let isHeif = type == UTType.heic.identifier || type == UTType.heif.identifier
    let isJpeg = type == UTType.jpeg.identifier
    let isPng = type == UTType.png.identifier
    let from = "\(type) \(width)x\(height) \(bytes) B"
    func kept(_ why: String? = nil) -> String {
      if let why = why {
        NSLog("FerryBeam: photo kept: %@ (%@)", from, why)
      } else {
        NSLog("FerryBeam: photo kept: %@", from)
      }
      return path
    }
    // The short edge is the same before and after the orientation is applied.
    let scaled = shortEdge > maxShortEdge
    let targetLongEdge =
      scaled
      ? max(1, Int((Double(longEdge) * Double(maxShortEdge) / Double(shortEdge)).rounded()))
      : longEdge
    let targetShortEdge = scaled ? maxShortEdge : shortEdge
    guard shortEdge > 0, isHeif || (isJpeg && scaled) || isPng else { return kept() }
    var checkOpaque = false
    if isPng {
      guard let png = pngInfo(original) else { return kept() }
      if png.animated || CGImageSourceGetCount(source) > 1 { return kept("animated") }
      checkOpaque = !png.opaque
    }
    // A PNG may be decoded whole; JPEG and HEIC are sampled down.
    let decodedPixels = isPng ? width * height : targetLongEdge * targetShortEdge
    if decodedPixels > maxPixels { return kept("too large to convert") }
    do {
      let prepared = try convert(
        source, index: index, properties: properties, maxPixelSize: targetLongEdge,
        original: original, keepName: isJpeg, checkOpaque: checkOpaque,
        // HEIC is converted for the devices that cannot show it; a JPEG or
        // PNG only to make it smaller.
        smallerThan: isHeif ? nil : bytes)
      NSLog(
        "FerryBeam: photo prepared: %@ -> %@ %ldx%ld %ld B", from, UTType.jpeg.identifier,
        prepared.width, prepared.height, fileSize(prepared.url))
      return prepared.url.path
    } catch let skipped as Skipped {
      return kept(skipped.reason)
    } catch {
      NSLog(
        "FerryBeam: photo not prepared, kept: %@ (%@)", from,
        (error as? Failure)?.reason ?? "\(error)")
      return path
    }
  }

  /// Writes the converted photo and puts it in place of [original].
  /// [maxPixelSize]: the long edge of the result. [checkOpaque]: throw
  /// [Skipped] if a pixel is not fully opaque. [smallerThan]: throw
  /// [Skipped] if the result has at least this many bytes.
  private static func convert(
    _ source: CGImageSource, index: Int, properties: [String: Any], maxPixelSize: Int,
    original: URL, keepName: Bool, checkOpaque: Bool, smallerThan: Int?
  ) throws -> (url: URL, width: Int, height: Int) {
    // Decoded straight at the target size, with the orientation applied.
    let decodeOptions =
      [
        kCGImageSourceCreateThumbnailFromImageAlways: true,
        kCGImageSourceCreateThumbnailWithTransform: true,
        kCGImageSourceThumbnailMaxPixelSize: maxPixelSize,
      ] as CFDictionary
    guard let decoded = CGImageSourceCreateThumbnailAtIndex(source, index, decodeOptions) else {
      throw Failure(reason: "could not decode")
    }
    // The header cannot always tell: a PNG with an alpha channel is often
    // opaque in every pixel.
    if checkOpaque, !isOpaque(decoded) {
      throw Skipped(reason: "transparent")
    }
    let pixels = try inSRGB(decoded)

    let fm = FileManager.default
    let dir = original.deletingLastPathComponent()
    let partial = dir.appendingPathComponent(
      ".preparing-\(UUID().uuidString).jpg", isDirectory: false)
    defer { try? fm.removeItem(at: partial) }
    let withMetadata = metadata(properties, width: pixels.width, height: pixels.height)
    if !writeJpeg(pixels, properties: withMetadata, to: partial) {
      NSLog("FerryBeam: writing a photo with its metadata failed; writing it without")
      try? fm.removeItem(at: partial)
      guard writeJpeg(pixels, properties: [:], to: partial) else {
        throw Failure(reason: "could not write")
      }
    }
    if let limit = smallerThan {
      let written = fileSize(partial)
      if written >= limit {
        throw Skipped(reason: "converted \(written) B, not smaller")
      }
    }

    // A JPEG keeps its name, so does a HEIC or PNG that was already called
    // `.jpg`.
    var target = dir.appendingPathComponent(
      original.deletingPathExtension().lastPathComponent + ".jpg", isDirectory: false)
    let replacesOriginal =
      keepName || target.lastPathComponent.lowercased() == original.lastPathComponent.lowercased()
    if replacesOriginal { target = original }
    let placed: URL
    do {
      if fm.fileExists(atPath: target.path) {
        placed = try fm.replaceItemAt(target, withItemAt: partial) ?? target
      } else {
        try fm.moveItem(at: partial, to: target)
        placed = target
      }
    } catch {
      throw Failure(reason: "could not put in place: \(error)")
    }
    if !replacesOriginal {
      do {
        try fm.removeItem(at: original)
      } catch {
        // The outbox folder, and the original in it, goes when its entry does.
        NSLog("FerryBeam: could not delete a converted photo's original: %@", "\(error)")
      }
    }
    return (placed, pixels.width, pixels.height)
  }

  /// Whether every pixel of [image] is fully opaque. An image without an
  /// alpha channel is; otherwise its alpha is drawn, unscaled, into an 8-bit
  /// alpha-only bitmap and read. False if that bitmap cannot be made, so the
  /// picture is kept.
  private static func isOpaque(_ image: CGImage) -> Bool {
    switch image.alphaInfo {
    case .none, .noneSkipFirst, .noneSkipLast:
      return true
    default:
      break
    }
    let width = image.width
    let height = image.height
    guard
      let context = CGContext(
        data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpaceCreateDeviceGray(), bitmapInfo: CGImageAlphaInfo.alphaOnly.rawValue)
    else { return false }
    let rect = CGRect(x: 0, y: 0, width: width, height: height)
    context.clear(rect)
    context.interpolationQuality = .none
    context.setBlendMode(.copy)
    context.draw(image, in: rect)
    guard let data = context.data else { return false }
    let rowBytes = context.bytesPerRow
    let alpha = data.assumingMemoryBound(to: UInt8.self)
    for y in 0..<height {
      let row = alpha + y * rowBytes
      for x in 0..<width where row[x] != 255 {
        return false
      }
    }
    return true
  }

  /// What a PNG's chunks before the image data say: [opaque], certainly
  /// opaque (a colour type without alpha and no `tRNS`); [animated], an
  /// animated PNG (`acTL`). Nil if the file is not a readable PNG.
  private static func pngInfo(_ url: URL) -> (opaque: Bool, animated: Bool)? {
    // Mapped, not read: only the chunk headers are touched.
    guard let data = try? Data(contentsOf: url, options: .alwaysMapped) else { return nil }
    func byte(_ i: Int) -> Int { Int(data[data.startIndex + i]) }
    func word(_ i: Int) -> Int {
      (byte(i) << 24) | (byte(i + 1) << 16) | (byte(i + 2) << 8) | byte(i + 3)
    }
    func name(_ i: Int) -> String {
      let start = data.startIndex + i
      return String(decoding: data[start..<(start + 4)], as: UTF8.self)
    }
    var pos = 8  // after the signature
    var colourType = -1
    var transparency = false
    var animated = false
    scan: while pos + 8 <= data.count {
      let length = word(pos)
      switch name(pos + 4) {
      case "IHDR":
        // Width (4), height (4), bit depth (1), colour type.
        guard length >= 13, pos + 8 + 10 <= data.count else { return nil }
        colourType = byte(pos + 8 + 9)
      case "tRNS":
        transparency = true
      case "acTL":
        animated = true
      case "IDAT", "IEND":
        break scan
      default:
        break
      }
      pos += 12 + length
    }
    guard colourType >= 0 else { return nil }
    let opaque = [0, 2, 3].contains(colourType) && !transparency
    return (opaque: opaque, animated: animated)
  }

  /// [image] drawn into an 8-bit sRGB bitmap (colours converted, not
  /// relabelled), on white, since JPEG has no transparency.
  private static func inSRGB(_ image: CGImage) throws -> CGImage {
    guard let sRGB = CGColorSpace(name: CGColorSpace.sRGB),
      let context = CGContext(
        data: nil, width: image.width, height: image.height, bitsPerComponent: 8,
        bytesPerRow: 0, space: sRGB, bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)
    else { throw Failure(reason: "no sRGB bitmap") }
    let rect = CGRect(x: 0, y: 0, width: image.width, height: image.height)
    context.setFillColor(UIColor.white.cgColor)
    context.fill(rect)
    context.draw(image, in: rect)
    guard let converted = context.makeImage() else { throw Failure(reason: "no sRGB image") }
    return converted
  }

  /// The source's properties for the new file: without location, without
  /// what describes the source's pixels, with the new size and orientation
  /// "up".
  private static func metadata(_ source: [String: Any], width: Int, height: Int) -> [String: Any]
  {
    var properties = source
    properties.removeValue(forKey: kCGImagePropertyGPSDictionary as String)
    // IPTC can name the place (city, country) when another app edited the photo.
    properties.removeValue(forKey: kCGImagePropertyIPTCDictionary as String)
    for key in [
      kCGImagePropertyProfileName, kCGImagePropertyColorModel, kCGImagePropertyDepth,
      kCGImagePropertyHasAlpha,
      // A PNG source's own chunk details (gamma, interlace, animation).
      kCGImagePropertyPNGDictionary,
    ] {
      properties.removeValue(forKey: key as String)
    }
    let up = CGImagePropertyOrientation.up.rawValue
    properties[kCGImagePropertyPixelWidth as String] = width
    properties[kCGImagePropertyPixelHeight as String] = height
    properties[kCGImagePropertyOrientation as String] = up
    var tiff = properties[kCGImagePropertyTIFFDictionary as String] as? [String: Any] ?? [:]
    tiff[kCGImagePropertyTIFFOrientation as String] = up
    properties[kCGImagePropertyTIFFDictionary as String] = tiff
    if var exif = properties[kCGImagePropertyExifDictionary as String] as? [String: Any] {
      exif[kCGImagePropertyExifPixelXDimension as String] = width
      exif[kCGImagePropertyExifPixelYDimension as String] = height
      properties[kCGImagePropertyExifDictionary as String] = exif
    }
    return properties
  }

  private static func writeJpeg(_ image: CGImage, properties: [String: Any], to url: URL) -> Bool
  {
    guard
      let destination = CGImageDestinationCreateWithURL(
        url as CFURL, UTType.jpeg.identifier as CFString, 1, nil)
    else { return false }
    var options = properties
    options[kCGImageDestinationLossyCompressionQuality as String] = jpegQuality
    CGImageDestinationAddImage(destination, image, options as CFDictionary)
    return CGImageDestinationFinalize(destination)
  }

  private static func fileSize(_ url: URL) -> Int {
    let attributes = try? FileManager.default.attributesOfItem(atPath: url.path)
    return (attributes?[.size] as? NSNumber)?.intValue ?? 0
  }
}
