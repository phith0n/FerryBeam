import PhotosUI
import UIKit
import UniformTypeIdentifiers

/// "Send a file" on iPhone: a small menu with Photos and Files, then the
/// system picker. Neither needs a permission: the photo picker runs out of
/// process and hands over only what the user picked.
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

  /// [anchor]: the button that opened the menu, in [presenter]'s view. Since
  /// iOS 26 the action sheet is a popover on iPhone too, with an arrow.
  func pick(
    from presenter: UIViewController, anchor: CGRect? = nil,
    completion: @escaping ([String]) -> Void
  ) {
    if self.completion != nil {
      // A picker is already open.
      completion([])
      return
    }
    self.completion = completion
    let menu = UIAlertController(title: nil, message: nil, preferredStyle: .actionSheet)
    menu.addAction(
      UIAlertAction(title: NSLocalizedString("pick.photos", comment: ""), style: .default) {
        [weak self] _ in self?.showPhotos(from: presenter)
      })
    menu.addAction(
      UIAlertAction(title: NSLocalizedString("pick.files", comment: ""), style: .default) {
        [weak self] _ in self?.showFiles(from: presenter)
      })
    menu.addAction(
      UIAlertAction(title: NSLocalizedString("pick.cancel", comment: ""), style: .cancel) {
        [weak self] _ in self?.finish([])
      })
    if let popover = menu.popoverPresentationController {
      popover.sourceView = presenter.view
      popover.sourceRect =
        anchor
        ?? CGRect(
          x: presenter.view.bounds.midX, y: presenter.view.bounds.maxY - 80, width: 1, height: 1)
      popover.permittedArrowDirections = .down
    }
    presenter.present(menu, animated: true)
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
    // The original file (HEIC stays HEIC), not a converted copy.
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
