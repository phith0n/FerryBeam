//! Network layer: the iroh endpoint, protocol routing, and one long-lived
//! sync connection per circle member.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{Ipv6Addr, SocketAddr},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

use iroh::{
    endpoint::{presets, Connection},
    protocol::{AcceptError, ProtocolHandler, Router},
    Endpoint, EndpointAddr, RelayMode, RelayUrl, TransportAddr, Watcher,
};
use n0_future::StreamExt;
use tokio::sync::{watch, Notify};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info, warn};

use crate::{
    error::{Error, Result},
    hlc,
    node::{lock, Inner},
    pair, sync,
    sys::{task::Spawner, time},
    types::{ConnState, DeviceId, Event, RelayChoice, RelayPolicy},
    wifi_link_mgr::LinkState,
    wire::{ALPN_PAIR, ALPN_SYNC, ALPN_XFER, CLOSE_OK, CLOSE_REMOVED},
    xfer::{self, XferConn},
};

/// What exists only where the endpoint has sockets of its own: the ports
/// it binds and discovery on the local network. A browser has neither.
#[cfg_attr(wasm_browser, path = "net/local_web.rs")]
mod local;

/// The running network endpoint.
pub(crate) struct Net {
    pub endpoint: Endpoint,
    router: Router,
    /// Cancelled when this endpoint is stopped (restart or shutdown).
    pub cancel: CancellationToken,
    /// False under the `Offline` policy: no relay is configured at all.
    pub relay_enabled: bool,
    /// Every relay this endpoint is configured with (empty when relays are
    /// off). Members share the configuration, so whichever of these a
    /// member picked as its home relay, it can be reached through it. See
    /// [`Net::relays_for`].
    pub relay_urls: Vec<RelayUrl>,
    /// When this endpoint started looking for its home relay: its start,
    /// or the last `network_changed()`. See [`Net::wait_for_relay`].
    relay_epoch: Mutex<time::Instant>,
    /// Wakes [`relay_return_task`].
    relay_return: Notify,
}

impl std::fmt::Debug for Net {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Net")
            .field("relay_enabled", &self.relay_enabled)
            .finish_non_exhaustive()
    }
}

/// A live sync session with a peer.
pub(crate) struct SessionHandle {
    pub id: u64,
    pub conn: Connection,
    /// Device that dialed the connection (used to break ties).
    pub dialer: DeviceId,
    pub cancel: CancellationToken,
    /// Roster generation (`Inner::roster_gen`) the peer was last sent.
    pub roster_sent: Arc<AtomicU64>,
    /// The peer's instance value from its hello (empty = unknown).
    pub peer_instance: Vec<u8>,
    /// Lets a newer connection check whether this session still answers.
    pub liveness: sync::Liveness,
}

/// Per-member connection bookkeeping.
pub(crate) struct PeerSlot {
    pub state: ConnState,
    pub session: Option<SessionHandle>,
    /// Wakes the dial loop (session ended, peer discovered, network change).
    pub kick: Arc<Notify>,
    /// Stops the dial loop of this peer.
    pub task_cancel: CancellationToken,
    /// Outgoing transfer connection, opened on demand.
    pub xfer: Arc<tokio::sync::Mutex<Option<XferConn>>>,
    /// Transfer connections accepted from this peer, with the time each
    /// was accepted.
    pub incoming: Vec<(time::Instant, Connection)>,
}

impl PeerSlot {
    fn new(task_cancel: CancellationToken) -> Self {
        Self {
            state: ConnState::Offline,
            session: None,
            kick: Arc::new(Notify::new()),
            task_cancel,
            xfer: Arc::new(tokio::sync::Mutex::new(None)),
            incoming: Vec::new(),
        }
    }

    /// True when a session is up and the peer was sent the roster of
    /// generation `roster_gen` (the current one).
    pub fn in_sync(&self, roster_gen: u64) -> bool {
        self.session.as_ref().is_some_and(|s| {
            s.conn.close_reason().is_none() && s.roster_sent.load(Ordering::Relaxed) >= roster_gen
        })
    }

    fn has_live_session(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.conn.close_reason().is_none())
    }

    /// Closes everything that belongs to this peer.
    fn close_all(&mut self, code: u32) {
        self.task_cancel.cancel();
        if let Some(session) = self.session.take() {
            session.cancel.cancel();
            session.conn.close(code.into(), b"");
        }
        for (_, conn) in self.incoming.drain(..) {
            conn.close(code.into(), b"");
        }
        if let Ok(mut guard) = self.xfer.try_lock() {
            if let Some(x) = guard.take() {
                x.conn.close(code.into(), b"");
            }
        }
        self.state = ConnState::Offline;
    }

    /// The peer's node was restarted (its new sync connection started at
    /// `since`): closes the transfer connections left over from before.
    ///
    /// This matters beyond tidiness. iroh keeps one selected network path
    /// per remote device, shared by all connections to it, and re-evaluates
    /// it only when a path opens or closes. A leftover connection keeps the
    /// path to the peer's *old* address alive (until its idle timeout), so
    /// the selection stays there; the new connections then have no selected
    /// path at all, which this library has to treat as "not direct" for the
    /// relay policy. Closing the leftovers lets the next path event of the
    /// new connections select a path that exists.
    pub(crate) fn close_leftovers(&mut self, since: time::Instant, code: u32) {
        self.incoming.retain(|(accepted, conn)| {
            if *accepted < since && conn.close_reason().is_none() {
                conn.close(code.into(), b"");
            }
            conn.close_reason().is_none()
        });
        if let Ok(mut guard) = self.xfer.try_lock() {
            if let Some(x) = guard.take() {
                x.conn.close(code.into(), b"");
            }
        }
    }
}

