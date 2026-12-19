#if os(iOS)
  import Flutter
#else
  import FlutterMacOS
#endif
import CoreBluetooth
import Foundation

/// Bluetooth LE link layer for the `app.ferrybeam/ble` channel
/// (docs/architecture/bluetooth.md, "GATT service" and "Native contract"),
/// the Apple counterpart of `BleLink.kt`
/// (Android) and `ble_link.cpp` (Windows). The same file is in
/// `ios/Runner/` and `macos/Runner/`; keep the two copies identical.
///
/// It only moves opaque chunks: it does not know who a peer is, never looks
/// inside a chunk, and never splits or joins them. Recognising peers,
/// fragmenting packets and flow control are all in the Rust core.
///
/// Both roles at once: as central it scans for the FerryBeam service and
/// connects (GATT client: writes RX without response, receives TX
/// notifications); as peripheral it publishes the service and advertises it
/// (receives RX writes, notifies TX).
///
/// Threading: both CoreBluetooth managers deliver their callbacks on
/// `queue`, a serial queue, and every piece of state marked below is only
/// touched there. Calls from Dart arrive on the main thread and hop onto
/// `queue`; calls into Dart hop back to the main thread, in order.
///
/// `reset` (and a new engine) bumps an epoch on both sides; events that were
/// on their way to Dart from before the reset are dropped on the main
/// thread, so a new Dart node never sees links of the previous one.
///
/// Permission: creating a CoreBluetooth manager shows the system's
/// Bluetooth permission dialog when the user has not decided yet. Nothing
/// is created before `requestPermission` (or `start` once allowed).
///
/// Background (iOS): the app declares no Bluetooth background mode
/// (2026-11-20: a suspended iPhone kept being woken by other devices
/// connecting to it), so on iOS Bluetooth only works while FerryBeam is in
/// the foreground; iOS stops it when the app is suspended. Scanning still
/// names the service. No state restoration.
///
/// Peripheral side: CoreBluetooth cannot drop a connected central, so
/// `disconnect` on such a link only abandons it (`linkDown` is reported,
/// its writes are ignored) until the central unsubscribes; with `ban`, the
/// same central is ignored for 10 minutes when it subscribes again. Same
/// as Windows.
final class BleLink: NSObject {
  private static let channelName = "app.ferrybeam/ble"

  private static let serviceUUID = CBUUID(string: "1271f6b1-9285-47cf-ad1e-f5071bd2fa4b")
  private static let rxUUID = CBUUID(string: "d78143b4-326f-4bda-abe9-0c05a408d080")
  private static let txUUID = CBUUID(string: "71c1dcb9-ae6e-4734-bc2a-9b78960bdea9")

  private static let maxChunk = 509
  /// ATT MTU 23 minus 3: what a connection without an MTU exchange carries.
  private static let minChunk = 20
  private static let maxLinks = 4
  /// Links where peers connected to us (peripheral side), as on Android and
  /// Windows.
  private static let maxPeerLinks = 8
  private static let maxQueued = 1024
  /// Chunks kept for a link that is not reported up yet.
  private static let maxEarly = 64
  /// Centrals whose writes are kept before they subscribe.
  private static let maxEarlyCentrals = 8

  /// Connect + discovery + subscription must finish in this time.
  private static let setupTimeout: TimeInterval = 10
  /// After a failed attempt or a central link that went down, leave that
  /// peripheral alone this long.
  private static let backoffTime: TimeInterval = 30
  private static let banTime: TimeInterval = 10 * 60
  /// A cancelled connection is not retried before its disconnect callback
  /// (or this long, should it never come).
  private static let cancelGrace: TimeInterval = 10
  /// Discovery reports a peripheral once per scan, and in the background
  /// iOS coalesces repeats anyway: one that was skipped (backing off, too
  /// many links) is only seen again after the scan restarts.
  private static let rescanInterval: TimeInterval = 15
  private static let retryDelay: TimeInterval = 30
  /// A central may subscribe before its MTU exchange is done; wait this long
  /// for a larger MTU before reporting the link (as on Windows).
  private static let mtuWait: TimeInterval = 1
  private static let mtuPoll: TimeInterval = 0.05
  /// Safety net in case the "ready to send again" callback never comes.
  private static let stallCheck: TimeInterval = 0.5

  private static let shared = BleLink()

  /// Creates the channel on [messenger] and serves it from now on. Call
  /// once per Flutter engine; a later call (a new engine) takes over and
  /// drops everything the previous one had.
  static func register(with messenger: FlutterBinaryMessenger) {
    let channel = FlutterMethodChannel(name: channelName, binaryMessenger: messenger)
    let link = shared
    channel.setMethodCallHandler { call, result in link.handle(call, result: result) }
    link.attach(channel)
  }

  // MARK: Types (queue only)

  private final class Link {
    let id: Int
    let central: Bool
    /// The peripheral's identifier (central side) or the central's
    /// (peripheral side).
    let key: UUID
    /// Central side.
    weak var client: Client?
    /// Peripheral side.
    let subscriber: CBCentral?
    var maxChunk = BleLink.minChunk
    /// `linkUp` reported.
    var up = false
    var dead = false
    var queue: [Data] = []
    var early: [Data] = []
    /// Chunks handed to CoreBluetooth so far (for the stall check).
    var handedOver = 0
    var stallCheckPending = false

