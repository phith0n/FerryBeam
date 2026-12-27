//! Built-in offline delivery through `ferrybeam-server` ("Server mailbox"
//! and "Wake-up" in `docs/architecture/messaging.md`).
//!
//! Active only when a server is in use (`Inner::server_url`: the setting,
//! or the official server when it is unset), no custom
//! [`crate::OfflineDelivery`] was configured and the relay policy is not
//! `Offline`. Without a server nothing in here sends a request.
//!
//! One background task per node does all the scheduled work, one step at a
//! time: registration (`PUT /v1/device` with the full state), reading the
//! mailbox, mailing the roster and messages, and wake requests. `handle_push` and
//! the start-up registration run the same functions directly.
//!
//! * Registration is redone whenever the wanted state (members, push token)
//!   differs from what the server last accepted, and after the server
//!   answered `not_found` to a mailbox read.
//! * When this device changes the roster, the devices it has to be mailed
//!   to are noted in the database (`outbox` table); outgoing messages wait
//!   as `waiting` deliveries. Both are packed per recipient into envelopes
//!   of at most 16 KB and posted. A device leaves the `outbox` when the
//!   post succeeded or when a direct session with it starts (the roster is
//!   the first thing sent there); a message becomes
//!   `mailed` when the post succeeded (and `delivered` only when the
//!   recipient confirms it over a direct connection).
//! * `rate_limited` blocks every server request until `Retry-After` passed;
//!   other transient failures back off exponentially.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

use ferrybeam_api::{
    auth::DeviceKey,
    client::{Client, ClientError},
    types::{self as api, PushPayload, PushRegistration, RegisterDeviceRequest},
    ErrorCode as ApiCode,
};
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};
use zeroize::Zeroizing;

use crate::{
    envelope,
    error::{Error, ErrorCode, Result},
    hlc,
    msg::{Msg, MsgBody},
    net,
    node::{lock, Inner},
    roster::Hello,
    sys::time::{self, Instant},
    types::{ConnState, DeviceId, Event, ItemId, Plan, RelayChoice, RelayPolicy, ServerStatus},
};

/// Settings key of the push registration (JSON of [`PushRegistration`]).
pub(crate) const PUSH_TOKEN_KEY: &str = "push_token";
/// Settings key that is set from leaving the group until the server was told.
pub(crate) const LEFT_KEY: &str = "plan_left";
/// Removed devices reported per registration at most (the server takes 512).
const MAX_REMOVED: usize = 256;
/// Settings key of the plan the server last reported (JSON of [`SavedPlan`]).
const PLAN_KEY: &str = "plan";
/// Coming to the foreground asks about the plan again when the last answer
/// is older than this.
const PLAN_RECHECK_MIN: Duration = Duration::from_secs(300);
/// Envelopes requested per mailbox page.
const FETCH_PAGE: u32 = 100;
/// Operations created within this window go out in one envelope.
const BATCH_DELAY: Duration = Duration::from_millis(300);
/// A wake request waits this long first; a peer that connects in the
/// meantime is not woken.
const WAKE_GRACE: Duration = Duration::from_secs(5);
/// Wake requests sent per minute at most (the server allows 6).
const WAKES_PER_MINUTE: usize = 5;
/// A recipient whose mailbox is full is retried after this long.
const MAILBOX_FULL_PAUSE: Duration = Duration::from_secs(600);
/// A recipient that refused a delivery (`forbidden` / `not_found`, usually
/// because it has not re-registered after a membership change yet) is
/// retried after this long, doubling up to `REFUSED_RETRY_MAX` (both capped
/// by `Tuning::server_retry_max`).
const REFUSED_RETRY_MIN: Duration = Duration::from_secs(30);
const REFUSED_RETRY_MAX: Duration = Duration::from_secs(300);
/// Upper bound for the registration attempted while shutting down.
const SHUTDOWN_REGISTER_TIMEOUT: Duration = Duration::from_secs(2);
/// Used when a `rate_limited` answer has no `Retry-After`.
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(30);
/// Roster entries in the outbox older than the server's mailbox lifetime
/// are dropped.
const OUTBOX_MAX_AGE_MS: u64 = 7 * 24 * 3600 * 1000;
/// Smallest envelope budget after `too_large` answers.
const MIN_ENVELOPE: usize = 1024;
const IDLE: Duration = Duration::from_secs(3600);

/// What the server last accepted for this device.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Registration {
    allow: Vec<DeviceId>,
    token: Option<PushRegistration>,
    /// Devices the roster says were removed from the group.
    removed: Vec<DeviceId>,
    /// This device left its group and has not told the server yet.
    left: bool,
}

/// The plan a server last reported for this device, and which server.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct SavedPlan {
    server: String,
    expires_at_ms: u64,
    #[serde(default)]
    relay_file_cap: Option<u64>,
}

struct LinkState {
    client: Option<(String, Client)>,
    /// What the server last said about the plan (kept in the settings).
    plan: Option<SavedPlan>,
    /// When the server last answered a registration.
    plan_asked: Option<Instant>,
    /// When to register again only to learn the plan.
    plan_refresh_at: Option<Instant>,
    /// A plan covered this device when last looked at.
    plan_live: bool,
    /// `None` = not registered (with the current client).
    registered: Option<Registration>,
    /// Members or push token may have changed.
    dirty: bool,
    register_failures: u32,
    register_retry_at: Option<Instant>,
    /// A registration failed while the endpoint was running, so the relay
    /// may have refused us; reconnect once registration succeeds.
    relay_kick: bool,
    need_fetch: bool,
    next_poll: Option<Instant>,
    fetch_failures: u32,
    blocked_until: Option<Instant>,
    outbox_nonempty: bool,
    outbox_due: Option<Instant>,
    outbox_failures: u32,
    paused: HashMap<DeviceId, Instant>,
    /// Recipients that refuse deliveries (`forbidden` / `not_found`): when
    /// the refusals started and how many there were.
    refused: HashMap<DeviceId, (Instant, u32)>,
    notified: HashSet<(DeviceId, ErrorCode)>,
    wake_pending: HashMap<DeviceId, Instant>,
    wake_last: HashMap<DeviceId, Instant>,
    wake_log: VecDeque<Instant>,
    wake_blocked_until: Option<Instant>,
    max_envelope: usize,
}

impl Default for LinkState {
    fn default() -> Self {
        Self {
            client: None,
            plan: None,
            plan_asked: None,
            plan_refresh_at: None,
            plan_live: false,
            registered: None,
            dirty: true,
            register_failures: 0,
            register_retry_at: None,
            relay_kick: false,
            need_fetch: true,
            next_poll: None,
            fetch_failures: 0,
            blocked_until: None,
            outbox_nonempty: false,
            outbox_due: None,
            outbox_failures: 0,
            paused: HashMap::new(),
            refused: HashMap::new(),
            notified: HashSet::new(),
            wake_pending: HashMap::new(),
            wake_last: HashMap::new(),
            wake_log: VecDeque::new(),
            wake_blocked_until: None,
            max_envelope: envelope::MAX_ENVELOPE_BYTES,
        }
    }
}

