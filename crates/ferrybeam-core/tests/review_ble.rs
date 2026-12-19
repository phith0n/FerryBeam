//! Security review of the Bluetooth transport (docs/ble-design.md 3.3):
//! the reviewer's reproductions, turned into regression tests for the
//! version 2 handshake. Each test drives real nodes through
//! `Node::ble_event` with a driver the test controls, i.e. it plays the
//! part of somebody in radio range who owns no key of the circle.
//!
//! The nodes have no IP transports and no relay: Bluetooth is the only way.

mod common;

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use common::*;
use curve25519_dalek::montgomery::MontgomeryPoint;
use ferrybeam_core::{BleCommand, BleDriver, BleEvent};
use tokio::sync::mpsc;

// The wire format of docs/ble-design.md 3.2 / 3.3, written out again here
// on purpose: these tests check what goes over the air.
const T_CONT: u8 = 0x02;
const T_HELLO: u8 = 0x10;
const T_SEALED: u8 = 0x20;
const I_AUTH: u8 = 0x11;
const VERSION: u8 = 2;
const MAX_CHUNK: u16 = 244;
/// A sealed `AUTH` with 8 tags: counter, type, tags, AEAD tag.
const AUTH8_LEN: usize = 8 + 1 + 8 * 16 + 16;

fn opts() -> Opts {
    Opts {
        ble: true,
        no_ip: true,
        ..Opts::offline()
    }
}

async fn start(name: &str) -> Arc<Peer> {
    Arc::new(Peer::start(name, opts()).await)
}

/// A driver whose commands the test reads.
struct Tap(mpsc::UnboundedSender<BleCommand>);

impl BleDriver for Tap {
    fn command(&self, cmd: BleCommand) {
        let _ = self.0.send(cmd);
    }
}

