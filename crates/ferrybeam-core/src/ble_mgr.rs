//! The Bluetooth side of the core (`docs/ble-design.md` section 4): the
//! links the platform reports, who is on each of them, flow control, when
//! Bluetooth runs at all, and the iroh custom transport and path selector
//! that make a recognized link one more network path to a device.
//!
//! Lives on the node ([`Inner::ble`]), not on the endpoint: changing the
//! relay policy rebuilds the endpoint but keeps the links.

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    io,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
    task::{Context, Poll},
    time::{Duration, Instant},
};

use iroh::{
    endpoint::{
        transports::{
            Addr, CustomEndpoint, CustomSender, CustomTransport, FourTuple, PathSelection,
            PathSelectionContext, PathSelector, RecvInfo, Transmit,
        },
        Connection,
    },
    SecretKey, TransportAddr,
};
use iroh_base::CustomAddr;
use tokio::sync::{mpsc, watch};
use tracing::{debug, info};
use zeroize::Zeroizing;

use crate::{
    ble::{BleCommand, BleDriver, BleEvent, BLE_MAX_CHUNK, BLE_MIN_CHUNK},
    ble_link::{self, Handshake, Reassembler, Recognized, Recognizer},
    hlc,
    node::{lock, Inner},
    types::DeviceId,
};

/// Transport id of Bluetooth addresses in iroh (`"FBLE"`). A Bluetooth
/// address is this id plus the 32-byte device id, so it never changes and
/// a QUIC connection survives a link being replaced.
pub(crate) const BLE_TRANSPORT_ID: u64 = 0x4642_4c45;

/// Chunks a link may have handed to the platform without a `Sent` (3.4).
const WINDOW: u32 = 8;
/// Packets a link queues; more are dropped (QUIC slows down).
const MAX_QUEUED_PACKETS: usize = 48;
/// A link whose device is not recognized by then is closed with a ban.
const RECOGNIZE_TIMEOUT: Duration = Duration::from_secs(10);
/// A device whose session has used another path for this long loses its
/// Bluetooth links.
const UNUSED_LINK_AFTER: Duration = Duration::from_secs(120);
/// Packets received and not yet taken by the endpoint; more are dropped.
const RX_QUEUE: usize = 256;
/// How often link liveness is checked; every fourth time also the
/// candidates and the on/off decision.
const TICK: Duration = Duration::from_millis(250);
/// A link that was sent on and has not received anything for this long is
/// suspect: no longer chosen when another link to the device is fine, and
/// probed.
const SUSPECT_AFTER: Duration = Duration::from_secs(1);
/// ... and for this long: dead, closed (without a ban).
const DEAD_AFTER: Duration = Duration::from_secs(3);
/// With several links to a device, each one that received nothing for this
/// long is probed (and a suspect one at most this often).
const PING_EVERY: Duration = Duration::from_secs(1);

/// The Bluetooth address of a device.
pub(crate) fn ble_addr(device: &DeviceId) -> CustomAddr {
    CustomAddr::from_parts(BLE_TRANSPORT_ID, device.as_bytes())
}

fn device_of(addr: &CustomAddr) -> Option<DeviceId> {
    (addr.id() == BLE_TRANSPORT_ID)
        .then(|| DeviceId::from_slice(addr.data()).ok())
        .flatten()
}

/// Whether a path goes over Bluetooth.
pub(crate) fn is_ble(addr: &TransportAddr) -> bool {
    matches!(addr, TransportAddr::Custom(a) if a.id() == BLE_TRANSPORT_ID)
}

/// Whether the connection sends on a Bluetooth path right now (`None`
/// before a path is selected).
fn on_ble(conn: &Connection) -> Option<bool> {
    let paths = conn.paths();
    let path = paths.iter().find(|p| p.is_selected())?;
    Some(is_ble(path.remote_addr()))
}

/// One message waiting to go out on a link, already cut into chunks.
#[derive(Debug)]
struct Out {
    msg: OutMsg,
    /// The message cut into chunks; filled when its first chunk goes out
    /// (a sealed message gets its counter then, so counters follow the
    /// order in which messages leave).
    chunks: VecDeque<Vec<u8>>,
    /// Some chunks of it went out already: nothing may be put before it.
    started: bool,
}

#[derive(Debug)]
enum OutMsg {
    Hello(Vec<u8>),
    Sealed(u8, Vec<u8>),
}

impl Out {
    fn packet(&self) -> bool {
        matches!(self.msg, OutMsg::Sealed(ble_link::I_PACKET, _))
    }
}

#[derive(Debug)]
struct Link {
    max_chunk: usize,
    created: Instant,
    hs: Handshake,
    asm: Reassembler,
    out: VecDeque<Out>,
    queued_packets: usize,
    in_flight: u32,
    /// When the link was recognized.
    recognized_at: Option<Instant>,
    /// When a chunk last arrived on it.
    last_rx: Instant,
    /// Since when it has been sent on without receiving anything.
    waiting_since: Option<Instant>,
    /// When it was last probed.
    last_ping: Option<Instant>,
}

impl Link {
    fn device(&self) -> Option<DeviceId> {
        self.hs.device.map(|(d, _)| d)
    }