/// Classifies the path a connection currently sends application data on.
pub(crate) fn conn_kind(conn: &Connection) -> ConnState {
    let paths = conn.paths();
    let mut any = [false; 3];
    for path in paths.iter() {
        // Only an IP path is direct. Anything that is neither that nor
        // Bluetooth (the relay, a transport added later) counts as the
        // relay, the strictest kind.
        let kind = match path.remote_addr() {
            TransportAddr::Ip(_) => ConnState::Direct,
            a if crate::ble_mgr::is_ble(a) => ConnState::Bluetooth,
            _ => ConnState::Relay,
        };
        if path.is_selected() {
            return kind;
        }
        match kind {
            ConnState::Relay => any[0] = true,
            ConnState::Bluetooth => any[1] = true,
            _ => any[2] = true,
        }
    }
    // No path selected yet: be conservative, a connection that could be on
    // a slow line counts as being on it (the relay before Bluetooth, the
    // order the selector prefers them in). With no path at all it is the
    // relay, the line every connection may start on.
    match any {
        [true, ..] => ConnState::Relay,
        [false, true, _] => ConnState::Bluetooth,
        [false, false, true] => ConnState::Direct,
        [false, false, false] => ConnState::Relay,
    }
}

/// Follows the path of a connection. The receiver yields `Offline` once the
/// connection is closed.
pub(crate) fn watch_paths(rt: &Spawner, conn: &Connection) -> watch::Receiver<ConnState> {
    let mut events = conn.path_events();
    let weak = conn.weak_handle();
    let (tx, rx) = watch::channel(conn_kind(conn));
    rt.spawn(async move {
        while events.next().await.is_some() {
            let Some(conn) = weak.upgrade() else {
                break;
            };
            let kind = conn_kind(&conn);
            drop(conn);
            tx.send_if_modified(|cur| {
                if *cur != kind {
                    *cur = kind;
                    true
                } else {
                    false
                }
            });
            if tx.is_closed() {
                return;
            }
        }
        let _ = tx.send(ConnState::Offline);
    });
    rx
}

/// The path a connection sends on now: `"relay"`, `"lan"` (a local
/// address, see [`crate::logfile::is_local`]), `"public"` or `"ble"`, and its
/// round-trip time. `None` before a path is selected.
pub(crate) fn selected_path(conn: &Connection) -> Option<(&'static str, Duration)> {
    let paths = conn.paths();
    let path = paths.iter().find(|p| p.is_selected())?;
    let kind = match path.remote_addr() {
        TransportAddr::Ip(addr) if crate::logfile::is_local(addr.ip()) => "lan",
        TransportAddr::Ip(_) => "public",
        a if crate::ble_mgr::is_ble(a) => "ble",
        _ => "relay",
    };
    Some((kind, path.rtt()))
}

/// Remote direct addresses of the open paths of a connection.
pub(crate) fn direct_remote_addrs(conn: &Connection) -> Vec<SocketAddr> {
    conn.paths()
        .iter()
        .filter_map(|p| match p.remote_addr() {
            TransportAddr::Ip(addr) => Some(*addr),
            _ => None,
        })
        .collect()
}

/// The relays to use, and for the log which setting chose them.
fn relay_mode(inner: &Inner) -> Result<(RelayMode, &'static str)> {
    let settings = inner.settings();
    if settings.relay_policy == RelayPolicy::Offline {
        return Ok((RelayMode::Disabled, "off"));
    }
    #[cfg(feature = "test-utils")]
    if let Some(map) = &inner.cfg.test.relay_map {
        return Ok((RelayMode::Custom(map.clone()), "test"));
    }
    let parse = |s: &str| {
        s.parse::<RelayUrl>()
            .map_err(|_| Error::InvalidArgument(format!("invalid relay url {s:?}")))
    };
    Ok(match &settings.relay {
        RelayChoice::Custom(url) => (RelayMode::custom([parse(url)?]), "custom"),
        RelayChoice::Official if inner.cfg.official_services => (
            RelayMode::custom([parse(crate::config::OFFICIAL_RELAY)?]),
            "official",
        ),
        // Builds without official services (test hooks) fall back to the
        // public relays.
        RelayChoice::Official => (
            iroh::endpoint::default_relay_mode(),
            "iroh_public (official off)",
        ),
        RelayChoice::IrohPublic => (iroh::endpoint::default_relay_mode(), "iroh_public"),
    })
}

