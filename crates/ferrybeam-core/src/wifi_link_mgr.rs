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

use iroh::{endpoint::Connection, protocol::Router, Endpoint, EndpointAddr, TransportAddr};
use tokio::sync::{mpsc, watch, Notify};
use tokio_util::sync::CancellationToken;
use tracing::{debug, info};

use crate::{
    ble_mgr::{self, Usable},
    config::Tuning,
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

/// How often things are looked at while a link is being made or is up.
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
    pausing: bool,
}

/// What the decisions depend on besides the state and the input.
#[derive(Clone, Copy)]
struct Seen<'a> {
    now: Instant,
    /// How long no transfer has used the link; `None` while one does.
    idle: Option<Duration>,
    bluetooth: Usable,
    /// Whether there is a recognized Bluetooth link with a member, which is
    /// the proof that it is near.
    near: &'a dyn Fn(&DeviceId) -> bool,
}

enum Phase {
    /// Waiting to hear that Bluetooth is on; nothing sent yet.
    Checking,
    /// `Want` sent.
    Asked,
    /// Host: has the joiner's `Want`; starts as soon as the joiner is near.
    Looking,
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

impl Phase {
    /// No network has been started or joined yet.
    fn early(&self) -> bool {
        matches!(self, Phase::Checking | Phase::Asked | Phase::Looking)
    }
}

/// The one link that is being made or is up.
struct Attempt {
    id: u64,
    peer: DeviceId,
    role: Role,
    phase: Phase,
    /// The other device has been near since the attempt began.
    found: bool,
    /// Not found by then: given up.
    near_until: Instant,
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
    /// The connection of link `id` ended.
    Over(u64),
    /// Members a link would help with now.
    Wanted(&'a [Peer]),
    /// Time passed, or something of [`Seen`] changed.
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
    /// The attempt with this member ended before the link was ready.
    Pause(DeviceId, Outcome),
}

/// How an attempt that did not become a link went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// Nothing came of it: no network was started.
    Nothing,
    /// A network was started for it.
    Failed,
}

/// How an attempt ends.
struct Ending {
    why: &'static str,
    /// Send the other side an `End`.
    tell: bool,
    /// The network is still up (or coming up) as far as this side knows.
    stop: bool,
}

/// What is known of the link, and what follows from what happens.
struct Machine {
    /// Name of this device's network.
    ssid: String,
    setup_timeout: Duration,
    near_wait: Duration,
    idle_after: Duration,
    host: bool,
    join: bool,
    attempt: Option<Attempt>,
    /// Joiner: a host whose `Want` came when this device was not able, and
    /// when that was.
    asked_by: Option<(DeviceId, Instant)>,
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
    fn new(ssid: String, tuning: &Tuning) -> Self {
        Self {
            ssid,
            setup_timeout: tuning.wifi_link_setup_timeout,
            near_wait: tuning.wifi_link_near_wait,
            idle_after: tuning.wifi_link_idle,
            host: false,
            join: false,
            attempt: None,
            asked_by: None,
            last_id: 0,
        }
    }

    /// `first`: when the first `Want` was sent or received.
    fn begin(&mut self, peer: DeviceId, role: Role, phase: Phase, first: Instant, now: Instant) {
        self.last_id += 1;
        self.asked_by = None;
        self.attempt = Some(Attempt {
            id: self.last_id,
            peer,
            role,
            phase,
            found: false,
            near_until: now + self.near_wait,
            deadline: first + self.setup_timeout,
        });
    }

    /// The member an attempt depends on being near, and until when to look
    /// for it.
    fn looking(&self) -> Option<(DeviceId, Instant)> {
        self.attempt
            .as_ref()
            .filter(|a| !matches!(a.phase, Phase::Ready))
            .map(|a| (a.peer, a.near_until))
    }

    fn end(&mut self, ending: Ending, out: &mut Vec<Action>) {
        let Some(attempt) = self.attempt.take() else {
            return;
        };
        info!(peer = %attempt.peer.short(), why = ending.why, "wifi link ended");
        if ending.tell && !matches!(attempt.phase, Phase::Checking) {
            out.push(Action::Send(attempt.peer, Kind::End(proto::WifiLinkEnd {})));
        }
        out.push(Action::Close);
        if ending.stop && !attempt.phase.early() {
            out.push(Action::Command(WifiLinkCommand::Stop));
        }
        // A link that was ready is no failure, however it ends.
        if attempt.phase.early() {
            out.push(Action::Pause(attempt.peer, Outcome::Nothing));
        } else if !matches!(attempt.phase, Phase::Ready) {
            out.push(Action::Pause(attempt.peer, Outcome::Failed));
        }
    }

    /// Ends the attempt or the link while the network, if there is one, is
    /// still up.
    fn give_up(&mut self, why: &'static str, out: &mut Vec<Action>) {
        self.end(
            Ending {
                why,
                tell: true,
                stop: true,
            },
            out,
        );
    }

