/// Data types shared by every [FerryBeamBackend] implementation.
///
/// These mirror the core's types (docs/reference/core-api.md). They are
/// plain immutable Dart values on purpose: the UI must not see iroh, protobuf
/// or flutter_rust_bridge types, so that `FakeBackend` and `RustBackend` are
/// interchangeable.
library;

import 'package:flutter/foundation.dart';

/// `platform` in `DeviceInfo`.
enum DevicePlatform {
  windows,
  android,
  linux,
  macos,
  ios,
  cli,

  /// The web version: the core in a browser tab. Online only while its page
  /// is open, always through the relay, never woken by a push.
  web;

  static DevicePlatform parse(String value) => DevicePlatform.values.firstWhere(
    (p) => p.name == value,
    orElse: () => DevicePlatform.cli,
  );
}

/// Connection state of a peer (the core's `ConnState`):
/// `Offline | Relay | Bluetooth | Direct`.
enum PeerConnection {
  offline,
  relay,
  bluetooth,
  direct;

  /// A slow line (relay or Bluetooth): the slow-line setting, the waiting
  /// states and the "this will take a while" hints apply.
  bool get isSlow => this == relay || this == bluetooth;
}

/// The core's `RelayPolicy`: whether servers are used at all.
enum RelayPolicy {
  /// Servers are used (the relay, the mailbox).
  standard,

  /// No servers at all: mDNS, ticket addresses and Bluetooth only.
  offline,
}

/// The core's `SlowFiles`: what files may do on a slow line (the relay or
/// Bluetooth). A direct connection is never limited.
@immutable
class SlowFiles {
  /// Files of up to [limit] bytes go by themselves; larger ones wait until
  /// the user says "send now (slower)" on the file.
  const SlowFiles.askAbove(int this.limit) : never = false;

  /// Every file goes without asking.
  const SlowFiles.unlimited() : limit = null, never = false;

  /// Files only ever travel on a direct connection.
  const SlowFiles.never() : limit = null, never = true;

  /// The default: ask above 10 MB (the core's `default_slow_file_limit`).
  static const standard = SlowFiles.askAbove(10 * 1024 * 1024);

  final int? limit;
  final bool never;

  bool get unlimited => !never && limit == null;

  /// A file of [size] bytes goes over a slow line without asking.
  bool within(int size) => !never && (limit == null || size <= limit!);

  @override
  bool operator ==(Object other) =>
      other is SlowFiles && other.limit == limit && other.never == never;

  @override
  int get hashCode => Object.hash(limit, never);

  @override
  String toString() =>
      never ? 'never' : (limit == null ? 'unlimited' : 'askAbove($limit)');
}

/// Files up to this size download on their own on a phone (the core's
/// default for mobile platforms).
const int mobileAutoDownloadBytes = 20 * 1024 * 1024;

@immutable
class DeviceInfo {
  const DeviceInfo({
    required this.id,
    required this.name,
    required this.platform,
  });

  /// EndpointId: 32-byte public key as 64 lowercase hex characters.
  final String id;
  final String name;
  final DevicePlatform platform;

  /// First and last four hex characters, for comparing by eye.
  String get shortId => id.length <= 12
      ? id
      : '${id.substring(0, 6)}…${id.substring(id.length - 6)}';

  DeviceInfo copyWith({String? name}) =>
      DeviceInfo(id: id, name: name ?? this.name, platform: platform);

  @override
  bool operator ==(Object other) =>
      other is DeviceInfo &&
      other.id == id &&
      other.name == name &&
      other.platform == platform;

  @override
  int get hashCode => Object.hash(id, name, platform);
}

@immutable
class Member {
  const Member({
    required this.device,
    required this.connection,
    required this.isSelf,
    this.relayUrl,
    this.lastSeen,
    this.rtt,
  });

  final DeviceInfo device;

  /// Always [PeerConnection.direct] is meaningless for `isSelf`; the UI does
  /// not show a route for this device.
  final PeerConnection connection;
  final bool isSelf;

