import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/foundation.dart';

import '../backend/backend.dart';
import '../backend/connection_choice.dart';
import '../backend/relay_limits.dart';
import '../platform/app_log.dart';
import '../platform/ble_bridge.dart';
import 'outbox.dart';
import 'ui_prefs.dart';
import 'update_controller.dart';

export 'ui_prefs.dart';
export 'update_controller.dart';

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

class PairingNotice extends Notice {
  const PairingNotice(this.request);

  final PairingRequest request;
}

/// This device and the device [name] were just paired (on both of them,
/// whichever used the other's code): "Added ...".
class PairedNotice extends Notice {
  const PairedNotice(this.name);

  final String name;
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
  /// Android), or of pictures pasted into the send box (computers,
  /// `pasteDirectory`); see [Outbox]. Null where there is none.
  ///
  /// [updates]: the update check (see [UpdateController]); null where the
  /// app does not look for updates (demo backend, tests that do not ask
  /// for it). It is started once the node runs.
  AppController(this.backend, {String? outboxDir, this.ble, this.updates})
    : outbox = outboxDir == null ? null : Outbox(outboxDir) {
    final updates = this.updates;
    if (updates != null) {
      updates.bindPrefs(_uiPrefs, setUiPrefs);
      updates.addListener(_notify);
    }
  }

  final FerryBeamBackend backend;
  final Outbox? outbox;

  /// The platform's Bluetooth side (docs/architecture/bluetooth.md, "Bridge
  /// and Dart"); null where the
  /// app does not use Bluetooth (demo backend, tests).
  final BleBridge? ble;

  /// Looks for a newer FerryBeam (banner, About, Advanced settings).
  final UpdateController? updates;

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

  /// What the connection settings need on top of the core's settings (see
  /// `backend/connection_choice.dart`), kept in `<data dir>/ui-prefs.json`.
  ConnectionPrefs connectionPrefs = const ConnectionPrefs();

  /// How the app behaves on this device (Enter to send, notifications,
  /// theme, language), kept in `<data dir>/ui-prefs.json` too. Read before
  /// the first frame ([loadPrefs]), so the app starts in the right theme and
  /// language.
  UiPrefs get uiPrefs => _uiPrefs.value;
  final _uiPrefs = ValueNotifier<UiPrefs>(const UiPrefs());

  /// [uiPrefs], for the widget that owns the theme and the language: it
  /// rebuilds only when these change, not on every other update.
  ValueListenable<UiPrefs> get uiPrefsListenable => _uiPrefs;

  /// Changes the preferences of [uiPrefs] and keeps them.
  void setUiPrefs(UiPrefs next) {
    if (next == _uiPrefs.value) return;
    _uiPrefs.value = next;
    _writePrefs();
    _notify();
  }

  /// The data directory the preferences were read from before [init].
  String? _prefsDir;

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

  /// The conversation list, in the core's order. Every list of whom to talk
  /// with or send to shows it in this order.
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

  /// A code the add-device page shows was used up or voided: it makes a
  /// new one of that kind.
  final _ticketSpent = StreamController<TicketKind>.broadcast();
  Stream<TicketKind> get ticketSpent => _ticketSpent.stream;

  StreamSubscription<BackendEvent>? _subscription;

  /// Every message seen since the app started, with its file state: a
  /// message not in here is new.
  final _seen = <ItemId, FileState?>{};
  bool _disposed = false;

  List<Member> get others => circle?.others ?? const [];

  /// The main screen is a conversation list: two or more other devices,
  /// or one other device while devices that are no longer members still
  /// have messages here. Their messages then stay in their own (greyed,
  /// read-only) conversations instead of mixing into the one with the
  /// device that is left.
  bool get listMode =>
      others.length >= 2 || (others.length == 1 && hasLeftConversations);

