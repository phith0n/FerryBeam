//! Shared helpers for the integration tests: several nodes in one process,
//! talking through an in-process relay server.

#![allow(dead_code)]

use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

pub use ferrybeam_core::TicketKind;
use ferrybeam_core::{
    ConnState, DeliveryState, DeviceId, Event, EventStream, FileItem, FileState, ItemContent,
    ItemId, Node, NodeConfig, OfflineDelivery, Platform, RelayPolicy, Scope, SendTo, SlowFiles,
    TestOptions,
};
use iroh::RelayMap;

pub const KB: usize = 1024;
pub const MB: usize = 1024 * 1024;
/// Relay confirmation threshold used by the tests (design value: 20 MB).
pub const THRESHOLD: u64 = MB as u64;
pub const LONG: Duration = Duration::from_secs(30);

/// An in-process relay server; stops when dropped.
pub struct Relay {
    pub map: RelayMap,
    _server: Box<dyn std::any::Any + Send + Sync>,
}

pub async fn relay() -> Relay {
    let (map, _url, server) = iroh::test_utils::run_relay_server()
        .await
        .expect("relay server starts");
    Relay {
        map,
        _server: Box::new(server),
    }
}

/// How a test node is started.
#[derive(Clone, Default)]
pub struct Opts {
    pub relay: Option<RelayMap>,
    pub relay_only: bool,
    pub policy: Option<RelayPolicy>,
    /// The slow-line file rule (`Settings::slow_files`) the node starts
    /// with (default: ask from [`THRESHOLD`] up).
    pub slow_files: Option<SlowFiles>,
    pub send_chunk_delay: Option<Duration>,
    /// `TestOptions::send_limit`: the sender serves no byte at or past this
    /// offset until the value is raised.
    pub send_limit: Option<Arc<std::sync::atomic::AtomicU64>>,
    pub delivery: Option<Arc<dyn OfflineDelivery>>,
    pub ticket_ttl: Option<Duration>,
    /// `Tuning::qr_ticket_ttl` (default: the library default).
    pub qr_ticket_ttl: Option<Duration>,
    pub pairing_response_timeout: Option<Duration>,
    pub mdns: bool,
    pub relay_grace: Option<Duration>,
    /// Files of at least this size ask before a slow line (default:
    /// [`THRESHOLD`]); becomes `Tuning::default_slow_file_limit`.
    pub confirm_threshold: Option<u64>,
    /// `ferrybeam-server` url, used while the `server_url` setting is unset.
    pub server: Option<String>,
    /// Mailbox poll interval (default: the library default).
    pub poll: Option<Duration>,
    /// `Tuning::plan_refresh_interval` (default: the library default).
    pub plan_refresh: Option<Duration>,
    /// `Tuning::server_retry_min` and `server_retry_max` (default: 0.2 s, 1 s).
    pub server_retry: Option<Duration>,
    /// `Tuning::shared_relay_file_cap` (default: the library default).
    pub relay_file_cap: Option<u64>,
    /// `Tuning::mailbox_refused_report_after` (default: the library default).
    pub refused_report_after: Option<Duration>,
    /// Pretend the download volume has this many free bytes (changeable
    /// while the node runs).
    pub free_space: Option<Arc<std::sync::atomic::AtomicU64>>,
    /// `Tuning::min_free_space` (default: the library default).
    pub min_free_space: Option<u64>,
    /// `Tuning::max_file_size` (default: the library default).
    pub max_file_size: Option<u64>,
    /// `Tuning::stale_part_after` (default: the library default).
    pub stale_part_after: Option<Duration>,
    /// `Tuning::orphan_grace` (default: the library default).
    pub orphan_grace: Option<Duration>,
    /// `Tuning::storage_warn_used` (default: the library default).
    pub storage_warn_used: Option<u64>,
    /// `Tuning::delivery_ttl` (default: the library default).
    pub delivery_ttl: Option<Duration>,
    /// `NodeConfig::enable_ble`.
    pub ble: bool,
    /// `TestOptions::no_ip`: no IP transports.
    pub no_ip: bool,
    /// `Tuning::ble_scan_continuous`, `ble_scan_window` and
    /// `ble_scan_period` (default: the library defaults).
    pub ble_scan: Option<(Duration, Duration, Duration)>,
    /// `TestOptions::relay_proxy`.
    pub relay_proxy: Option<String>,
    /// Dial and redial with the library's own timing instead of the
    /// shortened one tests use otherwise.
    pub real_timing: bool,
    /// `Tuning::bluetooth_return_period` (default: the library default).
    pub bluetooth_return_period: Option<Duration>,
    /// `TestOptions::bluetooth_return_waits`.
    pub bluetooth_return_waits: Option<[Duration; 5]>,
}

