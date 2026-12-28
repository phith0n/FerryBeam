//! Security review of the Bluetooth transport (docs/architecture/bluetooth.md,
//! "Recognizing the device behind a link"):
//! the reviewer's reproductions, turned into regression tests for the
//! version 2 handshake. Each test drives real nodes through
//! `Node::ble_event` with a driver the test controls, i.e. it plays the
//! part of somebody in radio range who owns no key of the circle.
//!
//! The nodes have no IP transports and no relay: Bluetooth is the only way.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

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

// The wire format of docs/architecture/bluetooth.md, written out again here
// on purpose: these tests check what goes over the air.
const T_CONT: u8 = 0x02;
const T_HELLO: u8 = 0x10;
const T_SEALED: u8 = 0x20;
const I_AUTH: u8 = 0x11;
const VERSION: u8 = 2;
const MAX_CHUNK: u16 = 244;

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
// copies. Every chunk any side sends is recorded, as a passive listener in
// range would record it.

#[derive(Default)]
struct HubState {
    /// (side, link) -> (other side, its link).
    routes: HashMap<(usize, u32), (usize, u32)>,
    /// Messages each (side, link) sent, reassembled.
    heard: Vec<(usize, u32, u8, Vec<u8>)>,
    /// Every chunk sent.
    air: Vec<Vec<u8>>,
    sniff: HashMap<(usize, u32), Sniff>,
    /// Disconnects the cores asked for: (side, link, ban).
    disconnects: Vec<(usize, u32, bool)>,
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

    /// A link between `a` (central when `a_central`) and `b`. Like a real
    /// platform, the hub reports the link to a side before anything that
    /// arrives on it: `command` waits for the lock held here, so the first
    /// side's `HELLO` cannot overtake the second side's `LinkUp` (the core
    /// drops chunks of a link it does not know).
    fn link(&self, a: usize, la: u32, a_central: bool, b: usize, lb: u32) {
        let mut st = self.st.lock().unwrap();
        st.routes.insert((a, la), (b, lb));
        st.routes.insert((b, lb), (a, la));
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

    fn command(&self, side: usize, cmd: BleCommand) {
        match cmd {
            BleCommand::Send { link, data } => {
                let route = {
                    let mut st = self.st.lock().unwrap();
                    st.air.push(data.clone());
                    if let Some((kind, body)) =
                        st.sniff.entry((side, link)).or_default().push(&data)
                    {
                        st.heard.push((side, link, kind, body));
                    }
                    st.routes.get(&(side, link)).copied()
                };
                // The sender's own Bluetooth stack takes the chunk whatever
                // the other end then does with it.
                self.peer(side).ble_event(BleEvent::Sent { link, count: 1 });
                if let Some((to, to_link)) = route {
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
            BleCommand::Start { .. } | BleCommand::Stop => {}
        }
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
    let ticket = host
        .create_pairing_ticket(TicketKind::Text)
        .await
        .expect("ticket");
    // The link comes up while the ticket is out (as when the joiner's
    // phone finds the host after scanning the code).
    hub.link(sh, 100, false, sj, 200);
    answering(&host.node, true, joiner.pair(&ticket))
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
// 4. A removed device is told over the link it has (Bluetooth makes no
//    membership decision of its own: `docs/architecture/membership.md`): its
//    session ends with the roster that says it is out, it starts over on
//    its own, and from then on it does not recognize the device that
//    removed it: a further link is closed when nobody is recognized on it.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_is_told_and_then_recognizes_nobody() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let gone = start("gone").await;
    let sh = hub.attach(&host);
    let sg = hub.attach(&gone);
    pair_over(&hub, &host, sh, &gone, sg).await;

    host.remove_member(gone.id()).await.expect("remove");
    assert!(
        wait_until(Duration::from_secs(15), || gone.member_count() == 1).await,
        "the removed device learns that it is out"
    );
    // The roster is stored a moment before Bluetooth follows it: until the
    // link they had is closed, a new one would still be recognized.
    assert!(
        wait_until(Duration::from_secs(15), || {
            hub.disconnected(sg, 200).is_some()
        })
        .await,
        "the removed device closes the link it had"
    );
    // On its own now, it does not recognize the host on a further link:
    // whichever reaches the 10 s timeout first closes it, without a ban.
    hub.link(sh, 700, false, sg, 800);
    assert!(
        wait_until(Duration::from_secs(15), || {
            hub.disconnected(sh, 700) == Some(false) || hub.disconnected(sg, 800) == Some(false)
        })
        .await,
        "a further link is closed, without a ban"
    );
    assert_eq!(host.member_count(), 1);
}

// ==========================================================================
// Second review (handshake version 2).
//
// (Relays that stop forwarding or drop selectively are not detected any
// more: see "Limitations" in docs/architecture/bluetooth.md.)

// --------------------------------------------------------------------------
// 6. Reflection: one stranger, no key, no other device. It opens two links
//    to `alpha` in opposite roles and answers each of alpha's HELLOs with
//    alpha's own ephemeral key from the other link (then both links would
//    share keys, and alpha's own AUTH copied across would be opened).
//    alpha refuses a HELLO carrying one of its own ephemeral keys and
//    closes both links; its tags name their sender, so even
//    carried across they would not pass for the member's.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn reflection_does_not_make_a_device_recognize_its_member() {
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
    // ones only, such as AUTH; QUIC packets are dropped).
    let mut copying: HashMap<u32, bool> = HashMap::new();
    let mut big_messages = 0usize;
    // Sealed messages of any size (the first one would be alpha's AUTH).
    let mut sealed_messages = 0usize;
    let mut last_switch: Option<bool> = None;
    let mut disconnects = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(14);
    loop {
        let Ok(Some(cmd)) = tokio::time::timeout_at(deadline, cmds.recv()).await else {
            break;
        };
        match cmd {
            BleCommand::Start { .. } => last_switch = Some(true),
            BleCommand::Stop => last_switch = Some(false),
            BleCommand::Disconnect { link, ban } => disconnects.push((link, ban)),
            BleCommand::Send { link, data } => {
                a.ble_event(BleEvent::Sent { link, count: 1 });
                if data[0] != T_CONT {
                    let total = u16::from_be_bytes([data[1], data[2]]) as usize;
                    copying.insert(link, data[0] == T_SEALED && total <= 300);
                    if data[0] == T_SEALED {
                        sealed_messages += 1;
                    }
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
    assert_eq!(
        big_messages, 0,
        "alpha sent packets into the stranger's links"
    );
    // The links are closed on the reflected HELLO itself, before alpha
    // has sent anything sealed on them, not by the recognition timeout
    // some seconds later.
    assert_eq!(
        sealed_messages, 0,
        "alpha went on with the handshake on a reflected link"
    );
    for l in [L1, L2] {
        assert!(
            disconnects.contains(&(l, false)),
            "link {l} not closed: {disconnects:?}"
        );
    }
    assert_eq!(
        last_switch,
        Some(true),
        "alpha stopped looking for its member"
    );
}
