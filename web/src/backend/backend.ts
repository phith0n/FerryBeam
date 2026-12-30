// The one seam between the web UI and the core library.
//
// Every model type below is the JSON that the matching Rust type in
// `crates/ferrybeam-core` serializes to with serde (field for field, snake_case
// names, tagged enums as declared there), so a backend that runs the core in a
// Web Worker can hand that JSON to the UI unchanged. Each type names its Rust
// counterpart. Where the core has no serialized form yet the shape is marked
// "web shape" and is the obvious snake_case one.
//
// Numbers: serde writes `u64` as a JSON number. All of them fit a JS number
// exactly except `TimelineItem.hlc` (about 1.2e17, above 2^53); the exact
// stamp is the second half of the item id string, so the UI orders by `id`
// and never by `hlc`.

/** `DeviceId`: 64 lowercase hex characters. */
export type DeviceId = string;

/** `ItemId`: `"<author hex>:<stamp>"`. */
export type ItemId = string;

/** `Platform` (`#[serde(rename_all = "lowercase")]`). `web` is this page's own. */
export type Platform = 'windows' | 'android' | 'linux' | 'macos' | 'ios' | 'cli' | 'web';

/** `ConnState`. `relay` and `bluetooth` are slow links. */
export type ConnState = 'offline' | 'relay' | 'bluetooth' | 'direct';

/** `TicketKind`. */
export type TicketKind = 'qr' | 'text';

/** `FileState`. */
export type FileState =
  | 'local'
  | 'remote'
  | 'queued'
  | 'downloading'
  | 'waiting_direct'
  | 'need_relay_confirm'
  | 'waiting_peer'
  | 'done'
  | 'failed'
  | 'source_unavailable';

/** `DeliveryState`. */
export type DeliveryState = 'waiting' | 'sent' | 'delivered' | 'expired' | 'cancelled' | 'refused';

/** `UploadState`. */
export type UploadState = 'sending' | 'done' | 'aborted';

/** `ErrorCode` (`as_str()` names). */
export type ErrorCode =
  | 'invalid_argument'
  | 'invalid_ticket'
  | 'ticket_expired'
  | 'ticket_refused'
  | 'pairing_rejected'
  | 'pairing_timeout'
  | 'pairing_unreachable'
  | 'pairing_interrupted'
  | 'pairing_busy'
  | 'not_member'
  | 'no_recipients'
  | 'not_found'
  | 'invalid_state'
  | 'data_dir_locked'
  | 'too_large'
  | 'source_unavailable'
  | 'hash_mismatch'
  | 'insufficient_space'
  | 'key_protector'
  | 'storage'
  | 'io'
  | 'network'
  | 'protocol'
  | 'crypto'
  | 'unsupported'
  | 'invalid_code'
  | 'shutdown'
  | 'removed_from_circle'
  | 'no_source'
  | 'mailbox_full'
  | 'mailbox_forbidden';

/** `RelayPolicy`. */
export type RelayPolicy = 'default' | 'offline';

/** `SlowFiles`: a byte count (`AskAbove`), `"unlimited"` or `"never"`. */
export type SlowFiles = number | 'unlimited' | 'never';

/** `RelayChoice` (`#[serde(tag = "mode", content = "url")]`). */
export type RelayChoice = { mode: 'official' } | { mode: 'iroh_public' } | { mode: 'custom'; url: string };

/** `DeviceInfo`. */
export interface DeviceInfo {
  id: DeviceId;
  name: string;
  platform: Platform;
  relay_url: string | null;
  direct_addrs: string[];
}

/** `Member`. */
export interface Member {
  id: DeviceId;
  name: string;
  platform: Platform;
  relay_url: string | null;
  is_self: boolean;
  /** Always `offline` for this device. */
  state: ConnState;
  in_sync: boolean;
  rtt_ms: number | null;
}

/** `Circle`: this device first, then by name. */
export interface Circle {
  members: Member[];
}

/** `PairingRequestInfo` (also the fields of the `pairing_request` event). */
export interface PairingRequestInfo {
  request_id: number;
  device: DeviceId;
  name: string;
  platform: Platform;
}

/** `Recipient`. */
export interface Recipient {
  device: DeviceId;
  name: string;
  platform: Platform | null;
  is_self: boolean;
}

/** `Delivery`. */
export interface Delivery {
  device: DeviceId;
  state: DeliveryState;
  updated_ms: number;
}

/** `FileItem`, flattened into a `TimelineItem` with `kind: "file"`. */
export interface FileFields {
  /** As announced by the sender: display only, never trusted. */
  name: string;
  size: number;
  /** Guessed by the sender: never used for display decisions. */
  mime: string;
  batch_id: string | null;
  rel_path: string | null;
  state: FileState;
  bytes_done: number;
  /** A path inside the core's storage; the web UI never reads it (see `Backend.openFile`). */
  local_path: string | null;
  internal: boolean;
  stored_at_ms: number | null;
  exported_at_ms: number | null;
  /** English, for logs. */
  error: string | null;
  error_code: ErrorCode | null;
  path: ConnState;
  done_path: ConnState | null;
}