impl Opts {
    pub fn relay(relay: &Relay) -> Self {
        Self {
            relay: Some(relay.map.clone()),
            ..Self::default()
        }
    }

    /// No relay at all: the `Offline` policy.
    pub fn offline() -> Self {
        Self {
            policy: Some(RelayPolicy::Offline),
            ..Self::default()
        }
    }

    pub fn relay_only(mut self) -> Self {
        self.relay_only = true;
        self
    }

    pub fn policy(mut self, policy: RelayPolicy) -> Self {
        self.policy = Some(policy);
        self
    }

    /// File bytes only on a direct path.
    pub fn slow_never(mut self) -> Self {
        self.slow_files = Some(SlowFiles::Never);
        self
    }

    /// Files of any size go over a slow line without asking. For tests whose
    /// subject is not the slow-line rule: iroh can leave the sending side of
    /// a direct connection with no selected path for a long time, which the
    /// core then counts as the relay, and a large file would be held there.
    pub fn slow_unlimited(mut self) -> Self {
        self.slow_files = Some(SlowFiles::Unlimited);
        self
    }

    pub fn slow_send(mut self, delay_ms: u64) -> Self {
        self.send_chunk_delay = Some(Duration::from_millis(delay_ms));
        self
    }

    /// Serve files only up to the offset in `limit` (raise it to go on).
    pub fn send_limit(mut self, limit: &Arc<std::sync::atomic::AtomicU64>) -> Self {
        self.send_limit = Some(limit.clone());
        self
    }
}

pub fn config(dir: &Path, name: &str, opts: &Opts) -> NodeConfig {
    let mut cfg = NodeConfig::new(dir, name, Platform::Cli);
    // Tests never touch FerryBeam's official relay or server.
    cfg.official_services = false;
    cfg.enable_mdns = opts.mdns;
    cfg.enable_ble = opts.ble;
    cfg.initial_relay_policy = opts.policy;
    cfg.offline_delivery = opts.delivery.clone();
    // Files of `THRESHOLD` bytes or more ask before a slow line.
    cfg.tuning.default_slow_file_limit = opts.confirm_threshold.unwrap_or(THRESHOLD) - 1;
    cfg.initial_slow_files = opts.slow_files;
    if !opts.real_timing {
        cfg.tuning.reconnect_min = Duration::from_millis(100);
        cfg.tuning.reconnect_max = Duration::from_secs(1);
        cfg.tuning.dial_timeout = Duration::from_secs(8);
    }
    cfg.tuning.relay_grace = opts.relay_grace.unwrap_or(Duration::from_millis(300));
    cfg.tuning.pairing_response_timeout = opts
        .pairing_response_timeout
        .unwrap_or(Duration::from_secs(10));
    if let Some(ttl) = opts.ticket_ttl {
        cfg.tuning.ticket_ttl = ttl;
    }
    if let Some(ttl) = opts.qr_ticket_ttl {
        cfg.tuning.qr_ticket_ttl = ttl;
    }
    if let Some(poll) = opts.poll {
        cfg.tuning.mailbox_poll_interval = poll;
    }
    if let Some(interval) = opts.plan_refresh {
        cfg.tuning.plan_refresh_interval = interval;
    }
    if let Some(cap) = opts.relay_file_cap {
        cfg.tuning.shared_relay_file_cap = Some(cap);
    }
    cfg.tuning.server_retry_min = opts.server_retry.unwrap_or(Duration::from_millis(200));
    cfg.tuning.server_retry_max = opts.server_retry.unwrap_or(Duration::from_secs(1));
    if let Some(after) = opts.refused_report_after {
        cfg.tuning.mailbox_refused_report_after = after;
    }
    if let Some(min) = opts.min_free_space {
        cfg.tuning.min_free_space = min;
    }
    if let Some(max) = opts.max_file_size {
        cfg.tuning.max_file_size = max;
    }
    if let Some(after) = opts.stale_part_after {
        cfg.tuning.stale_part_after = after;
    }
    if let Some(grace) = opts.orphan_grace {
        cfg.tuning.orphan_grace = grace;
    }
    if let Some(used) = opts.storage_warn_used {
        cfg.tuning.storage_warn_used = used;
    }
    if let Some(ttl) = opts.delivery_ttl {
        cfg.tuning.delivery_ttl = ttl;
    }
    if let Some(period) = opts.bluetooth_return_period {
        cfg.tuning.bluetooth_return_period = period;
    }
    if let Some((continuous, window, period)) = opts.ble_scan {
        cfg.tuning.ble_scan_continuous = continuous;
        cfg.tuning.ble_scan_window = window;
        cfg.tuning.ble_scan_period = period;
    }
    cfg.test = TestOptions {
        relay_map: opts.relay.clone(),
        server_url: opts.server.clone(),
        relay_proxy: opts.relay_proxy.clone(),
        bluetooth_return_waits: opts.bluetooth_return_waits,
        relay_only: opts.relay_only,
        no_ip: opts.no_ip,
        send_chunk_delay: opts.send_chunk_delay,
        send_limit: opts.send_limit.clone(),
        free_space: opts.free_space.clone(),
    };
    cfg
}

