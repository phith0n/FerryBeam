import 'dart:async';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../backend/backend.dart';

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

class ErrorNotice extends Notice {
  const ErrorNotice(this.code, this.message);

  final String code;
  final String message;
}

/// Mirrors backend state for the widgets and turns backend events into
/// [Notice]s. It talks only to [FerryBeamBackend], so it works unchanged
/// over the fake and the real backend.
class AppController extends ChangeNotifier {
  AppController(this.backend);

  final FerryBeamBackend backend;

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
  /// the data directory is from an incompatible version or damaged).
  String? startErrorCode;

  NodeConfig? _config;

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

  final _notices = StreamController<Notice>.broadcast();
  Stream<Notice> get notices => _notices.stream;

  StreamSubscription<BackendEvent>? _subscription;
  final _known = <ItemId, FileState?>{};
  bool _disposed = false;
  bool _reloading = false;
  bool _reloadAgain = false;

  List<Member> get others => circle?.others ?? const [];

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
    ready = true;
    if (!_ready.isCompleted) _ready.complete();
    _notify();
  }

  @override
  void dispose() {
    _disposed = true;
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
      case RelayConfirmNeeded(:final item):
        unawaited(
          _reloadTimeline(announce: true).then((_) {
            final file = _fileById(item);
            if (file != null) _emit(RelayConfirmNotice(file));
          }),
        );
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

  Future<void> sendFiles(List<String> paths) async {
    _sendsInFlight++;
    try {
      await backend.sendFiles(paths);
    } finally {
      // A failed call sends no final `SendPreparing`; once nothing is in
      // flight, whatever is left is stale.
      if (--_sendsInFlight == 0 && preparing.isNotEmpty) {
        preparing.clear();
        _notify();
      }
    }
  }

  /// Recovery when the node cannot open its data directory (a database from
  /// an incompatible version, or damage): shut down, delete the directory
  /// (identity, timeline, settings; downloaded files elsewhere stay) and
  /// start again as a new device. The core releases every file handle in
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
    startError = null;
    startErrorCode = null;
    _notify();
    await init(config);
  }

  Future<void> download(ItemId id) => backend.download(id);

  Future<void> cancel(ItemId id) => backend.cancel(id);

  Future<void> confirmRelay(ItemId id, {required bool allow}) =>
      backend.confirmRelay(id, allow: allow);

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

  Future<void> updateSettings(NodeSettings next) async {
    settings = next;
    _notify();
    await backend.setSettings(next);
  }

  /// Files that are moving or waiting, for the foreground-service
  /// notification and the tray tooltip.
  List<FileItem> get activeTransfers => [
    for (final item in items)
      if (item is FileItem && item.isActive) item,
  ];
}
