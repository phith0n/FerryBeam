import 'dart:async';
import 'dart:convert';
import 'dart:typed_data';

import '../src/rust/api/node.dart';
import '../src/rust/api/node.dart' as bridge show readLog;
import 'backend.dart';
import 'connection_choice.dart';
import 'relay_limits.dart';
import 'rust_mapping.dart';

/// [FerryBeamBackend] over `ferrybeam-core`, through flutter_rust_bridge
/// (`rust/src/api/node.rs`).
///
/// The node is the process-wide shared instance (`Node::start_shared`), so
/// starting twice, or starting after a foreground service already did, hands
/// back the same node. One bridge event stream is opened in [start] and fanned
/// out to [events] listeners; [start] returns only after that subscription
/// exists, so a caller that subscribes and then re-reads state cannot miss a
/// change in between.
class RustBackend implements FerryBeamBackend {
  RustBackend({
    required this.officialServices,
    this.officialRelay,
    this.officialServer,
    this.keyEncryptionKey,
    this.enableMdns = true,
    this.enableBle = false,
    this.logDirectives,
  });

  /// Android: the Keystore-unwrapped key that seals the identity key.
  final Uint8List? keyEncryptionKey;
  final bool enableMdns;

  /// `NodeConfig::enable_ble`. Bluetooth is only used once the platform
  /// side attaches (`platform/ble_bridge.dart`).
  final bool enableBle;

  /// `NodeConfig::official_services`. `false` keeps the node away from
  /// FerryBeam's official relay and server (builds with test hooks, tests):
  /// the relay left at its default then means iroh's public relays, and no
  /// server is used.
  final bool officialServices;

  /// `NodeConfig::official_relay` / `official_server`: a private stack in
  /// place of FerryBeam's own; null = FerryBeam's.
  final String? officialRelay;
  final String? officialServer;

  /// Extra `target=level` log directives (e.g. `iroh=debug`). The log is
  /// always kept in `<data dir>/logs/` ([readLog]).
  final String? logDirectives;

  FbNode? _node;
  Future<void>? _starting;
  StreamSubscription<FbEvent>? _bridgeEvents;
  final _events = StreamController<BackendEvent>.broadcast();

  final _rate = <ItemId, _Rate>{};

  FbNode get _n {
    final node = _node;
    if (node == null) {
      throw const BackendException('invalid_state', 'node not started');
    }
    return node;
  }

  /// Runs a bridge call, turning the bridge's error into [BackendException].
  Future<T> _call<T>(Future<T> Function(FbNode node) body) async {
    try {
      return await body(_n);
    } on FbError catch (e) {
      throw exceptionFromCore(e);
    }
  }

  @override
  Future<void> start(NodeConfig config) => _starting ??= _start(config);

  Future<void> _start(NodeConfig config) async {
    _dataDir = config.dataDir;
    final FbNode node;
    try {
      node = await FbNode.start(
        config: FbConfig(
          dataDir: config.dataDir,
          deviceName: config.deviceName,
          platform: platformToCore(config.platform),
          keyEncryptionKey: keyEncryptionKey,
          enableMdns: enableMdns,
          logDirectives: logDirectives,
          officialServices: officialServices,
          officialRelay: officialRelay,
          officialServer: officialServer,
          enableBle: enableBle,
          sharedRelayFileCap: relayFileLimit.maxBytes(ServerMode.official),
        ),
      );
    } on FbError catch (e) {
      _starting = null;
      throw exceptionFromCore(e);
    }
    _node = node;
    final subscribed = Completer<void>();
    _bridgeEvents = node.events().listen(
      (event) {
        if (event is FbEvent_Subscribed) {
          if (!subscribed.isCompleted) subscribed.complete();
          return;
        }
        for (final e in eventsFromCore(event, bytesPerSecond: _track(event))) {
          _events.add(e);
        }
      },
      onError: (Object e) => _events.add(
        BackendError(code: 'bridge', message: 'event stream failed: $e'),
      ),
    );
    await subscribed.future;
  }