/// A node with its own temporary data directory.
pub struct Peer {
    pub node: Node,
    pub name: String,
    pub opts: Opts,
    dir: Arc<tempfile::TempDir>,
    data: PathBuf,
}

impl std::ops::Deref for Peer {
    type Target = Node;
    fn deref(&self) -> &Node {
        &self.node
    }
}

impl Peer {
    pub async fn start(name: &str, opts: Opts) -> Peer {
        let dir = Arc::new(tempfile::tempdir().expect("temp dir"));
        let data = data_dir(&dir);
        let node = Node::start(config(&data, name, &opts))
            .await
            .expect("node starts");
        Peer {
            node,
            name: name.to_string(),
            opts,
            dir,
            data,
        }
    }

    /// The data directory.
    pub fn dir(&self) -> PathBuf {
        self.data.clone()
    }

    /// A folder outside the data directory for files to send.
    pub fn outside(&self) -> PathBuf {
        self.dir.path().join("outside")
    }

    /// Where received files are kept (`<data_dir>/files/received`).
    pub fn received_dir(&self) -> PathBuf {
        self.dir().join("files").join("received")
    }

    /// Folder the received file `id` is kept in.
    pub fn received(&self, id: ItemId) -> PathBuf {
        self.received_dir().join(received_folder(id))
    }

    /// Shuts the node down and returns what is needed to start it again on
    /// the same data directory.
    pub async fn stop(self) -> Stopped {
        self.node.shutdown().await;
        Stopped {
            name: self.name,
            opts: self.opts,
            dir: self.dir,
            data: self.data,
        }
    }

    /// Simulates a crash of the process this node lives in: the runtime
    /// that drives it is torn down without closing any connection, so peers
    /// are not told. `runtime` must be the runtime the node was started on.
    pub fn crash(self, runtime: tokio::runtime::Runtime) -> Stopped {
        runtime.shutdown_background();
        let Peer {
            node,
            name,
            opts,
            dir,
            data,
        } = self;
        drop(node);
        Stopped {
            name,
            opts,
            dir,
            data,
        }
    }

    pub fn id(&self) -> ferrybeam_core::DeviceId {
        self.node.device().expect("device info").id
    }

    pub fn texts(&self) -> Vec<String> {
        texts(&self.node)
    }