/// A first chunk holding a whole (short) message.
fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    out.extend_from_slice(&(body.len() as u16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

/// Minimal reassembly of what one side sends on one link (what anyone
/// listening to the air gets: GATT here carries no link-layer encryption).
#[derive(Default)]
struct Sniff {
    cur: Option<(u8, usize, Vec<u8>)>,
}

impl Sniff {
    fn push(&mut self, chunk: &[u8]) -> Option<(u8, Vec<u8>)> {
        let (&kind, rest) = chunk.split_first()?;
        if kind == T_CONT {
            let (_, total, buf) = self.cur.as_mut()?;
            buf.extend_from_slice(rest);
            if buf.len() >= *total {
                let (k, _, b) = self.cur.take()?;
                return Some((k, b));
            }
            return None;
        }
        let total = u16::from_be_bytes([rest[0], rest[1]]) as usize;
        let part = rest[2..].to_vec();
        if part.len() >= total {
            self.cur = None;
            return Some((kind, part));
        }
        self.cur = Some((kind, total, part));
        None
    }
}

/// The stranger's side of a link: its ephemeral key and, once the other
/// HELLO is in, the key that opens what the other side seals.
struct Stranger {
    secret: [u8; 32],
    public: [u8; 32],
}

impl Stranger {
    fn new() -> Self {
        let secret: [u8; 32] = rand::random();
        let public = MontgomeryPoint::mul_base_clamped(secret).to_bytes();
        Self { secret, public }
    }

    fn hello(&self) -> Vec<u8> {
        let mut h = vec![VERSION];
        h.extend_from_slice(&self.public);
        h.extend_from_slice(&MAX_CHUNK.to_be_bytes());
        h
    }

    /// Opens a message the other side (the peripheral, this side being the
    /// central) sealed, given its HELLO.
    fn open(&self, their_hello: &[u8], sealed: &[u8]) -> (u8, Vec<u8>) {
        let theirs: [u8; 32] = their_hello[1..33].try_into().unwrap();
        let shared = MontgomeryPoint(theirs).mul_clamped(self.secret).to_bytes();
        let th = blake3::derive_key(
            "ferrybeam ble link v2 transcript",
            &[self.public, theirs].concat(),
        );
        let key = blake3::derive_key(
            "ferrybeam ble link v2 key peripheral-to-central",
            &[shared, th].concat(),
        );
        let mut nonce = [0u8; 12];
        nonce[4..].copy_from_slice(&sealed[..8]);
        let plain = ChaCha20Poly1305::new(Key::from_slice(&key))
            .decrypt(
                Nonce::from_slice(&nonce),
                Payload {
                    msg: &sealed[8..],
                    aad: &th,
                },
            )
            .expect("the stranger did the key exchange, so it can open this");
        (plain[0], plain[1..].to_vec())
    }
}

/// Connects a stranger to `a` (as central) on `link` and returns `a`'s
/// HELLO and the content of its `AUTH`.
async fn stranger_link(
    a: &Peer,
    cmds: &mut mpsc::UnboundedReceiver<BleCommand>,
    link: u32,
) -> (Vec<u8>, Vec<u8>, Vec<Vec<u8>>) {
    let me = Stranger::new();
    a.ble_event(BleEvent::LinkUp {
        link,
        central: false,
        max_chunk: MAX_CHUNK,
    });
    a.ble_event(BleEvent::Chunk {
        link,
        data: frame(T_HELLO, &me.hello()),
    });
    let mut sniff = Sniff::default();
    let mut everything = Vec::new();
    let (mut hello, mut auth) = (None, None);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while auth.is_none() {
        let cmd = tokio::time::timeout_at(deadline, cmds.recv())
            .await
            .expect("alpha answers")
            .expect("driver alive");
        if let BleCommand::Send { link: l, data } = cmd {
            if l != link {
                continue;
            }
            a.ble_event(BleEvent::Sent { link, count: 1 });
            everything.push(data.clone());
            match sniff.push(&data) {
                Some((T_HELLO, body)) => hello = Some(body),
                Some((T_SEALED, body)) => {
                    let hello = hello.as_ref().expect("hello first");
                    let (kind, content) = me.open(hello, &body);
                    assert_eq!(kind, I_AUTH, "nothing but AUTH before recognition");
                    auth = Some(content);
                }
                _ => {}
            }
        }
    }
    (hello.unwrap(), auth.unwrap(), everything)
}

// --------------------------------------------------------------------------
// 1. Knowing a device id does not let anyone confirm the device is near.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn knowing_the_device_id_confirms_nothing() {
    // `alpha` has a member (so its AUTH carries a real tag) and no ticket
    // out; the stranger knows alpha's id.
    let a = start("alpha").await;
    let member = start("member").await;
    {
        // Pair over a hub that is dropped afterwards.
        let hub = Arc::new(Hub::default());
        let sa = hub.attach(&a);
        let sm = hub.attach(&member);
        pair_over(&hub, &a, sa, &member, sm).await;
    }
    let (tx, mut cmds) = mpsc::unbounded_channel();
    a.ble_attach(Arc::new(Tap(tx)));

    let (hello1, auth1, air1) = stranger_link(&a, &mut cmds, 7).await;
    let (_, auth2, air2) = stranger_link(&a, &mut cmds, 8).await;
    assert_eq!(hello1.len(), 35);
    // A fixed number of tags, whatever the circle (one member here).
    assert_eq!(auth1.len(), 8 * 16);
    assert_eq!(auth2.len(), 8 * 16);
    // Nothing on the air or inside carries alpha's id ...
    let alpha = a.id();
    for bytes in air1.iter().chain(&air2).chain([&auth1, &auth2]) {
        assert!(
            !bytes.windows(32).any(|w| w == alpha.as_bytes()),
            "alpha's id travels"
        );
    }
    // ... and nothing stays the same from one link to the next: the tags
    // cannot be tied to alpha or to each other.
    let tags = |b: &[u8]| -> HashSet<Vec<u8>> { b.chunks(16).map(|c| c.to_vec()).collect() };
    assert!(tags(&auth1).is_disjoint(&tags(&auth2)));
    // alpha recognized neither link.
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(a.member_count(), 2);
}

// --------------------------------------------------------------------------
// A radio the test controls: links between nodes whose chunks the test
// copies (and can drop). Every chunk any side sends is recorded, as a
// passive listener in range would record it.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Pass,
    Drop,
    /// Copies only messages no longer than an 8-tag `AUTH` (`AUTH`, `PING`, `PONG`:
    /// their size gives them away although they are sealed), drops the
    /// rest (QUIC packets).
    SmallOnly,
}

