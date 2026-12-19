import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../backend/backend.dart';
import '../backend/connection_choice.dart';
import '../backend/relay_limits.dart';
import 'outbox.dart';

/// Something the shell should tell the user about, once.
@immutable
sealed class Notice {
  const Notice();
}

/// New entries arrived from other devices.
class IncomingNotice extends Notice {
  const IncomingNotice(this.items, this.from);

  final List<TimelineItem> items;
  final DeviceInfo? from;
}

/// A download finished.
class DownloadedNotice extends Notice {
  const DownloadedNotice(this.item);

  final FileItem item;
}

class RelayConfirmNotice extends Notice {
  const RelayConfirmNotice(this.item);

  final FileItem item;
}

class PairingNotice extends Notice {
  const PairingNotice(this.request);

  final PairingRequest request;
}

/// Something about this device's place among the user's devices that stays
/// on screen until dealt with (a banner on the timeline).
sealed class CircleAlert {
  const CircleAlert();
}

/// Another device removed this one; its content is still here.
class RemovedAlert extends CircleAlert {
  const RemovedAlert();
}

/// The other devices no longer recognise this one; it should be added again.
class NotRecognizedAlert extends CircleAlert {
  const NotRecognizedAlert();
}

/// A member showed different records to different devices: suggest
/// removing it. [member] is null when it could not be matched.
class ForkedAlert extends CircleAlert {
  const ForkedAlert(this.member, this.prefix);

  final Member? member;

  /// First ten hex characters of the device id, from the core's message.
  final String? prefix;
}

class ErrorNotice extends Notice {
  const ErrorNotice(this.code, this.message);

  final String code;
  final String message;
}

/// Mirrors backend state for the widgets and turns backend events into
/// [Notice]s. It talks only to [FerryBeamBackend], so it works unchanged
/// over the fake and the real backend.
class AppController extends ChangeNotifier {
  /// [outboxDir]: where the platform keeps copies of picked files (iOS,
  /// Android);
  /// see [Outbox]. Null where there is none.
  AppController(this.backend, {String? outboxDir})
    : outbox = outboxDir == null ? null : Outbox(outboxDir);

  final FerryBeamBackend backend;
  final Outbox? outbox;

  static const _pageSize = 60;

  bool ready = false;
  final _ready = Completer<void>();

  /// Completes once [init] has started the node and read its state. Work
  /// that can arrive before that (a share that launched the app) waits here.
  Future<void> get whenReady => _ready.future;

  /// Why [init] failed (the node could not start); shown instead of the
  /// spinner.
  String? startError;

  /// The core's error code for [startError], when it has one (`storage`:
  /// the database cannot be read by this build, or is damaged).
  String? startErrorCode;

  NodeConfig? _config;

  /// Shown as a banner until dismissed (see [CircleAlert]).
  CircleAlert? alert;

  void dismissAlert() {
    alert = null;
    _notify();
  }

  /// This device is on its way out of the circle (removed or left).
  bool get leaving => circle?.leaving ?? false;

  /// What the advanced connection settings need on top of the core's
  /// settings (see `backend/connection_choice.dart`), kept in
  /// `<data dir>/ui-prefs.json`.
  ConnectionPrefs connectionPrefs = const ConnectionPrefs();

  /// Files at least this large ask before travelling over a relay (the
  /// core's threshold, not a number of our own).
  int get relayConfirmThreshold => backend.relayConfirmThreshold;

  /// `send_files` calls still reading and hashing their files, by send id.
  /// Their entries are not on the timeline yet.
  final Map<int, SendPreparing> preparing = {};
  int _sendsInFlight = 0;
  DeviceInfo? self;
  Circle? circle;
  NodeSettings? settings;

  /// Oldest first, which is the order the timeline draws in.
  List<TimelineItem> items = const [];
  bool hasOlder = false;
  final List<PairingRequest> pairingRequests = [];

  /// Files this device is serving to others, by upload id. Keeps the Android
  /// foreground service up while another device downloads from this one.
  final Map<int, Upload> uploads = {};