/// Counters for tests and diagnostics.
#[derive(Default)]
pub(crate) struct Stats {
    pub registrations: AtomicU64,
    pub envelopes_sent: AtomicU64,
    pub ops_sent: AtomicU64,
    pub rate_limited: AtomicU64,
    pub envelopes_fetched: AtomicU64,
    pub envelopes_skipped: AtomicU64,
    pub wakes_sent: AtomicU64,
    pub deliveries_refused: AtomicU64,
}

/// Per-node state of the server client.
pub(crate) struct ServerLink {
    state: Mutex<LinkState>,
    kick: Arc<Notify>,
    fetch_lock: tokio::sync::Mutex<()>,
    /// Held while a registration (or a redeem, which depends on what the
    /// server was last told) is under way: they go one after the other.
    register_lock: tokio::sync::Mutex<()>,
    pub stats: Stats,
}

impl ServerLink {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(LinkState::default()),
            kick: Arc::new(Notify::new()),
            fetch_lock: tokio::sync::Mutex::new(()),
            register_lock: tokio::sync::Mutex::new(()),
            stats: Stats::default(),
        }
    }
}

fn bump(counter: &AtomicU64) {
    counter.fetch_add(1, Ordering::Relaxed);
}

fn to_api(id: &DeviceId) -> api::DeviceId {
    api::DeviceId::from_bytes(*id.as_bytes())
}

fn backoff(inner: &Inner, failures: u32) -> Duration {
    let t = &inner.cfg.tuning;
    let factor = 1u32 << failures.saturating_sub(1).min(16);
    t.server_retry_min
        .saturating_mul(factor)
        .min(t.server_retry_max)
}

/// A server is in use and the built-in client is in use.
pub(crate) fn configured(inner: &Inner) -> bool {
    !inner.has_delivery && inner.server_url().is_some()
}

/// Configured, and the relay policy allows talking to the server.
pub(crate) fn active(inner: &Inner) -> bool {
    configured(inner)
        && inner.settings().relay_policy != RelayPolicy::Offline
        && !inner.shutdown.is_cancelled()
}

/// Checks that `url` can be used as a server url.
pub(crate) fn validate_url(url: &str) -> Result<()> {
    Client::new(url, DeviceKey::generate())
        .map(|_| ())
        .map_err(|e| Error::InvalidArgument(format!("server url: {e}")))
}

/// The client for the current settings, built on first use. `None` when
/// the server must not be contacted.
fn client(inner: &Inner) -> Option<Client> {
    if !active(inner) {
        return None;
    }
    let url = inner.server_url()?;
    let mut st = lock(&inner.server.state);
    if let Some((current, client)) = &st.client {
        if *current == url {
            return Some(client.clone());
        }
    }
    let seed = Zeroizing::new(inner.secret.to_bytes());
    let timeout = inner.cfg.tuning.server_request_timeout;
    let built = Client::builder(url.clone(), DeviceKey::from_secret_bytes(&seed))
        .timeout(timeout)
        .connect_timeout(timeout.min(Duration::from_secs(8)))
        .build();
    match built {
        Ok(client) => {
            let had_client = st.client.is_some();
            st.client = Some((url, client.clone()));
            st.registered = None;
            st.dirty = true;
            st.register_failures = 0;
            st.register_retry_at = None;
            st.need_fetch = true;
            st.blocked_until = None;
            st.relay_kick |= had_client;
            Some(client)
        }
        Err(e) => {
            warn!("server url is unusable: {e}");
            st.client = None;
            None
        }
    }
}

fn kick(inner: &Inner) {
    inner.server.kick.notify_one();
}

/// The registration this device wants the server to hold.
fn wanted(inner: &Inner) -> Result<Registration> {
    // A device that is out itself knows no other device any more, so it
    // reports nobody.
    let (members, gone): (Vec<_>, Vec<_>) = inner
        .store
        .all_members()?
        .into_iter()
        .filter(|m| m.device != inner.me)
        .partition(|m| m.active);
    let mut allow: Vec<DeviceId> = members.into_iter().map(|m| m.device).collect();
    allow.sort();
    let mut removed: Vec<DeviceId> = gone.into_iter().map(|m| m.device).collect();
    removed.sort();
    removed.truncate(MAX_REMOVED);
    let left = inner.store.setting(LEFT_KEY)?.is_some();
    // A value that does not parse counts as none.
    let token = inner
        .store
        .setting(PUSH_TOKEN_KEY)?
        .and_then(|saved| serde_json::from_str::<PushRegistration>(&saved).ok());
    Ok(Registration {
        allow,
        token,
        removed,
        left,
    })
}

/// Why a server interaction failed.
#[derive(Debug)]
enum Failure {
    Server(ClientError),
    Local(Error),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Server(e) => write!(f, "{e}"),
            Failure::Local(e) => write!(f, "{e}"),
        }
    }
}

impl Failure {
    fn code(&self) -> Option<ApiCode> {
        match self {
            Failure::Server(e) => e.code(),
            Failure::Local(_) => None,
        }
    }
}

/// Records a `rate_limited` answer; returns true when it was one.
fn note_rate_limit(inner: &Inner, error: &ClientError) -> bool {
    if error.code() != Some(ApiCode::RateLimited) {
        return false;
    }
    bump(&inner.server.stats.rate_limited);
    let wait = error
        .retry_after()
        .unwrap_or(DEFAULT_RETRY_AFTER)
        .max(Duration::from_millis(500));
    info!("server rate limited this device for {wait:?}");
    let until = Instant::now() + wait;
    let mut st = lock(&inner.server.state);
    st.blocked_until = Some(st.blocked_until.map_or(until, |t| t.max(until)));
    true
}

async fn register_now(inner: &Arc<Inner>, client: &Client) -> std::result::Result<(), Failure> {
    let _one_at_a_time = inner.server.register_lock.lock().await;
    register_locked(inner, client).await
}