fn builder(inner: &Inner, mode: &RelayMode) -> iroh::endpoint::Builder {
    let mut b = Endpoint::builder(presets::Minimal)
        .secret_key(inner.secret.clone())
        .relay_mode(mode.clone());
    if !inner.cfg.enable_portmapper {
        b = b.portmapper_config(iroh::endpoint::PortmapperConfig::Disabled);
    }
    #[cfg(feature = "test-utils")]
    {
        if inner.cfg.test.relay_map.is_some() {
            b = b.ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify());
        }
        if let Some(Ok(proxy)) = inner.cfg.test.relay_proxy.as_ref().map(|p| p.parse()) {
            b = b.proxy_url(proxy);
        }
        if inner.cfg.test.relay_only || inner.cfg.test.no_ip {
            b = b.clear_ip_transports();
        }
    }
    if inner.cfg.enable_ble {
        b = b
            .add_custom_transport(Arc::new(crate::ble_mgr::BleTransport {
                ble: inner.ble.clone(),
                me: inner.me,
            }))
            .path_selector(Arc::new(crate::ble_mgr::TieredPathSelector));
    }
    b
}

/// Test switch: the endpoint has no IP transports.
fn relay_only(inner: &Inner) -> bool {
    #[cfg(feature = "test-utils")]
    {
        inner.cfg.test.relay_only || inner.cfg.test.no_ip
    }
    #[cfg(not(feature = "test-utils"))]
    {
        let _ = inner;
        false
    }
}

/// Binds the endpoint and starts every network task. Stores the result in
/// `inner.net`.
pub(crate) async fn start(inner: &Arc<Inner>) -> Result<()> {
    let _guard = inner.net_lock.lock().await;
    start_locked(inner).await
}

async fn start_locked(inner: &Arc<Inner>) -> Result<()> {
    if inner.shutdown.is_cancelled() {
        return Err(Error::Shutdown);
    }
    let (mode, relay_setting) = relay_mode(inner)?;
    let relay_enabled = mode != RelayMode::Disabled;
    let relay_urls: Vec<RelayUrl> = mode.relay_map().urls();
    let relay_only = relay_only(inner);

    let endpoint = local::bind(inner, &mode, relay_only).await?;

    let urls: Vec<String> = relay_urls.iter().map(|u| u.to_string()).collect();
    info!(
        relay = relay_setting,
        urls = %urls.join(" "),
        policy = inner.settings().relay_policy.as_str(),
        sockets = ?local::sockets(&endpoint),
        "network started"
    );

    let cancel = inner.shutdown.child_token();
    let weak = Arc::downgrade(inner);

    if !relay_only {
        local::discover(inner, &endpoint, &cancel);
    }

    let router = Router::builder(endpoint.clone())
        .accept(ALPN_PAIR, PairProtocol(weak.clone()))
        .accept(ALPN_SYNC, SyncProtocol(weak.clone()))
        .accept(ALPN_XFER, XferProtocol(weak.clone()))
        .spawn();

    let net = Arc::new(Net {
        endpoint,
        router,
        cancel: cancel.clone(),
        relay_enabled,
        relay_urls,
        relay_epoch: Mutex::new(time::Instant::now()),
        relay_return: Notify::new(),
    });
    *inner.net.write().unwrap_or_else(|e| e.into_inner()) = Some(net.clone());

    inner
        .rt
        .spawn(relay_announce_task(weak.clone(), net.clone()));
    if relay_enabled {
        inner.rt.spawn(relay_status_task(net.clone()));
        if inner.cfg.enable_ble {
            let slow = inner.cfg.tuning.bluetooth_return_period;
            #[cfg(feature = "test-utils")]
            let waits = inner
                .cfg
                .test
                .bluetooth_return_waits
                .unwrap_or(RELAY_RETURN_WAITS);
            #[cfg(not(feature = "test-utils"))]
            let waits = RELAY_RETURN_WAITS;
            inner
                .rt
                .spawn(relay_return_task(weak.clone(), net.clone(), waits, slow));
        }
    }
    inner.rt.spawn(xfer::idle_janitor(weak, cancel));
    reconcile_peers(inner);
    Ok(())
}

/// Starts a link endpoint: this device's key, one socket on `addr` (with
/// its interface), transfers only. Returns it with its port. The main
/// endpoint is not involved.
pub(crate) async fn start_link(
    inner: &Arc<Inner>,
    addr: Ipv6Addr,
    scope: u32,
    link: Arc<LinkState>,
) -> Result<(Endpoint, Router, u16)> {
    let (endpoint, port) = local::bind_link(inner, addr, scope).await?;
    let router = Router::builder(endpoint.clone())
        .accept(ALPN_XFER, LinkProtocol(Arc::downgrade(inner), link))
        .spawn();
    Ok((endpoint, router, port))
}

/// Stops the endpoint and every session.
pub(crate) async fn stop(inner: &Arc<Inner>) {
    let _guard = inner.net_lock.lock().await;
    stop_locked(inner, false).await;
}