  /// The relay this member announced in its `DeviceInfo` operation.
  final String? relayUrl;
  final DateTime? lastSeen;

  /// Round-trip time of the path in use; null while offline (and for self).
  final Duration? rtt;

  Member copyWith({
    DeviceInfo? device,
    PeerConnection? connection,
    DateTime? lastSeen,
  }) => Member(
    device: device ?? this.device,
    connection: connection ?? this.connection,
    isSelf: isSelf,
    relayUrl: relayUrl,
    lastSeen: lastSeen ?? this.lastSeen,
    rtt: rtt,
  );
}

@immutable
class Circle {
  const Circle({required this.members});

  final List<Member> members;

  Member get self => members.firstWhere((m) => m.isSelf);
  List<Member> get others => members.where((m) => !m.isSelf).toList();

  Member? member(String deviceId) {
    for (final m in members) {
      if (m.device.id == deviceId) return m;
    }
    return null;
  }
}

/// Identifies a message: `(author, stamp)` (docs/architecture/messaging.md,
/// "IDs and ordering"). [seq]
/// is the author's clock stamp when the message was written, so ordering by
/// `(seq, author)` is the timeline's order on every device.
@immutable
class ItemId implements Comparable<ItemId> {
  const ItemId(this.author, this.seq);

  final String author;
  final int seq;

  @override
  bool operator ==(Object other) =>
      other is ItemId && other.author == author && other.seq == seq;

  @override
  int get hashCode => Object.hash(author, seq);

  @override
  int compareTo(ItemId other) {
    final byAuthor = author.compareTo(other.author);
    return byAuthor != 0 ? byAuthor : seq.compareTo(other.seq);
  }

  /// The timeline's order: by stamp, then by author (oldest first).
  static int byTimeline(ItemId a, ItemId b) {
    final byStamp = a.seq.compareTo(b.seq);
    return byStamp != 0 ? byStamp : a.author.compareTo(b.author);
  }

  @override
  String toString() => '${author.substring(0, author.length.clamp(0, 8))}#$seq';
}

/// Local state of a file entry on *this* device.
enum FileState {
  /// The entry exists but its bytes are not here; user can start a download.
  remote,

  /// Download requested, waiting for a connection or a free slot.
  queued,

  /// Bytes are arriving.
  transferring,

  /// Paused: the path is a relay and the file is at or above the threshold.
  /// Answer with `confirmRelay`.
  awaitingRelayConfirm,

  /// Paused until the path becomes direct (DirectOnly policy, or the user
  /// chose "wait for direct").
  awaitingDirect,

  /// Complete and verified; [FileItem.localPath] is set.
  done,

  /// This device is the author; the bytes are the user's original file.
  local,

  /// The author's source file was changed or deleted before transfer.
  sourceUnavailable,

  /// Stopped with an error; can be retried with `download`.
  failed,
}

/// How far one message got to one of the devices it was sent to
/// (docs/architecture/messaging.md, "States"). The same for a text and a file: a file is only
/// bigger. Only moves forward: waiting -> sent -> delivered; waiting can end
/// as expired, waiting and sent as cancelled or refused.
enum DeliveryState {
  /// Not handed to anyone yet ("waiting for it to come online").
  waiting,

  /// On its way: in the device's mailbox on the server, or (a file) the
  /// device knows of it but does not have all of it yet.
  sent,

  /// The device has it (a file: whole and verified).
  delivered,

  /// Could not be handed over for 30 days; no more tries.
  expired,

  /// The device left, or the message was deleted here before it got there.
  cancelled,

  /// The device refused it (a defect, or a misbehaving device).
  refused;

  /// The device has it.
  bool get reached => this == delivered;

  /// It will not get there any more.
  bool get failed => this == expired || this == refused;
}

/// One device a message was sent to (`Recipient`).
@immutable
class Recipient {
  const Recipient({
    required this.device,
    required this.name,
    this.platform,
    this.isSelf = false,
  });