    fn step(&mut self, input: Input<'_>, seen: Seen<'_>) -> Vec<Action> {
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
                Some(a) if !a.phase.early() => {}
                // A network that was given up came up all the same.
                _ => out.push(Action::Command(WifiLinkCommand::Stop)),
            },
            Input::Event(WifiLinkEvent::Down) => {
                // Before anything was started it is about an earlier network.
                if self.attempt.as_ref().is_some_and(|a| !a.phase.early()) {
                    self.end(
                        Ending {
                            why: "the network is gone or did not come up",
                            tell: true,
                            stop: false,
                        },
                        &mut out,
                    );
                }
            }
            Input::Frame(peer, kind) => self.frame(peer, kind, seen, &mut out),
            Input::Bound(id, local) => self.bound(id, local, &mut out),
            Input::Connected(id) => {
                if let Some(a) = self.attempt.as_mut().filter(|a| a.id == id) {
                    if matches!(a.phase, Phase::Connecting) {
                        a.phase = Phase::Ready;
                        out.push(Action::Ready);
                    }
                }
            }
            Input::Over(id) => {
                if self.attempt.as_ref().is_some_and(|a| a.id == id) {
                    self.give_up("its connection is gone", &mut out);
                }
            }
            Input::Wanted(peers) => {
                if self.attempt.is_none() && seen.bluetooth != Usable::No {
                    let found = peers
                        .iter()
                        .filter(|p| !p.pausing)
                        .find_map(|p| Some((p, role_with(self.host, self.join, p.platform)?)));
                    if let Some((peer, role)) = found {
                        info!(peer = %peer.device.short(), ?role, "wifi link wanted");
                        self.begin(peer.device, role, Phase::Checking, seen.now, seen.now);
                    }
                }
            }
            Input::Tick => {}
            Input::Removed => {
                self.end(
                    Ending {
                        why: "the other device is not a member any more",
                        tell: false,
                        stop: true,
                    },
                    &mut out,
                );
                // Paired again, it starts afresh.
                out.retain(|a| !matches!(a, Action::Pause(..)));
            }
            Input::Detach => {
                self.give_up("this device stops using it", &mut out);
                self.asked_by = None;
                return out;
            }
        }
        self.advance(seen, &mut out);
        out
    }

    /// What follows from the time and from what is seen, whatever the
    /// input was.
    fn advance(&mut self, seen: Seen<'_>, out: &mut Vec<Action>) {
        let Seen { now, bluetooth, .. } = seen;
        if let Some((host, asked)) = self.asked_by {
            if now >= asked + self.setup_timeout {
                self.asked_by = None;
            } else if self.attempt.is_none() && self.join && bluetooth != Usable::No {
                self.begin(host, Role::Join, Phase::Checking, asked, now);
            }
        }
        let Some(a) = &mut self.attempt else {
            return;
        };
        let near = (seen.near)(&a.peer);
        a.found |= near;
        match a.phase {
            Phase::Checking if bluetooth == Usable::Yes => {
                a.phase = Phase::Asked;
                out.push(Action::Send(a.peer, Kind::Want(proto::WifiLinkWant {})));
            }
            Phase::Checking if bluetooth == Usable::No => {
                return self.give_up("bluetooth is off", out);
            }
            Phase::Looking if near && self.host => {
                // The passphrase is for this network only.
                let (ssid, passphrase) = (self.ssid.clone(), new_passphrase());
                a.phase = Phase::Hosting(ssid.clone(), passphrase.clone());
                out.push(Action::Command(WifiLinkCommand::Host { ssid, passphrase }));
            }
            Phase::Looking if near => return self.give_up("cannot host any more", out),
            Phase::Ready => {
                if seen.idle.is_some_and(|t| t >= self.idle_after) {
                    self.give_up("not in use", out);
                }
                return;
            }
            _ => {}
        }
        if a.phase.early() && !a.found && now >= a.near_until {
            self.give_up("the other device is not near", out);
        } else if now >= a.deadline {
            self.give_up("setting it up took too long", out);
        }
    }

    fn frame(&mut self, peer: Peer, kind: Kind, seen: Seen<'_>, out: &mut Vec<Action>) {
        let from = peer.device;
        // The attempt, if it is with this member.
        let with = self.attempt.as_ref().filter(|a| a.peer == from);
        let bluetooth = seen.bluetooth != Usable::No;
        match kind {
            // From a joiner.
            Kind::Want(_) if peer.platform == Platform::Android => match &mut self.attempt {
                Some(a) if a.peer == from => {
                    if a.role == Role::Host && matches!(a.phase, Phase::Checking | Phase::Asked) {
                        a.phase = Phase::Looking;
                    }
                }
                Some(other) => {
                    if other.role == Role::Host {
                        out.push(Action::Send(from, Kind::End(proto::WifiLinkEnd {})));
                    }
                }
                // The joiner decides when to try again (it is its user who
                // gets asked), so its word counts even during a pause.
                None if self.host && bluetooth => {
                    self.begin(from, Role::Host, Phase::Looking, seen.now, seen.now);
                }
                None => {}
            },
            // From a host.
            Kind::Want(_) if peer.platform == Platform::Windows => match &self.attempt {
                Some(a) => {
                    // Both asked at once, or the host could not act on the
                    // first one.
                    if a.peer == from && a.role == Role::Join && matches!(a.phase, Phase::Asked) {
                        out.push(Action::Send(from, Kind::Want(proto::WifiLinkWant {})));
                    }
                }
                None if peer.pausing => {}
                None if self.join && bluetooth => {
                    self.begin(from, Role::Join, Phase::Checking, seen.now, seen.now);
                }
                None => self.asked_by = Some((from, seen.now)),
            },
            Kind::Want(_) => {}
            Kind::Offer(offer) => {
                let asked =
                    with.is_some_and(|a| a.role == Role::Join && matches!(a.phase, Phase::Asked));
                if !asked {
                    out.push(Action::Send(from, Kind::End(proto::WifiLinkEnd {})));
                } else if !valid_network(&offer.ssid, &offer.passphrase) {
                    self.give_up("unusable offer", out);
                } else if !self.join {
                    self.give_up("cannot join right now", out);
                } else if !bluetooth || !(seen.near)(&from) {
                    self.give_up("an offer from a device that is not near", out);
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
                    _ => self.give_up("unusable answer to the offer", out),
                }
            }
            Kind::End(_) => {
                if with.is_some() {
                    self.end(
                        Ending {
                            why: "ended by the other device",
                            tell: false,
                            stop: true,
                        },
                        out,
                    );
                } else if self.asked_by.is_some_and(|(host, _)| host == from) {
                    self.asked_by = None;
                }
            }
        }
    }

    fn bound(&mut self, id: u64, local: Option<(Ipv6Addr, u16)>, out: &mut Vec<Action>) {
        let Some(a) = self.attempt.as_mut().filter(|a| a.id == id) else {
            return;
        };
        let Some((addr, port)) = local else {
            self.give_up("no endpoint on the network", out);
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
            _ => {}
        }
    }
}