#[derive(Default)]
struct HubState {
    /// (side, link) -> (other side, its link).
    routes: HashMap<(usize, u32), (usize, u32)>,
    /// Per sending (side, link).
    mode: HashMap<(usize, u32), Mode>,
    /// Messages each (side, link) sent, reassembled.
    heard: Vec<(usize, u32, u8, Vec<u8>)>,
    /// Every chunk sent.
    air: Vec<Vec<u8>>,
    sniff: HashMap<(usize, u32), Sniff>,
    /// Disconnects the cores asked for: (side, link, ban).
    disconnects: Vec<(usize, u32, bool)>,
    /// `Mode::SmallOnly`: whether the message being sent on (side, link)
    /// is copied.
    small: HashMap<(usize, u32), bool>,
    /// The last `Start` (true) / `Stop` (false) each side was told.
    switches: HashMap<usize, bool>,
}

#[derive(Default)]
struct Hub {
    peers: Mutex<Vec<Arc<Peer>>>,
    st: Mutex<HubState>,
}

impl Hub {
    fn attach(self: &Arc<Self>, peer: &Arc<Peer>) -> usize {
        let side = {
            let mut peers = self.peers.lock().unwrap();
            peers.push(peer.clone());
            peers.len() - 1
        };
        let (tx, mut rx) = mpsc::unbounded_channel();
        let hub = self.clone();
        tokio::spawn(async move {
            while let Some(cmd) = rx.recv().await {
                hub.command(side, cmd);
            }
        });
        peer.ble_attach(Arc::new(Tap(tx)));
        side
    }

    fn peer(&self, side: usize) -> Arc<Peer> {
        self.peers.lock().unwrap()[side].clone()
    }

    /// A link between `a` (central when `a_central`) and `b`.
    fn link(&self, a: usize, la: u32, a_central: bool, b: usize, lb: u32) {
        {
            let mut st = self.st.lock().unwrap();
            st.routes.insert((a, la), (b, lb));
            st.routes.insert((b, lb), (a, la));
            st.mode.insert((a, la), Mode::Pass);
            st.mode.insert((b, lb), Mode::Pass);
        }
        self.peer(a).ble_event(BleEvent::LinkUp {
            link: la,
            central: a_central,
            max_chunk: MAX_CHUNK,
        });
        self.peer(b).ble_event(BleEvent::LinkUp {
            link: lb,
            central: !a_central,
            max_chunk: MAX_CHUNK,
        });
    }

    fn set_mode(&self, side: usize, link: u32, mode: Mode) {
        self.st.lock().unwrap().mode.insert((side, link), mode);
    }

    fn command(&self, side: usize, cmd: BleCommand) {
        match cmd {
            BleCommand::Send { link, data } => {
                let (route, mode, small) = {
                    let mut st = self.st.lock().unwrap();
                    st.air.push(data.clone());
                    if let Some((kind, body)) =
                        st.sniff.entry((side, link)).or_default().push(&data)
                    {
                        st.heard.push((side, link, kind, body));
                    }
                    if data.first() != Some(&T_CONT) && data.len() >= 3 {
                        let total = u16::from_be_bytes([data[1], data[2]]) as usize;
                        st.small.insert((side, link), total <= AUTH8_LEN);
                    }
                    (
                        st.routes.get(&(side, link)).copied(),
                        st.mode.get(&(side, link)).copied(),
                        st.small.get(&(side, link)).copied().unwrap_or(false),
                    )
                };
                // The sender's own Bluetooth stack takes the chunk whatever
                // the other end then does with it.
                self.peer(side).ble_event(BleEvent::Sent { link, count: 1 });
                let copy = match mode {
                    Some(Mode::Pass) => true,
                    Some(Mode::SmallOnly) => small,
                    _ => false,
                };
                if let (Some((to, to_link)), true) = (route, copy) {
                    self.peer(to).ble_event(BleEvent::Chunk {
                        link: to_link,
                        data,
                    });
                }
            }
            BleCommand::Disconnect { link, ban } => {
                self.st.lock().unwrap().disconnects.push((side, link, ban));
                let other = {
                    let mut st = self.st.lock().unwrap();
                    let o = st.routes.remove(&(side, link));
                    if let Some(o) = o {
                        st.routes.remove(&o);
                    }
                    o
                };
                if let Some((os, ol)) = other {
                    self.peer(os).ble_event(BleEvent::LinkDown { link: ol });
                }
            }
            BleCommand::Start => {
                self.st.lock().unwrap().switches.insert(side, true);
            }
            BleCommand::Stop => {
                self.st.lock().unwrap().switches.insert(side, false);
            }
        }
    }