    /// Queues a control message: after other control messages and after a
    /// message that is half sent, before every packet not started yet.
    fn push_control(&mut self, msg: OutMsg) {
        let at = self
            .out
            .iter()
            .position(|o| o.packet() && !o.started)
            .unwrap_or(self.out.len());
        self.out.insert(
            at,
            Out {
                msg,
                chunks: VecDeque::new(),
                started: false,
            },
        );
    }

    fn push_sealed(&mut self, inner: u8, content: &[u8]) {
        self.push_control(OutMsg::Sealed(inner, content.to_vec()));
    }

    fn push_packet(&mut self, data: &[u8]) -> bool {
        if self.queued_packets >= MAX_QUEUED_PACKETS
            || data.len() + ble_link::SEAL_OVERHEAD > u16::MAX as usize
        {
            return false;
        }
        self.queued_packets += 1;
        self.out.push_back(Out {
            msg: OutMsg::Sealed(ble_link::I_PACKET, data.to_vec()),
            chunks: VecDeque::new(),
            started: false,
        });
        true
    }

    /// Hands chunks to the platform while the window allows.
    fn pump(&mut self, link: u32, cmds: &mut Vec<BleCommand>) {
        while self.in_flight < WINDOW {
            let Some(front) = self.out.front_mut() else {
                return;
            };
            if !front.started {
                let body = match &front.msg {
                    OutMsg::Hello(body) => Some((ble_link::T_HELLO, body.clone())),
                    OutMsg::Sealed(inner, content) => self
                        .hs
                        .seal(*inner, content)
                        .map(|b| (ble_link::T_SEALED, b)),
                };
                match body {
                    Some((kind, body)) => {
                        front.chunks = ble_link::split(kind, &body, self.max_chunk).into();
                        front.started = true;
                    }
                    None => {
                        // Not sealable (no keys yet): never queued in
                        // practice; dropped.
                        if self.out.pop_front().is_some_and(|o| o.packet()) {
                            self.queued_packets -= 1;
                        }
                        continue;
                    }
                }
            }
            let Some(chunk) = front.chunks.pop_front() else {
                if self.out.pop_front().is_some_and(|o| o.packet()) {
                    self.queued_packets -= 1;
                }
                continue;
            };
            if front.chunks.is_empty() && self.out.pop_front().is_some_and(|o| o.packet()) {
                self.queued_packets -= 1;
            }
            self.in_flight += 1;
            self.waiting_since.get_or_insert_with(Instant::now);
            cmds.push(BleCommand::Send { link, data: chunk });
        }
    }
}

#[derive(Debug)]
struct Driver {
    /// Commands go through a task so the platform is never called with a
    /// lock held (and may call back into the node right away).
    tx: mpsc::UnboundedSender<BleCommand>,
}

#[derive(Debug, Default)]
struct State {
    driver: Option<Driver>,
    /// What the platform was told last (`None`: nothing yet).
    started: Option<bool>,
    links: BTreeMap<u32, Link>,
    /// Where received packets go (the endpoint bound last).
    rx: Option<mpsc::Sender<(DeviceId, Vec<u8>)>>,
    /// Devices whose links are recognized by key (members, the host of a
    /// join under way), each with the static key this device shares with
    /// it (computed once while it stays a candidate).
    candidates: Vec<(DeviceId, Zeroizing<[u8; 32]>)>,
    /// The join that is dialing right now (`pair::join`): host, ticket key.
    join: Option<(DeviceId, Zeroizing<[u8; 32]>)>,
    /// Keys of this device's pairing tickets that have not expired.
    tickets: Vec<Zeroizing<[u8; 32]>>,
    /// What this device's `AUTH` was last made of; when it changes, every
    /// keyed link gets a new one.
    auth_inputs: [u8; 32],
    /// Since when a device's session has used a path other than Bluetooth.
    off_ble_since: HashMap<DeviceId, Instant>,
    /// The link packets to a device go on while it stays fine.
    preferred: HashMap<DeviceId, u32>,
}

/// Bluetooth state of a node.
#[derive(Debug)]
pub(crate) struct Ble {
    state: Mutex<State>,
    /// Bumped whenever a link gets recognized.
    recognized: watch::Sender<u64>,
}

impl Default for Ble {
    fn default() -> Self {
        Self {
            state: Mutex::default(),
            recognized: watch::channel(0).0,
        }
    }
}

impl Ble {
    /// A driver is attached.
    pub fn active(&self) -> bool {
        lock(&self.state).driver.is_some()
    }

    /// Whether a recognized link to `device` exists.
    pub fn has_link(&self, device: &DeviceId) -> bool {
        lock(&self.state)
            .links
            .values()
            .any(|l| l.device() == Some(*device))
    }

