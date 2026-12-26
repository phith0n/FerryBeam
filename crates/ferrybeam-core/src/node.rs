//! The [`Node`] facade: the only type the UI and the command line talk to.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, MutexGuard, OnceLock, RwLock,
    },
    time::Duration,
};

use ferrybeam_api::types::PushRegistration;
use iroh::SecretKey;
use tokio::sync::{broadcast, watch, Semaphore};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::{
    config::NodeConfig,
    envelope,
    error::{Error, ErrorCode, Result},
    hlc,
    keystore::{self, DataDirLock},
    mailbox::{NoDelivery, OfflineDelivery},
    msg::{Msg, MsgBody},
    net::{self, Net, PeerSlot},
    pair::PairingState,
    roster::Hello,
    server_link::{self, ServerLink},
    store::{MsgOutcome, RosterOutcome, Store},
    sys::{fs, task::Spawner, time},
    ticket::{PairingTicket, TicketKind},
    types::{
        Circle, CleanupReport, CleanupRule, ConnState, Conversation, DeviceId, DeviceInfo, Event,
        FileState, ItemContent, ItemId, Member, Platform, RelayChoice, RelayPolicy, Scope, SendTo,
        ServerStatus, Settings, SlowFiles, StorageUsage, TimelineItem, Upload,
    },
    xfer::{self, DownloadHandle},
};

/// Most files accepted by one `send_files` call (folders are expanded).
pub const MAX_FILES_PER_SEND: usize = 10_000;
/// Largest page `timeline` returns.
pub const MAX_TIMELINE_PAGE: usize = 500;

/// An operation travelling to the per-peer writers.
pub(crate) struct Inner {
    /// Where every background task of this node runs.
    pub rt: Spawner,
    pub cfg: NodeConfig,
    pub store: Store,
    pub secret: SecretKey,
    pub me: DeviceId,
    pub events: broadcast::Sender<Event>,
    /// Messages this device just wrote, for the sessions with their
    /// recipients.
    pub new_msgs: broadcast::Sender<Arc<Msg>>,
    /// Files of other devices' messages that just became complete here, for
    /// the session with their author (`file_done`).
    pub files_done: broadcast::Sender<ItemId>,
    /// Bumped whenever the roster changes: every session sends it again.
    pub roster_gen: watch::Sender<u64>,
    /// Bumped whenever a delivery state of this device's messages changed.
    pub deliveries_gen: watch::Sender<u64>,
    pub settings: RwLock<Settings>,
    /// Bumped when settings or a relay confirmation changed.
    pub policy_gen: watch::Sender<u64>,
    /// Test hook: pretend every connection uses this kind of path.
    pub path_override: watch::Sender<Option<ConnState>>,
    pub net: RwLock<Option<Arc<Net>>>,
    /// Serializes start/stop of the network layer.
    pub net_lock: tokio::sync::Mutex<()>,
    pub peers: Mutex<HashMap<DeviceId, PeerSlot>>,
    /// Bumped on every peer connection or sync state change.
    pub peer_gen: watch::Sender<u64>,
    /// Bumped only when a peer connects, disconnects or changes path.
    pub conn_gen: watch::Sender<u64>,
    pub pairing: Mutex<PairingState>,
    pub downloads: Mutex<HashMap<ItemId, DownloadHandle>>,
    pub download_slots: Arc<Semaphore>,
    pub delivery: Arc<dyn OfflineDelivery>,
    pub has_delivery: bool,
    /// Built-in server client (registration, mailbox, wake).
    pub server: ServerLink,
    pub shutdown: CancellationToken,
    pub next_id: AtomicU64,
    /// Random value identifying this run of the node (see `SyncHello`).
    pub instance: [u8; 16],
    /// Number of answered pairing requests whose reply is still on its way.
    pub pairing_busy: watch::Sender<usize>,
    /// Number of running tasks that hold files open (downloads, uploads).
    pub io_busy: watch::Sender<usize>,
    /// Files currently being served to other devices, by upload id.
    pub uploads: Mutex<HashMap<u64, Upload>>,
    /// The message of each running upload and the flag that stops it.
    pub upload_stops: Mutex<HashMap<u64, (ItemId, Arc<std::sync::atomic::AtomicBool>)>>,
    /// File bytes written to transfer streams since start (diagnostics).
    pub bytes_served: AtomicU64,
    /// Pairing connections handled at once (see `pair::serve`).
    pub pair_slots: Arc<Semaphore>,
    /// Pairing connections in progress per remote device.
    pub pair_sources: Mutex<std::collections::HashMap<DeviceId, u32>>,
    /// Storage warnings last reported: (over the limit, low on space).
    pub storage_warned: Mutex<(bool, bool)>,
    /// Folders under `files/sent/` being filled by `send_files_moving`
    /// (skipped by the orphan sweep until the entries exist).
    pub moving_in: Mutex<std::collections::HashSet<PathBuf>>,
    /// Bluetooth links and their state (kept across endpoint restarts).
    pub ble: Arc<crate::ble_mgr::Ble>,
    /// The Wi-Fi link (independent of the endpoint above).
    pub wifi_link: crate::wifi_link_mgr::WifiLinks,
    data_lock: Mutex<Option<DataDirLock>>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // None of the guarded maps can be left half-updated by a panic, so a
    // poisoned lock is still safe to use.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How long `leave_circle` waits, at most, for the connected members to
/// take the removal before this device goes on on its own.
const LEAVE_WAIT: Duration = Duration::from_secs(2);

fn bump(tx: &watch::Sender<u64>) {
    tx.send_modify(|v| *v = v.wrapping_add(1));
}

/// At most four ids in their short form, then how many more.
fn id_list(ids: &[ItemId]) -> String {
    let mut list: Vec<String> = ids.iter().take(4).map(ItemId::short).collect();
    if ids.len() > 4 {
        list.push(format!("+{} more", ids.len() - 4));
    }
    list.join(",")
}

/// One line for messages this device just wrote (one send action): what
/// kinds, to whom, which ids. Never their text or file names.
fn log_msgs(what: &str, msgs: &[Msg]) {
    let Some(first) = msgs.first() else {
        return;
    };
    let count = |f: fn(&MsgBody) -> bool| msgs.iter().filter(|m| f(&m.body)).count();
    let to = if first.to_all {
        "all".to_string()
    } else {
        first
            .recipients
            .iter()
            .take(4)
            .map(DeviceId::short)
            .collect::<Vec<_>>()
            .join(",")
    };
    let ids: Vec<ItemId> = msgs.iter().map(Msg::id).collect();
    info!(
        texts = count(|b| matches!(b, MsgBody::Text { .. })),
        files = count(|b| matches!(b, MsgBody::File { .. })),
        retractions = count(|b| matches!(b, MsgBody::Retract { .. })),
        to = %to,
        recipients = first.recipients.len(),
        items = %id_list(&ids),
        "{what}"
    );
}

impl Inner {
    pub fn emit(&self, event: Event) {
        let _ = self.events.send(event);
    }

    pub fn emit_error(&self, code: ErrorCode, message: impl Into<String>, item: Option<ItemId>) {
        self.emit(Event::Error {
            code,
            message: message.into(),
            item,
            device: None,
        });
    }