  /// Tracks throughput from progress events; returns the current bytes per
  /// second for [event] (0 for other events).
  int _track(FbEvent event) {
    if (event is! FbEvent_TransferProgress) return 0;
    final id = itemIdFromCore(event.item);
    if (event.state != 'downloading') {
      _rate.remove(id);
      return 0;
    }
    final rate = _rate.putIfAbsent(id, _Rate.new);
    return rate.update(event.bytesDone.toInt(), DateTime.now());
  }

  TimelineItem _item(FbItem raw) {
    final id = itemIdFromCore(raw.id);
    return itemFromCore(raw, bytesPerSecond: _rate[id]?.perSecond ?? 0);
  }

  @override
  Future<DeviceInfo> device() =>
      _call((n) async => deviceFromCore(await n.device()));

  @override
  Future<bool> relayConnected() => _call((n) async => n.relayConnected());

  @override
  Future<Circle> circle() =>
      _call((n) async => circleFromCore(await n.circle()));

  @override
  Future<String> createPairingTicket(TicketKind kind) =>
      _call((n) => n.createPairingTicket(qr: kind == TicketKind.qr));

  @override
  Future<void> voidPairingTickets() =>
      _call((n) async => n.voidPairingTickets());

  @override
  Future<void> pair(String ticket) =>
      _call((n) => n.pair(ticket: ticket.trim()));

  @override
  Future<List<PairingRequest>> pendingPairingRequests() => _call(
    (n) async => [
      for (final r in await n.pendingPairingRequests()) pairingFromCore(r),
    ],
  );

  @override
  Future<void> respondPairing(String requestId, {required bool accept}) {
    final id = int.tryParse(requestId);
    if (id == null) {
      throw BackendException('not_found', 'unknown request $requestId');
    }
    return _call((n) => n.respondPairing(requestId: id, accept: accept));
  }

  @override
  Future<void> removeMember(String deviceId) =>
      _call((n) => n.removeMember(deviceId: deviceId));

  @override
  Future<void> leaveCircle() => _call((n) => n.leaveCircle());

  @override
  Future<void> rename(String name) => _call((n) => n.rename(name: name));

  @override
  Future<ItemId> sendText(String text, SendTo to) async => itemIdFromCore(
    await _call((n) => n.sendText(text: text, to: sendToCore(to))),
  );

  @override
  Future<List<ItemId>> sendFiles(List<String> paths, SendTo to) async => [
    for (final id in await _call(
      (n) => n.sendFiles(paths: paths, to: sendToCore(to)),
    ))
      itemIdFromCore(id),
  ];

  @override
  Future<List<TimelineItem>> timeline(
    Scope scope, {
    ItemId? before,
    int limit = 50,
  }) => _call(
    (n) async => [
      for (final raw in await n.timeline(
        scope: scopeToCore(scope),
        before: before == null ? null : itemIdToCore(before),
        limit: limit,
      ))
        _item(raw),
    ],
  );

  @override
  Future<TimelineItem?> item(ItemId id) => _call((n) async {
    final raw = await n.item(id: itemIdToCore(id));
    return raw == null ? null : _item(raw);
  });

  @override
  Future<List<Conversation>> conversations() => _call(
    (n) async => [
      for (final c in await n.conversations())
        conversationFromCore(c, item: _item),
    ],
  );

  @override
  Future<void> setPinned(Scope scope, {required bool pinned}) =>
      _call((n) => n.setPinned(scope: scopeToCore(scope), pinned: pinned));

  @override
  Future<List<Upload>> uploads() => _call(
    (n) async => [for (final u in await n.uploads()) uploadFromCore(u)],
  );

  @override
  Future<void> download(ItemId item) =>
      _call((n) => n.download(id: itemIdToCore(item)));

  @override
  Future<void> cancel(ItemId item) =>
      _call((n) => n.cancel(id: itemIdToCore(item)));

  @override
  Future<void> confirmRelay(ItemId item, {required bool allow}) =>
      _call((n) => n.confirmRelay(id: itemIdToCore(item), allow: allow));

  @override
  Future<void> delete(ItemId item) =>
      _call((n) => n.delete(id: itemIdToCore(item)));

  @override
  Future<void> deleteEverywhere(ItemId item) =>
      _call((n) => n.deleteEverywhere(id: itemIdToCore(item)));