async fn stop_locked(inner: &Arc<Inner>, wait_for_close: bool) {
    let net = inner.net.write().unwrap_or_else(|e| e.into_inner()).take();
    let Some(net) = net else {
        return;
    };
    net.cancel.cancel();
    let mut went_offline = Vec::new();
    let mut had_connections = false;
    {
        let mut peers = lock(&inner.peers);
        for (device, mut slot) in peers.drain() {
            if slot.state != ConnState::Offline {
                went_offline.push(device);
            }
            had_connections |= slot.session.is_some() || !slot.incoming.is_empty();
            slot.close_all(CLOSE_OK);
        }
    }
    for device in went_offline {
        inner.emit(Event::PeerState {
            device,
            state: ConnState::Offline,
        });
    }
    inner.bump_peers();
    // Closing the endpoint tells connected peers that we are leaving, which
    // takes a round trip. It also waits (about three seconds) for dial
    // attempts to unreachable peers to drain, which nobody benefits from. So
    // the close runs in the background and is only awaited as long as it is
    // useful: fully when the endpoint is about to be rebound (the port must
    // be free), briefly otherwise.
    let limit = if wait_for_close {
        Duration::from_secs(5)
    } else if had_connections {
        Duration::from_secs(1)
    } else {
        Duration::from_millis(150)
    };
    let closing = local::Closing::of(&net.endpoint);
    let close = inner.rt.spawn(async move {
        if let Err(e) = net.router.shutdown().await {
            debug!("endpoint close failed: {e}");
        }
        // The sockets are closed when the last handle is dropped.
        drop(net);
        closing.done();
    });
    if time::timeout(limit, close).await.is_err() {
        debug!("endpoint close continues in the background");
    }
}

/// Rebinds the endpoint with the current settings.
pub(crate) async fn restart(inner: &Arc<Inner>) -> Result<()> {
    let _guard = inner.net_lock.lock().await;
    stop_locked(inner, true).await;
    start_locked(inner).await
}

/// Makes the set of dial loops match the set of active members.
pub(crate) fn reconcile_peers(inner: &Arc<Inner>) {
    // Membership may have changed: the server's `allow` list follows, and
    // so do the devices Bluetooth links may belong to.
    crate::server_link::request_register(inner);
    crate::ble_mgr::membership_changed(inner);
    crate::wifi_link_mgr::membership_changed(inner);
    let Some(net) = inner.net() else {
        return;
    };
    let active: BTreeSet<DeviceId> = match inner.store.active_members() {
        Ok(members) => members
            .into_iter()
            .map(|m| m.device)
            .filter(|d| *d != inner.me)
            .collect(),
        Err(e) => {
            warn!("cannot read members: {e}");
            return;
        }
    };
    let mut events = Vec::new();
    {
        let mut peers = lock(&inner.peers);
        let gone: Vec<DeviceId> = peers
            .keys()
            .filter(|d| !active.contains(d))
            .copied()
            .collect();
        for device in gone {
            if let Some(mut slot) = peers.remove(&device) {
                if slot.state != ConnState::Offline {
                    events.push(device);
                }
                slot.task_cancel.cancel();
                // Leave the session open for a moment so the operation that
                // removed the member can still reach it, then close.
                inner.rt.spawn(async move {
                    time::sleep(Duration::from_millis(300)).await;
                    slot.close_all(CLOSE_REMOVED);
                });
            }
        }
        for device in &active {
            if !peers.contains_key(device) {
                let slot = PeerSlot::new(net.cancel.child_token());
                inner.rt.spawn(peer_loop(
                    inner.clone(),
                    net.clone(),
                    *device,
                    slot.kick.clone(),
                    slot.task_cancel.clone(),
                ));
                peers.insert(*device, slot);
            }
        }
    }
    for device in events {
        inner.emit(Event::PeerState {
            device,
            state: ConnState::Offline,
        });
    }
    inner.bump_peers();
}

/// Wakes every dial loop.
pub(crate) fn kick_all(inner: &Inner) {
    for slot in lock(&inner.peers).values() {
        slot.kick.notify_one();
    }
}

pub(crate) fn kick(inner: &Inner, device: &DeviceId) {
    if let Some(slot) = lock(&inner.peers).get(device) {
        slot.kick.notify_one();
    }
}

impl Net {
    /// The relays to dial a device through: the one it announced last
    /// (`announced`), then every relay this endpoint is configured with.
    /// Empty when relays are off.
    ///
    /// Why all of them: a device announces a change of its home relay only
    /// over a connection. When both sides restart (or lose touch) and pick
    /// different home relays, each would otherwise keep dialing the other's
    /// old relay and neither finds the other until one of them happens to
    /// return there (seen with the public relays, where the choice follows
    /// the measured latency and changes between runs and even within one).
    /// iroh sends the handshake through every relay it is given; the other
    /// side answers through the one it was reached on. Costs a connection
    /// to each configured relay while dialing (iroh closes unused ones after
    /// a minute); with a single configured relay nothing changes.
    pub fn relays_for(&self, announced: Option<&str>) -> Vec<RelayUrl> {
        if !self.relay_enabled {
            return Vec::new();
        }
        let mut out: Vec<RelayUrl> = announced
            .and_then(|u| u.parse::<RelayUrl>().ok())
            .into_iter()
            .collect();
        for url in &self.relay_urls {
            if !out.contains(url) {
                out.push(url.clone());
            }
        }
        out
    }