// ------------------------------------------------------------ the link

/// Who uses a connection or a link, and since when nobody has.
#[derive(Debug)]
pub(crate) struct Usage {
    users: AtomicUsize,
    last: Mutex<Instant>,
}

/// Counts as a user until dropped.
pub(crate) struct InUse(Arc<Usage>);

impl Usage {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            users: AtomicUsize::new(0),
            last: Mutex::new(Instant::now()),
        })
    }

    pub fn hold(self: &Arc<Self>) -> InUse {
        self.users.fetch_add(1, Ordering::Relaxed);
        InUse(self.clone())
    }

    /// How long nobody has used it; `None` while somebody does.
    pub fn idle(&self) -> Option<Duration> {
        (self.users.load(Ordering::Relaxed) == 0).then(|| lock(&self.last).elapsed())
    }

    fn touch(&self) {
        *lock(&self.last) = Instant::now();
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
                if !link.over.swap(true, Ordering::AcqRel) {
                    info!(peer = %link.peer.short(), "wifi link lost: {}", closed.reason);
                    let _ = link.tx.send(Msg::Over(link.id));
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
    Over(u64),
    /// The roster changed.
    Members,
}

#[derive(Debug)]
struct Attached {
    /// To the task of this driver; closed once the task has ended.
    tx: mpsc::UnboundedSender<Msg>,
    cancel: CancellationToken,
}

/// After attempts with a member that did not become a link.
#[derive(Clone, Copy, Debug, Default)]
struct Pause {
    /// Times in a row a network was started for nothing.
    failures: u32,
    last_failure: Option<Instant>,
    /// No new attempt before.
    until: Option<Instant>,
}

impl Pause {
    fn after(self, outcome: Outcome, now: Instant, first: Duration, max: Duration) -> Self {
        // Long enough ago to be forgotten.
        let old = self.last_failure.is_none_or(|t| now >= t + max);
        let mut next = if old { Self::default() } else { self };
        let mut wait = first;
        if outcome == Outcome::Failed {
            next.failures += 1;
            next.last_failure = Some(now);
            wait = first.saturating_mul(2u32.saturating_pow(next.failures - 1));
        }
        // Never shorter than what was there: a host serves a joiner during
        // its own pause.
        next.until = self.until.max(Some(now + wait.min(max)));
        next
    }
}

/// Wi-Fi link state of a node.
#[derive(Debug)]
pub(crate) struct WifiLinks {
    driver: Mutex<Option<Attached>>,
    ready: Mutex<Option<Arc<LinkState>>>,
    /// Bumped whenever a link becomes ready.
    ready_gen: watch::Sender<u64>,
    /// Members attempts have failed with. Outlives the driver: an app that
    /// attaches a new one must not ask its user again.
    pauses: Mutex<HashMap<DeviceId, Pause>>,
    /// Something the manager waits for may have changed: a download, or
    /// Bluetooth.
    poke: Notify,
    /// Frames sent since start.
    #[cfg(feature = "test-utils")]
    pub frames_sent: std::sync::atomic::AtomicU64,
    /// Times the manager woke up since start.
    #[cfg(feature = "test-utils")]
    pub wakes: std::sync::atomic::AtomicU64,
}

impl Default for WifiLinks {
    fn default() -> Self {
        Self {
            driver: Mutex::default(),
            ready: Mutex::default(),
            ready_gen: watch::channel(0).0,
            pauses: Mutex::default(),
            poke: Notify::new(),
            #[cfg(feature = "test-utils")]
            frames_sent: Default::default(),
            #[cfg(feature = "test-utils")]
            wakes: Default::default(),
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
    let manager = Manager {
        machine: Machine::new(network_name(&inner.me), &inner.cfg.tuning),
        inner: inner.clone(),
        driver,
        tx,
        link: None,
        looking: None,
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

/// Something the manager may be waiting for changed: which downloads are on
/// a slow line, or Bluetooth.
pub(crate) fn poke(inner: &Inner) {
    inner.wifi_link.poke.notify_one();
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
    /// What Bluetooth was last told to look for.
    looking: Option<(DeviceId, Instant)>,
    /// Members with a file on a slow line, and since when.
    slow: HashMap<DeviceId, Instant>,
}

impl Manager {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<Msg>, cancel: CancellationToken) {
        let inner = self.inner.clone();
        let mut conns = inner.conn_gen.subscribe();
        // `None`: nothing to time, sleeps until something happens.
        let mut wake: Option<Instant> = None;
        loop {
            let timer = async {
                match wake {
                    Some(at) => time::sleep_until(at).await,
                    None => std::future::pending().await,
                }
            };
            let msg = tokio::select! {
                biased;
                _ = cancel.cancelled() => {
                    self.apply(Input::Detach);
                    self.look();
                    // An endpoint that was still on its way.
                    while let Ok(msg) = rx.try_recv() {
                        if let Msg::Bound(_, Ok(link)) = msg {
                            link.close(&self.inner.rt);
                        }
                    }
                    return;
                }
                msg = rx.recv() => msg,
                _ = inner.wifi_link.poke.notified() => None,
                _ = conns.changed() => None,
                _ = timer => None,
            };
            #[cfg(feature = "test-utils")]
            inner.wifi_link.wakes.fetch_add(1, Ordering::Relaxed);
            if let Some(msg) = msg {
                self.message(msg);
            }
            self.apply(Input::Tick);
            wake = self.want();
            self.look();
        }
    }

    /// Tells Bluetooth whom to look for, when that changed.
    fn look(&mut self) {
        let looking = self.machine.looking();
        if self.looking != looking {
            self.looking = looking;
            ble_mgr::look_for(&self.inner, looking);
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
            Msg::Over(id) => self.apply(Input::Over(id)),
            Msg::Members => {
                let out = |d: DeviceId| self.inner.store.verdict(&d) != Verdict::Member;
                if self.machine.asked_by.is_some_and(|(d, _)| out(d)) {
                    self.machine.asked_by = None;
                }
                if self.machine.attempt.as_ref().is_some_and(|a| out(a.peer)) {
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
        Some(Peer {
            device: *device,
            platform,
            pausing: self.pause_until(device).is_some_and(|t| Instant::now() < t),
        })
    }

    fn pause_until(&self, device: &DeviceId) -> Option<Instant> {
        lock(&self.inner.wifi_link.pauses).get(device)?.until
    }

    fn bluetooth(&self) -> Usable {
        self.inner.ble.usable(self.inner.cfg.enable_ble)
    }

    /// Looks for members a link would help with ("When a link is made and
    /// ended" in the design). Returns when to look again at the latest.
    fn want(&mut self) -> Option<Instant> {
        let tuning = &self.inner.cfg.tuning;
        let slow: BTreeSet<DeviceId> = xfer::slow_sources(&self.inner, tuning.wifi_link_min_file);
        let settle = SETTLE.min(tuning.relay_grace);
        let setup = tuning.wifi_link_setup_timeout;
        let now = Instant::now();
        self.slow.retain(|d, _| slow.contains(d));
        for device in slow {
            self.slow.entry(device).or_insert(now);
        }
        let mut wake = self.machine.asked_by.map(|(_, asked)| asked + setup);
        if self.machine.attempt.is_none() && self.bluetooth() != Usable::No {
            let mut wanted = Vec::new();
            for (device, since) in &self.slow {
                if self.inner.peer_state(device) == ConnState::Offline {
                    continue;
                }
                let Some(peer) = self.peer(device) else {
                    continue;
                };
                if role_with(self.machine.host, self.machine.join, peer.platform).is_none() {
                    continue;
                }
                let at = self.pause_until(device).max(Some(*since + settle));
                match at.filter(|t| *t > now) {
                    Some(t) => wake = Some(wake.map_or(t, |w| w.min(t))),
                    None => wanted.push(peer),
                }
            }
            if !wanted.is_empty() {
                self.apply(Input::Wanted(&wanted));
            }
        }
        if self.machine.attempt.is_some() {
            wake = Some(now + TICK);
        }
        wake
    }

    fn apply(&mut self, input: Input<'_>) {
        let bluetooth = self.bluetooth();
        let inner = self.inner.clone();
        let seen = Seen {
            now: Instant::now(),
            idle: self.link.as_ref().and_then(|l| l.state.usage.idle()),
            bluetooth,
            near: &|device| inner.ble.has_link(device),
        };
        for action in self.machine.step(input, seen) {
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
                lock(&inner.wifi_link.pauses).remove(&peer);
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
            Action::Pause(peer, outcome) => {
                let tuning = &inner.cfg.tuning;
                let (first, max) = (tuning.wifi_link_retry_after, tuning.wifi_link_retry_max);
                let mut pauses = lock(&inner.wifi_link.pauses);
                let pause = pauses.entry(peer).or_default();
                *pause = pause.after(outcome, Instant::now(), first, max);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message;

    const ADDR: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 1);
    const THEIRS: Ipv6Addr = Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 2);
    const PHONE: DeviceId = DeviceId::from_bytes([1; 32]);
    const PC: DeviceId = DeviceId::from_bytes([2; 32]);
    const STOP: Action = Action::Command(WifiLinkCommand::Stop);

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn setup() -> Duration {
        Tuning::default().wifi_link_setup_timeout
    }

    fn near_wait() -> Duration {
        Tuning::default().wifi_link_near_wait
    }

    fn member(device: DeviceId, platform: Platform) -> Peer {
        Peer {
            device,
            platform,
            pausing: false,
        }
    }

    fn phone() -> Peer {
        member(PHONE, Platform::Android)
    }

    fn computer() -> Peer {
        member(PC, Platform::Windows)
    }

    fn pausing(peer: Peer) -> Peer {
        Peer {
            pausing: true,
            ..peer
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

    fn nothing(d: DeviceId) -> Action {
        Action::Pause(d, Outcome::Nothing)
    }

    fn failed(d: DeviceId) -> Action {
        Action::Pause(d, Outcome::Failed)
    }

    fn starts(out: &[Action]) -> bool {
        matches!(out, [Action::Command(WifiLinkCommand::Host { .. })])
    }

    struct Sim {
        m: Machine,
        now: Instant,
        bluetooth: Usable,
        near: bool,
        idle: Option<Duration>,
    }

    impl Sim {
        /// Bluetooth is on and everyone is near.
        fn new(host: bool, join: bool) -> Self {
            let mut sim = Self {
                m: Machine::new("DIRECT-FB-test".into(), &Tuning::default()),
                now: Instant::now(),
                bluetooth: Usable::Yes,
                near: true,
                idle: None,
            };
            sim.able(host, join);
            sim
        }

        fn host() -> Self {
            Self::new(true, false)
        }

        fn joiner() -> Self {
            Self::new(false, true)
        }

        fn step(&mut self, input: Input<'_>) -> Vec<Action> {
            let near = self.near;
            let seen = Seen {
                now: self.now,
                idle: self.idle,
                bluetooth: self.bluetooth,
                near: &|_| near,
            };
            self.m.step(input, seen)
        }

        fn after(&mut self, time: Duration) -> Vec<Action> {
            self.now += time;
            self.step(Input::Tick)
        }

        fn event(&mut self, event: WifiLinkEvent) -> Vec<Action> {
            self.step(Input::Event(event))
        }

        fn able(&mut self, host: bool, join: bool) -> Vec<Action> {
            self.event(WifiLinkEvent::Able { host, join })
        }

        fn wanted(&mut self, peer: Peer) -> Vec<Action> {
            self.step(Input::Wanted(&[peer]))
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

        fn down(&mut self) -> Vec<Action> {
            self.event(WifiLinkEvent::Down)
        }

        fn bound(&mut self) -> Vec<Action> {
            let id = self.m.last_id;
            self.step(Input::Bound(id, Some((ADDR, 5000))))
        }

        fn connected(&mut self) -> Vec<Action> {
            let id = self.m.last_id;
            self.step(Input::Connected(id))
        }

        fn free(&self) -> bool {
            self.m.attempt.is_none()
        }

        /// A joiner that has asked `computer()`.
        fn asked() -> Self {
            let mut s = Self::joiner();
            assert_eq!(s.wanted(computer()), vec![Action::Send(PC, want())]);
            s
        }

        /// A joiner that is joining `computer()`'s network.
        fn joining() -> Self {
            let mut s = Self::asked();
            s.frame(computer(), offer());
            s
        }

        /// A joiner with a ready link to `computer()`.
        fn joined() -> Self {
            let mut s = Self::joining();
            s.up();
            s.bound();
            assert_eq!(s.connected(), vec![Action::Ready]);
            s
        }

        /// A host that is starting its network for `phone()`.
        fn hosting() -> Self {
            let mut s = Self::host();
            assert!(starts(&s.frame(phone(), want())));
            s
        }

        /// A host that has made `phone()` an offer.
        fn offered() -> Self {
            let mut s = Self::hosting();
            s.up();
            s.bound();
            s
        }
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
        let mut s = Sim::joiner();
        // Nobody it can link with, or too soon.
        let out = s.step(Input::Wanted(&[phone(), pausing(computer())]));
        assert_eq!(out, vec![]);
        let out = s.step(Input::Wanted(&[phone(), computer()]));
        assert_eq!(out, vec![Action::Send(PC, want())]);
        // One at a time.
        assert_eq!(s.wanted(computer()), vec![]);
        assert_eq!(
            s.frame(computer(), offer()),
            vec![Action::Command(WifiLinkCommand::Join {
                ssid: "DIRECT-FB-abcdefgh".into(),
                passphrase: "a".repeat(20),
            })]
        );
        let bind = Action::Bind {
            id: 1,
            peer: PC,
            role: Role::Join,
            addr: ADDR,
            scope: 7,
        };
        assert_eq!(s.up(), vec![bind]);
        let mine = proto::WifiLinkReady {
            addr: ADDR.octets().to_vec(),
            port: 5000,
        };
        // It announces itself and waits: dialing is the host's part.
        assert_eq!(s.bound(), vec![Action::Send(PC, Kind::Ready(mine))]);
        assert_eq!(s.step(Input::Connected(9)), vec![]);
        assert_eq!(s.connected(), vec![Action::Ready]);
        assert_eq!(s.connected(), vec![]);
    }

    #[test]
    fn the_host_starts_a_network_only_after_the_joiners_want() {
        let mut s = Sim::host();
        assert_eq!(s.wanted(phone()), vec![Action::Send(PHONE, want())]);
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
        let [Action::Send(PHONE, Kind::Offer(o))] = &out[..] else {
            panic!("{out:?}");
        };
        assert_eq!(o.passphrase, passphrase);
        assert_eq!(s.frame(phone(), ready()), vec![Action::Dial(THEIRS, 4000)]);
        assert_eq!(s.connected(), vec![Action::Ready]);

        // Unasked, the joiner's word is enough, even during a pause; the
        // passphrase is a new one.
        let out = Sim::host().frame(pausing(phone()), want());
        let [Action::Command(WifiLinkCommand::Host { passphrase: p, .. })] = &out[..] else {
            panic!("{out:?}");
        };
        assert_ne!(*p, passphrase);
    }

    #[test]
    fn the_host_waits_until_the_joiner_is_near() {
        let mut s = Sim::host();
        s.near = false;
        assert_eq!(s.m.looking(), None);
        assert_eq!(s.frame(phone(), want()), vec![]);
        assert_eq!(s.m.looking(), Some((PHONE, s.now + near_wait())));
        assert_eq!(s.after(near_wait() - secs(1)), vec![]);
        // It shows up in time.
        s.near = true;
        assert!(starts(&s.after(Duration::ZERO)));
        // From here on it may go out of sight.
        s.near = false;
        assert_eq!(s.after(secs(10)), vec![]);
        assert_eq!(s.up().len(), 1);

        // It does not: nothing was started, and nothing counts as a failure.
        let mut s = Sim::host();
        s.near = false;
        s.frame(phone(), want());
        assert_eq!(
            s.after(near_wait()),
            vec![Action::Send(PHONE, end()), Action::Close, nothing(PHONE)]
        );
        assert_eq!(s.m.looking(), None);
    }

    #[test]
    fn the_joiner_joins_only_what_is_near() {
        let gone = vec![Action::Send(PC, end()), Action::Close, nothing(PC)];
        // Never seen.
        let mut s = Sim::joiner();
        s.near = false;
        assert_eq!(s.wanted(computer()), vec![Action::Send(PC, want())]);
        assert_eq!(s.m.looking(), Some((PC, s.now + near_wait())));
        assert_eq!(s.frame(computer(), offer()), gone);
        // Seen, and gone when the offer comes.
        let mut s = Sim::asked();
        s.near = false;
        assert_eq!(s.after(near_wait()), vec![]);
        assert_eq!(s.frame(computer(), offer()), gone);
        // Not found in time.
        let mut s = Sim::joiner();
        s.near = false;
        s.wanted(computer());
        assert_eq!(s.after(near_wait()), gone);
        // A ready link does not need it any more.
        let mut s = Sim::joined();
        assert_eq!(s.m.looking(), None);
        s.near = false;
        assert_eq!(s.after(secs(600)), vec![]);
    }

    #[test]
    fn without_bluetooth_no_want_is_sent_or_answered() {
        for (mut s, other) in [(Sim::host(), phone()), (Sim::joiner(), computer())] {
            s.bluetooth = Usable::No;
            assert_eq!(s.wanted(other), vec![]);
            assert_eq!(s.frame(other, want()), vec![]);
            assert!(s.free());
        }
        // Not known yet: Bluetooth is asked first.
        let mut s = Sim::joiner();
        s.bluetooth = Usable::Unknown;
        assert_eq!(s.wanted(computer()), vec![]);
        assert!(s.m.looking().is_some());
        s.bluetooth = Usable::Yes;
        assert_eq!(s.after(secs(1)), vec![Action::Send(PC, want())]);
        // It turns out to be off: nobody ever hears of the attempt.
        let mut s = Sim::joiner();
        s.bluetooth = Usable::Unknown;
        s.wanted(computer());
        s.bluetooth = Usable::No;
        assert_eq!(s.after(secs(1)), vec![Action::Close, nothing(PC)]);
    }

    #[test]
    fn a_joiner_answers_a_want_when_it_can() {
        let answer = vec![Action::Send(PC, want())];
        let mut s = Sim::joiner();
        assert_eq!(s.frame(computer(), want()), answer);
        // Again while waiting for the offer: the host may not have been
        // able to act on the first one.
        assert_eq!(s.frame(computer(), want()), answer);
        assert_eq!(Sim::joiner().frame(pausing(computer()), want()), vec![]);

        // Not able now, but within the time the host waits.
        let mut s = Sim::new(false, false);
        assert_eq!(s.frame(computer(), want()), vec![]);
        assert_eq!(s.after(secs(30)), vec![]);
        assert_eq!(s.able(false, true), answer);
        // The time for all of it still runs from the host's `Want`.
        assert!(s.after(setup() - secs(30)).contains(&nothing(PC)));

        // Too late, or taken back.
        let mut s = Sim::new(false, false);
        s.frame(computer(), want());
        s.after(setup());
        assert_eq!(s.able(false, true), vec![]);
        let mut s = Sim::new(false, false);
        s.frame(computer(), want());
        s.frame(computer(), end());
        assert_eq!(s.able(false, true), vec![]);
    }

    #[test]
    fn a_busy_host_says_so() {
        let other = member(DeviceId::from_bytes([3; 32]), Platform::Android);
        let busy = vec![Action::Send(other.device, end())];
        for mut s in [Sim::hosting(), Sim::offered()] {
            assert_eq!(s.frame(other, want()), busy);
            assert!(s.m.attempt.as_ref().is_some_and(|a| a.peer == PHONE));
        }
        // What the other joiner makes of it: no failure.
        let out = Sim::asked().frame(computer(), end());
        assert_eq!(out, vec![Action::Close, nothing(PC)]);
    }

    #[test]
    fn an_unexpected_offer_is_answered_with_end_and_the_rest_ignored() {
        let mut s = Sim::joiner();
        let refused = vec![Action::Send(PC, end())];
        assert_eq!(s.frame(computer(), offer()), refused);
        for kind in [ready(), end()] {
            assert_eq!(s.frame(computer(), kind), vec![]);
        }
        // While asking somebody else.
        let mut s = Sim::asked();
        let other = member(DeviceId::from_bytes([4; 32]), Platform::Windows);
        let refused = vec![Action::Send(other.device, end())];
        assert_eq!(s.frame(other, offer()), refused);
        // Events about an earlier network.
        assert_eq!(s.down(), vec![]);
        assert_eq!(s.up(), vec![STOP]);
        assert!(!s.free());
    }

    #[test]
    fn late_events_of_an_abandoned_network_change_nothing() {
        let mut s = Sim::hosting();
        assert!(s.after(setup()).contains(&STOP));
        // It came up after all, or went down: nobody is held back for it.
        assert_eq!(s.up(), vec![STOP]);
        assert_eq!(s.down(), vec![]);
        assert!(s.free());
        // The next one does not wait for the abandoned one.
        assert!(starts(&s.frame(phone(), want())));
        // Gone between coming up and the endpoint being there.
        let mut s = Sim::hosting();
        s.up();
        assert!(s.down().contains(&failed(PHONE)));
        assert_eq!(s.bound(), vec![]);
        assert!(s.free());
    }

    #[test]
    fn a_link_outlives_the_ability_to_join() {
        let mut s = Sim::joined();
        for join in [false, false, true] {
            assert_eq!(s.able(false, join), vec![]);
        }
        assert!(!s.free());
        // Before the first `Able` a device can do nothing.
        let mut s = Sim::new(false, false);
        assert_eq!(s.step(Input::Wanted(&[phone(), computer()])), vec![]);
    }

    #[test]
    fn unusable_offers_are_declined() {
        for (ssid, passphrase) in [
            ("", "long enough"),
            ("123456789012345678901234567890123", "long enough"),
            ("name", "short"),
        ] {
            let offer = proto::WifiLinkOffer {
                ssid: ssid.into(),
                passphrase: passphrase.into(),
            };
            assert_eq!(
                Sim::asked().frame(computer(), Kind::Offer(offer)),
                vec![Action::Send(PC, end()), Action::Close, nothing(PC)]
            );
        }
        // Nowhere to dial.
        let addr = THEIRS.octets().to_vec();
        for (addr, port) in [
            (addr.clone(), 0),
            (addr, 70_000),
            (vec![1; 4], 4000),
            (vec![0; 16], 4000),
        ] {
            let ready = Kind::Ready(proto::WifiLinkReady { addr, port });
            assert!(Sim::offered()
                .frame(phone(), ready)
                .contains(&failed(PHONE)));
        }
    }

    /// Before a network: nothing came of it. From then until the link is
    /// ready: a failure. Afterwards: no pause at all.
    #[test]
    fn how_an_attempt_ends_decides_the_pause() {
        let told = |d| Action::Send(d, end());
        // No answer, or the other side gave up before any offer.
        assert_eq!(
            Sim::asked().after(setup()),
            vec![told(PC), Action::Close, nothing(PC)]
        );
        // This side can no longer.
        let mut s = Sim::asked();
        s.able(false, false);
        assert!(s.frame(computer(), offer()).contains(&nothing(PC)));
        let mut s = Sim::host();
        s.near = false;
        s.frame(phone(), want());
        s.able(false, false);
        s.near = true;
        assert!(s.after(secs(1)).contains(&nothing(PHONE)));

        // The user said no, or the network did not come up.
        assert_eq!(
            Sim::joining().down(),
            vec![told(PC), Action::Close, failed(PC)]
        );
        assert_eq!(
            Sim::hosting().down(),
            vec![told(PHONE), Action::Close, failed(PHONE)]
        );
        // The host's side of a no.
        assert_eq!(
            Sim::offered().frame(phone(), end()),
            vec![Action::Close, STOP, failed(PHONE)]
        );
        // Nobody came in time, whichever side waited.
        let late = |d| vec![told(d), Action::Close, STOP, failed(d)];
        assert_eq!(Sim::offered().after(setup()), late(PHONE));
        let mut s = Sim::offered();
        s.frame(phone(), ready());
        assert_eq!(s.after(setup()), late(PHONE));
        let mut s = Sim::joining();
        s.up();
        s.bound();
        assert_eq!(s.after(setup()), late(PC));

        // A link that was ready.
        let ended = vec![told(PC), Action::Close, STOP];
        let mut s = Sim::joined();
        assert_eq!(s.step(Input::Over(9)), vec![]);
        assert_eq!(s.step(Input::Over(1)), ended);
        assert_eq!(Sim::joined().down(), vec![told(PC), Action::Close]);
        assert_eq!(
            Sim::joined().frame(computer(), end()),
            vec![Action::Close, STOP]
        );
        assert_eq!(Sim::joined().step(Input::Detach), ended);
        let mut s = Sim::joined();
        s.idle = Some(secs(59));
        assert_eq!(s.after(secs(600)), vec![]);
        s.idle = Some(secs(60));
        assert_eq!(s.after(secs(1)), ended);
        // The member is out: it is told nothing, and starts afresh if it
        // comes back.
        assert_eq!(
            Sim::joined().step(Input::Removed),
            vec![Action::Close, STOP]
        );
        assert_eq!(
            Sim::joining().step(Input::Removed),
            vec![Action::Close, STOP]
        );
    }

    #[test]
    fn only_failures_in_a_row_make_pauses_longer() {
        let (first, max) = (secs(600), secs(86_400));
        let t0 = Instant::now();
        let after = |p: Pause, o, now| p.after(o, now, first, max);
        let wait = |p: Pause, now| p.until.unwrap().duration_since(now).as_secs() / 60;
        // The same every time when nothing came of it.
        let mut p = Pause::default();
        let mut now = t0;
        for _ in 0..5 {
            p = after(p, Outcome::Nothing, now);
            assert_eq!(wait(p, now), 10);
            now = p.until.unwrap();
        }
        let mut waits = Vec::new();
        for _ in 0..5 {
            p = after(p, Outcome::Failed, now);
            waits.push(wait(p, now));
            // Those in between count neither way.
            now = p.until.unwrap();
            p = after(p, Outcome::Nothing, now);
            assert_eq!(wait(p, now), 10);
        }
        assert_eq!(waits, [10, 20, 40, 80, 160]);
        // During a pause (a host serves its joiner then): never shorter.
        p = after(p, Outcome::Failed, now);
        assert_eq!(wait(after(p, Outcome::Nothing, now), now), 320);
        // Capped, and forgotten a day after the last failure.
        for _ in 0..40 {
            p = after(p, Outcome::Failed, now);
        }
        assert_eq!(wait(p, now), 1440);
        now += max;
        assert_eq!(wait(after(p, Outcome::Failed, now), now), 10);
    }

    #[test]
    fn names_are_stable_and_passphrases_are_not() {
        let name = network_name(&PHONE);
        assert_eq!(name, network_name(&PHONE));
        assert_ne!(name, network_name(&PC));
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
