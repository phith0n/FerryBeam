import 'dart:async';
import 'dart:convert';
import 'dart:math';
import 'dart:typed_data';

import 'backend.dart';
import 'connection_choice.dart';
import 'relay_limits.dart';

/// In-memory [FerryBeamBackend] for UI development, demos and widget tests.
///
/// It behaves like the user's devices under the point-to-point model of
/// docs/architecture/messaging.md: this one and up to four others ([otherDevices]:
/// a phone, a laptop on a slow line, a home server that is offline, a
/// browser with the web version open). Every
/// message names the devices it was sent to and keeps a delivery state per
/// device; downloads advance on a timer at a speed that depends on the path,
/// and the relay policy is enforced the way the core does, so every state
/// the UI has to draw can be reached.
///
/// With `autoSimulate: false` nothing happens on its own; tests drive it
/// through the `simulate*` methods and by pumping time.
class FakeBackend implements FerryBeamBackend {
  FakeBackend({
    this.selfPlatform = DevicePlatform.windows,
    this.autoSimulate = true,
    this.seed = true,
    this.language = 'en',
    this.otherDevices = 3,
    DateTime Function()? clock,
  }) : assert(otherDevices >= 0 && otherDevices <= 4),
       _clock = clock ?? DateTime.now;

  final DevicePlatform selfPlatform;
  final bool autoSimulate;
  final bool seed;

  /// Language of the made-up content (device names, messages, file names),
  /// as `shownLanguage` (`l10n/language.dart`) names it: `en`, `zh`,
  /// `zh-hant` or `ja`.
  final String language;

  /// [en], or the same words in [language].
  String _say(
    String en, {
    required String zh,
    required String zhHant,
    required String ja,
  }) => switch (language) {
    'zh' => zh,
    'zh-hant' => zhHant,
    'ja' => ja,
    _ => en,
  };

  String get _studyDesktop =>
      _say('Study desktop', zh: '书房台式机', zhHant: '書房桌機', ja: '書斎のデスクトップ');

  /// How many of the seeded other devices exist: 1 = the phone only, 2 =
  /// the phone and the laptop, 3 = also the home server, 4 = also a browser
  /// (the web version, on the relay like every web device).
  final int otherDevices;
  final DateTime Function() _clock;

  static const selfId =
      '3f9a1c0e7b2d48a6915cfe04d7a3b8126e5f0a9c4d1b7e3829f6a0c5d4e3b2a1';
  static const phoneId =
      'b81e5d2a09c74f63a1d8e7b0c6f5a4932d1e0f9a8b7c6d5e4f3a2b1c0d9e8f70';
  static const laptopId =
      '6c0d4a7e1f2b39c85a6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9a0b1c2d';
  static const nasId =
      '15e7c3a9d0b24f68a7c1e5d9b3f20846ac7e19d5b08f3a6c2e4d7b90f1a35c68';
  static const webId =
      'd4a8e2c6b0f94173a5e9c3d7b1f50827ce4a91f6d3b08e2a5c7f1d9b3e60a4c2';

  /// Simulated throughput per path, bytes per second.
  static const directRate = 14 * 1024 * 1024;
  static const relayRate = 640 * 1024;
  static const bluetoothRate = 32 * 1024;
  static const _tick = Duration(milliseconds: 250);

  final _events = StreamController<BackendEvent>.broadcast();
  final _members = <String, Member>{};

  /// When each device joined (the order of [conversations]).
  final _joined = <String, DateTime>{};
  final _pinned = <Scope>{};

  /// Names of every device ever seen, kept after it leaves (the core's
  /// `names` table).
  final _names = <String, String>{};
  final _platforms = <String, DevicePlatform>{};
  final _msgs = <_Msg>[];

  /// `(author, stamp)` of messages deleted here (the core's `gone`).
  final _gone = <ItemId>{};
  final _transfers = <ItemId, Timer>{};

  /// The slow line the user agreed to for a file (as in the core, a yes
  /// holds for that line only).
  final _relayAllowed = <ItemId, Set<PeerConnection>>{};

  /// Files the user said "wait for a faster line" for.
  final _relayWait = <ItemId>{};
  final _pending = <String, PairingRequest>{};
  final _timers = <Timer>[];
  final _random = Random(7);
  int _counter = 0;
  int _lastStamp = 0;

  late DeviceInfo _self;
  late NodeSettings _settings;
  bool _started = false;

  /// Tickets that were made and neither used nor voided, oldest first.
  final liveTickets = <TicketKind, List<String>>{
    TicketKind.qr: [],
    TicketKind.text: [],
  };

  /// How often [voidPairingTickets] was called.
  int ticketsVoided = 0;

  /// When set, [pair] fails with this error code (tests).
  String? pairError;

  /// How long [pair] takes (tests).
  Duration pairDelay = const Duration(milliseconds: 900);

  /// Last registration passed to [setPushToken] (`<provider>:<token>`);
  /// lets tests assert the wiring.
  String? pushToken;

  /// Payloads passed to [handlePush].
  final List<Map<String, String>> handledPushes = [];

  /// Messages this device asked the others to delete too
  /// ([deleteEverywhere]).
  final List<ItemId> deletedEverywhere = [];

  /// Whether a message for an offline device can go into its mailbox on
  /// the server ("Sent"); otherwise it waits ("Waiting for it to come
  /// online"). Never under "local network only".
  bool serverMailbox = true;

  // ---------------------------------------------------------------- facade

  @override
  Future<void> start(NodeConfig config) async {
    if (_started) return;
    _started = true;
    _self = DeviceInfo(
      id: selfId,
      name: config.deviceName,
      platform: config.platform,
    );
    _members[selfId] = Member(
      device: _self,
      connection: PeerConnection.direct,
      isSelf: true,
    );
    _names[selfId] = _self.name;
    _platforms[selfId] = _self.platform;
    final mobile =
        config.platform == DevicePlatform.android ||
        config.platform == DevicePlatform.ios;
    _settings = NodeSettings(
      relayPolicy: RelayPolicy.standard,
      autoDownloadLimit: mobile ? mobileAutoDownloadBytes : null,
    );
    _root = mobile
        ? '/data/user/0/app.ferrybeam/files/ferrybeam/files'
        : r'C:\Users\me\AppData\Local\FerryBeam\files';
    if (seed) _seedCircle();
    if (autoSimulate) _startScript();
  }

  @override
  Future<DeviceInfo> device() async => _self;

  @override
  Future<Circle> circle() async => Circle(
    members: [
      _members[selfId]!,
      for (final m in _members.values.where((m) => !m.isSelf))
        Member(
          device: m.device,
          connection: m.connection,
          isSelf: false,
          relayUrl: m.relayUrl,
          lastSeen: m.lastSeen,
          rtt: switch (m.connection) {
            PeerConnection.direct => const Duration(milliseconds: 3),
            PeerConnection.relay => const Duration(milliseconds: 46),
            PeerConnection.bluetooth => const Duration(milliseconds: 120),
            PeerConnection.offline => null,
          },
        ),
    ],
  );