    /// Everything known about how to reach `device`.
    pub fn peer_addr(&self, inner: &Inner, device: &DeviceId) -> Result<EndpointAddr> {
        let key = device.to_public()?;
        let announced = inner.store.member(device)?.and_then(|m| m.relay_url);
        let mut addrs: Vec<TransportAddr> = self
            .relays_for(announced.as_deref())
            .into_iter()
            .map(TransportAddr::Relay)
            .collect();
        for addr in inner.store.peer_addrs(device)? {
            if let Ok(sa) = addr.parse::<SocketAddr>() {
                addrs.push(TransportAddr::Ip(sa));
            }
        }
        if inner.ble.has_link(device) {
            addrs.push(TransportAddr::Custom(crate::ble_mgr::ble_addr(device)));
        }
        Ok(EndpointAddr::from_parts(key, addrs))
    }
}

impl Net {
    /// The network changed: the home relay may have to be found again.
    pub fn restart_relay_epoch(&self) {
        *lock(&self.relay_epoch) = time::Instant::now();
    }

    /// Something changed, here or on another device: sessions that are left
    /// with Bluetooth alone may be able to leave it now (see
    /// [`relay_return_task`]).
    pub fn check_relay_return(&self) {
        self.relay_return.notify_one();
    }

    /// Whether the endpoint is connected to its home relay right now.
    pub fn relay_connected(&self) -> bool {
        self.relay_enabled
            && self
                .endpoint
                .home_relay_status()
                .get()
                .iter()
                .any(|s| s.is_connected())
    }

    /// How much of `wait` (counted from when the network started, see
    /// `relay_epoch`) is left while the home relay is still not connected.
    /// Zero when relays are off, the relay is connected, or that time is up.
    pub fn relay_wait_left(&self, wait: Duration) -> Duration {
        if !self.relay_enabled || self.relay_connected() {
            return Duration::ZERO;
        }
        (*lock(&self.relay_epoch) + wait).saturating_duration_since(time::Instant::now())
    }

    /// Waits until the endpoint is connected to its home relay, but not
    /// past `wait` after the network started (see `relay_epoch`). Returns
    /// at once when relays are off, or when that moment has passed: a
    /// device without internet access must not be held up on every
    /// ticket, and one that is merely slow still gets tickets.
    pub async fn wait_for_relay(&self, wait: Duration) {
        if !self.relay_enabled {
            return;
        }
        let deadline = *lock(&self.relay_epoch) + wait;
        tokio::select! {
            _ = self.endpoint.online() => {}
            _ = time::sleep_until(deadline) => {}
            _ = self.cancel.cancelled() => {}
        }
    }

    /// Connects to `id` for `alpn` using `relay` and `direct` addresses,
    /// giving the relay a head start.
    ///
    /// Why: iroh sends the QUIC handshake to every address it knows for a
    /// device, and the other side answers on the path its *first* packet
    /// came in on (noq discards handshake packets from any other address
    /// until the handshake is confirmed). Direct packets usually win that
    /// race. If they reach the other device but its answers cannot come
    /// back (one-way reachability: e.g. office network to guest Wi-Fi),
    /// the handshake never completes, although the relay works. iroh
    /// remembers every address it was given for a device (shared by all
    /// connections to it), so "relay only" works only if the relay is
    /// tried *before* the direct addresses are handed over.
    ///
    /// So: dial with the relay alone; if that has not succeeded after
    /// `head_start` (or failed outright), dial the direct addresses as
    /// well; the first connection wins. Without a relay or without direct
    /// addresses this is a plain dial. A relay path is upgraded to a
    /// direct one by iroh afterwards when a direct path works both ways.
    pub async fn connect_relay_first(
        &self,
        id: iroh::PublicKey,
        relays: Vec<RelayUrl>,
        direct: Vec<SocketAddr>,
        alpn: &[u8],
        head_start: Duration,
        timeout: Duration,
    ) -> std::result::Result<Connection, String> {
        const TIMED_OUT: &str = "connection attempt timed out";
        let deadline = time::Instant::now() + timeout;
        let direct_addr =
            EndpointAddr::from_parts(id, direct.iter().map(|a| TransportAddr::Ip(*a)));
        let relay_addr =
            EndpointAddr::from_parts(id, relays.iter().cloned().map(TransportAddr::Relay));
        let direct_addr = match (relays.is_empty(), direct.is_empty()) {
            (false, false) => direct_addr,
            (no_relay, _) => {
                let addr = if no_relay { direct_addr } else { relay_addr };
                return match time::timeout_at(deadline, self.endpoint.connect(addr, alpn)).await {
                    Ok(r) => r.map_err(|e| e.to_string()),
                    Err(_) => Err(TIMED_OUT.into()),
                };
            }
        };
        let relay_dial = self.endpoint.connect(relay_addr, alpn);
        tokio::pin!(relay_dial);
        let mut relay_err: Option<String> = None;
        tokio::select! {
            r = &mut relay_dial => match r {
                Ok(conn) => return Ok(conn),
                Err(e) => relay_err = Some(e.to_string()),
            },
            _ = time::sleep_until((time::Instant::now() + head_start).min(deadline)) => {}
        }
        if time::Instant::now() >= deadline {
            return Err(TIMED_OUT.into());
        }
        debug!(
            relay_failed = relay_err.is_some(),
            "dialing the direct addresses too"
        );
        let direct_dial = self.endpoint.connect(direct_addr, alpn);
        tokio::pin!(direct_dial);
        let mut direct_err: Option<String> = None;
        loop {
            tokio::select! {
                r = &mut relay_dial, if relay_err.is_none() => match r {
                    Ok(conn) => return Ok(conn),
                    Err(e) => relay_err = Some(e.to_string()),
                },
                r = &mut direct_dial, if direct_err.is_none() => match r {
                    Ok(conn) => return Ok(conn),
                    Err(e) => direct_err = Some(e.to_string()),
                },
                _ = time::sleep_until(deadline) => return Err(TIMED_OUT.into()),
            }
            if let (Some(r), Some(d)) = (&relay_err, &direct_err) {
                return Err(format!("{d} (over the relay: {r})"));
            }
        }
    }
}