  final String device;

  /// The device's current name if it is still a member, otherwise the
  /// name it had when it was last seen.
  final String name;

  /// The same way; null when this device never saw it.
  final DevicePlatform? platform;
  final bool isSelf;

  @override
  bool operator ==(Object other) =>
      other is Recipient &&
      other.device == device &&
      other.name == name &&
      other.platform == platform &&
      other.isSelf == isSelf;

  @override
  int get hashCode => Object.hash(device, name, platform, isSelf);
}

/// The state of one message for one of its recipients, on the device that
/// sent it (`Delivery`).
@immutable
class Delivery {
  const Delivery({
    required this.device,
    required this.state,
    required this.updatedAt,
  });

  final String device;
  final DeliveryState state;
  final DateTime updatedAt;

  @override
  bool operator ==(Object other) =>
      other is Delivery &&
      other.device == device &&
      other.state == state &&
      other.updatedAt == updatedAt;

  @override
  int get hashCode => Object.hash(device, state, updatedAt);
}

/// Which messages a timeline query returns (`Scope`): everything this
/// device holds, the "All devices" conversation, or the conversation with
/// one device.
@immutable
class Scope {
  const Scope._(this.deviceId, this._allDevices);

  /// Every message this device holds.
  static const everything = Scope._(null, false);

  /// Messages sent to all devices (`to_all`).
  static const allDevices = Scope._(null, true);

  /// Messages not sent to all devices that [deviceId] sent or was sent.
  const Scope.withDevice(String this.deviceId) : _allDevices = false;

  final String? deviceId;
  final bool _allDevices;

  bool get isEverything => deviceId == null && !_allDevices;
  bool get isAllDevices => _allDevices;

  /// Whether [item] belongs to this scope, by the same rule as the core's
  /// query.
  bool includes(TimelineItem item) {
    if (isEverything) return true;
    if (isAllDevices) return item.toAll;
    final device = deviceId!;
    return !item.toAll &&
        (item.id.author == device ||
            item.recipients.any((r) => r.device == device));
  }

  /// A stable text form (notifications carry it): `everything`, `all`,
  /// `with:<device id>`.
  String get key => isEverything
      ? 'everything'
      : isAllDevices
      ? 'all'
      : 'with:$deviceId';

  static Scope? parse(String key) => switch (key) {
    'everything' => everything,
    'all' => allDevices,
    _ when key.startsWith('with:') && key.length > 5 => Scope.withDevice(
      key.substring(5),
    ),
    _ => null,
  };

  @override
  bool operator ==(Object other) =>
      other is Scope &&
      other.deviceId == deviceId &&
      other._allDevices == _allDevices;

  @override
  int get hashCode => Object.hash(deviceId, _allDevices);

  @override
  String toString() => 'Scope($key)';
}

/// Who a message goes to (`SendTo`): every other
/// device that is a member at the moment of sending, or the listed ones.
@immutable
class SendTo {
  const SendTo._(this.devices);

  static const all = SendTo._(null);

  const SendTo.devices(List<String> this.devices);

  /// Null for [all].
  final List<String>? devices;

  bool get isAll => devices == null;

  @override
  bool operator ==(Object other) =>
      other is SendTo && listEquals(other.devices, devices);

  @override
  int get hashCode => devices == null ? 0 : Object.hashAll(devices!);

  @override
  String toString() => isAll ? 'SendTo.all' : 'SendTo($devices)';
}

/// One entry of the conversation list (`Conversation`).
@immutable
class Conversation {
  const Conversation({
    required this.scope,
    this.name = '',
    this.platform,
    this.isMember = true,
    this.pinned = false,
    this.last,
  });

  /// [Scope.allDevices] or [Scope.withDevice].
  final Scope scope;

  /// The device's name; empty for "All devices" (the UI has the words).
  final String name;

  /// The device's platform (the last one seen for a device that left);
  /// null for "All devices".
  final DevicePlatform? platform;