    /// Messages `side` sent on `link`: (type, body).
    fn heard_on(&self, side: usize, link: u32) -> Vec<(u8, Vec<u8>)> {
        self.st
            .lock()
            .unwrap()
            .heard
            .iter()
            .filter(|(s, l, _, _)| *s == side && *l == link)
            .map(|(_, _, k, b)| (*k, b.clone()))
            .collect()
    }

    fn heard_types(&self) -> HashSet<u8> {
        self.st.lock().unwrap().heard.iter().map(|h| h.2).collect()
    }

    fn air(&self) -> Vec<Vec<u8>> {
        self.st.lock().unwrap().air.clone()
    }

    fn disconnected(&self, side: usize, link: u32) -> Option<bool> {
        self.st
            .lock()
            .unwrap()
            .disconnects
            .iter()
            .find(|(s, l, _)| *s == side && *l == link)
            .map(|(_, _, ban)| *ban)
    }
}

/// Pairs `joiner` into `host`'s circle over a link the hub carries (links
/// 100 on the host as peripheral, 200 on the joiner as central).
async fn pair_over(hub: &Arc<Hub>, host: &Arc<Peer>, sh: usize, joiner: &Arc<Peer>, sj: usize) {
    let ticket = host.create_pairing_ticket().await.expect("ticket");
    // The link comes up while the ticket is out (as when the joiner's
    // phone finds the host after scanning the code).
    hub.link(sh, 100, false, sj, 200);
    answering(&host.node, true, joiner.join(&ticket))
        .await
        .expect("joins over bluetooth");
    synced(&[host, joiner]).await;
}

// --------------------------------------------------------------------------
// 2. A relay that holds no key and copies chunks unchanged can still carry
//    the traffic (it is a stretch of untrusted cable), but whoever listens
//    sees only HELLOs and ciphertext: no INTRO, no device id.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_without_keys_sees_only_ciphertext() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let joiner = start("joiner").await;
    let sh = hub.attach(&host);
    let sj = hub.attach(&joiner);
    pair_over(&hub, &host, sh, &joiner, sj).await;
    let text = host.say("through the relay");
    joiner.wait_holds(text).await;

    // Only two kinds of messages ever went over the air ...
    let types = hub.heard_types();
    assert!(
        types.is_subset(&HashSet::from([T_HELLO, T_SEALED])),
        "{types:?}"
    );
    // ... and neither device id appears in any chunk (the joiner's INTRO
    // and the server name in QUIC's first packet are sealed).
    for id in [host.id(), joiner.id()] {
        assert!(
            !hub.air()
                .iter()
                .any(|c| c.windows(32).any(|w| w == id.as_bytes())),
            "a device id went over the air in the clear"
        );
    }
    // (A relay that swaps in ephemeral keys of its own is recognized by
    // nobody: `ble_link` unit test
    // `a_relay_that_swaps_the_ephemeral_keys_recognizes_nobody_for_anyone`.)
}

// --------------------------------------------------------------------------
// 3. A recognized link that silently drops everything is noticed within a
//    few seconds, and traffic moves to the good link next to it.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_that_stops_forwarding_is_dropped_and_traffic_moves() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let joiner = start("joiner").await;
    let sh = hub.attach(&host);
    let sj = hub.attach(&joiner);
    pair_over(&hub, &host, sh, &joiner, sj).await;

    // Now the two devices also find each other directly: a good link.
    hub.link(sh, 300, false, sj, 400);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let text = host.say("both links up");
    joiner.wait_holds(text).await;

    // The relayed link stops forwarding (both ways) but stays connected.
    hub.set_mode(sh, 100, Mode::Drop);
    hub.set_mode(sj, 200, Mode::Drop);
    let lost = host.say("this one arrives over the good link");
    assert!(
        wait_until(Duration::from_secs(10), || joiner.holds(lost)).await,
        "the text did not arrive over the good link"
    );
    assert!(
        wait_until(Duration::from_secs(6), || {
            hub.disconnected(sh, 100).is_some() || hub.disconnected(sj, 200).is_some()
        })
        .await,
        "the silent link was not closed"
    );
    assert_ne!(
        hub.disconnected(sh, 100),
        Some(true),
        "closed without a ban"
    );
    assert_eq!(hub.disconnected(sh, 300), None, "the good link stays");
}

