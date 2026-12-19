import 'dart:async';
import 'dart:convert';
import 'dart:math';

import 'backend.dart';

/// In-memory [FerryBeamBackend] for UI development, demos and widget tests.
///
/// It behaves like a circle of three devices: this one and two peers whose
/// connection state moves around. Downloads advance on a timer at a speed
/// that depends on the path, and the relay policy from design.md section 6
/// is enforced the same way the core will enforce it, so every state the UI
/// has to draw can be reached.
///
/// With `autoSimulate: false` nothing happens on its own; tests drive it
/// through the `simulate*` methods and by pumping time.
class FakeBackend implements FerryBeamBackend {
  FakeBackend({
    this.selfPlatform = DevicePlatform.windows,
    this.autoSimulate = true,
    this.seed = true,
    this.chinese = false,
    DateTime Function()? clock,
  }) : _clock = clock ?? DateTime.now;

  final DevicePlatform selfPlatform;
  final bool autoSimulate;
  final bool seed;

  /// Seed content language.
  final bool chinese;
  final DateTime Function() _clock;

  static const selfId =
      '3f9a1c0e7b2d48a6915cfe04d7a3b8126e5f0a9c4d1b7e3829f6a0c5d4e3b2a1';
  static const phoneId =
      'b81e5d2a09c74f63a1d8e7b0c6f5a4932d1e0f9a8b7c6d5e4f3a2b1c0d9e8f70';
  static const laptopId =
      '6c0d4a7e1f2b39c85a6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f9a0b1c2d';

  /// Simulated throughput per path, bytes per second.
  static const directRate = 14 * 1024 * 1024;
  static const relayRate = 640 * 1024;
  static const _tick = Duration(milliseconds: 250);

  final _events = StreamController<BackendEvent>.broadcast();
  final _members = <String, Member>{};
  final _items = <TimelineItem>[];
  final _seq = <String, int>{};
  final _transfers = <ItemId, Timer>{};
  final _relayAllowed = <ItemId>{};
  final _pending = <String, PairingRequest>{};
  final _timers = <Timer>[];
  final _random = Random(7);

  late DeviceInfo _self;
  late NodeSettings _settings;
  String _circleId = 'a4c1e9f02b7d4e63805f1a2b3c4d5e6f';
  bool _started = false;
  String? _ticket;

  /// Last value passed to [setPushToken]; lets tests assert the wiring.
  String? pushToken;