  /// The device is one of the user's devices now (always true for "All
  /// devices"). A removed device's conversation is read-only.
  final bool isMember;

  /// Pinned to the top on this device; never true for a removed device.
  final bool pinned;

  /// The newest message, if there is one.
  final TimelineItem? last;
}

/// A message: a text or a file entry (docs/architecture/messaging.md).
@immutable
sealed class TimelineItem {
  const TimelineItem({
    required this.id,
    required this.timestamp,
    this.isMine = false,
    this.authorName = '',
    this.toAll = false,
    this.recipients = const [],
    this.deliveries = const [],
  });

  /// `(author, stamp)`: the same on every device that has the message.
  final ItemId id;

  /// Wall-clock part of the hybrid logical clock.
  final DateTime timestamp;

  /// Sent from this device.
  final bool isMine;

  /// The sending device's name (its current one while it is a member).
  final String authorName;

  /// The sender chose "All devices".
  final bool toAll;

  /// Every device it was sent to, this one included when it was.
  final List<Recipient> recipients;

  /// Only for [isMine]: how far it got to each recipient, in the order of
  /// [recipients].
  final List<Delivery> deliveries;

  /// [recipients] without this device.
  List<Recipient> get otherRecipients => [
    for (final r in recipients)
      if (!r.isSelf) r,
  ];

  /// The same message with other delivery states (or other recipients).
  TimelineItem withDeliveries(
    List<Delivery> deliveries, {
    List<Recipient>? recipients,
  });
}

@immutable
class TextItem extends TimelineItem {
  const TextItem({
    required super.id,
    required super.timestamp,
    required this.text,
    super.isMine,
    super.authorName,
    super.toAll,
    super.recipients,
    super.deliveries,
  });

  final String text;

  @override
  TextItem withDeliveries(
    List<Delivery> deliveries, {
    List<Recipient>? recipients,
  }) => TextItem(
    id: id,
    timestamp: timestamp,
    text: text,
    isMine: isMine,
    authorName: authorName,
    toAll: toAll,
    recipients: recipients ?? this.recipients,
    deliveries: deliveries,
  );
}

@immutable
class FileItem extends TimelineItem {
  const FileItem({
    required super.id,
    required super.timestamp,
    required this.name,
    required this.size,
    required this.mime,
    required this.state,
    super.isMine,
    super.authorName,
    super.toAll,
    super.recipients,
    super.deliveries,
    this.batchId,
    this.relPath,
    this.received = 0,
    this.bytesPerSecond = 0,
    this.via,
    this.localPath,
    this.error,
    this.internal = false,
    this.storedAt,
    this.exportedAt,
  });

  /// The name the sending device gave the file. It comes from another
  /// device and is shown, never used as a path: show [displayName]; files on
  /// disk carry the core's cleaned name (see `LocalFile.name`).
  final String name;
  final int size;
  final String mime;

  /// [name] without the invisible characters that change text direction
  /// (U+202A–202E, U+2066–2069, U+200E/200F), which could make
  /// "photo\u202Egpj.exe" read as "photoexe.jpg".
  String get displayName => withoutBidiControls(name);

  /// Files sent together (a folder, a multi-select) share a batch.
  final String? batchId;

  /// Path inside the batch for folder transfers.
  final String? relPath;

  final FileState state;

  /// Bytes verified on disk so far (the resume offset).
  final int received;
  final int bytesPerSecond;

  /// The path the bytes are travelling on right now, when transferring or
  /// paused.
  final PeerConnection? via;

  /// Where the finished file (or, for [FileState.local], the source) lives.
  final String? localPath;
  final String? error;

  /// [localPath] is inside FerryBeam's own storage (`<data dir>/files`):
  /// it can be previewed, saved elsewhere and cleaned up. False for a file
  /// sent from a computer (the user's original).
  final bool internal;

  /// When FerryBeam's copy appeared (download finished, or moved in).
  final DateTime? storedAt;

  /// Last time it was saved somewhere else; null if never.
  final DateTime? exportedAt;