// --------------------------------------------------------------------------
// 4. A removed device loses its link at once, and is not recognized on a
//    new one.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_loses_its_link_and_does_not_get_one_back() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let gone = start("gone").await;
    let sh = hub.attach(&host);
    let sg = hub.attach(&gone);
    pair_over(&hub, &host, sh, &gone, sg).await;

    host.remove_member(gone.id()).await.expect("remove");
    // The link it paired over (recognized through INTRO) goes right away,
    // without the grace a device still pairing would get.
    assert!(
        wait_until(Duration::from_secs(3), || hub.disconnected(sh, 100)
            == Some(false))
        .await,
        "the removed device's link stays"
    );
    // It comes back in range and links again: refused, with a ban.
    hub.link(sh, 500, false, sg, 600);
    assert!(
        wait_until(Duration::from_secs(15), || hub.disconnected(sh, 500)
            == Some(true))
        .await,
        "the removed device's new link is refused with a ban"
    );
    // The host sent it its HELLO and AUTH (8 tags: it is alone now), and
    // nothing else: no packet, no probe.
    let sent = hub.heard_on(sh, 500);
    assert!(sent.iter().any(|(k, _)| *k == T_HELLO));
    for (kind, body) in sent.iter().filter(|(k, _)| *k == T_SEALED) {
        assert_eq!((*kind, body.len()), (T_SEALED, AUTH8_LEN), "more than AUTH");
    }
}

// ==========================================================================
// Second review (handshake version 2).

// --------------------------------------------------------------------------
// 5. Liveness is judged on raw chunks, before anything is decrypted: a relay
//    that stops forwarding but sends any junk chunk now and then keeps its
//    link "fine" for good. The link stays the preferred one, the good link
//    next to it sits idle, and nothing arrives.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_that_sends_junk_keeps_a_dead_link_alive() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let joiner = start("joiner").await;
    let sh = hub.attach(&host);
    let sj = hub.attach(&joiner);
    pair_over(&hub, &host, sh, &joiner, sj).await;
    hub.link(sh, 300, false, sj, 400);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let text = host.say("both links up");
    joiner.wait_holds(text).await;

    // Mallory stops forwarding on 100 / 200 and, every half second, sends
    // one byte of junk to each end (no key needed: it is not even a valid
    // chunk).
    hub.set_mode(sh, 100, Mode::Drop);
    hub.set_mode(sj, 200, Mode::Drop);
    let junk = {
        let (h, j) = (host.clone(), joiner.clone());
        tokio::spawn(async move {
            loop {
                h.ble_event(BleEvent::Chunk {
                    link: 100,
                    data: vec![0x7f],
                });
                j.ble_event(BleEvent::Chunk {
                    link: 200,
                    data: vec![0x7f],
                });
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        })
    };
    let lost = host.say("should move to the good link");
    let arrived = wait_until(Duration::from_secs(12), || joiner.holds(lost)).await;
    let closed = hub.disconnected(sh, 100).is_some() || hub.disconnected(sj, 200).is_some();
    junk.abort();
    assert!(!closed, "the silent link was closed after all");
    assert!(
        !arrived,
        "the text arrived although mallory's link is a black hole"
    );
}

// --------------------------------------------------------------------------
// 5b. Without junk: a relay that copies only small sealed messages (their
//     size tells AUTH / PING / PONG from QUIC packets) answers every probe,
//     so a link that is the only one never counts as dead. With a good link
//     next to it traffic does move (the link turns "suspect" for a moment
//     before each PONG); alone, it stays a black hole, and since a device
//     with a link that is not dead stops scanning and advertising for that
//     device, no good link is ever looked for. Checking only that
//     *something* decrypts would not be enough; liveness has to follow the
//     packets.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_that_forwards_only_small_messages_keeps_a_dead_link_alive() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let joiner = start("joiner").await;
    let sh = hub.attach(&host);
    let sj = hub.attach(&joiner);
    pair_over(&hub, &host, sh, &joiner, sj).await;
    let text = host.say("through the relay");
    joiner.wait_holds(text).await;

    hub.set_mode(sh, 100, Mode::SmallOnly);
    hub.set_mode(sj, 200, Mode::SmallOnly);
    let lost = host.say("never arrives");
    let arrived = wait_until(Duration::from_secs(15), || joiner.holds(lost)).await;
    let closed = hub.disconnected(sh, 100).is_some() || hub.disconnected(sj, 200).is_some();
    let switches = hub.st.lock().unwrap().switches.clone();
    eprintln!(
        "small-only relay: arrived {arrived}, disconnects {:?}, start/stop {switches:?}",
        hub.st.lock().unwrap().disconnects
    );
    assert!(!closed, "the black hole link was closed after all");
    assert!(!arrived, "the text arrived over the black hole");
    // The joiner does not look for a better link (the host still does here
    // only because its ticket has not expired).
    assert_eq!(switches.get(&sj), Some(&false), "joiner still scans");
}