  @override
  Future<String> createPairingTicket(TicketKind kind) async {
    // Laid out like a real ticket: the secret and the expiry come last.
    final payload = jsonEncode({
      'host': selfId,
      'relay': _settings.relayUrl ?? 'https://relay.ferrybeam.example',
      'addrs': ['192.168.1.20:51820'],
      'secret': List.generate(
        16,
        (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
      ).join(),
      'exp': _clock()
          .add(
            kind == TicketKind.qr
                ? const Duration(minutes: 1)
                : const Duration(minutes: 10),
          )
          .millisecondsSinceEpoch,
    });
    final ticket =
        'ferrybeam:pair:${base64Url.encode(utf8.encode(payload)).replaceAll('=', '')}';
    final first = liveTickets[TicketKind.qr]!.isEmpty;
    liveTickets[kind]!.add(ticket);
    if (autoSimulate && kind == TicketKind.qr && first) {
      // The demo: a moment after the code appears, a tablet scans it.
      _later(const Duration(seconds: 5), () {
        if (liveTickets[TicketKind.qr]!.isEmpty) return;
        simulatePaired(
          name: _say(
            'Living-room tablet',
            zh: '客厅平板',
            zhHant: '客廳平板',
            ja: 'リビングのタブレット',
          ),
          platform: DevicePlatform.android,
        );
      });
    }
    return ticket;
  }

  @override
  Future<void> voidPairingTickets() async {
    ticketsVoided++;
    for (final list in liveTickets.values) {
      list.clear();
    }
  }

  @override
  Future<void> pair(String ticket) async {
    final trimmed = ticket.trim();
    if (!trimmed.startsWith('ferrybeam:pair:') || trimmed.length < 24) {
      throw const BackendException(
        'invalid_ticket',
        'This is not a FerryBeam pairing ticket.',
      );
    }
    await Future<void>.delayed(pairDelay);
    final error = pairError;
    if (error != null) {
      throw BackendException(error, 'pairing failed: $error');
    }
    const otherId =
        '90ab12cd34ef56a7b8c9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5';
    final other = DeviceInfo(
      id: otherId,
      name: _studyDesktop,
      platform: DevicePlatform.windows,
    );
    // The two devices (and whatever devices each had) are one group now.
    _addMember(other, PeerConnection.direct);
    _events.add(const CircleChanged());
    _events.add(
      const PeerStateChanged(
        deviceId: otherId,
        connection: PeerConnection.direct,
      ),
    );
    _events.add(Paired(deviceId: otherId, name: other.name));
    _changed(null);
  }

  @override
  Future<List<Upload>> uploads() async => const [];

  @override
  Future<List<PairingRequest>> pendingPairingRequests() async => [
    ..._pending.values,
  ];

  @override
  Future<void> respondPairing(String requestId, {required bool accept}) async {
    final request = _pending.remove(requestId);
    if (request == null) {
      throw const BackendException(
        'pairing_expired',
        'This request is no longer waiting.',
      );
    }
    if (!accept) return;
    _addMember(request.device, PeerConnection.direct);
    _events.add(const CircleChanged());
    _events.add(Paired(deviceId: request.device.id, name: request.device.name));
  }

  @override
  Future<void> removeMember(String deviceId) async {
    if (deviceId == selfId) {
      throw const BackendException(
        'cannot_remove_self',
        'A device cannot remove itself.',
      );
    }
    if (!_members.containsKey(deviceId)) return;
    _dropMember(deviceId);
    // In the order of the real core: "the devices changed" first, the
    // answer later (it first tries to bring the other devices up to date).
    _events.add(const CircleChanged());
    await Future<void>.delayed(removeTakes);
  }

  /// How long [removeMember] takes to answer after its [CircleChanged].
  Duration removeTakes = const Duration(milliseconds: 500);

  /// How many times [leaveCircle] was called (tests).
  int leaves = 0;

  @override
  Future<void> leaveCircle() async {
    leaves++;
    final others = _members.keys.where((id) => id != selfId).toList();
    if (others.isEmpty) return;
    others.forEach(_dropMember);
    _events.add(const CircleChanged());
  }

  @override
  Future<void> rename(String name) async {
    final trimmed = name.trim();
    if (trimmed.isEmpty) {
      throw const BackendException('invalid_name', 'A name cannot be empty.');
    }
    _self = _self.copyWith(name: trimmed);
    _members[selfId] = _members[selfId]!.copyWith(device: _self);
    _names[selfId] = trimmed;
    _events.add(const CircleChanged());
  }

  /// Test switch: the next [sendText] fails with this error code.
  String? failNextSend;

  /// Test switch: [sendFiles] waits for this, as for a large file that is
  /// being read.
  Future<void>? holdSendFiles;

  @override
  Future<ItemId> sendText(String text, SendTo to) async {
    final fail = failNextSend;
    if (fail != null) {
      failNextSend = null;
      throw BackendException(fail, 'simulated send failure');
    }
    final recipients = _expand(to);
    final at = _clock();
    final id = ItemId(selfId, _stamp(at));
    _msgs.add(
      _Msg(
        TextItem(id: id, timestamp: at, text: text),
        recipients: recipients,
        toAll: to.isAll,
        deliveries: _firstDeliveries(recipients, at, file: false),
      ),
    );
    _changed(id);
    _autoDeliver(id);
    return id;
  }

  @override
  Future<List<ItemId>> sendFiles(List<String> paths, SendTo to) async {
    final hold = holdSendFiles;
    if (hold != null) await hold;
    final recipients = _expand(to);
    if (paths.isEmpty) return const [];
    final at = _clock();
    final batch = paths.length > 1
        ? 'batch-${at.microsecondsSinceEpoch}'
        : null;
    final ids = <ItemId>[];
    for (final path in paths) {
      final name = path.split(RegExp(r'[\\/]')).last;
      final id = ItemId(selfId, _stamp(at));
      ids.add(id);
      _msgs.add(
        _Msg(
          FileItem(
            id: id,
            timestamp: at,
            name: name,
            // A stable made-up size, so the same path always looks the same.
            size: 40 * 1024 + (name.hashCode.abs() % (9 * 1024 * 1024)),
            mime: _mimeFor(name),
            state: FileState.local,
            batchId: batch,
            localPath: path,
          ),
          recipients: recipients,
          toAll: to.isAll,
          deliveries: _firstDeliveries(recipients, at, file: true),
        ),
      );
    }
    for (final id in ids) {
      _changed(id);
      _autoDeliver(id);
    }
    return ids;
  }

  @override
  Future<List<TimelineItem>> timeline(
    Scope scope, {
    ItemId? before,
    int limit = 50,
  }) async {
    final sorted = [
      for (final m in _msgs)
        if (scope.includes(_view(m))) _view(m),
    ]..sort((a, b) => ItemId.byTimeline(b.id, a.id));
    return sorted
        .where((i) => before == null || ItemId.byTimeline(i.id, before) < 0)
        .take(limit)
        .toList();
  }

  @override
  Future<TimelineItem?> item(ItemId id) async {
    final msg = _msg(id);
    return msg == null ? null : _view(msg);
  }

  @override
  Future<List<Conversation>> conversations() async {
    final views = [for (final m in _msgs) _view(m)]
      ..sort((a, b) => ItemId.byTimeline(b.id, a.id));
    TimelineItem? newest(Scope scope) {
      for (final v in views) {
        if (scope.includes(v)) return v;
      }
      return null;
    }

    final others = _members.keys.where((id) => id != selfId).toList();
    final devices = <String>{...others};
    for (final m in _msgs) {
      if (m.toAll) continue;
      if (m.item.id.author != selfId) devices.add(m.item.id.author);
      devices.addAll(m.recipients.where((r) => r != selfId));
    }
    final list = <Conversation>[
      if (others.length >= 2 || _msgs.any((m) => m.toAll))
        Conversation(
          scope: Scope.allDevices,
          pinned: _pinned.contains(Scope.allDevices),
          last: newest(Scope.allDevices),
        ),
      for (final d in devices)
        Conversation(
          scope: Scope.withDevice(d),
          name: _names[d] ?? '',
          platform: _platforms[d],
          isMember: _members.containsKey(d),
          pinned:
              _members.containsKey(d) && _pinned.contains(Scope.withDevice(d)),
          last: newest(Scope.withDevice(d)),
        ),
    ];
    // The core's order (docs/architecture/messaging.md).
    int group(Conversation c) {
      if (!c.isMember) return 3;
      if (c.last != null) return 0;
      return c.scope.isAllDevices ? 2 : 1;
    }

    list.sort((a, b) {
      if (a.pinned != b.pinned) return a.pinned ? -1 : 1;
      if (group(a) != group(b)) return group(a) - group(b);
      final x = a.last, y = b.last;
      if (x != null && y != null) return ItemId.byTimeline(y.id, x.id);
      final byJoined = _joined[b.scope.deviceId]!.compareTo(
        _joined[a.scope.deviceId]!,
      );
      if (byJoined != 0) return byJoined;
      return a.name.toLowerCase().compareTo(b.name.toLowerCase());
    });
    return list;
  }

  @override
  Future<void> setPinned(Scope scope, {required bool pinned}) async {
    if (!pinned) {
      _pinned.remove(scope);
    } else if (scope.isAllDevices || _members.containsKey(scope.deviceId)) {
      _pinned.add(scope);
    } else {
      throw const BackendException('not_member', 'not one of the devices');
    }
  }

  @override
  Future<void> download(ItemId item) async {
    final file = _file(item);
    if (file == null) return;
    if (file.state == FileState.done ||
        file.state == FileState.local ||
        file.state == FileState.sourceUnavailable) {
      if (file.error == 'not_member') {
        throw const BackendException(
          'not_member',
          'no member holds this file any more',
        );
      }
      return;
    }
    _replace(file.copyWith(state: FileState.queued, clearError: true));
    _reevaluate(item);
  }

  @override
  Future<void> cancel(ItemId item) async {
    final file = _file(item);
    if (file == null || !file.isActive) return;
    _stopTransfer(item);
    _relayAllowed.remove(item);
    _replace(
      file.copyWith(state: FileState.remote, bytesPerSecond: 0, clearVia: true),
    );
    _changed(item);
  }

  @override
  Future<void> confirmRelay(ItemId item, {required bool allow}) async {
    final file = _file(item);
    if (file == null) return;
    if (allow) {
      // As in the core: one yes per file, for every slow line.
      _relayWait.remove(item);
      _relayAllowed[item] = {...PeerConnection.values};
      _reevaluate(item);
      return;
    }
    if (file.state != FileState.awaitingRelayConfirm) return;
    _relayAllowed.remove(item);
    _relayWait.add(item);
    _reevaluate(item);
  }

  @override
  Future<void> delete(ItemId item) async {
    if (_msg(item) == null) {
      throw const BackendException('not_found', 'No such message here.');
    }
    _deleteHere(item);
  }

  @override
  Future<void> deleteEverywhere(ItemId item) async {
    if (_msg(item) == null) {
      throw const BackendException('not_found', 'No such message here.');
    }
    deletedEverywhere.add(item);
    _deleteHere(item);
  }

  /// Pretend `<data dir>/files`.
  String _root = '';

  @override
  String? get filesRoot => _started ? _root : null;

  /// Free and total space the fake reports; tests change it.
  int? volumeFree;
  int? volumeTotal;

  @override
  Future<List<ItemId>> sendFilesMoving(List<String> paths, SendTo to) async {
    final ids = await sendFiles(paths, to);
    movedPaths.addAll(paths);
    // The core keeps what it was handed in its own storage.
    for (final id in ids) {
      final file = _file(id);
      if (file == null) continue;
      _replace(file.copyWith(internal: true));
      _changed(id);
    }
    return ids;
  }

  /// Everything handed to [sendFilesMoving].
  final movedPaths = <String>[];

  @override
  Future<void> markExported(List<ItemId> items) async {
    for (final id in items) {
      final file = _file(id);
      if (file == null || file.localPath == null) continue;
      _replace(file.copyWith(exportedAt: _clock()));
      _changed(id);
    }
  }

  bool _stored(FileItem f) =>
      f.internal &&
      f.localPath != null &&
      (f.state == FileState.done || f.state == FileState.local);

  CleanupReport _drop(Iterable<FileItem> files, {required bool dryRun}) {
    var count = 0, bytes = 0, busy = 0;
    for (final f in files.toList()) {
      if (!_stored(f)) {
        if (f.isActive) busy++;
        continue;
      }
      count++;
      bytes += f.size;
      if (dryRun) continue;
      _replace(
        f.state == FileState.local
            ? f.copyWith(
                state: FileState.sourceUnavailable,
                clearLocalPath: true,
              )
            : f.copyWith(
                state: FileState.remote,
                received: 0,
                clearLocalPath: true,
              ),
      );
      _changed(f.id);
    }
    return CleanupReport(files: count, bytes: bytes, busy: busy);
  }

  @override
  Future<CleanupReport> deleteStored(List<ItemId> items) async =>
      _drop([for (final id in items) ?_file(id)], dryRun: false);

  @override
  Future<CleanupReport> cleanup({
    Duration? olderThan,
    bool exportedOnly = false,
    bool dryRun = false,
  }) async {
    final cutoff = olderThan == null ? null : _clock().subtract(olderThan);
    return _drop(
      _files.where((f) {
        if (cutoff != null && !(f.storedAt ?? f.timestamp).isBefore(cutoff)) {
          return false;
        }
        return !exportedOnly || f.exportedAt != null;
      }),
      dryRun: dryRun,
    );
  }

  @override
  Future<StorageUsage> storageUsage() async {
    var received = 0, receivedBytes = 0, sent = 0, sentBytes = 0;
    var exported = 0, exportedBytes = 0;
    for (final f in _files.where(_stored)) {
      if (f.state == FileState.done) {
        received++;
        receivedBytes += f.size;
      } else {
        sent++;
        sentBytes += f.size;
      }
      if (f.exportedAt != null) {
        exported++;
        exportedBytes += f.size;
      }
    }
    final total = receivedBytes + sentBytes;
    final free = volumeFree, all = volumeTotal;
    return StorageUsage(
      totalBytes: total,
      receivedFiles: received,
      receivedBytes: receivedBytes,
      sentFiles: sent,
      sentBytes: sentBytes,
      exportedFiles: exported,
      exportedBytes: exportedBytes,
      volumeFree: free,
      volumeTotal: all,
      overLimit: total > 5 * 1024 * 1024 * 1024,
      lowSpace: free != null && all != null && free * 10 < all,
    );
  }

  /// Raises `storage_warning` as the core does.
  void simulateStorageWarning({bool overLimit = false, bool lowSpace = true}) =>
      _events.add(StorageWarning(overLimit: overLimit, lowSpace: lowSpace));

  /// What [relayConnected] reports while the policy is not "local network
  /// only". Tests switch it to simulate an unreachable relay.
  bool relayReachable = true;

  @override
  Future<bool> relayConnected() async =>
      relayReachable && _settings.relayPolicy != RelayPolicy.offline;

  @override
  Future<NodeSettings> settings() async => _settings;

  @override
  Future<void> setSettings(NodeSettings settings) async {
    final policyChanged = settings.relayPolicy != _settings.relayPolicy;
    _settings = settings;
    if (policyChanged) {
      // "The policy check runs again on every path change" - and on every
      // policy change.
      for (final item in _files.toList()) {
        if (item.isActive) _reevaluate(item.id);
      }
    }
  }

  /// What [plan] returns; [simulatePlan] also reports the change.
  Plan? currentPlan;

  void simulatePlan(Plan? plan) {
    currentPlan = plan;
    _events.add(const PlanChanged());
  }

  /// When set, [redeemCode] fails with this error code (tests).
  String? redeemError;

  @override
  Future<Plan?> plan() async => currentPlan;

  /// Any code adds a year.
  @override
  Future<Plan> redeemCode(String code) async {
    if (redeemError case final error?) {
      throw BackendException(error, 'simulated');
    }
    final next = Plan(
      expiresAt: (currentPlan?.expiresAt ?? _clock()).add(
        const Duration(days: 365),
      ),
      relayFileCap: 2 << 30,
    );
    simulatePlan(next);
    return next;
  }

  @override
  Future<void> setPushToken({
    required String provider,
    String? token,
    String? topic,
  }) async => pushToken = token == null ? null : '$provider:$token';

  @override
  Uint8List envelopeOpenKey() => Uint8List(32);

  /// How often [checkPresence] was called.
  int presenceChecks = 0;

  @override
  Future<void> checkPresence() async => presenceChecks++;

  @override
  Future<void> handlePush(Map<String, String> payload) async {
    handledPushes.add(payload);
    if (payload['t'] == 'mail') {
      simulateIncomingText(
        payload['from'] ?? phoneId,
        _say(
          '(delivered after a push wake-up)',
          zh: '（由推送唤醒后收到）',
          zhHant: '（由推播喚醒後收到）',
          ja: '（プッシュ通知で起動したあとに受信）',
        ),
      );
    }
  }

  @override
  Stream<BackendEvent> events() => _events.stream;

  @override
  Future<String> readLog({int maxBytes = 1 << 20}) async {
    final lines = [
      '2026-11-17 08:30:01.204Z INFO  ferrybeam_core::net: network started '
          'relay=official urls=https://relay.ferrybeam.app./ policy=default',
      '2026-11-17 08:30:01.871Z INFO  ferrybeam_core::net: home relay connected '
          'url=https://relay.ferrybeam.app./',
      for (final m in _members.values.where((m) => !m.isSelf))
        '2026-11-17 08:30:02.310Z INFO  ferrybeam_core::net: peer path '
            'peer=${m.device.id.substring(0, 8)} path=${m.connection.name}',
    ];
    final text = '${lines.join('\n')}\n';
    return text.length <= maxBytes
        ? text
        : text.substring(text.length - maxBytes);
  }

  @override
  Future<void> shutdown() async {
    for (final t in _timers) {
      t.cancel();
    }
    _timers.clear();
    for (final t in _transfers.values) {
      t.cancel();
    }
    _transfers.clear();
    await _events.close();
  }

  // ------------------------------------------------------------ simulation

  /// Moves a peer between offline, relay and direct. A device coming online
  /// confirms every message waiting for it ("Delivered").
  void simulatePeerState(String deviceId, PeerConnection connection) {
    final member = _members[deviceId];
    if (member == null || member.isSelf || member.connection == connection) {
      return;
    }
    _members[deviceId] = member.copyWith(
      connection: connection,
      lastSeen: connection == PeerConnection.offline ? _clock() : null,
    );
    _events.add(PeerStateChanged(deviceId: deviceId, connection: connection));
    if (connection != PeerConnection.offline) {
      for (final m in _msgs) {
        final d = m.deliveries[deviceId];
        if (d != null &&
            (d.state == DeliveryState.waiting ||
                d.state == DeliveryState.sent)) {
          // A file is delivered once the device has all of it.
          _setDelivery(
            m,
            deviceId,
            m.item is FileItem ? DeliveryState.sent : DeliveryState.delivered,
          );
        }
      }
    }
    for (final item in _files.toList()) {
      if (item.id.author == deviceId && item.isActive) _reevaluate(item.id);
    }
  }

  /// Sets how far [item] (sent from here) got to [device]: "Sent",
  /// "Delivered", "Not delivered" ...
  void simulateDelivery(ItemId item, String device, DeliveryState state) {
    final msg = _msg(item);
    if (msg == null || !msg.deliveries.containsKey(device)) return;
    _setDelivery(msg, device, state);
  }

  /// [device] has the whole of the file [item] sent from here
  /// ("Delivered").
  void simulateFileDone(ItemId item, String device) =>
      simulateDelivery(item, device, DeliveryState.delivered);

  /// Another device downloading [item] from this one. A finished upload
  /// counts as "Received" by that device, as in the core.
  void simulateUpload(
    ItemId item,
    String peer, {
    required int sent,
    required int total,
    UploadState state = UploadState.sending,
    int uploadId = 1,
  }) {
    _events.add(
      UploadProgress(
        Upload(
          uploadId: uploadId,
          item: item,
          peer: peer,
          bytesSent: sent,
          total: total,
          via: PeerConnection.direct,
        ),
        state,
      ),
    );
    if (state == UploadState.done) simulateFileDone(item, peer);
  }

  /// A text from [fromId]: to this device only (the conversation with
  /// [fromId]), or with [toAll] to every device ("All devices").
  ItemId simulateIncomingText(
    String fromId,
    String text, {
    bool toAll = false,
    DateTime? at,
  }) {
    final when = at ?? _clock();
    final id = ItemId(fromId, _stamp(when));
    _msgs.add(
      _Msg(
        TextItem(id: id, timestamp: when, text: text),
        recipients: _incomingRecipients(fromId, toAll),
        toAll: toAll,
      ),
    );
    _changed(id);
    return id;
  }

  /// A file from [fromId] that has already been downloaded, received at
  /// [at] (default now). For tests of what can be done with received files.
  ItemId simulateReceivedFile(
    String fromId,
    String name,
    int size, {
    DateTime? at,
    bool toAll = false,
  }) {
    final when = at ?? _clock();
    final id = ItemId(fromId, _stamp(when));
    final separator = _root.contains('\\') ? '\\' : '/';
    _msgs.add(
      _Msg(
        FileItem(
          id: id,
          timestamp: when,
          name: name,
          size: size,
          mime: _mimeFor(name),
          state: FileState.done,
          received: size,
          localPath: '$_root$separator$name',
          internal: true,
          storedAt: when,
        ),
        recipients: _incomingRecipients(fromId, toAll),
        toAll: toAll,
      ),
    );
    _changed(id);
    return id;
  }

  /// Points a file entry at [path] (tests: what the core wrote to disk).
  void simulateLocalPath(ItemId id, String path) {
    final file = _file(id);
    if (file == null) return;
    _replace(file.copyWith(localPath: path));
    _changed(id);
  }

  /// A file entry from [fromId] (for this device, or with [toAll] for every
  /// device). Starts downloading by itself when it is within the automatic
  /// download limit.
  ItemId simulateIncomingFile(
    String fromId,
    String name,
    int size, {
    bool toAll = false,
    String? batch,
  }) {
    final when = _clock();
    final id = ItemId(fromId, _stamp(when));
    _msgs.add(
      _Msg(
        FileItem(
          id: id,
          timestamp: when,
          name: name,
          size: size,
          mime: _mimeFor(name),
          state: FileState.remote,
          batchId: batch,
        ),
        recipients: _incomingRecipients(fromId, toAll),
        toAll: toAll,
      ),
    );
    _changed(id);
    final limit = _settings.autoDownloadLimit;
    if (limit == null || size <= limit) unawaited(download(id));
    return id;
  }

  /// Another device chose "Delete from all devices" for [item].
  void simulateDeletedElsewhere(ItemId item) {
    if (_msg(item) == null) return;
    _deleteHere(item);
  }

  /// Another device removed [deviceId] from the user's devices.
  void simulateRemoved(String deviceId) {
    if (!_members.containsKey(deviceId) || deviceId == selfId) return;
    _dropMember(deviceId);
    _events.add(const CircleChanged());
  }

  /// A device used a code of this one and was let in without a question
  /// (a QR code; or any code while this device had no other device).
  void simulatePaired({
    required String name,
    required DevicePlatform platform,
  }) {
    final id = List.generate(
      32,
      (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
    ).join();
    _addMember(
      DeviceInfo(id: id, name: name, platform: platform),
      PeerConnection.direct,
    );
    _events.add(const CircleChanged());
    _events.add(Paired(deviceId: id, name: name));
  }

  /// A code of this device was used up without a pairing (the core tells
  /// the page to show a new one).
  void simulateTicketSpent(TicketKind kind) {
    final list = liveTickets[kind]!;
    if (list.isNotEmpty) list.removeLast();
    _events.add(TicketSpent(kind));
  }

  /// A new device presents a text code of this device, which has other
  /// devices already. Returns the request id.
  String simulatePairingRequest({
    required String name,
    required DevicePlatform platform,
  }) {
    final requestId =
        'req-${_pending.length + 1}-${_clock().millisecondsSinceEpoch}';
    final id = List.generate(
      32,
      (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
    ).join();
    final request = PairingRequest(
      requestId: requestId,
      device: DeviceInfo(id: id, name: name, platform: platform),
      expiresAt: _clock().add(const Duration(minutes: 2)),
    );
    _pending[requestId] = request;
    _events.add(PairingRequested(request));
    return requestId;
  }

  void simulateError(String code, String message) =>
      _events.add(BackendError(code: code, message: message));

  // -------------------------------------------------------------- internals

  void _changed(ItemId? id) {
    if (!_events.isClosed) _events.add(TimelineChanged(item: id));
  }

  /// The author's clock: milliseconds with room for a counter, strictly
  /// increasing for messages written now (seeded ones are back-dated).
  int _stamp(DateTime at) {
    var stamp = (at.millisecondsSinceEpoch << 12) | (_counter++ & 0xfff);
    if (at.isAfter(_clock().subtract(const Duration(seconds: 1))) &&
        stamp <= _lastStamp) {
      stamp = _lastStamp + 1;
    }
    if (stamp > _lastStamp) _lastStamp = stamp;
    return stamp;
  }

  void _addMember(
    DeviceInfo device,
    PeerConnection connection, {
    DateTime? joinedAt,
  }) {
    _members[device.id] = Member(
      device: device,
      connection: connection,
      isSelf: false,
      relayUrl: 'https://relay.ferrybeam.example',
      lastSeen: _clock(),
    );
    _joined[device.id] = joinedAt ?? _clock();
    _names[device.id] = device.name;
    _platforms[device.id] = device.platform;
  }

  /// [deviceId] is no longer a member: what was still on its way to it is
  /// cancelled, its downloads stop.
  void _dropMember(String deviceId) {
    _members.remove(deviceId);
    for (final m in _msgs) {
      final d = m.deliveries[deviceId];
      if (d != null &&
          (d.state == DeliveryState.waiting || d.state == DeliveryState.sent)) {
        _setDelivery(m, deviceId, DeliveryState.cancelled);
      }
    }
    // Files nobody left can give this device: the core's "sources all
    // gone" (`source_unavailable` with `not_member`).
    for (final m in _msgs) {
      final file = m.item;
      if (file is! FileItem || file.isMine || _hasSource(m)) continue;
      if (file.state == FileState.done ||
          file.state == FileState.local ||
          file.state == FileState.sourceUnavailable) {
        continue;
      }
      _stopTransfer(file.id);
      m.item = file.copyWith(
        state: FileState.sourceUnavailable,
        error: 'not_member',
        bytesPerSecond: 0,
        clearVia: true,
      );
      _changed(file.id);
    }
    for (final item in _files.toList()) {
      if (item.id.author == deviceId && item.isActive) _reevaluate(item.id);
    }
  }

  /// The author or another recipient of [m] is still a member.
  bool _hasSource(_Msg m) =>
      _members.containsKey(m.item.id.author) ||
      m.recipients.any((r) => r != selfId && _members.containsKey(r));

  /// `SendTo` expanded the way the core does (docs/architecture/messaging.md,
  /// "Sending").
  List<String> _expand(SendTo to) {
    final others = _members.keys.where((id) => id != selfId).toList();
    final List<String> devices;
    if (to.isAll) {
      devices = others;
    } else {
      devices = {...to.devices!}.where((d) => d != selfId).toList();
      for (final d in devices) {
        if (!_members.containsKey(d)) {
          throw BackendException('not_member', 'not a member: $d');
        }
      }
    }
    if (devices.isEmpty) {
      throw const BackendException(
        'no_recipients',
        'there is no other device to send to',
      );
    }
    return devices..sort();
  }

  List<String> _incomingRecipients(String fromId, bool toAll) => toAll
      ? ([..._members.keys.where((id) => id != fromId)]..sort())
      : [selfId];

  Map<String, Delivery> _firstDeliveries(
    List<String> recipients,
    DateTime at, {
    required bool file,
  }) {
    final mailbox =
        serverMailbox && _settings.relayPolicy != RelayPolicy.offline;
    return {
      for (final r in recipients)
        r: Delivery(
          device: r,
          state:
              (_members[r]?.connection ?? PeerConnection.offline) !=
                  PeerConnection.offline
              // A file reaches a device online at once, but is delivered
              // only once the device has all of it.
              ? (file ? DeliveryState.sent : DeliveryState.delivered)
              : mailbox
              ? DeliveryState.sent
              : DeliveryState.waiting,
          updatedAt: at,
        ),
    };
  }

  void _setDelivery(_Msg msg, String device, DeliveryState state) {
    msg.deliveries[device] = Delivery(
      device: device,
      state: state,
      updatedAt: _clock(),
    );
    _changed(msg.item.id);
  }

  /// Demo only: online devices fetch the files sent to them a moment later.
  void _autoDeliver(ItemId id) {
    if (!autoSimulate) return;
    final msg = _msg(id);
    if (msg == null || msg.item is! FileItem) return;
    final file = msg.item as FileItem;
    for (final (i, device) in msg.recipients.indexed) {
      if (msg.deliveries[device]?.state != DeliveryState.delivered) continue;
      _later(Duration(milliseconds: 1500 + 700 * i), () {
        simulateUpload(
          id,
          device,
          sent: file.size ~/ 2,
          total: file.size,
          uploadId: (id.seq & 0xffff) + i,
        );
      });
      _later(Duration(milliseconds: 3500 + 700 * i), () {
        simulateUpload(
          id,
          device,
          sent: file.size,
          total: file.size,
          state: UploadState.done,
          uploadId: (id.seq & 0xffff) + i,
        );
      });
    }
  }

  void _deleteHere(ItemId item) {
    _stopTransfer(item);
    _msgs.removeWhere((m) => m.item.id == item);
    _gone.add(item);
    _changed(item);
  }

  /// [msg] as the UI sees it: names, recipients and delivery states filled
  /// in.
  TimelineItem _view(_Msg msg) {
    final item = msg.item;
    final author = item.id.author;
    final mine = author == selfId;
    final recipients = [
      for (final r in msg.recipients)
        Recipient(
          device: r,
          name: _names[r] ?? '',
          platform: _platforms[r],
          isSelf: r == selfId,
        ),
    ];
    final deliveries = mine
        ? [for (final r in msg.recipients) ?msg.deliveries[r]]
        : const <Delivery>[];
    final name = _names[author] ?? '';
    return switch (item) {
      TextItem() => TextItem(
        id: item.id,
        timestamp: item.timestamp,
        text: item.text,
        isMine: mine,
        authorName: name,
        toAll: msg.toAll,
        recipients: recipients,
        deliveries: deliveries,
      ),
      FileItem() => FileItem(
        id: item.id,
        timestamp: item.timestamp,
        name: item.name,
        size: item.size,
        mime: item.mime,
        state: item.state,
        isMine: mine,
        authorName: name,
        toAll: msg.toAll,
        recipients: recipients,
        deliveries: deliveries,
        batchId: item.batchId,
        relPath: item.relPath,
        received: item.received,
        bytesPerSecond: item.bytesPerSecond,
        via: item.via,
        localPath: item.localPath,
        error: item.error,
        internal: item.internal,
        storedAt: item.storedAt,
        exportedAt: item.exportedAt,
      ),
    };
  }

  _Msg? _msg(ItemId id) {
    for (final m in _msgs) {
      if (m.item.id == id) return m;
    }
    return null;
  }

  Iterable<FileItem> get _files =>
      _msgs.map((m) => m.item).whereType<FileItem>();

  FileItem? _file(ItemId id) {
    final item = _msg(id)?.item;
    return item is FileItem ? item : null;
  }

  void _replace(FileItem updated) => _msg(updated.id)?.item = updated;

  void _stopTransfer(ItemId id) => _transfers.remove(id)?.cancel();

  /// Decides what an active download should be doing right now, given the
  /// author's path and the relay policy. Called on start, on every peer
  /// state change, on policy change and on the user's relay answer.
  void _reevaluate(ItemId id) {
    final file = _file(id);
    if (file == null) return;
    final author = _members[id.author];
    final path = author?.connection ?? PeerConnection.offline;

    FileState next;
    switch (path) {
      case PeerConnection.offline:
        next = FileState.queued;
      case PeerConnection.direct:
        next = FileState.transferring;
      case PeerConnection.relay:
      case PeerConnection.bluetooth:
        // As in the core. Nothing goes, whatever the user answers, when
        // the setting says never, or over a relay that is not used
        // (`offline`) or that the file is too large for (a shared relay).
        final slow = _settings.slowFiles;
        final cap = switch (_settings.relayMode) {
          RelayMode.official => relayFileLimit.maxBytes(
            ServerMode.official,
            plan: currentPlan,
          ),
          RelayMode.irohPublic => relayFileLimit.maxBytes(
            ServerMode.irohPublic,
          ),
          RelayMode.custom => null,
        };
        final refused =
            slow.never ||
            (path == PeerConnection.relay &&
                (_settings.relayPolicy == RelayPolicy.offline ||
                    (cap != null && file.size > cap)));
        if (refused) {
          next = FileState.awaitingDirect;
        } else if (slow.within(file.size) ||
            (_relayAllowed[id]?.contains(path) ?? false)) {
          next = FileState.transferring;
        } else if (_relayWait.contains(id)) {
          // The user already said "wait for direct" for this file.
          next = FileState.awaitingDirect;
        } else {
          next = FileState.awaitingRelayConfirm;
        }
    }

    final wasAsking = file.state == FileState.awaitingRelayConfirm;
    _replace(
      file.copyWith(
        state: next,
        via: path,
        bytesPerSecond: next == FileState.transferring ? null : 0,
      ),
    );

    if (next == FileState.transferring) {
      _transfers[id] ??= Timer.periodic(_tick, (_) => _advance(id));
    } else {
      _stopTransfer(id);
    }
    _changed(id);
    if (next == FileState.awaitingRelayConfirm && !wasAsking) {
      _events.add(RelayConfirmNeeded(item: id, size: file.size, via: path));
    }
  }

  void _advance(ItemId id) {
    final file = _file(id);
    if (file == null || file.state != FileState.transferring) {
      _stopTransfer(id);
      return;
    }
    final path = _members[id.author]?.connection ?? PeerConnection.offline;
    final rate = switch (path) {
      PeerConnection.direct => directRate,
      PeerConnection.bluetooth => bluetoothRate,
      _ => relayRate,
    };
    final step = rate * _tick.inMilliseconds ~/ 1000;
    final received = min(file.size, file.received + step);

    if (received >= file.size) {
      _stopTransfer(id);
      _relayAllowed.remove(id);
      final separator = _root.contains('\\') ? '\\' : '/';
      _replace(
        file.copyWith(
          state: FileState.done,
          received: file.size,
          bytesPerSecond: 0,
          clearVia: true,
          localPath: '$_root$separator${file.name}',
          internal: true,
          storedAt: _clock(),
        ),
      );
      _changed(id);
      return;
    }
    _replace(
      file.copyWith(received: received, bytesPerSecond: rate, via: path),
    );
    _events.add(
      TransferProgress(
        item: id,
        received: received,
        total: file.size,
        bytesPerSecond: rate,
        via: path,
      ),
    );
  }

  void _later(Duration delay, void Function() action) {
    late final Timer timer;
    timer = Timer(delay, () {
      _timers.remove(timer);
      if (!_events.isClosed) action();
    });
    _timers.add(timer);
  }

  static String _mimeFor(String name) {
    final ext = name.contains('.') ? name.split('.').last.toLowerCase() : '';
    return switch (ext) {
      'jpg' || 'jpeg' => 'image/jpeg',
      'png' => 'image/png',
      'heic' => 'image/heic',
      'mp4' => 'video/mp4',
      'mov' => 'video/quicktime',
      'mp3' => 'audio/mpeg',
      'pdf' => 'application/pdf',
      'zip' => 'application/zip',
      'txt' || 'md' => 'text/plain',
      'xlsx' =>
        'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
      'docx' => 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
      'apk' => 'application/vnd.android.package-archive',
      _ => 'application/octet-stream',
    };
  }

  void _seedCircle() {
    final now = _clock();
    final selfIsPhone = _self.platform == DevicePlatform.android;
    final hasPhone = otherDevices >= 1;
    final hasLaptop = otherDevices >= 2;
    final hasNas = otherDevices >= 3;
    final hasWeb = otherDevices >= 4;
    // The "other" everyday device is whichever kind this one is not.
    if (hasPhone) {
      _addMember(
        DeviceInfo(
          id: phoneId,
          name: selfIsPhone ? _studyDesktop : 'Pixel 8',
          platform: selfIsPhone
              ? DevicePlatform.windows
              : DevicePlatform.android,
        ),
        PeerConnection.direct,
        joinedAt: now.subtract(const Duration(days: 90)),
      );
    }
    if (hasLaptop) {
      _addMember(
        DeviceInfo(
          id: laptopId,
          name: _say(
            'Work laptop',
            zh: '工作笔记本',
            zhHant: '工作筆電',
            ja: '仕事用ノートパソコン',
          ),
          platform: DevicePlatform.windows,
        ),
        PeerConnection.relay,
        joinedAt: now.subtract(const Duration(days: 80)),
      );
    }
    if (hasNas) {
      _addMember(
        DeviceInfo(
          id: nasId,
          name: _say(
            'Home server',
            zh: '家里的服务器',
            zhHant: '家裡的伺服器',
            ja: '自宅のサーバー',
          ),
          platform: DevicePlatform.cli,
        ),
        PeerConnection.offline,
        joinedAt: now.subtract(const Duration(days: 60)),
      );
      _members[nasId] = _members[nasId]!.copyWith(
        lastSeen: now.subtract(const Duration(hours: 3, minutes: 12)),
      );
    }
    if (hasWeb) {
      // A browser has no local network path: always on the relay.
      _addMember(
        DeviceInfo(
          id: webId,
          name: _say(
            'Library browser',
            zh: '图书馆的浏览器',
            zhHant: '圖書館的瀏覽器',
            ja: '図書館のブラウザ',
          ),
          platform: DevicePlatform.web,
        ),
        PeerConnection.relay,
        joinedAt: now.subtract(const Duration(days: 3)),
      );
    }

    DateTime ago({int days = 0, int hours = 0, int minutes = 0}) =>
        now.subtract(Duration(days: days, hours: hours, minutes: minutes));

    /// A message from [author]; from this device it goes to [to] (or to
    /// every other device with [all]) with the given delivery states.
    void add(
      TimelineItem item, {
      List<String> to = const [],
      bool all = false,
      Map<String, DeliveryState> states = const {},
    }) {
      final mine = item.id.author == selfId;
      final recipients = mine
          ? (all
                ? ([..._members.keys.where((id) => id != selfId)]..sort())
                : to)
          : _incomingRecipients(item.id.author, all);
      _msgs.add(
        _Msg(
          item,
          recipients: recipients,
          toAll: all,
          deliveries: mine
              ? {
                  for (final r in recipients)
                    r: Delivery(
                      device: r,
                      state: states[r] ?? DeliveryState.delivered,
                      updatedAt: item.timestamp.add(const Duration(seconds: 2)),
                    ),
                }
              : null,
        ),
      );
    }

    void text(
      String author,
      DateTime at,
      String body, {
      List<String> to = const [],
      bool all = false,
      Map<String, DeliveryState> states = const {},
    }) => add(
      TextItem(id: ItemId(author, _stamp(at)), timestamp: at, text: body),
      to: to,
      all: all,
      states: states,
    );

    FileItem file(
      String author,
      DateTime at,
      String name,
      int size,
      FileState state, {
      int received = 0,
      PeerConnection? via,
      String? batch,
      List<String> to = const [],
      Map<String, DeliveryState> states = const {},
    }) {
      final separator = _root.contains('\\') ? '\\' : '/';
      final item = FileItem(
        id: ItemId(author, _stamp(at)),
        timestamp: at,
        name: name,
        size: size,
        mime: _mimeFor(name),
        state: state,
        received: state == FileState.done ? size : received,
        via: via,
        batchId: batch,
        localPath: state == FileState.done || state == FileState.local
            ? '$_root$separator$name'
            : null,
        internal: state == FileState.done,
        storedAt: state == FileState.done ? at : null,
      );
      add(item, to: to, states: states);
      return item;
    }

    const mb = 1024 * 1024;

    // The laptop: a review, its deck, a report sent back, a big dataset.
    FileItem? dataset;
    if (hasLaptop) {
      text(
        laptopId,
        ago(days: 1, hours: 3, minutes: 40),
        _say(
          'Design review Thursday 15:00\nRoom B3-204. Bring the prototype.',
          zh: '周四 15:00 评审会\n会议室 B3-204，记得带上原型机。',
          zhHant: '週四 15:00 評審會\n會議室 B3-204，記得帶上原型機。',
          ja: '木曜 15:00 デザインレビュー\n会議室 B3-204。試作機を持ってきてください。',
        ),
      );
      file(
        laptopId,
        ago(days: 1, hours: 3, minutes: 38),
        _say(
          'review-deck-v3.pdf',
          zh: '评审材料-第三版.pdf',
          zhHant: '評審資料-第三版.pdf',
          ja: 'レビュー資料-第3版.pdf',
        ),
        (4.6 * mb).round(),
        FileState.done,
      );
      file(
        selfId,
        ago(days: 1, hours: 1, minutes: 5),
        _say(
          'quarterly-report.xlsx',
          zh: '季度报表.xlsx',
          zhHant: '季度報表.xlsx',
          ja: '四半期レポート.xlsx',
        ),
        482 * 1024,
        FileState.local,
        to: [laptopId],
        states: {laptopId: DeliveryState.delivered},
      );
      dataset = file(
        laptopId,
        ago(minutes: 6),
        _say(
          'training-set.zip',
          zh: '训练数据集.zip',
          zhHant: '訓練資料集.zip',
          ja: '学習データセット.zip',
        ),
        1240 * mb,
        FileState.remote,
      );
    }

    // The phone: a link, the Wi-Fi password, two photos, a video, a code.
    FileItem? video;
    if (hasPhone) {
      text(
        phoneId,
        ago(hours: 5, minutes: 22),
        'https://docs.rs/iroh/latest/iroh/',
      );
      text(
        selfId,
        ago(hours: 5, minutes: 20),
        _say(
          'Wi-Fi password: harbor-light-2291',
          zh: 'Wi-Fi 密码：harbor-light-2291',
          zhHant: 'Wi-Fi 密碼：harbor-light-2291',
          ja: 'Wi-Fi パスワード：harbor-light-2291',
        ),
        to: [phoneId],
      );
      file(
        phoneId,
        ago(hours: 2, minutes: 14),
        'IMG_20261114_164502.jpg',
        (3.1 * mb).round(),
        FileState.done,
        batch: 'photos-1',
      );
      file(
        phoneId,
        ago(hours: 2, minutes: 14),
        'IMG_20261114_164519.jpg',
        (2.8 * mb).round(),
        FileState.done,
        batch: 'photos-1',
      );
      video = file(
        phoneId,
        ago(minutes: 9),
        _say(
          'harbour-timelapse.mp4',
          zh: '码头延时摄影.mp4',
          zhHant: '碼頭縮時攝影.mp4',
          ja: '港のタイムラプス.mp4',
        ),
        842 * mb,
        FileState.remote,
        received: 318 * mb,
      );
      text(
        phoneId,
        ago(minutes: 2),
        _say(
          'Your code is 480 216. It expires in 10 minutes.',
          zh: '验证码 480 216，10 分钟内有效',
          zhHant: '驗證碼 480 216，10 分鐘內有效',
          ja: '確認コードは 480 216 です。10 分間有効です。',
        ),
      );
    }

    // The home server: a reminder that never got there (it was off for a
    // month), photos it has, last night's backup, and a question it has
    // not seen yet.
    if (hasNas) {
      text(
        selfId,
        ago(days: 40),
        _say(
          'Check the backups at the end of the month.',
          zh: '月底记得核对一下备份。',
          zhHant: '月底記得核對一下備份。',
          ja: '月末にバックアップを確認すること。',
        ),
        to: [nasId],
        states: {nasId: DeliveryState.expired},
      );
      file(
        selfId,
        ago(days: 2, hours: 4),
        _say(
          'family-photos-2026.zip',
          zh: '家庭照片-2026.zip',
          zhHant: '家庭照片-2026.zip',
          ja: '家族写真-2026.zip',
        ),
        364 * mb,
        FileState.local,
        to: [nasId],
        states: {nasId: DeliveryState.delivered},
      );
      text(
        selfId,
        ago(days: 2, hours: 4),
        _say(
          'These go into /photos/2026.',
          zh: '这些放进 /photos/2026。',
          zhHant: '這些放進 /photos/2026。',
          ja: 'これは /photos/2026 に入れておくこと。',
        ),
        to: [nasId],
      );
      file(
        nasId,
        ago(hours: 3, minutes: 30),
        'backup-2026-11-14.tar.zst',
        2210 * mb,
        FileState.sourceUnavailable,
      );
      text(
        selfId,
        ago(hours: 2),
        _say(
          "Did last night's backup finish?",
          zh: '昨晚的备份做完了吗？',
          zhHant: '昨晚的備份做完了嗎？',
          ja: '昨夜のバックアップは終わった？',
        ),
        to: [nasId],
        states: {nasId: DeliveryState.sent},
      );
    }

    // The browser: a note typed on the library's computer.
    if (hasWeb) {
      text(
        webId,
        ago(hours: 1, minutes: 15),
        _say(
          'Library card 2026-0417, books due Dec 3',
          zh: '借书证号 2026-0417，还书日期 12 月 3 日',
          zhHant: '借書證號 2026-0417，還書日期 12 月 3 日',
          ja: '図書カード番号 2026-0417、返却期限は 12 月 3 日',
        ),
      );
    }

    // To all devices: one from the laptop, one from here that two of the
    // three devices have so far.
    if (hasPhone && hasLaptop) {
      text(
        laptopId,
        ago(hours: 3),
        _say(
          "Friday's review moves to 10:00, same room.",
          zh: '周五的评审改到上午 10 点，地点不变。',
          zhHant: '週五的評審改到上午 10 點，地點不變。',
          ja: '金曜のレビューは 10:00 に変更です。場所は同じです。',
        ),
        all: true,
      );
      text(
        selfId,
        ago(minutes: 40),
        _say(
          'Taking the 18:40 ferry home tonight.',
          zh: '今晚坐 18:40 的渡轮回家。',
          zhHant: '今晚坐 18:40 的渡輪回家。',
          ja: '今夜は 18:40 のフェリーで帰ります。',
        ),
        all: true,
        states: {if (hasNas) nasId: DeliveryState.sent},
      );
    }

    // Put the two large files into the states the UI most needs to show: one
    // travelling on a direct path, one stopped at the relay question.
    if (video != null) unawaited(download(video.id));
    if (dataset != null) unawaited(download(dataset.id));
  }

  /// The unattended demo: connection changes, an incoming message, a file.
  void _startScript() {
    if (!_members.containsKey(phoneId)) return;
    _later(const Duration(seconds: 12), () {
      simulateIncomingText(
        phoneId,
        _say(
          'At the pier. The ferry leaves at 18:40.',
          zh: '到码头了，船 18:40 开',
          zhHant: '到碼頭了，船 18:40 開',
          ja: '港に着きました。フェリーは 18:40 発です。',
        ),
      );
    });
    if (_members.containsKey(laptopId)) {
      _later(const Duration(seconds: 20), () {
        simulatePeerState(laptopId, PeerConnection.direct);
      });
      _later(const Duration(seconds: 48), () {
        simulatePeerState(laptopId, PeerConnection.relay);
      });
    }
    _later(const Duration(seconds: 34), () {
      simulateIncomingFile(
        phoneId,
        _say(
          'ferry-ticket.pdf',
          zh: '船票.pdf',
          zhHant: '船票.pdf',
          ja: 'フェリー乗船券.pdf',
        ),
        (1.4 * 1024 * 1024).round(),
      );
    });
  }
}

/// One message as the fake keeps it: the entry, who it was for, and (sent
/// from here) how far it got to each of them.
class _Msg {
  _Msg(
    this.item, {
    required this.recipients,
    required this.toAll,
    Map<String, Delivery>? deliveries,
  }) : deliveries = deliveries ?? {};

  TimelineItem item;
  final List<String> recipients;
  final bool toAll;
  final Map<String, Delivery> deliveries;
}