    /// Queues a packet for `device` on its chosen link (see [`choose`]),
    /// or drops it when it has none.
    fn send_packet(&self, device: &DeviceId, data: &[u8]) {
        let mut st = lock(&self.state);
        let now = Instant::now();
        let options: Vec<LinkView> = st
            .links
            .iter()
            .filter(|(_, l)| l.device() == Some(*device))
            .map(|(id, l)| LinkView {
                id: *id,
                health: health(l.waiting_since, now),
                max_chunk: l.max_chunk,
                last_rx: l.last_rx,
            })
            .collect();
        let Some(id) = choose(&options, st.preferred.get(device).copied()) else {
            return;
        };
        if st.preferred.insert(*device, id) != Some(id) && options.len() > 1 {
            debug!(peer = %device.short(), link = id, "bluetooth: sending on another link");
        }
        let mut cmds = Vec::new();
        if let Some(link) = st.links.get_mut(&id) {
            if link.push_packet(data) {
                link.pump(id, &mut cmds);
            }
        }
        st.send(cmds);
    }
}

impl State {
    fn send(&self, cmds: Vec<BleCommand>) {
        if let Some(driver) = &self.driver {
            for cmd in cmds {
                let _ = driver.tx.send(cmd);
            }
        }
    }

    fn drop_link(&mut self, link: u32, ban: bool, cmds: &mut Vec<BleCommand>) {
        if self.links.remove(&link).is_some() {
            cmds.push(BleCommand::Disconnect { link, ban });
        }
    }

    /// The `AUTH` content for a link.
    fn auth_content(
        candidates: &[(DeviceId, Zeroizing<[u8; 32]>)],
        tickets: &[Zeroizing<[u8; 32]>],
        join: &Option<(DeviceId, Zeroizing<[u8; 32]>)>,
        hs: &Handshake,
    ) -> Option<Vec<u8>> {
        let statics: Vec<&[u8; 32]> = candidates.iter().map(|(_, k)| &**k).collect();
        let tickets: Vec<&[u8; 32]> = tickets
            .iter()
            .map(|k| &**k)
            .chain(join.as_ref().map(|(_, k)| &**k))
            .collect();
        hs.auth_content(&statics, &tickets)
    }

    /// Tries to recognize the device on one link.
    fn recognize(&mut self, id: u32, secret: &SecretKey) -> Option<DeviceId> {
        let State {
            links,
            candidates,
            join,
            tickets,
            ..
        } = self;
        let link = links.get_mut(&id)?;
        if link.hs.device.is_some() || !link.hs.has_auth() {
            return None;
        }
        let r = Recognizer {
            me: DeviceId::from(secret.public()),
            secret,
            candidates,
            join: join.as_ref().map(|(h, k)| (*h, &**k)),
            tickets,
        };
        link.hs.recognize(&r).map(|(d, _)| d)
    }

    /// Checks unrecognized links against the current candidates. Returns
    /// the devices recognized.
    fn recognize_all(&mut self, secret: &SecretKey) -> Vec<(u32, DeviceId)> {
        let ids: Vec<u32> = self.links.keys().copied().collect();
        ids.into_iter()
            .filter_map(|id| Some((id, self.recognize(id, secret)?)))
            .collect()
    }

    /// Bookkeeping for links that were just recognized: the joiner
    /// introduces itself to the host.
    fn after_recognized(
        &mut self,
        found: &[(u32, DeviceId)],
        me: &DeviceId,
        cmds: &mut Vec<BleCommand>,
    ) {
        let now = Instant::now();
        let join_host = self.join.as_ref().map(|(h, _)| *h);
        for (id, device) in found {
            let Some(link) = self.links.get_mut(id) else {
                continue;
            };
            link.recognized_at = Some(now);
            let how = link.hs.device.map(|(_, how)| how);
            info!(peer = %device.short(), link = id, how = ?how, "bluetooth link recognized");
            if join_host == Some(*device) && !link.hs.intro_sent {
                link.hs.intro_sent = true;
                link.push_sealed(ble_link::I_INTRO, me.as_bytes());
            }
            link.pump(*id, cmds);
        }
    }

    /// Sends a fresh `AUTH` on every keyed link (what it is made of
    /// changed).
    fn resend_auth(&mut self, cmds: &mut Vec<BleCommand>) {
        let State {
            links,
            candidates,
            join,
            tickets,
            ..
        } = self;
        for (id, link) in links.iter_mut() {
            if !link.hs.keyed() {
                continue;
            }
            if let Some(auth) = State::auth_content(candidates, tickets, join, &link.hs) {
                link.push_sealed(ble_link::I_AUTH, &auth);
                link.pump(*id, cmds);
            }
        }
    }
}

/// How a link is doing, judged by whether it receives while it is sent on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Health {
    Fine,
    Suspect,
    Dead,
}

fn health(waiting_since: Option<Instant>, now: Instant) -> Health {
    match waiting_since.map(|t| now.saturating_duration_since(t)) {
        Some(w) if w >= DEAD_AFTER => Health::Dead,
        Some(w) if w >= SUSPECT_AFTER => Health::Suspect,
        _ => Health::Fine,
    }
}

/// What [`choose`] knows about a link.
#[derive(Clone, Copy, Debug)]
struct LinkView {
    id: u32,
    health: Health,
    max_chunk: usize,
    last_rx: Instant,
}