/// [`register_now`] for a caller that holds the registration lock.
async fn register_locked(inner: &Arc<Inner>, client: &Client) -> std::result::Result<(), Failure> {
    let mut want = wanted(inner).map_err(Failure::Local)?;
    let request = RegisterDeviceRequest {
        platform: api::Platform::parse(inner.cfg.platform.as_str()),
        push: want.token.clone(),
        allow: want.allow.iter().map(to_api).collect(),
        removed: want.removed.iter().map(to_api).collect(),
        left: want.left,
    };
    let response = client
        .register_device(&request)
        .await
        .map_err(Failure::Server)?;
    if want.left {
        // Told once: a plan this device gets later is its own.
        if let Err(e) = inner.store.set_setting(LEFT_KEY, None) {
            warn!("the note about leaving could not be cleared: {e}");
        }
        want.left = false;
    }
    bump(&inner.server.stats.registrations);
    let limit = usize::try_from(response.limits.max_envelope_bytes).unwrap_or(usize::MAX);
    note_plan(inner, response.plan);
    let kick_relay = {
        let mut st = lock(&inner.server.state);
        let now = Instant::now();
        st.plan_asked = Some(now);
        st.plan_refresh_at = Some(now + inner.cfg.tuning.plan_refresh_interval);
        st.registered = Some(want);
        st.dirty = false;
        st.register_failures = 0;
        st.register_retry_at = None;
        st.need_fetch = true;
        st.max_envelope = limit.clamp(MIN_ENVELOPE, envelope::MAX_ENVELOPE_BYTES);
        std::mem::take(&mut st.relay_kick)
    };
    // The push service only (never the token).
    let push = request
        .push
        .as_ref()
        .map_or("none", |p| p.provider.as_str());
    info!(
        members = request.allow.len(),
        push, "registered with the server"
    );
    if kick_relay {
        // The relay refuses unregistered devices; iroh keeps redialing it
        // with its own backoff (at most 16 s). Nudge the endpoint and the
        // dial loops so connections come back as soon as possible.
        let node = inner.clone();
        inner.rt.spawn(async move {
            if let Some(net) = node.net() {
                if net.relay_enabled {
                    net.endpoint.network_change().await;
                }
            }
            net::kick_all(&node);
        });
    }
    Ok(())
}

fn note_register_failure(inner: &Inner, failure: &Failure, net_running: bool) {
    if let Failure::Server(e) = failure {
        note_rate_limit(inner, e);
    }
    let mut st = lock(&inner.server.state);
    st.register_failures += 1;
    let wait = backoff(inner, st.register_failures);
    st.register_retry_at = Some(Instant::now() + wait);
    if st.plan_refresh_at.is_some() {
        st.plan_refresh_at = st.register_retry_at;
    }
    if net_running || st.registered.is_none() {
        st.relay_kick = true;
    }
    if st.register_failures <= 3 {
        info!("server registration failed (retry in {wait:?}): {failure}");
    } else {
        debug!("server registration failed (retry in {wait:?}): {failure}");
    }
}

/// Registers now unless the server already holds the wanted state. Waits at
/// most `timeout`. Returns whether the device is registered afterwards.
pub(crate) async fn ensure_registered(inner: &Arc<Inner>, timeout: Duration) -> bool {
    let Some(client) = client(inner) else {
        return false;
    };
    let current = lock(&inner.server.state).registered.clone();
    if current.is_some() && current == wanted(inner).ok() {
        return true;
    }
    let net_running = inner.net().is_some();
    match time::timeout(timeout, register_now(inner, &client)).await {
        Ok(Ok(())) => true,
        Ok(Err(failure)) => {
            note_register_failure(inner, &failure, net_running);
            false
        }
        Err(_) => {
            let failure = Failure::Local(Error::Network("registration timed out".into()));
            note_register_failure(inner, &failure, net_running);
            false
        }
    }
}

/// Called by `Node::shutdown` before anything stops: if the server does not
/// hold the wanted registration yet (for example the circle changed a moment
/// ago), try to send it, waiting at most two seconds.
pub(crate) async fn register_before_shutdown(inner: &Arc<Inner>) {
    if !active(inner) {
        return;
    }
    let current = lock(&inner.server.state).registered.clone();
    if current.is_some() && current == wanted(inner).ok() {
        return;
    }
    let node = inner.clone();
    let task = inner.rt.spawn(async move {
        ensure_registered(&node, SHUTDOWN_REGISTER_TIMEOUT).await;
    });
    let limit = SHUTDOWN_REGISTER_TIMEOUT + Duration::from_millis(200);
    let _ = time::timeout(limit, task).await;
}

/// Reads the plan saved by an earlier run. Called before the first
/// registration, whose answer replaces it.
pub(crate) fn load_plan(inner: &Inner) {
    if let Ok(Some(saved)) = inner.store.setting(PLAN_KEY) {
        // A value that does not parse counts as none.
        lock(&inner.server.state).plan = serde_json::from_str(&saved).ok();
        let covered = plan(inner).is_some();
        lock(&inner.server.state).plan_live = covered;
    }
}

/// The mailbox answer says when this device's plan ends (0 = none): when
/// that is news, register again to learn the plan.
fn note_plan_hint(inner: &Inner, expires_at_ms: u64) {
    let mut st = lock(&inner.server.state);
    let known = st.plan.as_ref().map_or(0, |p| p.expires_at_ms);
    let ended = |t: u64| t <= hlc::wall_ms();
    if known != expires_at_ms && !(ended(known) && ended(expires_at_ms)) {
        st.plan_refresh_at = Some(Instant::now());
    }
}

/// Takes in what the server says about this device's plan. Returns whether
/// the device became covered by it.
fn note_plan(inner: &Arc<Inner>, plan: Option<api::Plan>) -> bool {
    let new = plan.map(|p| SavedPlan {
        server: inner.server_url().unwrap_or_default(),
        expires_at_ms: p.expires_at_ms,
        relay_file_cap: p.relay_file_cap_bytes,
    });
    let was_covered = self::plan(inner).is_some();
    {
        let mut st = lock(&inner.server.state);
        if st.plan == new {
            return false;
        }
        st.plan = new.clone();
    }
    let saved = new.as_ref().and_then(|p| serde_json::to_string(p).ok());
    if let Err(e) = inner.store.set_setting(PLAN_KEY, saved.as_deref()) {
        warn!("the plan could not be saved: {e}");
    }
    let covered = self::plan(inner).is_some();
    lock(&inner.server.state).plan_live = covered;
    inner.bump_policy();
    inner.emit(Event::PlanChanged);
    if !was_covered && covered {
        info!("this device is covered by a plan now");
    }
    !was_covered && covered
}

/// The official relay picks a connection's speed when a device connects.
/// After the user redeemed a code here, connect again so the plan's speed
/// applies at once; other devices get it when the relay next asks.
fn reconnect_for_plan(inner: &Arc<Inner>) {
    let running = inner.net().is_some_and(|net| net.relay_enabled);
    if !running || inner.settings().relay != RelayChoice::Official {
        return;
    }
    let node = inner.clone();
    inner.rt.spawn(async move {
        // A start that fails leaves the device without a network: try again.
        for wait in [0, 2, 10, 30] {
            time::sleep(Duration::from_secs(wait)).await;
            match net::restart(&node).await {
                Ok(()) | Err(Error::Shutdown) => return,
                Err(e) => warn!("reconnecting for the plan failed: {e}"),
            }
        }
    });
}