    pub fn settings(&self) -> Settings {
        self.settings
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// The server in use: the `server_url` setting, or when it is unset the
    /// official server (none with `official_services` off).
    pub fn server_url(&self) -> Option<String> {
        if let Some(url) = self.settings().server_url {
            return Some(url);
        }
        #[cfg(feature = "test-utils")]
        if let Some(url) = &self.cfg.test.server_url {
            return Some(url.clone());
        }
        self.cfg
            .official_services
            .then(|| crate::config::OFFICIAL_SERVER.to_string())
    }

    pub fn net(&self) -> Option<Arc<Net>> {
        self.net.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn bump_peers(&self) {
        bump(&self.peer_gen);
    }

    pub fn bump_conns(&self) {
        bump(&self.conn_gen);
        bump(&self.peer_gen);
    }

    pub fn bump_policy(&self) {
        bump(&self.policy_gen);
    }

    pub fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Connection state of a peer as seen by its sync session.
    pub fn peer_state(&self, device: &DeviceId) -> ConnState {
        lock(&self.peers)
            .get(device)
            .map(|s| s.state)
            .unwrap_or(ConnState::Offline)
    }

    /// Delivery states of these messages of this device changed: tell the
    /// interface (one event per message, or one for all when there are many)
    /// and whoever waits for deliveries.
    pub fn deliveries_changed(&self, items: &[ItemId]) {
        // Whoever waits for deliveries looks again in any case: `items`
        // only lists timeline items, and retractions change too.
        bump(&self.deliveries_gen);
        if items.is_empty() {
            return;
        }
        if items.len() <= 32 {
            for id in items {
                self.emit(Event::TimelineChanged { item: Some(*id) });
            }
        } else {
            self.emit(Event::TimelineChanged { item: None });
        }
    }

    /// Messages this device just wrote: shown, sent to the connected
    /// recipients, queued for the mailboxes of the others.
    pub fn after_send(self: &Arc<Self>, msgs: &[Msg]) {
        log_msgs("message sent", msgs);
        let visible: Vec<ItemId> = msgs
            .iter()
            .filter(|m| matches!(m.body, MsgBody::Text { .. } | MsgBody::File { .. }))
            .map(Msg::id)
            .collect();
        match visible.as_slice() {
            [] => {}
            [one] => self.emit(Event::TimelineChanged { item: Some(*one) }),
            _ => self.emit(Event::TimelineChanged { item: None }),
        }
        for msg in msgs {
            let _ = self.new_msgs.send(Arc::new(msg.clone()));
        }
        if self.has_delivery {
            self.deliver_msgs_offline(msgs);
        } else {
            server_link::msgs_written(self, msgs);
        }
        bump(&self.deliveries_gen);
    }

    /// Messages were received (directly from `via`, or from the mailbox
    /// when `None`): shown, removed (retractions), downloaded.
    pub fn after_msgs(self: &Arc<Self>, outcome: &MsgOutcome, via: Option<DeviceId>) {
        if !outcome.stored.is_empty() || !outcome.deleted.is_empty() || outcome.refused > 0 {
            info!(
                from = %via.map(|d| d.short()).unwrap_or_else(|| "mailbox".into()),
                texts = outcome.stored.len() - outcome.files.len(),
                files = outcome.files.len(),
                deleted = outcome.deleted.len(),
                refused = outcome.refused,
                items = %id_list(&outcome.stored),
                "messages received"
            );
        }
        self.forget_files(&outcome.deleted);
        let changed: Vec<ItemId> = outcome
            .stored
            .iter()
            .chain(outcome.deleted.iter())
            .copied()
            .collect();
        match changed.as_slice() {
            [] => {}
            [one] => self.emit(Event::TimelineChanged { item: Some(*one) }),
            _ => self.emit(Event::TimelineChanged { item: None }),
        }
        if !outcome.files.is_empty() {
            // Every file that arrives was sent to this device: the automatic
            // download limit alone decides.
            let limit = self.settings().auto_download_limit;
            for id in &outcome.files {
                let size = match self.store.file_meta(id) {
                    Ok(Some(meta)) => meta.size,
                    _ => continue,
                };
                if limit.is_none_or(|l| size <= l) {
                    match xfer::start_download(self, *id) {
                        Ok(()) => server_link::wake_for_file(self, id),
                        Err(e) => info!(item = %id.short(), "automatic download not started: {e}"),
                    }
                }
            }
        }
    }

    /// The messages were deleted here: their downloads and uploads stop,
    /// their partial files and the copies FerryBeam keeps of their files go.
    pub fn forget_files(&self, items: &[ItemId]) {
        for id in items {
            xfer::stop_uploads(self, id);
            if !xfer::cancel_download(self, id) {
                // No task running: a partial file may still be around.
                xfer::discard_part(self, id);
            }
            crate::storage::drop_deleted(self, id);
        }
    }

    /// A download of another device's file completed here: its author is
    /// told (now if connected, otherwise on the next connection).
    pub fn file_completed(&self, item: ItemId) {
        let _ = self.files_done.send(item);
    }

    /// Takes in messages that were verified (form and signature).
    pub fn receive_msgs(
        self: &Arc<Self>,
        msgs: &[Msg],
        via: Option<DeviceId>,
    ) -> Result<MsgOutcome> {
        let outcome = self.store.receive_msgs(msgs, via, hlc::wall_ms())?;
        self.after_msgs(&outcome, via);
        Ok(outcome)
    }

    /// Reacts to a change of the roster that was just stored. `local`: this
    /// device made it itself (a pairing, a removal, its profile) rather
    /// than taking in rows it received.
    pub fn after_roster(self: &Arc<Self>, outcome: RosterOutcome, local: bool) {
        // Deliveries to devices that are out are cancelled.
        self.deliveries_changed(&outcome.cancelled);
        if outcome.left_group {
            self.handle_removed_self();
            return;
        }
        if !outcome.changed {
            return;
        }
        if local {
            // Members that are not connected (and a device just removed)
            // learn of it through their mailboxes.
            self.mail_roster(&outcome.removed_members);
        }
        // Every session sends the roster again; a peer that is not a
        // member any more is told so and its session ends.
        bump(&self.roster_gen);
        self.emit(Event::CircleChanged);
        net::reconcile_peers(self);
        xfer::recheck_sources(self);
        if !outcome.added_members.is_empty() && !self.has_delivery && server_link::active(self) {
            // What waited for a new member may go into its mailbox now.
            server_link::schedule_flush(self);
        }
    }

    /// Puts this device's roster into the mailboxes of the members that
    /// are not connected right now, and of `also` (devices just removed).
    fn mail_roster(self: &Arc<Self>, also: &[DeviceId]) {
        let mut recipients: Vec<DeviceId> = match self.store.active_members() {
            Ok(m) => m.into_iter().map(|m| m.device).collect(),
            Err(e) => {
                warn!("cannot list members for offline delivery: {e}");
                return;
            }
        };
        recipients.extend(also);
        recipients.retain(|d| *d != self.me && self.peer_state(d) == ConnState::Offline);
        if recipients.is_empty() {
            return;
        }
        if !self.has_delivery {
            server_link::enqueue_roster(self, &recipients);
            return;
        }
        // Custom offline delivery (tests): one envelope each, once.
        let items = recipients
            .into_iter()
            .filter_map(|recipient| {
                let hello = self.store.roster_for_mail(&recipient);
                envelope::seal_roster(&hello, &recipient, envelope::MAX_ENVELOPE_BYTES)
                    .map_err(|e| debug!("cannot seal envelope: {e}"))
                    .ok()
                    .map(|sealed| (recipient, sealed, None))
            })
            .collect();
        self.deliver_parcels(items);
    }

    /// Custom offline delivery (tests): seals one envelope per item and
    /// offline recipient and hands it over once, without retries.
    fn deliver_parcels(self: &Arc<Self>, items: Vec<(DeviceId, Vec<u8>, Option<u64>)>) {
        for (recipient, sealed, stamp) in items {
            let inner = self.clone();
            self.rt.spawn(async move {
                let fut = inner.delivery.deliver(recipient, sealed);
                match time::timeout(Duration::from_secs(30), fut).await {
                    Ok(Ok(())) => {
                        if let Some(stamp) = stamp {
                            if let Ok(changed) = inner.store.mark_mailed(&recipient, &[stamp]) {
                                inner.deliveries_changed(&changed);
                            }
                        }
                    }
                    Ok(Err(e)) => {
                        debug!(peer = %recipient.short(), "offline delivery failed: {e}")
                    }
                    Err(_) => debug!(peer = %recipient.short(), "offline delivery timed out"),
                }
            });
        }
    }

    /// Custom offline delivery of messages this device wrote, to their
    /// recipients that are not connected.
    fn deliver_msgs_offline(self: &Arc<Self>, msgs: &[Msg]) {
        let mut items = Vec::new();
        for msg in msgs {
            for recipient in &msg.recipients {
                if self.peer_state(recipient) != ConnState::Offline {
                    continue;
                }
                match envelope::seal(
                    None,
                    std::slice::from_ref(msg),
                    recipient,
                    envelope::MAX_ENVELOPE_BYTES,
                ) {
                    Ok(sealed) => items.push((*recipient, sealed, Some(msg.stamp))),
                    Err(e) => debug!("cannot seal envelope: {e}"),
                }
            }
        }
        self.deliver_parcels(items);
    }

    /// Decrypts a mailbox envelope and takes in what is inside: roster rows
    /// (merged by the rules of the roster) and messages, each checked on
    /// its own (one that does not verify is dropped alone). See
    /// [`Node::ingest_envelope`].
    pub fn ingest_envelope(self: &Arc<Self>, envelope: &[u8]) -> Result<bool> {
        let parcel = envelope::open(envelope, &self.secret)?;
        let msgs: Vec<Msg> = parcel
            .msgs
            .iter()
            .filter_map(|s| Msg::verify(s).ok())
            .collect();
        if parcel.roster.is_none() && msgs.is_empty() {
            return Err(Error::Crypto(format!(
                "none of the {} items in the envelope verifies",
                parcel.msgs.len()
            )));
        }
        let mut new = false;
        let mut refused = false;
        // The roster first: a message may come from a device it introduces.
        if let Some(roster) = &parcel.roster {
            let outcome = self.store.merge_roster(
                &self.secret,
                &Hello::from_proto(roster),
                hlc::wall_ms(),
            )?;
            new |= outcome.changed;
            self.after_roster(outcome, false);
        }
        if !msgs.is_empty() {
            let outcome = self.receive_msgs(&msgs, None)?;
            refused |= outcome.accepted == 0 && outcome.refused > 0;
            new |= outcome.accepted > 0;
        }
        if refused && !new {
            return Err(Error::NotMember);
        }
        Ok(new)
    }

    /// The newest record about this device says "removed" (another member
    /// removed it): it is on its own from now on; the store has reset the
    /// roster already. Nothing it holds is deleted; partial downloads stay
    /// on disk.
    pub(crate) fn handle_removed_self(self: &Arc<Self>) {
        info!("this device was removed from its group; it is on its own now");
        xfer::stop_all_downloads(self);
        // Former members that are connected are shown the record that says
        // so, and their sessions end.
        bump(&self.roster_gen);
        net::reconcile_peers(self);
        xfer::recheck_sources(self);
        self.emit_error(
            ErrorCode::RemovedFromCircle,
            "this device was removed from the circle by another device",
            None,
        );
        self.emit(Event::CircleChanged);
        self.emit(Event::TimelineChanged { item: None });
    }

    /// Waits (at most `limit`) until every live session has sent the
    /// roster of generation `gen`.
    async fn wait_roster_sent(&self, gen: u64, limit: Duration) {
        let deadline = time::Instant::now() + limit;
        loop {
            let pending = lock(&self.peers).values().any(|slot| {
                slot.session.as_ref().is_some_and(|s| {
                    s.conn.close_reason().is_none()
                        && !s.cancel.is_cancelled()
                        && s.roster_sent.load(Ordering::Relaxed) < gen
                })
            });
            if !pending || time::Instant::now() >= deadline {
                return;
            }
            time::sleep(Duration::from_millis(50)).await;
        }
    }
}

/// Gives up deliveries that waited longer than `Tuning::delivery_ttl` and
/// drops old saved retractions, now and then while the node runs.
fn spawn_expiry(inner: &Arc<Inner>) {
    let ttl = inner.cfg.tuning.delivery_ttl;
    let every = (ttl / 4).clamp(Duration::from_millis(100), Duration::from_secs(3600));
    let weak = Arc::downgrade(inner);
    let cancel = inner.shutdown.clone();
    inner.rt.spawn(async move {
        loop {
            {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let now = hlc::wall_ms();
                match inner.store.expire_deliveries(now, ttl) {
                    Ok(changed) => inner.deliveries_changed(&changed),
                    Err(e) => debug!("cannot expire deliveries: {e}"),
                }
                let _ = inner.store.prune_retracts(now);
            }
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = time::sleep(every) => {}
            }
        }
    });
}

fn load_settings(store: &Store, cfg: &NodeConfig) -> Result<Settings> {
    let relay_policy = match store.setting("relay_policy")? {
        Some(v) => v.parse().unwrap_or(RelayPolicy::Default),
        None => cfg.initial_relay_policy.unwrap_or(RelayPolicy::Default),
    };
    let slow_files = store
        .setting("slow_files")?
        .and_then(|v| v.parse().ok())
        .or(cfg.initial_slow_files)
        .unwrap_or(SlowFiles::AskAbove(cfg.tuning.default_slow_file_limit));
    let auto_download_limit = match store.setting("auto_download_limit")? {
        Some(v) if v == "none" => None,
        Some(v) => v.parse().ok(),
        None if cfg.platform.limits_auto_download() => Some(20 * 1024 * 1024),
        None => None,
    };
    let relay = RelayChoice::from_stored(store.setting("relay")?.as_deref());
    let server_url = store.setting("server_url")?.filter(|v| !v.is_empty());
    Ok(Settings {
        relay_policy,
        slow_files,
        auto_download_limit,
        relay,
        server_url,
    })
}

fn save_settings(store: &Store, s: &Settings) -> Result<()> {
    store.set_setting("relay_policy", Some(s.relay_policy.as_str()))?;
    store.set_setting("slow_files", Some(&s.slow_files.as_stored()))?;
    let limit = s
        .auto_download_limit
        .map(|l| l.to_string())
        .unwrap_or_else(|| "none".to_string());
    store.set_setting("auto_download_limit", Some(&limit))?;
    // "Nothing chosen" (official relay / server) is not stored.
    store.set_setting("relay", s.relay.as_stored())?;
    store.set_setting("server_url", s.server_url.as_deref())?;
    Ok(())
}

type SharedNodes = tokio::sync::Mutex<HashMap<PathBuf, Arc<Node>>>;
static SHARED: OnceLock<SharedNodes> = OnceLock::new();

/// The runtime used by [`Node::start_shared`]. Created on first use and
/// kept for the lifetime of the process.
fn shared_runtime() -> Result<Spawner> {
    Spawner::shared().map_err(|e| Error::Io(format!("cannot start runtime: {e}")))
}

/// A pending join request, as reported by [`Node::pending_pairing_requests`].
#[derive(Clone, Debug, serde::Serialize)]
pub struct PairingRequestInfo {
    /// Identifier to pass to [`Node::respond_pairing`].
    pub request_id: u64,
    /// Device asking to join.
    pub device: DeviceId,
    /// Name it announced.
    pub name: String,
    /// Platform it announced.
    pub platform: Platform,
}

/// Stream of [`Event`]s for one subscriber.
///
/// Every subscriber sees every event emitted after it subscribed. A
/// subscriber that falls more than the channel capacity behind receives
/// [`Event::Lagged`] instead of the events it missed.
#[derive(Debug)]
pub struct EventStream {
    rx: broadcast::Receiver<Event>,
}

impl EventStream {
    fn new(rx: broadcast::Receiver<Event>) -> Self {
        Self { rx }
    }

