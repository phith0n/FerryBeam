/// Pure conversions between the flutter_rust_bridge types of
/// `rust/src/api/node.rs` and the app's own models.
///
/// Kept apart from `RustBackend` so they can be unit-tested without loading
/// the native library: the generated `Fb*` classes are plain Dart values.
/// Enum-like fields arrive as the core's stable snake_case names
/// (docs/reference/core-api.md, "Data types" and "Errors").
library;

import 'dart:math';

import 'package:flutter_rust_bridge/flutter_rust_bridge_for_generated.dart'
    show PlatformInt64;

import '../src/rust/api/node.dart';
import 'models.dart';

DevicePlatform platformFromCore(String value) => DevicePlatform.parse(value);

/// The core's name of a connection kind (`ConnState::as_str`).
String connectionToCore(PeerConnection value) => value.name;

PeerConnection connectionFromCore(String value) => switch (value) {
  'direct' => PeerConnection.direct,
  'relay' => PeerConnection.relay,
  'bluetooth' => PeerConnection.bluetooth,
  _ => PeerConnection.offline,
};

/// The core's `FileState` has two waiting states the UI does not separate:
/// `waiting_peer` (no member holding the file is online) shows as
/// [FileState.queued], like a download waiting for a slot.
FileState fileStateFromCore(String value) => switch (value) {
  'local' => FileState.local,
  'remote' => FileState.remote,
  'queued' || 'waiting_peer' => FileState.queued,
  'downloading' => FileState.transferring,
  'waiting_direct' => FileState.awaitingDirect,
  'need_relay_confirm' => FileState.awaitingRelayConfirm,
  'done' => FileState.done,
  'source_unavailable' => FileState.sourceUnavailable,
  _ => FileState.failed,
};

UploadState uploadStateFromCore(String value) => switch (value) {
  'sending' => UploadState.sending,
  'done' => UploadState.done,
  _ => UploadState.aborted,
};

Upload uploadFromCore(FbUpload u) => Upload(
  uploadId: u.uploadId.toInt(),
  item: itemIdFromCore(u.item),
  peer: u.peer,
  bytesSent: u.bytesSent.toInt(),
  total: u.total.toInt(),
  via: connectionFromCore(u.path),
);

RelayPolicy relayPolicyFromCore(String value) => switch (value) {
  'offline' => RelayPolicy.offline,
  _ => RelayPolicy.standard,
};

/// The core's `SlowFiles::as_stored`: a number of bytes, `unlimited` or
/// `never`. Anything else reads as the default.
SlowFiles slowFilesFromCore(String value) => switch (value) {
  'never' => const SlowFiles.never(),
  'unlimited' => const SlowFiles.unlimited(),
  _ => switch (int.tryParse(value)) {
    final int bytes when bytes >= 0 => SlowFiles.askAbove(bytes),
    _ => SlowFiles.standard,
  },
};

String slowFilesToCore(SlowFiles value) => value.never
    ? 'never'
    : (value.limit == null ? 'unlimited' : '${value.limit}');

String relayPolicyToCore(RelayPolicy value) => switch (value) {
  RelayPolicy.standard => 'default',
  RelayPolicy.offline => 'offline',
};

String platformToCore(DevicePlatform value) => value.name;

ItemId itemIdFromCore(FbItemId id) => ItemId(id.author, id.seq.toInt());

FbItemId itemIdToCore(ItemId id) => FbItemId(author: id.author, seq: id.seq);

DeviceInfo deviceFromCore(FbDevice d) =>
    DeviceInfo(id: d.id, name: d.name, platform: platformFromCore(d.platform));

Circle circleFromCore(FbCircle c) => Circle(
  members: [
    for (final m in c.members)
      Member(
        device: DeviceInfo(
          id: m.id,
          name: m.name,
          platform: platformFromCore(m.platform),
        ),
        connection: m.isSelf
            ? PeerConnection.offline
            : connectionFromCore(m.state),
        isSelf: m.isSelf,
        relayUrl: m.relayUrl,
        rtt: m.rttMs == null ? null : Duration(milliseconds: m.rttMs!),
      ),
  ],
);

NodeSettings settingsFromCore(FbSettings s) {
  final mode = switch (s.relay) {
    'iroh_public' => RelayMode.irohPublic,
    'custom' when s.relayUrl != null => RelayMode.custom,
    _ => RelayMode.official,
  };
  return NodeSettings(
    relayPolicy: relayPolicyFromCore(s.relayPolicy),
    slowFiles: slowFilesFromCore(s.slowFiles),
    autoDownloadLimit: s.autoDownloadLimit?.toInt(),
    relayMode: mode,
    relayUrl: mode == RelayMode.custom ? s.relayUrl : null,
    serverUrl: s.serverUrl,
  );
}