/// The plan that covers this device right now, if any: what the server in
/// use last reported, until its end.
pub(crate) fn plan(inner: &Inner) -> Option<Plan> {
    if !configured(inner) {
        return None;
    }
    let saved = lock(&inner.server.state).plan.clone()?;
    if saved.expires_at_ms <= hlc::wall_ms() || inner.server_url()? != saved.server {
        return None;
    }
    Some(Plan {
        expires_at_ms: saved.expires_at_ms,
        relay_file_cap: saved.relay_file_cap,
    })
}

/// Announces a plan that ran out. Returns when the running one ends.
fn watch_plan_end(inner: &Inner) -> Option<Instant> {
    let plan = plan(inner);
    let was_live = std::mem::replace(&mut lock(&inner.server.state).plan_live, plan.is_some());
    if was_live && plan.is_none() {
        info!("the plan has ended");
        inner.bump_policy();
        inner.emit(Event::PlanChanged);
    }
    let left = plan?.expires_at_ms.saturating_sub(hlc::wall_ms());
    Instant::now().checked_add(Duration::from_millis(left))
}

/// Largest file that may travel over the official relay: the built-in cap,
/// or the plan's when that is higher.
pub(crate) fn relay_file_cap(inner: &Inner) -> Option<u64> {
    let built_in = inner.cfg.tuning.shared_relay_file_cap?;
    let plan = plan(inner).and_then(|p| p.relay_file_cap);
    Some(plan.map_or(built_in, |cap| cap.max(built_in)))
}

/// Applies an activation code to this device's group.
pub(crate) async fn redeem(inner: &Arc<Inner>, code: &str) -> Result<Plan> {
    let code = code.trim().to_string();
    if code.is_empty() {
        return Err(Error::InvalidCode);
    }
    // HTTP must run on the node's own runtime.
    let node = inner.clone();
    inner
        .rt
        .spawn(async move {
            let Some(client) = client(&node) else {
                return Err(Error::Unsupported("no server is in use".into()));
            };
            // The code goes to the plan the server thinks this device is
            // in: tell it first who the device belongs with now, and that
            // it left a group, and let no registration come in between.
            let _one_at_a_time = node.server.register_lock.lock().await;
            let told = lock(&node.server.state).registered.clone();
            if told.is_none() || told != wanted(&node).ok() {
                if let Err(failure) = register_locked(&node, &client).await {
                    note_register_failure(&node, &failure, node.net().is_some());
                    return Err(Error::Network("the server could not be reached".into()));
                }
            }
            match client.redeem_code(&code).await {
                Ok(response) => {
                    if note_plan(&node, Some(response.plan)) {
                        reconnect_for_plan(&node);
                    }
                    // An older registration answer may still be on its way.
                    lock(&node.server.state).plan_refresh_at = Some(Instant::now());
                    kick(&node);
                    plan(&node).ok_or_else(|| Error::InvalidState("the plan has ended".into()))
                }
                Err(e) if e.code() == Some(ApiCode::InvalidCode) => Err(Error::InvalidCode),
                // Too many attempts hold back this call only, not the mailbox.
                Err(e) if e.code() == Some(ApiCode::RateLimited) => Err(Error::Network(
                    "too many attempts; try again in a minute".into(),
                )),
                Err(e) => {
                    if e.code() == Some(ApiCode::NotFound) {
                        // The server lost this device: register again.
                        lock(&node.server.state).registered = None;
                        kick(&node);
                    }
                    Err(Error::Network(format!(
                        "the code could not be redeemed: {e}"
                    )))
                }
            }
        })
        .await
        .map_err(|e| Error::Network(format!("the code could not be redeemed: {e}")))?
}

/// The app is in front again: ask about the plan unless the server answered
/// a moment ago (another device of the group may have redeemed a code).
pub(crate) fn refresh_plan(inner: &Inner) {
    if !configured(inner) {
        return;
    }
    let now = Instant::now();
    {
        let mut st = lock(&inner.server.state);
        if st.plan_asked.is_some_and(|t| now < t + PLAN_RECHECK_MIN) {
            return;
        }
        st.plan_refresh_at = Some(now);
    }
    kick(inner);
}

/// Members or the push token changed: register again soon.
pub(crate) fn request_register(inner: &Inner) {
    if !configured(inner) {
        return;
    }
    lock(&inner.server.state).dirty = true;
    kick(inner);
}

/// Settings changed: the loop picks up a new url or policy by itself.
pub(crate) fn settings_changed(inner: &Inner) {
    let mut st = lock(&inner.server.state);
    st.dirty = true;
    st.need_fetch = true;
    drop(st);
    kick(inner);
}

/// The device's network changed: retry everything now.
pub(crate) fn network_changed(inner: &Inner) {
    if !configured(inner) {
        return;
    }
    let mut st = lock(&inner.server.state);
    st.need_fetch = true;
    st.register_retry_at = None;
    if st.outbox_nonempty {
        st.outbox_due = Some(Instant::now());
    }
    drop(st);
    kick(inner);
}

// ------------------------------------------------------------------ mailbox

/// Reads the whole mailbox, applies every envelope and acknowledges them.
/// Envelopes that cannot be opened are skipped (and acknowledged).
async fn fetch_now(
    inner: &Arc<Inner>,
    client: &Client,
) -> std::result::Result<(u64, u64), Failure> {
    let _guard = inner.server.fetch_lock.lock().await;
    let stats = &inner.server.stats;
    let mut total = 0;
    let mut skipped = 0;
    loop {
        let page = client
            .fetch_mailbox(Some(FETCH_PAGE))
            .await
            .map_err(Failure::Server)?;
        if let Some(expires_at_ms) = page.plan_expires_at_ms {
            note_plan_hint(inner, expires_at_ms);
        }
        let mut done_upto = None;
        let mut local_error = None;
        for message in &page.messages {
            match message.payload() {
                Ok(bytes) => match inner.ingest_envelope(&bytes) {
                    Ok(_) => bump(&stats.envelopes_fetched),
                    Err(e @ (Error::Storage(_) | Error::Io(_) | Error::Shutdown)) => {
                        local_error = Some(e);
                        break;
                    }
                    Err(e) => {
                        debug!(id = message.id, "skipping mailbox envelope: {e}");
                        bump(&stats.envelopes_skipped);
                        skipped += 1;
                    }
                },
                Err(_) => {
                    debug!(id = message.id, "skipping undecodable mailbox envelope");
                    bump(&stats.envelopes_skipped);
                    skipped += 1;
                }
            }
            done_upto = Some(message.id);
            total += 1;
        }
        if let Some(id) = done_upto {
            client.ack_mailbox(id).await.map_err(Failure::Server)?;
        }
        if let Some(e) = local_error {
            return Err(Failure::Local(e));
        }
        if !page.more || page.messages.is_empty() {
            return Ok((total, skipped));
        }
    }
}