  double get progress => size == 0 ? 1 : (received / size).clamp(0.0, 1.0);

  bool get isActive =>
      state == FileState.queued ||
      state == FileState.transferring ||
      state == FileState.awaitingRelayConfirm ||
      state == FileState.awaitingDirect;

  @override
  FileItem withDeliveries(
    List<Delivery> deliveries, {
    List<Recipient>? recipients,
  }) => copyWith(deliveries: deliveries, recipients: recipients);

  FileItem copyWith({
    FileState? state,
    int? received,
    int? bytesPerSecond,
    PeerConnection? via,
    bool clearVia = false,
    String? localPath,
    bool clearLocalPath = false,
    String? error,
    bool clearError = false,
    bool? internal,
    DateTime? storedAt,
    DateTime? exportedAt,
    List<Recipient>? recipients,
    List<Delivery>? deliveries,
  }) => FileItem(
    id: id,
    timestamp: timestamp,
    name: name,
    size: size,
    mime: mime,
    isMine: isMine,
    authorName: authorName,
    toAll: toAll,
    recipients: recipients ?? this.recipients,
    deliveries: deliveries ?? this.deliveries,
    batchId: batchId,
    relPath: relPath,
    state: state ?? this.state,
    received: received ?? this.received,
    bytesPerSecond: bytesPerSecond ?? this.bytesPerSecond,
    via: clearVia ? null : (via ?? this.via),
    localPath: clearLocalPath ? null : (localPath ?? this.localPath),
    error: clearError ? null : (error ?? this.error),
    internal: internal ?? this.internal,
    storedAt: storedAt ?? this.storedAt,
    exportedAt: exportedAt ?? this.exportedAt,
  );
}

/// Space FerryBeam takes (`StorageUsage` in docs/reference/core-api.md).
@immutable
class StorageUsage {
  const StorageUsage({
    required this.totalBytes,
    this.receivedFiles = 0,
    this.receivedBytes = 0,
    this.sentFiles = 0,
    this.sentBytes = 0,
    this.exportedFiles = 0,
    this.exportedBytes = 0,
    this.partialBytes = 0,
    this.volumeFree,
    this.volumeTotal,
    this.overLimit = false,
    this.lowSpace = false,
  });

  /// Everything FerryBeam keeps: the whole data directory.
  final int totalBytes;

  /// Finished received files kept inside FerryBeam.
  final int receivedFiles;
  final int receivedBytes;

  /// Files a phone handed to FerryBeam to send.
  final int sentFiles;
  final int sentBytes;

  /// Of the two above, the ones saved somewhere else at least once.
  final int exportedFiles;
  final int exportedBytes;

  /// Downloads in progress.
  final int partialBytes;

  /// Free and total space of the device's volume, when known.
  final int? volumeFree;
  final int? volumeTotal;

  /// Over 5 GiB.
  final bool overLimit;

  /// Less than 10 % of the volume free.
  final bool lowSpace;

  int get fileCount => receivedFiles + sentFiles;
}

/// What a clean-up deleted, or (dry run) would delete.
@immutable
class CleanupReport {
  const CleanupReport({
    required this.files,
    required this.bytes,
    this.busy = 0,
    this.keptForPeers = 0,
  });

  final int files;
  final int bytes;

  /// Skipped because they are being transferred.
  final int busy;

  /// Sent from here and not yet fetched by every other device: kept.
  final int keptForPeers;
}

/// The paid plan ("FerryBeam Plus") that covers this device. The server
/// decides who is covered.
@immutable
class Plan {
  const Plan({required this.expiresAt, this.relayFileCap});

  final DateTime expiresAt;

  /// Largest file in bytes over the official relay under the plan; `null`
  /// means the built-in cap.
  final int? relayFileCap;
}

/// Which relay servers the core uses. Whatever is chosen is used; there is
/// no fallback to another one.
enum RelayMode {
  /// FerryBeam's own relay. This is what "nothing chosen" means (the core
  /// does not store it).
  official,

