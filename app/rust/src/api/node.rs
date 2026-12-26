//! The `Node` facade of `ferrybeam-core`, as Dart sees it.
//!
//! Everything here is a thin mapping: core types become plain structs whose
//! enum-like fields are the core's stable snake_case names (`"direct"`,
//! `"need_relay_confirm"`, `"invalid_ticket"` ...), so the Dart side maps
//! them with a `switch` and can be unit-tested without the native library.
//! See docs/reference/core-api.md for the semantics of each call.
//!
//! The node is the process-wide shared instance (`Node::start_shared`): the
//! Dart UI, and later the Android foreground service / push handler, all get
//! the same `Arc<Node>` for the same data directory.

use std::{
    future::Future,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
};

use ferrybeam_core::{
    self as core, DeviceId, Event, ItemContent, ItemId, Node, NodeConfig, Platform, RelayChoice,
    RelayPolicy, Scope, SendTo, Settings,
};
use flutter_rust_bridge::frb;

use crate::{diag, frb_generated::StreamSink, keys, runtime::runtime};

// ------------------------------------------------------------------- types

/// Error of any call. `code` is the core's stable error code
/// (docs/reference/core-api.md, "Errors"); `message` is English, for logs only.
#[derive(Debug, Clone)]
pub struct FbError {
    pub code: String,
    pub message: String,
}

impl From<core::Error> for FbError {
    fn from(e: core::Error) -> Self {
        FbError {
            code: e.code().as_str().to_string(),
            message: e.to_string(),
        }
    }
}

impl FbError {
    fn new(code: &str, message: impl Into<String>) -> Self {
        FbError {
            code: code.to_string(),
            message: message.into(),
        }
    }
}

/// Arguments of `FbNode.start`.
pub struct FbConfig {
    pub data_dir: String,
    /// Used on first start only.
    pub device_name: String,
    /// `windows` / `android` / ...
    pub platform: String,
    /// Android: 32-byte key-encryption key unwrapped from the Keystore by
    /// Kotlin. Ignored on Windows (DPAPI is used there). `None` elsewhere
    /// falls back to the core's plain, permission-protected key file.
    pub key_encryption_key: Option<Vec<u8>>,
    pub enable_mdns: bool,
    /// Extra log directives (`target=level,...`), e.g. `iroh=debug` for
    /// path-selection logs; the core's quiet directives always apply. The
    /// log is always written to `<data_dir>/logs/` (see [`read_log`]).
    pub log_directives: Option<String>,
    /// `NodeConfig::official_services`: `false` in builds with test hooks,
    /// which must never touch FerryBeam's official relay or server.
    pub official_services: bool,
    /// `NodeConfig::enable_ble`: Bluetooth links are used once the platform
    /// attaches its driver (`FbNode::ble_attach`).
    pub enable_ble: bool,
    /// `Tuning::shared_relay_file_cap`: the largest file that may travel
    /// over a shared relay (official / iroh public), in bytes. `None` keeps
    /// the core's default (100 MiB).
    pub shared_relay_file_cap: Option<i64>,
}

/// `ItemId { author, seq }`.
#[derive(Debug, Clone)]
pub struct FbItemId {
    pub author: String,
    pub seq: i64,
}

pub struct FbDevice {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub relay_url: Option<String>,
    pub direct_addrs: Vec<String>,
}

pub struct FbMember {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub relay_url: Option<String>,
    pub is_self: bool,
    /// `offline` / `relay` / `bluetooth` / `direct`.
    pub state: String,
    pub in_sync: bool,
    /// Round-trip time of the current path; `None` while offline.
    pub rtt_ms: Option<u32>,
}

pub struct FbCircle {
    pub members: Vec<FbMember>,
}

pub struct FbSettings {
    /// `default` / `offline`.
    pub relay_policy: String,
    /// `SlowFiles::as_stored`: the number of bytes above which files ask
    /// before a slow line, `unlimited` or `never`.
    pub slow_files: String,
    pub auto_download_limit: Option<i64>,
    /// `official` (nothing chosen) / `iroh_public` / `custom`.
    pub relay: String,
    /// The relay url for `custom`; `None` otherwise.
    pub relay_url: Option<String>,
    /// `None` = the official server.
    pub server_url: Option<String>,
}

pub struct FbPairingRequest {
    pub request_id: i64,
    pub device: String,
    pub name: String,
    pub platform: String,
}

pub struct FbFile {
    pub name: String,
    pub size: i64,
    pub mime: String,
    pub batch_id: Option<String>,
    pub rel_path: Option<String>,
    /// `FileState::as_str()`.
    pub state: String,
    pub bytes_done: i64,
    /// `Local`: the source; `Done`: this device's copy. Files FerryBeam
    /// keeps are resolved against the current data directory: preview this.
    pub local_path: Option<String>,
    /// `local_path` is kept by FerryBeam (inside the data directory): it can
    /// be exported and cleaned up. `false`: a desktop file sent in place.
    pub internal: bool,
    /// When the kept copy appeared (Unix ms).
    pub stored_at_ms: Option<i64>,
    /// When the file was last exported (Unix ms).
    pub exported_at_ms: Option<i64>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    /// `offline` / `relay` / `bluetooth` / `direct`.
    pub path: String,
    /// Downloads finished on this device: the path the bytes came over
    /// (`direct` / `relay` / `bluetooth`), persisted by the core. `None` otherwise.
    pub done_path: Option<String>,
}