/** The fields every `TimelineItem` has. */
export interface ItemBase {
  id: ItemId;
  timestamp_ms: number;
  /** Not exact in JS (above 2^53); order by `id` instead. */
  hlc: number;
  author_name: string;
  is_mine: boolean;
  to_all: boolean;
  recipients: Recipient[];
  deliveries: Delivery[];
}

export interface TextItem extends ItemBase {
  kind: 'text';
  text: string;
}

export interface FileItem extends ItemBase, FileFields {
  kind: 'file';
}

/** `TimelineItem` (`ItemContent` is `#[serde(flatten)]`, tagged by `kind`). */
export type TimelineItem = TextItem | FileItem;

/** `SendTo` (`#[serde(tag = "kind", content = "devices")]`). */
export type SendTo = { kind: 'all' } | { kind: 'devices'; devices: DeviceId[] };

/** `Scope` (`#[serde(tag = "kind", content = "device")]`). */
export type Scope = { kind: 'everything' } | { kind: 'all' } | { kind: 'with'; device: DeviceId };

/** `Conversation`. */
export interface Conversation {
  scope: Scope;
  /** Empty for "all devices". */
  name: string;
  platform: Platform | null;
  is_member: boolean;
  /** Pinned to the top on this device; never true for a removed device. */
  pinned: boolean;
  last: TimelineItem | null;
}

/** `Upload`. */
export interface Upload {
  upload_id: number;
  item: ItemId;
  peer: DeviceId;
  bytes_sent: number;
  total: number;
  path: ConnState;
}

/** `Settings`. */
export interface Settings {
  relay_policy: RelayPolicy;
  slow_files: SlowFiles;
  auto_download_limit: number | null;
  relay: RelayChoice;
  server_url: string | null;
}

/** `Plan`: the plan ("FerryBeam Plus") that covers this device. */
export interface Plan {
  expires_at_ms: number;
  /** Largest file it allows; null: the built-in cap. */
  relay_file_cap: number | null;
}

/** `CleanupRule` (`older_than` in seconds). */
export interface CleanupRule {
  older_than: number | null;
  exported_only: boolean;
}

/** `CleanupReport`. */
export interface CleanupReport {
  files: number;
  bytes: number;
  busy: number;
  kept_for_peers: number;
}

/** `StorageUsage`. */
export interface StorageUsage {
  received_files: number;
  received_bytes: number;
  sent_files: number;
  sent_bytes: number;
  exported_files: number;
  exported_bytes: number;
  partial_bytes: number;
  total_bytes: number;
  volume_free: number | null;
  volume_total: number | null;
  over_limit: boolean;
  low_space: boolean;
}

/** `Event` (`#[serde(tag = "event", rename_all = "snake_case")]`). */
export type NodeEvent =
  | { event: 'timeline_changed'; item: ItemId | null }
  | { event: 'circle_changed' }
  | { event: 'plan_changed' }
  | {
      event: 'transfer_progress';
      item: ItemId;
      state: FileState;
      bytes_done: number;
      total: number;
      path: ConnState;
    }
  | {
      event: 'upload_progress';
      upload_id: number;
      item: ItemId;
      peer: DeviceId;
      state: UploadState;
      bytes_sent: number;
      total: number;
      path: ConnState;
    }
  | {
      event: 'send_preparing';
      send_id: number;
      files_done: number;
      files_total: number;
      bytes_done: number;
      bytes_total: number;
    }
  | { event: 'peer_state'; device: DeviceId; state: ConnState }
  | { event: 'paired'; device: DeviceId; name: string }
  | { event: 'ticket_spent'; kind: TicketKind }
  | ({ event: 'pairing_request' } & PairingRequestInfo)
  | { event: 'relay_confirm_needed'; item: ItemId; size: number; path: ConnState }
  | { event: 'error'; code: ErrorCode; message: string; item: ItemId | null; device: DeviceId | null }
  | {
      event: 'storage_warning';
      total_bytes: number;
      volume_free: number | null;
      over_limit: boolean;
      low_space: boolean;
    }
  | { event: 'lagged'; missed: number };

/** What `start` needs (web shape: `NodeConfig` minus what the backend decides itself). */
export interface StartOptions {
  /** Used only when the identity is first created. */
  device_name: string;
}

/**
 * Thrown by every `Backend` method for a failure the user can act on.
 * `code` is the core's `ErrorCode`; `message` is English, for logs.
 */
export class BackendError extends Error {
  readonly code: ErrorCode;
  constructor(code: ErrorCode, message: string) {
    super(message);
    this.name = 'BackendError';
    this.code = code;
  }
}

/**
 * Events as an async subscription: `for await (const ev of backend.events())`.
 * Every subscriber gets every event emitted after it subscribed; nothing is
 * replayed. `close()` ends the iteration.
 */
export interface EventStream extends AsyncIterable<NodeEvent> {
  close(): void;
}

