//! The core side of the Wi-Fi link (`docs/architecture/wifi-link.md`): when
//! a link is wanted, agreeing on it with the other device, the second
//! endpoint that carries transfers over it, and when it ends.
//!
//! Everything that happens to a link goes through one task per attached
//! driver ([`Manager`]), in order. What it decides is worked out by
//! [`Machine::step`], which touches nothing but its own state. Transfers
//! only see the link that is ready ([`WifiLinks::ready`]).

use std::{
    collections::{BTreeSet, HashMap},
    net::{Ipv6Addr, SocketAddrV6},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, OnceLock,
    },
    time::Duration,
};

use iroh::{
    endpoint::{Connection, ConnectionError},
    protocol::Router,
    Endpoint, EndpointAddr, TransportAddr,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};

use crate::{
    error::Result,
    net,
    node::{lock, Inner},
    proto::{self, wifi_link::Kind},
    roster::Verdict,
    sync,
    sys::{
        task::Spawner,
        time::{self, Instant},
    },
    types::{ConnState, DeviceId, Platform},
    wifi_link::{WifiLinkCommand, WifiLinkDriver, WifiLinkEvent},
    wire::{ALPN_XFER, CLOSE_DUPLICATE, CLOSE_NOT_MEMBER, CLOSE_OK},
    xfer::{self, XferConn},
};

/// How often deadlines and the downloads are looked at.
const TICK: Duration = Duration::from_secs(1);
/// A download counts as being on a slow line only after this long (or
/// `relay_grace`, if shorter): a fresh connection usually starts on the
/// relay and leaves it within moments, which is no reason for a link.
const SETTLE: Duration = Duration::from_secs(3);
/// Separates the network name from everything else derived from a device id.
const CTX_NAME: &str = "ferrybeam wifi link v1 network name";
/// Letters of the network name and of the passphrase.
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
const NAME_LETTERS: usize = 8;
const PASSPHRASE_LETTERS: usize = 20;
/// Pause between the host's attempts to reach the joiner.
const REDIAL: Duration = Duration::from_millis(500);

fn letters(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| ALPHABET[usize::from(b % 32)] as char)
        .collect()
}

/// Name of the network a device starts: always the same one, because the
/// phone remembers its user's approval by name.
fn network_name(device: &DeviceId) -> String {
    let hash = blake3::derive_key(CTX_NAME, device.as_bytes());
    format!("DIRECT-FB-{}", letters(&hash[..NAME_LETTERS]))
}

fn new_passphrase() -> String {
    letters(&rand::random::<[u8; PASSPHRASE_LETTERS]>())
}

// ------------------------------------------------------------ decisions

/// This device's part in a link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Host,
    Join,
}

/// The part this device can take in a link with a member on `platform`
/// right now.
fn role_with(host: bool, join: bool, platform: Platform) -> Option<Role> {
    match platform {
        Platform::Android if host => Some(Role::Host),
        Platform::Windows if join => Some(Role::Join),
        _ => None,
    }
}

/// A member a link may be made with.
#[derive(Clone, Copy, Debug)]
struct Peer {
    device: DeviceId,
    platform: Platform,
    /// The last attempt with it was too recent for another one.
    resting: bool,
}

/// How transfers have used the link so far.
#[derive(Clone, Copy, Debug, Default)]
struct Use {
    used: bool,
    /// A transfer is on it right now.
    active: bool,
    /// Since the last transfer (or since the link became ready).
    idle: Duration,
}

enum Phase {
    /// `Want` sent; nothing started yet.
    Asked,
    /// Host: starting the network with this name and passphrase.
    Hosting(String, String),
    /// Host: waiting for the joiner.
    Offered,
    /// Joiner: joining the network.
    Joining,
    /// Both are on the network; the host is dialing the link's connection.
    Connecting,
    /// The connection is up.
    Ready,
}

/// The one link that is being made or is up.
struct Attempt {
    id: u64,
    peer: DeviceId,
    role: Role,
    phase: Phase,
    /// Not ready by then: given up.
    deadline: Instant,
}

enum Input<'a> {
    Event(WifiLinkEvent),
    /// A frame from a member.
    Frame(Peer, Kind),
    /// The link endpoint of attempt `id` listens there (`None`: it could
    /// not be made).
    Bound(u64, Option<(Ipv6Addr, u16)>),
    /// The connection of link `id` is up.
    Connected(u64),
    /// The connection of link `id` ended; `failed`: it was not closed by
    /// either side.
    Over {
        id: u64,
        failed: bool,
    },
    /// Members a link would help with now.
    Wanted(&'a [Peer]),
    /// Time passed.
    Tick,
    /// The other device is not a member any more.
    Removed,
    /// The driver goes away.
    Detach,
}

#[cfg_attr(test, derive(Debug, PartialEq))]
enum Action {
    Command(WifiLinkCommand),
    Send(DeviceId, Kind),
    /// Make the link endpoint of attempt `id` on this address.
    Bind {
        id: u64,
        peer: DeviceId,
        role: Role,
        addr: Ipv6Addr,
        scope: u32,
    },
    /// Host: make the link's connection to the joiner's link endpoint.
    Dial(Ipv6Addr, u16),
    /// The link is ready: transfers move to it.
    Ready,
    /// Close the link endpoint, if there is one.
    Close,
    /// One more failure with this member: no new attempt for a while.
    Rest(DeviceId),
}

/// How an attempt ends.
struct Ending {
    why: &'static str,
    /// Send the other side an `End`.
    tell: bool,
    /// The network is still up (or coming up) as far as this side knows.
    stop: bool,
    rest: bool,
}

/// What is known of the link, and what follows from what happens.
struct Machine {
    /// Name of this device's network.
    ssid: String,
    setup_timeout: Duration,
    idle_after: Duration,
    host: bool,
    join: bool,
    attempt: Option<Attempt>,
    last_id: u64,
}

fn valid_addr(addr: &[u8], port: u32) -> Option<(Ipv6Addr, u16)> {
    let addr = Ipv6Addr::from(<[u8; 16]>::try_from(addr).ok()?);
    let port = u16::try_from(port).ok().filter(|p| *p != 0)?;
    (!addr.is_unspecified() && !addr.is_multicast()).then_some((addr, port))
}