/// Whom a message goes to (`SendTo`).
pub enum FbSendTo {
    /// Every other member at the moment of sending.
    All,
    /// These devices (ids), each another member.
    Devices { devices: Vec<String> },
}

/// Which messages `timeline` returns (`Scope`).
pub enum FbScope {
    /// Every message this device holds.
    Everything,
    /// The "all devices" conversation.
    All,
    /// The conversation with `device`.
    With { device: String },
}

/// A device a message was sent to (`Recipient`).
pub struct FbRecipient {
    pub device: String,
    /// Current name while a member, otherwise the last one seen.
    pub name: String,
    /// `windows` / `android` / ...; `None` when never seen.
    pub platform: Option<String>,
    pub is_self: bool,
}

/// How far one of this device's messages got to one recipient (`Delivery`).
pub struct FbDelivery {
    pub device: String,
    /// `waiting` / `mailed` / `delivered` / `fetched` / `expired` /
    /// `cancelled` / `refused`.
    pub state: String,
    /// Unix ms of the last change.
    pub updated_ms: i64,
}

/// An entry of the conversation list (`Conversation`).
pub struct FbConversation {
    /// `All` or `With`.
    pub scope: FbScope,
    /// The device's name; empty for `All`.
    pub name: String,
    /// The device's platform; `None` for `All`.
    pub platform: Option<String>,
    /// The device is a member now (always true for `All`).
    pub is_member: bool,
    /// Pinned to the top on this device.
    pub pinned: bool,
    pub last: Option<FbItem>,
}

/// A file this device is serving to another device (`Node::uploads`).
pub struct FbUpload {
    pub upload_id: i64,
    pub item: FbItemId,
    pub peer: String,
    pub bytes_sent: i64,
    pub total: i64,
    pub path: String,
}

/// A message; exactly one of `text` and `file` is set.
pub struct FbItem {
    pub id: FbItemId,
    pub timestamp_ms: i64,
    /// The full stamp (sort key with the author).
    pub hlc: i64,
    pub author_name: String,
    pub is_mine: bool,
    /// The author chose "all devices".
    pub to_all: bool,
    /// Every device it was sent to (this one included when it was).
    pub recipients: Vec<FbRecipient>,
    /// This device's own messages: the state per recipient, in the order of
    /// `recipients`. Empty for received ones.
    pub deliveries: Vec<FbDelivery>,
    pub text: Option<String>,
    pub file: Option<FbFile>,
}

pub enum FbEvent {
    /// First item of every event stream: the subscription exists, so state
    /// read from now on cannot miss a change.
    Subscribed,
    TimelineChanged {
        item: Option<FbItemId>,
    },
    CircleChanged,
    /// `send_files` is hashing its files; the entries appear when it is done.
    SendPreparing {
        send_id: i64,
        files_done: i64,
        files_total: i64,
        bytes_done: i64,
        bytes_total: i64,
    },
    TransferProgress {
        item: FbItemId,
        state: String,
        bytes_done: i64,
        total: i64,
        path: String,
    },
    PeerState {
        device: String,
        state: String,
    },
    /// A pairing this device took part in is complete (sent on both
    /// devices, whichever of them used the other's code).
    Paired {
        device: String,
        name: String,
    },
    /// A code this device showed was used up (or voided after wrong
    /// secrets): the page that shows it makes a new one. `qr`: which code.
    TicketSpent {
        qr: bool,
    },
    PairingRequest {
        request: FbPairingRequest,
    },
    RelayConfirmNeeded {
        item: FbItemId,
        size: i64,
        /// The slow line the file would use: `relay` / `bluetooth`.
        path: String,
    },
    /// This device serves a file: `sending` / `done` / `aborted`.
    UploadProgress {
        upload_id: i64,
        item: FbItemId,
        peer: String,
        state: String,
        bytes_sent: i64,
        total: i64,
        path: String,
    },
    Error {
        code: String,
        message: String,
        item: Option<FbItemId>,
        /// The device it is about (the recipient for mailbox errors).
        device: Option<String>,
    },
    /// FerryBeam uses more than 5 GB, or the device has less than 10% free
    /// (sent when a condition becomes true; read `storage_usage` at start).
    StorageWarning {
        total_bytes: i64,
        volume_free: Option<i64>,
        over_limit: bool,
        low_space: bool,
    },
    Lagged {
        missed: i64,
    },
}

/// `BleCommand`: what the core asks the platform's Bluetooth side to do
/// (docs/architecture/bluetooth.md). Comes out of the `ble_attach` stream.
pub enum FbBleCommand {
    /// Advertise; with `scan`, also scan and connect (`scan: false`:
    /// advertise only, links stay). Idempotent.
    Start { scan: bool },
    /// Stop advertising and scanning; links stay. Idempotent.
    Stop,
    /// Queue one chunk on `link`.
    Send { link: u32, data: Vec<u8> },
    /// Close `link`; with `ban`, stay away from that advertiser for a while.
    Disconnect { link: u32, ban: bool },
}