    /// Waits for the next event. Returns `None` after the node was dropped.
    /// Cancel safe: dropping the future loses no event.
    pub async fn recv(&mut self) -> Option<Event> {
        match self.rx.recv().await {
            Ok(ev) => Some(ev),
            Err(broadcast::error::RecvError::Lagged(missed)) => Some(Event::Lagged { missed }),
            Err(broadcast::error::RecvError::Closed) => None,
        }
    }

    /// Returns an event if one is ready, without waiting.
    pub fn try_recv(&mut self) -> Option<Event> {
        match self.rx.try_recv() {
            Ok(ev) => Some(ev),
            Err(broadcast::error::TryRecvError::Lagged(missed)) => Some(Event::Lagged { missed }),
            Err(_) => None,
        }
    }

    /// Converts into a `futures` compatible stream.
    pub fn into_stream(self) -> impl n0_future::Stream<Item = Event> + Send + Unpin + 'static {
        Box::pin(n0_future::stream::unfold(self, |mut events| async move {
            events.recv().await.map(|ev| (ev, events))
        }))
    }
}

/// A running FerryBeam node.
///
/// All methods may be called from any thread. Methods that are `async` must
/// be awaited on a Tokio runtime; the node itself was started on one and
/// keeps its background tasks there. Dropping the node stops it (without the
/// graceful connection close that [`Node::shutdown`] performs).
#[derive(Debug)]
pub struct Node {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Inner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inner").field("me", &self.me).finish()
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.inner.shutdown.cancel();
    }
}

impl Node {
    /// Starts a node: loads or creates the device identity, opens the
    /// database, binds the network endpoint and begins connecting to the
    /// other members of the circle.
    ///
    /// Never waits for a relay or a server: without any network the node
    /// starts normally and works on the local network only.
    pub async fn start(config: NodeConfig) -> Result<Node> {
        let rt = Spawner::current().ok_or_else(|| {
            Error::InvalidState(
                "Node::start must run inside a Tokio runtime; use Node::start_shared otherwise"
                    .into(),
            )
        })?;
        fs::create_private_dir(&config.data_dir)?;
        let data_lock = DataDirLock::acquire(&config.data_dir)?;
        let db_path = config.data_dir.join("ferrybeam.db");
        // No database but an identity: the data was cleared and the key
        // left behind (a partial delete). Clearing the data always means a
        // new device: other devices may still hold the old identity's
        // history, which a fresh database would contradict.
        if !crate::sys::db::exists(&db_path) && keystore::identity_exists(&config.data_dir) {
            info!("the database is gone; starting over with a new device identity");
            keystore::remove_identity(&config.data_dir)?;
        }
        let (secret, created) =
            keystore::load_or_create(&config.data_dir, config.key_protector.as_ref())?;
        if created {
            // The key must be in place before a database refers to it.
            fs::settle().await;
        }
        let me = DeviceId::from(secret.public());
        let store = Store::open(&db_path, me)?;
        let name = if config.device_name.trim().is_empty() {
            me.short()
        } else {
            config.device_name.trim().to_string()
        };
        let first_start = store.init_profile(&secret, &name, config.platform)?;
        if created && !first_start {
            return Err(Error::Storage(
                "the database belongs to a different device key".into(),
            ));
        }
        let settings = load_settings(&store, &config)?;
        let (events, _) = broadcast::channel(config.tuning.event_capacity.max(16));
        let (new_msgs, _) = broadcast::channel(1024);
        let (files_done, _) = broadcast::channel(256);
        let delivery: Arc<dyn OfflineDelivery> = config
            .offline_delivery
            .clone()
            .unwrap_or_else(|| Arc::new(NoDelivery));
        let inner = Arc::new(Inner {
            has_delivery: config.offline_delivery.is_some(),
            download_slots: Arc::new(Semaphore::new(
                config.tuning.max_concurrent_downloads.max(1),
            )),
            pairing: Mutex::new(PairingState::new(config.tuning.pairing_max_failures)),
            rt,
            cfg: config,
            store,
            secret,
            me,
            events,
            new_msgs,
            files_done,
            roster_gen: watch::channel(0).0,
            deliveries_gen: watch::channel(0).0,
            settings: RwLock::new(settings),
            policy_gen: watch::channel(0).0,
            path_override: watch::channel(None).0,
            net: RwLock::new(None),
            net_lock: tokio::sync::Mutex::new(()),
            peers: Mutex::new(HashMap::new()),
            peer_gen: watch::channel(0).0,
            conn_gen: watch::channel(0).0,
            downloads: Mutex::new(HashMap::new()),
            delivery,
            server: ServerLink::new(),
            shutdown: CancellationToken::new(),
            next_id: AtomicU64::new(1),
            instance: rand::random(),
            pairing_busy: watch::channel(0).0,
            io_busy: watch::channel(0).0,
            uploads: Mutex::new(HashMap::new()),
            upload_stops: Mutex::new(HashMap::new()),
            bytes_served: AtomicU64::new(0),
            pair_slots: Arc::new(Semaphore::new(crate::pair::MAX_PAIR_CONNECTIONS)),
            pair_sources: Mutex::new(Default::default()),
            storage_warned: Mutex::new((false, false)),
            moving_in: Mutex::new(Default::default()),
            ble: Default::default(),
            wifi_link: Default::default(),
            data_lock: Mutex::new(Some(data_lock)),
        });
        if server_link::active(&inner) {
            // The official relay refuses devices the server does not know,
            // so try to register first; never wait long for it.
            let timeout = inner.cfg.tuning.server_register_timeout;
            if !server_link::ensure_registered(&inner, timeout).await {
                info!("server not reachable at start; continuing, registration retries in the background");
            }
        }
        net::start(&inner).await?;
        server_link::spawn(&inner);
        xfer::sweep_stale_parts(&inner);
        crate::storage::sweep_orphans(&inner);
        xfer::resume_downloads(&inner);
        spawn_expiry(&inner);
        if inner.cfg.enable_ble {
            crate::ble_mgr::spawn_tick(&inner);
        }
        info!(
            device = %me.short(),
            version = env!("CARGO_PKG_VERSION"),
            "node started"
        );
        Ok(Node { inner })
    }