  /// Devices that got the whole of a file from this one since FerryBeam
  /// started, by file: "Received by …" under it. Not kept across restarts.
  final Map<ItemId, Set<String>> delivered = {};

  /// Uploads of [item] running now, one per receiving device.
  List<Upload> uploadsOf(ItemId item) => [
    for (final u in uploads.values)
      if (u.item == item) u,
  ];

  final _notices = StreamController<Notice>.broadcast();
  Stream<Notice> get notices => _notices.stream;

  StreamSubscription<BackendEvent>? _subscription;
  final _known = <ItemId, FileState?>{};
  bool _disposed = false;
  bool _reloading = false;
  bool _reloadAgain = false;

  List<Member> get others => circle?.others ?? const [];

  /// Devices (ids) files sent from the timeline go to; empty = every
  /// device. Kept while the app runs.
  List<String> get sendTo => _sendTo;
  List<String> _sendTo = const [];
  set sendTo(List<String> devices) {
    final ids = devices.toSet();
    // Every other device chosen is the same as "all": stay on the default.
    final all = others.every((m) => ids.contains(m.device.id));
    _sendTo = all ? const [] : List.unmodifiable(ids);
    _notify();
  }

  /// [sendTo] without devices that have left meanwhile; if none of the
  /// chosen ones is left, every device.
  List<String> get sendToNow => [
    for (final id in _sendTo)
      if (others.any((m) => m.device.id == id)) id,
  ];

  DeviceInfo? deviceOf(String id) => circle?.member(id)?.device;

  bool isSelf(String deviceId) => self?.id == deviceId;

  Future<void> init(NodeConfig config) async {
    _config = config;
    try {
      await backend.start(config);
    } catch (e) {
      startError = e is BackendException ? e.message : e.toString();
      startErrorCode = e is BackendException ? e.code : null;
      _notify();
      rethrow;
    }
    // Subscribe before the first read so nothing that happens in between is
    // missed; reads are idempotent, so a duplicate refresh is harmless.
    _subscription = backend.events().listen(_onEvent);
    self = await backend.device();
    circle = await backend.circle();
    settings = await backend.settings();
    connectionPrefs = _readPrefs();
    for (final u in await backend.uploads()) {
      uploads[u.uploadId] = u;
    }
    // Requests that arrived before this UI existed (events do not replay).
    for (final request in await backend.pendingPairingRequests()) {
      if (!pairingRequests.any((r) => r.requestId == request.requestId)) {
        pairingRequests.add(request);
        _emit(PairingNotice(request));
      }
    }
    await _reloadTimeline(announce: false);
    // Questions the core asked before this UI existed.
    _confirmWaitingRelays();
    ready = true;
    if (!_ready.isCompleted) _ready.complete();
    _notify();
    unawaited(sweepOutbox());
    unawaited(refreshStorage());
    _relayTimer ??= Timer.periodic(
      relayCheckInterval,
      (_) => unawaited(_checkRelay()),
    );
  }

  /// How often [relayDown] is re-checked.
  static const relayCheckInterval = Duration(seconds: 5);

  /// How long the relay must stay out of reach before [relayDown] is set.
  static const relayDownAfter = Duration(seconds: 30);

  /// The relay the settings select has been out of reach for
  /// [relayDownAfter], so only devices on the same network can be reached.
  /// The main screen says so until it is reachable again. Never set under
  /// "local network only".
  bool relayDown = false;
  Timer? _relayTimer;
  int _relayMisses = 0;

  Future<void> _checkRelay() async {
    final s = settings;
    var connected = true;
    if (s != null && s.relayPolicy != RelayPolicy.offline) {
      try {
        connected = await backend.relayConnected();
      } catch (_) {
        return; // the node is restarting
      }
    }
    _relayMisses = connected ? 0 : _relayMisses + 1;
    final down =
        _relayMisses * relayCheckInterval.inMilliseconds >=
        relayDownAfter.inMilliseconds;
    if (down != relayDown) {
      relayDown = down;
      _notify();
    }
  }