/// `WifiLinkCommand`: what the core asks the platform's Wi-Fi link side to do
/// (docs/architecture/wifi-link.md). Comes out of the `wifi_link_attach`
/// stream. Never log one: it holds the network's passphrase.
pub enum FbWifiLinkCommand {
    /// Start a network and admit whoever connects with the passphrase.
    Host { ssid: String, passphrase: String },
    /// Connect to that network, next to the current Wi-Fi connection.
    Join { ssid: String, passphrase: String },
    /// Stop hosting, or leave. Idempotent.
    Stop,
}

/// `Node::storage_usage`.
pub struct FbStorageUsage {
    pub received_files: i64,
    pub received_bytes: i64,
    pub sent_files: i64,
    pub sent_bytes: i64,
    /// Of the two kinds above, the files that were exported.
    pub exported_files: i64,
    pub exported_bytes: i64,
    pub partial_bytes: i64,
    /// Everything in the data directory (database included).
    pub total_bytes: i64,
    pub volume_free: Option<i64>,
    pub volume_total: Option<i64>,
    /// Above 5 GB.
    pub over_limit: bool,
    /// Less than 10% of the volume free.
    pub low_space: bool,
}

/// Result of `delete_stored` / `cleanup`.
pub struct FbCleanupReport {
    pub files: i64,
    pub bytes: i64,
    /// Skipped: being transferred.
    pub busy: i64,
    /// Skipped: sent by this device and not fetched by every member yet.
    pub kept_for_peers: i64,
}

/// Platform default directories. `None` where the platform layer decides
/// (Android, macOS and iOS: the native side knows them).
pub struct FbDirs {
    pub data_dir: Option<String>,
}

// ------------------------------------------------------------- conversions

fn item_id(id: ItemId) -> FbItemId {
    FbItemId {
        author: id.author.to_string(),
        seq: id.seq as i64,
    }
}

fn parse_item(id: &FbItemId) -> Result<ItemId, FbError> {
    Ok(ItemId {
        author: id.author.parse()?,
        seq: u64::try_from(id.seq)
            .map_err(|_| FbError::new("invalid_argument", "negative sequence number"))?,
    })
}

fn to_i64(v: u64) -> i64 {
    v.min(i64::MAX as u64) as i64
}

fn report(r: core::CleanupReport) -> FbCleanupReport {
    FbCleanupReport {
        files: to_i64(r.files),
        bytes: to_i64(r.bytes),
        busy: to_i64(r.busy),
        kept_for_peers: to_i64(r.kept_for_peers),
    }
}

fn parse_items(ids: &[FbItemId]) -> Result<Vec<ItemId>, FbError> {
    ids.iter().map(parse_item).collect()
}