    /// Starts a node as a process-wide shared instance, or returns the one
    /// that is already running for the same data directory.
    ///
    /// Use this from applications where several components (for example the
    /// Dart bridge and an Android service) need the same node: the first
    /// call starts it, every later call with the same `data_dir` returns the
    /// same `Arc<Node>` and ignores the rest of `config`. After
    /// [`Node::shutdown`] the next call starts a fresh instance.
    ///
    /// The node runs on a Tokio runtime owned by this library, so this
    /// function may be awaited on any executor and the returned node keeps
    /// working when the caller's runtime goes away.
    pub async fn start_shared(config: NodeConfig) -> Result<Arc<Node>> {
        let rt = shared_runtime()?;
        fs::create_private_dir(&config.data_dir)?;
        let key = fs::canonicalize(&config.data_dir)?;
        let registry = SHARED.get_or_init(Default::default);
        let mut nodes = registry.lock().await;
        if let Some(node) = nodes.get(&key) {
            if !node.inner.shutdown.is_cancelled() {
                return Ok(node.clone());
            }
        }
        let node = rt
            .spawn(Node::start(config))
            .await
            .map_err(|e| Error::InvalidState(format!("node start task failed: {e}")))??;
        let node = Arc::new(node);
        nodes.insert(key, node.clone());
        Ok(node)
    }

    /// Blocking form of [`Node::start_shared`] for threads that are not
    /// inside an async runtime (JNI, plain threads). Must not be called from
    /// async code: it would block the executor (Tokio panics in that case).
    /// Not in a browser, where nothing may block.
    #[cfg(not(wasm_browser))]
    pub fn start_shared_blocking(config: NodeConfig) -> Result<Arc<Node>> {
        shared_runtime()?.block_on(Self::start_shared(config))
    }