    init(id: Int, central: Bool, key: UUID, client: Client?, subscriber: CBCentral?) {
      self.id = id
      self.central = central
      self.key = key
      self.client = client
      self.subscriber = subscriber
    }
  }

  private enum Stage: String {
    case connecting, discovering, characteristics, subscribing, up
  }

  /// A connection we make to an advertiser; holds the CBPeripheral strongly
  /// (CoreBluetooth cancels the connection of a peripheral that is freed).
  private final class Client {
    let peripheral: CBPeripheral
    var stage = Stage.connecting
    var rx: CBCharacteristic?
    var link: Link?
    var closed = false
    var timeout: DispatchWorkItem?
    /// Notifications that beat our own subscription confirmation.
    var early: [Data] = []

    init(_ peripheral: CBPeripheral) { self.peripheral = peripheral }

    var id: UUID { peripheral.identifier }
  }

  private enum ServiceState { case none, adding, added }

  // MARK: State

  // Main thread only.
  private var channel: FlutterMethodChannel?
  private var mainEpoch = 0

  // Everything below: `queue` only.
  private let queue = DispatchQueue(label: "app.ferrybeam.ble")
  private var epoch = 0
  private var centralMgr: CBCentralManager?
  private var peripheralMgr: CBPeripheralManager?
  private var permissionWaiters: [FlutterResult] = []

  /// Dart asked for `start` and has not called `stop` or `reset`.
  private var wanted = false
  /// The last `start` asked for scanning too (`scan`, missing = true).
  /// Without it only advertising runs; links stay (docs/architecture/bluetooth.md, "Native contract").
  private var wantScan = true
  private var reportedOn: Bool?
  /// Report the adapter state at the next settled moment even if unchanged
  /// (every `start` gets an answer).
  private var reportNext = false

  private var nextLink = 1
  /// Links reported up and not down yet.
  private var links: [Int: Link] = [:]
  /// Central side: our connections, by peripheral identifier.
  private var clients: [UUID: Client] = [:]
  /// Peripheral side: subscribed centrals that are links (up or coming up).
  private var peers: [UUID: Link] = [:]
  /// Subscribed centrals that are not links (abandoned or banned).
  private var ignoredCentrals: Set<UUID> = []
  /// Writes from centrals that have not subscribed yet.
  private var earlyWrites: [UUID: [Data]] = [:]
  private var earlyOrder: [UUID] = []

  /// Identifier -> until (`ProcessInfo.systemUptime`).
  private var backoff: [UUID: TimeInterval] = [:]
  private var banned: [UUID: TimeInterval] = [:]
  private var cancelling: [UUID: TimeInterval] = [:]

  private var scanning = false
  private var rescanNeeded = false
  private var rescanTimer: DispatchWorkItem?

  private var serviceState = ServiceState.none
  private var txChar: CBMutableCharacteristic?
  /// The service `add` was last called with: a `didAdd` for an earlier one
  /// (from before a reset) is ignored.
  private var pendingService: CBMutableService?
  private var advertising = false
  private var serviceRetry: DispatchWorkItem?
  private var advertiseRetry: DispatchWorkItem?
  /// `updateValue` refused (the shared transmit queue is full); waiting for
  /// `peripheralManagerIsReady(toUpdateSubscribers:)`.
  private var notifyBlocked = false
  private var notifyStallPending = false

  private var pendingSent: [Int: Int] = [:]
  private var sentFlushScheduled = false

  private override init() {
    super.init()
  }

  // MARK: Flutter side (main thread)

  private func attach(_ channel: FlutterMethodChannel) {
    self.channel = channel
    // Whatever the previous engine's node had is gone with it.
    mainEpoch += 1
    queue.async { self.reset() }
  }

  private func handle(_ call: FlutterMethodCall, result: @escaping FlutterResult) {
    let args = call.arguments as? [String: Any]
    switch call.method {
    case "permission":
      queue.async {
        let status = self.permissionStatus()
        DispatchQueue.main.async { result(status) }
      }
    case "requestPermission":
      queue.async { self.requestPermission(result) }
    case "start":
      let scan = (call.arguments as? [String: Any])?["scan"] as? Bool ?? true
      queue.async { self.start(scan: scan) }
      result(nil)
    case "stop":
      queue.async { self.stop() }
      result(nil)
    case "reset":
      // Paired with `epoch += 1` in reset(): events already on their way
      // belong to the previous node.
      mainEpoch += 1
      queue.async { self.reset() }
      result(nil)
    case "send":
      guard let link = (args?["link"] as? NSNumber)?.intValue,
        let data = (args?["data"] as? FlutterStandardTypedData)?.data
      else {
        result(
          FlutterError(
            code: "bad_args", message: "send expects {link:int, data:Uint8List}", details: nil))
        return
      }
      queue.async { self.send(link, data) }
      result(nil)
    case "disconnect":
      guard let link = (args?["link"] as? NSNumber)?.intValue else {
        result(
          FlutterError(
            code: "bad_args", message: "disconnect expects {link:int, ban:bool}", details: nil))
        return
      }
      let ban = (args?["ban"] as? NSNumber)?.boolValue ?? false
      queue.async { self.disconnect(link, ban: ban) }
      result(nil)
    default:
      result(FlutterMethodNotImplemented)
    }
  }

