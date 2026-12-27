import 'dart:typed_data';

import 'models.dart';

export 'models.dart';

/// The one seam between the UI and the core library.
///
/// Each member corresponds to one entry of the `Node` facade
/// (docs/reference/core-api.md). Two implementations exist: `FakeBackend`
/// (in-memory, for UI work and widget tests) and `RustBackend`
/// (flutter_rust_bridge over `ferrybeam-core`).
///
/// Contract every implementation must keep:
///
/// * No call blocks on the network. With no internet, no server and no relay
///   the calls still return and the node degrades to LAN only.
/// * [events] is a broadcast stream: several listeners, no replay. State is
///   always re-readable through [circle], [timeline] and [settings], so a
///   listener that attaches late (or a UI that is recreated while the node
///   keeps running in a foreground service) loses nothing.
/// * Failures the user can act on are thrown as [BackendException]; failures
///   of background work arrive as [BackendError] events.
abstract interface class FerryBeamBackend {
  /// `Node::start(config)`. Idempotent: starting an already running node
  /// returns without doing anything, because on Android the node may have
  /// been started by a push before the UI existed.
  Future<void> start(NodeConfig config);

  /// `node.device()`: this device.
  Future<DeviceInfo> device();

  /// `node.relay_connected()`: connected to the relay the settings select
  /// right now (always false under "local network only").
  Future<bool> relayConnected();

  /// `node.circle()`: members and each member's connection state.
  Future<Circle> circle();

  /// `node.create_pairing_ticket(kind)`: a `ferrybeam:pair:<base64url>`
  /// string for one use. The QR code and the text code are different
  /// tickets (see [TicketKind]).
  Future<String> createPairingTicket(TicketKind kind);

  /// `node.void_pairing_tickets()`: the tickets that were not used stop
  /// working (the page that showed them was closed).
  Future<void> voidPairingTickets();

  /// `node.pair(ticket)`: pair with the device whose code was scanned or
  /// pasted. Which of the two moves to the other's devices is worked out
  /// by the core; a [Paired] event follows on both.
  Future<void> pair(String ticket);

  /// `node.pending_pairing_requests()`: join requests still waiting for an
  /// answer, for a UI that appears after the [PairingRequested] event.
  Future<List<PairingRequest>> pendingPairingRequests();

  /// `node.respond_pairing(request_id, accept)`.
  Future<void> respondPairing(String requestId, {required bool accept});

  /// `node.remove_member(id)`.
  Future<void> removeMember(String deviceId);

  /// `node.leave_circle()`: this device leaves the user's other devices
  /// (they are told; it keeps its own data). Nothing happens when it is
  /// alone.
  Future<void> leaveCircle();

  /// `node.rename(name)`: rename this device.
  Future<void> rename(String name);

  /// `node.send_text(text, to)`: a message for the devices [to] names
  /// (docs/architecture/messaging.md, "Sending"). Throws `no_recipients` when there is no other
  /// device to send to, `not_member` for a device that is not one of the
  /// user's devices.
  Future<ItemId> sendText(String text, SendTo to);

  /// `node.send_files(paths, to)`: one message per file, all for [to]. The
  /// files are referenced where they are, not copied (computers).
  Future<List<ItemId>> sendFiles(List<String> paths, SendTo to);

  /// `node.timeline(scope, before, limit)`: newest first, strictly older
  /// than [before] when given.
  Future<List<TimelineItem>> timeline(
    Scope scope, {
    ItemId? before,
    int limit = 50,
  });

  /// `node.item(id)`: one message, or null when this device does not hold
  /// it (any more).
  Future<TimelineItem?> item(ItemId id);

  /// `node.conversations()`: "All devices" (when there are messages to all
  /// devices or at least two other devices) and every other device that is
  /// a member or has messages here, in the order to show them.
  Future<List<Conversation>> conversations();

  /// `node.set_pinned(scope, pinned)`: pins a conversation to the top of
  /// [conversations] on this device, or unpins it.
  Future<void> setPinned(Scope scope, {required bool pinned});

  /// `node.uploads()`: files this device is serving right now.
  Future<List<Upload>> uploads();

