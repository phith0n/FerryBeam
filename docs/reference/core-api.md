# ferrybeam-core API reference

This is the reference for the public interface of the core library, `crates/ferrybeam-core`, and its entry point,
the `Node` facade. It is written for someone building a new front end (an app, a bridge, a command-line tool) on
top of the core: how to start and stop a node, how to call it from different threads, every public type and method,
the events it emits and the error codes it returns. It describes *what* each call does and guarantees; *why* the
system behaves that way — the membership rules, message delivery, file transfer rules, connectivity and the wire
protocol — is explained in the architecture documents, which this page links to instead of repeating.

Terms used throughout: a **device** is one installation, identified by its **device ID** (its public key). A person's
devices form a **circle**; who belongs to it is recorded in the **roster**, and each device in it is a **member**.
Devices join each other by **pairing** with a single-use **pairing code** (a ticket). A **timeline item** is one text
or file message; its **delivery** to each recipient is tracked separately. The **relay** forwards encrypted traffic
when no **direct connection** is possible; relay and Bluetooth are **slow links**. The **server** keeps a **mailbox**
of encrypted envelopes for devices that are offline and can **wake** them with a push.

## 1. Overview

```toml
[dependencies]
ferrybeam-core = { path = "../ferrybeam-core" }   # never enable the `test-utils` feature here
tokio = { version = "1", features = ["rt-multi-thread", "macros"] }
```

