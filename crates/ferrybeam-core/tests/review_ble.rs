//! Security review of the Bluetooth transport (docs/ble-design.md 3.3):
//! reproductions written by a reviewer who did not take part in the
//! implementation. Each test drives real nodes through `Node::ble_event`
//! with a driver the test controls, i.e. it plays the part of somebody in
//! radio range who owns no key of the circle.
//!
//! The nodes have no IP transports and no relay: Bluetooth is the only way.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use ferrybeam_core::{BleCommand, BleDriver, BleEvent};
use tokio::sync::mpsc;

const PREFIX: &[u8] = b"ferrybeam/ble-link-proof/1\0";
const T_PACKET: u8 = 0x01;
const T_CONT: u8 = 0x02;
const T_HELLO: u8 = 0x10;
const T_PROOF: u8 = 0x11;
const T_INTRO: u8 = 0x12;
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

// --------------------------------------------------------------------------
// 1. Anyone who knows a device id can tell that the device is in range.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn anyone_who_knows_the_device_id_can_confirm_the_device_is_near() {
    // `alpha` has no ticket out and the "attacker" is no member: a total
    // stranger in radio range that merely knows alpha's device id (from
    // mDNS on a shared Wi-Fi, a pairing QR code, the server, a sniffed
    // QUIC handshake or INTRO, ...).
    let a = start("alpha").await;
    let (tx, mut cmds) = mpsc::unbounded_channel();
    a.ble_attach(Arc::new(Tap(tx)));

    // The stranger connects to alpha's GATT server (alpha is peripheral).
    a.ble_event(BleEvent::LinkUp {
        link: 7,
        central: false,
        max_chunk: MAX_CHUNK,
    });
    let my_nonce = [0x5a_u8; 16];
    let mut hello = vec![1u8];
    hello.extend_from_slice(&my_nonce);
    a.ble_event(BleEvent::Chunk {
        link: 7,
        data: frame(T_HELLO, &hello),
    });

    // Collect alpha's HELLO and PROOF.
    let mut sniff = Sniff::default();
    let (mut alpha_nonce, mut proof) = (None, None);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while proof.is_none() {
        let cmd = tokio::time::timeout_at(deadline, cmds.recv())
            .await
            .expect("alpha answers")
            .expect("driver alive");
        if let BleCommand::Send { link: 7, data } = cmd {
            a.ble_event(BleEvent::Sent { link: 7, count: 1 });
            match sniff.push(&data) {
                Some((T_HELLO, body)) => alpha_nonce = Some(body[1..17].to_vec()),
                Some((T_PROOF, body)) => proof = Some(body),
                _ => {}
            }
        }
    }
    let (alpha_nonce, proof) = (alpha_nonce.expect("hello first"), proof.unwrap());
    let sig = iroh::Signature::from_bytes(&proof.try_into().expect("64 bytes"));

    // The stranger checks the proof against the id it knows: it verifies.
    let mut payload = PREFIX.to_vec();
    payload.extend_from_slice(&my_nonce);
    payload.extend_from_slice(&alpha_nonce);
    payload.push(2); // alpha is the peripheral on this link
    let alpha_key = a.id().to_public().unwrap();
    assert!(
        alpha_key.verify(&payload, &sig).is_ok(),
        "a stranger without any ticket or membership gets a proof that \
         identifies alpha"
    );
    // ...and it does not verify for any other device: a positive
    // identification, not just "some FerryBeam device".
    let other = start("other").await;
    assert!(other
        .id()
        .to_public()
        .unwrap()
        .verify(&payload, &sig)
        .is_err());
    assert_eq!(a.member_count(), 1);
}

// --------------------------------------------------------------------------
// A radio the test controls: links between nodes whose chunks the test
// copies (and can drop). Every chunk any side sends is recorded, as a
// passive listener in range would record it.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Pass,
    Drop,
}

#[derive(Default)]
struct HubState {
    /// (side, link) -> (other side, its link).
    routes: HashMap<(usize, u32), (usize, u32)>,
    /// Per sending (side, link).
    mode: HashMap<(usize, u32), Mode>,
    /// Messages each (side, link) sent, reassembled.
    heard: Vec<(usize, u32, u8, Vec<u8>)>,
    sniff: HashMap<(usize, u32), Sniff>,
    /// Chunks of QUIC packets each (side, link) was handed.
    packet_chunks: HashMap<(usize, u32), usize>,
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

    fn cut(&self, side: usize, link: u32) {
        let other = {
            let mut st = self.st.lock().unwrap();
            let other = st.routes.remove(&(side, link));
            if let Some(o) = other {
                st.routes.remove(&o);
            }
            other
        };
        self.peer(side).ble_event(BleEvent::LinkDown { link });
        if let Some((os, ol)) = other {
            self.peer(os).ble_event(BleEvent::LinkDown { link: ol });
        }
    }

