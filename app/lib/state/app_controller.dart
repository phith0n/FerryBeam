import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../backend/backend.dart';
import '../backend/connection_choice.dart';
import '../backend/relay_limits.dart';
import '../platform/ble_bridge.dart';
import 'outbox.dart';

/// Something the shell should tell the user about, once.
@immutable
sealed class Notice {
  const Notice();
}

/// New messages arrived from other devices, all in one conversation.
class IncomingNotice extends Notice {
  const IncomingNotice(this.items, this.from, {required this.scope});

  final List<TimelineItem> items;

  /// The device that sent the last of them, while it is a member.
  final DeviceInfo? from;

  /// The conversation they belong to on this device's main screen (see
  /// [AppController.conversationOf]).
  final Scope scope;

  /// The sending device's name, also for a device that has left.
  String get senderName => from?.name ?? items.last.authorName;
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
  AppController(this.backend, {String? outboxDir, this.ble})
    : outbox = outboxDir == null ? null : Outbox(outboxDir);

  final FerryBeamBackend backend;
  final Outbox? outbox;

  /// The platform's Bluetooth side (docs/ble-design.md 5); null where the
  /// app does not use Bluetooth (demo backend, tests).
  final BleBridge? ble;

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

  /// The newest page of every message this device holds, oldest first:
  /// what notices, the foreground service and the test hooks look at. The
  /// screen shows [openItems].
  List<TimelineItem> items = const [];
  bool hasOlder = false;

  /// The conversation list (the core's order: newest message first).
  List<Conversation> conversations = const [];

  /// The conversation chosen on the main screen when it is a list (at
  /// least two other devices); null while the list itself shows (phones).
  /// With fewer devices the main screen is one conversation,
  /// [Scope.everything], whatever this says.
  Scope? openScope;

  /// The messages of [shownScope], oldest first.
  List<TimelineItem> openItems = const [];
  bool openHasOlder = false;

  /// Messages that arrived in a conversation while it was not open, by
  /// conversation. Kept while the app runs.
  final Map<Scope, int> unread = {};

  final List<PairingRequest> pairingRequests = [];

  /// Files this device is serving to others, by upload id. Keeps the Android
  /// foreground service up while another device downloads from this one.
  final Map<int, Upload> uploads = {};

  /// Uploads of [item] running now, one per receiving device.
  List<Upload> uploadsOf(ItemId item) => [
    for (final u in uploads.values)
      if (u.item == item) u,
  ];

  final _notices = StreamController<Notice>.broadcast();
  Stream<Notice> get notices => _notices.stream;

  StreamSubscription<BackendEvent>? _subscription;

  /// Every message seen since the app started, with its file state: a
  /// message not in here is new.
  final _seen = <ItemId, FileState?>{};
  bool _disposed = false;

  List<Member> get others => circle?.others ?? const [];

  /// The main screen is a conversation list: two or more other devices.
  bool get listMode => others.length >= 2;

  /// The conversation on screen: [openScope] in list mode, otherwise the
  /// one conversation with everything.
  Scope? get shownScope => listMode ? openScope : Scope.everything;

  /// Which conversation [item] belongs to on the main screen: with one or
  /// no other device everything is one conversation; otherwise "All
  /// devices", or the conversation with the device that sent it (or that
  /// it was sent to).
  Scope conversationOf(TimelineItem item) {
    if (!listMode) return Scope.everything;
    if (item.toAll) return Scope.allDevices;
    if (!item.isMine) return Scope.withDevice(item.id.author);
    final to = item.otherRecipients;
    return to.isEmpty ? Scope.allDevices : Scope.withDevice(to.first.device);
  }

  /// Who a message written in the conversation [scope] goes to; null when
  /// nothing can be sent there (no other device, or a device that has
  /// left).
  SendTo? targetFor(Scope scope) {
    if (scope.isAllDevices) return others.isEmpty ? null : SendTo.all;
    if (scope.isEverything) {
      if (others.isEmpty) return null;
      return others.length == 1
          ? SendTo.devices([others.single.device.id])
          : SendTo.all;
    }
    final id = scope.deviceId!;
    return circle?.member(id) == null ? null : SendTo.devices([id]);
  }