/// Keeps one sync session to `device` alive: dials, and redials with
/// exponential back-off when the session ends.
async fn peer_loop(
    inner: Arc<Inner>,
    net: Arc<Net>,
    device: DeviceId,
    kick: Arc<Notify>,
    cancel: CancellationToken,
) {
    let tuning = inner.cfg.tuning.clone();
    let mut delay = tuning.reconnect_min;
    // Since when the member has not been reachable. The longer, the
    // longer the pauses between attempts (it saves a phone's battery);
    // finding it on the local network, a push, or `network_changed()`
    // still dial at once.
    let mut offline_since = time::Instant::now();
    loop {
        if cancel.is_cancelled() {
            return;
        }
        let live = lock(&inner.peers)
            .get(&device)
            .is_some_and(|s| s.has_live_session());
        if live {
            offline_since = time::Instant::now();
            delay = tuning.reconnect_min;
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = kick.notified() => {}
                _ = time::sleep(Duration::from_secs(5)) => {}
            }
            continue;
        }
        let attempt = tokio::select! {
            _ = cancel.cancelled() => return,
            r = sync::dial(&inner, &net, device) => r,
        };
        match attempt {
            Ok(()) => {
                offline_since = time::Instant::now();
                delay = tuning.reconnect_min;
            }
            Err(e) => {
                debug!(peer = %device.short(), "sync dial failed: {e}");
                let cap = reconnect_cap(tuning.reconnect_max, offline_since.elapsed());
                let wait = if matches!(e, Error::NotMember) {
                    cap
                } else {
                    delay.min(cap)
                };
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = kick.notified() => {}
                    _ = time::sleep(wait) => {}
                }
                delay = (delay * 2).min(cap);
            }
        }
    }
}

/// Longest pause between two attempts to reach a member that has been
/// unreachable for `offline`: `reconnect_max` (30 s) for the first ten
/// minutes, four times that up to an hour, ten times that afterwards.
fn reconnect_cap(reconnect_max: Duration, offline: Duration) -> Duration {
    if offline >= Duration::from_secs(3600) {
        reconnect_max * 10
    } else if offline >= Duration::from_secs(600) {
        reconnect_max * 4
    } else {
        reconnect_max
    }
}

/// Updates the connection state of a peer if `session_id` is still its
/// current session.
pub(crate) fn set_peer_state(inner: &Inner, device: &DeviceId, session_id: u64, state: ConnState) {
    let changed = {
        let mut peers = lock(&inner.peers);
        match peers.get_mut(device) {
            Some(slot) if slot.session.as_ref().is_some_and(|s| s.id == session_id) => {
                let changed = slot.state != state;
                slot.state = state;
                changed
            }
            _ => false,
        }
    };
    if changed {
        let path = lock(&inner.peers)
            .get(device)
            .and_then(|s| s.session.as_ref())
            .and_then(|s| selected_path(&s.conn));
        match path {
            Some((kind, rtt)) => info!(
                peer = %device.short(),
                path = state.as_str(),
                addr = kind,
                rtt = %format!("{:.1}ms", rtt.as_secs_f64() * 1000.0),
                "peer path"
            ),
            None => info!(peer = %device.short(), path = state.as_str(), "peer path"),
        }
        inner.emit(Event::PeerState {
            device: *device,
            state,
        });
        inner.bump_conns();
    }
}

/// Called when a session ends: clears it (if still current), reports the
/// peer offline and wakes the dial loop.
pub(crate) fn session_ended(inner: &Inner, device: &DeviceId, session_id: u64) {
    let was_online = {
        let mut peers = lock(&inner.peers);
        match peers.get_mut(device) {
            Some(slot) if slot.session.as_ref().is_some_and(|s| s.id == session_id) => {
                slot.session = None;
                let was = slot.state != ConnState::Offline;
                slot.state = ConnState::Offline;
                slot.kick.notify_one();
                was
            }
            _ => false,
        }
    };
    if was_online {
        info!(peer = %device.short(), "peer offline");
        inner.emit(Event::PeerState {
            device: *device,
            state: ConnState::Offline,
        });
    }
    inner.bump_conns();
}