fn path_string(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

fn device(d: core::DeviceInfo) -> FbDevice {
    FbDevice {
        id: d.id.to_string(),
        name: d.name,
        platform: d.platform.as_str().to_string(),
        relay_url: d.relay_url,
        direct_addrs: d.direct_addrs,
    }
}

fn circle(c: core::Circle) -> FbCircle {
    FbCircle {
        members: c
            .members
            .into_iter()
            .map(|m| FbMember {
                id: m.id.to_string(),
                name: m.name,
                platform: m.platform.as_str().to_string(),
                relay_url: m.relay_url,
                is_self: m.is_self,
                state: m.state.as_str().to_string(),
                in_sync: m.in_sync,
                rtt_ms: m.rtt_ms,
            })
            .collect(),
    }
}

fn settings(s: Settings) -> FbSettings {
    FbSettings {
        relay_policy: s.relay_policy.as_str().to_string(),
        slow_files: s.slow_files.as_stored(),
        auto_download_limit: s.auto_download_limit.map(|v| v.min(i64::MAX as u64) as i64),
        relay: match &s.relay {
            RelayChoice::Official => "official",
            RelayChoice::IrohPublic => "iroh_public",
            RelayChoice::Custom(_) => "custom",
        }
        .to_string(),
        relay_url: match s.relay {
            RelayChoice::Custom(url) => Some(url),
            _ => None,
        },
        server_url: s.server_url,
    }
}

fn pairing(r: core::PairingRequestInfo) -> FbPairingRequest {
    FbPairingRequest {
        request_id: r.request_id as i64,
        device: r.device.to_string(),
        name: r.name,
        platform: r.platform.as_str().to_string(),
    }
}

fn parse_device(id: &str) -> Result<DeviceId, FbError> {
    Ok(id.parse()?)
}

fn send_to(to: FbSendTo) -> Result<SendTo, FbError> {
    Ok(match to {
        FbSendTo::All => SendTo::All,
        FbSendTo::Devices { devices } => SendTo::Devices(
            devices
                .iter()
                .map(|d| parse_device(d))
                .collect::<Result<_, _>>()?,
        ),
    })
}

fn scope_in(scope: FbScope) -> Result<Scope, FbError> {
    Ok(match scope {
        FbScope::Everything => Scope::Everything,
        FbScope::All => Scope::All,
        FbScope::With { device } => Scope::With(parse_device(&device)?),
    })
}

fn scope_out(scope: Scope) -> FbScope {
    match scope {
        Scope::Everything => FbScope::Everything,
        Scope::All => FbScope::All,
        Scope::With(device) => FbScope::With {
            device: device.to_string(),
        },
    }
}

fn conversation(c: core::Conversation) -> FbConversation {
    FbConversation {
        scope: scope_out(c.scope),
        name: c.name,
        platform: c.platform.map(|p| p.as_str().to_string()),
        is_member: c.is_member,
        pinned: c.pinned,
        last: c.last.map(item),
    }
}

fn item(i: core::TimelineItem) -> FbItem {
    let (text, file) = match i.content {
        ItemContent::Text { text } => (Some(text), None),
        ItemContent::File(f) => (
            None,
            Some(FbFile {
                name: f.name,
                size: f.size as i64,
                mime: f.mime,
                batch_id: f.batch_id,
                rel_path: f.rel_path,
                state: f.state.as_str().to_string(),
                bytes_done: f.bytes_done as i64,
                local_path: f.local_path.as_deref().map(path_string),
                internal: f.internal,
                stored_at_ms: f.stored_at_ms.map(to_i64),
                exported_at_ms: f.exported_at_ms.map(to_i64),
                error: f.error,
                error_code: f.error_code.map(|c| c.as_str().to_string()),
                path: f.path.as_str().to_string(),
                done_path: f.done_path.map(|p| p.as_str().to_string()),
            }),
        ),
    };
    FbItem {
        id: item_id(i.id),
        timestamp_ms: to_i64(i.timestamp_ms),
        hlc: to_i64(i.hlc),
        author_name: i.author_name,
        is_mine: i.is_mine,
        to_all: i.to_all,
        recipients: i
            .recipients
            .into_iter()
            .map(|r| FbRecipient {
                device: r.device.to_string(),
                name: r.name,
                platform: r.platform.map(|p| p.as_str().to_string()),
                is_self: r.is_self,
            })
            .collect(),
        deliveries: i
            .deliveries
            .into_iter()
            .map(|d| FbDelivery {
                device: d.device.to_string(),
                state: d.state.as_str().to_string(),
                updated_ms: to_i64(d.updated_ms),
            })
            .collect(),
        text,
        file,
    }
}

fn event(e: Event) -> FbEvent {
    match e {
        Event::TimelineChanged { item } => FbEvent::TimelineChanged {
            item: item.map(item_id),
        },
        Event::CircleChanged => FbEvent::CircleChanged,
        Event::SendPreparing {
            send_id,
            files_done,
            files_total,
            bytes_done,
            bytes_total,
        } => FbEvent::SendPreparing {
            send_id: send_id as i64,
            files_done: files_done as i64,
            files_total: files_total as i64,
            bytes_done: bytes_done as i64,
            bytes_total: bytes_total as i64,
        },
        Event::TransferProgress {
            item,
            state,
            bytes_done,
            total,
            path,
        } => FbEvent::TransferProgress {
            item: item_id(item),
            state: state.as_str().to_string(),
            bytes_done: bytes_done as i64,
            total: total as i64,
            path: path.as_str().to_string(),
        },
        Event::PeerState { device, state } => FbEvent::PeerState {
            device: device.to_string(),
            state: state.as_str().to_string(),
        },
        Event::Paired { device, name } => FbEvent::Paired {
            device: device.to_string(),
            name,
        },
        Event::TicketSpent { kind } => FbEvent::TicketSpent {
            qr: kind == core::TicketKind::Qr,
        },
        Event::PairingRequest {
            request_id,
            device,
            name,
            platform,
        } => FbEvent::PairingRequest {
            request: FbPairingRequest {
                request_id: request_id as i64,
                device: device.to_string(),
                name,
                platform: platform.as_str().to_string(),
            },
        },
        Event::RelayConfirmNeeded { item, size, path } => FbEvent::RelayConfirmNeeded {
            item: item_id(item),
            size: size as i64,
            path: path.as_str().to_string(),
        },
        Event::UploadProgress {
            upload_id,
            item,
            peer,
            state,
            bytes_sent,
            total,
            path,
        } => FbEvent::UploadProgress {
            upload_id: upload_id as i64,
            item: item_id(item),
            peer: peer.to_string(),
            state: upload_state(state).to_string(),
            bytes_sent: bytes_sent as i64,
            total: total as i64,
            path: path.as_str().to_string(),
        },
        Event::Error {
            code,
            message,
            item,
            device,
        } => FbEvent::Error {
            code: code.as_str().to_string(),
            message,
            item: item.map(item_id),
            device: device.map(|d| d.to_string()),
        },
        Event::StorageWarning {
            total_bytes,
            volume_free,
            over_limit,
            low_space,
        } => FbEvent::StorageWarning {
            total_bytes: to_i64(total_bytes),
            volume_free: volume_free.map(to_i64),
            over_limit,
            low_space,
        },
        Event::Lagged { missed } => FbEvent::Lagged {
            missed: missed as i64,
        },
    }
}

fn upload_state(s: core::UploadState) -> &'static str {
    match s {
        core::UploadState::Sending => "sending",
        core::UploadState::Done => "done",
        core::UploadState::Aborted => "aborted",
    }
}

// ---------------------------------------------------------------- registry

