/// Data types shared by every [FerryBeamBackend] implementation.
///
/// These mirror the shapes in docs/design.md (sections 3–6 and 8). They are
/// plain immutable Dart values on purpose: the UI must not see iroh, protobuf
/// or flutter_rust_bridge types, so that `FakeBackend` and `RustBackend` are
/// interchangeable.
library;

import 'package:flutter/foundation.dart';

/// `platform` in `DeviceInfo` (design.md 3.1).
enum DevicePlatform {
  windows,
  android,
  linux,
  macos,
  ios,
  cli;

  static DevicePlatform parse(String value) => DevicePlatform.values.firstWhere(
    (p) => p.name == value,
    orElse: () => DevicePlatform.cli,
  );
}

/// Connection state of a peer (design.md 6): `Offline | Relay | Direct`.
enum PeerConnection { offline, relay, direct }

/// Relay policy for the circle (design.md 6).
enum RelayPolicy {
  /// Small files go over the relay; files of 20 MB or more pause and ask.
  standard,

  /// File bytes only ever travel on a direct path.
  directOnly,

  /// No servers at all: mDNS and ticket addresses only.
  offline,
}

/// The size at which a relayed file transfer pauses for confirmation under
/// [RelayPolicy.standard] (design.md 6).
const int relayConfirmThresholdBytes = 20 * 1024 * 1024;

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
  const Circle({required this.id, required this.members, this.leaving = false});

  /// `circle_id`, 16 bytes as hex.
  final String id;
  final List<Member> members;

  /// This device was removed (or left) and is still telling the other
  /// members before it switches to a circle of its own.
  final bool leaving;

  Member get self => members.firstWhere((m) => m.isSelf);
  List<Member> get others => members.where((m) => !m.isSelf).toList();

  Member? member(String deviceId) {
    for (final m in members) {
      if (m.device.id == deviceId) return m;
    }
    return null;
  }
}

/// Identifies a timeline entry: the operation `(author, seq)` (design.md 4.1).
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

@immutable
sealed class TimelineItem {
  const TimelineItem({required this.id, required this.timestamp});

  final ItemId id;

  /// Wall-clock part of the hybrid logical clock.
  final DateTime timestamp;
}

@immutable
class TextItem extends TimelineItem {
  const TextItem({
    required super.id,
    required super.timestamp,
    required this.text,
  });

  final String text;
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
    this.recipients = const [],
  });

  /// Device ids the sender meant the file for: they download it on their
  /// own, the others when asked. Empty = every device.
  final List<String> recipients;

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
  }) => FileItem(
    id: id,
    timestamp: timestamp,
    name: name,
    size: size,
    mime: mime,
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
    recipients: recipients,
  );
}

/// Space FerryBeam takes (`StorageUsage` in docs/core-api.md 16.2).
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
    this.relayMode = RelayMode.official,
    this.relayUrl,
    this.serverUrl,
  }) : assert((relayMode == RelayMode.custom) == (relayUrl != null));

  final RelayPolicy relayPolicy;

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
      autoDownloadLimit: clearAutoDownloadLimit
          ? null
          : (autoDownloadLimit ?? this.autoDownloadLimit),
      relayMode: mode,
      relayUrl: mode == RelayMode.custom ? (relayUrl ?? this.relayUrl) : null,
      serverUrl: clearServerUrl ? null : (serverUrl ?? this.serverUrl),
    );
  }
}

/// Arguments of `Node::start` (design.md 8).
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

/// A device asking to join through a pairing ticket (design.md 3.3).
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

/// Events from `node.events()` (design.md 8).
@immutable
sealed class BackendEvent {
  const BackendEvent();
}

/// Entries were added, removed or changed state. Re-read with `timeline`.
class TimelineChanged extends BackendEvent {
  const TimelineChanged();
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
///
/// Not in the design.md event list; see docs/app.md, "Requests to the core".
class CircleChanged extends BackendEvent {
  const CircleChanged();
}

class PairingRequested extends BackendEvent {
  const PairingRequested(this.request);

  final PairingRequest request;
}

/// A file at or above the threshold is about to travel over the relay.
class RelayConfirmNeeded extends BackendEvent {
  const RelayConfirmNeeded({required this.item, required this.size});

  final ItemId item;
  final int size;
}

/// Space got tight: over 5 GiB used, or under 10 % of the device free
/// (`storage_warning`). Re-read with `storageUsage`.
class StorageWarning extends BackendEvent {
  const StorageWarning({required this.overLimit, required this.lowSpace});

  final bool overLimit;
  final bool lowSpace;
}

class BackendError extends BackendEvent {
  const BackendError({required this.code, required this.message, this.item});

  /// Machine-readable, stable across languages; the UI maps known codes to
  /// its own wording and falls back to [message].
  final String code;
  final String message;
  final ItemId? item;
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