  /// Deletes outbox copies left behind (see [Outbox]); does nothing while a
  /// send is still being prepared.
  Future<int> sweepOutbox({DateTime? now}) async {
    final box = outbox;
    if (box == null || _sendsInFlight > 0) return 0;
    return box.sweep(now: now);
  }

  @override
  void dispose() {
    _disposed = true;
    _relayTimer?.cancel();
    _subscription?.cancel();
    _notices.close();
    super.dispose();
  }

  void _notify() {
    if (!_disposed) notifyListeners();
  }

  void _emit(Notice notice) {
    if (!_notices.isClosed) _notices.add(notice);
  }

  // ----------------------------------------------------------------- events

  void _onEvent(BackendEvent event) {
    switch (event) {
      case TimelineChanged():
        unawaited(_reloadTimeline(announce: true));
      case TransferProgress():
        _applyProgress(event);
      case PeerStateChanged():
        _applyPeerState(event);
      case SendPreparing():
        if (event.finished) {
          preparing.remove(event.sendId);
        } else {
          preparing[event.sendId] = event;
        }
        _notify();
      case UploadProgress(:final upload, :final state):
        if (state == UploadState.sending) {
          uploads[upload.uploadId] = upload;
        } else {
          uploads.remove(upload.uploadId);
        }
        if (state == UploadState.done) {
          delivered.putIfAbsent(upload.item, () => {}).add(upload.peer);
        }
        _notify();
      case CircleChanged():
        unawaited(_reloadCircle());
      case PairingRequested(:final request):
        if (pairingRequests.any((r) => r.requestId == request.requestId)) {
          return;
        }
        pairingRequests.add(request);
        _emit(PairingNotice(request));
        _notify();
      case RelayConfirmNeeded(:final item, :final size):
        // Automatic (the default): the app decides, the user is not asked.
        if (connection?.rule == SlowLineRule.auto) {
          _answerRelayAutomatically(item, size);
          return;
        }
        unawaited(
          _reloadTimeline(announce: true).then((_) {
            final file = _fileById(item);
            if (file != null) _emit(RelayConfirmNotice(file));
          }),
        );
      case StorageWarning():
        unawaited(refreshStorage());
      case BackendError(:final code) when code == 'removed_from_circle':
        alert = const RemovedAlert();
        unawaited(_reloadCircle());
        _notify();
      case BackendError(:final code) when code == 'not_recognized':
        alert = const NotRecognizedAlert();
        _notify();
      case BackendError(:final code, :final message)
          when code == 'member_forked':
        final prefix = RegExp(r'[0-9a-f]{10}').firstMatch(message)?.group(0);
        Member? member;
        for (final m in others) {
          if (prefix != null && m.device.id.startsWith(prefix)) member = m;
        }
        alert = ForkedAlert(member, prefix);
        _notify();
      case BackendError(:final code, :final message):
        _emit(ErrorNotice(code, message));
    }
  }

  FileItem? _fileById(ItemId id) {
    for (final item in items) {
      if (item.id == id && item is FileItem) return item;
    }
    return null;
  }

  void _applyProgress(TransferProgress event) {
    if (event.via == PeerConnection.relay && event.bytesPerSecond > 0) {
      lastRelayRate = event.bytesPerSecond;
    }
    final index = items.indexWhere((i) => i.id == event.item);
    if (index < 0) return;
    final current = items[index];
    if (current is! FileItem) return;
    final next = [...items];
    next[index] = current.copyWith(
      state: event.state,
      received: event.received,
      bytesPerSecond: event.bytesPerSecond,
      via: event.via,
    );
    items = next;
    _notify();
  }

  void _applyPeerState(PeerStateChanged event) {
    final current = circle;
    if (current == null) return;
    circle = Circle(
      id: current.id,
      leaving: current.leaving,
      members: [
        for (final m in current.members)
          if (m.device.id == event.deviceId)
            m.copyWith(
              connection: event.connection,
              lastSeen: event.connection == PeerConnection.offline
                  ? DateTime.now()
                  : m.lastSeen,
            )
          else
            m,
      ],
    );
    _notify();
  }