/// Every node started through the bridge, so JNI callbacks
/// (`networkChanged`) can reach them without a handle.
fn registry() -> &'static Mutex<Vec<Weak<Node>>> {
    static NODES: Mutex<Vec<Weak<Node>>> = Mutex::new(Vec::new());
    &NODES
}

fn register(node: &Arc<Node>) {
    if let Ok(mut nodes) = registry().lock() {
        nodes.retain(|w| w.strong_count() > 0);
        if !nodes
            .iter()
            .any(|w| std::ptr::eq(w.as_ptr(), Arc::as_ptr(node)))
        {
            nodes.push(Arc::downgrade(node));
        }
    }
}

/// Nodes started in this process that are still alive.
#[allow(dead_code)]
pub(crate) fn live_nodes() -> Vec<Arc<Node>> {
    registry()
        .lock()
        .map(|nodes| nodes.iter().filter_map(Weak::upgrade).collect())
        .unwrap_or_default()
}

/// Runs a future on the bridge's own runtime (see runtime.rs): the core's
/// async methods expect a Tokio context, which FRB's executor need not be.
async fn on_rt<F, T>(future: F) -> Result<T, FbError>
where
    F: Future<Output = Result<T, FbError>> + Send + 'static,
    T: Send + 'static,
{
    runtime()
        .spawn(future)
        .await
        .map_err(|e| FbError::new("invalid_state", format!("bridge task failed: {e}")))?
}

// -------------------------------------------------------------------- node

/// Handle to the shared `Node`.
#[frb(opaque)]
pub struct FbNode {
    node: Arc<Node>,
}