/// Remembers the direct addresses a peer is reachable at.
pub(crate) fn remember_addrs(inner: &Inner, device: &DeviceId, conn: &Connection) {
    let now = hlc::wall_ms();
    for addr in direct_remote_addrs(conn) {
        if let Err(e) = inner
            .store
            .remember_peer_addr(device, &addr.to_string(), now)
        {
            debug!("cannot remember peer address: {e}");
        }
    }
}

/// Writes this device's profile again when its home relay changes, so the
/// other members can dial it without any lookup service.
async fn relay_announce_task(weak: Weak<Inner>, net: Arc<Net>) {
    let mut watcher = net.endpoint.watch_addr();
    loop {
        // Debounce: relay selection can flap briefly at start-up.
        tokio::select! {
            _ = net.cancel.cancelled() => return,
            _ = time::sleep(Duration::from_secs(2)) => {}
        }
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let current = watcher.get().relay_urls().next().map(|u| u.to_string());
        if let Ok(Some(row)) = inner.store.member(&inner.me) {
            let announce = match (&current, &row.relay_url) {
                (Some(cur), known) => known.as_ref() != Some(cur),
                // Only retract the relay when this device stopped using
                // relays altogether; a relay that is merely unreachable for
                // a while stays announced.
                (None, Some(_)) => !net.relay_enabled,
                (None, None) => false,
            };
            if announce {
                info!("announcing relay change");
                match inner.store.set_profile(
                    &inner.secret,
                    &row.name,
                    row.platform,
                    current.as_deref(),
                    crate::hlc::wall_ms(),
                ) {
                    Ok(outcome) => inner.after_roster(outcome, true),
                    Err(e) => warn!("cannot announce relay: {e}"),
                }
            }
        }
        drop(inner);
        tokio::select! {
            _ = net.cancel.cancelled() => return,
            r = watcher.updated() => if r.is_err() { return },
        }
    }
}

/// Logs when the home relay connects or is lost (and which one it is).
async fn relay_status_task(net: Arc<Net>) {
    let mut watcher = net.endpoint.home_relay_status();
    // Per relay: connected, or down (already logged).
    let mut known: BTreeMap<String, bool> = BTreeMap::new();
    loop {
        for status in watcher.get() {
            let url = status.url().to_string();
            let connected = status.is_connected();
            let was = known.get(&url).copied();
            if connected && was != Some(true) {
                info!(url = %url, "home relay connected");
                known.insert(url, true);
                net.check_relay_return();
            } else if !connected && was != Some(false) {
                // Not yet connected after start-up is not worth a line;
                // a failure or a lost connection is.
                if let Some(e) = status.last_error() {
                    info!(url = %url, error = %e, "home relay unreachable");
                    known.insert(url, false);
                } else if was == Some(true) {
                    info!(url = %url, "home relay lost");
                    known.insert(url, false);
                }
            }
        }
        tokio::select! {
            _ = net.cancel.cancelled() => return,
            r = watcher.updated() => if r.is_err() { return },
        }
    }
}

/// Pauses before the checks [`relay_return_task`] makes after news. The
/// first one lets the network settle and gives iroh's hole punching a chance
/// to find a direct path, which makes the attempt unnecessary.
const RELAY_RETURN_WAITS: [Duration; 5] = [
    Duration::from_secs(1),
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
    Duration::from_secs(60),
];

/// How long one attempt waits for the session to get a network path once
/// its extra connection is up.
const RELAY_RETURN_SETTLE: Duration = Duration::from_secs(10);

/// Brings sessions back from Bluetooth to the network.
///
/// The rule: for as long as a session has no path but Bluetooth while this
/// device is connected to its home relay, this device keeps trying to give
/// it one. Both devices follow the rule, so the session returns as soon as
/// the attempt of either gets through.
///
/// Why it takes an attempt: iroh thinks again about the paths to a device
/// only when a connection to it is made or one of its paths opens, and has
/// no call for either (1.7.0). So a session dialed over Bluetooth never gets
/// the relay, and a path that died can stay the chosen one, which sends the
/// handshake of every connection this device makes nowhere. A connection the
/// other device makes still arrives. With a new connection both ends choose
/// again, and the path selector moves the session to what opened for it,
/// without interrupting it. So [`regain_relay`] makes a connection and
/// closes it again. The session itself is never closed by this.
///
/// When: a few times over the two minutes after news (the home relay
/// connected, the network changed, or the other device asked whether this
/// one is still there, which it does when something changed on its side),
/// and every `slow` without news.
async fn relay_return_task(weak: Weak<Inner>, net: Arc<Net>, waits: [Duration; 5], slow: Duration) {
    // The next pause after news; past the last one, the slow pace.
    let mut step = waits.len();
    loop {
        let after_news = step < waits.len();
        let wait = waits.get(step).copied().unwrap_or(slow);
        tokio::select! {
            _ = net.cancel.cancelled() => return,
            // News: start over.
            _ = net.relay_return.notified() => {
                step = 0;
                continue;
            }
            _ = time::sleep(wait) => {}
        }
        step = (step + 1).min(waits.len());
        let Some(inner) = weak.upgrade() else {
            return;
        };
        // Without its relay this device has no network to offer. Connecting
        // is news.
        if !net.relay_connected() {
            continue;
        }
        // Nobody now does not mean nobody in a moment: a path of the old
        // network counts as open until it times out (15 s, the relay's
        // 30 s), and only then is the session left with Bluetooth alone.
        let stranded = bluetooth_only_peers(&inner);
        let attempts = stranded
            .iter()
            .map(|device| regain_relay(&inner, &net, device, after_news));
        tokio::select! {
            _ = net.cancel.cancelled() => return,
            _ = n0_future::join_all(attempts) => {}
        }
    }
}