  Future<void> _reloadCircle() async {
    circle = await backend.circle();
    self = await backend.device();
    _notify();
  }

  /// Re-reads the newest page. Coalesces bursts of [TimelineChanged].
  Future<void> _reloadTimeline({required bool announce}) async {
    if (_reloading) {
      _reloadAgain = true;
      return;
    }
    _reloading = true;
    try {
      do {
        _reloadAgain = false;
        final want = items.length < _pageSize ? _pageSize : items.length + 8;
        final page = await backend.timeline(limit: want + 1);
        hasOlder = page.length > want;
        final fresh = page.take(want).toList().reversed.toList();
        if (announce) _announce(fresh);
        _known
          ..clear()
          ..addEntries(
            fresh.map((i) => MapEntry(i.id, i is FileItem ? i.state : null)),
          );
        items = fresh;
        _notify();
      } while (_reloadAgain);
    } finally {
      _reloading = false;
    }
  }

  void _announce(List<TimelineItem> fresh) {
    final arrivals = <TimelineItem>[];
    for (final item in fresh) {
      final seen = _known.containsKey(item.id);
      if (!seen && !isSelf(item.id.author)) {
        arrivals.add(item);
      } else if (seen &&
          item is FileItem &&
          item.state == FileState.done &&
          _known[item.id] != FileState.done) {
        _emit(DownloadedNotice(item));
        unawaited(refreshStorage(throttle: true));
      }
    }
    if (arrivals.isNotEmpty) {
      _emit(IncomingNotice(arrivals, deviceOf(arrivals.last.id.author)));
    }
  }

  // ---------------------------------------------------------------- actions

  Future<void> loadOlder() async {
    if (!hasOlder || items.isEmpty) return;
    final page = await backend.timeline(
      before: items.first.id,
      limit: _pageSize + 1,
    );
    hasOlder = page.length > _pageSize;
    final older = page.take(_pageSize).toList().reversed.toList();
    for (final item in older) {
      _known[item.id] = item is FileItem ? item.state : null;
    }
    items = [...older, ...items];
    _notify();
  }

  Future<void> sendText(String text) => backend.sendText(text);

  /// [appCopies]: the paths are copies the app made itself (phone pickers,
  /// the share sheet), which the core moves into its own storage
  /// (`send_files_moving`). Otherwise the files are referenced where they
  /// are (computers).
  ///
  /// [toChosen]: the files go to the devices picked with [sendTo] (the
  /// timeline's "Files go to"); otherwise to every device (the share sheet).
  Future<void> sendFiles(
    List<String> paths, {
    bool appCopies = false,
    bool toChosen = false,
  }) async {
    final recipients = toChosen ? sendToNow : const <String>[];
    _sendsInFlight++;
    try {
      if (appCopies) {
        await backend.sendFilesMoving(paths, recipients: recipients);
      } else {
        await backend.sendFiles(paths, recipients: recipients);
      }
    } finally {
      // A failed call sends no final `SendPreparing`; once nothing is in
      // flight, whatever is left is stale.
      if (--_sendsInFlight == 0 && preparing.isNotEmpty) {
        preparing.clear();
        _notify();
      }
    }
  }

  /// Recovery when the node cannot open its data directory (a database
  /// this build cannot read, or damage): shut down, delete the directory
  /// (identity, timeline, settings and the files kept in it) and start
  /// again as a new device. The core releases every file handle in
  /// `shutdown()`, so the directory can be deleted right away.
  Future<void> resetDataAndRestart() async {
    final config = _config;
    if (config == null || config.dataDir.isEmpty) return;
    try {
      await backend.shutdown();
    } catch (_) {
      // The node never started; nothing to close.
    }
    final dir = Directory(config.dataDir);
    if (await dir.exists()) await dir.delete(recursive: true);
    // Copies of files this device sent belong to the old identity too.
    await outbox?.clear();
    startError = null;
    startErrorCode = null;
    _notify();
    await init(config);
  }