    pub fn item_ids(&self) -> Vec<ItemId> {
        let mut items = self
            .node
            .timeline(Scope::Everything, None, 500)
            .expect("timeline");
        items.reverse();
        items.into_iter().map(|i| i.id).collect()
    }

    /// Whether this node holds the message `id` (text or file).
    pub fn holds(&self, id: ItemId) -> bool {
        self.node.item(id).expect("item query").is_some()
    }

    /// The state of the delivery of this node's message `id` to `to`.
    pub fn delivery(&self, id: ItemId, to: &Peer) -> Option<DeliveryState> {
        let to = to.id();
        self.node
            .item(id)
            .ok()
            .flatten()?
            .deliveries
            .into_iter()
            .find(|d| d.device == to)
            .map(|d| d.state)
    }

    /// Waits until the delivery of this node's message `id` to `to` is in
    /// `state`.
    pub async fn wait_delivery(&self, id: ItemId, to: &Peer, state: DeliveryState) {
        let ok = wait_until(LONG, || self.delivery(id, to) == Some(state)).await;
        assert!(
            ok,
            "{}: delivery of {id} to {} did not reach {state:?}, it is {:?}",
            self.name,
            to.name,
            self.delivery(id, to)
        );
    }

    /// Waits until this node holds the message `id`.
    pub async fn wait_holds(&self, id: ItemId) {
        let ok = wait_until(LONG, || self.holds(id)).await;
        assert!(ok, "{}: message {id} did not arrive", self.name);
    }

    /// Sends a text to every other device.
    pub fn say(&self, text: &str) -> ItemId {
        self.node
            .send_text(text, SendTo::All)
            .unwrap_or_else(|e| panic!("{} cannot send: {e}", self.name))
    }

    /// Sends a text to the listed devices.
    pub fn say_to(&self, to: &[&Peer], text: &str) -> ItemId {
        self.node
            .send_text(text, SendTo::Devices(to.iter().map(|p| p.id()).collect()))
            .unwrap_or_else(|e| panic!("{} cannot send: {e}", self.name))
    }

    pub fn file(&self, id: ItemId) -> FileItem {
        match self.node.item(id).expect("item query") {
            Some(item) => match item.content {
                ItemContent::File(f) => f,
                other => panic!("{id} is not a file: {other:?}"),
            },
            None => panic!("{id} not found on {}", self.name),
        }
    }

    /// Bytes received so far; 0 while the item is not known yet.
    pub fn bytes_done(&self, id: ItemId) -> u64 {
        match self.node.item(id).ok().flatten().map(|i| i.content) {
            Some(ItemContent::File(f)) => f.bytes_done,
            _ => 0,
        }
    }

    pub fn file_state(&self, id: ItemId) -> Option<FileState> {
        match self.node.item(id).ok().flatten()?.content {
            ItemContent::File(f) => Some(f.state),
            _ => None,
        }
    }

    pub fn peer_state(&self, other: &Peer) -> ConnState {
        let id = other.id();
        self.node
            .circle()
            .expect("circle")
            .members
            .into_iter()
            .find(|m| m.id == id)
            .map(|m| m.state)
            .unwrap_or(ConnState::Offline)
    }

    pub fn member_count(&self) -> usize {
        self.node.circle().expect("circle").members.len()
    }

    pub async fn wait_file(&self, id: ItemId, state: FileState) {
        let ok = wait_until(LONG, || self.file_state(id) == Some(state)).await;
        assert!(ok, "file {id} did not reach {state:?}: {}", self.report(id));
    }

    /// Waits until at least `at_least` bytes of file `id` (coming from
    /// `from`) are recorded as received here.
    pub async fn wait_bytes(&self, id: ItemId, at_least: u64, from: &Peer) {
        let ok = wait_until(LONG, || self.bytes_done(id) >= at_least).await;
        assert!(
            ok,
            "download of {id} did not reach {at_least} bytes: {} | {}",
            self.report(id),
            from.report(id)
        );
    }