  // Internal storage (docs/architecture/file-transfer.md) -----------------

  String? _dataDir;

  /// `<data dir>/files`, written with the data directory's own separator.
  @override
  String? get filesRoot {
    final dir = _dataDir;
    if (dir == null || dir.isEmpty || _node == null) return null;
    final sep = dir.contains('\\') && !dir.contains('/') ? '\\' : '/';
    return dir.endsWith(sep) ? '${dir}files' : '$dir${sep}files';
  }

  @override
  Future<List<ItemId>> sendFilesMoving(List<String> paths, SendTo to) async => [
    for (final id in await _call(
      (n) => n.sendFilesMoving(paths: paths, to: sendToCore(to)),
    ))
      itemIdFromCore(id),
  ];

  @override
  Future<void> markExported(List<ItemId> items) => _call(
    (n) => n.markExported(ids: [for (final i in items) itemIdToCore(i)]),
  );

  @override
  Future<CleanupReport> deleteStored(List<ItemId> items) => _call(
    (n) async => cleanupFromCore(
      await n.deleteStored(ids: [for (final i in items) itemIdToCore(i)]),
    ),
  );

  @override
  Future<CleanupReport> cleanup({
    Duration? olderThan,
    bool exportedOnly = false,
    bool dryRun = false,
  }) => _call(
    (n) async => cleanupFromCore(
      await n.cleanup(
        olderThanSecs: olderThan?.inSeconds,
        exportedOnly: exportedOnly,
        dryRun: dryRun,
      ),
    ),
  );

  @override
  Future<StorageUsage> storageUsage() =>
      _call((n) async => storageFromCore(await n.storageUsage()));

  @override
  Future<NodeSettings> settings() =>
      _call((n) async => settingsFromCore(await n.settings()));

  @override
  Future<void> setSettings(NodeSettings settings) =>
      _call((n) => n.setSettings(settings: settingsToCore(settings)));

  @override
  Future<Plan?> plan() => _call((n) async {
    final raw = await n.plan();
    return raw == null ? null : planFromCore(raw);
  });

  @override
  Future<Plan> redeemCode(String code) =>
      _call((n) async => planFromCore(await n.redeemCode(code: code)));

  @override
  Future<void> setPushToken({
    required String provider,
    String? token,
    String? topic,
  }) => _call(
    (n) => n.setPushToken(provider: provider, token: token, topic: topic),
  );

  @override
  Uint8List envelopeOpenKey() => _n.envelopeOpenKey();

  @override
  Future<void> checkPresence() => _call((n) => n.checkPresence());

  @override
  Future<void> handlePush(Map<String, String> payload) =>
      _call((n) => n.handlePush(payload: jsonEncode(payload)));

  /// The bridge's node while it runs, for the Bluetooth bridge
  /// (`platform/ble_bridge.dart`), which talks to it directly.
  FbNode? get bridgeNode => _node;

  /// This device's relay and direct addresses (test hooks, tests).
  Future<FbDevice> rawDevice() => _call((n) => n.device());

  @override
  Future<String> readLog({int maxBytes = 1 << 20}) async =>
      bridge.readLog(maxBytes: maxBytes);

  @override
  Stream<BackendEvent> events() => _events.stream;

  @override
  Future<void> shutdown() async {
    if (_node == null) return;
    await _call((n) => n.shutdown());
    // The bridge stream ends by itself once the node is gone; cancelling the
    // Dart side is enough (awaiting the cancel can wait on the native port).
    unawaited(_bridgeEvents?.cancel());
    _bridgeEvents = null;
    _node = null;
    _starting = null;
  }
}

/// Throughput over a sliding window of about two seconds.
class _Rate {
  final _samples = <(DateTime, int)>[];
  int perSecond = 0;

  int update(int bytes, DateTime now) {
    _samples.add((now, bytes));
    while (_samples.length > 2 &&
        now.difference(_samples.first.$1) > const Duration(seconds: 2)) {
      _samples.removeAt(0);
    }
    final (t0, b0) = _samples.first;
    final ms = now.difference(t0).inMilliseconds;
    if (ms > 0) perSecond = ((bytes - b0) * 1000 / ms).round();
    return perSecond;
  }
}