  /// Queue: sends one event to Dart on the main thread, unless a reset
  /// happened in between.
  private func emit(_ method: String, _ args: [String: Any]) {
    let tag = epoch
    DispatchQueue.main.async {
      guard self.mainEpoch == tag else { return }
      self.channel?.invokeMethod(method, arguments: args)
    }
  }

  private static func log(_ message: String) {
    NSLog("FerryBeam: ble: %@", message)
  }

  private static func now() -> TimeInterval { ProcessInfo.processInfo.systemUptime }

  // MARK: Permission

  private func permissionStatus() -> String {
    switch CBManager.authorization {
    case .allowedAlways:
      if centralMgr?.state == .unsupported { return "unsupported" }
      return "granted"
    case .notDetermined:
      return "needed"
    case .denied, .restricted:
      return "denied"
    @unknown default:
      return "denied"
    }
  }

  private func requestPermission(_ result: @escaping FlutterResult) {
    switch CBManager.authorization {
    case .notDetermined:
      permissionWaiters.append(result)
      // Creating a manager is what shows the system dialog; the answer
      // arrives as a state update (centralManagerDidUpdateState).
      if centralMgr == nil {
        Self.log("asking for permission")
        makeCentral()
      }
    case .allowedAlways:
      DispatchQueue.main.async { result("granted") }
    default:
      DispatchQueue.main.async { result("denied") }
    }
  }

  private func answerPermissionWaiters() {
    guard !permissionWaiters.isEmpty else { return }
    let authorization = CBManager.authorization
    guard authorization != .notDetermined else { return }
    let status = authorization == .allowedAlways ? "granted" : "denied"
    let waiters = permissionWaiters
    permissionWaiters.removeAll()
    Self.log("permission \(status)")
    DispatchQueue.main.async { waiters.forEach { $0(status) } }
  }

  private func makeCentral() {
    centralMgr = CBCentralManager(
      delegate: self, queue: queue,
      options: [CBCentralManagerOptionShowPowerAlertKey: false])
  }

  private func makePeripheral() {
    peripheralMgr = CBPeripheralManager(
      delegate: self, queue: queue,
      options: [CBPeripheralManagerOptionShowPowerAlertKey: false])
  }

  // MARK: Start, stop, reset

  /// Advertises; with [scan] also scans (and connects). Without it,
  /// scanning stops at once and the rescan timer stays off; advertising and
  /// links are untouched.
  private func start(scan: Bool) {
    if !wanted {
      Self.log("start (scan \(scan))")
    } else if scan != wantScan {
      Self.log("scan \(scan)")
    }
    wanted = true
    wantScan = scan
    if !scan { stopScan() }
    reportNext = true
    apply()
  }

  /// Stops looking and being found; links that are up stay.
  private func stop() {
    guard wanted else { return }
    Self.log("stop")
    wanted = false
    stopScan()
    stopAdvertising()
    serviceRetry?.cancel()
    serviceRetry = nil
    for client in Array(clients.values) where client.link == nil {
      closeClient(client)
    }
  }

  /// Back to a clean slate for a new (or no) Dart node: stop looking and
  /// being found, close every link and connection without reporting them,
  /// unpublish the service (subscriptions from before go with it), forget
  /// bans and back-offs. Link ids keep counting up.
  private func reset() {
    epoch += 1
    let count = links.count + peers.count + clients.count
    wanted = false
    wantScan = true
    stopScan()
    stopAdvertising()
    for link in Array(links.values) + Array(peers.values) {
      dropLink(link, report: false)
    }
    for client in Array(clients.values) {
      closeClient(client)
    }
    peers.removeAll()
    ignoredCentrals.removeAll()
    earlyWrites.removeAll()
    earlyOrder.removeAll()
    serviceRetry?.cancel()
    serviceRetry = nil
    if let pm = peripheralMgr, pm.state == .poweredOn, serviceState != .none {
      pm.removeAllServices()
    }
    serviceState = .none
    txChar = nil
    notifyBlocked = false
    backoff.removeAll()
    banned.removeAll()
    pendingSent.removeAll()
    reportedOn = nil
    reportNext = false
    Self.log("reset (\(count) links and connections forgotten)")
  }

  /// Brings both roles in line with `wanted` and the managers' states, and
  /// reports the adapter. Called after every change of either.
  private func apply() {
    // Only once allowed: creating a manager before that shows the dialog.
    if wanted && CBManager.authorization == .allowedAlways {
      if centralMgr == nil { makeCentral() }
      if peripheralMgr == nil { makePeripheral() }
    }
    let centralOn = centralMgr?.state == .poweredOn
    let peripheralOn = peripheralMgr?.state == .poweredOn
    // Links of a role that went away are reported down first...
    if !centralOn { centralRoleLost() }
    if !peripheralOn { peripheralRoleLost() }
    if wanted {
      if centralOn && wantScan { startScan() }
      if peripheralOn { publish() }
    }
    // ...then the adapter. A manager that has not told its state yet
    // (just created) is waited for, unless the other one is already on.
    let on = centralOn || peripheralOn
    let settled =
      on || (Self.settled(centralMgr?.state) && Self.settled(peripheralMgr?.state))
    guard settled, wanted || reportedOn != nil else { return }
    reportAdapter(on, force: reportNext)
    reportNext = false
  }