/// Runs [`fetch_now`] and folds the outcome into the schedule.
async fn fetch_and_note(inner: &Arc<Inner>, client: &Client) {
    let result = fetch_now(inner, client).await;
    let poll = inner.cfg.tuning.mailbox_poll_interval;
    if let Err(Failure::Server(e)) = &result {
        note_rate_limit(inner, e);
    }
    let mut st = lock(&inner.server.state);
    match &result {
        Ok((n, skipped)) => {
            if st.fetch_failures > 0 {
                info!("mailbox read works again");
            }
            st.fetch_failures = 0;
            // Empty reads (the periodic poll) are not logged.
            if *n > 0 {
                info!(envelopes = n, skipped, "mailbox read");
            }
        }
        Err(failure) => {
            // The first failure of a run, then quiet until it works again.
            if st.fetch_failures == 0 {
                info!("mailbox read failed: {failure}");
            } else {
                debug!("mailbox read failed: {failure}");
            }
            if failure.code() == Some(ApiCode::NotFound) {
                // The server lost our registration (database reset,
                // inactivity): register again, then read again.
                st.registered = None;
                st.register_retry_at = None;
                st.need_fetch = true;
            } else if failure.code() != Some(ApiCode::RateLimited) {
                st.fetch_failures += 1;
                let wait = backoff(inner, st.fetch_failures).min(poll);
                st.next_poll = Some(Instant::now() + wait);
            } else {
                st.need_fetch = true;
            }
        }
    }
}

// ------------------------------------------------------------------- outbox

/// Something waiting to be mailed to one recipient.
#[derive(Clone, Debug)]
#[allow(clippy::large_enum_variant)]
enum Item {
    /// This device's roster (the recipient is noted in `outbox`).
    Roster(Hello),
    /// A message of this device whose delivery is still `waiting`.
    Msg(Msg),
}

impl Item {
    /// The timeline item it concerns (messages only).
    fn item_id(&self) -> Option<ItemId> {
        match self {
            Item::Msg(m) if matches!(m.body, MsgBody::Text { .. } | MsgBody::File { .. }) => {
                Some(m.id())
            }
            _ => None,
        }
    }
}

fn sealed_len(items: &[Item]) -> usize {
    let (roster, msgs) = split(items);
    envelope::sealed_len(roster.as_ref(), &msgs)
}

fn split(items: &[Item]) -> (Option<Hello>, Vec<Msg>) {
    let mut roster = None;
    let mut msgs = Vec::new();
    for item in items {
        match item {
            Item::Roster(hello) => roster = Some(hello.clone()),
            Item::Msg(msg) => msgs.push(msg.clone()),
        }
    }
    (roster, msgs)
}

/// This device changed the roster: notes that it has to be mailed to
/// `recipients` (devices that are not connected).
pub(crate) fn enqueue_roster(inner: &Arc<Inner>, recipients: &[DeviceId]) {
    if !active(inner) || recipients.is_empty() {
        return;
    }
    if let Err(e) = inner.store.outbox_add(recipients, hlc::wall_ms()) {
        warn!("cannot note the roster for offline delivery: {e}");
    } else {
        schedule_flush(inner);
    }
}

/// Messages this device just wrote (their deliveries are `waiting`): those
/// for recipients that are not connected go into their mailboxes soon;
/// recipients of a message too large for an envelope are woken up instead.
pub(crate) fn msgs_written(inner: &Arc<Inner>, msgs: &[Msg]) {
    if !active(inner) {
        return;
    }
    let max = lock(&inner.server.state).max_envelope;
    let mut mail = false;
    for msg in msgs {
        let fits = envelope::msg_fits(msg, max);
        for recipient in &msg.recipients {
            if fits {
                // Also for a recipient that is connected now: should the
                // connection end before it confirms, the mailbox takes over.
                mail = true;
            } else {
                // It waits for a direct connection (or expires).
                let _ = inner.store.set_nomail(recipient, msg.stamp);
                if inner.peer_state(recipient) == ConnState::Offline {
                    request_wake(inner, *recipient);
                }
            }
        }
    }
    if mail {
        schedule_flush(inner);
    }
}

/// Looks at what waits for the mailboxes soon (new messages, or members
/// that are back: what waited for them may go now).
pub(crate) fn schedule_flush(inner: &Inner) {
    let mut st = lock(&inner.server.state);
    st.outbox_nonempty = true;
    if st.outbox_failures == 0 {
        let due = Instant::now() + BATCH_DELAY;
        st.outbox_due = Some(st.outbox_due.map_or(due, |t| t.min(due)));
    }
    drop(st);
    kick(inner);
}

/// Mails the record that says this device left to the devices that were
/// members with it, once, without queueing (the queue went with the
/// group).
pub(crate) fn deliver_farewell(inner: &Arc<Inner>, members: &[DeviceId], farewell: &Hello) {
    let Some(client) = client(inner) else {
        return;
    };
    let max = lock(&inner.server.state).max_envelope;
    for device in members.iter().copied() {
        if device == inner.me {
            continue;
        }
        let Ok(envelope) = envelope::seal_roster(farewell, &device, max) else {
            continue;
        };
        let client = client.clone();
        inner.rt.spawn(async move {
            if let Err(e) = client.post_envelope(to_api(&device), envelope).await {
                debug!(peer = %device.short(), "offline delivery failed: {e}");
            }
        });
    }
}