  /// iroh's public relays.
  irohPublic,

  /// The relay at [NodeSettings.relayUrl].
  custom,
}

@immutable
class NodeSettings {
  const NodeSettings({
    required this.relayPolicy,
    required this.autoDownloadLimit,
    this.slowFiles = SlowFiles.standard,
    this.relayMode = RelayMode.official,
    this.relayUrl,
    this.serverUrl,
  }) : assert((relayMode == RelayMode.custom) == (relayUrl != null));

  final RelayPolicy relayPolicy;

  /// Files over a slow line (relay, Bluetooth).
  final SlowFiles slowFiles;

  /// Files up to this many bytes download on their own. `null` means no
  /// limit; `0` means never download automatically.
  final int? autoDownloadLimit;

  final RelayMode relayMode;

  /// The relay for [RelayMode.custom]; `null` for the other modes.
  final String? relayUrl;

  /// ferrybeam-server base URL. `null` means the official server.
  final String? serverUrl;

  /// Passing [relayUrl] selects [RelayMode.custom]; passing another
  /// [relayMode] drops the relay address.
  NodeSettings copyWith({
    RelayPolicy? relayPolicy,
    SlowFiles? slowFiles,
    int? autoDownloadLimit,
    bool clearAutoDownloadLimit = false,
    RelayMode? relayMode,
    String? relayUrl,
    String? serverUrl,
    bool clearServerUrl = false,
  }) {
    final mode = relayUrl != null
        ? RelayMode.custom
        : (relayMode ?? this.relayMode);
    return NodeSettings(
      relayPolicy: relayPolicy ?? this.relayPolicy,
      slowFiles: slowFiles ?? this.slowFiles,
      autoDownloadLimit: clearAutoDownloadLimit
          ? null
          : (autoDownloadLimit ?? this.autoDownloadLimit),
      relayMode: mode,
      relayUrl: mode == RelayMode.custom ? (relayUrl ?? this.relayUrl) : null,
      serverUrl: clearServerUrl ? null : (serverUrl ?? this.serverUrl),
    );
  }
}

/// Arguments of `Node::start`.
///
/// The key protector is not modelled here: it is platform code (DPAPI on
/// Windows, Keystore on Android) that `RustBackend` wires up itself.
@immutable
class NodeConfig {
  const NodeConfig({
    required this.dataDir,
    required this.deviceName,
    required this.platform,
  });

  final String dataDir;
  final String deviceName;
  final DevicePlatform platform;
}

/// Which of this device's pairing codes a ticket is. They are different
/// tickets with different lifetimes (docs/reference/core-api.md, "Pairing").
enum TicketKind {
  /// Shown as a QR code: lives a minute, replaced on screen every half
  /// minute.
  qr,

  /// Passed on as text ("Copy pairing code"): lives ten minutes.
  text,
}

/// A device asking to join through a text pairing code, when this device
/// already has other devices (docs/reference/core-api.md, "Pairing").
@immutable
class PairingRequest {
  const PairingRequest({
    required this.requestId,
    required this.device,
    required this.expiresAt,
  });

  final String requestId;
  final DeviceInfo device;
  final DateTime expiresAt;
}

/// Events from `node.events()`.
@immutable
sealed class BackendEvent {
  const BackendEvent();
}

/// Messages were added, removed or changed state (a delivery state too).
/// [item] names the one message when the core says which; null means
/// re-read everything.
class TimelineChanged extends BackendEvent {
  const TimelineChanged({this.item});

  final ItemId? item;
}

/// Byte-level progress of one file. Does not imply a [TimelineChanged].
class TransferProgress extends BackendEvent {
  const TransferProgress({
    required this.item,
    required this.received,
    required this.total,
    required this.bytesPerSecond,
    required this.via,
    this.state = FileState.transferring,
  });

  final ItemId item;
  final int received;
  final int total;
  final int bytesPerSecond;
  final PeerConnection via;

  /// The file's state after this step (a final `done` progress event, a
  /// pause for relay confirmation ...).
  final FileState state;
}

