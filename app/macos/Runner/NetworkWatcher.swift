import Foundation
import Network

/// Tells the Rust core when the network changes (Wi-Fi joined or lost, a
/// cable plugged in, VPN up), the macOS counterpart of the
/// `ConnectivityManager` callback on Android.
///
/// It calls the bridge library's `ferrybeam_network_changed`
/// (`rust/src/apple.rs`) directly rather than going through Dart, so it
/// works whatever the UI is doing. The symbol is looked up in the already
/// loaded `ferrybeam_bridge.framework`; before that is loaded there is no
/// node to tell.
final class NetworkWatcher {
  private let monitor = NWPathMonitor()
  private let queue = DispatchQueue(label: "app.ferrybeam.network")
  private var last: String?
  private var pending: DispatchWorkItem?

  private typealias NetworkChanged = @convention(c) () -> Void
  private var networkChanged: NetworkChanged?

  func start() {
    monitor.pathUpdateHandler = { [weak self] path in
      self?.handle(path)
    }
    monitor.start(queue: queue)
  }

  /// A short description of what matters to the core: whether there is a
  /// network and over which interfaces.
  private static func summary(_ path: NWPath) -> String {
    let interfaces = path.availableInterfaces.map { "\($0.name)" }.sorted()
    return "\(path.status) \(interfaces.joined(separator: ","))"
  }

  private func handle(_ path: NWPath) {
    let summary = Self.summary(path)
    // The first update only reports the state at start-up.
    guard let previous = last else {
      last = summary
      return
    }
    guard previous != summary else { return }
    last = summary
    FbLog.info("network changed (\(summary))")
    // Interfaces come and go in bursts; tell the core once things settle.
    pending?.cancel()
    let work = DispatchWorkItem { [weak self] in self?.forward() }
    pending = work
    queue.asyncAfter(deadline: .now() + .milliseconds(500), execute: work)
  }

  private func forward() {
    if networkChanged == nil,
      let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "ferrybeam_network_changed")
    {
      networkChanged = unsafeBitCast(symbol, to: NetworkChanged.self)
    }
    networkChanged?()
  }
}

/// Lines from Swift into FerryBeam's persistent log
/// (`<data dir>/logs/ferrybeam.log`, as `app::macos: ...`), through the
/// bridge library's `ferrybeam_log` (`rust/src/apple.rs`). Before a node has
/// opened the log the line waits in memory. Never pass message text, file
/// names, tokens or pairing codes.
enum FbLog {
  private typealias Write = @convention(c) (Int32, UnsafePointer<CChar>) -> Void
  private static let write: Write? = {
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "ferrybeam_log") else {
      return nil
    }
    return unsafeBitCast(symbol, to: Write.self)
  }()

  static func info(_ message: String) { send(0, message) }

  static func warn(_ message: String) { send(1, message) }

  private static func send(_ level: Int32, _ message: String) {
    NSLog("FerryBeam: %@", message)
    message.withCString { write?(level, $0) }
  }
}