  private static func settled(_ state: CBManagerState?) -> Bool {
    guard let state = state else { return true }
    return state != .unknown && state != .resetting
  }

  private func reportAdapter(_ on: Bool, force: Bool) {
    if !force && reportedOn == on { return }
    reportedOn = on
    Self.log("adapter \(on ? "available" : "unavailable")")
    emit("adapter", ["on": on])
  }

  /// The central manager is not powered on: every CBPeripheral from it is
  /// invalid.
  private func centralRoleLost() {
    rescanTimer?.cancel()
    rescanTimer = nil
    scanning = false
    cancelling.removeAll()
    guard !clients.isEmpty else { return }
    Self.log("central role unavailable")
    for client in Array(clients.values) {
      if let link = client.link {
        Self.log("link \(link.id) lost (central, adapter)")
        dropLink(link, report: true)
      } else {
        closeClient(client)
      }
    }
  }

  /// The peripheral manager is not powered on: advertising has stopped and
  /// the published service is gone (it must be added again).
  private func peripheralRoleLost() {
    advertising = false
    advertiseRetry?.cancel()
    advertiseRetry = nil
    serviceRetry?.cancel()
    serviceRetry = nil
    serviceState = .none
    txChar = nil
    notifyBlocked = false
    ignoredCentrals.removeAll()
    earlyWrites.removeAll()
    earlyOrder.removeAll()
    guard !peers.isEmpty else { return }
    Self.log("peripheral role unavailable")
    for link in Array(peers.values) {
      if link.up { Self.log("link \(link.id) lost (peripheral, adapter)") }
      dropLink(link, report: true)
    }
    peers.removeAll()
  }

  private static func describe(_ state: CBManagerState) -> String {
    switch state {
    case .unknown: return "unknown"
    case .resetting: return "resetting"
    case .unsupported: return "unsupported"
    case .unauthorized: return "unauthorized"
    case .poweredOff: return "off"
    case .poweredOn: return "on"
    @unknown default: return "state \(state.rawValue)"
    }
  }

  // MARK: Back-off and bans

  /// Whether [id] is in [map] and not expired yet; drops expired entries.
  private static func blocked(
    _ map: inout [UUID: TimeInterval], _ id: UUID, _ now: TimeInterval
  ) -> Bool {
    guard let until = map[id] else { return false }
    if now < until { return true }
    map[id] = nil
    return false
  }

  private static func clampChunk(_ length: Int) -> Int {
    min(max(length, minChunk), maxChunk)
  }

  // MARK: Central: scanning

  private func startScan() {
    guard wantScan, let cm = centralMgr, cm.state == .poweredOn, !scanning else { return }
    cm.scanForPeripherals(
      withServices: [Self.serviceUUID],
      options: [CBCentralManagerScanOptionAllowDuplicatesKey: false])
    scanning = true
    rescanNeeded = false
    scheduleRescan()
  }

  private func stopScan() {
    rescanTimer?.cancel()
    rescanTimer = nil
    guard scanning else { return }
    scanning = false
    if let cm = centralMgr, cm.state == .poweredOn { cm.stopScan() }
  }

  private func scheduleRescan() {
    rescanTimer?.cancel()
    let work = DispatchWorkItem { self.rescanTick() }
    rescanTimer = work
    queue.asyncAfter(deadline: .now() + Self.rescanInterval, execute: work)
  }

  private func rescanTick() {
    rescanTimer = nil
    guard wanted, wantScan, scanning, let cm = centralMgr, cm.state == .poweredOn else {
      return
    }
    if rescanNeeded {
      rescanNeeded = false
      cm.stopScan()
      cm.scanForPeripherals(
        withServices: [Self.serviceUUID],
        options: [CBCentralManagerScanOptionAllowDuplicatesKey: false])
    }
    scheduleRescan()
  }

  private func onDiscovered(_ peripheral: CBPeripheral, _ advertisementData: [String: Any]) {
    guard wanted, wantScan, scanning, let cm = centralMgr, cm.state == .poweredOn else {
      return
    }
    if let connectable = advertisementData[CBAdvertisementDataIsConnectable] as? NSNumber,
      !connectable.boolValue
    {
      return
    }
    let id = peripheral.identifier
    if clients[id] != nil { return }
    let now = Self.now()
    if Self.blocked(&banned, id, now) || Self.blocked(&backoff, id, now)
      || Self.blocked(&cancelling, id, now)
    {
      rescanNeeded = true
      return
    }
    let settingUp = clients.values.filter { $0.link == nil }.count
    if links.values.filter({ $0.central }).count + settingUp >= Self.maxLinks {
      rescanNeeded = true
      return
    }
    connect(peripheral, cm)
  }