  Future<void> download(ItemId id) => backend.download(id);

  Future<void> cancel(ItemId id) => backend.cancel(id);

  Future<void> confirmRelay(ItemId id, {required bool allow}) =>
      backend.confirmRelay(id, allow: allow);

  /// Deletes the entry for the whole circle.
  Future<void> delete(ItemId id) => backend.delete(id);

  Future<void> rename(String name) => backend.rename(name);

  Future<void> removeMember(String deviceId) => backend.removeMember(deviceId);

  Future<String> createPairingTicket() => backend.createPairingTicket();

  Future<void> join(String ticket) async {
    await backend.join(ticket);
    await _reloadCircle();
    await _reloadTimeline(announce: false);
  }

  Future<void> respondPairing(
    PairingRequest request, {
    required bool accept,
  }) async {
    pairingRequests.removeWhere((r) => r.requestId == request.requestId);
    _notify();
    await backend.respondPairing(request.requestId, accept: accept);
  }

  /// The advanced connection settings as the settings page shows them.
  ConnectionView? get connection {
    final s = settings;
    return s == null ? null : connectionOf(s, connectionPrefs);
  }

  /// Changes the advanced connection settings. Leaving "local network only"
  /// restores the earlier slow-line answer unless [rule] is given.
  Future<void> updateConnection({
    required ServerMode server,
    SlowLineRule? rule,
    String? customUrl,
  }) async {
    final current = settings;
    final view = connection;
    if (current == null || view == null) return;
    final nextRule = rule ?? view.rule;
    connectionPrefs = prefsFor(nextRule);
    _writePrefs();
    await updateSettings(
      applyConnection(
        current,
        server: server,
        rule: nextRule,
        customUrl: customUrl,
      ),
    );
    if (nextRule == SlowLineRule.auto) _confirmWaitingRelays();
  }

  /// "Restore defaults" for the advanced connection settings.
  Future<void> resetConnection() =>
      updateConnection(server: ServerMode.official, rule: SlowLineRule.auto);

  /// In automatic mode nobody is asked whether a file may use the slower
  /// line: answer for every file the core is holding for that answer.
  void _confirmWaitingRelays() {
    if (connection?.rule != SlowLineRule.auto) return;
    for (final item in items) {
      if (item is FileItem && item.state == FileState.awaitingRelayConfirm) {
        _answerRelayAutomatically(item.id, item.size);
      }
    }
  }

  /// Largest file that may use the current relay without asking, or null.
  int? get relayFileLimitBytes {
    final view = connection;
    return view == null ? null : relayFileLimit.maxBytes(view.server);
  }

  /// Files within the limit go over the relay; larger ones wait for a
  /// faster line (`confirm_relay(false)`: the core starts them by itself
  /// once the path is direct).
  void _answerRelayAutomatically(ItemId item, int size) {
    final limit = relayFileLimitBytes;
    final allow = limit == null || size <= limit;
    unawaited(
      backend.confirmRelay(item, allow: allow).catchError((Object _) {}),
    );
  }

  /// Bytes per second last seen on a relayed download; used to estimate
  /// how long a file would take before it starts. Null until seen.
  int? lastRelayRate;

  File? get _prefsFile {
    final dir = _config?.dataDir;
    if (dir == null || dir.isEmpty) return null;
    return File('$dir${Platform.pathSeparator}ui-prefs.json');
  }

  ConnectionPrefs _readPrefs() {
    final file = _prefsFile;
    if (file == null) return connectionPrefs;
    try {
      return ConnectionPrefs.fromJson(
        jsonDecode(file.readAsStringSync()) as Map<String, Object?>,
      );
    } catch (_) {
      return const ConnectionPrefs();
    }
  }

  void _writePrefs() {
    final file = _prefsFile;
    if (file == null) return;
    try {
      file.writeAsStringSync(jsonEncode(connectionPrefs.toJson()));
    } catch (_) {
      // A preference that cannot be saved only means a default later.
    }
  }

