import Photos
import QuickLook
import UIKit
import UniformTypeIdentifiers

/// What iPhone can do with a file FerryBeam has received
/// (`lib/ui/files/file_actions.dart`): preview it with Quick Look, hand it to
/// another app through the share sheet, save it to Photos or to Files.
///
/// Every path is checked against the directory that holds received files
/// (`setFilesRoot`, first call wins): it must be a finished regular file
/// below it, never a partial download (`.fbpart`). Nothing here writes to
/// that directory; Quick Look gets editing turned off so Markup cannot
/// change a received file in place.
final class ReceivedFiles: NSObject, QLPreviewControllerDataSource, QLPreviewControllerDelegate,
  UIDocumentPickerDelegate, UIAdaptivePresentationControllerDelegate
{
  private var root: URL?
  private var previewURL: URL?
  private var exportCompletion: ((String?) -> Void)?

  func setRoot(_ path: String) {
    guard root == nil, !path.isEmpty else { return }
    root = URL(fileURLWithPath: path, isDirectory: true).resolvingSymlinksInPath()
      .standardizedFileURL
  }

  /// The file at [path] if it is a finished file inside the received-files
  /// directory; nil otherwise.
  func checked(_ path: String?) -> URL? {
    guard let root = root, let path = path, !path.isEmpty else { return nil }
    let url = URL(fileURLWithPath: path).resolvingSymlinksInPath().standardizedFileURL
    let base = root.path.hasSuffix("/") ? root.path : root.path + "/"
    guard url.path.hasPrefix(base), !url.lastPathComponent.hasSuffix(".fbpart") else {
      NSLog("FerryBeam: refused a file outside received files")
      return nil
    }
    var isDirectory: ObjCBool = false
    guard FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory),
      !isDirectory.boolValue
    else { return nil }
    return url
  }

  // MARK: Quick Look

  /// "opened", "noApp" (Quick Look cannot show this kind of file) or
  /// "failed".
  func preview(_ url: URL, from presenter: UIViewController) -> String {
    guard QLPreviewController.canPreview(url as NSURL) else { return "noApp" }
    previewURL = url
    let controller = QLPreviewController()
    controller.dataSource = self
    controller.delegate = self
    presenter.present(controller, animated: true)
    return "opened"
  }

  func numberOfPreviewItems(in controller: QLPreviewController) -> Int {
    previewURL == nil ? 0 : 1
  }

  func previewController(_ controller: QLPreviewController, previewItemAt index: Int)
    -> QLPreviewItem
  {
    (previewURL ?? URL(fileURLWithPath: "/")) as NSURL
  }

  /// No Markup: a received file stays as it arrived.
  func previewController(
    _ controller: QLPreviewController, editingModeFor previewItem: QLPreviewItem
  ) -> QLPreviewItemEditingMode {
    .disabled
  }

  func previewControllerDidDismiss(_ controller: QLPreviewController) {
    previewURL = nil
  }

  // MARK: Another app

  /// The share sheet: other apps, AirDrop, "Save to Files" and so on.
  func openWith(_ url: URL, from presenter: UIViewController) {
    let sheet = UIActivityViewController(activityItems: [url], applicationActivities: nil)
    anchor(sheet.popoverPresentationController, in: presenter)
    presenter.present(sheet, animated: true)
  }

  // MARK: Save

  /// Pictures and videos go to the photo library (add-only permission,
  /// asked the first time); anything else, or a picture Photos refuses,
  /// through the system's "Save to Files" sheet. Completes with "photos",
  /// "files", or nil when the user cancelled.
  func save(
    _ url: URL, kind: String, from presenter: UIViewController,
    completion: @escaping (Result<String?, Error>) -> Void
  ) {
    guard kind == "image" || kind == "video" else {
      exportToFiles(url, from: presenter, completion: completion)
      return
    }
    PHPhotoLibrary.requestAuthorization(for: .addOnly) { status in
      guard status == .authorized || status == .limited else {
        DispatchQueue.main.async {
          // No access to Photos: Files still works.
          self.exportToFiles(url, from: presenter, completion: completion)
        }
        return
      }
      PHPhotoLibrary.shared().performChanges({
        let request = PHAssetCreationRequest.forAsset()
        let options = PHAssetResourceCreationOptions()
        options.shouldMoveFile = false
        options.originalFilename = url.lastPathComponent
        request.addResource(with: kind == "video" ? .video : .photo, fileURL: url, options: options)
      }) { ok, error in
        DispatchQueue.main.async {
          if ok {
            completion(.success("photos"))
          } else {
            // A format Photos does not take: offer Files instead.
            NSLog("FerryBeam: Photos refused the file: %@", "\(String(describing: error))")
            self.exportToFiles(url, from: presenter, completion: completion)
          }
        }
      }
    }
  }

  private func exportToFiles(
    _ url: URL, from presenter: UIViewController,
    completion: @escaping (Result<String?, Error>) -> Void
  ) {
    if exportCompletion != nil {
      completion(.success(nil))
      return
    }
    exportCompletion = { destination in completion(.success(destination)) }
    // A copy: FerryBeam keeps its own until the user deletes it.
    let picker = UIDocumentPickerViewController(forExporting: [url], asCopy: true)
    picker.delegate = self
    picker.presentationController?.delegate = self
    presenter.present(picker, animated: true)
  }

  private func finishExport(_ destination: String?) {
    let done = exportCompletion
    exportCompletion = nil
    done?(destination)
  }

  func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL])
  {
    finishExport(urls.isEmpty ? nil : "files")
  }

  func documentPickerWasCancelled(_ controller: UIDocumentPickerViewController) {
    finishExport(nil)
  }

  func presentationControllerDidDismiss(_ presentationController: UIPresentationController) {
    finishExport(nil)
  }

  // MARK: Helpers

  /// iPad shows sheets as popovers, which need an anchor.
  private func anchor(_ popover: UIPopoverPresentationController?, in presenter: UIViewController) {
    guard let popover = popover else { return }
    popover.sourceView = presenter.view
    popover.sourceRect = CGRect(
      x: presenter.view.bounds.midX, y: presenter.view.bounds.midY, width: 1, height: 1)
    popover.permittedArrowDirections = []
  }
}