  // MARK: Central: connecting

  private func connect(_ peripheral: CBPeripheral, _ cm: CBCentralManager) {
    let client = Client(peripheral)
    clients[client.id] = client
    peripheral.delegate = self
    let timeout = DispatchWorkItem { [weak client] in
      guard let client = client, !client.closed, client.link == nil else { return }
      self.failClient(client, "set-up timed out at \(client.stage.rawValue)")
    }
    client.timeout = timeout
    queue.asyncAfter(deadline: .now() + Self.setupTimeout, execute: timeout)
    Self.log("connecting")
    cm.connect(peripheral, options: nil)
  }

  /// The live client for a callback about [peripheral], if any.
  private func currentClient(_ peripheral: CBPeripheral) -> Client? {
    guard let client = clients[peripheral.identifier], client.peripheral === peripheral,
      !client.closed
    else { return nil }
    return client
  }

  /// Gives up on a connection that never became a link; backs off.
  private func failClient(_ client: Client, _ why: String) {
    Self.log("connection failed: \(why)")
    closeClient(client)
    backoff[client.id] = Self.now() + Self.backoffTime
    rescanNeeded = true
  }

  private func closeClient(_ client: Client) {
    guard !client.closed else { return }
    client.closed = true
    client.timeout?.cancel()
    client.timeout = nil
    client.early.removeAll()
    if clients[client.id] === client { clients[client.id] = nil }
    let peripheral = client.peripheral
    if let cm = centralMgr, cm.state == .poweredOn, peripheral.state != .disconnected {
      // didDisconnectPeripheral follows; not connecting again before it.
      cancelling[client.id] = Self.now() + Self.cancelGrace
      cm.cancelPeripheralConnection(peripheral)
    }
  }

  /// A central link dropped without being asked to (either side): report
  /// it and look for the peripheral again at once, with no backoff
  /// (docs/architecture/bluetooth.md, "Native contract"). A link the core disconnects backs off in
  /// `disconnect`, a failed set-up in `failClient`.
  private func centralLinkLost(_ client: Client, _ link: Link, _ why: String) {
    Self.log("link \(link.id) lost (central, \(why))")
    dropLink(link, report: true)
    // Scanning filters duplicates: restart it so the peripheral is
    // reported again now rather than at the next rescan tick.
    rescanNeeded = true
    rescanTick()
  }

  // MARK: Peripheral: publishing and advertising

  private func publish() {
    guard let pm = peripheralMgr, pm.state == .poweredOn else { return }
    switch serviceState {
    case .none:
      if serviceRetry == nil { addService(pm) }
    case .adding:
      break
    case .added:
      startAdvertising(pm)
    }
  }

  private func addService(_ pm: CBPeripheralManager) {
    pm.removeAllServices()
    let rx = CBMutableCharacteristic(
      type: Self.rxUUID, properties: [.writeWithoutResponse], value: nil,
      permissions: [.writeable])
    let tx = CBMutableCharacteristic(
      type: Self.txUUID, properties: [.notify], value: nil, permissions: [.readable])
    let service = CBMutableService(type: Self.serviceUUID, primary: true)
    service.characteristics = [rx, tx]
    txChar = tx
    serviceState = .adding
    pendingService = service
    pm.add(service)
  }

  private func startAdvertising(_ pm: CBPeripheralManager) {
    guard wanted, serviceState == .added, !advertising, advertiseRetry == nil else { return }
    advertising = true
    // The service UUID and nothing else: no name. Every FerryBeam device
    // advertises the same bytes.
    pm.startAdvertising([CBAdvertisementDataServiceUUIDsKey: [Self.serviceUUID]])
  }

  private func stopAdvertising() {
    advertiseRetry?.cancel()
    advertiseRetry = nil
    guard advertising else { return }
    advertising = false
    if let pm = peripheralMgr, pm.state == .poweredOn { pm.stopAdvertising() }
  }

  private func retryLater(_ assign: (DispatchWorkItem) -> Void) {
    let work = DispatchWorkItem {
      self.serviceRetry = nil
      self.advertiseRetry = nil
      self.apply()
    }
    assign(work)
    queue.asyncAfter(deadline: .now() + Self.retryDelay, execute: work)
  }

  // MARK: Peripheral: subscribers

  private func onSubscribed(_ central: CBCentral) {
    let key = central.identifier
    if peers[key] != nil || ignoredCentrals.contains(key) { return }
    let early = earlyWrites.removeValue(forKey: key) ?? []
    earlyOrder.removeAll { $0 == key }
    if Self.blocked(&banned, key, Self.now()) {
      ignoredCentrals.insert(key)
      return
    }
    if peers.count >= Self.maxPeerLinks {
      Self.log("subscriber ignored (peripheral links full)")
      ignoredCentrals.insert(key)
      return
    }
    let link = Link(id: nextLink, central: false, key: key, client: nil, subscriber: central)
    nextLink += 1
    link.early = early
    peers[key] = link
    peripheralMgr?.setDesiredConnectionLatency(.low, for: central)
    activate(link, deadline: Self.now() + Self.mtuWait)
  }