FbSettings settingsToCore(NodeSettings s) => FbSettings(
  relayPolicy: relayPolicyToCore(s.relayPolicy),
  slowFiles: slowFilesToCore(s.slowFiles),
  autoDownloadLimit: s.autoDownloadLimit,
  relay: switch (s.relayMode) {
    RelayMode.official => 'official',
    RelayMode.irohPublic => 'iroh_public',
    RelayMode.custom => 'custom',
  },
  relayUrl: s.relayUrl,
  serverUrl: s.serverUrl,
);

/// How long the UI assumes a join request stays answerable (the core's
/// `pairing_response_timeout`, docs/reference/core-api.md, "Configuration").
const pairingResponseTimeout = Duration(seconds: 120);

PairingRequest pairingFromCore(FbPairingRequest r, {DateTime? now}) =>
    PairingRequest(
      requestId: r.requestId.toString(),
      device: DeviceInfo(
        id: r.device,
        name: r.name,
        platform: platformFromCore(r.platform),
      ),
      expiresAt: (now ?? DateTime.now()).add(pairingResponseTimeout),
    );

DeliveryState deliveryStateFromCore(String value) => switch (value) {
  'waiting' => DeliveryState.waiting,
  'sent' => DeliveryState.sent,
  'delivered' => DeliveryState.delivered,
  'expired' => DeliveryState.expired,
  'refused' => DeliveryState.refused,
  // Unknown states (a newer core) count as nothing to show.
  _ => DeliveryState.cancelled,
};

DevicePlatform? _platformOrNull(String? value) =>
    value == null ? null : platformFromCore(value);

FbScope scopeToCore(Scope scope) => scope.isEverything
    ? const FbScope.everything()
    : scope.isAllDevices
    ? const FbScope.all()
    : FbScope.with_(device: scope.deviceId!);

Scope scopeFromCore(FbScope scope) => switch (scope) {
  FbScope_Everything() => Scope.everything,
  FbScope_All() => Scope.allDevices,
  FbScope_With(:final device) => Scope.withDevice(device),
};

FbSendTo sendToCore(SendTo to) =>
    to.isAll ? const FbSendTo.all() : FbSendTo.devices(devices: to.devices!);

Recipient recipientFromCore(FbRecipient r) => Recipient(
  device: r.device,
  name: r.name,
  platform: _platformOrNull(r.platform),
  isSelf: r.isSelf,
);

Delivery deliveryFromCore(FbDelivery d) => Delivery(
  device: d.device,
  state: deliveryStateFromCore(d.state),
  updatedAt: DateTime.fromMillisecondsSinceEpoch(d.updatedMs.toInt()),
);

Conversation conversationFromCore(
  FbConversation c, {
  TimelineItem Function(FbItem item)? item,
}) => Conversation(
  scope: scopeFromCore(c.scope),
  name: c.name,
  platform: _platformOrNull(c.platform),
  isMember: c.isMember,
  pinned: c.pinned,
  last: c.last == null ? null : (item ?? itemFromCore)(c.last!),
);

/// [bytesPerSecond] comes from the progress events. A finished download
/// shows the path its bytes came over (`done_path`, persisted by the core).
TimelineItem itemFromCore(FbItem i, {int bytesPerSecond = 0}) {
  final id = itemIdFromCore(i.id);
  final timestamp = DateTime.fromMillisecondsSinceEpoch(i.timestampMs.toInt());
  final recipients = [for (final r in i.recipients) recipientFromCore(r)];
  final deliveries = [for (final d in i.deliveries) deliveryFromCore(d)];
  final f = i.file;
  if (f == null) {
    return TextItem(
      id: id,
      timestamp: timestamp,
      text: i.text ?? '',
      isMine: i.isMine,
      authorName: i.authorName,
      toAll: i.toAll,
      recipients: recipients,
      deliveries: deliveries,
    );
  }
  final state = fileStateFromCore(f.state);
  final path = connectionFromCore(f.path);
  return FileItem(
    id: id,
    timestamp: timestamp,
    isMine: i.isMine,
    authorName: i.authorName,
    toAll: i.toAll,
    recipients: recipients,
    deliveries: deliveries,
    name: f.name,
    size: f.size.toInt(),
    mime: f.mime,
    batchId: f.batchId,
    relPath: f.relPath,
    state: state,
    received: f.bytesDone.toInt(),
    bytesPerSecond: state == FileState.transferring ? bytesPerSecond : 0,
    via: path != PeerConnection.offline
        ? path
        : (f.donePath == null ? null : connectionFromCore(f.donePath!)),
    localPath: f.localPath,
    error: f.errorCode ?? f.error,
    internal: f.internal,
    storedAt: _time(f.storedAtMs),
    exportedAt: _time(f.exportedAtMs),
  );
}

DateTime? _time(PlatformInt64? ms) =>
    ms == null ? null : DateTime.fromMillisecondsSinceEpoch(ms.toInt());