/// The link to send on: the preferred one as long as it is fine (no
/// switching back and forth while several are fine), otherwise the
/// healthiest, then the one taking larger chunks, then the one that
/// received most recently.
fn choose(links: &[LinkView], preferred: Option<u32>) -> Option<u32> {
    if let Some(p) = links
        .iter()
        .find(|l| Some(l.id) == preferred && l.health == Health::Fine)
    {
        return Some(p.id);
    }
    links
        .iter()
        .min_by(|a, b| {
            a.health
                .cmp(&b.health)
                .then(b.max_chunk.cmp(&a.max_chunk))
                .then(b.last_rx.cmp(&a.last_rx))
        })
        .map(|l| l.id)
}

/// Probes links that may be dead and closes those that are. A link is
/// probed (`PING`, answered with `PONG`) when it has been sent on without
/// receiving for a while, and, when a device has several links, whenever
/// it has not received for a while; one that stays silent while sent on
/// is closed, so traffic moves to the others within a few seconds.
fn check_liveness(inner: &Inner) {
    let mut cmds = Vec::new();
    let mut st = lock(&inner.ble.state);
    let now = Instant::now();
    let mut per_device: HashMap<DeviceId, usize> = HashMap::new();
    for l in st.links.values() {
        if let Some(d) = l.device() {
            *per_device.entry(d).or_default() += 1;
        }
    }
    let ids: Vec<u32> = st.links.keys().copied().collect();
    for id in ids {
        let Some(l) = st.links.get_mut(&id) else {
            continue;
        };
        let Some(device) = l.device() else {
            continue;
        };
        match health(l.waiting_since, now) {
            Health::Dead => {
                info!(peer = %device.short(), link = id, "bluetooth link went silent; closing it");
                st.drop_link(id, false, &mut cmds);
                continue;
            }
            h => {
                let several = per_device.get(&device).copied().unwrap_or(0) > 1;
                let quiet = now.saturating_duration_since(l.last_rx) >= PING_EVERY;
                let due = l
                    .last_ping
                    .is_none_or(|t| now.saturating_duration_since(t) >= PING_EVERY);
                if due && (h == Health::Suspect || (several && quiet)) {
                    l.last_ping = Some(now);
                    l.push_sealed(ble_link::I_PING, &[]);
                    l.pump(id, &mut cmds);
                }
            }
        }
    }
    let State {
        preferred, links, ..
    } = &mut *st;
    preferred.retain(|_, id| links.contains_key(id));
    st.send(cmds);
}

/// The devices a link may belong to: the other active members and the host
/// of a join under way.
fn candidate_ids(inner: &Inner, join_host: Option<DeviceId>) -> Vec<DeviceId> {
    let mut devices: Vec<DeviceId> = inner
        .store
        .active_members()
        .map(|m| m.into_iter().map(|m| m.device).collect())
        .unwrap_or_default();
    devices.extend(inner.store.joining().ok().flatten());
    devices.extend(join_host);
    devices.sort();
    devices.dedup();
    devices.retain(|d| *d != inner.me);
    devices
}

/// Keys of this device's live pairing tickets.
fn ticket_keys(inner: &Inner) -> Vec<Zeroizing<[u8; 32]>> {
    lock(&inner.pairing)
        .live_secrets(hlc::wall_ms())
        .iter()
        .map(|s| ble_link::ticket_key(s))
        .collect()
}

/// Whether this device has a pairing ticket out.
fn ticket_out(inner: &Inner) -> bool {
    lock(&inner.pairing).has_live_ticket(hlc::wall_ms())
}

/// After recognitions: wake the dial loops of those devices and whoever
/// waits for a link.
fn announce(inner: &Inner, found: &[(u32, DeviceId)]) {
    if found.is_empty() {
        return;
    }
    for (_, device) in found {
        crate::net::kick(inner, device);
    }
    inner.ble.recognized.send_modify(|n| *n += 1);
}

/// `Node::ble_attach`.
pub(crate) fn attach(inner: &Inner, driver: Arc<dyn BleDriver>) {
    if !inner.cfg.enable_ble {
        debug!("bluetooth driver attached but bluetooth is not enabled");
        return;
    }
    let (tx, mut rx) = mpsc::unbounded_channel::<BleCommand>();
    inner.rt.spawn(async move {
        while let Some(cmd) = rx.recv().await {
            driver.command(cmd);
        }
    });
    {
        let mut st = lock(&inner.ble.state);
        st.links.clear();
        st.started = None;
        st.driver = Some(Driver { tx });
    }
    info!("bluetooth driver attached");
    refresh(inner);
    evaluate(inner);
}

/// `Node::ble_detach`.
pub(crate) fn detach(inner: &Inner) {
    let mut st = lock(&inner.ble.state);
    if st.started == Some(true) {
        st.send(vec![BleCommand::Stop]);
    }
    st.driver = None;
    st.links.clear();
    st.started = None;
    info!("bluetooth driver detached");
}