  /// Reports a peripheral-side link up, once its MTU is known (or after
  /// `mtuWait`).
  private func activate(_ link: Link, deadline: TimeInterval) {
    guard !link.dead, peers[link.key] === link, let central = link.subscriber else { return }
    let length = central.maximumUpdateValueLength
    if length <= Self.minChunk && Self.now() < deadline {
      queue.asyncAfter(deadline: .now() + Self.mtuPoll) {
        self.activate(link, deadline: deadline)
      }
      return
    }
    link.maxChunk = Self.clampChunk(length)
    link.up = true
    links[link.id] = link
    Self.log("link \(link.id) up (peripheral, chunk \(link.maxChunk))")
    emit("linkUp", ["link": link.id, "central": false, "maxChunk": link.maxChunk])
    for data in link.early {
      emit("chunk", ["link": link.id, "data": FlutterStandardTypedData(bytes: data)])
    }
    link.early.removeAll()
  }

  private func onUnsubscribed(_ central: CBCentral) {
    let key = central.identifier
    ignoredCentrals.remove(key)
    earlyWrites[key] = nil
    earlyOrder.removeAll { $0 == key }
    guard let link = peers[key] else { return }
    if link.up { Self.log("link \(link.id) lost (peripheral, unsubscribed)") }
    dropLink(link, report: true)
  }

  private func onWrite(_ request: CBATTRequest) {
    guard request.characteristic.uuid == Self.rxUUID, request.offset == 0,
      let data = request.value
    else { return }
    let key = request.central.identifier
    if ignoredCentrals.contains(key) { return }
    if let link = peers[key] {
      if link.up {
        emit("chunk", ["link": link.id, "data": FlutterStandardTypedData(bytes: data)])
      } else if link.early.count < Self.maxEarly {
        link.early.append(data)
      }
      return
    }
    // Not subscribed (yet): keep a few, from a few centrals.
    if earlyWrites[key] == nil {
      if earlyOrder.count >= Self.maxEarlyCentrals {
        earlyWrites[earlyOrder.removeFirst()] = nil
      }
      earlyOrder.append(key)
      earlyWrites[key] = []
    }
    if earlyWrites[key]!.count < Self.maxEarly { earlyWrites[key]!.append(data) }
  }

  // MARK: Links

  private func send(_ id: Int, _ data: Data) {
    guard let link = links[id], !link.dead, link.queue.count < Self.maxQueued else { return }
    link.queue.append(data)
    if link.central { pumpCentral(link) } else { pumpSubscribers() }
  }

  /// Writes queued chunks to RX while CoreBluetooth takes them; then waits
  /// for `peripheralIsReady(toSendWriteWithoutResponse:)`. [force] sends
  /// one chunk regardless (stall check).
  private func pumpCentral(_ link: Link, force: Bool = false) {
    guard !link.dead, let client = link.client, !client.closed, let rx = client.rx else { return }
    let peripheral = client.peripheral
    var forced = force
    while !link.queue.isEmpty && (forced || peripheral.canSendWriteWithoutResponse) {
      forced = false
      let data = link.queue.removeFirst()
      peripheral.writeValue(data, for: rx, type: .withoutResponse)
      link.handedOver += 1
      addSent(link.id)
    }
    if !link.queue.isEmpty { scheduleStallCheck(link) }
  }

  private func scheduleStallCheck(_ link: Link) {
    guard !link.stallCheckPending else { return }
    link.stallCheckPending = true
    let before = link.handedOver
    queue.asyncAfter(deadline: .now() + Self.stallCheck) {
      link.stallCheckPending = false
      guard !link.dead, !link.queue.isEmpty else { return }
      // No "ready" callback since: send one anyway rather than stall the
      // link for good; a chunk lost this way is resent by QUIC.
      self.pumpCentral(link, force: link.handedOver == before)
    }
  }

  /// Notifies queued chunks on TX, taking turns between peripheral links,
  /// until the shared transmit queue is full; then waits for
  /// `peripheralManagerIsReady(toUpdateSubscribers:)`.
  private func pumpSubscribers() {
    guard !notifyBlocked, let pm = peripheralMgr, pm.state == .poweredOn, let tx = txChar
    else { return }
    var active = links.values.filter { !$0.central && !$0.queue.isEmpty }.sorted { $0.id < $1.id }
    while !active.isEmpty {
      var next: [Link] = []
      for link in active {
        guard let central = link.subscriber else { continue }
        if !pm.updateValue(link.queue[0], for: tx, onSubscribedCentrals: [central]) {
          notifyBlocked = true
          scheduleNotifyStallCheck()
          return
        }
        link.queue.removeFirst()
        link.handedOver += 1
        addSent(link.id)
        if !link.queue.isEmpty { next.append(link) }
      }
      active = next
    }
  }

  private func scheduleNotifyStallCheck() {
    guard !notifyStallPending else { return }
    notifyStallPending = true
    queue.asyncAfter(deadline: .now() + Self.stallCheck) {
      self.notifyStallPending = false
      guard self.notifyBlocked else { return }
      self.notifyBlocked = false
      self.pumpSubscribers()
    }
  }