/// What a Wi-Fi network can be called and protected with: the platform gets
/// nothing else to work with.
fn valid_network(ssid: &str, passphrase: &str) -> bool {
    (1..=32).contains(&ssid.len())
        && !ssid.chars().any(char::is_control)
        && (8..=63).contains(&passphrase.len())
        && passphrase.bytes().all(|b| (0x20..0x7f).contains(&b))
}

impl Machine {
    fn new(ssid: String, setup_timeout: Duration, idle_after: Duration) -> Self {
        Self {
            ssid,
            setup_timeout,
            idle_after,
            host: false,
            join: false,
            attempt: None,
            last_id: 0,
        }
    }

    fn begin(&mut self, peer: DeviceId, role: Role, phase: Phase, now: Instant) {
        self.last_id += 1;
        self.attempt = Some(Attempt {
            id: self.last_id,
            peer,
            role,
            phase,
            deadline: now + self.setup_timeout,
        });
    }

    fn end(&mut self, ending: Ending, out: &mut Vec<Action>) {
        let Some(attempt) = self.attempt.take() else {
            return;
        };
        info!(peer = %attempt.peer.short(), why = ending.why, "wifi link ended");
        if ending.tell {
            out.push(Action::Send(attempt.peer, Kind::End(proto::WifiLinkEnd {})));
        }
        out.push(Action::Close);
        if ending.stop && !matches!(attempt.phase, Phase::Asked) {
            out.push(Action::Command(WifiLinkCommand::Stop));
        }
        if ending.rest {
            out.push(Action::Rest(attempt.peer));
        }
    }

    /// The attempt failed on this side while the network may still be up.
    fn fail(&mut self, why: &'static str, out: &mut Vec<Action>) {
        self.end(
            Ending {
                why,
                tell: true,
                stop: true,
                rest: true,
            },
            out,
        );
    }

    /// Starts this device's network for the attempt's joiner.
    fn host(&mut self, peer: DeviceId, now: Instant, out: &mut Vec<Action>) {
        let (ssid, passphrase) = (self.ssid.clone(), new_passphrase());
        out.push(Action::Command(WifiLinkCommand::Host {
            ssid: ssid.clone(),
            passphrase: passphrase.clone(),
        }));
        let phase = Phase::Hosting(ssid, passphrase);
        match &mut self.attempt {
            // The setup time runs from the first `Want`.
            Some(a) => a.phase = phase,
            None => self.begin(peer, Role::Host, phase, now),
        }
    }

    fn step(&mut self, input: Input<'_>, now: Instant, usage: Use) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Event(WifiLinkEvent::Able { host, join }) => {
                (self.host, self.join) = (host, join);
            }
            Input::Event(WifiLinkEvent::Up { addr, scope }) => match &self.attempt {
                Some(a) if matches!(a.phase, Phase::Hosting(..) | Phase::Joining) => {
                    out.push(Action::Bind {
                        id: a.id,
                        peer: a.peer,
                        role: a.role,
                        addr,
                        scope,
                    });
                }
                // A network that was given up came up all the same.
                None
                | Some(Attempt {
                    phase: Phase::Asked,
                    ..
                }) => out.push(Action::Command(WifiLinkCommand::Stop)),
                Some(_) => {}
            },
            Input::Event(WifiLinkEvent::Down) => {
                // Before anything was started it is about an earlier network.
                let started = |a: &Attempt| !matches!(a.phase, Phase::Asked);
                if self.attempt.as_ref().is_some_and(started) {
                    self.end(
                        Ending {
                            why: "the network is gone or did not come up",
                            tell: true,
                            stop: false,
                            rest: true,
                        },
                        &mut out,
                    );
                }
            }
            Input::Frame(peer, kind) => self.frame(peer, kind, now, usage, &mut out),
            Input::Bound(id, local) => self.bound(id, local, &mut out),
            Input::Connected(id) => {
                if let Some(a) = self.attempt.as_mut().filter(|a| a.id == id) {
                    if matches!(a.phase, Phase::Connecting) {
                        a.phase = Phase::Ready;
                        out.push(Action::Ready);
                    }
                }
            }
            Input::Over { id, failed } => {
                if self.attempt.as_ref().is_some_and(|a| a.id == id) {
                    if failed {
                        self.fail("the other device does not answer on it", &mut out);
                    } else {
                        self.other_side_ended(true, usage, &mut out);
                    }
                }
            }
            Input::Wanted(peers) => {
                if self.attempt.is_none() {
                    let found = peers
                        .iter()
                        .filter(|p| !p.resting)
                        .find_map(|p| Some((p, role_with(self.host, self.join, p.platform)?)));
                    if let Some((peer, role)) = found {
                        info!(peer = %peer.device.short(), ?role, "wifi link wanted");
                        self.begin(peer.device, role, Phase::Asked, now);
                        out.push(Action::Send(
                            peer.device,
                            Kind::Want(proto::WifiLinkWant {}),
                        ));
                    }
                }
            }
            Input::Tick => {
                let Some(a) = &self.attempt else {
                    return out;
                };
                if matches!(a.phase, Phase::Ready) {
                    if !usage.active && usage.idle >= self.idle_after {
                        self.end(
                            Ending {
                                why: "not in use",
                                tell: true,
                                stop: true,
                                // A link nothing could be moved to is not
                                // worth making again soon.
                                rest: !usage.used,
                            },
                            &mut out,
                        );
                    }
                } else if now >= a.deadline {
                    self.fail("setting it up took too long", &mut out);
                }
            }
            Input::Removed => self.end(
                Ending {
                    why: "the other device is not a member any more",
                    tell: false,
                    stop: true,
                    rest: false,
                },
                &mut out,
            ),
            Input::Detach => self.end(
                Ending {
                    why: "this device stops using it",
                    tell: true,
                    stop: true,
                    rest: false,
                },
                &mut out,
            ),
        }
        out
    }

    /// The other side ended the link. That is the normal end of a link
    /// only if it was used and has not been for a while (by this side's
    /// clock, which need not agree to the second).
    fn other_side_ended(&mut self, tell: bool, usage: Use, out: &mut Vec<Action>) {
        let normal = usage.used && !usage.active && usage.idle * 2 >= self.idle_after;
        self.end(
            Ending {
                why: "ended by the other device",
                tell,
                stop: true,
                rest: !normal,
            },
            out,
        );
    }

    fn frame(&mut self, peer: Peer, kind: Kind, now: Instant, usage: Use, out: &mut Vec<Action>) {
        let from = peer.device;
        // The attempt, if it is with this member.
        let with = self.attempt.as_ref().filter(|a| a.peer == from);
        match kind {
            Kind::Want(_) => {
                let role = role_with(self.host, self.join, peer.platform);
                match (role, &self.attempt, with.map(|a| &a.phase)) {
                    // The joiner decides when to try again (it is its user
                    // who gets asked), so its word counts at any time.
                    (Some(Role::Host), None, _) | (Some(Role::Host), _, Some(Phase::Asked)) => {
                        self.host(from, now, out);
                    }
                    (Some(Role::Join), None, _) if !peer.resting => {
                        self.begin(from, Role::Join, Phase::Asked, now);
                        out.push(Action::Send(from, Kind::Want(proto::WifiLinkWant {})));
                    }
                    // Both asked at once, or the host could not act on the
                    // first one.
                    (Some(Role::Join), _, Some(Phase::Asked)) => {
                        out.push(Action::Send(from, Kind::Want(proto::WifiLinkWant {})));
                    }
                    _ => {}
                }
            }
            Kind::Offer(offer) => {
                let asked =
                    with.is_some_and(|a| a.role == Role::Join && matches!(a.phase, Phase::Asked));
                if !asked {
                    out.push(Action::Send(from, Kind::End(proto::WifiLinkEnd {})));
                    return;
                }
                if !valid_network(&offer.ssid, &offer.passphrase) {
                    self.fail("unusable offer", out);
                } else if !self.join {
                    self.fail("cannot join right now", out);
                } else if let Some(a) = &mut self.attempt {
                    a.phase = Phase::Joining;
                    out.push(Action::Command(WifiLinkCommand::Join {
                        ssid: offer.ssid,
                        passphrase: offer.passphrase,
                    }));
                }
            }
            Kind::Ready(ready) => {
                if !with.is_some_and(|a| matches!(a.phase, Phase::Offered)) {
                    return;
                }
                match (valid_addr(&ready.addr, ready.port), &mut self.attempt) {
                    (Some((addr, port)), Some(a)) => {
                        a.phase = Phase::Connecting;
                        out.push(Action::Dial(addr, port));
                    }
                    _ => self.fail("unusable answer to the offer", out),
                }
            }
            Kind::End(_) => {
                if with.is_some() {
                    self.other_side_ended(false, usage, out);
                }
            }
        }
    }

    fn bound(&mut self, id: u64, local: Option<(Ipv6Addr, u16)>, out: &mut Vec<Action>) {
        let Some(a) = self.attempt.as_mut().filter(|a| a.id == id) else {
            return;
        };
        let Some((addr, port)) = local else {
            self.fail("no endpoint on the network", out);
            return;
        };
        match &a.phase {
            Phase::Hosting(ssid, passphrase) => {
                let offer = proto::WifiLinkOffer {
                    ssid: ssid.clone(),
                    passphrase: passphrase.clone(),
                };
                a.phase = Phase::Offered;
                out.push(Action::Send(a.peer, Kind::Offer(offer)));
            }
            Phase::Joining => {
                let ready = proto::WifiLinkReady {
                    addr: addr.octets().to_vec(),
                    port: port.into(),
                };
                a.phase = Phase::Connecting;
                out.push(Action::Send(a.peer, Kind::Ready(ready)));
            }
            Phase::Asked | Phase::Offered | Phase::Connecting | Phase::Ready => {}
        }
    }
}