  Future<void> updateSettings(NodeSettings next) async {
    settings = next;
    // A different relay (or none) gets its own 30 seconds.
    _relayMisses = 0;
    relayDown = false;
    _notify();
    await backend.setSettings(next);
  }

  // ------------------------------------------------------------- storage

  /// Space FerryBeam takes and the device's free space; null until read
  /// (or when the backend cannot tell).
  StorageUsage? storage;

  /// The one-time "FerryBeam is using a lot of space" reminder is showing.
  bool storageReminder = false;

  DateTime? _storageReadAt;

  /// Re-reads [storage] and decides about the reminder. With [throttle],
  /// does nothing if the last read was less than a minute ago (the core
  /// walks the data directory for this).
  Future<void> refreshStorage({bool throttle = false}) async {
    final now = DateTime.now();
    if (throttle &&
        _storageReadAt != null &&
        now.difference(_storageReadAt!) < const Duration(minutes: 1)) {
      return;
    }
    _storageReadAt = now;
    try {
      storage = await backend.storageUsage();
    } catch (_) {
      storage = null;
    }
    _updateReminder();
    _notify();
  }

  /// Over 5 GiB used, or under 10 % of the device free (the core decides).
  bool get _storageCrowded {
    final usage = storage;
    return usage != null && (usage.overLimit || usage.lowSpace);
  }

  /// Shown once per time the device gets crowded: remembered in
  /// `<data dir>/ui-storage.json`, forgotten when it is no longer crowded
  /// (so it can come back after a later build-up). The core's own
  /// `storage_warning` repeats on every start, hence the app's memory.
  void _updateReminder() {
    if (storage == null) return;
    final crowded = _storageCrowded;
    final shown = _readStorageFlag();
    if (crowded && !shown) {
      storageReminder = true;
      _writeStorageFlag(true);
    } else if (!crowded) {
      storageReminder = false;
      if (shown) _writeStorageFlag(false);
    }
  }

  void dismissStorageReminder() {
    storageReminder = false;
    _notify();
  }

  bool _storageFlagInMemory = false;

  File? get _storageFile {
    final dir = _config?.dataDir;
    if (dir == null || dir.isEmpty) return null;
    return File('$dir${Platform.pathSeparator}ui-storage.json');
  }

  bool _readStorageFlag() {
    final file = _storageFile;
    if (file == null) return _storageFlagInMemory;
    try {
      final json = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
      return json['reminded'] == true;
    } catch (_) {
      return false;
    }
  }

  void _writeStorageFlag(bool reminded) {
    _storageFlagInMemory = reminded;
    final file = _storageFile;
    if (file == null) return;
    try {
      file.writeAsStringSync(jsonEncode({'reminded': reminded}));
    } catch (_) {
      // Worst case the reminder shows once more.
    }
  }

  /// The user saved [item] somewhere outside FerryBeam.
  Future<void> markExported(ItemId item) async {
    try {
      await backend.markExported([item]);
    } catch (_) {
      // Only affects "clear saved files" later.
    }
    unawaited(refreshStorage());
  }

  /// "Delete from FerryBeam": this device's copy goes, the entry stays.
  Future<CleanupReport> deleteStored(ItemId item) async {
    final report = await backend.deleteStored([item]);
    await refreshStorage();
    return report;
  }

  /// The settings page's clean-ups; [dryRun] only counts.
  Future<CleanupReport> cleanup({
    Duration? olderThan,
    bool exportedOnly = false,
    bool dryRun = false,
  }) async {
    final report = await backend.cleanup(
      olderThan: olderThan,
      exportedOnly: exportedOnly,
      dryRun: dryRun,
    );
    if (!dryRun) await refreshStorage();
    return report;
  }

  /// Files that are moving or waiting, for the foreground-service
  /// notification and the tray tooltip.
  List<FileItem> get activeTransfers => [
    for (final item in items)
      if (item is FileItem && item.isActive) item,
  ];
}