  /// Counted as handed over when CoreBluetooth took the chunk; reported in
  /// batches (`sent{count}`).
  private func addSent(_ id: Int) {
    pendingSent[id, default: 0] += 1
    guard !sentFlushScheduled else { return }
    sentFlushScheduled = true
    queue.async { self.flushSent() }
  }

  private func flushSent() {
    sentFlushScheduled = false
    let batch = pendingSent
    pendingSent.removeAll()
    for (id, count) in batch where links[id] != nil {
      emit("sent", ["link": id, "count": count])
    }
  }

  private func disconnect(_ id: Int, ban: Bool) {
    guard let link = links[id] else { return }
    Self.log("link \(id) disconnect requested\(ban ? " (ban)" : "")")
    let now = Self.now()
    if ban { banned[link.key] = now + Self.banTime }
    if link.central {
      // Dropped on purpose: not connected again at the next discovery.
      backoff[link.key] = now + Self.backoffTime
      rescanNeeded = true
    } else {
      // Still subscribed, and CoreBluetooth cannot drop it: ignore it
      // until it unsubscribes.
      ignoredCentrals.insert(link.key)
    }
    dropLink(link, report: true)
  }

  /// Forgets a link (reporting `linkDown` when [report] and it was up); a
  /// central one's connection is closed.
  private func dropLink(_ link: Link, report: Bool) {
    guard !link.dead else { return }
    link.dead = true
    link.queue.removeAll()
    link.early.removeAll()
    pendingSent[link.id] = nil
    let wasUp = links.removeValue(forKey: link.id) != nil
    if link.central {
      if let client = link.client { closeClient(client) }
    } else if peers[link.key] === link {
      peers[link.key] = nil
    }
    if report && wasUp { emit("linkDown", ["link": link.id]) }
  }
}

// MARK: - CBCentralManagerDelegate

extension BleLink: CBCentralManagerDelegate {
  func centralManagerDidUpdateState(_ central: CBCentralManager) {
    guard central === centralMgr else { return }
    Self.log("central \(Self.describe(central.state))")
    answerPermissionWaiters()
    apply()
  }

  func centralManager(
    _ central: CBCentralManager, didDiscover peripheral: CBPeripheral,
    advertisementData: [String: Any], rssi RSSI: NSNumber
  ) {
    guard central === centralMgr else { return }
    onDiscovered(peripheral, advertisementData)
  }

  func centralManager(_ central: CBCentralManager, didConnect peripheral: CBPeripheral) {
    guard central === centralMgr else { return }
    guard let client = currentClient(peripheral), client.stage == .connecting else {
      // Connected after we gave up on it.
      if clients[peripheral.identifier] == nil, central.state == .poweredOn {
        central.cancelPeripheralConnection(peripheral)
      }
      return
    }
    client.stage = .discovering
    peripheral.discoverServices([Self.serviceUUID])
  }

  func centralManager(
    _ central: CBCentralManager, didFailToConnect peripheral: CBPeripheral, error: Error?
  ) {
    guard central === centralMgr else { return }
    cancelling[peripheral.identifier] = nil
    guard let client = currentClient(peripheral) else { return }
    failClient(client, "could not connect (\(error.map { "\($0)" } ?? "no error"))")
  }

  func centralManager(
    _ central: CBCentralManager, didDisconnectPeripheral peripheral: CBPeripheral,
    error: Error?
  ) {
    guard central === centralMgr else { return }
    // The end of a connection we cancelled ourselves.
    if cancelling.removeValue(forKey: peripheral.identifier) != nil,
      clients[peripheral.identifier] == nil
    {
      return
    }
    guard let client = currentClient(peripheral) else { return }
    if let link = client.link {
      centralLinkLost(client, link, "disconnected")
    } else {
      failClient(client, "disconnected at \(client.stage.rawValue)")
    }
  }
}

// MARK: - CBPeripheralDelegate (our connections to advertisers)

extension BleLink: CBPeripheralDelegate {
  func peripheral(_ peripheral: CBPeripheral, didDiscoverServices error: Error?) {
    guard let client = currentClient(peripheral), client.stage == .discovering else { return }
    guard error == nil,
      let service = peripheral.services?.first(where: { $0.uuid == Self.serviceUUID })
    else {
      failClient(client, "no FerryBeam service")
      return
    }
    client.stage = .characteristics
    peripheral.discoverCharacteristics([Self.rxUUID, Self.txUUID], for: service)
  }

  func peripheral(
    _ peripheral: CBPeripheral, didDiscoverCharacteristicsFor service: CBService, error: Error?
  ) {
    guard let client = currentClient(peripheral), client.stage == .characteristics,
      service.uuid == Self.serviceUUID
    else { return }
    let characteristics = service.characteristics ?? []
    guard error == nil,
      let rx = characteristics.first(where: {
        $0.uuid == Self.rxUUID && $0.properties.contains(.writeWithoutResponse)
      }),
      let tx = characteristics.first(where: {
        $0.uuid == Self.txUUID && $0.properties.contains(.notify)
      })
    else {
      failClient(client, "FerryBeam service without usable characteristics")
      return
    }
    client.rx = rx
    client.stage = .subscribing
    // iOS and macOS exchange the MTU on their own right after connecting,
    // so it is settled before the peer sees this subscription.
    peripheral.setNotifyValue(true, for: tx)
  }