/// Splits `items` into consecutive groups whose envelope fits in `max`
/// bytes (an item that does not fit alone stays alone).
fn pack(items: Vec<Item>, max: usize) -> Vec<Vec<Item>> {
    let mut out: Vec<Vec<Item>> = Vec::new();
    let mut current: Vec<Item> = Vec::new();
    for item in items {
        current.push(item);
        if current.len() > 1 && (sealed_len(&current) > max || current.len() > 1024) {
            let item = current.pop();
            out.push(std::mem::take(&mut current));
            current.extend(item);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// Reports a delivery problem once per recipient and kind until a delivery
/// to that recipient succeeds again. The event names the recipient and the
/// first message concerned.
fn notify_once(inner: &Inner, recipient: &DeviceId, code: ErrorCode, items: &[Item], reason: &str) {
    if !lock(&inner.server.state)
        .notified
        .insert((*recipient, code))
    {
        return;
    }
    let item = items.iter().find_map(Item::item_id);
    warn!(peer = %recipient.short(), "offline delivery: {reason}");
    inner.emit(Event::Error {
        code,
        message: format!("offline delivery to {}: {reason}", recipient.short()),
        item,
        device: Some(*recipient),
    });
}

/// Drops `outbox` entries that are no longer needed (the device is
/// connected: it got the roster at the start of the session; older than
/// the mailbox lifetime) and collects what is left to mail, by recipient:
/// the roster first, then waiting messages. Messages to devices that are
/// not members were cancelled when the roster changed; expired ones by the
/// expiry sweep.
fn prune(inner: &Inner) -> Result<BTreeMap<DeviceId, Vec<Item>>> {
    let members: HashSet<DeviceId> = inner
        .store
        .active_members()?
        .into_iter()
        .map(|m| m.device)
        .collect();
    let now_ms = hlc::wall_ms();
    let mut keep: BTreeMap<DeviceId, Vec<Item>> = BTreeMap::new();
    for (recipient, added_ms) in inner.store.outbox()? {
        let stale = recipient == inner.me
            || added_ms.saturating_add(OUTBOX_MAX_AGE_MS) < now_ms
            || inner.peer_state(&recipient) != ConnState::Offline;
        // A member gets the whole roster, a removed device only the
        // record that says it was removed.
        let hello = inner.store.roster_for_mail(&recipient);
        if stale || hello.is_empty() {
            inner.store.outbox_clear(&recipient)?;
        } else {
            keep.entry(recipient).or_default().push(Item::Roster(hello));
        }
    }
    for (recipient, msg) in inner.store.mailable()? {
        if recipient != inner.me && members.contains(&recipient) {
            keep.entry(recipient).or_default().push(Item::Msg(msg));
        }
    }
    let mut st = lock(&inner.server.state);
    st.outbox_nonempty = !keep.is_empty();
    // A refusal streak ends when nothing is queued for that member anymore.
    st.refused.retain(|d, _| keep.contains_key(d));
    drop(st);
    Ok(keep)
}

/// Mailed (the server took it): the device leaves the `outbox`, messages
/// become `mailed`.
fn note_mailed(inner: &Inner, recipient: &DeviceId, batch: &[Item]) {
    let (roster, msgs) = split(batch);
    if roster.is_some() {
        if let Err(e) = inner.store.outbox_clear(recipient) {
            warn!("cannot update the delivery queue: {e}");
        }
    }
    if !msgs.is_empty() {
        let stamps: Vec<u64> = msgs.iter().map(|m| m.stamp).collect();
        match inner.store.mark_mailed(recipient, &stamps) {
            Ok(changed) => inner.deliveries_changed(&changed),
            Err(e) => warn!("cannot record a delivery: {e}"),
        }
    }
}

/// The server will never take this item for `recipient`: the roster is not
/// mailed to it (it gets it on the next connection); a message waits for a
/// direct connection.
fn give_up_mailing(inner: &Inner, recipient: &DeviceId, batch: &[Item]) {
    for item in batch {
        match item {
            Item::Roster(_) => {
                let _ = inner.store.outbox_clear(recipient);
            }
            Item::Msg(msg) => {
                let _ = inner.store.set_nomail(recipient, msg.stamp);
            }
        }
    }
}

/// Posts the roster and waiting messages for offline recipients.
async fn flush(inner: &Arc<Inner>, client: &Client) {
    let queued = match prune(inner) {
        Ok(q) => q,
        Err(e) => {
            warn!("cannot read the delivery queue: {e}");
            return;
        }
    };
    let now = Instant::now();
    let stats = &inner.server.stats;
    for (recipient, items) in queued {
        let paused = {
            let mut st = lock(&inner.server.state);
            match st.paused.get(&recipient) {
                Some(t) if *t > now => true,
                Some(_) => {
                    st.paused.remove(&recipient);
                    false
                }
                None => false,
            }
        };
        // Connected peers get the roster and messages over the session.
        if paused || inner.peer_state(&recipient) != ConnState::Offline {
            continue;
        }
        let max = lock(&inner.server.state).max_envelope;
        for batch in pack(items, max) {
            let (roster, msgs) = split(&batch);
            let sealed = match envelope::seal(roster.as_ref(), &msgs, &recipient, max) {
                Ok(s) => s,
                Err(e) => {
                    // Too large for the mailbox (the server's limit went
                    // down): it waits for a direct connection.
                    info!(peer = %recipient.short(), "offline delivery: cannot seal envelope, waiting for a direct connection: {e}");
                    give_up_mailing(inner, &recipient, &batch);
                    request_wake(inner, recipient);
                    continue;
                }
            };
            match client.post_envelope(to_api(&recipient), sealed).await {
                Ok(_) => {
                    info!(
                        peer = %recipient.short(),
                        messages = msgs.len(),
                        roster = roster.is_some(),
                        "offline delivery: envelope stored on the server"
                    );
                    bump(&stats.envelopes_sent);
                    stats
                        .ops_sent
                        .fetch_add(batch.len() as u64, Ordering::Relaxed);
                    note_mailed(inner, &recipient, &batch);
                    let mut st = lock(&inner.server.state);
                    st.outbox_failures = 0;
                    st.notified.retain(|(d, _)| *d != recipient);
                    st.refused.remove(&recipient);
                }
                Err(e) => {
                    if note_rate_limit(inner, &e) {
                        let mut st = lock(&inner.server.state);
                        st.outbox_due = st.blocked_until;
                        return;
                    }
                    match e.code() {
                        Some(ApiCode::MailboxFull) => {
                            lock(&inner.server.state)
                                .paused
                                .insert(recipient, now + MAILBOX_FULL_PAUSE);
                            notify_once(
                                inner,
                                &recipient,
                                ErrorCode::MailboxFull,
                                &batch,
                                "the recipient's mailbox is full; retrying later",
                            );
                            break;
                        }
                        Some(ApiCode::Forbidden) | Some(ApiCode::NotFound) => {
                            // Usually the recipient has not re-registered
                            // since the membership changed (it just paired
                            // and went to the background). Keep everything
                            // and retry with a long backoff; it leaves the
                            // queue on success, direct delivery, membership
                            // end or age. Only persistent refusals are
                            // reported.
                            bump(&stats.deliveries_refused);
                            let tuning = &inner.cfg.tuning;
                            let (report, first_refusal) = {
                                let mut st = lock(&inner.server.state);
                                let entry = st.refused.entry(recipient).or_insert((now, 0));
                                entry.1 += 1;
                                let first_refusal = entry.1 == 1;
                                let since = entry.0;
                                let factor = 1u32 << (entry.1 - 1).min(16);
                                let pause = REFUSED_RETRY_MIN
                                    .saturating_mul(factor)
                                    .min(REFUSED_RETRY_MAX)
                                    .min(tuning.server_retry_max);
                                st.paused.insert(recipient, now + pause);
                                (
                                    now.duration_since(since)
                                        >= tuning.mailbox_refused_report_after,
                                    first_refusal,
                                )
                            };
                            if first_refusal {
                                info!(peer = %recipient.short(), "delivery refused by the server (retrying later): {e}");
                            } else {
                                debug!(peer = %recipient.short(), "delivery refused by the server: {e}");
                            }
                            if report {
                                notify_once(
                                    inner,
                                    &recipient,
                                    ErrorCode::MailboxForbidden,
                                    &batch,
                                    "the server keeps refusing delivery to this member \
                                     (not registered or not allowed); still retrying",
                                );
                            }
                            break;
                        }
                        Some(ApiCode::TooLarge) if batch.len() > 1 => {
                            // The server's limit is lower than we thought:
                            // pack smaller envelopes and try again.
                            let mut st = lock(&inner.server.state);
                            st.max_envelope = (max / 2).max(MIN_ENVELOPE);
                            st.outbox_due = Some(Instant::now());
                            return;
                        }
                        Some(ApiCode::TooLarge) | Some(ApiCode::BadRequest) => {
                            give_up_mailing(inner, &recipient, &batch);
                            notify_once(
                                inner,
                                &recipient,
                                ErrorCode::TooLarge,
                                &batch,
                                &format!("the server refused the envelope: {e}"),
                            );
                        }
                        _ => {
                            let mut st = lock(&inner.server.state);
                            st.outbox_failures += 1;
                            let wait = backoff(inner, st.outbox_failures);
                            st.outbox_due = Some(Instant::now() + wait);
                            if st.outbox_failures == 1 {
                                info!("offline delivery failed (retry in {wait:?}): {e}");
                            } else {
                                debug!("offline delivery failed (retry in {wait:?}): {e}");
                            }
                            return;
                        }
                    }
                }
            }
        }
    }
    // Whatever is left waits for a paused recipient, a peer that is
    // connected right now (it leaves once confirmed), or the next nudge.
    let left = prune(inner).map(|q| !q.is_empty()).unwrap_or(true);
    let mut st = lock(&inner.server.state);
    let now = Instant::now();
    st.paused.retain(|_, t| *t > now);
    st.outbox_nonempty = left;
    st.outbox_due = if left {
        st.paused.values().min().copied()
    } else {
        None
    };
}

// --------------------------------------------------------------------- wake

/// Asks the server (soon, rate limited) to wake `device` so it comes online.
pub(crate) fn request_wake(inner: &Inner, device: DeviceId) {
    if device == inner.me || !active(inner) {
        return;
    }
    let now = Instant::now();
    let interval = inner.cfg.tuning.wake_interval;
    let mut st = lock(&inner.server.state);
    if st
        .wake_last
        .get(&device)
        .is_some_and(|t| now < *t + interval)
    {
        return;
    }
    st.wake_pending.entry(device).or_insert(now + WAKE_GRACE);
    drop(st);
    kick(inner);
}

/// Wakes `device` when this device wants one of its files.
pub(crate) fn wake_for_file(inner: &Inner, item: &ItemId) {
    if inner.peer_state(&item.author) == ConnState::Offline {
        request_wake(inner, item.author);
    }
}

/// Sends due wake requests. Returns when the next one is due.
async fn process_wakes(inner: &Arc<Inner>, client: &Client) -> Option<Instant> {
    loop {
        let now = Instant::now();
        let device = {
            let mut st = lock(&inner.server.state);
            if st.wake_pending.is_empty() {
                return None;
            }
            if let Some(t) = st.wake_blocked_until.filter(|t| *t > now) {
                return Some(t);
            }
            while st
                .wake_log
                .front()
                .is_some_and(|t| now >= *t + Duration::from_secs(60))
            {
                st.wake_log.pop_front();
            }
            let next_due = st.wake_pending.values().min().copied()?;
            if next_due > now {
                return Some(next_due);
            }
            if st.wake_log.len() >= WAKES_PER_MINUTE {
                return st.wake_log.front().map(|t| *t + Duration::from_secs(60));
            }
            let device = st
                .wake_pending
                .iter()
                .find(|(_, t)| **t <= now)
                .map(|(d, _)| *d)?;
            st.wake_pending.remove(&device);
            let member = inner.store.is_active_member(&device).unwrap_or(false);
            if !member || inner.peer_state(&device) != ConnState::Offline {
                continue;
            }
            st.wake_log.push_back(now);
            st.wake_last.insert(device, now);
            device
        };
        match client.wake(to_api(&device)).await {
            Ok(r) => {
                bump(&inner.server.stats.wakes_sent);
                // `queued = false`: the device has no push token, or the
                // server has no credentials for its push service.
                info!(peer = %device.short(), queued = r.queued, "wake requested");
            }
            Err(e) if e.code() == Some(ApiCode::RateLimited) => {
                bump(&inner.server.stats.rate_limited);
                let wait = e.retry_after().unwrap_or(DEFAULT_RETRY_AFTER);
                info!(peer = %device.short(), "wake request rate limited for {wait:?}");
                lock(&inner.server.state).wake_blocked_until = Some(Instant::now() + wait);
            }
            Err(e) => info!(peer = %device.short(), "wake request failed: {e}"),
        }
    }
}

// ------------------------------------------------------------------- push

/// Handles a push payload: applies the embedded envelope, reads the
/// mailbox, and dials the sender.
pub(crate) async fn handle_push(inner: &Arc<Inner>, payload: &str) -> Result<()> {
    if !configured(inner) {
        return Err(Error::Unsupported(
            "no server is configured, so there are no pushes".into(),
        ));
    }
    let push: PushPayload = match serde_json::from_str(payload) {
        Ok(p) => p,
        Err(e) => {
            info!("push received but not understood: {e}");
            return Err(Error::InvalidArgument(format!("push payload: {e}")));
        }
    };
    let from = DeviceId::from_slice(push.from.as_bytes()).ok();
    info!(
        kind = push.t.as_str(),
        from = %from.map(|d| d.short()).unwrap_or_default(),
        embedded = push.p.is_some(),
        "push received"
    );
    if let Some(envelope) = push.envelope() {
        match envelope {
            Ok(bytes) => {
                if let Err(e) = inner.ingest_envelope(&bytes) {
                    info!("embedded envelope skipped: {e}");
                }
            }
            Err(_) => info!("embedded envelope is not valid base64"),
        }
    }
    if let Some(from) = from {
        net::kick(inner, &from);
    }
    if !active(inner) {
        return Ok(());
    }
    // HTTP must run on the node's own runtime (pooled connections belong to
    // the runtime that opened them).
    let node = inner.clone();
    let _ = inner
        .rt
        .spawn(async move {
            let Some(client) = client(&node) else {
                return;
            };
            let blocked = lock(&node.server.state)
                .blocked_until
                .is_some_and(|t| t > Instant::now());
            if blocked {
                lock(&node.server.state).need_fetch = true;
                return;
            }
            if lock(&node.server.state).registered.is_none()
                && !ensure_registered(&node, node.cfg.tuning.server_register_timeout).await
            {
                lock(&node.server.state).need_fetch = true;
                return;
            }
            fetch_and_note(&node, &client).await;
            let poll = node.cfg.tuning.mailbox_poll_interval;
            lock(&node.server.state).next_poll = Some(Instant::now() + poll);
        })
        .await;
    kick(inner);
    Ok(())
}

// ------------------------------------------------------------------- loop

/// Starts the background task of the server client.
pub(crate) fn spawn(inner: &Arc<Inner>) {
    if inner.store.outbox_len().unwrap_or(0) > 0 {
        let mut st = lock(&inner.server.state);
        st.outbox_nonempty = true;
        st.outbox_due = Some(Instant::now());
    }
    let weak = Arc::downgrade(inner);
    let kick = inner.server.kick.clone();
    let cancel = inner.shutdown.clone();
    let peers = inner.peer_gen.subscribe();
    inner.rt.spawn(run(weak, kick, cancel, peers));
}

async fn run(
    weak: Weak<Inner>,
    kick: Arc<Notify>,
    cancel: CancellationToken,
    mut peers: watch::Receiver<u64>,
) {
    loop {
        let next = {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            tokio::select! {
                _ = cancel.cancelled() => return,
                next = step(&inner) => next,
            }
        };
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = kick.notified() => {}
            _ = time::sleep_until(next) => {}
            changed = peers.changed() => {
                if changed.is_err() {
                    return;
                }
                // A peer connected, disconnected or acknowledged operations:
                // the queue may shrink or need sending. Coalesce bursts.
                time::sleep(BATCH_DELAY).await;
                if let Some(inner) = weak.upgrade() {
                    let mut st = lock(&inner.server.state);
                    if st.outbox_nonempty && st.outbox_failures == 0 {
                        let now = Instant::now();
                        st.outbox_due = Some(st.outbox_due.map_or(now, |t| t.min(now)));
                    }
                }
            }
        }
    }
}

/// Does whatever is due. Returns when to look again.
async fn step(inner: &Arc<Inner>) -> Instant {
    let plan_end = watch_plan_end(inner);
    let next = step_server(inner).await;
    plan_end
        .map_or(next, |end| next.min(end))
        .max(Instant::now() + Duration::from_millis(10))
}

/// The part of [`step`] that talks to the server.
async fn step_server(inner: &Arc<Inner>) -> Instant {
    let now = Instant::now();
    let far = now + IDLE;
    let Some(client) = client(inner) else {
        return far;
    };
    if let Some(t) = lock(&inner.server.state).blocked_until.filter(|t| *t > now) {
        return t;
    }

    // 1. Registration.
    let (registered, dirty, retry_at, refresh) = {
        let st = lock(&inner.server.state);
        (
            st.registered.clone(),
            st.dirty,
            st.register_retry_at,
            st.plan_refresh_at.is_some_and(|t| now >= t),
        )
    };
    if registered.is_none() || dirty || refresh {
        let want = wanted(inner).ok();
        if registered.is_some() && registered == want && !refresh {
            lock(&inner.server.state).dirty = false;
        } else if refresh || retry_at.is_none_or(|t| now >= t) {
            if let Err(failure) = register_now(inner, &client).await {
                note_register_failure(inner, &failure, inner.net().is_some());
            }
        }
    }
    let (registered, retry_at, blocked) = {
        let st = lock(&inner.server.state);
        (
            st.registered.is_some(),
            st.register_retry_at,
            st.blocked_until.filter(|t| *t > Instant::now()),
        )
    };
    if let Some(t) = blocked {
        return t;
    }
    if !registered {
        return retry_at.unwrap_or(far);
    }

    // 2. Mailbox.
    let poll = inner.cfg.tuning.mailbox_poll_interval;
    let fetch_due = {
        let mut st = lock(&inner.server.state);
        let due = st.need_fetch || st.next_poll.is_none_or(|t| now >= t);
        if due {
            st.need_fetch = false;
            st.next_poll = Some(now + poll);
        }
        due
    };
    if fetch_due {
        fetch_and_note(inner, &client).await;
    }

    // 3. Queued operations.
    let flush_due = {
        let st = lock(&inner.server.state);
        st.outbox_nonempty
            && st.outbox_due.is_some_and(|t| Instant::now() >= t)
            && st.blocked_until.is_none_or(|t| t <= Instant::now())
    };
    if flush_due {
        flush(inner, &client).await;
    }

    // 4. Wake requests.
    let wake_next = process_wakes(inner, &client).await;

    let st = lock(&inner.server.state);
    let mut next = far;
    for t in [
        st.next_poll,
        st.plan_refresh_at,
        st.register_retry_at
            .filter(|_| st.dirty || st.registered.is_none()),
        st.outbox_due.filter(|_| st.outbox_nonempty),
        st.blocked_until,
        wake_next,
    ]
    .into_iter()
    .flatten()
    {
        next = next.min(t);
    }
    next.max(Instant::now() + Duration::from_millis(10))
}

/// What [`crate::Node::server_status`] reports.
pub(crate) fn status(inner: &Inner) -> ServerStatus {
    let configured = configured(inner);
    let st = lock(&inner.server.state);
    ServerStatus {
        url: if configured { inner.server_url() } else { None },
        configured,
        active: active(inner),
        registered: configured && st.registered.is_some() && st.client.is_some(),
        pending_deliveries: if configured {
            inner.store.outbox_len().unwrap_or(0)
        } else {
            0
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iroh::SecretKey;

    #[test]
    fn packing_respects_the_limit_and_order() {
        let author = SecretKey::generate();
        let to = DeviceId::from(SecretKey::generate().public());
        let roster = Hello {
            records: Vec::new(),
            profiles: vec![crate::roster::Profile::sign(
                &author,
                "pc",
                crate::types::Platform::Cli,
                None,
                1 << 16,
            )],
        };
        let mut items: Vec<Item> = vec![Item::Roster(roster)];
        items.extend((1..=40).map(|stamp| {
            Item::Msg(
                Msg::create(
                    &author,
                    stamp,
                    vec![to],
                    false,
                    MsgBody::Text {
                        text: "x".repeat(900),
                    },
                )
                .unwrap(),
            )
        }));
        let batches = pack(items.clone(), envelope::MAX_ENVELOPE_BYTES);
        assert!(batches.len() > 1);
        assert!(batches
            .iter()
            .all(|b| sealed_len(b) <= envelope::MAX_ENVELOPE_BYTES));
        let order = |items: &[Item]| -> Vec<String> {
            items
                .iter()
                .map(|i| match i {
                    Item::Roster(_) => "roster".to_string(),
                    Item::Msg(m) => format!("msg{}", m.stamp),
                })
                .collect()
        };
        let flat: Vec<Item> = batches.into_iter().flatten().collect();
        assert_eq!(order(&flat), order(&items));
        // A single item larger than the budget stays alone.
        let batches = pack(items[..3].to_vec(), 500);
        assert_eq!(batches.len(), 3);
    }
}