/// Members whose live session has no path but Bluetooth.
fn bluetooth_only_peers(inner: &Inner) -> Vec<DeviceId> {
    let sessions: Vec<(DeviceId, Connection)> = lock(&inner.peers)
        .iter()
        .filter_map(|(device, slot)| Some((*device, slot.session.as_ref()?.conn.clone())))
        .filter(|(_, conn)| conn.close_reason().is_none())
        .collect();
    sessions
        .into_iter()
        // Right after a network change iroh replaces the Bluetooth path, and
        // for a moment the session has none at all: the link tells.
        .filter(|(device, conn)| inner.ble.has_link(device) && !has_network_path(conn))
        .map(|(device, _)| device)
        .collect()
}

/// Whether the connection has a path other than Bluetooth open.
fn has_network_path(conn: &Connection) -> bool {
    conn.paths()
        .iter()
        .any(|p| !crate::ble_mgr::is_ble(p.remote_addr()))
}

/// One attempt of [`relay_return_task`]: makes a connection to `device` and
/// keeps it until the session has a network path, or for
/// [`RELAY_RETURN_SETTLE`]. It is a transfer connection nothing is asked on,
/// which every released version accepts. What stopped an attempt made after
/// news goes to the log; the slow ones would fill it.
async fn regain_relay(inner: &Inner, net: &Net, device: &DeviceId, after_news: bool) {
    let failed = |why: &str| {
        if after_news {
            info!(peer = %device.short(), "cannot leave bluetooth yet: {why}");
        } else {
            debug!(peer = %device.short(), "cannot leave bluetooth yet: {why}");
        }
    };
    let addr = match net.peer_addr(inner, device) {
        Ok(addr) => addr,
        Err(e) => return failed(&format!("no address: {e}")),
    };
    let dial = net.endpoint.connect(addr, ALPN_XFER);
    let conn = match time::timeout(inner.cfg.tuning.dial_timeout, dial).await {
        Ok(Ok(conn)) => conn,
        Ok(Err(e)) => return failed(&e.to_string()),
        Err(_) => return failed("timed out"),
    };
    let deadline = time::Instant::now() + RELAY_RETURN_SETTLE;
    let mut stranded = true;
    while stranded && time::Instant::now() < deadline && conn.close_reason().is_none() {
        time::sleep(Duration::from_millis(100)).await;
        stranded = bluetooth_only_peers(inner).contains(device);
    }
    conn.close(CLOSE_OK.into(), b"");
    if stranded {
        failed("connected, but no network path opened");
    }
}

// ---------------------------------------------------------------- handlers

fn upgrade(weak: &Weak<Inner>) -> std::result::Result<(Arc<Inner>, Arc<Net>), AcceptError> {
    let gone = || AcceptError::from_err(std::io::Error::other("node is shutting down"));
    let inner = weak.upgrade().ok_or_else(gone)?;
    let net = inner.net().ok_or_else(gone)?;
    Ok((inner, net))
}

#[derive(Debug, Clone)]
struct PairProtocol(Weak<Inner>);

impl ProtocolHandler for PairProtocol {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        let (inner, _net) = upgrade(&self.0)?;
        let peer = DeviceId::from(connection.remote_id()).short();
        match pair::serve(&inner, &connection).await {
            Ok(()) => {}
            Err(e) => info!(peer = %peer, code = e.code().as_str(), "pairing failed: {e}"),
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct SyncProtocol(Weak<Inner>);

impl ProtocolHandler for SyncProtocol {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        let (inner, net) = upgrade(&self.0)?;
        if let Err(e) = sync::accept(&inner, &net, connection).await {
            debug!("incoming sync connection refused: {e}");
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
struct XferProtocol(Weak<Inner>);

impl ProtocolHandler for XferProtocol {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        let (inner, net) = upgrade(&self.0)?;
        xfer::serve_connection(inner, net, connection).await;
        Ok(())
    }
}

/// The transfer protocol on the endpoint of a Wi-Fi link.
#[derive(Debug, Clone)]
struct LinkProtocol(Weak<Inner>, Arc<LinkState>);

impl ProtocolHandler for LinkProtocol {
    async fn accept(&self, connection: Connection) -> std::result::Result<(), AcceptError> {
        if let Some(inner) = self.0.upgrade() {
            self.1.clone().accept(inner, connection).await;
        }
        Ok(())
    }
}