StorageUsage storageFromCore(FbStorageUsage u) => StorageUsage(
  totalBytes: u.totalBytes.toInt(),
  receivedFiles: u.receivedFiles.toInt(),
  receivedBytes: u.receivedBytes.toInt(),
  sentFiles: u.sentFiles.toInt(),
  sentBytes: u.sentBytes.toInt(),
  exportedFiles: u.exportedFiles.toInt(),
  exportedBytes: u.exportedBytes.toInt(),
  partialBytes: u.partialBytes.toInt(),
  volumeFree: u.volumeFree?.toInt(),
  volumeTotal: u.volumeTotal?.toInt(),
  overLimit: u.overLimit,
  lowSpace: u.lowSpace,
);

/// The latest time a [DateTime] can hold.
const _maxTimeMs = 8640000000000000;

Plan planFromCore(FbPlan p) => Plan(
  expiresAt: DateTime.fromMillisecondsSinceEpoch(
    min(p.expiresAtMs.toInt(), _maxTimeMs),
  ),
  relayFileCap: p.relayFileCap?.toInt(),
);

CleanupReport cleanupFromCore(FbCleanupReport r) => CleanupReport(
  files: r.files.toInt(),
  bytes: r.bytes.toInt(),
  busy: r.busy.toInt(),
  keptForPeers: r.keptForPeers.toInt(),
);

/// Turns one bridge event into app events. `Subscribed` is handled by
/// `RustBackend` itself and maps to nothing here. A lag or being removed
/// from the circle invalidates everything, so both ask for a full re-read.
List<BackendEvent> eventsFromCore(
  FbEvent e, {
  int bytesPerSecond = 0,
}) => switch (e) {
  FbEvent_Subscribed() => const [],
  FbEvent_TimelineChanged(:final item) => [
    TimelineChanged(item: item == null ? null : itemIdFromCore(item)),
  ],
  FbEvent_CircleChanged() => const [CircleChanged()],
  FbEvent_PlanChanged() => const [PlanChanged()],
  FbEvent_StorageWarning(:final overLimit, :final lowSpace) => [
    StorageWarning(overLimit: overLimit, lowSpace: lowSpace),
  ],
  FbEvent_SendPreparing(
    :final sendId,
    :final filesDone,
    :final filesTotal,
    :final bytesDone,
    :final bytesTotal,
  ) =>
    [
      SendPreparing(
        sendId: sendId.toInt(),
        filesDone: filesDone.toInt(),
        filesTotal: filesTotal.toInt(),
        bytesDone: bytesDone.toInt(),
        bytesTotal: bytesTotal.toInt(),
      ),
    ],
  FbEvent_TransferProgress(
    :final item,
    :final state,
    :final bytesDone,
    :final total,
    :final path,
  ) =>
    [
      TransferProgress(
        item: itemIdFromCore(item),
        received: bytesDone.toInt(),
        total: total.toInt(),
        bytesPerSecond: bytesPerSecond,
        via: connectionFromCore(path),
        state: fileStateFromCore(state),
      ),
    ],
  FbEvent_PeerState(:final device, :final state) => [
    PeerStateChanged(deviceId: device, connection: connectionFromCore(state)),
  ],
  FbEvent_Paired(:final device, :final name) => [
    Paired(deviceId: device, name: name),
  ],
  FbEvent_TicketSpent(:final qr) => [
    TicketSpent(qr ? TicketKind.qr : TicketKind.text),
  ],
  FbEvent_PairingRequest(:final request) => [
    PairingRequested(pairingFromCore(request)),
  ],
  FbEvent_RelayConfirmNeeded(:final item, :final size, :final path) => [
    RelayConfirmNeeded(
      item: itemIdFromCore(item),
      size: size.toInt(),
      via: connectionFromCore(path),
    ),
  ],
  FbEvent_UploadProgress(
    :final uploadId,
    :final item,
    :final peer,
    :final state,
    :final bytesSent,
    :final total,
    :final path,
  ) =>
    [
      UploadProgress(
        Upload(
          uploadId: uploadId.toInt(),
          item: itemIdFromCore(item),
          peer: peer,
          bytesSent: bytesSent.toInt(),
          total: total.toInt(),
          via: connectionFromCore(path),
        ),
        uploadStateFromCore(state),
      ),
    ],
  FbEvent_Error(:final code, :final message, :final item, :final device) => [
    BackendError(
      code: code,
      message: message,
      item: item == null ? null : itemIdFromCore(item),
      device: device,
    ),
    if (code == 'removed_from_circle') ...const [
      CircleChanged(),
      TimelineChanged(),
    ],
  ],
  FbEvent_Lagged() => const [CircleChanged(), TimelineChanged(), PlanChanged()],
};

BackendException exceptionFromCore(FbError e) =>
    BackendException(e.code, e.message);
