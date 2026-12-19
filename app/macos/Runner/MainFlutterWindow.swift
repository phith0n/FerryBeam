import Cocoa
import FlutterMacOS
import Quartz

class MainFlutterWindow: NSWindow {
  private(set) var desktop: DesktopIntegration?

  override func awakeFromNib() {
    // Dart's `main(args)` gets the command line like on Windows. Builds
    // without test hooks ignore everything but `--minimized` (see
    // lib/launch_options.dart).
    let arguments = Array(CommandLine.arguments.dropFirst())
    let project = FlutterDartProject()
    project.dartEntrypointArguments = arguments
    // Run Dart now, not when the window first appears: the window stays
    // hidden for `--minimized` and for a second instance, and Dart is what
    // starts the node (and decides about the second instance).
    let engine = FlutterEngine(name: "ferrybeam", project: project)
    engine.run(withEntrypoint: nil)
    let flutterViewController = FlutterViewController(
      engine: engine, nibName: nil, bundle: nil)
    let windowFrame = self.frame
    self.contentViewController = flutterViewController
    self.setFrame(windowFrame, display: true)
    self.title = "FerryBeam"
    self.minSize = NSSize(width: 360, height: 480)
    // Closing hides the window; FerryBeam keeps receiving in the background.
    self.isReleasedWhenClosed = false

    RegisterGeneratedPlugins(registry: flutterViewController)
    BleLink.register(with: flutterViewController.engine.binaryMessenger)

    let hidden = arguments.contains("--minimized") || Self.launchedAsLoginItem()
    desktop = DesktopIntegration(
      window: self, messenger: flutterViewController.engine.binaryMessenger, startHidden: hidden)

    super.awakeFromNib()
  }

  // Quick Look looks for a controller along the responder chain; the
  // window takes it while FerryBeam is showing one of its files.

  override func acceptsPreviewPanelControl(_ panel: QLPreviewPanel!) -> Bool {
    desktop?.files.previewURL != nil
  }

  override func beginPreviewPanelControl(_ panel: QLPreviewPanel!) {
    desktop?.files.beginPreview(panel)
  }

  override func endPreviewPanelControl(_ panel: QLPreviewPanel!) {
    desktop?.files.endPreview(panel)
  }

  private static func launchedAsLoginItem() -> Bool {
    guard let event = NSAppleEventManager.shared().currentAppleEvent else { return false }
    return event.eventID == kAEOpenApplication
      && event.paramDescriptor(forKeyword: keyAEPropData)?.enumCodeValue == keyAELaunchedAsLogInItem
  }
}