    fn command(&self, side: usize, cmd: BleCommand) {
        match cmd {
            BleCommand::Send { link, data } => {
                let (route, mode) = {
                    let mut st = self.st.lock().unwrap();
                    if data.first() == Some(&T_PACKET) {
                        *st.packet_chunks.entry((side, link)).or_default() += 1;
                    }
                    if let Some((kind, body)) =
                        st.sniff.entry((side, link)).or_default().push(&data)
                    {
                        st.heard.push((side, link, kind, body));
                    }
                    (
                        st.routes.get(&(side, link)).copied(),
                        st.mode.get(&(side, link)).copied(),
                    )
                };
                // The sender's own Bluetooth stack takes the chunk whatever
                // the other end then does with it.
                self.peer(side).ble_event(BleEvent::Sent { link, count: 1 });
                if let (Some((to, to_link)), Some(Mode::Pass)) = (route, mode) {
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
            BleCommand::Start | BleCommand::Stop => {}
        }
    }

    fn heard(&self, side: usize, kind: u8) -> Vec<Vec<u8>> {
        self.st
            .lock()
            .unwrap()
            .heard
            .iter()
            .filter(|(s, _, k, _)| *s == side && *k == kind)
            .map(|(_, _, _, b)| b.clone())
            .collect()
    }

    fn packet_chunks(&self, side: usize, link: u32) -> usize {
        self.st
            .lock()
            .unwrap()
            .packet_chunks
            .get(&(side, link))
            .copied()
            .unwrap_or(0)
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
// 2. A third party that holds no key relays the handshake and becomes the
//    Bluetooth path between two devices; a passive listener learns the
//    joiner's device id from INTRO.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_without_keys_carries_the_traffic_and_hears_the_joiner_id() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let joiner = start("joiner").await;
    let sh = hub.attach(&host);
    let sj = hub.attach(&joiner);

    // The "link" is in fact two: host <-> mallory (mallory as central) and
    // mallory (as peripheral, advertising the FerryBeam service) <-> joiner.
    // Mallory copies chunks across and holds no key; roles line up so the
    // role byte in the proofs does not stop it.
    pair_over(&hub, &host, sh, &joiner, sj).await;

    // INTRO went over the air in the clear: anyone listening now knows the
    // new device's id, and with it can recognize the device later
    // (test 1).
    let intros = hub.heard(sj, T_INTRO);
    assert_eq!(intros, vec![joiner.id().as_bytes().to_vec()]);

    // Member traffic keeps flowing through mallory: the links were
    // recognized as each other's, though neither end talks to the other
    // directly. (Contents stay protected by QUIC.)
    let text = host.say("through mallory");
    joiner.wait_holds(text).await;
    assert!(hub.packet_chunks(sh, 100) > 0);
    assert_eq!(hub.disconnected(sh, 100), None);
    assert_eq!(hub.disconnected(sj, 200), None);
}

// --------------------------------------------------------------------------
// 3. A recognized link that silently drops everything is never noticed:
//    while it exists it draws the packets, and a good link next to it sits
//    idle.

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_that_stops_forwarding_keeps_the_path_dead() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let joiner = start("joiner").await;
    let sh = hub.attach(&host);
    let sj = hub.attach(&joiner);
    // Mallory's relayed links (100 / 200) come first: pairing runs over
    // them as in test 2.
    pair_over(&hub, &host, sh, &joiner, sj).await;

    // Now the two devices also find each other directly: a good link.
    hub.link(sh, 300, false, sj, 400);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let text = host.say("both links up");
    joiner.wait_holds(text).await;

    // Mallory stops forwarding (in both directions) but stays connected.
    hub.set_mode(sh, 100, Mode::Drop);
    hub.set_mode(sj, 200, Mode::Drop);
    let before_bad = hub.packet_chunks(sh, 100);
    let before_good = hub.packet_chunks(sh, 300);

    let lost = host.say("this one should arrive over the good link");
    let arrived = wait_until(Duration::from_secs(20), || joiner.holds(lost)).await;
    let bad = hub.packet_chunks(sh, 100) - before_bad;
    let good = hub.packet_chunks(sh, 300) - before_good;
    eprintln!("packet chunks host sent: into mallory's link {bad}, into the good link {good}");
    // The black hole is never dropped (it was recognized; there is no
    // check that a recognized link delivers anything), and it takes the
    // traffic: nothing arrives although a working link is right there.
    assert_eq!(hub.disconnected(sh, 100), None, "black hole link closed");
    assert_eq!(hub.disconnected(sj, 200), None, "black hole link closed");
    assert!(bad > 0);
    assert!(
        !arrived,
        "text arrived over the good link ({bad} vs {good})"
    );

    // Once mallory lets go, the good link carries it.
    hub.cut(sh, 100);
    joiner.wait_holds(lost).await;
}

// --------------------------------------------------------------------------
// 4. A removed device is not recognized again on a new link (property
//    holds). But a link recognized through INTRO survives the removal of
//    its device for the rest of the INTRO grace period (minor: QUIC and
//    the upper layer still refuse it).

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_does_not_get_its_link_back() {
    let hub = Arc::new(Hub::default());
    let host = start("host").await;
    let gone = start("gone").await;
    let sh = hub.attach(&host);
    let sg = hub.attach(&gone);
    pair_over(&hub, &host, sh, &gone, sg).await;

    host.remove_member(gone.id()).await.expect("remove");
    // The link it paired over was recognized through INTRO: it is kept
    // (as "a device still pairing") although the device was just removed.
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(
        hub.disconnected(sh, 100),
        None,
        "the INTRO link of the removed device was closed right away"
    );
    hub.cut(sh, 100);
    // It comes back in range and links again: refused, with a ban.
    hub.link(sh, 500, false, sg, 600);
    assert!(
        wait_until(Duration::from_secs(15), || hub.disconnected(sh, 500)
            == Some(true))
        .await,
        "the removed device's new link is refused with a ban"
    );
    assert_eq!(hub.packet_chunks(sh, 500), 0, "host sent it packets");
}