/**
 * The `Node` facade as the web UI uses it (docs/reference/core-api.md),
 * minus what a browser cannot do: push, Bluetooth, export to a folder,
 * reading the log. Contract:
 *
 * - No call blocks on the network.
 * - State is always re-readable (`device`, `circle`, `timeline`, `item`,
 *   `conversations`, `uploads`, `pendingPairingRequests`, `settings`, `plan`),
 *   so a UI subscribes to `events()` first and then reads what it shows.
 * - Failures the user can act on are thrown as `BackendError`; failures of
 *   background work arrive as `error` events.
 */
export interface Backend {
  /** `Node::start`. Idempotent. `data_dir_locked`: another tab runs the device. */
  start(options: StartOptions): Promise<void>;
  /** `node.shutdown()`. */
  shutdown(): Promise<void>;

  /** `node.device()`. */
  device(): Promise<DeviceInfo>;
  /** `node.relay_connected()`. */
  relayConnected(): Promise<boolean>;
  /** `node.circle()`. */
  circle(): Promise<Circle>;
  /** `node.check_presence()`. */
  checkPresence(): Promise<void>;

  /** `node.create_pairing_ticket(kind)`: `ferrybeam:pair:<base64url>`, one use. */
  createPairingTicket(kind: TicketKind): Promise<string>;
  /** `node.void_pairing_tickets()`. */
  voidPairingTickets(): Promise<void>;
  /** `node.pair(ticket)`. */
  pair(ticket: string): Promise<void>;
  /** `node.pending_pairing_requests()`. */
  pendingPairingRequests(): Promise<PairingRequestInfo[]>;
  /** `node.respond_pairing(request_id, accept)`. */
  respondPairing(requestId: number, accept: boolean): Promise<void>;
  /** `node.remove_member(id)`. */
  removeMember(id: DeviceId): Promise<void>;
  /** `node.rename(name)`: this device. */
  rename(name: string): Promise<void>;
  /** `node.leave_circle()`: this device leaves the user's devices. */
  leaveCircle(): Promise<void>;
  /**
   * Shuts the node down and deletes everything this browser keeps for the
   * device (key, database, files). The next `start` creates a new device.
   */
  reset(): Promise<void>;

  /** `node.send_text(text, to)`. */
  sendText(text: string, to: SendTo): Promise<ItemId>;
  /**
   * `node.send_files_moving`: the files are copied into the browser's
   * storage first (like the phone apps), then sent. One item per file.
   */
  sendFiles(files: File[], to: SendTo): Promise<ItemId[]>;
  /**
   * `node.send_files` with the kept copies of files this device holds: new
   * messages (one batch) that refer to the same copies. `invalid_state` when
   * an item's file is not held here, `invalid_argument` when its kept copy is
   * missing from the storage.
   */
  forwardFiles(items: ItemId[], to: SendTo): Promise<ItemId[]>;

  /** `node.timeline(scope, before, limit)`: newest first. */
  timeline(scope: Scope, before?: ItemId | null, limit?: number): Promise<TimelineItem[]>;
  /** `node.item(id)`: null when not held here (any more). */
  item(id: ItemId): Promise<TimelineItem | null>;
  /** `node.conversations()`. */
  conversations(): Promise<Conversation[]>;
  /** `node.set_pinned(scope, pinned)`. */
  setPinned(scope: Scope, pinned: boolean): Promise<void>;
  /** `node.uploads()`. */
  uploads(): Promise<Upload[]>;

  /** `node.download(item)`. */
  download(item: ItemId): Promise<void>;
  /** `node.cancel(item)`. */
  cancel(item: ItemId): Promise<void>;
  /** `node.confirm_relay(item, allow)`. */
  confirmRelay(item: ItemId, allow: boolean): Promise<void>;
  /** `node.delete(item)`: this device only. */
  delete(item: ItemId): Promise<void>;
  /** `node.delete_everywhere(item)`. */
  deleteEverywhere(item: ItemId): Promise<void>;

  /**
   * The bytes of a file this device holds (`done`, or `local` for one sent
   * from here), for preview and saving. `name` is the core's sanitized
   * name. `invalid_state` when there are no bytes here.
   */
  openFile(item: ItemId): Promise<File>;
  /** `node.mark_exported(items)`: the user saved these (browser download). */
  markExported(items: ItemId[]): Promise<void>;
  /** `node.delete_stored(items)`. */
  deleteStored(items: ItemId[]): Promise<CleanupReport>;
  /** `node.cleanup(rule, dry_run)`. */
  cleanup(rule: CleanupRule, dryRun: boolean): Promise<CleanupReport>;
  /** `node.storage_usage()`. */
  storageUsage(): Promise<StorageUsage>;

  /** `node.settings()`. */
  settings(): Promise<Settings>;
  /** `node.set_settings(settings)`. */
  setSettings(settings: Settings): Promise<void>;

  /** `node.plan()`: null when no plan covers this device. */
  plan(): Promise<Plan | null>;
  /** `node.redeem_code(code)`: the plan it results in. `invalid_code`, `network`. */
  redeemCode(code: string): Promise<Plan>;

  /** `node.events()`: a new, independent subscription. */
  events(): EventStream;
}