impl FbNode {
    /// `Node::start_shared`: idempotent per data directory.
    pub async fn start(config: FbConfig) -> Result<FbNode, FbError> {
        // Linux: nothing native creates the data directory first, and the log
        // directory inside it is opened before the core makes the data
        // directory owner-only, so it is made owner-only here. An existing
        // directory is left as it is; a failure is the core's to report.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::DirBuilderExt;
            let _ = std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&config.data_dir);
        }
        diag::install();
        diag::configure(config.log_directives.as_deref(), &config.data_dir);
        let mut cfg = NodeConfig::new(
            &config.data_dir,
            config.device_name,
            Platform::parse_lossy(&config.platform),
        );
        let protector = keys::protector(config.key_encryption_key)?;
        cfg.key_protector = protector.inner.clone();
        cfg.enable_mdns = config.enable_mdns;
        // iOS: the router port-mapping probe would raise the local network
        // permission prompt at first launch, before anything is paired.
        cfg.enable_portmapper = !cfg!(target_os = "ios");
        cfg.official_services = config.official_services;
        cfg.enable_ble = config.enable_ble;
        // Only a value replaces the core's default cap; absent keeps it.
        if let Some(cap) = config.shared_relay_file_cap {
            cfg.tuning.shared_relay_file_cap = Some(cap.max(0) as u64);
        }
        let node = Node::start_shared(cfg)
            .await
            .map_err(|e| protector.map_start_error(e.into()))?;
        register(&node);
        Ok(FbNode { node })
    }

    /// Subscribes to `node.events()`. The first item is always
    /// `FbEvent::Subscribed`; the forwarding task ends when the node shuts
    /// down or Dart stops listening.
    pub fn events(&self, sink: StreamSink<FbEvent>) {
        let mut events = self.node.events();
        if sink.add(FbEvent::Subscribed).is_err() {
            return;
        }
        runtime().spawn(async move {
            while let Some(e) = events.recv().await {
                if sink.add(event(e)).is_err() {
                    break;
                }
            }
        });
    }

    // Bluetooth (docs/architecture/bluetooth.md) ----------------------------

    /// `Node::ble_attach`: the platform's Bluetooth side is ready. The core's
    /// commands arrive on this stream from now on. A second call replaces
    /// the first (the old stream closes, every link is forgotten).
    pub fn ble_attach(&self, sink: StreamSink<FbBleCommand>) {
        // Linux: the native layer asks the core who is behind a link before
        // it lets the system pair with that device (ble_linux.rs, "Pairing").
        #[cfg(target_os = "linux")]
        {
            let node = Arc::downgrade(&self.node);
            crate::ble_linux::set_member_check(Some(Arc::new(move |link| {
                node.upgrade().is_some_and(|n| n.ble_link_member(link))
            })));
        }
        self.node.ble_attach(crate::ble::driver(sink));
    }

    /// `Node::ble_detach`: no more commands; every link is forgotten.
    #[frb(sync)]
    pub fn ble_detach(&self) {
        #[cfg(target_os = "linux")]
        crate::ble_linux::set_member_check(None);
        self.node.ble_detach();
    }

    /// Bluetooth became usable or unusable (`false`: every link is gone).
    #[frb(sync)]
    pub fn ble_adapter(&self, on: bool) {
        self.node.ble_event(core::BleEvent::Adapter { on });
    }

    #[frb(sync)]
    pub fn ble_link_up(&self, link: u32, central: bool, max_chunk: u16) {
        self.node.ble_event(core::BleEvent::LinkUp {
            link,
            central,
            max_chunk,
        });
    }

    #[frb(sync)]
    pub fn ble_link_down(&self, link: u32) {
        self.node.ble_event(core::BleEvent::LinkDown { link });
    }

    #[frb(sync)]
    pub fn ble_chunk(&self, link: u32, data: Vec<u8>) {
        self.node.ble_event(core::BleEvent::Chunk { link, data });
    }

    #[frb(sync)]
    pub fn ble_sent(&self, link: u32, count: u32) {
        self.node.ble_event(core::BleEvent::Sent { link, count });
    }

    // Wi-Fi link (docs/architecture/wifi-link.md) ---------------------------

    /// `Node::wifi_link_attach`: the platform can start or join a temporary
    /// Wi-Fi network. The core's commands arrive on this stream from now on.
    /// Synchronous, so that the first `wifi_link_able` cannot overtake it.
    #[frb(sync)]
    pub fn wifi_link_attach(&self, sink: StreamSink<FbWifiLinkCommand>) {
        self.node.wifi_link_attach(crate::wifi_link::driver(sink));
    }

    /// `Node::wifi_link_detach`: no more commands.
    #[frb(sync)]
    pub fn wifi_link_detach(&self) {
        self.node.wifi_link_detach();
    }

    /// What this device can do right now.
    #[frb(sync)]
    pub fn wifi_link_able(&self, host: bool, join: bool) {
        self.node
            .wifi_link_event(core::WifiLinkEvent::Able { host, join });
    }

    /// The network is up. `addr`: the 16 bytes of this device's IPv6
    /// link-local address on it; `scope`: the interface number.
    #[frb(sync)]
    pub fn wifi_link_up(&self, addr: Vec<u8>, scope: u32) {
        let event = match <[u8; 16]>::try_from(addr) {
            Ok(addr) => core::WifiLinkEvent::Up {
                addr: addr.into(),
                scope,
            },
            // A network without a usable address is no network.
            Err(_) => core::WifiLinkEvent::Down,
        };
        self.node.wifi_link_event(event);
    }

    /// The network is gone, or the last `Host` or `Join` did not succeed.
    #[frb(sync)]
    pub fn wifi_link_down(&self) {
        self.node.wifi_link_event(core::WifiLinkEvent::Down);
    }

    /// `Node::relay_connected`: connected to the relay right now.
    pub fn relay_connected(&self) -> bool {
        self.node.relay_connected()
    }

    pub fn device(&self) -> Result<FbDevice, FbError> {
        Ok(device(self.node.device()?))
    }

    pub fn circle(&self) -> Result<FbCircle, FbError> {
        Ok(circle(self.node.circle()?))
    }

    /// A new pairing ticket: `qr` for the one shown as a QR code (lives a
    /// minute, the page replaces it every half minute), otherwise the one
    /// passed on as text (ten minutes).
    ///
    /// Runs on a flutter_rust_bridge worker thread (not inside a runtime),
    /// so blocking is fine; it waits a few seconds at most for the relay
    /// right after start-up (see `Node::create_pairing_ticket`).
    pub fn create_pairing_ticket(&self, qr: bool) -> Result<String, FbError> {
        let kind = if qr {
            core::TicketKind::Qr
        } else {
            core::TicketKind::Text
        };
        Ok(self.node.block_on(self.node.create_pairing_ticket(kind))?)
    }

    /// Voids the tickets that were not used (the page that showed them was
    /// closed).
    pub fn void_pairing_tickets(&self) {
        self.node.void_pairing_tickets();
    }

    /// Pairs with the device whose code was scanned or pasted. Which of the
    /// two moves to the other's devices is worked out by the core.
    pub async fn pair(&self, ticket: String) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move { Ok(node.pair(&ticket).await?) }).await
    }

    pub fn pending_pairing_requests(&self) -> Vec<FbPairingRequest> {
        self.node
            .pending_pairing_requests()
            .into_iter()
            .map(pairing)
            .collect()
    }

    /// `respond_pairing_wait`: returns once the joining device has adopted
    /// the circle (or with `pairing_interrupted` when it did not).
    pub async fn respond_pairing(&self, request_id: i64, accept: bool) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move { Ok(node.respond_pairing_wait(request_id as u64, accept).await?) }).await
    }

    /// Files this device is serving right now (re-readable upload state).
    pub fn uploads(&self) -> Vec<FbUpload> {
        self.node
            .uploads()
            .into_iter()
            .map(|u| FbUpload {
                upload_id: u.upload_id as i64,
                item: item_id(u.item),
                peer: u.peer.to_string(),
                bytes_sent: u.bytes_sent as i64,
                total: u.total as i64,
                path: u.path.as_str().to_string(),
            })
            .collect()
    }

    pub async fn remove_member(&self, device_id: String) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move { Ok(node.remove_member(device_id.parse()?).await?) }).await
    }

    pub async fn leave_circle(&self) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move { Ok(node.leave_circle().await?) }).await
    }

    pub fn rename(&self, name: String) -> Result<(), FbError> {
        Ok(self.node.rename(&name)?)
    }

    pub fn send_text(&self, text: String, to: FbSendTo) -> Result<FbItemId, FbError> {
        Ok(item_id(self.node.send_text(&text, send_to(to)?)?))
    }

    /// Desktop: the files are referenced where they are.
    pub async fn send_files(
        &self,
        paths: Vec<String>,
        to: FbSendTo,
    ) -> Result<Vec<FbItemId>, FbError> {
        let to = send_to(to)?;
        let node = self.node.clone();
        on_rt(async move {
            let ids = node
                .send_files(paths.into_iter().map(PathBuf::from).collect(), to)
                .await?;
            Ok(ids.into_iter().map(item_id).collect())
        })
        .await
    }

    /// Phones: moves the files (the app's temporary copies of what the user
    /// picked) into FerryBeam and sends them from there. The originals are
    /// gone afterwards. Desktop: use `send_files`.
    pub async fn send_files_moving(
        &self,
        paths: Vec<String>,
        to: FbSendTo,
    ) -> Result<Vec<FbItemId>, FbError> {
        let to = send_to(to)?;
        let node = self.node.clone();
        on_rt(async move {
            let ids = node
                .send_files_moving(paths.into_iter().map(PathBuf::from).collect(), to)
                .await?;
            Ok(ids.into_iter().map(item_id).collect())
        })
        .await
    }

    /// Copies the files into `dest_dir` (never replacing anything) and
    /// records the export; returns the new paths in order.
    pub async fn export(
        &self,
        ids: Vec<FbItemId>,
        dest_dir: String,
    ) -> Result<Vec<String>, FbError> {
        let ids = parse_items(&ids)?;
        let node = self.node.clone();
        on_rt(async move {
            let paths = node.export(ids, PathBuf::from(dest_dir)).await?;
            Ok(paths.iter().map(|p| path_string(p)).collect())
        })
        .await
    }

    /// The app saved these files elsewhere itself (MediaStore, the iOS
    /// export sheet, Photos).
    pub fn mark_exported(&self, ids: Vec<FbItemId>) -> Result<(), FbError> {
        Ok(self.node.mark_exported(parse_items(&ids)?)?)
    }

    /// "Delete from FerryBeam": removes the kept copies; entries stay.
    pub fn delete_stored(&self, ids: Vec<FbItemId>) -> Result<FbCleanupReport, FbError> {
        Ok(report(self.node.delete_stored(parse_items(&ids)?)?))
    }

    /// Cleanup by rule: `older_than_secs` (kept for at least that long) and
    /// / or `exported_only`. `dry_run` only counts.
    pub fn cleanup(
        &self,
        older_than_secs: Option<i64>,
        exported_only: bool,
        dry_run: bool,
    ) -> Result<FbCleanupReport, FbError> {
        let rule = core::CleanupRule {
            older_than: older_than_secs.map(|s| std::time::Duration::from_secs(s.max(0) as u64)),
            exported_only,
        };
        Ok(report(self.node.cleanup(rule, dry_run)?))
    }

    /// Space used by FerryBeam (walks the data directory; not per frame).
    pub fn storage_usage(&self) -> Result<FbStorageUsage, FbError> {
        let u = self.node.storage_usage()?;
        Ok(FbStorageUsage {
            received_files: to_i64(u.received_files),
            received_bytes: to_i64(u.received_bytes),
            sent_files: to_i64(u.sent_files),
            sent_bytes: to_i64(u.sent_bytes),
            exported_files: to_i64(u.exported_files),
            exported_bytes: to_i64(u.exported_bytes),
            partial_bytes: to_i64(u.partial_bytes),
            total_bytes: to_i64(u.total_bytes),
            volume_free: u.volume_free.map(to_i64),
            volume_total: u.volume_total.map(to_i64),
            over_limit: u.over_limit,
            low_space: u.low_space,
        })
    }

    /// Newest first; strictly older than `before` when given.
    pub fn timeline(
        &self,
        scope: FbScope,
        before: Option<FbItemId>,
        limit: i32,
    ) -> Result<Vec<FbItem>, FbError> {
        let before = before.as_ref().map(parse_item).transpose()?;
        let items = self
            .node
            .timeline(scope_in(scope)?, before, limit.max(1) as usize)?;
        Ok(items.into_iter().map(item).collect())
    }

    /// The conversation list, in the order to show it.
    pub fn conversations(&self) -> Result<Vec<FbConversation>, FbError> {
        Ok(self
            .node
            .conversations()?
            .into_iter()
            .map(conversation)
            .collect())
    }

    /// Pins a conversation to the top of the list on this device, or
    /// unpins it.
    pub fn set_pinned(&self, scope: FbScope, pinned: bool) -> Result<(), FbError> {
        Ok(self.node.set_pinned(scope_in(scope)?, pinned)?)
    }

    pub fn item(&self, id: FbItemId) -> Result<Option<FbItem>, FbError> {
        Ok(self.node.item(parse_item(&id)?)?.map(item))
    }

    pub fn download(&self, id: FbItemId) -> Result<(), FbError> {
        Ok(self.node.download(parse_item(&id)?)?)
    }

    pub fn cancel(&self, id: FbItemId) -> Result<(), FbError> {
        Ok(self.node.cancel(parse_item(&id)?)?)
    }

    /// Answers "send this file over the slow line?" once for the file:
    /// a yes holds for every slow line (`Node::confirm_relay`).
    pub fn confirm_relay(&self, id: FbItemId, allow: bool) -> Result<(), FbError> {
        Ok(self.node.confirm_relay(parse_item(&id)?, allow)?)
    }

    /// Removes the message from this device only.
    pub fn delete(&self, id: FbItemId) -> Result<(), FbError> {
        Ok(self.node.delete(parse_item(&id)?)?)
    }

    /// "Delete from all devices": here, then a withdrawal to every other
    /// device the message was between.
    pub fn delete_everywhere(&self, id: FbItemId) -> Result<(), FbError> {
        self.node.delete_everywhere(parse_item(&id)?)?;
        Ok(())
    }

    pub fn settings(&self) -> FbSettings {
        settings(self.node.settings())
    }

    pub async fn set_settings(&self, settings: FbSettings) -> Result<(), FbError> {
        let relay_policy: RelayPolicy = settings.relay_policy.parse()?;
        let relay = match (settings.relay.as_str(), settings.relay_url) {
            ("official", _) => RelayChoice::Official,
            ("iroh_public", _) => RelayChoice::IrohPublic,
            ("custom", Some(url)) => RelayChoice::Custom(url),
            (other, _) => {
                return Err(FbError::new(
                    "invalid_argument",
                    format!("unknown relay setting {other:?} (custom needs a url)"),
                ))
            }
        };
        let next = Settings {
            relay_policy,
            slow_files: settings.slow_files.parse()?,
            auto_download_limit: settings.auto_download_limit.map(|v| v.max(0) as u64),
            relay,
            server_url: settings.server_url,
        };
        let node = self.node.clone();
        on_rt(async move { Ok(node.set_settings(next).await?) }).await
    }

    /// `Node::set_push_token`. `provider`: `fcm`, `apns` or `apns-sandbox`;
    /// `topic`: the app's bundle identifier (APNs only). `token: None`
    /// clears the registration.
    pub async fn set_push_token(
        &self,
        provider: String,
        token: Option<String>,
        topic: Option<String>,
    ) -> Result<(), FbError> {
        let push = match token {
            None => None,
            Some(token) => {
                let provider = ferrybeam_core::PushProvider::parse(&provider).ok_or_else(|| {
                    FbError::from(ferrybeam_core::Error::InvalidArgument(format!(
                        "unknown push provider {provider:?}"
                    )))
                })?;
                Some(ferrybeam_core::PushRegistration {
                    provider,
                    token,
                    topic: topic.filter(|_| provider.is_apns()),
                })
            }
        };
        let node = self.node.clone();
        on_rt(async move { Ok(node.set_push_token(push).await?) }).await
    }

    /// `Node::envelope_open_key`: the 32-byte secret that opens mailbox
    /// envelopes for this device, for the iOS notification service
    /// extension (handed straight to the keychain, never stored by Dart).
    #[frb(sync)]
    pub fn envelope_open_key(&self) -> Vec<u8> {
        self.node.envelope_open_key().to_vec()
    }

    pub async fn handle_push(&self, payload: String) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move { Ok(node.handle_push(&payload).await?) }).await
    }

    /// `Node::check_presence`: every connected device is asked to answer
    /// now; silent ones go offline within seconds.
    pub async fn check_presence(&self) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move {
            node.check_presence();
            Ok(())
        })
        .await
    }

    pub async fn network_changed(&self) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move {
            node.network_changed().await;
            Ok(())
        })
        .await
    }

    pub async fn shutdown(&self) -> Result<(), FbError> {
        let node = self.node.clone();
        on_rt(async move {
            node.shutdown().await;
            Ok(())
        })
        .await
    }
}