/// `Node::ble_event`.
pub(crate) fn event(inner: &Inner, event: BleEvent) {
    let mut cmds = Vec::new();
    let mut found = Vec::new();
    let mut st = lock(&inner.ble.state);
    if st.driver.is_none() {
        return;
    }
    match event {
        BleEvent::Adapter { on } => {
            if !on {
                if !st.links.is_empty() {
                    info!(links = st.links.len(), "bluetooth off; every link is gone");
                }
                st.links.clear();
            }
        }
        BleEvent::LinkUp {
            link,
            central,
            max_chunk,
        } => {
            if max_chunk < BLE_MIN_CHUNK {
                cmds.push(BleCommand::Disconnect { link, ban: false });
            } else {
                let max_chunk = max_chunk.min(BLE_MAX_CHUNK);
                let (hs, hello) = Handshake::new(central, max_chunk);
                let mut l = Link {
                    max_chunk: max_chunk as usize,
                    created: Instant::now(),
                    hs,
                    asm: Reassembler::default(),
                    out: VecDeque::new(),
                    queued_packets: 0,
                    in_flight: 0,
                    recognized_at: None,
                    last_rx: Instant::now(),
                    waiting_since: None,
                    last_ping: None,
                };
                l.push_control(OutMsg::Hello(hello));
                l.pump(link, &mut cmds);
                debug!(link, central, max_chunk, "bluetooth link up");
                st.links.insert(link, l);
            }
        }
        BleEvent::LinkDown { link } => {
            if let Some(l) = st.links.remove(&link) {
                debug!(link, peer = ?l.device().map(|d| d.short()), "bluetooth link down");
            }
        }
        BleEvent::Sent { link, count } => {
            if let Some(l) = st.links.get_mut(&link) {
                l.in_flight = l.in_flight.saturating_sub(count);
                l.pump(link, &mut cmds);
            }
        }
        BleEvent::Chunk { link, data } => {
            let rx = st.rx.clone();
            let Some(l) = st.links.get_mut(&link) else {
                return;
            };
            l.last_rx = Instant::now();
            l.waiting_since = None;
            let Some((kind, body)) = l.asm.push(&data) else {
                return;
            };
            match kind {
                ble_link::T_HELLO => {
                    if let Some(theirs) = l.hs.on_hello(&body) {
                        // The ATT MTU is one value for the whole connection,
                        // but some platforms do not tell the app (Android as
                        // peripheral reports 20). The larger of the two
                        // reports is used for everything after the HELLOs;
                        // a side that overstates it only breaks this link.
                        let chunk = (theirs.min(BLE_MAX_CHUNK) as usize).max(l.max_chunk);
                        if chunk != l.max_chunk {
                            debug!(
                                link,
                                from = l.max_chunk,
                                to = chunk,
                                "bluetooth link chunk size"
                            );
                            l.max_chunk = chunk;
                        }
                        let State {
                            links,
                            candidates,
                            join,
                            tickets,
                            ..
                        } = &mut *st;
                        if let Some(l) = links.get_mut(&link) {
                            if let Some(auth) =
                                State::auth_content(candidates, tickets, join, &l.hs)
                            {
                                l.push_sealed(ble_link::I_AUTH, &auth);
                                l.pump(link, &mut cmds);
                            }
                        }
                    }
                }
                ble_link::T_SEALED => {
                    let Some((inner_kind, content)) = l.hs.open(&body) else {
                        return;
                    };
                    match inner_kind {
                        ble_link::I_PACKET => {
                            // Packets from a device not recognized yet are
                            // dropped (QUIC sends them again).
                            if let (Some(device), Some(rx)) = (l.device(), rx) {
                                let _ = rx.try_send((device, content));
                            }
                        }
                        ble_link::I_PING => {
                            if l.device().is_some() {
                                l.push_sealed(ble_link::I_PONG, &[]);
                                l.pump(link, &mut cmds);
                            }
                        }
                        ble_link::I_AUTH | ble_link::I_INTRO => {
                            if inner_kind == ble_link::I_AUTH {
                                l.hs.on_auth(&content);
                            } else {
                                l.hs.on_intro(&content);
                            }
                            if let Some(device) = st.recognize(link, &inner.secret) {
                                found.push((link, device));
                                st.after_recognized(&found, &inner.me, &mut cmds);
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
    }
    st.send(cmds);
    drop(st);
    announce(inner, &found);
}

/// The members changed: refresh who links may belong to, close links of
/// devices that are no longer candidates.
pub(crate) fn membership_changed(inner: &Inner) {
    refresh(inner);
}

pub(crate) fn refresh(inner: &Inner) {
    if !inner.ble.active() {
        return;
    }
    let (join_host, known, intro_devices) = {
        let st = lock(&inner.ble.state);
        let known: HashMap<DeviceId, Zeroizing<[u8; 32]>> =
            st.candidates.iter().map(|(d, k)| (*d, k.clone())).collect();
        let intro: Vec<DeviceId> = st
            .links
            .values()
            .filter_map(|l| match l.hs.device {
                Some((d, Recognized::Intro)) => Some(d),
                _ => None,
            })
            .collect();
        (st.join.as_ref().map(|(h, _)| *h), known, intro)
    };
    let ids = candidate_ids(inner, join_host);
    // Static keys: computed once per candidate, dropped with it.
    let cands: Vec<(DeviceId, Zeroizing<[u8; 32]>)> = ids
        .iter()
        .filter_map(|d| {
            let key = match known.get(d) {
                Some(k) => k.clone(),
                None => ble_link::static_key(&inner.secret, d)?,
            };
            Some((*d, key))
        })
        .collect();
    let tickets = ticket_keys(inner);
    // Devices that introduced themselves and were members once (removed
    // since): no grace for them.
    let former: Vec<DeviceId> = intro_devices
        .into_iter()
        .filter(|d| !ids.contains(d))
        .filter(|d| inner.store.member(d).ok().flatten().is_some())
        .collect();
    let mut inputs = blake3::Hasher::new();
    for (d, _) in &cands {
        inputs.update(d.as_bytes());
    }
    for k in &tickets {
        inputs.update(&**k);
    }
    let mut cmds = Vec::new();
    let mut st = lock(&inner.ble.state);
    if let Some((h, k)) = &st.join {
        inputs.update(h.as_bytes());
        inputs.update(&**k);
    }
    let inputs: [u8; 32] = *inputs.finalize().as_bytes();
    // A device recognized through its introduction stays until it is a
    // member or the pairing has had all the time it can take, unless it
    // was a member already (it has been removed).
    let intro_grace = inner.cfg.tuning.pairing_response_timeout
        + inner.cfg.tuning.join_sync_timeout
        + Duration::from_secs(30);
    let stale: Vec<u32> = st
        .links
        .iter()
        .filter_map(|(id, l)| {
            let (device, how) = l.hs.device?;
            if ids.contains(&device) {
                return None;
            }
            match how {
                Recognized::Intro
                    if !former.contains(&device)
                        && l.recognized_at.is_some_and(|t| t.elapsed() < intro_grace) =>
                {
                    None
                }
                _ => Some(*id),
            }
        })
        .collect();
    for id in stale {
        debug!(
            link = id,
            "bluetooth link of a device that is no longer a member"
        );
        st.drop_link(id, false, &mut cmds);
    }
    st.candidates = cands;
    st.tickets = tickets;
    if st.auth_inputs != inputs {
        st.auth_inputs = inputs;
        st.resend_auth(&mut cmds);
    }
    let found = st.recognize_all(&inner.secret);
    st.after_recognized(&found, &inner.me, &mut cmds);
    st.send(cmds);
    drop(st);
    announce(inner, &found);
}

/// Decides whether Bluetooth should run and enforces the link timeouts.
pub(crate) fn evaluate(inner: &Inner) {
    if !inner.ble.active() {
        return;
    }
    let join_host = lock(&inner.ble.state).join.as_ref().map(|(h, _)| *h);
    // Per member other than this device: its session's path (`None`: no
    // live session; `Some(None)`: no path selected yet).
    let members: Vec<DeviceId> = inner
        .store
        .active_members()
        .map(|m| {
            m.into_iter()
                .map(|m| m.device)
                .filter(|d| *d != inner.me)
                .collect()
        })
        .unwrap_or_default();
    let sessions: Vec<(DeviceId, Option<Option<bool>>)> = {
        let peers = lock(&inner.peers);
        members
            .iter()
            .map(|d| {
                let path = peers
                    .get(d)
                    .and_then(|s| s.session.as_ref())
                    .filter(|s| s.conn.close_reason().is_none())
                    .map(|s| on_ble(&s.conn));
                (*d, path)
            })
            .collect()
    };
    let join_host = join_host.or_else(|| inner.store.joining().ok().flatten());
    let ticket = ticket_out(inner);

    let mut cmds = Vec::new();
    let mut st = lock(&inner.ble.state);
    // Bluetooth runs while some device needs it and has no link yet: a
    // member without a live session, the host of a join under way, and a
    // session that runs over Bluetooth and lost its link (its connection
    // lives on while the link is replaced). A device that has a recognized
    // link that is not dead needs no more scanning or advertising: every
    // restart makes some platforms advertise under a new address, and the
    // other side then links a second and third time. While a ticket is
    // out it runs regardless: the host does not know who will come.
    let now = Instant::now();
    let linked = |d: &DeviceId| {
        st.links
            .values()
            .any(|l| l.device() == Some(*d) && health(l.waiting_since, now) != Health::Dead)
    };
    let want = ticket
        || join_host.is_some_and(|h| !linked(&h))
        || sessions
            .iter()
            .any(|(d, s)| (s.is_none() || *s == Some(Some(true))) && !linked(d));
    if st.started != Some(want) {
        info!(
            on = want,
            "bluetooth {}",
            if want { "started" } else { "stopped" }
        );
        st.started = Some(want);
        cmds.push(if want {
            BleCommand::Start
        } else {
            BleCommand::Stop
        });
    }
    // Links nobody recognized in time: not one of this user's devices.
    let expired: Vec<u32> = st
        .links
        .iter()
        .filter(|(_, l)| l.hs.device.is_none() && l.created.elapsed() >= RECOGNIZE_TIMEOUT)
        .map(|(id, _)| *id)
        .collect();
    for id in expired {
        info!(
            link = id,
            "bluetooth link not recognized in time; closing it"
        );
        st.drop_link(id, true, &mut cmds);
    }
    // Links of devices whose sessions have used another path for a while
    // (never while a session depends on Bluetooth). Without a ban: the
    // platform waits 30 s before it connects to the same device again.
    let now = Instant::now();
    for (device, path) in &sessions {
        if *path == Some(Some(false)) {
            let since = *st.off_ble_since.entry(*device).or_insert(now);
            if now.duration_since(since) >= UNUSED_LINK_AFTER {
                let ids: Vec<u32> = st
                    .links
                    .iter()
                    .filter(|(_, l)| l.device() == Some(*device))
                    .map(|(id, _)| *id)
                    .collect();
                if !ids.is_empty() {
                    info!(peer = %device.short(), "session uses another path; closing its bluetooth links");
                }
                for id in ids {
                    st.drop_link(id, false, &mut cmds);
                }
            }
        } else {
            st.off_ble_since.remove(device);
        }
    }
    st.off_ble_since
        .retain(|d, _| sessions.iter().any(|(m, _)| m == d));
    st.send(cmds);
}

/// Runs the periodic checks while the node lives.
pub(crate) fn spawn_tick(inner: &Arc<Inner>) {
    let weak = Arc::downgrade(inner);
    let cancel = inner.shutdown.clone();
    inner.rt.spawn(async move {
        let mut n: u32 = 0;
        loop {
            tokio::select! {
                _ = cancel.cancelled() => return,
                _ = tokio::time::sleep(TICK) => {}
            }
            let Some(inner) = weak.upgrade() else {
                return;
            };
            check_liveness(&inner);
            n = n.wrapping_add(1);
            if n.is_multiple_of(4) {
                refresh(&inner);
                evaluate(&inner);
            }
        }
    });
}

/// Marks `host` as the host of the join that is dialing, with the secret
/// of its ticket (links recognize the host by it); undone on drop.
pub(crate) struct JoinGuard<'a>(&'a Inner);

impl<'a> JoinGuard<'a> {
    pub fn new(inner: &'a Inner, host: DeviceId, ticket_secret: &[u8]) -> Self {
        lock(&inner.ble.state).join = Some((host, ble_link::ticket_key(ticket_secret)));
        refresh(inner);
        evaluate(inner);
        Self(inner)
    }
}

impl Drop for JoinGuard<'_> {
    fn drop(&mut self) {
        lock(&self.0.ble.state).join = None;
        refresh(self.0);
        evaluate(self.0);
    }
}

/// A pairing ticket was made: links get this device's new `AUTH`, and
/// Bluetooth starts if needed.
pub(crate) fn tickets_changed(inner: &Inner) {
    refresh(inner);
    evaluate(inner);
}

/// Waits until a recognized link to `device` exists.
pub(crate) async fn wait_for_link(inner: &Inner, device: &DeviceId) {
    let mut rx = inner.ble.recognized.subscribe();
    loop {
        if inner.ble.has_link(device) {
            return;
        }
        if rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

// ------------------------------------------------------------ iroh glue

/// The custom transport: one per node, bound again by every endpoint.
#[derive(Debug)]
pub(crate) struct BleTransport {
    pub ble: Arc<Ble>,
    pub me: DeviceId,
}

impl CustomTransport for BleTransport {
    fn bind(&self) -> io::Result<Box<dyn CustomEndpoint>> {
        let (tx, rx) = mpsc::channel(RX_QUEUE);
        lock(&self.ble.state).rx = Some(tx);
        Ok(Box::new(BleEndpoint {
            ble: self.ble.clone(),
            me: self.me,
            rx,
            local: n0_watcher::Watchable::new(vec![ble_addr(&self.me)]),
        }))
    }
}

#[derive(Debug)]
struct BleEndpoint {
    ble: Arc<Ble>,
    me: DeviceId,
    rx: mpsc::Receiver<(DeviceId, Vec<u8>)>,
    local: n0_watcher::Watchable<Vec<CustomAddr>>,
}

impl CustomEndpoint for BleEndpoint {
    fn watch_local_addrs(&self) -> n0_watcher::Direct<Vec<CustomAddr>> {
        self.local.watch()
    }

    fn create_sender(&self) -> Arc<dyn CustomSender> {
        Arc::new(BleSender {
            ble: self.ble.clone(),
        })
    }

    fn poll_recv(
        &mut self,
        cx: &mut Context,
        bufs: &mut [io::IoSliceMut<'_>],
        metas: &mut [noq_udp::RecvMeta],
        recv_infos: &mut [RecvInfo],
    ) -> Poll<io::Result<usize>> {
        let n = bufs.len().min(metas.len()).min(recv_infos.len());
        if n == 0 {
            return Poll::Ready(Ok(0));
        }
        let mut count = 0;
        while count < n {
            let (device, data) = match self.rx.poll_recv(cx) {
                Poll::Ready(Some(p)) => p,
                // A newer endpoint took over the packets: this one is
                // being closed.
                Poll::Ready(None) => break,
                Poll::Pending => break,
            };
            if bufs[count].len() < data.len() {
                continue;
            }
            bufs[count][..data.len()].copy_from_slice(&data);
            metas[count].len = data.len();
            metas[count].stride = data.len();
            recv_infos[count] = RecvInfo::new(ble_addr(&device), Some(ble_addr(&self.me)));
            count += 1;
        }
        if count > 0 {
            Poll::Ready(Ok(count))
        } else {
            Poll::Pending
        }
    }

    fn max_transmit_segments(&self) -> NonZeroUsize {
        // iroh uses the smallest value of all transports; packets are cut
        // apart here, so this transport must not limit the IP ones.
        NonZeroUsize::MAX
    }
}

#[derive(Debug)]
struct BleSender {
    ble: Arc<Ble>,
}

impl CustomSender for BleSender {
    fn is_valid_send_addr(&self, addr: &CustomAddr) -> bool {
        addr.id() == BLE_TRANSPORT_ID
    }

    fn poll_send(
        &self,
        _cx: &mut Context,
        dst: &CustomAddr,
        _src: Option<&CustomAddr>,
        transmit: &Transmit<'_>,
    ) -> Poll<io::Result<()>> {
        let Some(device) = device_of(dst) else {
            return Poll::Ready(Err(io::Error::other("not a bluetooth address")));
        };
        let size = transmit
            .segment_size
            .filter(|s| *s > 0)
            .unwrap_or(transmit.contents.len().max(1));
        for packet in transmit.contents.chunks(size) {
            self.ble.send_packet(&device, packet);
        }
        // Without a link the packet is lost, like on a network that is down.
        Poll::Ready(Ok(()))
    }
}

/// Path selection: direct IP paths first, then the relay, then Bluetooth.
/// Within a tier the lowest round-trip time wins (IPv6 with a 3 ms head
/// start), and a better path replaces the current one only when it is at
/// least 5 ms faster, as in iroh's own selector.
#[derive(Debug, Default)]
pub(crate) struct TieredPathSelector;

const IPV6_ADVANTAGE: Duration = Duration::from_millis(3);
const SWITCH_MIN: Duration = Duration::from_millis(5);

fn sort_key(path: &FourTuple, rtt: Duration) -> (u8, i128) {
    let (tier, bias) = match path.remote() {
        Addr::Ip(addr) if addr.is_ipv6() => (0, -(IPV6_ADVANTAGE.as_nanos() as i128)),
        Addr::Ip(_) => (0, 0),
        Addr::Relay(..) => (1, 0),
        Addr::Custom(_) => (2, 0),
    };
    (tier, (rtt.as_nanos() as i128).saturating_add(bias))
}

impl PathSelector for TieredPathSelector {
    fn select(&self, ctx: &PathSelectionContext<'_>) -> PathSelection {
        let current = ctx.current();
        let mut best = None;
        let mut current_key: Option<(u8, i128)> = None;
        for psd in ctx.paths() {
            let Some(stats) = psd.stats() else {
                continue;
            };
            let key = sort_key(psd.network_path(), stats.rtt);
            if Some(psd.network_path()) == current && current_key.is_none_or(|c| key < c) {
                current_key = Some(key);
            }
            if best.as_ref().is_none_or(|(_, b)| key < *b) {
                best = Some((psd, key));
            }
        }
        let mut selection = PathSelection::none();
        let Some((best, (best_tier, best_rtt))) = best else {
            return selection;
        };
        match current_key {
            None => selection.set(&best),
            Some((tier, _)) if tier != best_tier => selection.set(&best),
            Some((_, rtt)) if best_rtt + SWITCH_MIN.as_nanos() as i128 <= rtt => {
                selection.set(&best)
            }
            Some(_) => {}
        }
        selection
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traffic_stays_on_a_fine_link_and_leaves_a_silent_one() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Health follows how long a link has been sent on without
        // receiving.
        assert_eq!(health(None, at(10_000)), Health::Fine);
        assert_eq!(health(Some(t0), at(900)), Health::Fine);
        assert_eq!(health(Some(t0), at(1_000)), Health::Suspect);
        assert_eq!(health(Some(t0), at(3_000)), Health::Dead);

        let view = |id, health, max_chunk, rx| LinkView {
            id,
            health,
            max_chunk,
            last_rx: at(rx),
        };
        // Two fine links: the preferred one stays, whichever received last.
        let both = [
            view(1, Health::Fine, 509, 100),
            view(2, Health::Fine, 509, 200),
        ];
        assert_eq!(choose(&both, Some(1)), Some(1));
        assert_eq!(choose(&both, Some(2)), Some(2));
        // Without a preference: the one that received most recently, and
        // before that the one taking larger chunks.
        assert_eq!(choose(&both, None), Some(2));
        let small = [
            view(1, Health::Fine, 509, 100),
            view(2, Health::Fine, 20, 200),
        ];
        assert_eq!(choose(&small, None), Some(1));
        // The preferred link went quiet while sent on: the other one takes
        // over, also when it takes only small chunks.
        let quiet = [
            view(1, Health::Suspect, 509, 100),
            view(2, Health::Fine, 20, 200),
        ];
        assert_eq!(choose(&quiet, Some(1)), Some(2));
        // Nothing better: a suspect link is still used.
        assert_eq!(choose(&quiet[..1], Some(1)), Some(1));
        assert_eq!(choose(&[], Some(1)), None);
    }
}