  /// The name of the device [id], also after it has left (from the
  /// conversations and messages that still carry it).
  String? nameOf(String id) {
    final member = deviceOf(id);
    if (member != null) return member.name;
    for (final c in conversations) {
      if (c.scope.deviceId == id && c.name.isNotEmpty) return c.name;
    }
    for (final item in [...openItems, ...items]) {
      if (item.id.author == id && item.authorName.isNotEmpty) {
        return item.authorName;
      }
      for (final r in item.recipients) {
        if (r.device == id && r.name.isNotEmpty) return r.name;
      }
    }
    return null;
  }

  /// Where something handed over without a conversation (a share, a drop
  /// on the window) went last time; the list of targets starts on it.
  Scope? lastTarget;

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
    lastTarget = _readLastTarget();
    listWidth = _readListWidth();
    _wasList = listMode;
    await _reloadAll(announce: false);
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
    if (_bluetoothOn) unawaited(_checkBluetooth(ask: others.isNotEmpty));
  }

  // -------------------------------------------------------------- bluetooth

  bool _bluetoothOn = false;
  bool _bluetoothChecking = false;
  bool _bluetoothAgain = false;
  bool _bluetoothAskAgain = false;

  /// Bluetooth is handed to the core (permitted and attached): devices
  /// nearby can pair and talk without any network.
  bool get bluetoothAttached => ble?.attached ?? false;

  /// Starts using Bluetooth. `main` calls it once, after its own start-up
  /// permission questions, so two system dialogs never compete.
  ///
  /// Where no permission is needed (or it was granted before) the native
  /// side is attached right away and the core decides when to switch it on.
  /// The permission dialog shows once, the first time the add-device page
  /// opens ([addDeviceOpened]) or the circle has another device; after a
  /// refusal it is not shown again.
  Future<void> enableBluetooth() async {
    _bluetoothOn = true;
    await _checkBluetooth(ask: others.isNotEmpty);
  }

  /// The add-device page opened.
  void addDeviceOpened() => unawaited(_checkBluetooth(ask: true));

  Future<void> _checkBluetooth({required bool ask}) async {
    final bridge = ble;
    if (bridge == null ||
        !_bluetoothOn ||
        bridge.attached ||
        bridge.unsupported) {
      return;
    }
    if (_bluetoothChecking) {
      _bluetoothAgain = true;
      _bluetoothAskAgain |= ask;
      return;
    }
    _bluetoothChecking = true;
    try {
      var permission = await bridge.permission();
      if (permission == BlePermission.needed && ask && !_bluetoothAsked()) {
        _markBluetoothAsked();
        permission = await bridge.requestPermission();
      }
      if (permission == BlePermission.granted && ready && !_disposed) {
        bridge.attach();
        // Pages that warn "no way to reach the other device" look again.
        notifyListeners();
      }
    } finally {
      _bluetoothChecking = false;
    }
    if (_bluetoothAgain) {
      final askAgain = _bluetoothAskAgain;
      _bluetoothAgain = false;
      _bluetoothAskAgain = false;
      await _checkBluetooth(ask: askAgain);
    }
  }

  bool _bluetoothAskedInMemory = false;

  /// The permission dialog was shown once: `<data dir>/ui-ble.json`.
  File? get _bluetoothFile {
    final dir = _config?.dataDir;
    if (dir == null || dir.isEmpty) return null;
    return File('$dir${Platform.pathSeparator}ui-ble.json');
  }

  bool _bluetoothAsked() {
    if (_bluetoothAskedInMemory) return true;
    final file = _bluetoothFile;
    if (file == null) return false;
    try {
      final json = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
      return json['asked'] == true;
    } catch (_) {
      return false;
    }
  }

  void _markBluetoothAsked() {
    _bluetoothAskedInMemory = true;
    final file = _bluetoothFile;
    if (file == null) return;
    try {
      file.writeAsStringSync(jsonEncode({'asked': true}));
    } catch (_) {
      // Asked again after the next start at worst.
    }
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
    ble?.detach();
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
      case TimelineChanged(:final item):
        _markDirty(item);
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
      case RelayConfirmNeeded(:final item, :final size, :final via):
        // Automatic (the default): the app decides, the user is not asked.
        if (connection?.effectiveRule == SlowLineRule.auto) {
          _answerRelayAutomatically(item, size, via);
          return;
        }
        unawaited(
          backend.item(item).then((fresh) {
            if (fresh is FileItem) _emit(RelayConfirmNotice(fresh));
          }, onError: (Object _) {}),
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
      case BackendError(:final code, :final message, :final device)
          when code == 'member_forked':
        // The core names the device; older messages only carry the first
        // ten hex characters.
        final prefix =
            device ?? RegExp(r'[0-9a-f]{10}').firstMatch(message)?.group(0);
        Member? member;
        for (final m in others) {
          if (prefix != null && m.device.id.startsWith(prefix)) member = m;
        }
        alert = ForkedAlert(
          member,
          prefix?.substring(0, prefix.length < 10 ? prefix.length : 10),
        );
        _notify();
      case BackendError(:final code, :final message):
        _emit(ErrorNotice(code, message));
    }
  }

  void _applyProgress(TransferProgress event) {
    if (event.via.isSlow && event.bytesPerSecond > 0) {
      lastSlowRate[event.via] = event.bytesPerSecond;
    }
    List<TimelineItem> apply(List<TimelineItem> list) {
      final index = list.indexWhere((i) => i.id == event.item);
      if (index < 0) return list;
      final current = list[index];
      if (current is! FileItem) return list;
      return [...list]
        ..[index] = current.copyWith(
          state: event.state,
          received: event.received,
          bytesPerSecond: event.bytesPerSecond,
          via: event.via,
        );
    }

    final nextItems = apply(items);
    final nextOpen = apply(openItems);
    if (identical(nextItems, items) && identical(nextOpen, openItems)) return;
    items = nextItems;
    openItems = nextOpen;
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
    if (others.isNotEmpty) unawaited(_checkBluetooth(ask: true));
    // A device added or removed can turn the main screen from one
    // conversation into a list, or back.
    if (listMode != _wasList) {
      _wasList = listMode;
      _markDirty(null);
    } else {
      unawaited(_reloadConversations());
    }
  }

  bool _wasList = false;

  // --------------------------------------------------------- timeline state

  final _dirty = <ItemId>{};
  bool _dirtyAll = false;
  bool _draining = false;

  /// Something changed: one message ([id]) or, with null, anything.
  /// Changes are applied one batch at a time, so a burst of events costs
  /// one pass.
  void _markDirty(ItemId? id) {
    if (id == null) {
      _dirtyAll = true;
    } else {
      _dirty.add(id);
    }
    unawaited(_drain());
  }

  Future<void> _drain() async {
    if (_draining) return;
    _draining = true;
    try {
      while (_dirtyAll || _dirty.isNotEmpty) {
        final arrivals = <TimelineItem>[];
        if (_dirtyAll) {
          _dirtyAll = false;
          _dirty.clear();
          await _reloadAll(announce: true, arrivals: arrivals);
        } else {
          final ids = [..._dirty];
          _dirty.clear();
          for (final id in ids) {
            await _refreshItem(id, arrivals);
          }
        }
        await _reloadConversations();
        _announce(arrivals);
        _notify();
      }
    } on BackendException {
      // The node is restarting; the next event reads again.
    } finally {
      _draining = false;
    }
  }

  /// Re-reads everything: the newest page, the open conversation and the
  /// list. New messages from other devices go to [arrivals].
  Future<void> _reloadAll({
    required bool announce,
    List<TimelineItem>? arrivals,
  }) async {
    final want = items.length < _pageSize ? _pageSize : items.length + 8;
    final page = await backend.timeline(Scope.everything, limit: want + 1);
    hasOlder = page.length > want;
    final fresh = page.take(want).toList().reversed.toList();
    for (final item in fresh) {
      _note(item, announce ? arrivals : null);
    }
    items = fresh;
    await _reloadOpen();
    if (!announce) await _reloadConversations();
    _notify();
  }

  /// Reads the newest page of the conversation on screen.
  Future<void> _reloadOpen() async {
    final scope = shownScope;
    if (scope == null) {
      openItems = const [];
      openHasOlder = false;
      return;
    }
    final want = openItems.length < _pageSize
        ? _pageSize
        : openItems.length + 8;
    final page = await backend.timeline(scope, limit: want + 1);
    if (scope != shownScope) return; // another one was opened meanwhile
    openHasOlder = page.length > want;
    final fresh = page.take(want).toList().reversed.toList();
    for (final item in fresh) {
      _note(item, null);
    }
    openItems = fresh;
  }

  Future<void> _reloadConversations() async {
    try {
      conversations = await backend.conversations();
    } on BackendException {
      return;
    }
    _notify();
  }

  /// Re-reads one message and puts it where it belongs (or takes it out:
  /// deleted here or elsewhere).
  Future<void> _refreshItem(ItemId id, List<TimelineItem> arrivals) async {
    final fresh = await backend.item(id);
    if (fresh != null) _note(fresh, arrivals);
    items = _merged(items, id, fresh, Scope.everything, hasOlder);
    final scope = shownScope;
    if (scope != null) {
      openItems = _merged(openItems, id, fresh, scope, openHasOlder);
    }
  }

  /// [list] with [id] replaced by [fresh]; inserted in timeline order when
  /// it is new to [scope] (unless it is older than a page that has more
  /// before it: it shows once scrolled to), or taken out.
  static List<TimelineItem> _merged(
    List<TimelineItem> list,
    ItemId id,
    TimelineItem? fresh,
    Scope scope,
    bool more,
  ) {
    final index = list.indexWhere((i) => i.id == id);
    if (fresh == null || !scope.includes(fresh)) {
      return index < 0 ? list : ([...list]..removeAt(index));
    }
    if (index >= 0) return [...list]..[index] = fresh;
    if (more &&
        list.isNotEmpty &&
        ItemId.byTimeline(fresh.id, list.first.id) < 0) {
      return list;
    }
    var at = list.length;
    while (at > 0 && ItemId.byTimeline(list[at - 1].id, fresh.id) > 0) {
      at--;
    }
    return [...list]..insert(at, fresh);
  }

  /// Remembers [item]. With [arrivals]: a message from another device not
  /// seen before is an arrival; a file that just finished is announced as
  /// downloaded.
  void _note(TimelineItem item, List<TimelineItem>? arrivals) {
    final known = _seen.containsKey(item.id);
    final state = item is FileItem ? item.state : null;
    final before = _seen[item.id];
    _seen[item.id] = state;
    if (arrivals == null) return;
    if (!known) {
      if (!item.isMine && !isSelf(item.id.author)) arrivals.add(item);
    } else if (item is FileItem &&
        state == FileState.done &&
        before != FileState.done) {
      _emit(DownloadedNotice(item));
      unawaited(refreshStorage(throttle: true));
    }
  }

  /// One notice per conversation; a conversation that is not open counts
  /// them as unread.
  void _announce(List<TimelineItem> arrivals) {
    if (arrivals.isEmpty) return;
    final byScope = <Scope, List<TimelineItem>>{};
    for (final item in arrivals) {
      byScope.putIfAbsent(conversationOf(item), () => []).add(item);
    }
    for (final MapEntry(key: scope, value: list) in byScope.entries) {
      list.sort((a, b) => ItemId.byTimeline(a.id, b.id));
      if (listMode && scope != openScope) {
        unread[scope] = (unread[scope] ?? 0) + list.length;
      }
      _emit(IncomingNotice(list, deviceOf(list.last.id.author), scope: scope));
    }
  }

  /// Opens a conversation of the list. With fewer than two other devices
  /// the main screen is already the one conversation; this only clears
  /// what was unread.
  Future<void> openConversation(Scope scope) async {
    if (listMode && openScope != scope) {
      openScope = scope;
      openItems = const [];
      openHasOlder = false;
    }
    unread.remove(scope);
    _notify();
    try {
      await _reloadOpen();
    } on BackendException {
      return;
    }
    _notify();
  }

  /// Back to the list (phones).
  void closeConversation() {
    if (openScope == null) return;
    openScope = null;
    openItems = const [];
    openHasOlder = false;
    _notify();
  }

  // ---------------------------------------------------------------- actions

  /// The page before the oldest message of the conversation on screen.
  Future<void> loadOlder() async {
    final scope = shownScope;
    if (scope == null || !openHasOlder || openItems.isEmpty) return;
    final page = await backend.timeline(
      scope,
      before: openItems.first.id,
      limit: _pageSize + 1,
    );
    if (scope != shownScope) return;
    openHasOlder = page.length > _pageSize;
    final older = page.take(_pageSize).toList().reversed.toList();
    for (final item in older) {
      _note(item, null);
    }
    openItems = [...older, ...openItems];
    _notify();
  }

  /// Sends [text] to [to]. [from]: the conversation it was written in.
  Future<ItemId> sendText(String text, SendTo to, {Scope? from}) {
    _rememberTarget(to, from);
    return backend.sendText(text, to);
  }

  /// [appCopies]: the paths are copies the app made itself (phone pickers,
  /// the share sheet), which the core moves into its own storage
  /// (`send_files_moving`). Otherwise the files are referenced where they
  /// are (computers).
  Future<List<ItemId>> sendFiles(
    List<String> paths,
    SendTo to, {
    bool appCopies = false,
    Scope? from,
  }) async {
    _rememberTarget(to, from);
    _sendsInFlight++;
    try {
      return appCopies
          ? await backend.sendFilesMoving(paths, to)
          : await backend.sendFiles(paths, to);
    } finally {
      // A failed call sends no final `SendPreparing`; once nothing is in
      // flight, whatever is left is stale.
      if (--_sendsInFlight == 0 && preparing.isNotEmpty) {
        preparing.clear();
        _notify();
      }
    }
  }

  /// Every send counts as "the last one used" for the list of targets.
  void _rememberTarget(SendTo to, Scope? from) {
    final devices = to.devices;
    final Scope? target = from != null && !from.isEverything
        ? from
        : devices == null
        ? Scope.allDevices
        : devices.length == 1
        ? Scope.withDevice(devices.single)
        : null;
    if (target == null || target == lastTarget) return;
    lastTarget = target;
    _writeLastTarget(target);
  }

  /// Recovery when the node cannot open its data directory (a database
  /// this build cannot read, or damage): shut down, delete the directory
  /// (identity, timeline, settings and the files kept in it) and start
  /// again as a new device. The core releases every file handle in
  /// `shutdown()`, so the directory can be deleted right away.
  Future<void> resetDataAndRestart() async {
    final config = _config;
    if (config == null || config.dataDir.isEmpty) return;
    ble?.detach();
    // A new identity: the permission question belongs to the old one's
    // directory, which goes too.
    _bluetoothAskedInMemory = false;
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

  /// Answers "send over the slow line [via]?" for a file. If the file is
  /// not held on that line any more (the connection changed while the
  /// question was on screen) the answer is dropped: the core has asked
  /// again by then, and the entry shows the new question.
  Future<void> confirmRelay(
    ItemId id, {
    required bool allow,
    required PeerConnection via,
  }) async {
    try {
      await backend.confirmRelay(id, allow: allow, via: via);
    } on BackendException catch (e) {
      if (e.code != 'invalid_state') rethrow;
    }
  }

  /// Deletes the message on this device only.
  Future<void> delete(ItemId id) => backend.delete(id);

  /// Deletes the message here and on every other device it was between.
  Future<void> deleteEverywhere(ItemId id) => backend.deleteEverywhere(id);

  Future<void> rename(String name) => backend.rename(name);

  Future<void> removeMember(String deviceId) => backend.removeMember(deviceId);

  Future<String> createPairingTicket() => backend.createPairingTicket();

  Future<void> join(String ticket) async {
    await backend.join(ticket);
    await _reloadCircle();
    await _reloadAll(announce: false);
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
    if (connection?.effectiveRule != SlowLineRule.auto) return;
    for (final item in items) {
      if (item is FileItem && item.state == FileState.awaitingRelayConfirm) {
        _answerRelayAutomatically(
          item.id,
          item.size,
          item.via ?? PeerConnection.relay,
        );
      }
    }
  }

  /// Largest file that starts over the slow line [via] by itself in
  /// automatic mode, or null for no limit (see [slowFileLimit]).
  int? slowFileLimitBytes(PeerConnection via) {
    final view = connection;
    return view == null ? null : slowFileLimit(via, view.server);
  }

  /// Files within the limit go over the slow line; larger ones wait for a
  /// faster line (`confirm_relay(false)`: the core starts them by itself
  /// once the path is direct). Over Bluetooth the waiting file offers
  /// "send now (slower)"; over the relay it does not.
  void _answerRelayAutomatically(ItemId item, int size, PeerConnection via) {
    final limit = slowFileLimitBytes(via);
    final allow = limit == null || size <= limit;
    unawaited(
      backend
          .confirmRelay(item, allow: allow, via: via)
          .catchError((Object _) {}),
    );
  }

  /// Bytes per second last seen on a download over each slow line; used to
  /// estimate how long a file would take before it starts.
  final Map<PeerConnection, int> lastSlowRate = {};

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

  /// Width the user gave the conversation list on a wide window by
  /// dragging its edge; null = the usual width. Kept in
  /// `<data dir>/ui-list-width.json`.
  double? listWidth;

  File? get _listWidthFile {
    final dir = _config?.dataDir;
    if (dir == null || dir.isEmpty) return null;
    return File('$dir${Platform.pathSeparator}ui-list-width.json');
  }

  double? _readListWidth() {
    final file = _listWidthFile;
    if (file == null) return listWidth;
    try {
      final json = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
      final w = json['width'];
      return w is num && w.isFinite && w > 0 ? w.toDouble() : null;
    } catch (_) {
      return null;
    }
  }

  /// Keeps the list's width (null = back to the usual one).
  void setListWidth(double? width) {
    if (width == listWidth) return;
    listWidth = width;
    _notify();
    final file = _listWidthFile;
    if (file == null) return;
    try {
      if (width == null) {
        if (file.existsSync()) file.deleteSync();
      } else {
        file.writeAsStringSync(jsonEncode({'width': width}));
      }
    } catch (_) {
      // Only the usual width next time.
    }
  }

  File? get _lastTargetFile {
    final dir = _config?.dataDir;
    if (dir == null || dir.isEmpty) return null;
    return File('$dir${Platform.pathSeparator}ui-last-target.json');
  }

  Scope? _readLastTarget() {
    final file = _lastTargetFile;
    if (file == null) return lastTarget;
    try {
      final json = jsonDecode(file.readAsStringSync()) as Map<String, Object?>;
      final key = json['target'];
      return key is String ? Scope.parse(key) : null;
    } catch (_) {
      return null;
    }
  }

  void _writeLastTarget(Scope target) {
    final file = _lastTargetFile;
    if (file == null) return;
    try {
      file.writeAsStringSync(jsonEncode({'target': target.key}));
    } catch (_) {
      // Only the starting choice next time.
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