- A front end talks only to `ferrybeam_core::Node`. It never touches iroh, the network stack or SQLite.
- Every public data type implements `Clone + Debug + serde::Serialize`; the JSON shapes in [section 4](#4-data-types)
  are what `serde_json` produces and are used as-is by the command-line client (`--json`).
- One running node per data directory, enforced with a file lock. The data directory contains:

  | Path | Content |
  |---|---|
  | `identity.key` | The device secret key, wrapped by the [`KeyProtector`](#8-keyprotector) and prefixed with the magic `FBK1`. |
  | `ferrybeam.db` | SQLite database (WAL mode): roster, messages, deliveries, file states, settings. |
  | `lock` | The lock file. |
  | `files/received/` | Received files, one folder per item: `<first 16 hex of the author>-<stamp>/<sanitized name>`. Partial downloads sit next to them with the extension `PART_EXTENSION` (`fbpart`). |
  | `files/sent/` | Files handed over by `send_files_moving` (phones, the browser, pictures pasted on computers). |

  The directory can move between two starts (iOS app updates do this): files under `files/` are recorded relative to it.
  Host programs may add their own files (the app's `logs/`, the CLI's `cli-daemon.json`).
- The database has a fixed layout version. There are no migrations: a database with another layout makes `Node::start`
  fail with `storage` ("incompatible layout"). A change to the layout therefore has to add a migration first: released
  installs must keep their data.
- Building the core does not need `protoc`: wire messages are declared by hand with `prost` derive macros.

The crate also exposes lower-level modules. A front end normally needs none of them, with the exceptions noted:

| Module | Content |
|---|---|
| `ble` | The Bluetooth contract between core and platform ([5.10](#510-bluetooth-driver-hooks)). |
| `wifi_link` | The Wi-Fi link contract between core and platform ([5.10](#wi-fi-link-driver-hooks)). |
| `config`, `error`, `keystore`, `mailbox`, `types` | Re-exported at the crate root; documented here. |
| `logfile` | Log masking (`mask`), a size-capped writer (`LogFile`, 2 MiB, one previous file kept) and `read_tail`, for host programs that keep a diagnostics log in `<data_dir>/logs/`. |
| `ticket` | `PairingTicket::decode` (its `Debug` output hides the secret), `TicketKind`, `SECRET_TAIL_CHARS`. |
| `envelope` | Sealing and opening mailbox envelopes; `open_key`. Used by the iOS notification extension's reference implementation. |
| `web` | Browser builds only (`wasm32-unknown-unknown`, cfg `wasm_browser`, set by the crate's `build.rs`): what the host in a dedicated Web Worker does around a node. `mount(root)` makes an origin-private-file-system directory the core's file system and `install_database(dir)` sets up SQLite's store, both awaited once before `Node::start`; `import_blob(path, blob)` writes a file the user picked to a path outside the data directory, to be handed over with `send_files_moving`; `export_file(path)` returns a kept file as a browser `File`; `settle()` waits until queued file changes reached the file system; `remove(path)` deletes the host's own temporary files; `self_test()` checks the file system layer. See [2.6](#26-in-a-browser). |
| `msg`, `roster`, `proto`, `hlc`, `store`, `sanitize` | Message and roster records, wire messages, the hybrid logical clock, storage, file-name sanitizing. Internal; public for tests and tools. See [protocol.md](../architecture/protocol.md). |

Crate-root constants: `OFFICIAL_RELAY`, `OFFICIAL_SERVER` ([section 3](#3-configuration)), `MAX_FILES_PER_SEND`
(10 000), `MAX_TIMELINE_PAGE` (500), `ALPN_PAIR` / `ALPN_SYNC` / `ALPN_XFER` (the QUIC protocol names, see
[protocol.md](../architecture/protocol.md)), `PART_EXTENSION`, and `QUIET_LOG_DIRECTIVES` ([2.4](#24-logging)).

## 2. Lifecycle and threading

### 2.1 Starting a node

| Function | Use |
|---|---|
| `async fn Node::start(config: NodeConfig) -> Result<Node>` | Exclusive instance (CLI, tests). Must be called inside a Tokio runtime; the node's background tasks run on that runtime. Outside one it fails with `invalid_state`. |
| `async fn Node::start_shared(config: NodeConfig) -> Result<Arc<Node>>` | Process-wide shared instance (apps). The node runs on a runtime owned by the library (multi-threaded, 2–4 workers, threads named `ferrybeam`, kept for the life of the process), so the call may be awaited on any executor and the node keeps working when the caller's runtime goes away. |
| `fn Node::start_shared_blocking(config: NodeConfig) -> Result<Arc<Node>>` | The same for threads without an async runtime (JNI, plain threads). Must not be called from async code (Tokio panics). |
| `fn Node::is_initialized(data_dir: &Path) -> bool` | Whether the directory already holds a device identity. |

`start_shared` is keyed by the canonicalized `data_dir`: every later call for the same directory returns the same
`Arc<Node>` and ignores the rest of the configuration. After `shutdown()` the next call starts a fresh instance. On
Android, the Dart side and the Kotlin side (foreground service, push handler) each call it and get the same node.

What `start` does:

1. Creates the data directory (owner-only on Unix) and takes the lock; `data_dir_locked` if another process holds it.
2. Loads or creates the device key through the `KeyProtector`. A key file without a database (the data was cleared
   but the key left behind) is discarded and a new identity is created: clearing the data always means a new device.
3. Opens the database and loads the settings.
4. If a server is in use ([3.3](#33-relay-and-server-selection)), registers with it first, waiting at most
   `Tuning::server_register_timeout` (3 s): the official relay refuses devices the server does not know. Failure does
   not stop the start; registration is retried in the background.
5. Binds the network endpoint (reusing the previous UDP ports), starts mDNS if enabled, starts connecting to every
   other member, starts the server client, removes stale partial files and orphaned files, resumes unfinished downloads.

Apart from step 4 the start never waits for a relay or a server: without any network it starts normally and works on
the local network only.

### 2.2 Calling conventions

- `Node` and `EventStream` are `Send + Sync`. Every method may be called from any thread, concurrently.
- **Synchronous methods** need no runtime context. They only touch memory and SQLite and normally return within
  milliseconds, but they do block the calling thread; do not call many of them from a UI frame callback.
  Background work they trigger runs on the node's own runtime.
- **`async` methods** must be awaited on a Tokio runtime, or driven from a thread without one with
  `fn block_on<F: Future>(&self, future: F) -> F::Output`, e.g. `node.block_on(node.pair(ticket))`. `block_on` must not
  be called from async code.
- Events are hints that something changed; they are not replayed ([section 6](#6-events)). All state can be re-read
  at any time: `device()`, `circle()`, `timeline()`, `item()`, `conversations()`, `uploads()`, `settings()`,
  `pending_pairing_requests()`, `server_status()`, `storage_usage()`. A front end that starts late subscribes to events
  first and then reads the state it shows.
- Unless stated otherwise, errors are `ferrybeam_core::Error`; `err.code()` gives the stable [`ErrorCode`](#7-errors).
  The per-method error lists below name the specific codes; any method can also fail with `storage` or `io`, and with
  `shutdown` after the node was stopped.

### 2.3 Shutting down

`async fn shutdown(&self)` stops the node gracefully. It is idempotent. In order, it:

1. waits (at most 5 s) for pairing answers that are still on their way, so `respond_pairing(.., true)` followed at once
   by `shutdown()` is safe;
2. if the server does not have the latest registration yet (membership changed a moment ago), tries to send it (at most 2 s);
3. stops downloads, closes the endpoint (connected peers are told, so they see the device go offline at once),
   detaches the Bluetooth and Wi-Fi link drivers;
4. waits (at most 3 s) for transfer tasks to close their files, closes the database and releases the lock.

When it returns nothing in the data directory is held open: the directory can be deleted right away (an in-app
"reset"), and a new node can start on it at once. Unfinished downloads keep their partial file and resume on the next
start. Afterwards every method of the instance fails with `shutdown` or returns empty results.

Dropping an exclusive `Node` also stops it, without the graceful close (peers notice only after a timeout). A shared
instance is held by the process-wide registry and is never dropped; stop it with `shutdown()`. If the process is
killed, nothing is lost: the database uses WAL and downloads resume from the actual length of the partial file.

### 2.4 Logging

The core logs through `tracing` but installs no subscriber; the host decides where logs go. Logs contain device-ID
prefixes, item IDs, states and error reasons — never keys, ticket secrets, message text or file contents. The mDNS
dependency warns several times per second while a device has no network at all; add
`ferrybeam_core::QUIET_LOG_DIRECTIVES` (`"swarm_discovery=error"`) to the host's filter, for example
`EnvFilter::new(format!("info,{}", QUIET_LOG_DIRECTIVES))`.

### 2.5 Release builds

- Never enable the `test-utils` feature in a shipped build. It adds `NodeConfig::test` (`TestOptions`: in-process relay
  with a self-signed certificate, relay-only or IP-less endpoints, artificial transfer limits, fake free space) and the
  `debug_*` methods on `Node`.
- Do not set `panic = "abort"` in any profile that builds the core: iroh's DNS fallback on Android relies on unwinding.
  The app's bridge crate sets `panic = "unwind"` explicitly.

### 2.6 In a browser

The browser module (`crates/ferrybeam-web`) runs the core in a dedicated Web Worker, on that worker's one thread
([overview.md](../architecture/overview.md#the-platform-layer)). Its host code is the reference for using the core
there. What differs from the sections above:

- **Start.** Before `Node::start` the host awaits `web::mount` and `web::install_database`; `data_dir` is then a path
  below the mounted root. `Node::start` is awaited on the worker's event loop; there is no Tokio runtime to enter and
  none is needed. The platform is `Platform::Web`.
- **One node.** The core's lock file does nothing in a browser. The host takes a Web Lock for the device before it
  mounts anything and holds it for the worker's life, so one device never runs in two tabs.
- **Absent.** `start_shared_blocking` and `block_on` (nothing may block the worker), `logfile::LogFile` and
  `read_tail` (no log file), mDNS and port mapping (the host sets `enable_mdns` and `enable_portmapper` to `false`),
  the Bluetooth driver (none is attached), push (no push token is registered, so the server cannot wake the device).
  The endpoint has no sockets: every connection goes through the relay ([connectivity.md](../architecture/connectivity.md#a-device-in-a-browser)).
- **Files.** The host copies the files the user picks into its storage with `web::import_blob` and hands them over
  with `send_files_moving`, as phones do. It gives the user a kept file with `web::export_file` (a browser download)
  and then calls `mark_exported`. `export` to a folder is not used. Free space is what the browser grants the origin
  (`navigator.storage.estimate()`); received files get no operating-system mark.
- **Key.** The host's `KeyProtector` seals the identity key with a key kept under a non-extractable `CryptoKey`
  ([security.md](../architecture/security.md#device-keys-and-their-storage)).

## 3. Configuration

### 3.1 `NodeConfig`

`NodeConfig::new(data_dir, device_name, platform)` fills in the defaults below.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `data_dir` | `PathBuf` | — | Data directory ([section 1](#1-overview)). |
| `device_name` | `String` | — | Name used when the identity is first created; ignored later (use `rename`). Empty: the first 8 hex digits of the device ID. |
| `platform` | `Platform` | — | Platform of this device. |
| `official_services` | `bool` | `true` | An unset relay or server setting means the official relay / server. `false` (tests, development) makes an unset relay mean iroh's public relays and an unset server mean no server. Explicit settings apply either way. |
| `key_protector` | `Arc<dyn KeyProtector>` | `PlainKeyProtector` | Protects the secret key at rest ([section 8](#8-keyprotector)). |
| `offline_delivery` | `Option<Arc<dyn OfflineDelivery>>` | `None` | `None` = the built-in server client. `Some` replaces it with a custom transport ([section 9](#9-offline-delivery)). |
| `initial_relay_policy` | `Option<RelayPolicy>` | `None` (= `Default`) | Relay policy used while none is stored. |
| `initial_slow_files` | `Option<SlowFiles>` | `None` (= `AskAbove(default_slow_file_limit)`) | Slow-link file rule used while none is stored. |
| `enable_mdns` | `bool` | `true` | Announce and discover peers on the local network with mDNS. |
| `enable_portmapper` | `bool` | `true` | Ask the router for a port mapping (UPnP, PCP, NAT-PMP) to help direct connections across the internet. The probe contacts the gateway when the endpoint binds; the iPhone app turns it off so that iOS does not ask for local network access at launch. |
| `enable_ble` | `bool` | `false` | Use Bluetooth LE once a driver is attached ([5.10](#510-bluetooth-driver-hooks)). The app turns it on; the CLI does not. |
| `tuning` | `Tuning` | `Tuning::default()` | Timeouts and limits ([3.2](#32-tuning)). |

Constants: `OFFICIAL_RELAY = "https://relay.ferrybeam.com"`, `OFFICIAL_SERVER = "https://api.ferrybeam.com"`. They are
the same in every build. "Nothing chosen" means official and is never written to the database; only settings the user
actually changed are stored. Tests and development set `official_services = false` so they never touch the official
services.

### 3.2 `Tuning`

| Field | Default | Meaning |
|---|---|---|
| `default_slow_file_limit` | 10 MiB | The `SlowFiles::AskAbove` limit until the user changes the setting. |
| `shared_relay_file_cap` | `Some(100 MiB)` | Largest file that may travel over a shared relay (official or iroh public), whatever the user answers. `None` = no cap. A self-hosted relay and Bluetooth are not capped. |
| `ticket_ttl` | 10 min | Lifetime of a text pairing code. |
| `qr_ticket_ttl` | 60 s | Lifetime of a QR pairing code. |
| `pairing_response_timeout` | 120 s | How long a device waits for its user to answer a join request. |
| `pairing_max_failures` | 5 | Wrong secrets aimed at one ticket before it is voided. |
| `dial_timeout` | 20 s | Deadline for establishing a connection. |
| `ticket_relay_wait` | 5 s | How long after the network started `create_pairing_ticket` may wait for the home relay. |
| `pairing_relay_head_start` | 5 s | When a ticket has a relay and direct addresses, the relay is tried alone for this long first. |
| `pairing_relay_wait` | 30 s | A join started while this device is not yet on its own relay extends its dial deadline to this long after the network started. |
| `reconnect_min` / `reconnect_max` | 0.5 s / 30 s | Redial backoff towards an offline member. |
| `relay_grace` | 15 s | How long a large file waits on a slow link (state `waiting_direct`) before the user is asked. |
| `max_concurrent_downloads` | 4 | Downloads running at the same time. |
| `max_file_size` | 64 GiB | Largest file this device downloads at all (`too_large`). |
| `min_free_space` | 1 GiB | Free space a download must leave on the data directory's volume (the smaller of this and a tenth of the volume). |
| `stale_part_after` | 7 days | Partial files unchanged this long are removed at start. |
| `event_capacity` | 1024 | Event buffer per subscriber before `Lagged`. |
| `server_register_timeout` | 3 s | How long `start` waits for the server registration. |
| `server_request_timeout` | 15 s | Timeout of every other server request. |
| `mailbox_poll_interval` | 60 s | Mailbox polling interval while running. |
| `server_retry_min` / `server_retry_max` | 2 s / 300 s | Backoff for failed registrations and deliveries. |
| `wake_interval` | 120 s | Shortest time between two wake requests for the same device. |
| `mailbox_refused_report_after` | 10 min | How long the server must keep refusing deliveries to a member before `mailbox_forbidden` is reported. |
| `storage_warn_used` | 5 GiB | Storage warning when the data directory is larger. |
| `storage_warn_free_percent` | 10 | Storage warning when less of the volume is free. |
| `orphan_grace` | 1 h | Files under `files/` that no item refers to are deleted once unchanged this long. |
| `delivery_ttl` | 30 days | A delivery still `waiting` this long becomes `expired`; also how long a sent file is protected from cleanup. |
| `ble_scan_continuous` | 5 min | Bluetooth: continuous scanning at the start of a search for absent members. |
| `ble_scan_window` | 10 s | Bluetooth: length of each later scan window. |
| `ble_scan_period` | 60 s | Bluetooth: one window per period (plus up to 10 % jitter) until `ble_scan_slow_after`. |
| `ble_scan_slow_after` / `ble_scan_slow_period` | 30 min / 180 s | Bluetooth: slower window period after this long. |
| `wifi_link_min_file` | 4 MiB | Wi-Fi link: bytes of a file still to fetch from which on a link is worth making ([wifi-link.md](../architecture/wifi-link.md)). |
| `wifi_link_setup_timeout` | 120 s | Wi-Fi link: given up when not ready this long after the first `Want`. |
| `wifi_link_near_wait` | 60 s | Wi-Fi link: how long the other device is looked for over Bluetooth before the attempt is given up. |
| `wifi_link_idle` | 60 s | Wi-Fi link: ends when no transfer used it for this long. |
| `wifi_link_retry_after` / `wifi_link_retry_max` | 10 min / 24 h | Wi-Fi link: pause before the next attempt with the same member after one that did not become a link; it doubles, up to the maximum, with each time in a row that a network was started for nothing. |
| `wifi_link_keep_alive` / `wifi_link_idle_timeout` | 1 s / 5 s | Wi-Fi link: keep-alive interval of its connection, and how long it may be silent before the link counts as dead. |
| `bluetooth_return_period` | 5 min | How often a device tries to give a session that has only Bluetooth a network path while nothing changes ([bluetooth.md](../architecture/bluetooth.md#53-path-selection)). |

### 3.3 Relay and server selection

- Policy `Offline`: no relay and no server at all. Otherwise the `relay` setting decides: `Custom(url)` uses that relay,
  `IrohPublic` uses iroh's public relays, `Official` (nothing chosen) uses `OFFICIAL_RELAY` — or iroh's public relays
  when `official_services` is off. Whatever is chosen is used; there is no probing and no fallback.
- The server in use is the `server_url` setting, or `OFFICIAL_SERVER` while it is unset (none when `official_services`
  is off), and only with the built-in client (`offline_delivery = None`).
- The core does not publish addresses through n0's DNS/pkarr service. Addresses spread through tickets, the roster,
  mDNS and remembered direct paths. Members may use different relays: each announces its home relay in its roster
  profile and is dialed there as well as through this device's own relays. Details:
  [connectivity.md](../architecture/connectivity.md).

## 4. Data types

### 4.1 Identifiers and enumerations

| Type | Description | Text / JSON form |
|---|---|---|
| `DeviceId` | 32-byte Ed25519 public key (the iroh endpoint ID). `from_bytes`, `from_slice`, `as_bytes`, `to_public`, `short()` (first 8 hex). | 64 lowercase hex characters; `FromStr` accepts upper case. |
| `ItemId { author: DeviceId, seq: u64 }` | One message, the same on every device involved. `seq` is the message's stamp (the author's hybrid logical clock: Unix ms in the upper 48 bits, a counter in the lower 16). `short()` is a log form. | `"<author hex>:<stamp>"` |
| `Platform` | `Windows`, `Android`, `Linux`, `Macos`, `Ios`, `Cli`. `is_mobile()`; `parse_lossy` maps unknown names to `Cli`. | `windows` … `cli` |
| `ConnState` | `Offline`, `Relay`, `Bluetooth`, `Direct`. `is_slow()` is true for `Relay` and `Bluetooth`. | `offline`, `relay`, `bluetooth`, `direct` |
| `RelayPolicy` | `Default` (servers are used), `Offline` (no server is ever contacted: only mDNS, ticket addresses and Bluetooth). | `default`, `offline` |
| `SlowFiles` | `AskAbove(u64)`, `Unlimited`, `Never`: what file bytes may do on a slow link. It is the receiving device's setting; `Never` also stops this device from sending file bytes over a slow link. `within(size)`. | a number, `"unlimited"`, `"never"` |
| `RelayChoice` | `Official` (nothing chosen; never stored), `IrohPublic`, `Custom(String)` (an `https://` URL). | `{"mode":"official"}`, `{"mode":"iroh_public"}`, `{"mode":"custom","url":"…"}` |
| `TicketKind` | `Qr`, `Text` ([5.3](#53-pairing)). | `qr`, `text` |
| `SendTo` | `All` (every other member at the moment of sending), `Devices(Vec<DeviceId>)`. | `{"kind":"all"}`, `{"kind":"devices","devices":["…"]}` |
| `Scope` | `Everything` (every message held here), `All` (the "all devices" conversation), `With(DeviceId)` (the conversation with one device: messages not sent to all, which it sent or received). | `{"kind":"everything"}`, `{"kind":"all"}`, `{"kind":"with","device":"…"}` |
| `FileState` | [4.4](#44-file-states). `is_active()`. | snake_case |
| `DeliveryState` | [4.3](#43-timeline-items). | snake_case |
| `UploadState` | `Sending`, `Done`, `Aborted`. | snake_case |
| `ErrorCode` | [section 7](#7-errors). `as_str()`, `parse()`. | snake_case |

### 4.2 Device and circle

```rust
pub struct DeviceInfo {
    pub id: DeviceId,
    pub name: String,
    pub platform: Platform,
    pub relay_url: Option<String>,   // home relay in use; None without one or under Offline
    pub direct_addrs: Vec<String>,   // socket addresses the endpoint listens on
}

pub struct Circle { pub members: Vec<Member> }   // this device first, then by name

pub struct Member {
    pub id: DeviceId,
    pub name: String,
    pub platform: Platform,
    pub relay_url: Option<String>,   // relay the device announced
    pub is_self: bool,
    pub state: ConnState,            // path of the live session; always Offline for this device
    pub in_sync: bool,               // a session is up and this device's current roster was sent over it
    pub rtt_ms: Option<u32>,         // round-trip time of the path in use; None while offline and for self
}

pub struct PairingRequestInfo { pub request_id: u64, pub device: DeviceId, pub name: String, pub platform: Platform }
```

### 4.3 Timeline items

The timeline holds the messages this device sent and the messages sent to it. Retractions and messages of kinds this
version does not understand are messages too, but never appear in the timeline.

```rust
pub struct TimelineItem {
    pub id: ItemId,
    pub timestamp_ms: u64,             // wall-clock part of the stamp, for display
    pub hlc: u64,                      // the full stamp; the timeline is ordered by (hlc, author)
    pub author_name: String,           // current name while a member, else the last name seen
    pub is_mine: bool,
    pub to_all: bool,                  // the author chose "all devices"
    pub recipients: Vec<Recipient>,    // with names; includes this device when it is a recipient
    pub deliveries: Vec<Delivery>,     // own messages only: one per recipient, same order; empty otherwise
    pub content: ItemContent,          // flattened into the item in JSON
}
pub struct Recipient { pub device: DeviceId, pub name: String, pub platform: Option<Platform>, pub is_self: bool }
pub struct Delivery  { pub device: DeviceId, pub state: DeliveryState, pub updated_ms: u64 }
pub enum ItemContent { Text { text: String }, File(FileItem) }   // JSON tag "kind": "text" | "file"

pub struct FileItem {
    pub name: String,                  // as announced by the sender; display only (stored under a sanitized name)
    pub size: u64,
    pub mime: String,
    pub batch_id: Option<String>,      // shared by the files of one send call that had several files or a folder
    pub rel_path: Option<String>,      // "folder/sub/name", '/'-separated, for files sent inside a folder
    pub state: FileState,
    pub bytes_done: u64,               // equals size for Local and Done; saved about once per second while downloading
    pub local_path: Option<PathBuf>,   // Local: the source; Done: the file here. Absolute; use it to preview
    pub internal: bool,                // local_path is inside the data directory (can be exported and cleaned up)
    pub stored_at_ms: Option<u64>,     // when the internal copy appeared
    pub exported_at_ms: Option<u64>,   // last export / mark_exported
    pub error: Option<String>,         // English, for logs
    pub error_code: Option<ErrorCode>, // reason for Failed / SourceUnavailable; localize from this
    pub path: ConnState,               // path of the running download; Offline when no transfer connection is in use
    pub done_path: Option<ConnState>,  // for files this device downloaded: the path the transfer finished on
}
```

`DeliveryState` — one per own message and recipient, identical for texts and files (a file counts as delivered once the
recipient holds all of it, verified). It only moves forward: `waiting → sent → delivered`; `waiting` may become
`expired`; `waiting` and `sent` may become `cancelled` or `refused`.

| State | Meaning | Suggested UI wording |
|---|---|---|
| `waiting` | Not handed to anybody yet. | Waiting for the device to come online |
| `sent` | On its way: in the recipient's mailbox, or (a file) the recipient knows of it but does not have all of it. | Sent |
| `delivered` | The recipient confirmed it; for a file, it holds the whole file, verified. | Delivered |
| `expired` | Still `waiting` after `Tuning::delivery_ttl`; no longer tried. | Not delivered |
| `cancelled` | The recipient is no longer a member, or this device left its circle. | (hidden) |
| `refused` | The recipient refused it (a defect or a misbehaving device). | Failed |

How deliveries progress (direct sessions, mailbox, receipts): [messaging.md](../architecture/messaging.md).

```rust
pub struct Conversation {
    pub scope: Scope,                 // All or With(device): pass it to timeline()
    pub name: String,                 // the device's name; empty for All
    pub platform: Option<Platform>,   // None for All
    pub is_member: bool,              // always true for All
    pub pinned: bool,                 // pinned on this device; never true for a non-member
    pub last: Option<TimelineItem>,
}
```

JSON examples (abbreviated IDs):

```json
{"id":"ab12…:117632523434721280","timestamp_ms":1794730797073,"hlc":117632523434721280,"author_name":"Desktop",
 "is_mine":false,"to_all":false,"recipients":[{"device":"cd34…","name":"Phone","platform":"android","is_self":true}],
 "deliveries":[],"kind":"file","name":"a.bin","size":1234,"mime":"application/octet-stream","batch_id":null,
 "rel_path":null,"state":"downloading","bytes_done":512,"local_path":null,"internal":false,"stored_at_ms":null,
 "exported_at_ms":null,"error":null,"error_code":null,"path":"direct","done_path":null}

{"id":"cd34…:117632523434721281","timestamp_ms":1794730797073,"hlc":117632523434721281,"author_name":"Phone",
 "is_mine":true,"to_all":true,
 "recipients":[{"device":"ab12…","name":"Desktop","platform":"windows","is_self":false}],
 "deliveries":[{"device":"ab12…","state":"delivered","updated_ms":1794730797100}],"kind":"text","text":"hello"}

{"scope":{"kind":"with","device":"ab12…"},"name":"Desktop","platform":"windows","is_member":true,"last":{…}}
```

### 4.4 File states

| `FileState` | Meaning | Next |
|---|---|---|
| `local` | This device sent the file and the source is still valid. | `source_unavailable` |
| `remote` | Not downloaded and not queued (above the automatic download limit, cancelled, or its copy was deleted). | `queued` via `download()` |
| `queued` | Waiting for a download slot or the first connection. | `downloading` or a waiting state |
| `downloading` | Bytes are flowing. | `done`, a waiting state, `failed` |
| `waiting_direct` | The rules keep file bytes off the current slow link; waits for a direct path. | `downloading` |
| `need_relay_confirm` | Waiting for the user to allow a slow link (with a `relay_confirm_needed` event). | after `confirm_relay` |
| `waiting_peer` | No device that holds the file is reachable; retried automatically. | `downloading` |
| `done` | Received completely and verified against the author's BLAKE3 hash. | `remote` when its copy is deleted |
| `failed` | Failed; `error_code` says why (e.g. `too_large`, `insufficient_space`, `hash_mismatch`). Retry with `download()`. | `queued` |
| `source_unavailable` | The source changed or vanished on the sender; or no device that could serve it is a member any more (`error_code = not_member`); or, on the sender, its kept copy was deleted (no code). | `queued` via `download()` |

`is_active()` is true for `queued`, `downloading`, `waiting_direct`, `need_relay_confirm` and `waiting_peer`: a
download task exists. The rules behind these states: [file-transfer.md](../architecture/file-transfer.md).

### 4.5 Transfers, settings, storage, server

```rust
pub struct Upload {             // one file this device is serving right now (one per transfer stream)
    pub upload_id: u64,         // unique while the node runs
    pub item: ItemId,
    pub peer: DeviceId,         // the device downloading it
    pub bytes_sent: u64,        // position in the file (starts at the offset the receiver resumed from)
    pub total: u64,
    pub path: ConnState,
}

pub struct Settings {           // all stored locally
    pub relay_policy: RelayPolicy,
    pub slow_files: SlowFiles,
    pub auto_download_limit: Option<u64>,   // files up to this size download automatically; None = no limit
    pub relay: RelayChoice,
    pub server_url: Option<String>,         // None = nothing chosen = the official server
}

pub struct CleanupRule {
    pub older_than: Option<Duration>,  // only internal copies older than this (JSON: seconds)
    pub exported_only: bool,           // only files exported at least once
}                                      // both given: both must hold; neither: every kept file qualifies

pub struct CleanupReport {
    pub files: u64,            // deleted (with dry_run: would be deleted)
    pub bytes: u64,            // freed (would be freed)
    pub busy: u64,             // skipped because they are being transferred
    pub kept_for_peers: u64,   // own files a recipient may still fetch; kept (always 0 for delete_stored)
}

pub struct StorageUsage {
    pub received_files: u64, pub received_bytes: u64,   // received files kept inside FerryBeam
    pub sent_files: u64,     pub sent_bytes: u64,       // files handed over for sending (send_files_moving)
    pub exported_files: u64, pub exported_bytes: u64,   // of the above, those exported
    pub partial_bytes: u64,                             // partial downloads
    pub total_bytes: u64,                               // the whole data directory, database included
    pub volume_free: Option<u64>, pub volume_total: Option<u64>,
    pub over_limit: bool,                               // total_bytes > Tuning::storage_warn_used
    pub low_space: bool,                                // free < Tuning::storage_warn_free_percent of the volume
}

pub struct ServerStatus {
    pub url: Option<String>,        // the server in use; None when none is configured
    pub configured: bool,           // a server is in use with the built-in client
    pub active: bool,               // configured and the policy is not Offline
    pub registered: bool,           // the server holds this device's registration, as far as the node knows
    pub pending_deliveries: u64,    // what waits for a mailbox: queued roster updates and waiting messages, per recipient
}
```

`PushRegistration` and `PushProvider` are re-exported from `ferrybeam-api`:

```rust
pub enum PushProvider { Fcm, Apns, ApnsSandbox }          // JSON: "fcm", "apns", "apns-sandbox"
pub struct PushRegistration { pub provider: PushProvider, pub token: String, pub topic: Option<String> }
PushRegistration::fcm(token)
PushRegistration::apns(hex_token, bundle_id, sandbox)       // topic = bundle id; sandbox selects ApnsSandbox
```

The token is a secret; its `Debug` output is redacted.

## 5. Methods

### 5.1 Local device

`fn device(&self) -> Result<DeviceInfo>` — ID, name, platform, current home relay and listening addresses.

`fn relay_connected(&self) -> bool` — whether the device is connected to the relay its settings select right now.
`false` under `Offline`, while the network restarts, and while the relay cannot be reached. Cheap; meant to be polled
by a UI that tells the user when the relay has been out of reach for a while.

`fn rename(&self, name: &str) -> Result<()>` — changes this device's name (a new signed profile in the roster, which
spreads to the other members). Errors: `invalid_argument` (empty), `too_large` (over 128 bytes).

### 5.2 Circle

`fn circle(&self) -> Result<Circle>` — the members with their connection state.

`async fn wait_synced(&self, timeout: Duration) -> bool` — waits until at least one peer is connected and every
connected peer is `in_sync`; `false` on timeout (always, when no other member is online). It says nothing about
messages; use `wait_delivered` for those.

`async fn remove_member(&self, id: DeviceId) -> Result<()>` — removes a device from the circle, effective at once:
nothing more is sent to it, nothing it sends is accepted, and undelivered messages to it become `cancelled`. The other
members and the removed device learn of it over their sessions or mailboxes; the removed device then stands alone and
emits `error { code: removed_from_circle }`, keeping everything it holds. A new pairing brings it back. Not a member: no
effect. Passing this device's own ID is `leave_circle`.

`async fn leave_circle(&self) -> Result<()>` — leaves the circle, effective at once: records "this device is removed",
tells the connected members (waiting at most 2 s) and the others through their mailboxes, and goes on alone. Messages
held here stay; undelivered ones are no longer sent. Alone already: no effect.

The membership model behind these calls (signed present/removed records, "newest wins"): [membership.md](../architecture/membership.md).

### 5.3 Pairing

One device **shows a code** (`create_pairing_ticket`), the other **uses it** (`pair`). Pairing always unites the two
devices, whatever their state before: alone, in different circles (the circles merge), already together, removed
earlier, or having left. Nothing either device holds is deleted. A device takes part in one pairing at a time.

When the user is asked: only a **text** code used to bring a device into a circle that the showing device already
shares with others asks the showing device's user (`pairing_request` → `respond_pairing`). A QR code never asks (it is
on screen for a minute at most and must be scanned from there), and the device that uses a code is never asked (using
it is the consent). In all other cases the core accepts by itself.

`async fn create_pairing_ticket(&self, kind: TicketKind) -> Result<String>` — creates a single-use ticket
`ferrybeam:pair:<base64url>` holding this device's ID, its current relay, up to 8 direct addresses (LAN first), a
16-byte secret and the expiry time. The secret and expiry are the last fields and fall within the final
`ticket::SECRET_TAIL_CHARS` (48) characters, so a UI that shows only the beginning of a text code never reveals a usable
ticket. Treat tickets as secrets; never log them.

| `TicketKind` | Lifetime | Use |
|---|---|---|
| `Qr` | `qr_ticket_ttl` (60 s) | Shown as a QR code; replace it every 30 s while the page is open. The replaced one stays valid until its own expiry. |
| `Text` | `ticket_ttl` (10 min) | Copied and pasted, typed on a command line. |

The kind stays on this device (it is not in the ticket). At most 8 tickets of each kind are outstanding (the oldest is
dropped). A ticket is spent by its first valid use, whatever comes of it, and voided after `pairing_max_failures` wrong
secrets. Tickets live in memory only. Shortly after start (or a network change) the device may not be on its relay
yet, and a ticket without the relay only works on the same network; so this call waits for the relay, but at most
until `ticket_relay_wait` after the network started. It never waits under `Offline`.

`fn void_pairing_tickets(&self)` — voids every unused ticket of both kinds. Call it when the page showing the codes is
closed. A pairing already under way continues.

`async fn pair(&self, ticket: &str) -> Result<()>` — pairs with the device that issued `ticket`: connects, presents
the secret and this device's roster, receives the other roster, and both record each other as present. Returns once
this device has stored the result; when the other side asks its user, it returns after the answer. On success both
devices emit `paired`. Expiry is judged by the issuing device's clock; locally the call refuses only tickets that
expired more than 10 minutes ago. Errors:

| Code | Meaning |
|---|---|
| `invalid_ticket` | Not a ticket. |
| `ticket_expired` | The ticket has expired. |
| `invalid_argument` | The ticket was created by this device. |
| `ticket_refused` | The other device does not accept it: wrong secret, already used, or voided (its page was closed). |
| `pairing_rejected` | The other device's user declined. |
| `pairing_timeout` | Nobody answered within `pairing_response_timeout`. |
| `pairing_busy` | One of the two devices is busy with another pairing. Nothing changed; retry shortly, the ticket is still valid. |
| `pairing_unreachable` | The addresses in the ticket (and Bluetooth, if enabled) did not reach the device. |
| `pairing_interrupted` | The device was reached but the connection broke before pairing finished. Nothing changed; retry with a new ticket. |
| `protocol` | The other device sent invalid data. |

`fn pending_pairing_requests(&self) -> Vec<PairingRequestInfo>` — join requests waiting for an answer (at most 8), for
a UI that missed the event.

`fn respond_pairing(&self, request_id: u64, accept: bool) -> Result<()>` — answers a `pairing_request`. Returns before
the answer is sent; `shutdown()` waits for it. Error: `not_found` (unknown, already answered, timed out, or the other
device left).

`async fn respond_pairing_wait(&self, request_id: u64, accept: bool) -> Result<()>` — the same, but waits for the
outcome. Accepting resolves to `Ok` once the other device confirmed, or to `pairing_interrupted` if it disconnected or
did not confirm within 10 s (nothing changed on either side then). Declining resolves once the refusal was sent.

### 5.4 Sending

Every send takes `to: SendTo`. `All` expands to every other member at the moment of sending (later members do not get
the message) and sets `to_all`. `Devices(list)` is deduplicated and this device removed; every remaining entry must be
another member. Common errors: `no_recipients` (nobody else to send to), `not_member` (a named device is not another
member), `too_large` (more than 64 recipients). The message and its `waiting` deliveries are written in one transaction;
then `timeline_changed` is emitted and the message goes to connected recipients directly and to the others' mailboxes
([messaging.md](../architecture/messaging.md)).

`fn send_text(&self, text: &str, to: SendTo) -> Result<ItemId>` — errors also `invalid_argument` (empty) and
`too_large` (over 1 MiB). Texts too large for a mailbox envelope travel only over direct connections.

`async fn send_files(&self, paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>>` — one file message per file
(desktop). Folders are walked recursively (symbolic links and empty folders skipped); their files carry
`rel_path = "<folder>/<sub>/<name>"`. Several files or any folder in one call share a `batch_id`. Files are **not
copied**: they are read from where they are when a recipient downloads them, and become `source_unavailable` if changed
or removed by then. Every file is read once now to put its BLAKE3 hash into the signed message, so the call takes time
proportional to the total size; progress is reported with `send_preparing` events and the items appear only when it is
done. Recipients are checked before any file is read. Paths inside the data directory are refused, except files under
`files/` (forwarding a received file, recorded as internal). Returned IDs follow the argument order, folders depth
first. Errors also `invalid_argument` (empty list, missing path, not a file or folder, not valid Unicode, nothing to
send) and `too_large` (more than `MAX_FILES_PER_SEND` files).

`async fn send_files_moving(&self, paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>>` — for copies the app made
(phones, the browser, a picture pasted from the clipboard on a computer): first
**moves** the files or folders into `<data_dir>/files/sent/<random>/` (renamed on the same volume, copied and deleted
across volumes), then behaves like `send_files`. The items refer to the kept copies (`internal = true`). Pass only
temporary copies the app made itself: the originals disappear. Paths and recipients are checked before anything is
moved. Errors: those of `send_files`, and `invalid_argument` for paths inside the data directory.

### 5.5 Timeline

`fn timeline(&self, scope: Scope, before: Option<ItemId>, limit: usize) -> Result<Vec<TimelineItem>>` — one page,
newest first, ordered by `(stamp, author)` (the same order on every device involved; a message that arrives late is
placed by when it was sent). `before` is the last item of the previous page (exclusive); `None` starts at the newest.
`limit` is clamped to 1–`MAX_TIMELINE_PAGE`. Error: `not_found` (`before` is not held here).

`fn item(&self, id: ItemId) -> Result<Option<TimelineItem>>` — one item; `None` if unknown, deleted, or not a text or
file. Use it after `timeline_changed { item: Some(id) }`.

`fn conversations(&self) -> Result<Vec<Conversation>>` — the conversation list: "all devices" (when there are messages
to all devices or at least two other members) and every other device that is a member or shares messages with this
one, in the order to show them ([messaging.md](../architecture/messaging.md#conversations-and-queries)).

`fn set_pinned(&self, scope: Scope, pinned: bool) -> Result<()>` — pins a conversation to the top of `conversations()`,
or unpins it, on this device only. Doing it twice is fine. Emits no event: read `conversations()` again. Errors:
`not_member` (pinning a device that is not another member), `invalid_argument` (`Everything`).

`fn delete(&self, item: ItemId) -> Result<()>` — deletes a message **on this device only**: its download stops, its
partial file and the copy FerryBeam keeps are deleted (exported copies and source files outside FerryBeam stay), and it
never comes back here however it arrives again. For an own message, undelivered deliveries are cancelled. Other devices
keep it. Error: `not_found`.

`fn delete_everywhere(&self, item: ItemId) -> Result<Option<ItemId>>` — deletes as `delete` does, then sends a
retraction to the other devices involved (author and recipients that are members). Any device involved may do this.
Returns the retraction's ID (pass it to `wait_delivered`; it never appears in the timeline), or `None` when there was
nobody else to tell. Error: `not_found`. Retraction rules: [messaging.md](../architecture/messaging.md).

`async fn wait_delivered(&self, items: Vec<ItemId>, timeout: Duration) -> bool` — waits until no delivery of these
own messages (retractions included) is `waiting`: each was confirmed, put into the recipient's mailbox, or given up.
`false` on timeout. Other devices' messages and unknown IDs count as done. One-shot tools use it before exiting.

### 5.6 Downloads and uploads

`fn download(&self, item: ItemId) -> Result<()>` — starts or retries a download and returns at once; progress comes as
events. No effect if a task is already running. Files up to `auto_download_limit` start by themselves when the message
arrives. The file is fetched from its author, or from another recipient of the same message that holds it, and is
always verified against the author's hash; when done, the author is told. Before starting (and resuming) the size and
the free space are checked; failing that, the item becomes `failed` with `too_large` or `insufficient_space`, an
`error` event is emitted and the same error returned. When neither the author nor any other recipient is a member any
more, the item becomes `source_unavailable` with `not_member`. Errors: `not_found`, `invalid_state` (this device is
the sender, or the file is already here), `not_member`, `too_large`, `insufficient_space`.

`fn cancel(&self, item: ItemId) -> Result<()>` — cancels a running or waiting download, deletes the partial file and
returns the item to `remote`; also discards a partial file left by a failed download. Otherwise no effect.
Error: `not_found`.

`fn confirm_relay(&self, item: ItemId, allow: bool) -> Result<()>` — answers `relay_confirm_needed`. `true` lets the
file use any slow link (the user is asked once per file); `false` waits for a direct path (`waiting_direct`) and
withdraws an earlier consent. The answer cannot lift `SlowFiles::Never` (on either side), the `Offline` policy on a
relay, or the shared relay cap. Cancelling the download clears it. Error: `not_found`.

`fn uploads(&self) -> Vec<Upload>` — the files this device is serving right now, one entry per transfer stream, in
start order. An Android sender keeps its foreground service while this is non-empty. Changes are announced by
`upload_progress`.

### 5.7 Stored files

Received files always go to `<data_dir>/files/received/`; there is no download-folder setting. Saving elsewhere is an
explicit export. Protection rules for cleanup and the folder layout: [file-transfer.md](../architecture/file-transfer.md).

`async fn export(&self, items: Vec<ItemId>, dest_dir: PathBuf) -> Result<Vec<PathBuf>>` — copies each item's local
file (`done` or `local`) to `dest_dir/<folders of rel_path>/<sanitized name>` and returns the new paths in item order.
Existing folders are merged into; existing files are never replaced (a number is added: `a (1).txt`). On macOS and
Windows, copies of received files carry the system's "downloaded from the internet" mark. The copy runs on a background
thread without progress; it stops at the first failure (earlier items stay exported). Exported items get
`exported_at_ms` and a `timeline_changed`. Errors: `invalid_argument` (relative `dest_dir`, no items), `not_found`,
`invalid_state` (no local file, or it changed), `io`, `insufficient_space`.

`fn mark_exported(&self, items: Vec<ItemId>) -> Result<()>` — records that the app saved these files itself (Android
MediaStore, iOS share sheet or Photos). Items without a local file are ignored. Error: `not_found`.

`fn delete_stored(&self, items: Vec<ItemId>) -> Result<CleanupReport>` — "delete from FerryBeam": deletes the kept
copies, keeps the timeline entries. Received items return to `remote` (downloadable again, not automatically); own items
become `source_unavailable` without an error code. External files (`internal = false`) are not touched; items being
transferred are skipped (`busy`). Error: `not_found` (then nothing is done).

`fn cleanup(&self, rule: CleanupRule, dry_run: bool) -> Result<CleanupReport>` — deletes kept copies matching the rule
(`dry_run` only counts). Files being transferred and own files a recipient may still fetch are kept. The app's two
buttons are `{ older_than: Some(30 days), exported_only: false }` and `{ older_than: None, exported_only: true }`.

`fn storage_usage(&self) -> Result<StorageUsage>` — walks the data directory; do not call it on every frame.

### 5.8 Settings

`fn settings(&self) -> Settings` and `async fn set_settings(&self, settings: Settings) -> Result<()>` — the whole set is
replaced: read, change fields, write back.

| Field | Default | Notes |
|---|---|---|
| `relay_policy` | `Default` (or `initial_relay_policy`) | `Offline` = never contact a server. |
| `slow_files` | `AskAbove(10 MiB)` (or `initial_slow_files`) | Applies at once to waiting and running downloads. |
| `auto_download_limit` | `None` on desktop and CLI, 20 MiB on phones and in a browser | `Some(0)` = everything manual. `max_file_size` and the free-space check apply regardless. |
| `relay` | `Official` | Stored only when changed. |
| `server_url` | `None` (official server) | `scheme://host[:port]`, no path. Changing it re-registers in the background. |

Changing `relay`, or switching to or from `Offline`, restarts the network endpoint: connections drop (peers show
`offline` briefly) and come back, running downloads resume. Leaving `Offline` with a server registers first.
Errors: `invalid_argument` (invalid relay or server URL), `network` (rebinding failed).

### 5.9 Events and network

`fn events(&self) -> EventStream` — a new, independent subscription ([section 6](#6-events)).

`async fn network_changed(&self)` — tells the node the device's network changed (Android cannot detect it natively;
call it from the connectivity callback). Re-probes the network, redials every peer at once, restarts the
`ticket_relay_wait` window, retries server work without backoff, restarts the Bluetooth search and checks that
connected peers still answer. Safe to call any time.

`fn check_presence(&self)` — checks now whether every connected device still answers; those that do not are reported
`offline` within seconds instead of after QUIC's idle timeout (about 30 s). Call it when presence may have changed
unseen, e.g. when the app returns to the foreground. This device, and a connected peer that is asked, also look whether
a session can leave Bluetooth. Returns at once; results arrive as `peer_state` events.

How presence and paths are determined: [connectivity.md](../architecture/connectivity.md).

### 5.10 Bluetooth driver hooks

Bluetooth LE carries pairing, sync, texts and files between nearby devices without any network. The platform only moves
opaque chunks over GATT links; recognizing the device behind a link, fragmentation, flow control and path selection
live in the core. Everything here is inert unless `NodeConfig::enable_ble` is set. The full contract, air protocol and
scanning schedule: [bluetooth.md](../architecture/bluetooth.md).

`fn ble_attach(&self, driver: Arc<dyn BleDriver>)` — attaches the platform driver. A second call replaces it and
forgets every link of the old one. The core then sends `Start { scan }` / `Stop` as needed.

`fn ble_detach(&self)` — detaches the driver (sending `Stop` first if running); every link is forgotten. `shutdown`
does this.

`fn ble_event(&self, event: BleEvent)` — hands one platform event to the core. Never blocks. Events for links that no
longer exist are ignored.

`fn ble_link_member(&self, link: u32) -> bool` — whether the link has been recognized as a device that is a member
of the circle right now; false for an unknown or unrecognized link and for one recognized as a removed or a joining
device. Never blocks. Linux asks it before letting the system pair with the device behind a link
([bluetooth.md](../architecture/bluetooth.md), section 8.5).

```rust
pub trait BleDriver: Send + Sync + 'static { fn command(&self, cmd: BleCommand); }   // must not block

pub enum BleCommand {
    Start { scan: bool },                 // advertise; with scan, also scan and connect. Idempotent
    Stop,                                 // stop advertising and scanning; links stay. Idempotent
    Send { link: u32, data: Vec<u8> },    // queue one chunk (at most the link's max_chunk)
    Disconnect { link: u32, ban: bool },  // close; with ban, avoid that advertiser for ten minutes
}

pub enum BleEvent {
    Adapter { on: bool },                               // usable / unusable; off implies every link is gone
    LinkUp { link: u32, central: bool, max_chunk: u16 },// link ids are never reused; max_chunk = ATT MTU - 3
    LinkDown { link: u32 },
    Chunk { link: u32, data: Vec<u8> },
    Sent { link: u32, count: u32 },                     // count more chunks left the platform queue, in order
}
```

The core calls `command` from its own tasks, in order and without holding locks, so a driver may call `ble_event`
synchronously from inside it. Constants in `ferrybeam_core::ble`: `BLE_SERVICE_UUID`, `BLE_RX_CHAR_UUID`,
`BLE_TX_CHAR_UUID`, `BLE_MAX_CHUNK` (509), `BLE_MIN_CHUNK` (20).

#### Wi-Fi link driver hooks

A Wi-Fi link is a temporary network between two nearby devices that carries file bytes when they have no fast path. The
platform only brings the network up and down; the core decides when to make one, agrees on it with the other device and
moves transfers onto it and back. There is no setting: without a driver the feature does not exist, and without usable
Bluetooth ([5.10](#510-bluetooth-driver-hooks)), which shows that the two are near each other, no link is made. The full contract:
[wifi-link.md](../architecture/wifi-link.md).

`fn wifi_link_attach(&self, driver: Arc<dyn WifiLinkDriver>)` — attaches the platform driver. A second call replaces it
and ends the link made with the old one. The platform then reports what it can do with `Able`.

`fn wifi_link_detach(&self)` — detaches the driver; a link that is up or being made ends (the driver still gets `Stop`),
and transfers on it go on over the usual connections. `shutdown` does this.

`fn wifi_link_event(&self, event: WifiLinkEvent)` — hands one platform event to the core. Never blocks. Events that do
not fit the current state are ignored.

```rust
pub trait WifiLinkDriver: Send + Sync + 'static { fn command(&self, cmd: WifiLinkCommand); }   // must not block

pub enum WifiLinkCommand {
    Host { ssid: String, passphrase: String },  // start a network; ends in one Up or one Down
    Join { ssid: String, passphrase: String },  // join it next to the current Wi-Fi; ends in one Up or one Down
    Stop,                                       // stop hosting, or leave. Idempotent, no event
}

pub enum WifiLinkEvent {
    Able { host: bool, join: bool },            // what this device can do right now
    Up { addr: Ipv6Addr, scope: u32 },          // this device's address on the network, and its interface
    Down,                                       // the network is gone, or did not come up
}
```

As with Bluetooth, commands come in order from the core's own task and without locks held, so a driver may call
`wifi_link_event` from inside `command`. Never log a passphrase.

### 5.11 Server: push and mailbox

The built-in server client registers the device, delivers envelopes to offline members' mailboxes, reads this device's
mailbox and sends wake requests, all signed with the device key; the front end does not call the server itself. Its
behaviour is described in [messaging.md](../architecture/messaging.md); the HTTP interface in
[server-api.md](server-api.md).

`async fn set_push_token(&self, push: Option<PushRegistration>) -> Result<()>` — saves (or with `None` / an empty token
clears) the push registration and re-registers in the background. The registration is always saved; without a server
(or with a custom `offline_delivery`) the call then returns `unsupported`, and the saved token is used once a server is
set. Under `Offline` it waits until the policy allows the server. Android: call with `PushRegistration::fcm(token)` on
first start and on token refresh. iOS: call with `PushRegistration::apns(token, bundle_id, sandbox)` on every launch.
Errors: `invalid_argument` (token over 4096 bytes or containing whitespace; an APNs token that is not hex or lacks the
bundle ID), `unsupported`.

`async fn handle_push(&self, payload: &str) -> Result<()>` — handles a push after the app was woken. `payload` is the
FCM data map as JSON: `{"t":"mail"|"wake","from":"<64 hex>","p":"<base64 envelope, optional>"}`. It applies the
embedded envelope at once (new messages appear immediately), dials the sender, and reads the mailbox until empty
(bounded by the request timeout; a failing read is retried in the background, not reported). Errors:
`invalid_argument` (not that shape), `unsupported` (no server).

`fn envelope_open_key(&self) -> Zeroizing<[u8; 32]>` — the X25519 secret that opens envelopes addressed to this device,
for a small separate program that shows a notification without starting a node (the iOS notification service
extension). It is also the Ed25519 signing scalar: whoever has it can sign as this device. Keep it like the device key
(the platform key store); never in files, preferences or logs.

`fn server_status(&self) -> ServerStatus` — state of the built-in client, for a "connected to server / N pending" hint.

`fn ingest_envelope(&self, envelope: &[u8]) -> Result<bool>` — decrypts an envelope addressed to this device and takes in
the roster records and messages inside, each verified on its own. Returns whether anything was new. Duplicates, any
order and overlap with direct connections are safe. The built-in client uses it; front ends rarely need it. Errors:
`crypto` (not for this device, damaged, unknown version, nothing inside verifies), `too_large` (over 16 KiB),
`not_member` (nothing could be taken in because of who sent it).

## 6. Events

```rust
let mut events = node.events();                  // EventStream
while let Some(ev) = events.recv().await { … }  // None after the node is gone; cancel-safe
events.try_recv() -> Option<Event>               // without waiting
events.into_stream()                             // impl Stream<Item = Event> + Send + Unpin
```

Every subscriber receives every event emitted after it subscribed; nothing is replayed. A subscriber that falls more
than `event_capacity` behind receives one `Lagged { missed }` and should re-read everything. Events carry little data;
the query methods are authoritative. In JSON the variant name is the `event` field.

| `event` | Fields | When | Suggested handling |
|---|---|---|---|
| `timeline_changed` | `item: Option<ItemId>` | A message arrived, was sent, deleted or retracted; a file state or a delivery state changed; an export was recorded. `item` is set when one item is concerned (delivery changes of up to 32 items come one by one), `null` for bulk changes. | `item(id)` (`None`: gone), or re-read the timeline and conversations. |
| `circle_changed` | — | A member joined, was removed, left or changed name, platform or relay; this device was removed or left. | Re-read `circle()` and `device()`. |
| `peer_state` | `device, state` | The session with a member came up, went down, or changed between direct, relay and Bluetooth. A drop from direct to a slow link is reported only after 3 s; upgrades and disconnects at once. | Update the connection indicator. |
| `paired` | `device, name` | A pairing this device took part in completed. Emitted once on each of the two devices; other members get `circle_changed`. | "Device added"; the add-device page may close. |
| `ticket_spent` | `kind` (`qr` / `text`) | A code shown here stopped working early: it was used (whatever the outcome) or voided after wrong secrets. Not for expiry or `void_pairing_tickets`. | Show a new code of that kind. |
| `pairing_request` | `request_id, device, name, platform` | A device presented a valid text code and needs this user's consent ([5.3](#53-pairing)). | Ask, then `respond_pairing`. |
| `send_preparing` | `send_id, files_done, files_total, bytes_done, bytes_total` | `send_files` / `send_files_moving` is hashing: once at the start, about 5 per second, once at the end (`done == total`). `send_id` tells concurrent calls apart. No final event if the call fails. | "Preparing to send" progress. |
| `transfer_progress` | `item, state, bytes_done, total, path` | A download on this device: on every state change, about every 200 ms while downloading, once at `done`. `path` is the path of the transfer connection (`offline` while none); at `done` the path of the last bytes. | Progress bar and path indicator. |
| `upload_progress` | `upload_id, item, peer, state, bytes_sent, total, path` | This device serves a file: one at the start (`sending`), about two per second while bytes flow, one at the end (`done`, or `aborted` — the receiver may come back later under a new `upload_id`). | Upload progress; keep-alive decisions with `uploads()`. |
| `relay_confirm_needed` | `item, size, path` | A file above the receiver's limit would travel over a slow link (`path` = `relay` or `bluetooth`). Sent after the path stayed slow for `relay_grace`. Asked once per file; if the slow link changes before an answer, asked again for the new one. | Ask, then `confirm_relay`. |
| `error` | `code, message, item, device` | Background failures: a download failed (`item`), a source file became unavailable, this device was removed (`removed_from_circle`), the server refused a mailbox delivery (`mailbox_full`, `mailbox_forbidden`, `too_large`; `item` is the message and `device` the recipient; reported once per recipient and reason until a delivery succeeds). | Show a localized text for `code`; `message` is English, for logs. |
| `storage_warning` | `total_bytes, volume_free, over_limit, low_space` | After a completed download or a cleanup, when `over_limit` or `low_space` becomes true (again only after it was false). Not at start. | Suggest cleaning up; read `storage_usage()` at start yourself. |
| `lagged` | `missed` | See above. | Re-read all state. |

## 7. Errors

`Error::code() -> ErrorCode`; `ErrorCode::as_str()` is the stable snake_case name to localize from, `ErrorCode::parse()`
reads it back. The `Display` text of `Error` is English and meant for logs only.

| Code | Raised by | Meaning |
|---|---|---|
| `invalid_argument` | any call | A malformed value (the message says which). |
| `invalid_ticket` | `pair` | The string is not a pairing ticket. |
| `ticket_expired` | `pair` | The ticket has expired. |
| `ticket_refused` | `pair` | The issuing device does not accept the ticket. |
| `pairing_rejected` | `pair` | The other user declined. |
| `pairing_timeout` | `pair` | The join request was not answered in time. |
| `pairing_unreachable` | `pair` | The issuing device could not be reached. |
| `pairing_interrupted` | `pair`, `respond_pairing_wait` | The connection broke before pairing finished; nothing changed. |
| `pairing_busy` | `pair` | A device is busy with another pairing; retry shortly. |
| `not_member` | sending, `download`, `ingest_envelope`, items | A device is not a member; for a file, no member can serve it any more. |
| `no_recipients` | sending | Nobody else to send to. |
| `not_found` | many | The item, request or device does not exist. |
| `invalid_state` | several | The operation does not apply to the current state. |
| `data_dir_locked` | `start` | Another process runs a node on this data directory. |
| `too_large` | sending, `rename`, `download`, events, items | A text, name, file count or recipient count is over its limit; a file exceeds `max_file_size`; (event) the server refused an envelope as too large. |
| `source_unavailable` | items, events | The source file changed or was removed on the sender. |
| `hash_mismatch` | items, events | The received file failed verification (after one automatic retry). |
| `insufficient_space` | `download`, `export`, items, events | Not enough free space (with the reserve), or the volume ran full; the partial file is removed. |
| `key_protector` | `start` | The key could not be wrapped or unwrapped, or the key file is damaged. Never replaced silently. |
| `storage` | any | Database failure; at start also an incompatible database layout. |
| `io` | any | File-system failure (a full disk during a download is `insufficient_space`). |
| `network` | several | Cannot bind, cannot connect, connection lost. |
| `protocol` | several | The peer sent invalid data. |
| `crypto` | `ingest_envelope` | Decryption or signature check failed. |
| `unsupported` | `set_push_token`, `handle_push` | No server configured. |
| `shutdown` | any | The node was shut down. |
| `removed_from_circle` | events only | Another member removed this device. |
| `mailbox_full` | events only | The recipient's mailbox is full; retried later, and a direct connection delivers too. |
| `mailbox_forbidden` | events only | The server kept refusing deliveries to a member for `mailbox_refused_report_after` (not registered, or it does not allow this device). Retries continue. |
| `no_source` | — | Defined but not currently emitted. |

## 8. `KeyProtector`

```rust
pub trait KeyProtector: Send + Sync + 'static {
    fn wrap(&self, plain: &[u8]) -> Result<Vec<u8>, String>;     // input: the 32-byte secret
    fn unwrap(&self, wrapped: &[u8]) -> Result<Vec<u8>, String>;  // must return exactly the wrapped bytes
}
```

- The core writes `FBK1` + `wrap(secret)` to `identity.key` and calls `unwrap` at every start. Before the first write it
  checks that the protector round-trips.
- Implementations must be callable from any thread and must never log their input or output. An error string ends up
  in `Error::KeyProtector`.
- A changed protector or a damaged key file makes `start` fail with `key_protector`; the core never silently creates a
  new identity in that case.
- `PlainKeyProtector` (CLI, default) stores the key as is and relies on file permissions: `0600` on Unix; on Windows
  inherited ACL entries are removed and only the current user is granted access (`icacls`). The file is restricted while
  still empty; if that fails, no key is written and the start fails. On Unix a new data directory is created `0700`.
- The app supplies real protectors in its bridge crate: DPAPI on Windows, and a key-encryption key held by the Android
  Keystore or the Apple Keychain elsewhere; see [app.md](../development/app.md).

## 9. Offline delivery

With `NodeConfig::offline_delivery = None` (the normal case) the built-in server client handles registration, mailbox
delivery with retries and batching, mailbox reading, push and wake ([messaging.md](../architecture/messaging.md)). For
tests and experiments a custom transport can replace it:

```rust
pub trait OfflineDelivery: Send + Sync + fmt::Debug + 'static {
    fn deliver(&self, recipient: DeviceId, envelope: Vec<u8>) -> DeliveryFuture<'_, ()>;   // envelope ≤ 16 KiB, sealed for recipient
    fn wake(&self, recipient: DeviceId) -> DeliveryFuture<'_, ()>;
    fn fetch(&self, limit: u32) -> DeliveryFuture<'_, (Vec<MailboxMessage>, bool)>;       // oldest first; bool = more waiting
    fn ack(&self, up_to_id: u64) -> DeliveryFuture<'_, ()>;
    fn register(&self, allow: Vec<DeviceId>, push_token: Option<String>) -> DeliveryFuture<'_, ()>;
}
pub struct MailboxMessage { pub id: u64, pub sender: DeviceId, pub envelope: Vec<u8> }
pub enum DeliveryError { Unavailable, UnknownRecipient, Forbidden, MailboxFull, RateLimited, Transient(String) }
pub struct NoDelivery;   // delivers nothing
```

With a custom implementation the built-in client is off entirely and the node only calls `deliver`: once per new
message and offline recipient, and once per roster change and offline member, one envelope each, with a 30 s timeout,
no retries and no batching. A successful message delivery marks it `sent`. Received envelopes are fed back with
`Node::ingest_envelope`.

## 10. Example

A minimal node that prints a pairing code, sends a text and prints events (needs `serde_json` and Tokio's `signal`
feature):

```rust
use std::time::Duration;
use ferrybeam_core::{Event, Node, NodeConfig, Platform, SendTo, TicketKind};

#[tokio::main]
async fn main() -> ferrybeam_core::Result<()> {
    let node = Node::start(NodeConfig::new("./fb-data", "my-pc", Platform::Cli)).await?;
    let mut events = node.events();                 // subscribe first, then read state
    println!("device {}", node.device()?.id);
    println!("{}", node.create_pairing_ticket(TicketKind::Text).await?);
    // Using another device's code instead: node.pair("ferrybeam:pair:…").await?;

    let sent = node.send_text("hello", SendTo::All).ok();   // Err(NoRecipients) while alone

    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(Event::PairingRequest { request_id, name, .. }) => {
                    println!("{name} asks to join");
                    node.respond_pairing(request_id, true)?;
                }
                Some(Event::Paired { name, .. }) => println!("paired with {name}"),
                Some(Event::TimelineChanged { item: Some(id) }) => {
                    if let Some(item) = node.item(id)? {
                        println!("{}", serde_json::to_string(&item).unwrap());
                    }
                }
                Some(Event::RelayConfirmNeeded { item, .. }) => node.confirm_relay(item, true)?,
                Some(other) => println!("{}", serde_json::to_string(&other).unwrap()),
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    if let Some(id) = sent {
        node.wait_delivered(vec![id], Duration::from_secs(5)).await;
    }
    node.shutdown().await;
    Ok(())
}
```

## 11. Notes for front ends

- **Bridges.** Start with `Node::start_shared` and keep the `Arc<Node>` as an opaque object; native code on Android uses
  `start_shared_blocking` to get the same instance. Forward events from one task (`while let Some(ev) =
  events.recv().await`) and treat `Lagged` as "refresh everything". Synchronous methods can run on any worker thread;
  `async` ones can be wrapped with `node.block_on(..)` on threads outside a runtime.
- **Localization.** `Error::code()`, `Event::Error.code` and `FileItem.error_code` share one set of stable codes.
- **Android.** Call `network_changed()` from the connectivity callback; mDNS needs a multicast lock. Received files stay
  in the data directory: save them to MediaStore yourself, then call `mark_exported`. On an FCM message, get the node
  with `start_shared_blocking` and pass the data map as a JSON object to `handle_push`, blocking until it returns within
  FCM's processing time.
- **iOS.** Register the APNs token with `set_push_token` on every launch. Mailbox pushes are shown by the notification
  service extension using `envelope_open_key`; the app does not call `handle_push` while suspended and syncs when it
  returns to the foreground.
- **Product rules.** One good default everywhere; never ask on first launch; technical options (relay, server, policy)
  belong under "Advanced settings"; the slow-link rule is on the settings page in plain words ("When the connection
  is slow"). See [app.md](../development/app.md) and
  [platform-notes.md](../development/platform-notes.md).