  func peripheral(
    _ peripheral: CBPeripheral, didUpdateNotificationStateFor characteristic: CBCharacteristic,
    error: Error?
  ) {
    guard characteristic.uuid == Self.txUUID, let client = currentClient(peripheral) else {
      return
    }
    if client.stage == .up {
      // Notifications switched off under us (e.g. the peer's service went
      // away): the link cannot receive any more.
      if !characteristic.isNotifying, let link = client.link {
        centralLinkLost(client, link, "notifications stopped")
      }
      return
    }
    guard client.stage == .subscribing else { return }
    guard error == nil, characteristic.isNotifying else {
      failClient(client, "subscribing failed")
      return
    }
    client.timeout?.cancel()
    client.timeout = nil
    client.stage = .up
    let link = Link(
      id: nextLink, central: true, key: client.id, client: client, subscriber: nil)
    nextLink += 1
    link.maxChunk = Self.clampChunk(peripheral.maximumWriteValueLength(for: .withoutResponse))
    link.up = true
    client.link = link
    links[link.id] = link
    Self.log("link \(link.id) up (central, chunk \(link.maxChunk))")
    emit("linkUp", ["link": link.id, "central": true, "maxChunk": link.maxChunk])
    for data in client.early {
      emit("chunk", ["link": link.id, "data": FlutterStandardTypedData(bytes: data)])
    }
    client.early.removeAll()
  }

  func peripheral(
    _ peripheral: CBPeripheral, didUpdateValueFor characteristic: CBCharacteristic, error: Error?
  ) {
    guard error == nil, characteristic.uuid == Self.txUUID,
      let client = currentClient(peripheral), let data = characteristic.value
    else { return }
    if let link = client.link {
      emit("chunk", ["link": link.id, "data": FlutterStandardTypedData(bytes: data)])
    } else if client.stage == .subscribing && client.early.count < Self.maxEarly {
      client.early.append(data)
    }
  }

  func peripheralIsReady(toSendWriteWithoutResponse peripheral: CBPeripheral) {
    guard let client = currentClient(peripheral), let link = client.link else { return }
    pumpCentral(link)
  }

  func peripheral(_ peripheral: CBPeripheral, didModifyServices invalidatedServices: [CBService]) {
    guard let client = currentClient(peripheral),
      invalidatedServices.contains(where: { $0.uuid == Self.serviceUUID })
    else { return }
    if let link = client.link {
      centralLinkLost(client, link, "service went away")
    } else {
      failClient(client, "service went away at \(client.stage.rawValue)")
    }
  }
}

// MARK: - CBPeripheralManagerDelegate (our GATT service)

extension BleLink: CBPeripheralManagerDelegate {
  func peripheralManagerDidUpdateState(_ peripheral: CBPeripheralManager) {
    guard peripheral === peripheralMgr else { return }
    Self.log("peripheral \(Self.describe(peripheral.state))")
    apply()
  }

  func peripheralManager(_ peripheral: CBPeripheralManager, didAdd service: CBService, error: Error?)
  {
    guard peripheral === peripheralMgr, serviceState == .adding,
      service === pendingService
    else { return }
    pendingService = nil
    if let error = error {
      Self.log("service not added: \(error)")
      serviceState = .none
      txChar = nil
      retryLater { self.serviceRetry = $0 }
      return
    }
    serviceState = .added
    if wanted { startAdvertising(peripheral) }
  }

  func peripheralManagerDidStartAdvertising(_ peripheral: CBPeripheralManager, error: Error?) {
    guard peripheral === peripheralMgr else { return }
    if let error = error {
      Self.log("advertising failed: \(error)")
      advertising = false
      if wanted { retryLater { self.advertiseRetry = $0 } }
      return
    }
    Self.log("advertising")
  }

  func peripheralManager(
    _ peripheral: CBPeripheralManager, central: CBCentral,
    didSubscribeTo characteristic: CBCharacteristic
  ) {
    guard peripheral === peripheralMgr, characteristic.uuid == Self.txUUID else { return }
    onSubscribed(central)
  }

  func peripheralManager(
    _ peripheral: CBPeripheralManager, central: CBCentral,
    didUnsubscribeFrom characteristic: CBCharacteristic
  ) {
    guard peripheral === peripheralMgr, characteristic.uuid == Self.txUUID else { return }
    onUnsubscribed(central)
  }

  func peripheralManager(_ peripheral: CBPeripheralManager, didReceiveRead request: CBATTRequest)
  {
    peripheral.respond(to: request, withResult: .readNotPermitted)
  }

  /// RX only takes writes without response, which need no answer; requests
  /// arrive in the order they were written.
  func peripheralManager(
    _ peripheral: CBPeripheralManager, didReceiveWrite requests: [CBATTRequest]
  ) {
    guard peripheral === peripheralMgr else { return }
    for request in requests { onWrite(request) }
  }

  func peripheralManagerIsReady(toUpdateSubscribers peripheral: CBPeripheralManager) {
    guard peripheral === peripheralMgr else { return }
    notifyBlocked = false
    pumpSubscribers()
  }
}
