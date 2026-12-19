import 'models.dart';

export 'models.dart';

/// The one seam between the UI and the core library.
///
/// Each member corresponds to one entry of the `Node` facade in
/// docs/design.md section 8. Two implementations exist: `FakeBackend`
/// (in-memory, for UI work and widget tests) and, from phase two,
/// `RustBackend` (flutter_rust_bridge over `ferrybeam-core`).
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

  /// `node.circle()`: members and each member's connection state.
  Future<Circle> circle();

  /// `node.create_pairing_ticket()`: a `ferrybeam:pair:<base64url>` string,
  /// valid for ten minutes and for one use.
  Future<String> createPairingTicket();

  /// `node.join(ticket)`: leave the current single-device circle and join
  /// the ticket issuer's. Completes when the issuer has accepted.
  Future<void> join(String ticket);

  /// `node.pending_pairing_requests()`: join requests still waiting for an
  /// answer, for a UI that appears after the [PairingRequested] event.
  Future<List<PairingRequest>> pendingPairingRequests();

  /// `node.respond_pairing(request_id, accept)`.
  Future<void> respondPairing(String requestId, {required bool accept});

  /// `node.remove_member(id)`.
  Future<void> removeMember(String deviceId);

  /// `node.rename(name)`: rename this device.
  Future<void> rename(String name);

  /// `node.send_text(text)`.
  Future<void> sendText(String text);

  /// `node.send_files(paths)`: the files are referenced, not copied.
  Future<void> sendFiles(List<String> paths);

  /// `node.timeline(before, limit)`: newest first, strictly older than
  /// [before] when given.
  Future<List<TimelineItem>> timeline({ItemId? before, int limit = 50});

  /// `node.uploads()`: files this device is serving right now.
  Future<List<Upload>> uploads();

  /// `node.download(item)`: start or resume.
  Future<void> download(ItemId item);

  /// `node.cancel(item)`: stop a download; the partial file is kept.
  Future<void> cancel(ItemId item);

  /// `node.confirm_relay(item, allow)`: answer a [RelayConfirmNeeded].
  /// `allow: false` means wait for a direct path.
  Future<void> confirmRelay(ItemId item, {required bool allow});

  /// `node.delete(item)`: tombstone the entry for the whole circle.
  Future<void> delete(ItemId item);

  // Received files live in FerryBeam's own storage ---------------------------

  /// Directory holding every finished received file (the native side only
  /// previews or exports paths below it). Null before [start].
  String? get filesRoot;

  /// Records that the user saved [item] somewhere outside FerryBeam (photo
  /// library, Files, Save As, dragged out), so "clear saved files" can
  /// find it.
  Future<void> markSaved(ItemId item);

  /// Deletes this device's copy of a received file. The entry stays on the
  /// timeline (on every device) and can be downloaded again while another
  /// device still has the file.
  Future<void> removeLocalFile(ItemId item);

  /// Space taken by received files.
  Future<StorageUsage> storageUsage();

  /// Deletes this device's copies of received files: those received more
  /// than [olderThan] ago, and/or only those already saved elsewhere.
  /// Returns the bytes freed. Transfers in progress are not touched.
  Future<int> purgeFiles({Duration? olderThan, bool onlySaved = false});

  /// Files at least this large ask before they travel over a relay under
  /// the `default` policy (the core's `Tuning::relay_confirm_threshold`).
  int get relayConfirmThreshold;

  /// `node.settings()`.
  Future<NodeSettings> settings();

  /// `node.set_settings(..)`.
  Future<void> setSettings(NodeSettings settings);

  /// `node.set_push_token(token)`; `null` unregisters.
  Future<void> setPushToken(String? token);

  /// `node.handle_push(payload)`: called when a push wakes the app. The
  /// payload is the FCM data map (`t`, `from`, `p`).
  Future<void> handlePush(Map<String, String> payload);

  /// `node.events()`.
  Stream<BackendEvent> events();

  /// `node.shutdown()`.
  Future<void> shutdown();
}