// ------------------------------------------------------------ the link

/// Who uses a connection or a link, and since when nobody has.
#[derive(Debug)]
pub(crate) struct Usage {
    users: AtomicUsize,
    used: AtomicBool,
    last: Mutex<Instant>,
}

/// Counts as a user until dropped.
pub(crate) struct InUse(Arc<Usage>);

impl Usage {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            users: AtomicUsize::new(0),
            used: AtomicBool::new(false),
            last: Mutex::new(Instant::now()),
        })
    }

    pub fn hold(self: &Arc<Self>) -> InUse {
        self.users.fetch_add(1, Ordering::Relaxed);
        self.used.store(true, Ordering::Relaxed);
        InUse(self.clone())
    }

    /// How long nobody has used it; `None` while somebody does.
    pub fn idle(&self) -> Option<Duration> {
        (self.users.load(Ordering::Relaxed) == 0).then(|| lock(&self.last).elapsed())
    }

    fn touch(&self) {
        *lock(&self.last) = Instant::now();
    }

    fn get(&self) -> Use {
        let idle = self.idle();
        Use {
            used: self.used.load(Ordering::Relaxed),
            active: idle.is_none(),
            idle: idle.unwrap_or_default(),
        }
    }
}

impl Drop for InUse {
    fn drop(&mut self) {
        // The time first: whoever sees no users must not see an old time.
        self.0.touch();
        self.0.users.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The part of a link that transfers and its connection know.
///
/// A link has one connection. The host dials it ([`Link::dial`]) and the
/// joiner accepts it; both fetch and serve files on it.
#[derive(Debug)]
pub(crate) struct LinkState {
    id: u64,
    peer: DeviceId,
    role: Role,
    conn: OnceLock<XferConn>,
    /// Nothing new goes over it. Set before the manager hears of it, so a
    /// transfer that lost its connection does not come back to the link.
    over: AtomicBool,
    cancel: CancellationToken,
    usage: Arc<Usage>,
    tx: mpsc::UnboundedSender<Msg>,
}

impl LinkState {
    /// A connection came in on the link endpoint. Only the joiner takes
    /// one: the first from the link's host.
    pub async fn accept(self: Arc<Self>, inner: Arc<Inner>, conn: Connection) {
        let remote = DeviceId::from(conn.remote_id());
        let code = if inner.store.verdict(&remote) != Verdict::Member {
            CLOSE_NOT_MEMBER
        } else if self.role != Role::Join || remote != self.peer || !self.take(&inner, &conn) {
            CLOSE_DUPLICATE
        } else {
            return self.serve(inner, conn).await;
        };
        debug!(peer = %remote.short(), "connection on the wifi link refused");
        conn.close(code.into(), b"");
    }

    /// Makes `conn` the link's connection. False when it has one already.
    fn take(self: &Arc<Self>, inner: &Inner, conn: &Connection) -> bool {
        let x = XferConn::new(&inner.rt, conn.clone(), self.usage.clone(), self.id);
        if self.conn.set(x).is_err() {
            return false;
        }
        let closed = conn.weak_handle().closed();
        let link = self.clone();
        inner.rt.spawn(async move {
            // Whoever closed it, the link is over then.
            if let Some(closed) = closed.await {
                let failed = !matches!(
                    closed.reason,
                    ConnectionError::ApplicationClosed(_) | ConnectionError::LocallyClosed
                );
                if !link.over.swap(true, Ordering::AcqRel) {
                    info!(peer = %link.peer.short(), failed, "wifi link lost: {}", closed.reason);
                    let _ = link.tx.send(Msg::Over {
                        id: link.id,
                        failed,
                    });
                }
            }
        });
        let _ = self.tx.send(Msg::Connected(self.id));
        true
    }

    /// Serves what the other side asks for on the link's connection.
    async fn serve(&self, inner: Arc<Inner>, conn: Connection) {
        let usage = Some(self.usage.clone());
        xfer::serve_streams(inner, self.cancel.clone(), conn, usage).await;
    }

    /// The link's connection, while it is up.
    fn conn(&self) -> Option<&XferConn> {
        self.conn
            .get()
            .filter(|x| !self.over.load(Ordering::Acquire) && x.conn.close_reason().is_none())
    }
}

/// A link endpoint: exists from the moment this device is on the network
/// until the link ends.
struct Link {
    state: Arc<LinkState>,
    endpoint: Endpoint,
    router: Router,
    /// This device's address on the link.
    local: SocketAddrV6,
}

impl Link {
    async fn start(
        inner: &Arc<Inner>,
        state: Arc<LinkState>,
        addr: Ipv6Addr,
        scope: u32,
    ) -> Result<Self> {
        let (endpoint, router, port) = net::start_link(inner, addr, scope, state.clone()).await?;
        Ok(Self {
            state,
            endpoint,
            router,
            local: SocketAddrV6::new(addr, port, 0, scope),
        })
    }

    /// Host: makes the link's connection to the joiner's link endpoint,
    /// and serves on it. Tries for as long as the link is being set up: the
    /// first packets on a new network are easily lost.
    fn dial(&self, inner: &Arc<Inner>, addr: Ipv6Addr, port: u16) {
        // The joiner's address, on the interface this device has it on.
        let remote = SocketAddrV6::new(addr, port, 0, self.local.scope_id());
        let (state, endpoint, inner) = (self.state.clone(), self.endpoint.clone(), inner.clone());
        inner.rt.clone().spawn(async move {
            let Ok(key) = state.peer.to_public() else {
                return;
            };
            let addr = EndpointAddr::from_parts(key, [TransportAddr::Ip(remote.into())]);
            let connect = async {
                loop {
                    match endpoint.connect(addr.clone(), ALPN_XFER).await {
                        Ok(conn) => return conn,
                        Err(e) => debug!("cannot reach the joiner on the wifi link yet: {e}"),
                    }
                    time::sleep(REDIAL).await;
                }
            };
            let conn = tokio::select! {
                _ = state.cancel.cancelled() => return,
                conn = connect => conn,
            };
            // The connection keeps what it needs of the endpoint.
            drop(endpoint);
            if state.take(&inner, &conn) {
                state.serve(inner, conn).await;
            }
        });
    }

    /// Closes the endpoint and the connection, in the background.
    fn close(self, rt: &Spawner) {
        self.state.over.store(true, Ordering::Release);
        self.state.cancel.cancel();
        if let Some(x) = self.state.conn.get() {
            x.conn.close(CLOSE_OK.into(), b"");
        }
        rt.spawn(async move {
            // The sockets go with the last handle, at the end of this task.
            if let Err(e) = self.router.shutdown().await {
                debug!("wifi link endpoint close failed: {e}");
            }
        });
    }
}

// ------------------------------------------------------------ the manager

// Not `Debug`: an offer carries a passphrase.
enum Msg {
    Event(WifiLinkEvent),
    Frame(DeviceId, Kind),
    Bound(u64, Result<Link>),
    Connected(u64),
    Over {
        id: u64,
        failed: bool,
    },
    /// The roster changed.
    Members,
}

#[derive(Debug)]
struct Attached {
    /// To the task of this driver; closed once the task has ended.
    tx: mpsc::UnboundedSender<Msg>,
    cancel: CancellationToken,
}

/// After failed attempts with a member.
#[derive(Clone, Copy, Debug)]
struct Rest {
    /// In a row.
    failures: u32,
    /// No new attempt before.
    until: Instant,
}

/// How long to leave a member alone after so many failures in a row.
fn rest_for(failures: u32, first: Duration, max: Duration) -> Duration {
    let factor = 2u32.saturating_pow(failures.saturating_sub(1));
    first.saturating_mul(factor).min(max)
}

/// Wi-Fi link state of a node.
#[derive(Debug)]
pub(crate) struct WifiLinks {
    driver: Mutex<Option<Attached>>,
    ready: Mutex<Option<Arc<LinkState>>>,
    /// Bumped whenever a link becomes ready.
    ready_gen: watch::Sender<u64>,
    /// Members the last attempts failed with. Outlives the driver: an app
    /// that attaches a new one must not ask its user again.
    rests: Mutex<HashMap<DeviceId, Rest>>,
    /// Frames sent since start.
    #[cfg(feature = "test-utils")]
    pub frames_sent: std::sync::atomic::AtomicU64,
}

impl Default for WifiLinks {
    fn default() -> Self {
        Self {
            driver: Mutex::default(),
            ready: Mutex::default(),
            ready_gen: watch::channel(0).0,
            rests: Mutex::default(),
            #[cfg(feature = "test-utils")]
            frames_sent: Default::default(),
        }
    }
}

impl WifiLinks {
    /// The connection of the link to `peer`, if one is ready.
    pub fn conn(&self, peer: &DeviceId) -> Option<XferConn> {
        lock(&self.ready)
            .as_ref()
            .filter(|l| l.peer == *peer)
            .and_then(|l| l.conn().cloned())
    }

    /// What transfers with `peer` go over now: the id of the link, or 0 for
    /// the main endpoint.
    pub fn route(&self, peer: &DeviceId) -> u64 {
        self.conn(peer).map_or(0, |x| x.route)
    }

    /// Waits until a link to `peer` is ready.
    pub async fn wait_ready(&self, peer: &DeviceId) {
        let mut rx = self.ready_gen.subscribe();
        while self.conn(peer).is_none() {
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    /// Test hook: whether this device dialed the connection of the link
    /// that is ready, and where the other side's link endpoint is.
    #[cfg(feature = "test-utils")]
    pub fn debug(&self) -> Option<(bool, std::net::SocketAddr)> {
        let ready = lock(&self.ready);
        let conn = &ready.as_ref()?.conn()?.conn;
        let remote = net::direct_remote_addrs(conn).first().copied()?;
        Some((conn.side() == iroh::endpoint::Side::Client, remote))
    }

    fn tell(&self, msg: Msg) {
        if let Some(attached) = lock(&self.driver).as_ref() {
            let _ = attached.tx.send(msg);
        }
    }
}

/// `Node::wifi_link_attach`.
pub(crate) fn attach(inner: &Arc<Inner>, driver: Arc<dyn WifiLinkDriver>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let cancel = inner.shutdown.child_token();
    let attached = Attached {
        tx: tx.clone(),
        cancel: cancel.clone(),
    };
    if let Some(old) = lock(&inner.wifi_link.driver).replace(attached) {
        old.cancel.cancel();
    }
    info!("wifi link driver attached");
    let tuning = &inner.cfg.tuning;
    let manager = Manager {
        machine: Machine::new(
            network_name(&inner.me),
            tuning.wifi_link_setup_timeout,
            tuning.wifi_link_idle,
        ),
        inner: inner.clone(),
        driver,
        tx,
        link: None,
        slow: HashMap::new(),
    };
    inner.rt.spawn(manager.run(rx, cancel));
}

/// `Node::wifi_link_detach`.
pub(crate) fn detach(inner: &Inner) {
    if let Some(old) = lock(&inner.wifi_link.driver).take() {
        old.cancel.cancel();
        info!("wifi link driver detached");
    }
}

/// Like [`detach`], and waits (briefly) until the platform was told to stop
/// (node shutdown).
pub(crate) async fn stop(inner: &Inner) {
    let old = lock(&inner.wifi_link.driver).take();
    if let Some(old) = old {
        old.cancel.cancel();
        let _ = time::timeout(Duration::from_secs(1), old.tx.closed()).await;
    }
}

/// `Node::wifi_link_event`.
pub(crate) fn event(inner: &Inner, event: WifiLinkEvent) {
    inner.wifi_link.tell(Msg::Event(event));
}

/// A `WifiLink` frame came on the session with `peer`.
pub(crate) fn frame(inner: &Inner, peer: DeviceId, frame: proto::WifiLink) {
    if let Some(kind) = frame.kind {
        inner.wifi_link.tell(Msg::Frame(peer, kind));
    }
}

/// The roster changed: a link to a device that is out ends.
pub(crate) fn membership_changed(inner: &Inner) {
    inner.wifi_link.tell(Msg::Members);
}

/// The task of one attached driver.
struct Manager {
    inner: Arc<Inner>,
    driver: Arc<dyn WifiLinkDriver>,
    machine: Machine,
    tx: mpsc::UnboundedSender<Msg>,
    /// The link endpoint of the current attempt, once there is one.
    link: Option<Link>,
    /// Members with a file on a slow line, and since when.
    slow: HashMap<DeviceId, Instant>,
}

impl Manager {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>, cancel: CancellationToken) {
        loop {
            let msg = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    self.apply(Input::Detach);
                    // An endpoint that was still on its way.
                    while let Ok(msg) = rx.try_recv() {
                        if let Msg::Bound(_, Ok(link)) = msg {
                            link.close(&self.inner.rt);
                        }
                    }
                    return;
                }
                msg = rx.recv() => msg,
                _ = time::sleep(TICK) => None,
            };
            if let Some(msg) = msg {
                self.message(msg);
            }
            self.apply(Input::Tick);
            self.want();
        }
    }

    fn message(&mut self, msg: Msg) {
        match msg {
            Msg::Event(event) => self.apply(Input::Event(event)),
            Msg::Frame(device, kind) => {
                if let Some(peer) = self.peer(&device) {
                    self.apply(Input::Frame(peer, kind));
                }
            }
            Msg::Bound(id, result) => {
                let current = self.machine.attempt.as_ref().is_some_and(|a| a.id == id);
                let local = match result {
                    Ok(link) if current && self.link.is_none() => {
                        let local = (*link.local.ip(), link.local.port());
                        self.link = Some(link);
                        Some(local)
                    }
                    Ok(link) => {
                        // Given up meanwhile.
                        link.close(&self.inner.rt);
                        return;
                    }
                    Err(e) => {
                        info!("no endpoint on the wifi link: {e}");
                        None
                    }
                };
                self.apply(Input::Bound(id, local));
            }
            Msg::Connected(id) => self.apply(Input::Connected(id)),
            Msg::Over { id, failed } => self.apply(Input::Over { id, failed }),
            Msg::Members => {
                let peer = self.machine.attempt.as_ref().map(|a| a.peer);
                if peer.is_some_and(|p| self.inner.store.verdict(&p) != Verdict::Member) {
                    self.apply(Input::Removed);
                }
            }
        }
    }

    /// `device`, if it is a member.
    fn peer(&self, device: &DeviceId) -> Option<Peer> {
        let store = &self.inner.store;
        if store.verdict(device) != Verdict::Member {
            return None;
        }
        let platform = store.member(device).ok().flatten()?.platform;
        let rest = lock(&self.inner.wifi_link.rests).get(device).copied();
        Some(Peer {
            device: *device,
            platform,
            resting: rest.is_some_and(|r| Instant::now() < r.until),
        })
    }

    /// Looks for members a link would help with ("When a link is made and
    /// ended" in the design).
    fn want(&mut self) {
        let tuning = &self.inner.cfg.tuning;
        let slow: BTreeSet<DeviceId> = xfer::slow_sources(&self.inner, tuning.wifi_link_min_file);
        let now = Instant::now();
        self.slow.retain(|d, _| slow.contains(d));
        for device in slow {
            self.slow.entry(device).or_insert(now);
        }
        let settle = SETTLE.min(tuning.relay_grace);
        let peers: Vec<Peer> = self
            .slow
            .iter()
            .filter(|(_, since)| now.duration_since(**since) >= settle)
            .filter(|(d, _)| self.inner.peer_state(d) != ConnState::Offline)
            .filter_map(|(d, _)| self.peer(d))
            .collect();
        if !peers.is_empty() {
            self.apply(Input::Wanted(&peers));
        }
    }

    fn apply(&mut self, input: Input<'_>) {
        let usage = self
            .link
            .as_ref()
            .map(|l| l.state.usage.get())
            .unwrap_or_default();
        let actions = self.machine.step(input, Instant::now(), usage);
        for action in actions {
            self.act(action);
        }
    }

    fn act(&mut self, action: Action) {
        let inner = &self.inner;
        match action {
            Action::Command(cmd) => self.driver.command(cmd),
            Action::Send(peer, kind) => {
                if !sync::send_wifi_link(inner, &peer, kind) {
                    debug!(peer = %peer.short(), "no session for a wifi link frame");
                }
            }
            Action::Bind {
                id,
                peer,
                role,
                addr,
                scope,
            } => {
                let state = Arc::new(LinkState {
                    id,
                    peer,
                    role,
                    conn: OnceLock::new(),
                    over: AtomicBool::new(false),
                    cancel: CancellationToken::new(),
                    usage: Usage::new(),
                    tx: self.tx.clone(),
                });
                let (inner, tx) = (inner.clone(), self.tx.clone());
                inner.rt.clone().spawn(async move {
                    let link = Link::start(&inner, state, addr, scope).await;
                    if let Err(mpsc::error::SendError(Msg::Bound(_, Ok(link)))) =
                        tx.send(Msg::Bound(id, link))
                    {
                        // The driver was detached meanwhile.
                        link.close(&inner.rt);
                    }
                });
            }
            Action::Dial(addr, port) => {
                if let Some(link) = &self.link {
                    link.dial(inner, addr, port);
                }
            }
            Action::Ready => {
                let Some(link) = &self.link else {
                    return;
                };
                link.state.usage.touch();
                let peer = link.state.peer;
                info!(peer = %peer.short(), "wifi link ready");
                lock(&inner.wifi_link.rests).remove(&peer);
                *lock(&inner.wifi_link.ready) = Some(link.state.clone());
                inner.wifi_link.ready_gen.send_modify(|n| *n += 1);
                // What runs on or waits for the other connection comes back
                // over the link.
                let inner = inner.clone();
                inner.rt.clone().spawn(async move {
                    xfer::drop_connection(&inner, &peer).await;
                    inner.bump_conns();
                });
            }
            Action::Close => {
                let Some(link) = self.link.take() else {
                    return;
                };
                {
                    let mut ready = lock(&inner.wifi_link.ready);
                    if ready.as_ref().is_some_and(|l| Arc::ptr_eq(l, &link.state)) {
                        *ready = None;
                    }
                }
                link.close(&inner.rt);
                inner.bump_conns();
            }
            Action::Rest(peer) => {
                let tuning = &inner.cfg.tuning;
                let (first, max) = (tuning.wifi_link_retry_after, tuning.wifi_link_retry_max);
                let mut rests = lock(&inner.wifi_link.rests);
                let failures = rests.get(&peer).map_or(0, |r| r.failures) + 1;
                let until = Instant::now() + rest_for(failures, first, max);
                rests.insert(peer, Rest { failures, until });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    const SETUP: Duration = Duration::from_secs(60);
    const IDLE: Duration = Duration::from_secs(60);
    const ADDR: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
    const THEIRS: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);
    const IN_USE: Use = Use {
        used: true,
        active: true,
        idle: Duration::ZERO,
    };

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn member(n: u8, platform: Platform) -> Peer {
        Peer {
            device: id(n),
            platform,
            resting: false,
        }
    }

    fn phone() -> Peer {
        member(1, Platform::Android)
    }

    fn computer() -> Peer {
        member(2, Platform::Windows)
    }

    fn idle_for(idle: Duration) -> Use {
        Use {
            used: true,
            active: false,
            idle,
        }
    }

    fn want() -> Kind {
        Kind::Want(proto::WifiLinkWant {})
    }

    fn end() -> Kind {
        Kind::End(proto::WifiLinkEnd {})
    }

    fn offer() -> Kind {
        Kind::Offer(proto::WifiLinkOffer {
            ssid: "DIRECT-FB-abcdefgh".into(),
            passphrase: "a".repeat(20),
        })
    }

    fn ready() -> Kind {
        Kind::Ready(proto::WifiLinkReady {
            addr: THEIRS.octets().to_vec(),
            port: 4000,
        })
    }

    const STOP: Action = Action::Command(WifiLinkCommand::Stop);

    struct Sim {
        m: Machine,
        now: Instant,
    }

    impl Sim {
        fn new(host: bool, join: bool) -> Self {
            let mut sim = Self {
                m: Machine::new("DIRECT-FB-test".into(), SETUP, IDLE),
                now: Instant::now(),
            };
            sim.event(WifiLinkEvent::Able { host, join });
            sim
        }

        fn with(&mut self, input: Input<'_>, usage: Use) -> Vec<Action> {
            self.m.step(input, self.now, usage)
        }

        fn step(&mut self, input: Input<'_>) -> Vec<Action> {
            self.with(input, Use::default())
        }

        fn event(&mut self, event: WifiLinkEvent) -> Vec<Action> {
            self.step(Input::Event(event))
        }

        fn frame(&mut self, from: Peer, kind: Kind) -> Vec<Action> {
            self.step(Input::Frame(from, kind))
        }

        fn up(&mut self) -> Vec<Action> {
            self.event(WifiLinkEvent::Up {
                addr: ADDR,
                scope: 7,
            })
        }

        fn bound(&mut self) -> Vec<Action> {
            let id = self.m.last_id;
            self.step(Input::Bound(id, Some((ADDR, 5000))))
        }

        fn idle(&self) -> bool {
            self.m.attempt.is_none()
        }
    }

    /// A joiner with a ready link to `computer()`.
    fn joined() -> Sim {
        let mut s = Sim::new(false, true);
        s.step(Input::Wanted(&[computer()]));
        s.frame(computer(), offer());
        s.up();
        s.bound();
        assert_eq!(s.step(Input::Connected(1)), vec![Action::Ready]);
        s
    }

    #[test]
    fn who_can_form_a_link() {
        use Platform::*;
        assert_eq!(role_with(true, false, Android), Some(Role::Host));
        assert_eq!(role_with(false, true, Windows), Some(Role::Join));
        assert_eq!(role_with(false, true, Android), None);
        assert_eq!(role_with(true, false, Windows), None);
        for p in [Linux, Macos, Ios, Cli, Web] {
            assert_eq!(role_with(true, true, p), None);
        }
        assert_eq!(role_with(false, false, Android), None);
    }

    #[test]
    fn the_joiner_wants_a_link() {
        let mut s = Sim::new(false, true);
        // Nobody it can link with, or too soon.
        let resting = Peer {
            resting: true,
            ..computer()
        };
        assert_eq!(s.step(Input::Wanted(&[phone(), resting])), vec![]);
        assert_eq!(
            s.step(Input::Wanted(&[resting, computer()])),
            vec![Action::Send(id(2), want())]
        );
        // One at a time.
        assert_eq!(s.step(Input::Wanted(&[computer()])), vec![]);
        assert_eq!(
            s.frame(computer(), offer()),
            vec![Action::Command(WifiLinkCommand::Join {
                ssid: "DIRECT-FB-abcdefgh".into(),
                passphrase: "a".repeat(20),
            })]
        );
        assert_eq!(
            s.up(),
            vec![Action::Bind {
                id: 1,
                peer: id(2),
                role: Role::Join,
                addr: ADDR,
                scope: 7
            }]
        );
        let mine = proto::WifiLinkReady {
            addr: ADDR.octets().to_vec(),
            port: 5000,
        };
        // It announces itself and waits: dialing is the host's part.
        assert_eq!(s.bound(), vec![Action::Send(id(2), Kind::Ready(mine))]);
        assert_eq!(s.step(Input::Connected(9)), vec![]);
        assert_eq!(s.step(Input::Connected(1)), vec![Action::Ready]);
        assert_eq!(s.step(Input::Connected(1)), vec![]);
    }

    #[test]
    fn the_host_starts_a_network_only_after_the_joiners_want() {
        let mut s = Sim::new(true, false);
        assert_eq!(
            s.step(Input::Wanted(&[phone()])),
            vec![Action::Send(id(1), want())]
        );
        // Somebody else's frames change nothing.
        assert_eq!(s.frame(member(3, Platform::Android), want()), vec![]);
        assert_eq!(s.frame(computer(), want()), vec![]);
        let out = s.frame(phone(), want());
        let [Action::Command(WifiLinkCommand::Host { ssid, passphrase })] = &out[..] else {
            panic!("{out:?}");
        };
        assert_eq!(ssid, "DIRECT-FB-test");
        let passphrase = passphrase.clone();
        // A second one while it starts is nothing new.
        assert_eq!(s.frame(phone(), want()), vec![]);
        assert_eq!(s.up().len(), 1);
        let out = s.bound();
        let [Action::Send(to, Kind::Offer(o))] = &out[..] else {
            panic!("{out:?}");
        };
        assert_eq!((*to, &o.passphrase), (id(1), &passphrase));
        assert_eq!(s.frame(phone(), ready()), vec![Action::Dial(THEIRS, 4000)]);
        assert_eq!(s.step(Input::Connected(1)), vec![Action::Ready]);

        // Unasked, the joiner's word is enough, whenever it comes; the
        // passphrase is a new one.
        let mut s = Sim::new(true, false);
        let resting = Peer {
            resting: true,
            ..phone()
        };
        let out = s.frame(resting, want());
        let [Action::Command(WifiLinkCommand::Host { passphrase: p, .. })] = &out[..] else {
            panic!("{out:?}");
        };
        assert_ne!(*p, passphrase);
    }

    #[test]
    fn a_joiner_answers_a_want_if_it_can() {
        let mut s = Sim::new(false, true);
        assert_eq!(
            s.frame(computer(), want()),
            vec![Action::Send(id(2), want())]
        );
        // Again while waiting for the offer: the host may not have been
        // able to act on the first one.
        assert_eq!(
            s.frame(computer(), want()),
            vec![Action::Send(id(2), want())]
        );
        // Not able, or not again yet: silence.
        let mut s = Sim::new(false, false);
        assert_eq!(s.frame(computer(), want()), vec![]);
        let mut s = Sim::new(false, true);
        let resting = Peer {
            resting: true,
            ..computer()
        };
        assert_eq!(s.frame(resting, want()), vec![]);
        assert!(s.idle());
    }

    #[test]
    fn an_unexpected_offer_is_answered_with_end_and_the_rest_ignored() {
        let mut s = Sim::new(false, true);
        assert_eq!(
            s.frame(computer(), offer()),
            vec![Action::Send(id(2), end())]
        );
        for kind in [ready(), end()] {
            assert_eq!(s.frame(computer(), kind), vec![]);
        }
        // While asking somebody else.
        s.step(Input::Wanted(&[computer()]));
        assert_eq!(
            s.frame(member(4, Platform::Windows), offer()),
            vec![Action::Send(id(4), end())]
        );
        assert!(!s.idle());
        // Events about an earlier network.
        assert_eq!(s.event(WifiLinkEvent::Down), vec![]);
        assert_eq!(s.up(), vec![STOP]);
        assert!(!s.idle());
    }

    #[test]
    fn late_events_of_an_abandoned_network_change_nothing() {
        let mut s = Sim::new(true, false);
        s.frame(phone(), want());
        s.now += SETUP;
        assert!(s.step(Input::Tick).contains(&STOP));
        // It came up after all, or went down: nobody is held back for it.
        assert_eq!(s.up(), vec![STOP]);
        assert_eq!(s.event(WifiLinkEvent::Down), vec![]);
        assert!(s.idle());
        // The next one does not wait for the abandoned one.
        assert!(matches!(
            s.frame(phone(), want())[..],
            [Action::Command(WifiLinkCommand::Host { .. })]
        ));
    }

    #[test]
    fn a_link_outlives_the_ability_to_join() {
        let mut s = joined();
        for join in [false, false, true] {
            let able = WifiLinkEvent::Able { host: false, join };
            assert_eq!(s.event(able), vec![]);
            assert_eq!(s.with(Input::Tick, IN_USE), vec![]);
        }
        assert!(!s.idle());
        // Before the first `Able` a device can do nothing.
        let mut m = Machine::new(String::new(), SETUP, IDLE);
        let peers = [phone(), computer()];
        let out = m.step(Input::Wanted(&peers), s.now, Use::default());
        assert_eq!(out, vec![]);
    }

    #[test]
    fn unusable_offers_are_declined() {
        let bad = |change: fn(&mut proto::WifiLinkOffer)| {
            let Kind::Offer(mut o) = offer() else {
                unreachable!()
            };
            change(&mut o);
            let mut s = Sim::new(false, true);
            s.step(Input::Wanted(&[computer()]));
            let out = s.frame(computer(), Kind::Offer(o));
            assert_eq!(
                out,
                vec![
                    Action::Send(id(2), end()),
                    Action::Close,
                    Action::Rest(id(2))
                ]
            );
        };
        bad(|o| o.ssid = String::new());
        bad(|o| o.ssid = "x".repeat(33));
        bad(|o| o.passphrase = "short".into());
        // Nowhere to dial.
        let addr = THEIRS.octets().to_vec();
        for (addr, port) in [
            (addr.clone(), 0),
            (addr, 70_000),
            (vec![1; 4], 4000),
            (vec![0; 16], 4000),
        ] {
            let mut s = Sim::new(true, false);
            s.frame(phone(), want());
            s.up();
            s.bound();
            let ready = Kind::Ready(proto::WifiLinkReady { addr, port });
            assert!(s.frame(phone(), ready).contains(&Action::Rest(id(1))));
        }
    }

    #[test]
    fn pauses_double_with_every_failure_in_a_row() {
        let (first, max) = (Duration::from_secs(600), Duration::from_secs(86_400));
        let minutes = |n| rest_for(n, first, max).as_secs() / 60;
        assert_eq!([1, 2, 3, 8].map(minutes), [10, 20, 40, 1280]);
        assert_eq!([9, 40, u32::MAX].map(minutes), [1440; 3]);
    }

    #[test]
    fn a_declined_prompt_ends_the_attempt_for_a_while() {
        let mut s = Sim::new(false, true);
        s.step(Input::Wanted(&[computer()]));
        s.frame(computer(), offer());
        assert_eq!(
            s.event(WifiLinkEvent::Down),
            vec![
                Action::Send(id(2), end()),
                Action::Close,
                Action::Rest(id(2))
            ]
        );
        assert!(s.idle());
        // The host's side of it.
        let mut s = Sim::new(true, false);
        s.frame(phone(), want());
        s.up();
        s.bound();
        assert_eq!(
            s.frame(phone(), end()),
            vec![Action::Close, STOP, Action::Rest(id(1))]
        );
    }

    #[test]
    fn setting_up_has_a_deadline_from_the_first_want() {
        let mut s = Sim::new(true, false);
        s.step(Input::Wanted(&[phone()]));
        s.now += SETUP / 2;
        s.frame(phone(), want());
        assert_eq!(s.step(Input::Tick), vec![]);
        s.now += SETUP / 2;
        assert_eq!(
            s.step(Input::Tick),
            vec![
                Action::Send(id(1), end()),
                Action::Close,
                STOP,
                Action::Rest(id(1))
            ]
        );
        // Nobody answered: nothing was started, nothing to stop.
        let mut s = Sim::new(true, false);
        s.step(Input::Wanted(&[phone()]));
        s.now += SETUP;
        assert!(!s.step(Input::Tick).contains(&STOP));
        // A ready link has none.
        let mut s = joined();
        s.now += SETUP * 2;
        assert_eq!(s.with(Input::Tick, IN_USE), vec![]);
    }

    #[test]
    fn a_link_ends_when_idle_and_only_a_failure_is_held_against_it() {
        let rests = |out: &[Action]| out.contains(&Action::Rest(id(2)));
        let mut s = joined();
        let almost = IDLE - Duration::from_secs(1);
        assert_eq!(s.with(Input::Tick, idle_for(almost)), vec![]);
        assert_eq!(
            s.with(Input::Tick, idle_for(IDLE)),
            vec![Action::Send(id(2), end()), Action::Close, STOP]
        );
        // Never used at all: not again soon.
        let never = Use {
            idle: IDLE,
            ..Use::default()
        };
        assert!(rests(&joined().with(Input::Tick, never)));
        // The other side's clock ran out first.
        let out = joined().with(Input::Frame(computer(), end()), idle_for(almost));
        assert_eq!(out, vec![Action::Close, STOP]);
        // It ended it in the middle of a transfer, or right after one.
        for usage in [IN_USE, idle_for(Duration::from_millis(10))] {
            let out = joined().with(Input::Frame(computer(), end()), usage);
            assert_eq!(out, vec![Action::Close, STOP, Action::Rest(id(2))]);
        }
        // A connection of it died.
        let over = |id, failed| Input::Over { id, failed };
        assert!(rests(&joined().with(over(1, true), idle_for(almost))));
        assert!(!rests(&joined().with(over(1, false), idle_for(almost))));
        // One of an earlier link.
        assert_eq!(joined().step(over(9, true)), vec![]);
        // The network went away: no `Stop` for it.
        let out = joined().with(Input::Event(WifiLinkEvent::Down), IN_USE);
        assert!(rests(&out) && !out.contains(&STOP));
        // The member is out: it is told nothing.
        assert_eq!(joined().step(Input::Removed), vec![Action::Close, STOP]);
    }

    #[test]
    fn names_are_stable_and_passphrases_are_not() {
        let name = network_name(&id(1));
        assert_eq!(name, network_name(&id(1)));
        assert_ne!(name, network_name(&id(2)));
        let tail = name.strip_prefix("DIRECT-FB-").unwrap();
        let ok = |s: &str| s.bytes().all(|b| ALPHABET.contains(&b));
        assert!(tail.len() == 8 && ok(tail), "{name}");
        let (a, b) = (new_passphrase(), new_passphrase());
        assert!(a.len() == 20 && ok(&a) && a != b);
        assert!(valid_network(&name, &a));
    }

    /// The frame as released versions know it.
    #[derive(Clone, PartialEq, prost::Message)]
    struct ReleasedFrame {
        #[prost(oneof = "ReleasedKind", tags = "3, 4")]
        kind: Option<ReleasedKind>,
    }

    #[derive(Clone, PartialEq, prost::Oneof)]
    enum ReleasedKind {
        #[prost(message, tag = "3")]
        Ping(proto::SyncPing),
        #[prost(message, tag = "4")]
        Pong(proto::SyncPing),
    }

    #[test]
    fn a_version_without_the_feature_reads_the_frame_as_one_without_a_kind() {
        let frame = proto::SyncFrame {
            kind: Some(proto::sync_frame::Kind::WifiLink(proto::WifiLink {
                kind: Some(offer()),
            })),
        };
        let read = ReleasedFrame::decode(frame.encode_to_vec().as_slice()).unwrap();
        assert_eq!(read.kind, None);
    }
}