    /// For failure messages: this node's view of file `id` (state, bytes,
    /// the path it shows), its uploads, and the connection kind it sees for
    /// every other member.
    pub fn report(&self, id: ItemId) -> String {
        let file = match self.node.item(id) {
            Ok(Some(item)) => match item.content {
                ItemContent::File(f) => format!(
                    "{:?}, {} of {} bytes, path {:?}",
                    f.state, f.bytes_done, f.size, f.path
                ),
                other => format!("not a file: {other:?}"),
            },
            Ok(None) => "unknown here".to_string(),
            Err(e) => format!("item query failed: {e}"),
        };
        let uploads: Vec<String> = self
            .node
            .uploads()
            .iter()
            .map(|u| format!("{} of {} bytes on {:?}", u.bytes_sent, u.total, u.path))
            .collect();
        let sees: Vec<String> = match self.node.circle() {
            Ok(circle) => circle
                .members
                .iter()
                .filter(|m| !m.is_self)
                .map(|m| format!("{} {:?}", m.name, m.state))
                .collect(),
            Err(e) => vec![format!("circle query failed: {e}")],
        };
        format!(
            "{}: file {file}; uploads [{}]; sees [{}]",
            self.name,
            uploads.join(", "),
            sees.join(", ")
        )
    }

    pub async fn wait_relay(&self) {
        let ok = wait_until(LONG, || {
            self.node.device().is_ok_and(|d| d.relay_url.is_some())
        })
        .await;
        assert!(ok, "{}: no relay connection", self.name);
    }
}

pub struct Stopped {
    pub name: String,
    pub opts: Opts,
    dir: Arc<tempfile::TempDir>,
    data: PathBuf,
}

impl Stopped {
    /// A data directory for a node that has not been started yet.
    pub fn new(name: &str, opts: Opts) -> Stopped {
        let dir = Arc::new(tempfile::tempdir().expect("temp dir"));
        let data = data_dir(&dir);
        std::fs::create_dir_all(&data).expect("data dir");
        Stopped {
            name: name.to_string(),
            opts,
            dir,
            data,
        }
    }

    /// Moves the whole data directory to `<temp>/<name>` (what an iOS
    /// update does to the app container); the next start uses the new place.
    pub fn relocate(mut self, name: &str) -> Stopped {
        let to = self.dir.path().join(name);
        std::fs::rename(&self.data, &to).expect("move data directory");
        self.data = to;
        self
    }

    /// The data directory.
    pub fn dir(&self) -> PathBuf {
        self.data.clone()
    }