    /// Runs one of this node's `async` methods to completion from a thread
    /// that is not inside an async runtime, e.g.
    /// `node.block_on(node.pair(ticket))`. Must not be called from async
    /// code (Tokio panics in that case). Not in a browser, where nothing
    /// may block.
    #[cfg(not(wasm_browser))]
    pub fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.inner.rt.block_on(future)
    }

    /// True when `data_dir` already contains a device identity.
    pub fn is_initialized(data_dir: &Path) -> bool {
        keystore::identity_exists(data_dir)
    }

    /// Whether this device is connected to its relay right now (the one the
    /// relay setting selects). `false` under the `Offline` policy, while the
    /// network is restarting, and while the relay cannot be reached. Cheap;
    /// meant to be polled by a user interface that tells the user when the
    /// relay has been out of reach for a while.
    pub fn relay_connected(&self) -> bool {
        self.inner.net().is_some_and(|net| net.relay_connected())
    }

    /// Information about this device.
    pub fn device(&self) -> Result<DeviceInfo> {
        let inner = &self.inner;
        let row = inner
            .store
            .member(&inner.me)?
            .ok_or_else(|| Error::Storage("own member row is missing".into()))?;
        let (relay_url, direct_addrs) = match inner.net() {
            Some(net) => {
                let addr = net.endpoint.addr();
                let relay = addr.relay_urls().next().map(|u| u.to_string());
                let direct: Vec<String> = addr.ip_addrs().map(|a| a.to_string()).collect();
                (relay, direct)
            }
            None => (None, Vec::new()),
        };
        Ok(DeviceInfo {
            id: inner.me,
            name: row.name,
            platform: row.platform,
            relay_url,
            direct_addrs,
        })
    }

    /// The group of devices: the members with their connection state.
    pub fn circle(&self) -> Result<Circle> {
        let inner = &self.inner;
        let roster_gen = *inner.roster_gen.borrow();
        let rows = inner.store.active_members()?;
        let peers = lock(&inner.peers);
        let mut members: Vec<Member> = rows
            .into_iter()
            .map(|m| {
                let is_self = m.device == inner.me;
                let slot = peers.get(&m.device);
                let rtt_ms = slot
                    .filter(|s| s.state != ConnState::Offline)
                    .and_then(|s| s.session.as_ref())
                    .and_then(|s| net::selected_path(&s.conn))
                    .map(|(_, rtt)| rtt.as_millis().min(u32::MAX as u128) as u32);
                Member {
                    id: m.device,
                    name: m.name,
                    platform: m.platform,
                    relay_url: m.relay_url,
                    is_self,
                    state: slot.map(|s| s.state).unwrap_or(ConnState::Offline),
                    in_sync: slot.is_some_and(|s| s.in_sync(roster_gen)),
                    rtt_ms,
                }
            })
            .collect();
        drop(peers);
        members.sort_by(|a, b| {
            b.is_self
                .cmp(&a.is_self)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(Circle { members })
    }

    /// Creates a single-use pairing ticket (`ferrybeam:pair:...`) of the
    /// given kind. A QR code and a text code are different tickets:
    ///
    /// * [`TicketKind::Qr`] lives for `Tuning::qr_ticket_ttl` (a minute).
    ///   Show it as a QR code and replace it with a new one every half of
    ///   that; the one before stays valid until its own time is up.
    /// * [`TicketKind::Text`] lives for `Tuning::ticket_ttl` (ten minutes).
    ///   It is what gets copied and pasted.
    ///
    /// The kind stays with this device (it is not part of the ticket): when
    /// the ticket is used, it decides whether the user is asked (see
    /// [`Node::pair`]). At most eight tickets of each kind are outstanding;
    /// [`Node::void_pairing_tickets`] voids them all.
    ///
    /// Shortly after the node started (or the network changed) the device
    /// may not be connected to its relay yet, and a ticket without the
    /// relay only works on the same network. So this waits for the relay,
    /// but at most until `Tuning::ticket_relay_wait` after the network
    /// started; afterwards it returns at once (without a relay when there
    /// is none, e.g. no internet access). Never waits under the `Offline`
    /// policy.
    pub async fn create_pairing_ticket(&self, kind: TicketKind) -> Result<String> {
        let inner = &self.inner;
        let net = inner.net().ok_or(Error::Shutdown)?;
        net.wait_for_relay(inner.cfg.tuning.ticket_relay_wait).await;
        if inner.shutdown.is_cancelled() {
            return Err(Error::Shutdown);
        }
        let addr = net.endpoint.addr();
        let secret: [u8; crate::ticket::SECRET_LEN] = rand::random();
        let ttl = match kind {
            TicketKind::Qr => inner.cfg.tuning.qr_ticket_ttl,
            TicketKind::Text => inner.cfg.tuning.ticket_ttl,
        };
        let expires_at_ms = hlc::wall_ms() + ttl.as_millis() as u64;
        lock(&inner.pairing).add_ticket(secret, kind, expires_at_ms);
        // A ticket is out: Bluetooth may be needed for the joiner.
        crate::ble_mgr::tickets_changed(inner);
        let ticket = PairingTicket {
            host: inner.me,
            relay_url: addr.relay_urls().next().map(|u| u.to_string()),
            direct_addrs: crate::ticket::select_ticket_addrs(addr.ip_addrs().copied()),
            secret,
            expires_at_ms,
        };
        info!(
            ?kind,
            relay = ticket.relay_url.is_some(),
            direct_addrs = ticket.direct_addrs.len(),
            "pairing: ticket created"
        );
        Ok(ticket.encode())
    }

    /// Voids every pairing ticket of this device that has not been used.
    /// Call it when the page that shows the codes is closed, and when the
    /// codes stop being in front of the user some other way (the app goes
    /// to the background, its window is hidden). A pairing that is already
    /// under way (its ticket was presented) goes on.
    pub fn void_pairing_tickets(&self) {
        lock(&self.inner.pairing).void_all();
        crate::ble_mgr::tickets_changed(&self.inner);
        info!("pairing: unused tickets voided");
    }

    /// Pairs this device with the device that issued `ticket` (its code
    /// was scanned or pasted here): the two exchange their rosters and each
    /// writes "the other one is present" ("Pairing" in
    /// `docs/architecture/membership.md`).
    /// Afterwards they are in one group, whatever happened between them
    /// before (a removal, leaving); where both had other devices with
    /// them, the two groups are one now. Nothing either device holds is
    /// deleted.
    ///
    /// Nobody is asked on this device: using the code was the consent. The
    /// device that showed the code asks its user ([`Event::PairingRequest`])
    /// only when a text code lets a device into a group it already has;
    /// then this call resolves once that user answered.
    ///
    /// On success both devices emit [`Event::Paired`].
    pub async fn pair(&self, ticket: &str) -> Result<()> {
        info!("pairing: using a code");
        let result = crate::pair::pair(&self.inner, ticket).await;
        match &result {
            Ok(()) => info!("pairing: done"),
            Err(e) => info!(code = e.code().as_str(), "pairing: failed: {e}"),
        }
        result
    }

    /// Answers a [`Event::PairingRequest`].
    pub fn respond_pairing(&self, request_id: u64, accept: bool) -> Result<()> {
        lock(&self.inner.pairing).respond(request_id, accept, &self.inner.pairing_busy, None)
    }

    /// Answers a [`Event::PairingRequest`] and waits until the other device
    /// has received the answer.
    ///
    /// With `accept = true` this resolves to `Ok` once the other device
    /// confirmed the pairing, and to
    /// [`Error::PairingInterrupted`] if it disconnected or did not confirm
    /// within ten seconds. In the latter case nothing changed here either:
    /// pairing again works. With `accept = false` it resolves once the
    /// refusal was sent.
    pub async fn respond_pairing_wait(&self, request_id: u64, accept: bool) -> Result<()> {
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        lock(&self.inner.pairing).respond(
            request_id,
            accept,
            &self.inner.pairing_busy,
            Some(done_tx),
        )?;
        done_rx
            .await
            .map_err(|_| Error::PairingInterrupted("the node stopped".into()))?
    }

    /// Join requests that are still waiting for an answer.
    pub fn pending_pairing_requests(&self) -> Vec<PairingRequestInfo> {
        lock(&self.inner.pairing).pending()
    }

    /// Removes a device from the group: nothing more is sent to it, nothing
    /// it sends is taken, and what was not delivered to it is cancelled.
    /// The other members (and the device itself) learn of it over their
    /// sessions or mailboxes. A device that is not a member: nothing
    /// happens. Passing this device's own id is the same as
    /// [`Node::leave_circle`]. A new pairing brings a removed device back.
    pub async fn remove_member(&self, id: DeviceId) -> Result<()> {
        let inner = &self.inner;
        if id == inner.me {
            return self.leave_circle().await;
        }
        if let Some((_record, outcome)) =
            inner
                .store
                .remove_member(&inner.secret, &id, hlc::wall_ms())?
        {
            inner.after_roster(outcome, true);
        }
        Ok(())
    }

    /// Leaves the group, at once: writes "this device is removed", tells
    /// the members it can (the connected ones, and every other one through
    /// its mailbox once), and goes on by itself. The messages held here
    /// stay; what was not delivered yet is not sent any more. Waits at most
    /// two seconds for the connected members.
    pub async fn leave_circle(&self) -> Result<()> {
        let inner = &self.inner;
        let members: Vec<DeviceId> = inner
            .store
            .active_members()?
            .into_iter()
            .map(|m| m.device)
            .filter(|d| *d != inner.me)
            .collect();
        if members.is_empty() {
            return Ok(());
        }
        let (record, outcome) = inner.store.leave(&inner.secret, hlc::wall_ms())?;
        // Over the live sessions: each sends the roster again, which is
        // this record now, and ends.
        let gen = {
            bump(&inner.roster_gen);
            *inner.roster_gen.borrow()
        };
        let farewell = Hello {
            records: vec![record],
            profiles: Vec::new(),
        };
        if inner.has_delivery {
            let items = members
                .iter()
                .filter(|d| inner.peer_state(d) == ConnState::Offline)
                .filter_map(|d| {
                    envelope::seal_roster(&farewell, d, envelope::MAX_ENVELOPE_BYTES)
                        .ok()
                        .map(|sealed| (*d, sealed, None))
                })
                .collect();
            inner.deliver_parcels(items);
        } else {
            server_link::deliver_farewell(inner, &members, &farewell);
        }
        inner.wait_roster_sent(gen, LEAVE_WAIT).await;
        xfer::stop_all_downloads(inner);
        inner.deliveries_changed(&outcome.cancelled);
        net::reconcile_peers(inner);
        xfer::recheck_sources(inner);
        inner.emit(Event::CircleChanged);
        inner.emit(Event::TimelineChanged { item: None });
        Ok(())
    }

    /// Changes the name of this device.
    pub fn rename(&self, name: &str) -> Result<()> {
        let inner = &self.inner;
        let name = name.trim();
        if name.is_empty() {
            return Err(Error::InvalidArgument("device name is empty".into()));
        }
        let row = inner
            .store
            .member(&inner.me)?
            .ok_or_else(|| Error::Storage("own member row is missing".into()))?;
        let outcome = inner.store.set_profile(
            &inner.secret,
            name,
            inner.cfg.platform,
            row.relay_url.as_deref(),
            hlc::wall_ms(),
        )?;
        inner.after_roster(outcome, true);
        Ok(())
    }

    /// Sends a text to `to` (`docs/architecture/messaging.md`). Errors:
    /// `InvalidArgument` (empty), `TooLarge` (over 1 MiB, or more than 64
    /// recipients), `NoRecipients` (nobody else to send to), `NotMember` (a
    /// named device is not another member).
    pub fn send_text(&self, text: &str, to: SendTo) -> Result<ItemId> {
        let inner = &self.inner;
        let msgs = inner.store.send_msgs(
            &inner.secret,
            &to,
            vec![(
                MsgBody::Text {
                    text: text.to_string(),
                },
                None,
            )],
        )?;
        inner.after_send(&msgs);
        msgs.first()
            .map(Msg::id)
            .ok_or_else(|| Error::Storage("the message was not written".into()))
    }

    /// Sends files to `to`. Directories are sent recursively; their files
    /// share a batch id and carry their relative path. The files are not
    /// copied: they are read from their current location when a recipient
    /// downloads them (desktop). Paths inside the data directory are
    /// refused, except files FerryBeam keeps (forwarding a received file).
    /// Errors: those of `send_text`, and the file errors listed under
    /// "Sending" in `docs/reference/core-api.md`.
    pub async fn send_files(&self, mut paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>> {
        if paths.is_empty() {
            return Err(Error::InvalidArgument("no files given".into()));
        }
        crate::storage::check_send_paths(&self.inner, &mut paths)?;
        self.check_send_to(&to)?;
        self.send_paths(paths, to).await
    }

    /// Moves the files (or folders) into FerryBeam (`<data_dir>/files/sent/`)
    /// and sends them from there to `to` (phones: the app passes the
    /// temporary copies it made of what the user picked; the originals
    /// disappear). The messages refer to the kept copies, recorded relative
    /// to the data directory. Errors: those of `send_files`, and
    /// `InvalidArgument` for paths inside the data directory.
    pub async fn send_files_moving(&self, paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>> {
        // Nothing is moved unless it can be sent.
        crate::storage::check_hand_over(&self.inner, &paths)?;
        self.check_send_to(&to)?;
        let inner = self.inner.clone();
        let dir = crate::storage::new_sent_dir(&inner);
        // Held until the messages are written (or the send failed).
        let _moving = crate::storage::MovingIn::new(&inner, dir.clone());
        let moved = self
            .inner
            .rt
            .spawn_blocking_io(async move { crate::storage::move_in(&inner, &paths, &dir).await })
            .await
            .map_err(|e| Error::Io(format!("moving files failed: {e}")))??;
        self.send_paths(moved, to).await
    }

    /// Checks the recipients before any file is read or moved (they are
    /// checked again when the messages are written).
    fn check_send_to(&self, to: &SendTo) -> Result<()> {
        let inner = &self.inner;
        let others: Vec<DeviceId> = inner
            .store
            .active_members()?
            .into_iter()
            .map(|m| m.device)
            .filter(|d| *d != inner.me)
            .collect();
        let named: Vec<DeviceId> = match to {
            SendTo::All => others.clone(),
            SendTo::Devices(list) => {
                let mut list: Vec<DeviceId> =
                    list.iter().copied().filter(|d| *d != inner.me).collect();
                list.sort();
                list.dedup();
                if list.iter().any(|d| !others.contains(d)) {
                    return Err(Error::NotMember);
                }
                list
            }
        };
        if named.is_empty() {
            return Err(Error::NoRecipients);
        }
        if named.len() > crate::msg::MAX_RECIPIENTS {
            return Err(Error::TooLarge(format!(
                "a message goes to at most {} devices",
                crate::msg::MAX_RECIPIENTS
            )));
        }
        Ok(())
    }

    async fn send_paths(&self, paths: Vec<PathBuf>, to: SendTo) -> Result<Vec<ItemId>> {
        let inner = self.inner.clone();
        // Every file is hashed before its message is written: the hash is
        // part of the signed message, so recipients can verify the content
        // whoever serves it. This reads each file once; progress is
        // reported with `SendPreparing` events.
        let send_id = inner.next_id();
        let reporter = inner.clone();
        let bodies = inner
            .rt
            .spawn_blocking_io(async move {
                let mut last = time::Instant::now();
                let mut first = true;
                xfer::collect_files(&paths, &mut |progress: xfer::Preparing| {
                    let finished = progress.bytes_done == progress.bytes_total
                        && progress.files_done == progress.files_total;
                    if first || finished || last.elapsed() >= Duration::from_millis(200) {
                        first = false;
                        last = time::Instant::now();
                        reporter.emit(Event::SendPreparing {
                            send_id,
                            files_done: progress.files_done,
                            files_total: progress.files_total,
                            bytes_done: progress.bytes_done,
                            bytes_total: progress.bytes_total,
                        });
                    }
                })
                .await
            })
            .await
            .map_err(|e| Error::Io(format!("file scan failed: {e}")))??;
        if bodies.is_empty() {
            return Err(Error::InvalidArgument(
                "nothing to send (empty folder)".into(),
            ));
        }
        let msgs = inner.store.send_msgs(&inner.secret, &to, bodies)?;
        inner.after_send(&msgs);
        Ok(msgs.iter().map(Msg::id).collect())
    }

    /// Reads a page of the timeline, newest first.    /// Reads a page of the timeline in `scope`, newest first. `before`
    /// (exclusive) is the oldest item of the previous page; `None` starts
    /// at the newest. Retractions and messages this version does not
    /// understand are not listed. Errors: `NotFound` (`before` is not a
    /// message held here).
    pub fn timeline(
        &self,
        scope: Scope,
        before: Option<ItemId>,
        limit: usize,
    ) -> Result<Vec<TimelineItem>> {
        let mut items = self.inner.store.timeline(
            &scope,
            before.as_ref(),
            limit.clamp(1, MAX_TIMELINE_PAGE),
        )?;
        self.fill_paths(&mut items);
        Ok(items)
    }

    /// The conversation list: "all devices" (when there are messages to all
    /// devices or at least two other members) and each other device that is
    /// a member now or has messages with this one.
    ///
    /// The order is the one to show, wherever the user picks a conversation
    /// or whom to send to: pinned conversations before the others
    /// ([`Node::set_pinned`]), and in each of the two parts conversations
    /// with messages, newest message first; members without messages, last
    /// joined first; "all devices" without messages; devices that are not
    /// members any more, newest message first.
    pub fn conversations(&self) -> Result<Vec<Conversation>> {
        let mut list = self.inner.store.conversations()?;
        for conversation in &mut list {
            if let Some(item) = conversation.last.as_mut() {
                self.fill_paths(std::slice::from_mut(item));
            }
        }
        Ok(list)
    }

    /// Pins a conversation (`All` or `With(device)`) to the top of
    /// [`Node::conversations`], or unpins it. Kept on this device only.
    /// Nothing happens when it is so already. Errors: `NotMember` (pinning
    /// a device that is not another member), `InvalidArgument`
    /// (`Everything`).
    pub fn set_pinned(&self, scope: Scope, pinned: bool) -> Result<()> {
        self.inner.store.set_pinned(&scope, pinned)
    }

    /// Reads one timeline item. `None` when unknown or deleted.
    pub fn item(&self, id: ItemId) -> Result<Option<TimelineItem>> {
        let mut item = self.inner.store.item(&id)?;
        if let Some(item) = item.as_mut() {
            self.fill_paths(std::slice::from_mut(item));
        }
        Ok(item)
    }

    /// Adds the live transfer path to file items with a running download.
    fn fill_paths(&self, items: &mut [TimelineItem]) {
        let downloads = lock(&self.inner.downloads);
        if downloads.is_empty() {
            return;
        }
        for item in items {
            if let (ItemContent::File(file), Some(handle)) =
                (&mut item.content, downloads.get(&item.id))
            {
                file.path = handle.current_path();
            }
        }
    }

    /// Files this device is serving to other devices right now (one entry
    /// per running upload stream), in the order they started. Use it to
    /// decide whether the app must stay alive (Android foreground service)
    /// and to show upload progress; changes are announced by
    /// [`Event::UploadProgress`].
    pub fn uploads(&self) -> Vec<Upload> {
        let mut list: Vec<Upload> = lock(&self.inner.uploads).values().cloned().collect();
        list.sort_by_key(|u| u.upload_id);
        list
    }

    /// Starts (or retries) downloading a file item.
    pub fn download(&self, item: ItemId) -> Result<()> {
        xfer::start_download(&self.inner, item)?;
        server_link::wake_for_file(&self.inner, &item);
        Ok(())
    }

    /// Cancels a running or waiting download and discards the partial file.
    pub fn cancel(&self, item: ItemId) -> Result<()> {
        let inner = &self.inner;
        let row = inner
            .store
            .file(&item)?
            .ok_or_else(|| Error::NotFound(format!("file item {item}")))?;
        info!(item = %item.short(), "download cancelled by the user");
        let unfinished = row.state.is_active()
            || (row.part_path.is_some()
                && !matches!(row.state, FileState::Done | FileState::Local));
        if !xfer::cancel_download(inner, &item) && unfinished {
            // No task is running (it just ended, or the download failed and
            // kept its partial file); discard what is there anyway.
            xfer::discard_part(inner, &item);
            inner
                .store
                .set_file_state(&item, FileState::Remote, None, None)?;
            inner.emit(Event::TimelineChanged { item: Some(item) });
        }
        Ok(())
    }

    /// Answers a [`Event::RelayConfirmNeeded`]: `allow = true` lets the file
    /// travel over a slow line (any of them: the user is asked once per
    /// file); `false` waits for a direct path. Errors: `NotFound`.
    pub fn confirm_relay(&self, item: ItemId, allow: bool) -> Result<()> {
        xfer::confirm_relay(&self.inner, item, allow)
    }

    /// Deletes a message on this device only. Its download stops, its
    /// partial file and the copy FerryBeam keeps of its file are deleted
    /// (exported copies and files outside FerryBeam stay); it never comes
    /// back here. When it is this device's message, what was not delivered
    /// of it is not sent any more. Other devices keep it. Errors:
    /// `NotFound`.
    pub fn delete(&self, item: ItemId) -> Result<()> {
        let inner = &self.inner;
        inner.store.delete_msg(&item)?;
        info!(item = %item.short(), "message deleted on this device");
        inner.forget_files(&[item]);
        inner.emit(Event::TimelineChanged { item: Some(item) });
        bump(&inner.deliveries_gen);
        Ok(())
    }

    /// Deletes a message here and on every other device involved in it
    /// (its author and recipients that are members): deletes it as
    /// [`Node::delete`] does, then sends them a retraction. Returns the id
    /// of the retraction (a message of this device that is not shown in
    /// the timeline; pass it to [`Node::wait_delivered`] to wait until it
    /// got out), or `None` when there was nobody else to tell. Errors:
    /// `NotFound`.
    pub fn delete_everywhere(&self, item: ItemId) -> Result<Option<ItemId>> {
        let inner = &self.inner;
        let (_, retract) = inner.store.delete_everywhere(&inner.secret, &item)?;
        info!(
            item = %item.short(),
            retraction = retract.is_some(),
            "message deleted everywhere"
        );
        inner.forget_files(&[item]);
        inner.emit(Event::TimelineChanged { item: Some(item) });
        match retract {
            Some(r) => {
                let id = r.id();
                inner.after_send(&[r]);
                Ok(Some(id))
            }
            None => {
                bump(&inner.deliveries_gen);
                Ok(None)
            }
        }
    }

    /// Waits until no delivery of these messages (this device's, including
    /// a retraction returned by [`Node::delete_everywhere`]) is `waiting`
    /// any more: each recipient confirmed it or it is in the recipient's
    /// mailbox (or it was given up). Returns `false` when `timeout` passes
    /// first. Messages of other devices count as done.
    pub async fn wait_delivered(&self, items: Vec<ItemId>, timeout: Duration) -> bool {
        let mut rx = self.inner.deliveries_gen.subscribe();
        let deadline = time::Instant::now() + timeout;
        loop {
            match self.inner.store.any_waiting(&items) {
                Ok(false) => return true,
                Ok(true) => {}
                Err(_) => return false,
            }
            tokio::select! {
                _ = time::sleep_until(deadline) => return false,
                _ = time::sleep(Duration::from_millis(200)) => {}
                r = rx.changed() => if r.is_err() { return false },
            }
        }
    }

    /// Copies the local copies of `items` into `dest_dir` (folders of the
    /// items' relative paths recreated, existing files never replaced) and
    /// records the export. Returns the new paths in the order of `items`.
    /// See "Preview and export" in `docs/architecture/file-transfer.md`.
    pub async fn export(&self, items: Vec<ItemId>, dest_dir: PathBuf) -> Result<Vec<PathBuf>> {
        let inner = self.inner.clone();
        self.inner
            .rt
            .spawn_blocking_io(
                async move { crate::storage::export(&inner, &items, &dest_dir).await },
            )
            .await
            .map_err(|e| Error::Io(format!("export failed: {e}")))?
    }

    /// Records that the application saved these files elsewhere itself.
    pub fn mark_exported(&self, items: Vec<ItemId>) -> Result<()> {
        crate::storage::mark_exported(&self.inner, &items)
    }

    /// "Delete from FerryBeam": deletes the copies FerryBeam keeps of these
    /// items; the timeline entries stay (received files can be downloaded
    /// again). Items being transferred are skipped (`busy`).
    pub fn delete_stored(&self, items: Vec<ItemId>) -> Result<CleanupReport> {
        crate::storage::delete_stored(&self.inner, &items)
    }

    /// Deletes kept files by rule; `dry_run` only counts. See "Deleting and
    /// cleanup" in `docs/architecture/file-transfer.md` for what is protected.
    pub fn cleanup(&self, rule: CleanupRule, dry_run: bool) -> Result<CleanupReport> {
        crate::storage::cleanup(&self.inner, rule, dry_run)
    }

    /// Space used by FerryBeam and the two warning conditions. Walks the
    /// data directory: do not call it on every frame.
    pub fn storage_usage(&self) -> Result<StorageUsage> {
        crate::storage::usage(&self.inner)
    }

    /// Current settings.
    pub fn settings(&self) -> Settings {
        self.inner.settings()
    }

    /// Replaces the settings. Changing the relay url, or switching to or
    /// from the `Offline` policy, restarts the network endpoint (connections
    /// drop and are re-established; running transfers resume by themselves).
    pub async fn set_settings(&self, settings: Settings) -> Result<()> {
        let inner = &self.inner;
        let mut new = settings;
        if let RelayChoice::Custom(url) = &new.relay {
            let url = url.trim();
            url.parse::<iroh::RelayUrl>()
                .map_err(|_| Error::InvalidArgument("relay url is not a valid url".into()))?;
            new.relay = RelayChoice::Custom(url.to_string());
        }
        if let Some(url) = &new.server_url {
            let url = url.trim();
            if url.is_empty() {
                new.server_url = None;
            } else {
                server_link::validate_url(url)?;
                new.server_url = Some(url.to_string());
            }
        }
        let old = inner.settings();
        if old == new {
            return Ok(());
        }
        save_settings(&inner.store, &new)?;
        *inner.settings.write().unwrap_or_else(|e| e.into_inner()) = new.clone();
        inner.bump_policy();
        server_link::settings_changed(inner);
        let offline_changed = (old.relay_policy == RelayPolicy::Offline)
            != (new.relay_policy == RelayPolicy::Offline);
        if offline_changed || old.relay != new.relay {
            // Rebind on the node's own runtime, whichever runtime the caller
            // is on.
            let node = inner.clone();
            inner
                .rt
                .spawn(async move {
                    // Leaving `Offline` with a server: register before the
                    // relay is dialed (no-op otherwise).
                    let timeout = node.cfg.tuning.server_register_timeout;
                    server_link::ensure_registered(&node, timeout).await;
                    net::restart(&node).await
                })
                .await
                .map_err(|e| Error::Network(format!("endpoint restart failed: {e}")))??;
        }
        Ok(())
    }

    /// Sets (or clears, with `None`) the push registration of this device
    /// and registers it with the server: an FCM token
    /// ([`PushRegistration::fcm`]) or an APNs device token with the app's
    /// bundle identifier and environment ([`PushRegistration::apns`]).
    ///
    /// The registration is saved in any case. Without a configured server
    /// (or with a custom `offline_delivery`) the call returns
    /// [`Error::Unsupported`]; the saved registration is used once a server
    /// url is set. With a server the registration happens in the background
    /// (also under the `Offline` policy it waits until the policy allows the
    /// server). An empty token counts as `None`.
    /// Errors: `InvalidArgument` (token longer than 4096 bytes or with
    /// whitespace; for APNs a token that is not hex or a missing topic),
    /// `Storage`, `Unsupported`.
    pub async fn set_push_token(&self, push: Option<PushRegistration>) -> Result<()> {
        let inner = &self.inner;
        let push = push
            .map(|mut p| {
                p.token = p.token.trim().to_string();
                p
            })
            .filter(|p| !p.token.is_empty());
        if let Some(p) = &push {
            if p.token.len() > 4096 || p.token.chars().any(char::is_whitespace) {
                return Err(Error::InvalidArgument(
                    "push token must be 1-4096 bytes without whitespace".into(),
                ));
            }
            if p.provider.is_apns() {
                let topic_ok = p.topic.as_deref().is_some_and(|t| {
                    !t.is_empty()
                        && t.len() <= 255
                        && t.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
                });
                if !p.token.bytes().all(|b| b.is_ascii_hexdigit()) || !topic_ok {
                    return Err(Error::InvalidArgument(
                        "an APNs token must be hex and come with the bundle identifier".into(),
                    ));
                }
            }
        }
        let saved = push
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(|e| Error::InvalidArgument(format!("push registration: {e}")))?;
        inner
            .store
            .set_setting(server_link::PUSH_TOKEN_KEY, saved.as_deref())?;
        // The push service only (never the token).
        info!(
            push = push.as_ref().map_or("none", |p| p.provider.as_str()),
            "push token saved"
        );
        if !server_link::configured(inner) {
            return Err(Error::Unsupported(
                "no server is configured; the token was saved for later".into(),
            ));
        }
        server_link::request_register(inner);
        Ok(())
    }

    /// Handles a push payload after the app was woken up: the JSON form of
    /// the FCM `data` map, `{"t": "mail"|"wake", "from": "<hex>", "p": "<base64>"}`.
    ///
    /// Applies the embedded envelope (if any) right away, then reads the
    /// mailbox (waits for it, bounded by the request timeout) and dials the
    /// sender. A failing mailbox read is not an error: it is retried in the
    /// background. Errors: `InvalidArgument` (payload is not valid JSON of
    /// that shape), `Unsupported` (no server configured).
    pub async fn handle_push(&self, payload: &str) -> Result<()> {
        server_link::handle_push(&self.inner, payload).await
    }

    /// The X25519 secret that opens mailbox envelopes addressed to this
    /// device ([`envelope::open_key`]). For a separate, small program that
    /// shows a notification for an envelope embedded in a push without
    /// starting a node (the iOS notification service extension). It is also
    /// the Ed25519 signing scalar, so it can sign as this device: it is as
    /// sensitive as the device key and must be kept like it (the platform's
    /// key store, same protection as the identity key; never in files,
    /// preferences or logs).
    pub fn envelope_open_key(&self) -> zeroize::Zeroizing<[u8; 32]> {
        envelope::open_key(&self.inner.secret)
    }

    /// State of the built-in server client.
    pub fn server_status(&self) -> ServerStatus {
        server_link::status(&self.inner)
    }

    /// Decrypts a mailbox envelope addressed to this device and takes in
    /// the roster rows and messages inside. Returns `true` when at
    /// least one of them was new. Errors: `Crypto` (not for this device,
    /// damaged, unknown version, nothing inside verifies), `TooLarge`,
    /// `NotMember` (nothing could be taken in because of who sent it).
    ///
    /// Safe to call with duplicates and in any order relative to direct
    /// connections.
    pub fn ingest_envelope(&self, envelope: &[u8]) -> Result<bool> {
        self.inner.ingest_envelope(envelope)
    }

    /// Subscribes to events. Each call returns an independent stream.
    pub fn events(&self) -> EventStream {
        EventStream::new(self.inner.events.subscribe())
    }

    /// Tells the node that the device's network changed (Android cannot
    /// detect this natively). Also retries all peers immediately.
    pub async fn network_changed(&self) {
        info!("network changed");
        if let Some(net) = self.inner.net() {
            net.restart_relay_epoch();
            net.endpoint.network_change().await;
            net.check_relay_return();
        }
        net::kick_all(&self.inner);
        server_link::network_changed(&self.inner);
        crate::ble_mgr::network_changed(&self.inner);
        // A session that rode on the old network may be dead without QUIC
        // knowing yet.
        crate::sync::request_check_all(&self.inner, "network changed");
    }

    /// Checks now whether every connected device still answers; those that
    /// do not are reported offline within seconds instead of after QUIC's
    /// idle timeout (about 30 s). For moments when presence may have
    /// changed unseen, e.g. the app returning to the foreground. Such a
    /// moment is also one to look for sessions that can leave Bluetooth.
    /// Returns at once; the outcome arrives as `Event::PeerState`.
    pub fn check_presence(&self) {
        if let Some(net) = self.inner.net() {
            net.check_relay_return();
        }
        crate::sync::request_check_all(&self.inner, "asked");
    }

    /// Attaches the platform's Bluetooth driver. Does nothing unless
    /// [`NodeConfig::enable_ble`] is set. A second call replaces the driver
    /// and forgets every link of the old one. See
    /// `docs/architecture/bluetooth.md`.
    pub fn ble_attach(&self, driver: Arc<dyn crate::ble::BleDriver>) {
        crate::ble_mgr::attach(&self.inner, driver);
    }

    /// Detaches the Bluetooth driver; every link is forgotten.
    pub fn ble_detach(&self) {
        crate::ble_mgr::detach(&self.inner);
    }

    /// Takes one event from the platform's Bluetooth side. Never blocks.
    pub fn ble_event(&self, event: crate::ble::BleEvent) {
        crate::ble_mgr::event(&self.inner, event);
    }

    /// Whether `link` has been recognized as a device that is a member of
    /// the circle right now. False for a link that is unknown, not
    /// recognized yet, or recognized as a removed or a joining device.
    /// Never blocks. For a platform that has to decide something about the
    /// device behind a link (Linux: whether the system may pair with it).
    pub fn ble_link_member(&self, link: u32) -> bool {
        crate::ble_mgr::link_member(&self.inner, link)
    }

    /// Attaches the platform's Wi-Fi link driver. A second call replaces the
    /// driver and ends the link made with the old one. Without a driver the
    /// node never makes or answers a Wi-Fi link. See
    /// `docs/architecture/wifi-link.md`.
    pub fn wifi_link_attach(&self, driver: Arc<dyn crate::wifi_link::WifiLinkDriver>) {
        crate::wifi_link_mgr::attach(&self.inner, driver);
    }

    /// Detaches the Wi-Fi link driver; a link that is up or being made ends
    /// (transfers on it go on over the usual connections).
    pub fn wifi_link_detach(&self) {
        crate::wifi_link_mgr::detach(&self.inner);
    }

    /// Takes one event from the platform's side of the Wi-Fi link. Never
    /// blocks.
    pub fn wifi_link_event(&self, event: crate::wifi_link::WifiLinkEvent) {
        crate::wifi_link_mgr::event(&self.inner, event);
    }

    /// Waits until every connected peer has a session with this device and
    /// was sent its current roster, or until `timeout` passes. Returns
    /// `true` when that holds for at least one peer and for every connected
    /// peer. Says nothing about messages (see [`Node::wait_delivered`]).
    pub async fn wait_synced(&self, timeout: Duration) -> bool {
        let mut rx = self.inner.peer_gen.subscribe();
        let deadline = time::Instant::now() + timeout;
        loop {
            if let Ok(circle) = self.circle() {
                let peers: Vec<&Member> = circle.members.iter().filter(|m| !m.is_self).collect();
                let connected: Vec<&&Member> = peers
                    .iter()
                    .filter(|m| m.state != ConnState::Offline)
                    .collect();
                if !connected.is_empty() && connected.iter().all(|m| m.in_sync) {
                    return true;
                }
            }
            tokio::select! {
                _ = time::sleep_until(deadline) => return false,
                // Poll as well.
                _ = time::sleep(Duration::from_millis(100)) => {}
                r = rx.changed() => if r.is_err() { return false },
            }
        }
    }

    /// Stops the node: closes all connections gracefully and stops every
    /// background task. The node cannot be used afterwards.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        if inner.shutdown.is_cancelled() {
            return;
        }
        // A pairing request that was just answered must reach the other
        // device first; otherwise it would see the pairing fail although
        // this device already recorded it as a member.
        let mut busy = inner.pairing_busy.subscribe();
        let _ = time::timeout(Duration::from_secs(5), busy.wait_for(|n| *n == 0)).await;
        // Membership may have changed a moment ago: let the server learn the
        // new `allow` list before this device goes quiet (at most 2 s).
        server_link::register_before_shutdown(inner).await;
        inner.shutdown.cancel();
        xfer::stop_all_downloads(inner);
        // The platform takes its network down; the other side is told.
        crate::wifi_link_mgr::stop(inner).await;
        net::stop(inner).await;
        // After the endpoint: its goodbyes may still travel over Bluetooth.
        crate::ble_mgr::detach(inner);
        // Let transfer tasks notice the cancellation and close their files,
        // then close the database, so that nothing in the data directory is
        // held open when this returns (it can be deleted right away).
        let mut io = inner.io_busy.subscribe();
        if time::timeout(Duration::from_secs(3), io.wait_for(|n| *n == 0))
            .await
            .is_err()
        {
            warn!("transfer tasks did not stop in time; files may still be open");
        }
        // What was renamed or removed last has reached the file system.
        fs::settle().await;
        inner.store.close();
        // Allow a new node on the same data directory right away.
        lock(&inner.data_lock).take();
        info!(device = %inner.me.short(), "node stopped");
    }

    /// Test hook: makes every policy decision behave as if all connections
    /// used the given kind of path (`None` = use the real path).
    #[cfg(feature = "test-utils")]
    pub fn debug_set_path_override(&self, state: Option<ConnState>) {
        self.inner.path_override.send_replace(state);
    }

    /// Test hook: which device dialed the current sync session with `peer`.
    #[cfg(feature = "test-utils")]
    pub fn debug_session_dialer(&self, peer: DeviceId) -> Option<DeviceId> {
        lock(&self.inner.peers)
            .get(&peer)
            .and_then(|slot| slot.session.as_ref())
            .map(|session| session.dialer)
    }

    /// Test hook: the id of the current sync session with `peer` (a new
    /// connection gets a new id).
    #[cfg(feature = "test-utils")]
    pub fn debug_session_id(&self, peer: DeviceId) -> Option<u64> {
        lock(&self.inner.peers)
            .get(&peer)
            .and_then(|slot| slot.session.as_ref())
            .map(|session| session.id)
    }

    /// Test hook: `WifiLink` frames this node has sent since start.
    #[cfg(feature = "test-utils")]
    pub fn debug_wifi_link_frames(&self) -> u64 {
        self.inner.wifi_link.frames_sent.load(Ordering::Relaxed)
    }

    /// Test hook: how often the Wi-Fi link's task has woken up since start.
    #[cfg(feature = "test-utils")]
    pub fn debug_wifi_link_wakes(&self) -> u64 {
        self.inner.wifi_link.wakes.load(Ordering::Relaxed)
    }

    /// Test hook: whether this device dialed the connection of its Wi-Fi
    /// link, and the address of the other side's link endpoint (`None`: no
    /// link is ready).
    #[cfg(feature = "test-utils")]
    pub fn debug_wifi_link(&self) -> Option<(bool, std::net::SocketAddr)> {
        self.inner.wifi_link.debug()
    }

    /// Test hook: this device's roster.
    #[cfg(feature = "test-utils")]
    pub fn debug_roster(&self) -> Hello {
        self.inner.store.roster_hello()
    }

    /// Test hook: takes in roster rows as if a peer had sent them.
    #[cfg(feature = "test-utils")]
    pub fn debug_merge_roster(&self, hello: &Hello) -> Result<()> {
        let outcome = self
            .inner
            .store
            .merge_roster(&self.inner.secret, hello, hlc::wall_ms())?;
        self.inner.after_roster(outcome, false);
        Ok(())
    }

    /// Test hook: the signed message `id` as held here.
    #[cfg(feature = "test-utils")]
    pub fn debug_message(&self, id: ItemId) -> Option<Msg> {
        self.inner.store.msg(&id).ok().flatten()
    }

    /// Test hook: takes in messages as if they had come from the mailbox
    /// (`via = None`) or over a direct connection with `via`; returns the
    /// answers that would be sent.
    #[cfg(feature = "test-utils")]
    pub fn debug_receive_msgs(
        &self,
        msgs: &[Msg],
        via: Option<DeviceId>,
    ) -> Result<Vec<crate::store::Verdict>> {
        let outcome = self.inner.receive_msgs(msgs, via)?;
        Ok(outcome.verdicts.into_iter().map(|(_, v)| v).collect())
    }

    /// Test hook: asks `source` for the file of `item` as a download would,
    /// and returns the status it answers with (`"Ok"`, `"NotFound"`, ...).
    #[cfg(feature = "test-utils")]
    pub async fn debug_request_file(&self, source: DeviceId, item: ItemId) -> Result<String> {
        let status = xfer::debug_request(&self.inner, source, item).await?;
        Ok(format!("{status:?}"))
    }

    /// Test hook: every message held here (retractions included), oldest
    /// first.
    #[cfg(feature = "test-utils")]
    pub fn debug_messages(&self) -> Vec<Msg> {
        self.inner.store.all_msgs().unwrap_or_default()
    }

    /// Test hook: number of messages held here (any kind).
    #[cfg(feature = "test-utils")]
    pub fn debug_msg_count(&self) -> u64 {
        self.inner.store.msg_count().unwrap_or(0)
    }

    /// Test hook: retractions kept for messages that did not arrive.
    #[cfg(feature = "test-utils")]
    pub fn debug_saved_retracts(&self) -> u64 {
        self.inner.store.saved_retracts().unwrap_or(0)
    }

    /// Test hook: file bytes this node has served to others since start.
    #[cfg(feature = "test-utils")]
    pub fn debug_bytes_served(&self) -> u64 {
        self.inner.bytes_served.load(Ordering::Relaxed)
    }

    /// Test hook: counters of the built-in server client.
    #[cfg(feature = "test-utils")]
    pub fn debug_server_stats(&self) -> std::collections::BTreeMap<&'static str, u64> {
        let s = &self.inner.server.stats;
        let get = |c: &AtomicU64| c.load(Ordering::Relaxed);
        [
            ("registrations", get(&s.registrations)),
            ("envelopes_sent", get(&s.envelopes_sent)),
            ("ops_sent", get(&s.ops_sent)),
            ("rate_limited", get(&s.rate_limited)),
            ("envelopes_fetched", get(&s.envelopes_fetched)),
            ("envelopes_skipped", get(&s.envelopes_skipped)),
            ("wakes_sent", get(&s.wakes_sent)),
            ("deliveries_refused", get(&s.deliveries_refused)),
        ]
        .into_iter()
        .collect()
    }
}

#[allow(dead_code)]
fn _assert_send_sync() {
    fn check<T: Send + Sync>() {}
    check::<Node>();
    check::<EventStream>();
}