/// `send_files` is reading and hashing its files; their entries appear on
/// the timeline when it is done. One `sendId` per call.
class SendPreparing extends BackendEvent {
  const SendPreparing({
    required this.sendId,
    required this.filesDone,
    required this.filesTotal,
    required this.bytesDone,
    required this.bytesTotal,
  });

  final int sendId;
  final int filesDone;
  final int filesTotal;
  final int bytesDone;
  final int bytesTotal;

  bool get finished => filesDone >= filesTotal && bytesDone >= bytesTotal;
}

/// Phase of a file this device serves to another device.
enum UploadState { sending, done, aborted }

/// A file this device is serving to another device right now (the sender
/// side of a transfer; `node.uploads()`).
@immutable
class Upload {
  const Upload({
    required this.uploadId,
    required this.item,
    required this.peer,
    required this.bytesSent,
    required this.total,
    required this.via,
  });

  final int uploadId;
  final ItemId item;

  /// Device id of the receiver.
  final String peer;
  final int bytesSent;
  final int total;
  final PeerConnection via;
}

/// Upload progress on the sending device. `done` / `aborted` end it.
class UploadProgress extends BackendEvent {
  const UploadProgress(this.upload, this.state);

  final Upload upload;
  final UploadState state;
}

/// A peer moved between offline, relay and direct.
class PeerStateChanged extends BackendEvent {
  const PeerStateChanged({required this.deviceId, required this.connection});

  final String deviceId;
  final PeerConnection connection;
}

/// The member list or a member's name changed. Re-read with `circle`.
/// The core's `circle_changed` event.
class CircleChanged extends BackendEvent {
  const CircleChanged();
}

/// The plan changed. Re-read with `plan`.
class PlanChanged extends BackendEvent {
  const PlanChanged();
}

class PairingRequested extends BackendEvent {
  const PairingRequested(this.request);

  final PairingRequest request;
}

/// A code this device showed was used up (whatever came of it) or voided
/// after wrong guesses: the page that shows it makes a new one.
class TicketSpent extends BackendEvent {
  const TicketSpent(this.kind);

  final TicketKind kind;
}

/// A pairing this device took part in is complete: the device [name] and
/// this one are together now. Sent on both devices, whichever of them used
/// the other's code.
class Paired extends BackendEvent {
  const Paired({required this.deviceId, required this.name});

  final String deviceId;
  final String name;
}

/// A file at or above the threshold is about to travel over a slow line.
class RelayConfirmNeeded extends BackendEvent {
  const RelayConfirmNeeded({
    required this.item,
    required this.size,
    required this.via,
  });

  final ItemId item;
  final int size;

  /// The slow line in question: relay or Bluetooth.
  final PeerConnection via;
}

/// Space got tight: over 5 GiB used, or under 10 % of the device free
/// (`storage_warning`). Re-read with `storageUsage`.
class StorageWarning extends BackendEvent {
  const StorageWarning({required this.overLimit, required this.lowSpace});

  final bool overLimit;
  final bool lowSpace;
}

class BackendError extends BackendEvent {
  const BackendError({
    required this.code,
    required this.message,
    this.item,
    this.device,
  });

  /// Machine-readable, stable across languages; the UI maps known codes to
  /// its own wording and falls back to [message].
  final String code;
  final String message;
  final ItemId? item;

  /// The device it is about: the recipient in mailbox errors.
  final String? device;
}

/// Thrown by backend calls that fail for a reason the user can act on.
class BackendException implements Exception {
  const BackendException(this.code, this.message);

  final String code;
  final String message;

  @override
  String toString() => 'BackendException($code): $message';
}

final _bidiControls = RegExp('[\u200E\u200F\u202A-\u202E\u2066-\u2069]');

/// [text] without the characters that change text direction
/// (U+202A–202E, U+2066–2069, U+200E/200F).
String withoutBidiControls(String text) => text.replaceAll(_bidiControls, '');