    pub async fn start(self) -> Peer {
        // After a simulated crash the old runtime may need a moment to drop
        // its tasks (and with them the data directory lock).
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let node = loop {
            match Node::start(config(&self.data, &self.name, &self.opts)).await {
                Ok(node) => break node,
                Err(ferrybeam_core::Error::DataDirLocked)
                    if std::time::Instant::now() < deadline =>
                {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                Err(e) => panic!("node restarts: {e}"),
            }
        };
        Peer {
            node,
            name: self.name,
            opts: self.opts,
            dir: self.dir,
            data: self.data,
        }
    }
}

/// The ids of devices.
pub fn ids(peers: &[&Peer]) -> Vec<DeviceId> {
    peers.iter().map(|p| p.id()).collect()
}

pub fn texts(node: &Node) -> Vec<String> {
    let mut items = node
        .timeline(Scope::Everything, None, 500)
        .expect("timeline");
    items.reverse();
    items
        .into_iter()
        .filter_map(|i| match i.content {
            ItemContent::Text { text } => Some(text),
            _ => None,
        })
        .collect()
}

/// The device key of a node (plain key protector), read from its data
/// directory: lets a test sign what a device that does not follow the rules
/// (or a thief of its key) could send.
pub fn key_of(dir: &Path) -> iroh::SecretKey {
    let data = std::fs::read(dir.join("identity.key")).expect("key file");
    let bytes: [u8; 32] = data[4..36].try_into().expect("plain key");
    iroh::SecretKey::from_bytes(&bytes)
}

/// Polls `cond` until it holds or `timeout` passes.
pub async fn wait_until(timeout: Duration, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if cond() {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Waits for an event matching `pick`.
pub async fn wait_event<T>(
    events: &mut EventStream,
    timeout: Duration,
    mut pick: impl FnMut(&Event) -> Option<T>,
) -> Option<T> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let next = tokio::time::timeout_at(deadline, events.recv()).await;
        match next {
            Ok(Some(ev)) => {
                if let Some(found) = pick(&ev) {
                    return Some(found);
                }
            }
            Ok(None) | Err(_) => return None,
        }
    }
}

/// Runs `fut` while accepting (or declining) every join request on `host`.
pub async fn answering<F: Future>(host: &Node, accept: bool, fut: F) -> F::Output {
    let mut events = host.events();
    let answer = async {
        loop {
            match events.recv().await {
                Some(Event::PairingRequest { request_id, .. }) => {
                    host.respond_pairing(request_id, accept)
                        .expect("respond to pairing request");
                }
                Some(_) => {}
                None => std::future::pending::<()>().await,
            }
        }
    };
    tokio::select! {
        out = fut => out,
        _ = answer => unreachable!(),
    }
}

/// Pairs `joiner` (on its own) into `host`'s circle and waits until they
/// are in sync: `joiner` uses a text code of `host`, and `host` says yes
/// where it is asked (it is when it has other devices already).
pub async fn pair(host: &Peer, joiner: &Peer) {
    if host.opts.relay.is_some() && joiner.opts.relay_only {
        host.wait_relay().await;
        joiner.wait_relay().await;
    }
    let ticket = host
        .create_pairing_ticket(TicketKind::Text)
        .await
        .expect("ticket");
    answering(&host.node, true, joiner.pair(&ticket))
        .await
        .unwrap_or_else(|e| panic!("{} could not join {}: {e}", joiner.name, host.name));
    synced(&[host, joiner]).await;
}

/// Gives `host` a second device (started like `host`, paired and in sync),
/// so that `host` has a group: from then on it asks its user before a text
/// code lets another device in. Keep the returned device alive.
pub async fn grouped(host: &Peer) -> Peer {
    let other = Peer::start("omega", host.opts.clone()).await;
    pair(host, &other).await;
    other
}

/// Waits until every listed node is connected to and in sync with all the
/// others.
pub async fn synced(peers: &[&Peer]) {
    let ids: Vec<_> = peers.iter().map(|p| p.id()).collect();
    let ok = wait_until(LONG, || {
        peers.iter().zip(&ids).all(|(p, own)| {
            let circle = p.node.circle().expect("circle");
            ids.iter().filter(|id| *id != own).all(|id| {
                circle
                    .members
                    .iter()
                    .any(|m| m.id == *id && m.state != ConnState::Offline && m.in_sync)
            })
        })
    })
    .await;
    if !ok {
        for p in peers {
            eprintln!("{}: {:?}", p.name, p.node.circle());
        }
        panic!("nodes did not get in sync");
    }
}

/// Deterministic pseudo-random file content.
pub fn make_file(path: &Path, size: usize, seed: u64) {
    let mut data = vec![0u8; size];
    let mut state = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    for chunk in data.chunks_mut(8) {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let bytes = state.to_le_bytes();
        chunk.copy_from_slice(&bytes[..chunk.len()]);
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).expect("create dir");
    }
    std::fs::write(path, data).expect("write file");
}

pub fn hash(path: &Path) -> String {
    let data = std::fs::read(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    blake3::hash(&data).to_hex().to_string()
}

/// All `*.fbpart` files below `dir`.
/// The data directory inside a test's temporary folder (files to send go
/// next to it, see `Peer::outside`: nothing inside the data directory can be
/// sent).
pub fn data_dir(tmp: &tempfile::TempDir) -> PathBuf {
    tmp.path().join("data")
}

/// Name of the folder a received item is kept in.
pub fn received_folder(id: ItemId) -> String {
    format!("{}-{}", &id.author.to_string()[..16], id.seq)
}

pub fn part_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&d) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .extension()
                .is_some_and(|e| e == ferrybeam_core::PART_EXTENSION)
            {
                out.push(path);
            }
        }
    }
    out
}