// --------------------------------------------------------------------------
// 6. Reflection: one stranger, no key, no other device. It opens two links
//    to `alpha` in opposite roles and answers each of alpha's HELLOs with
//    alpha's own ephemeral key from the other link. Both links then have
//    the same shared secret and transcript, and the key alpha seals with on
//    one link is the key it opens with on the other: alpha's own AUTH,
//    copied across unchanged, carries "the member's" tags for the other
//    role (the tag does not say who made it). alpha recognizes both links
//    as its member, sends its packets there, answers its own probes (so the
//    links never look dead) and, having a link to the member, stops
//    scanning and advertising for it.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reflection_makes_a_device_recognize_its_member_on_a_strangers_links() {
    let a = start("alpha").await;
    let member = start("member").await;
    {
        let hub = Arc::new(Hub::default());
        let sa = hub.attach(&a);
        let sm = hub.attach(&member);
        pair_over(&hub, &a, sa, &member, sm).await;
    }
    // The member goes away for good; alpha looks for it over Bluetooth.
    member.node.shutdown().await;
    let (tx, mut cmds) = mpsc::unbounded_channel();
    a.ble_attach(Arc::new(Tap(tx)));

    // Link 1: the stranger connected to alpha (alpha is peripheral).
    // Link 2: alpha connected to the stranger's advertisement (alpha is
    // central).
    const L1: u32 = 1;
    const L2: u32 = 2;
    a.ble_event(BleEvent::LinkUp {
        link: L1,
        central: false,
        max_chunk: MAX_CHUNK,
    });
    a.ble_event(BleEvent::LinkUp {
        link: L2,
        central: true,
        max_chunk: MAX_CHUNK,
    });

    let other = |l: u32| if l == L1 { L2 } else { L1 };
    let mut sniff: HashMap<u32, Sniff> = HashMap::new();
    let mut hellos: HashMap<u32, Vec<u8>> = HashMap::new();
    // Per link: whether the message being sent is copied across (small
    // ones only: AUTH, PING, PONG; QUIC packets are dropped).
    let mut copying: HashMap<u32, bool> = HashMap::new();
    let mut big_messages = 0usize;
    let mut last_switch: Option<bool> = None;
    let mut disconnects = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(14);
    loop {
        let Ok(Some(cmd)) = tokio::time::timeout_at(deadline, cmds.recv()).await else {
            break;
        };
        match cmd {
            BleCommand::Start => last_switch = Some(true),
            BleCommand::Stop => last_switch = Some(false),
            BleCommand::Disconnect { link, ban } => disconnects.push((link, ban)),
            BleCommand::Send { link, data } => {
                a.ble_event(BleEvent::Sent { link, count: 1 });
                if data[0] != T_CONT {
                    let total = u16::from_be_bytes([data[1], data[2]]) as usize;
                    copying.insert(link, data[0] == T_SEALED && total <= 300);
                    if data[0] == T_SEALED && total > 300 {
                        big_messages += 1;
                    }
                }
                if let Some((T_HELLO, body)) = sniff.entry(link).or_default().push(&data) {
                    hellos.insert(link, body);
                    if hellos.len() == 2 {
                        // Answer each HELLO with alpha's key from the other
                        // link.
                        for l in [L1, L2] {
                            let h = hellos[&other(l)].clone();
                            a.ble_event(BleEvent::Chunk {
                                link: l,
                                data: frame(T_HELLO, &h),
                            });
                        }
                    }
                    continue;
                }
                if copying.get(&link) == Some(&true) {
                    a.ble_event(BleEvent::Chunk {
                        link: other(link),
                        data,
                    });
                }
            }
        }
    }
    eprintln!(
        "big sealed messages into the stranger's links: {big_messages}; \
         last start/stop: {last_switch:?}; disconnects: {disconnects:?}"
    );
    assert!(
        big_messages > 0,
        "alpha did not send packets for its member into the stranger's links"
    );
    assert!(
        disconnects.is_empty(),
        "alpha closed the stranger's links: {disconnects:?}"
    );
    assert_eq!(
        last_switch,
        Some(false),
        "alpha still scans / advertises for its member"
    );
}