  /// A device that is no longer a member still has messages here.
  bool get hasLeftConversations {
    final members = {for (final m in others) m.device.id};
    return conversations.any(
      (c) =>
          c.scope.deviceId != null &&
          !members.contains(c.scope.deviceId) &&
          c.last != null,
    );
  }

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
      AppLog.warn('node did not start: ${startErrorCode ?? e.runtimeType}');
      _notify();
      rethrow;
    }
    // Subscribe before the first read so nothing that happens in between is
    // missed; reads are idempotent, so a duplicate refresh is harmless.
    _subscription = backend.events().listen(_onEvent);
    self = await backend.device();
    circle = await backend.circle();
    settings = await backend.settings();
    _plan = await backend.plan();
    loadPrefs(config.dataDir);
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
    // The list or the one conversation depends on the conversations too.
    await _reloadConversations();
    _wasList = listMode;
    await _reloadAll(announce: false);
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
    // Never in the way: a failed check says nothing.
    unawaited(updates?.start());
  }

  // ------------------------------------------------- system permission dialogs

  Future<void> _dialogs = Future.value();

  /// Shows one system permission dialog at a time: Android cancels a
  /// permission request made while another one is on screen. [show] starts
  /// once every dialog asked for before it has been answered; its result
  /// (or error) is returned. The Bluetooth and the notification questions
  /// both go through here.
  Future<T> systemDialog<T>(Future<T> Function() show) {
    final result = _dialogs.then((_) => show());
    _dialogs = result.then<void>((_) {}, onError: (Object _) {});
    return result;
  }

  // -------------------------------------------------------------- bluetooth

  bool _bluetoothOn = false;
  bool _bluetoothChecking = false;
  bool _bluetoothAgain = false;
  bool _bluetoothAskPending = false;
  bool _bluetoothAskAgainPending = false;

  /// Bluetooth is handed to the core (permitted and attached): devices
  /// nearby can pair and talk without any network.
  bool get bluetoothAttached => ble?.attached ?? false;

  /// Starts using Bluetooth. `main` calls it once the node runs. The
  /// permission dialog goes through [systemDialog], so it never competes
  /// with the notification question.
  ///
  /// Where no permission is needed (or it was granted before) the native
  /// side is attached right away and the core decides when to switch it on.
  /// The permission dialog shows once, the first time the add-device page
  /// opens ([addDeviceOpened]) or the circle has another device; after a
  /// refusal it is not shown again by itself, except when the add-device
  /// page opens without any network, where Bluetooth is the only way.
  Future<void> enableBluetooth() async {
    _bluetoothOn = true;
    await _checkBluetooth(ask: others.isNotEmpty);
  }

  /// The add-device page opened. [offline]: this device has no network, so
  /// Bluetooth is the only way to the other device and the permission is
  /// asked for even if it was asked for before (the system shows nothing
  /// where the user chose not to be asked again).
  void addDeviceOpened({bool offline = false}) =>
      unawaited(_checkBluetooth(ask: true, askAgain: offline));

  /// [askAgain]: ask even if the dialog was shown before.
  Future<void> _checkBluetooth({
    required bool ask,
    bool askAgain = false,
  }) async {
    final bridge = ble;
    if (bridge == null ||
        !_bluetoothOn ||
        bridge.attached ||
        bridge.unsupported) {
      return;
    }
    if (_bluetoothChecking) {
      _bluetoothAgain = true;
      _bluetoothAskPending |= ask;
      _bluetoothAskAgainPending |= askAgain;
      return;
    }
    _bluetoothChecking = true;
    try {
      var permission = await bridge.permission();
      final ungranted =
          permission == BlePermission.needed ||
          permission == BlePermission.denied;
      if ((permission == BlePermission.needed && ask && !_bluetoothAsked()) ||
          (ungranted && askAgain)) {
        _markBluetoothAsked();
        permission = await systemDialog(bridge.requestPermission);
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
      final ask = _bluetoothAskPending;
      final askAgain = _bluetoothAskAgainPending;
      _bluetoothAgain = false;
      _bluetoothAskPending = false;
      _bluetoothAskAgainPending = false;
      await _checkBluetooth(ask: ask, askAgain: askAgain);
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
    updates?.removeListener(_notify);
    updates?.dispose();
    // _uiPrefs is not disposed: the app widget may still be listening to it
    // while it is taken down, and it holds nothing.
    _notices.close();
    _ticketSpent.close();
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
      case PlanChanged():
        unawaited(_reloadPlan());
      case PairingRequested(:final request):
        if (pairingRequests.any((r) => r.requestId == request.requestId)) {
          return;
        }
        pairingRequests.add(request);
        _emit(PairingNotice(request));
        _notify();
      case Paired(:final name):
        _emit(PairedNotice(name));
        unawaited(_reloadCircle());
      case TicketSpent(:final kind):
        if (!_ticketSpent.isClosed) _ticketSpent.add(kind);
      case RelayConfirmNeeded():
        // Nothing pops up: the file's entry shows the question and the
        // "send now (slower)" button (its state is `awaitingRelayConfirm`).
        break;
      case StorageWarning():
        unawaited(refreshStorage());
      case BackendError(:final code) when code == 'removed_from_circle':
        alert = const RemovedAlert();
        unawaited(_reloadCircle());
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
    // Read before anything is shown: the lists take their rows from the
    // conversations. (A device added or removed can also turn the main
    // screen from one conversation into a list, or back.)
    await _reloadConversations();
    _notify();
    if (others.isNotEmpty) unawaited(_checkBluetooth(ask: true));
  }

  /// The main screen switches between one conversation and the list
  /// (devices added or removed, or the last message of a device that left
  /// deleted): everything is read again for the new layout.
  bool _listModeChanged() {
    if (listMode == _wasList) return false;
    _wasList = listMode;
    _markDirty(null);
    return true;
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
    if (ready) _listModeChanged();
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

  /// Every way content leaves this device goes through [sendText] and
  /// [sendFiles] (the send box, "+", paste, drops, shares, test hooks), so
  /// this one check covers them all: while the update check says this
  /// version must be updated ([UpdateController.sendingBlocked]), sending
  /// fails with `update_required` and nothing reaches the core. Receiving,
  /// downloads and everything else go on.
  void _refuseWhileUpdateRequired() {
    if (updates?.sendingBlocked ?? false) {
      throw const BackendException(
        'update_required',
        'this version of FerryBeam must be updated before it can send',
      );
    }
  }

  /// Sends [text] to [to]. [from]: the conversation it was written in.
  Future<ItemId> sendText(String text, SendTo to, {Scope? from}) async {
    _refuseWhileUpdateRequired();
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
    _refuseWhileUpdateRequired();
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

  /// "Reset this device" in the settings: this device leaves the user's
  /// other devices, then starts over as a new one ([resetDataAndRestart]).
  /// Leaving is best effort: the core tells the connected devices at once
  /// (waiting at most two seconds) and the others through their mailboxes.
  /// If it fails (no network), the reset goes on all the same; the other
  /// devices can still remove this one from their lists.
  Future<void> resetDevice() async {
    final config = _config;
    if (config == null) return;
    AppLog.info('resetting this device: leaving the other devices');
    // Without a data directory (the fake backend of demos and tests) there
    // is nothing to delete and no restart: it only leaves.
    final restart = config.dataDir.isNotEmpty;
    if (restart) {
      // The start screen while leaving takes its (up to two) seconds.
      ready = false;
      _notify();
    }
    try {
      await backend.leaveCircle().timeout(const Duration(seconds: 10));
    } catch (e) {
      AppLog.warn('leaving before the reset failed: $e');
    }
    if (restart) await resetDataAndRestart();
  }

  /// Recovery when the node cannot open its data directory (a database
  /// this build cannot read, or damage), and the second half of
  /// [resetDevice]: shut down, delete the directory (identity, timeline,
  /// settings and the files kept in it) and start again as a new device.
  /// The core releases every file handle in `shutdown()`, so the directory
  /// can be deleted right away.
  Future<void> resetDataAndRestart() async {
    final config = _config;
    if (config == null || config.dataDir.isEmpty) return;
    AppLog.info('clearing the data directory; starting as a new device');
    _forgetSession();
    ble?.detach();
    // A new identity: the permission question belongs to the old one's
    // directory, which goes too.
    _bluetoothAskedInMemory = false;
    try {
      await backend.shutdown();
    } catch (_) {
      // The node never started; nothing to close.
    }
    // The identity goes first and on its own: whatever else cannot be
    // deleted right now (the log file this process still writes to), the
    // device starts over with a new identity. Then everything else, entry
    // by entry, so one file that is in use does not keep the rest. (The
    // core also makes a new identity when it finds the database gone.)
    final dir = Directory(config.dataDir);
    final key = File('${config.dataDir}${Platform.pathSeparator}identity.key');
    if (await key.exists()) await key.delete();
    if (await dir.exists()) {
      await for (final entry in dir.list(followLinks: false)) {
        try {
          await entry.delete(recursive: true);
        } on FileSystemException catch (_) {
          // In use; it does not belong to the new identity's state.
        }
      }
      try {
        await dir.delete();
      } on FileSystemException catch (_) {
        // Something in it could not go; the node starts in it all the same.
      }
    }
    // Copies of files this device sent belong to the old identity too.
    await outbox?.clear();
    startError = null;
    startErrorCode = null;
    _notify();
    await init(config);
  }

  /// Drops everything read from the old identity's node, so nothing of it
  /// shows (or is acted on) once [init] starts the new one. The UI shows
  /// the start spinner meanwhile ([ready] is false). The preferences go
  /// too: their file is in the data directory, and [loadPrefs] keeps what
  /// it has when it finds no file.
  void _forgetSession() {
    ready = false;
    _subscription?.cancel();
    _subscription = null;
    alert = null;
    self = null;
    circle = null;
    settings = null;
    items = const [];
    hasOlder = false;
    conversations = const [];
    openScope = null;
    openItems = const [];
    openHasOlder = false;
    unread.clear();
    pairingRequests.clear();
    uploads.clear();
    preparing.clear();
    _seen.clear();
    _dirty.clear();
    _dirtyAll = false;
    lastTarget = null;
    storage = null;
    storageReminder = false;
    relayDown = false;
    _relayMisses = 0;
    connectionPrefs = const ConnectionPrefs();
    _uiPrefs.value = const UiPrefs();
    _notify();
  }

  Future<void> download(ItemId id) => backend.download(id);

  Future<void> cancel(ItemId id) => backend.cancel(id);

  /// Answers "send over the slow line?" for a file: asked once per file,
  /// a yes holds for every slow line.
  Future<void> confirmRelay(ItemId id, {required bool allow}) =>
      backend.confirmRelay(id, allow: allow);

  /// Deletes the message on this device only.
  Future<void> delete(ItemId id) => backend.delete(id);

  /// Pins the conversation [scope] to the top of the list on this device,
  /// or unpins it.
  Future<void> setPinned(Scope scope, {required bool pinned}) async {
    await backend.setPinned(scope, pinned: pinned);
    await _reloadConversations();
  }

  /// Deletes, on this device only, every message of the conversation
  /// [scope] (the files kept for them too), and closes it if it is open.
  /// Offered for a device that has left: once its conversation is empty it
  /// leaves the list, and with one other device the main screen is one
  /// conversation again. Returns how many messages were deleted.
  Future<int> deleteConversation(Scope scope) async {
    final done = <ItemId>{};
    while (true) {
      final page = await backend.timeline(scope, limit: 200);
      final left = [
        for (final item in page)
          if (!done.contains(item.id)) item,
      ];
      // Nothing left, or only what would not go (a message being
      // transferred): stop rather than try again forever.
      if (left.isEmpty) break;
      for (final item in left) {
        done.add(item.id);
        await backend.delete(item.id);
      }
    }
    AppLog.info('deleted a conversation (${done.length} messages)');
    if (openScope == scope) closeConversation();
    return done.length;
  }

  /// Deletes the message here and on every other device it was between.
  Future<void> deleteEverywhere(ItemId id) => backend.deleteEverywhere(id);

  Future<void> rename(String name) => backend.rename(name);

  Future<void> removeMember(String deviceId) => backend.removeMember(deviceId);

  Future<String> createPairingTicket(TicketKind kind) =>
      backend.createPairingTicket(kind);

  /// The add-device page closed: the codes it showed stop working.
  Future<void> voidPairingTickets() => backend.voidPairingTickets();

  Future<void>? _pairing;

  /// The pairing started with [pair] that has not ended yet. It goes on
  /// when the "Add device" page closes; the page shows it again (and its
  /// outcome) when it is opened before the pairing ends, instead of
  /// letting a second one start and fail as "busy".
  Future<void>? get pairingInProgress => _pairing;

  /// Pairs with the device whose code was scanned or pasted. Which of the
  /// two moves to the other's devices is the core's business. While one
  /// pairing runs, asking again returns that one.
  Future<void> pair(String ticket) {
    final running = _pairing;
    if (running != null) return running;
    final pairing = _pair(ticket);
    _pairing = pairing;
    pairing.whenComplete(() {
      if (identical(_pairing, pairing)) _pairing = null;
    }).ignore();
    return pairing;
  }

  Future<void> _pair(String ticket) async {
    await backend.pair(ticket);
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

  /// Changes the advanced connection settings; what is not given stays.
  Future<void> updateConnection({
    required ServerMode server,
    SlowFiles? slowFiles,
    String? customUrl,
  }) async {
    final current = settings;
    final view = connection;
    if (current == null || view == null) return;
    final next = slowFiles ?? view.slowFiles;
    if (!next.never) {
      connectionPrefs = ConnectionPrefs(askAbove: next);
      _writePrefs();
    }
    await updateSettings(
      applyConnection(
        current,
        server: server,
        slowFiles: next,
        customUrl: customUrl,
      ),
    );
  }

  /// The advanced settings are as they come: FerryBeam's own connection
  /// server, the default mailbox server and, where there are updates,
  /// "Check for updates automatically" on. (The slow-connection rule is on
  /// the main settings page and does not count.)
  bool get advancedIsDefault =>
      serversAreDefault &&
      (!(updates?.supported ?? false) || uiPrefs.autoUpdateCheck);

  /// The connection server and the mailbox server are the defaults.
  bool get serversAreDefault {
    final view = connection;
    return view == null ||
        (view.server == ServerMode.official && settings?.serverUrl == null);
  }

  /// "Restore defaults" on the advanced settings page: the connection
  /// server and the mailbox server, in one change (one restart of the
  /// network endpoint, only if one of them changes), and the automatic
  /// update check back on. The slow-connection rule stays.
  Future<void> resetAdvanced() async {
    if (!uiPrefs.autoUpdateCheck) {
      setUiPrefs(uiPrefs.copyWith(autoUpdateCheck: true));
    }
    final current = settings;
    final view = connection;
    if (current == null || view == null || serversAreDefault) return;
    await updateSettings(
      applyConnection(
        current,
        server: ServerMode.official,
        slowFiles: view.slowFiles,
      ).copyWith(clearServerUrl: true),
    );
  }

  Plan? _plan;

  /// The plan that covers this device now; null without one and once it has
  /// ended.
  Plan? get plan {
    final p = _plan;
    return p != null && p.expiresAt.isAfter(DateTime.now()) ? p : null;
  }

  Future<void> _reloadPlan() async {
    try {
      _plan = await backend.plan();
    } catch (_) {
      return; // the node is shutting down
    }
    _notify();
  }

  /// Applies an activation code (see [FerryBeamBackend.redeemCode]).
  Future<void> redeemCode(String code) async {
    _plan = await backend.redeemCode(code);
    _notify();
  }

  /// Largest file that may use the relay in use at all, or null for no cap
  /// (a shared relay has one, see `backend/relay_limits.dart`).
  int? get relayCapBytes {
    final view = connection;
    return view == null
        ? null
        : relayFileLimit.maxBytes(view.server, plan: plan);
  }

  /// Bytes per second last seen on a download over each slow line; used to
  /// estimate how long a file would take before it starts.
  final Map<PeerConnection, int> lastSlowRate = {};

  /// Reads [connectionPrefs] and [uiPrefs] from `ui-prefs.json` in
  /// [dataDir]. `main` calls it before the first frame; [init] again. A
  /// missing or malformed file means defaults; without a data directory
  /// (the demo backend, tests) the current values stay.
  void loadPrefs(String dataDir) {
    _prefsDir = dataDir;
    final json = readPrefsJson(dataDir);
    if (json == null) return;
    connectionPrefs = ConnectionPrefs.fromJson(json);
    _uiPrefs.value = UiPrefs.fromJson(json);
  }

  /// Both kinds of preferences go into the one file.
  void _writePrefs() {
    final file = prefsFileIn(_config?.dataDir ?? _prefsDir);
    if (file == null) return;
    try {
      file.writeAsStringSync(
        jsonEncode({...connectionPrefs.toJson(), ...uiPrefs.toJson()}),
      );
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
    // The plan belongs to the server in use.
    await _reloadPlan();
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
    } catch (e) {
      // Only affects "clear saved files" later.
      AppLog.warn(
        'saved copy not recorded: '
        '${e is BackendException ? e.code : e.runtimeType}',
      );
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