  /// Payloads passed to [handlePush].
  final List<Map<String, String>> handledPushes = [];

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
    final mobile =
        config.platform == DevicePlatform.android ||
        config.platform == DevicePlatform.ios;
    _settings = NodeSettings(
      relayPolicy: RelayPolicy.standard,
      autoDownloadLimit: mobile ? relayConfirmThresholdBytes : null,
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
    id: _circleId,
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
            PeerConnection.offline => null,
          },
        ),
    ],
  );

  @override
  Future<String> createPairingTicket() async {
    final payload = jsonEncode({
      'host': selfId,
      'relay': _settings.relayUrl ?? 'https://relay.ferrybeam.example',
      'addrs': ['192.168.1.20:51820'],
      'secret': List.generate(
        16,
        (_) => _random.nextInt(256).toRadixString(16).padLeft(2, '0'),
      ).join(),
      'exp': _clock().add(const Duration(minutes: 10)).millisecondsSinceEpoch,
    });
    _ticket =
        'ferrybeam:pair:${base64Url.encode(utf8.encode(payload)).replaceAll('=', '')}';
    if (autoSimulate) {
      _later(const Duration(seconds: 5), () {
        simulatePairingRequest(
          name: chinese ? '客厅平板' : 'Living-room tablet',
          platform: DevicePlatform.android,
        );
      });
    }
    return _ticket!;
  }

  @override
  Future<void> join(String ticket) async {
    final trimmed = ticket.trim();
    if (!trimmed.startsWith('ferrybeam:pair:') || trimmed.length < 24) {
      throw const BackendException(
        'invalid_ticket',
        'This is not a FerryBeam pairing ticket.',
      );
    }
    await Future<void>.delayed(const Duration(milliseconds: 900));
    _circleId = 'd7e2b1a09c8f4e6d5b3a2c1f0e9d8c7b';
    const hostId =
        '90ab12cd34ef56a7b8c9d0e1f2a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5';
    _members[hostId] = Member(
      device: DeviceInfo(
        id: hostId,
        name: chinese ? '书房台式机' : 'Study desktop',
        platform: DevicePlatform.windows,
      ),
      connection: PeerConnection.direct,
      isSelf: false,
      lastSeen: _clock(),
    );
    _events.add(const CircleChanged());
    _events.add(
      const PeerStateChanged(
        deviceId: hostId,
        connection: PeerConnection.direct,
      ),
    );
  }

  @override
  Future<List<Upload>> uploads() async => const [];

  @override
  int get relayConfirmThreshold => relayConfirmThresholdBytes;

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
    _ticket = null;
    _members[request.device.id] = Member(
      device: request.device,
      connection: PeerConnection.direct,
      isSelf: false,
      lastSeen: _clock(),
    );
    _events.add(const CircleChanged());
  }

  @override
  Future<void> removeMember(String deviceId) async {
    if (deviceId == selfId) {
      throw const BackendException(
        'cannot_remove_self',
        'A device cannot remove itself.',
      );
    }
    if (_members.remove(deviceId) == null) return;
    for (final item in _items.whereType<FileItem>().toList()) {
      if (item.id.author == deviceId && item.isActive) _reevaluate(item.id);
    }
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
    _events.add(const CircleChanged());
  }

  @override
  Future<void> sendText(String text) async {
    if (text.trim().isEmpty) return;
    _append(TextItem(id: _nextId(selfId), timestamp: _clock(), text: text));
  }

  @override
  Future<void> sendFiles(
    List<String> paths, {
    List<String> recipients = const [],
  }) async {
    if (paths.isEmpty) return;
    final batch = paths.length > 1
        ? 'batch-${_clock().microsecondsSinceEpoch}'
        : null;
    for (final path in paths) {
      final name = path.split(RegExp(r'[\\/]')).last;
      _items.add(
        FileItem(
          id: _nextId(selfId),
          timestamp: _clock(),
          name: name,
          // A stable made-up size, so the same path always looks the same.
          size: 40 * 1024 + (name.hashCode.abs() % (9 * 1024 * 1024)),
          mime: _mimeFor(name),
          state: FileState.local,
          batchId: batch,
          localPath: path,
          recipients: recipients,
        ),
      );
    }
    _events.add(const TimelineChanged());
  }

  @override
  Future<List<TimelineItem>> timeline({ItemId? before, int limit = 50}) async {
    final sorted = [..._items]..sort(_newestFirst);
    var start = 0;
    if (before != null) {
      final index = sorted.indexWhere((i) => i.id == before);
      start = index < 0 ? sorted.length : index + 1;
    }
    return sorted.skip(start).take(limit).toList();
  }

  @override
  Future<void> download(ItemId item) async {
    final file = _file(item);
    if (file == null) return;
    if (file.state == FileState.done ||
        file.state == FileState.local ||
        file.state == FileState.sourceUnavailable) {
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
    _events.add(const TimelineChanged());
  }

  @override
  Future<void> confirmRelay(ItemId item, {required bool allow}) async {
    final file = _file(item);
    if (file == null || file.state != FileState.awaitingRelayConfirm) return;
    if (allow) {
      _relayAllowed.add(item);
      _reevaluate(item);
    } else {
      _replace(file.copyWith(state: FileState.awaitingDirect));
      _events.add(const TimelineChanged());
    }
  }

  @override
  Future<void> delete(ItemId item) async {
    _stopTransfer(item);
    _items.removeWhere((i) => i.id == item);
    _events.add(const TimelineChanged());
  }

  /// Pretend `<data dir>/files`.
  String _root = '';

  @override
  String? get filesRoot => _started ? _root : null;

  /// Free and total space the fake reports; tests change it.
  int? volumeFree;
  int? volumeTotal;

  @override
  Future<void> sendFilesMoving(
    List<String> paths, {
    List<String> recipients = const [],
  }) async {
    movedPaths.addAll(paths);
    await sendFiles(paths, recipients: recipients);
  }

  /// Everything handed to [sendFilesMoving].
  final movedPaths = <String>[];

  @override
  Future<void> markExported(List<ItemId> items) async {
    for (final id in items) {
      final file = _file(id);
      if (file == null || file.localPath == null) continue;
      _replace(file.copyWith(exportedAt: _clock()));
    }
    _events.add(const TimelineChanged());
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
    }
    if (!dryRun && count > 0) _events.add(const TimelineChanged());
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
      _items.whereType<FileItem>().where((f) {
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
    for (final f in _items.whereType<FileItem>().where(_stored)) {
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
      for (final item in _items.whereType<FileItem>().toList()) {
        if (item.isActive) _reevaluate(item.id);
      }
    }
  }

  @override
  Future<void> setPushToken(String? token) async => pushToken = token;

  @override
  Future<void> handlePush(Map<String, String> payload) async {
    handledPushes.add(payload);
    if (payload['t'] == 'mail') {
      simulateIncomingText(
        payload['from'] ?? phoneId,
        chinese ? '（由推送唤醒后收到）' : '(delivered after a push wake-up)',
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

  /// Moves a peer between offline, relay and direct.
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
    for (final item in _items.whereType<FileItem>().toList()) {
      if (item.id.author == deviceId && item.isActive) _reevaluate(item.id);
    }
  }

  /// Another device downloading [item] from this one.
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
  }

  ItemId simulateIncomingText(String fromId, String text) {
    final id = _nextId(fromId);
    _append(TextItem(id: id, timestamp: _clock(), text: text));
    return id;
  }

  /// A file entry from a peer. Starts downloading by itself when it is within
  /// the automatic download limit.
  /// A file from [fromId] that has already been downloaded, received at
  /// [at] (default now). For tests of what can be done with received files.
  ItemId simulateReceivedFile(
    String fromId,
    String name,
    int size, {
    DateTime? at,
  }) {
    final id = _nextId(fromId);
    final separator = _root.contains('\\') ? '\\' : '/';
    _append(
      FileItem(
        id: id,
        timestamp: at ?? _clock(),
        name: name,
        size: size,
        mime: _mimeFor(name),
        state: FileState.done,
        received: size,
        localPath: '$_root$separator$name',
        internal: true,
        storedAt: at ?? _clock(),
      ),
    );
    return id;
  }

  /// Points a file entry at [path] (tests: what the core wrote to disk).
  void simulateLocalPath(ItemId id, String path) {
    final file = _file(id);
    if (file == null) return;
    _replace(file.copyWith(localPath: path));
    _events.add(const TimelineChanged());
  }

  /// [recipients]: the devices it was sent to; this one downloads it on
  /// its own only when it is among them (or none are named).
  ItemId simulateIncomingFile(
    String fromId,
    String name,
    int size, {
    List<String> recipients = const [],
  }) {
    final id = _nextId(fromId);
    _append(
      FileItem(
        id: id,
        timestamp: _clock(),
        name: name,
        size: size,
        mime: _mimeFor(name),
        state: FileState.remote,
        recipients: recipients,
      ),
    );
    final limit = _settings.autoDownloadLimit;
    final forMe = recipients.isEmpty || recipients.contains(selfId);
    if (forMe && (limit == null || size <= limit)) {
      unawaited(download(id));
    }
    return id;
  }

  /// A new device presents the current ticket. Returns the request id.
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

  static int _newestFirst(TimelineItem a, TimelineItem b) {
    final byTime = b.timestamp.compareTo(a.timestamp);
    return byTime != 0 ? byTime : b.id.compareTo(a.id);
  }

  ItemId _nextId(String author) {
    final next = (_seq[author] ?? 0) + 1;
    _seq[author] = next;
    return ItemId(author, next);
  }

  void _append(TimelineItem item) {
    _items.add(item);
    _events.add(const TimelineChanged());
  }

  FileItem? _file(ItemId id) {
    for (final item in _items) {
      if (item.id == id && item is FileItem) return item;
    }
    return null;
  }

  void _replace(FileItem updated) {
    final index = _items.indexWhere((i) => i.id == updated.id);
    if (index >= 0) _items[index] = updated;
  }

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
        if (_settings.relayPolicy != RelayPolicy.standard) {
          next = FileState.awaitingDirect;
        } else if (file.state == FileState.awaitingDirect) {
          // The user already said "wait for direct" for this file.
          next = FileState.awaitingDirect;
        } else if (file.size >= relayConfirmThresholdBytes &&
            !_relayAllowed.contains(id)) {
          next = FileState.awaitingRelayConfirm;
        } else {
          next = FileState.transferring;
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
    _events.add(const TimelineChanged());
    if (next == FileState.awaitingRelayConfirm && !wasAsking) {
      _events.add(RelayConfirmNeeded(item: id, size: file.size));
    }
  }

  void _advance(ItemId id) {
    final file = _file(id);
    if (file == null || file.state != FileState.transferring) {
      _stopTransfer(id);
      return;
    }
    final path = _members[id.author]?.connection ?? PeerConnection.offline;
    final rate = path == PeerConnection.direct ? directRate : relayRate;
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
      _events.add(const TimelineChanged());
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
    // The "other" everyday device is whichever kind this one is not.
    _members[phoneId] = Member(
      device: DeviceInfo(
        id: phoneId,
        name: selfIsPhone ? (chinese ? '书房台式机' : 'Study desktop') : 'Pixel 8',
        platform: selfIsPhone ? DevicePlatform.windows : DevicePlatform.android,
      ),
      connection: PeerConnection.direct,
      isSelf: false,
      relayUrl: 'https://relay.ferrybeam.example',
      lastSeen: now,
    );
    _members[laptopId] = Member(
      device: DeviceInfo(
        id: laptopId,
        name: chinese ? '工作笔记本' : 'Work laptop',
        platform: DevicePlatform.windows,
      ),
      connection: PeerConnection.relay,
      isSelf: false,
      relayUrl: 'https://relay.ferrybeam.example',
      lastSeen: now,
    );
    const nasId =
        '15e7c3a9d0b24f68a7c1e5d9b3f20846ac7e19d5b08f3a6c2e4d7b90f1a35c68';
    _members[nasId] = Member(
      device: DeviceInfo(
        id: nasId,
        name: chinese ? '家里的服务器' : 'Home server',
        platform: DevicePlatform.cli,
      ),
      connection: PeerConnection.offline,
      isSelf: false,
      lastSeen: now.subtract(const Duration(hours: 3, minutes: 12)),
    );

    DateTime ago({int days = 0, int hours = 0, int minutes = 0}) =>
        now.subtract(Duration(days: days, hours: hours, minutes: minutes));

    void text(String author, DateTime at, String body) =>
        _items.add(TextItem(id: _nextId(author), timestamp: at, text: body));
    FileItem file(
      String author,
      DateTime at,
      String name,
      int size,
      FileState state, {
      int received = 0,
      PeerConnection? via,
      String? batch,
    }) {
      final separator = _root.contains('\\') ? '\\' : '/';
      final item = FileItem(
        id: _nextId(author),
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
      _items.add(item);
      return item;
    }

    const mb = 1024 * 1024;
    final zh = chinese;

    text(
      laptopId,
      ago(days: 1, hours: 3, minutes: 40),
      zh
          ? '周四 15:00 评审会\n会议室 B3-204，记得带上原型机。'
          : 'Design review Thursday 15:00\nRoom B3-204. Bring the prototype.',
    );
    file(
      laptopId,
      ago(days: 1, hours: 3, minutes: 38),
      zh ? '评审材料-第三版.pdf' : 'review-deck-v3.pdf',
      (4.6 * mb).round(),
      FileState.done,
    );
    file(
      selfId,
      ago(days: 1, hours: 1, minutes: 5),
      zh ? '季度报表.xlsx' : 'quarterly-report.xlsx',
      482 * 1024,
      FileState.local,
    );
    text(
      phoneId,
      ago(hours: 5, minutes: 22),
      'https://docs.rs/iroh/latest/iroh/',
    );
    text(
      selfId,
      ago(hours: 5, minutes: 20),
      zh ? 'Wi-Fi 密码：harbor-light-2291' : 'Wi-Fi password: harbor-light-2291',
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
    file(
      nasId,
      ago(hours: 3, minutes: 30),
      'backup-2026-11-14.tar.zst',
      2210 * mb,
      FileState.sourceUnavailable,
    );
    final video = file(
      phoneId,
      ago(minutes: 9),
      zh ? '码头延时摄影.mp4' : 'harbour-timelapse.mp4',
      842 * mb,
      FileState.remote,
      received: 318 * mb,
    );
    final dataset = file(
      laptopId,
      ago(minutes: 6),
      zh ? '训练数据集.zip' : 'training-set.zip',
      1240 * mb,
      FileState.remote,
    );
    text(
      phoneId,
      ago(minutes: 2),
      zh
          ? '验证码 480 216，10 分钟内有效'
          : 'Your code is 480 216. It expires in 10 minutes.',
    );

    // Put the two large files into the states the UI most needs to show: one
    // travelling on a direct path, one stopped at the relay question.
    unawaited(download(video.id));
    unawaited(download(dataset.id));
  }

  /// The unattended demo: connection changes, an incoming message, a file.
  void _startScript() {
    _later(const Duration(seconds: 12), () {
      simulateIncomingText(
        phoneId,
        chinese ? '到码头了，船 18:40 开' : 'At the pier. The ferry leaves at 18:40.',
      );
    });
    _later(const Duration(seconds: 20), () {
      simulatePeerState(laptopId, PeerConnection.direct);
    });
    _later(const Duration(seconds: 34), () {
      simulateIncomingFile(
        phoneId,
        chinese ? '船票.pdf' : 'ferry-ticket.pdf',
        (1.4 * 1024 * 1024).round(),
      );
    });
    _later(const Duration(seconds: 48), () {
      simulatePeerState(laptopId, PeerConnection.relay);
    });
  }
}