  /// `node.download(item)`: start or resume.
  Future<void> download(ItemId item);

  /// `node.cancel(item)`: stop a download; the partial file is kept.
  Future<void> cancel(ItemId item);

  /// `node.confirm_relay(item, allow)`: answer a [RelayConfirmNeeded]. It
  /// is asked once per file: a yes holds for every slow line (relay or
  /// Bluetooth). `allow: false` means wait for a direct path.
  Future<void> confirmRelay(ItemId item, {required bool allow});

  /// `node.delete(item)`: removes the message from this device only
  /// (docs/architecture/messaging.md, "Deleting"). The other devices keep
  /// theirs.
  Future<void> delete(ItemId item);

  /// `node.delete_everywhere(item)`: removes it here and asks every other
  /// device the message was between to remove it too. `not_found` when it
  /// is not here.
  Future<void> deleteEverywhere(ItemId item);

  // Received files live in FerryBeam's own storage
  // (docs/architecture/file-transfer.md) ------------------------------------

  /// `<data dir>/files`: every file FerryBeam keeps (received, and on
  /// phones the ones handed over to send). Previews and exports only ever
  /// reach files below it. Null before [start].
  String? get filesRoot;

  /// `node.send_files_moving(paths, to)`: moves the files into FerryBeam's
  /// storage, then sends them. Only for copies the app made itself (phone
  /// pickers, the share sheet); the originals disappear.
  Future<List<ItemId>> sendFilesMoving(List<String> paths, SendTo to);

  /// `node.mark_exported(items)`: the app saved these somewhere else
  /// (photo library, Files, Save As, dragged out).
  Future<void> markExported(List<ItemId> items);

  /// `node.delete_stored(items)`: deletes this device's copies; the entries
  /// stay (received ones go back to [FileState.remote]).
  Future<CleanupReport> deleteStored(List<ItemId> items);

  /// `node.cleanup(rule, dry_run)`: deletes copies stored more than
  /// [olderThan] ago and/or ([exportedOnly]) saved elsewhere already.
  /// With [dryRun] only counts.
  Future<CleanupReport> cleanup({
    Duration? olderThan,
    bool exportedOnly = false,
    bool dryRun = false,
  });

  /// `node.storage_usage()`.
  Future<StorageUsage> storageUsage();

  /// `node.settings()`.
  Future<NodeSettings> settings();

  /// `node.set_settings(..)`.
  Future<void> setSettings(NodeSettings settings);

  /// `node.plan()`: the plan that covers this device now, or null.
  Future<Plan?> plan();

  /// `node.redeem_code(code)`: applies an activation code to this device
  /// and the user's other devices; returns the plan they then have. Throws
  /// `invalid_code` (unknown, expired or used up), `unsupported` (no server
  /// in use) or `network`.
  Future<Plan> redeemCode(String code);

  /// `node.set_push_token(..)`: [provider] is `fcm`, `apns` or
  /// `apns-sandbox`, [topic] the app's bundle identifier (APNs only);
  /// [token] `null` unregisters.
  Future<void> setPushToken({
    required String provider,
    String? token,
    String? topic,
  });

  /// `node.envelope_open_key()`: the 32-byte secret that opens mailbox
  /// envelopes for this device. Only for the iOS notification service
  /// extension, handed straight to the keychain.
  Uint8List envelopeOpenKey();

  /// `node.check_presence()`: asks every connected device to answer now;
  /// silent ones are reported offline within seconds (the app calls it
  /// when it returns to the foreground).
  Future<void> checkPresence();

  /// `node.handle_push(payload)`: called when a push wakes the app. The
  /// payload is the FCM data map (`t`, `from`, `p`).
  Future<void> handlePush(Map<String, String> payload);

  /// The end of the persistent log (`<data dir>/logs/ferrybeam.log` and
  /// the previous file), at most [maxBytes], oldest line first. Addresses
  /// and ids are masked by the core. For "Connection diagnostics".
  Future<String> readLog({int maxBytes = 1 << 20});

  /// `node.events()`.
  Stream<BackendEvent> events();

  /// `node.shutdown()`.
  Future<void> shutdown();
}