/// The end of the persistent log (`<data_dir>/logs/`, both files), at most
/// `max_bytes`, oldest line first. Public addresses and ids are already
/// masked. Empty before a node was started.
pub fn read_log(max_bytes: u32) -> String {
    diag::read_log(u64::from(max_bytes))
}

/// Writes one line from the Dart side into the persistent log, as
/// `app::dart: <message>`. `level`: `info`, `warn` or `error`. Masked like
/// every other line; never pass message text, file names, tokens or
/// pairing codes. Lines written before a node started are kept in memory
/// and written once it has opened the log.
#[frb(sync)]
pub fn write_log(level: String, message: String) {
    diag::app_line(diag::level_of(&level), "dart", &message);
}

/// Default data directory for this platform. Windows: `%LOCALAPPDATA%\FerryBeam`.
/// Linux: `app.ferrybeam` (the application ID) in the XDG data directory,
/// never the command-line client's `ferrybeam`. Elsewhere the native side
/// knows it.
pub fn default_dirs() -> FbDirs {
    #[cfg(windows)]
    {
        FbDirs {
            data_dir: crate::keys::known_folder_local_app_data()
                .map(|p| path_string(&p.join("FerryBeam"))),
        }
    }
    #[cfg(target_os = "linux")]
    {
        FbDirs {
            data_dir: crate::keys::xdg_data_home().map(|p| path_string(&p.join("app.ferrybeam"))),
        }
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        FbDirs { data_dir: None }
    }
}

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    flutter_rust_bridge::setup_default_user_utils();
    // The default logger passes everything through; the `jni` crate alone
    // writes several trace lines per JNI call (DNS lookups on Android).
    log::set_max_level(log::LevelFilter::Info);
}
