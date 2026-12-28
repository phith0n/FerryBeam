//! Integration tests: Bluetooth as the only way between devices. A radio in
//! memory stands in for the platforms: it links nodes that are "in range"
//! when one of them scans and the other advertises (a `Start` advertises;
//! `Start { scan: true }` also scans), carries chunks at about 100 KB/s, and
//! can cut links. As the contract asks (docs/architecture/bluetooth.md,
//! section 8.3), a side whose core closed a link it had made does not connect
//! to that device for 30 s. Like Android and the Apple platforms it answers every
//! `Start` with the adapter's state (`Adapter { on: true }` while Bluetooth
//! is usable). The nodes have no IP transports and no relay.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use common::*;
use ferrybeam_core::{
    BleCommand, BleDriver, BleEvent, ConnState, ErrorCode, Event, FileState, SendTo,
};
use tokio::sync::mpsc;

/// Bytes per second a link carries in each direction (unless the test sets
/// another rate).
const RATE: f64 = 100_000.0;
const MAX_CHUNK: u16 = 244;
/// How far behind its clock a link may fall and catch up at full speed.
const BURST: Duration = Duration::from_millis(30);
/// How long a side does not connect to a device after its core closed a link
/// it had made to it.
const BACKOFF: Duration = Duration::from_secs(30);

struct Side {
    /// Advertising (told to start).
    started: bool,
    /// Scanning and connecting to what it finds.
    scanning: bool,
    events: Option<mpsc::UnboundedSender<BleEvent>>,
    /// Sides this one refused to link with again (`Disconnect{ban}`).
    banned: HashSet<usize>,
    /// Sides this one does not connect to until then (`BACKOFF`).
    backoff: HashMap<usize, Instant>,
    /// Bluetooth is usable (not switched off).
    adapter: bool,
}

struct Active {
    sides: (usize, usize),
    ids: (u32, u32),
    alive: Arc<AtomicBool>,
    /// `sides.1` forgot the link but could not close it.
    forgotten: bool,
    /// Chunks sent by `sides.0` (and by `sides.1`) are confirmed but never
    /// delivered (a path that works one way only, for a while).
    mute: (Arc<AtomicBool>, Arc<AtomicBool>),
    /// Chunks from `sides.0` to `sides.1`, and back.
    pipes: (
        mpsc::UnboundedSender<Vec<u8>>,
        mpsc::UnboundedSender<Vec<u8>>,
    ),
}

#[derive(Default)]
struct State {
    sides: Vec<Side>,
    links: Vec<Active>,
    in_range: HashSet<(usize, usize)>,
    /// Directions `(from, to)` whose chunks are lost on every link.
    muted: HashSet<(usize, usize)>,
    next_link: u32,
    /// What the platform tells the peripheral side of a new link its
    /// largest chunk is (Android as peripheral says 20 whatever the MTU).
    peripheral_reports: Option<u16>,
    /// Largest chunk each side handed over.
    largest_sent: HashMap<usize, usize>,
    /// A side that starts again advertises under a new address, so a side
    /// already linked to it that is scanning links to it once more (what
    /// Windows and the phones do).
    new_address_on_start: bool,
    /// See [`Radio::peripherals_cannot_close`].
    peripherals_cannot_close: bool,
    /// Every `Disconnect`: (side, link, ban).
    disconnects: Vec<(usize, u32, bool)>,
    /// Links made per pair of sides (smaller side first).
    links_made: HashMap<(usize, usize), usize>,
    /// Bytes per second of new links (`None`: `RATE`).
    rate: Option<f64>,
    /// Every `Start` and `Stop`: (side, `Some(scan)` for a start, when).
    switches: Vec<(usize, Option<bool>, Instant)>,
    /// Bytes carried so far, over all links.
    carried: Arc<AtomicU64>,
}

#[derive(Default)]
struct Radio {
    st: Mutex<State>,
}

struct Driver {
    radio: Arc<Radio>,
    side: usize,
}

impl BleDriver for Driver {
    fn command(&self, cmd: BleCommand) {
        self.radio.command(self.side, cmd);
    }
}

impl Radio {
    /// Connects a node to the radio; returns its side number.
    fn attach(self: &Arc<Self>, peer: &Arc<Peer>) -> usize {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let side = {
            let mut st = self.st.lock().unwrap();
            st.sides.push(Side {
                started: false,
                scanning: false,
                events: Some(tx),
                banned: HashSet::new(),
                backoff: HashMap::new(),
                adapter: true,
            });
            st.sides.len() - 1
        };
        let p = peer.clone();
        tokio::spawn(async move {
            while let Some(ev) = rx.recv().await {
                p.ble_event(ev);
            }
        });
        peer.ble_attach(Arc::new(Driver {
            radio: self.clone(),
            side,
        }));
        side
    }

    /// Puts two sides in range of each other, or out of it (their links
    /// are cut).
    fn set_range(&self, a: usize, b: usize, on: bool) {
        let mut st = self.st.lock().unwrap();
        let key = (a.min(b), a.max(b));
        if on {
            st.in_range.insert(key);
        } else {
            st.in_range.remove(&key);
            let gone: Vec<usize> = (0..st.links.len())
                .filter(|i| {
                    let (x, y) = st.links[*i].sides;
                    (x.min(y), x.max(y)) == key
                })
                .collect();
            for i in gone.into_iter().rev() {
                Self::teardown(&mut st, i);
            }
        }
        Self::link_all(&mut st);
    }

    /// Puts two sides in range of each other if `side` is not scanning
    /// right now; returns whether it did.
    fn set_range_while_not_scanning(&self, side: usize, other: usize) -> bool {
        let mut st = self.st.lock().unwrap();
        if st.sides[side].scanning {
            return false;
        }
        st.in_range.insert((side.min(other), side.max(other)));
        Self::link_all(&mut st);
        true
    }

    /// Every `Start` and `Stop` `side` was told: `Some(scan)` for a start.
    fn switches(&self, side: usize) -> Vec<Option<bool>> {
        self.timed_switches(side)
            .into_iter()
            .map(|(sw, _)| sw)
            .collect()
    }

    /// [`Self::switches`] with the time each came.
    fn timed_switches(&self, side: usize) -> Vec<(Option<bool>, Instant)> {
        let st = self.st.lock().unwrap();
        st.switches
            .iter()
            .filter(|(s, _, _)| *s == side)
            .map(|(_, sw, at)| (*sw, *at))
            .collect()
    }

    /// Switches `side`'s Bluetooth off (its links go, then it reports
    /// `Adapter { on: false }`) or on again (it reports `Adapter { on: true }`
    /// and goes on as it was last told).
    fn set_adapter(&self, side: usize, on: bool) {
        let mut st = self.st.lock().unwrap();
        st.sides[side].adapter = on;
        if !on {
            let gone: Vec<usize> = (0..st.links.len())
                .filter(|i| st.links[*i].sides.0 == side || st.links[*i].sides.1 == side)
                .collect();
            for i in gone.into_iter().rev() {
                Self::teardown(&mut st, i);
            }
        }
        if let Some(tx) = &st.sides[side].events {
            let _ = tx.send(BleEvent::Adapter { on });
        }
        Self::link_all(&mut st);
    }

    /// Loses (or delivers again) everything `from` sends to `to`, on the
    /// links there are and on new ones; the platform still reports `Sent`.
    fn set_muted(&self, from: usize, to: usize, on: bool) {
        let mut st = self.st.lock().unwrap();
        if on {
            st.muted.insert((from, to));
        } else {
            st.muted.remove(&(from, to));
        }
        for l in &st.links {
            if l.sides == (from, to) {
                l.mute.0.store(on, Ordering::SeqCst);
            } else if l.sides == (to, from) {
                l.mute.1.store(on, Ordering::SeqCst);
            }
        }
    }

    /// Every `Disconnect` so far: (side, link, ban).
    fn disconnects(&self) -> Vec<(usize, u32, bool)> {
        self.st.lock().unwrap().disconnects.clone()
    }

    /// The central side of each link between two sides.
    fn centrals(&self, a: usize, b: usize) -> Vec<usize> {
        let st = self.st.lock().unwrap();
        st.links
            .iter()
            .filter(|l| l.sides == (a, b) || l.sides == (b, a))
            .map(|l| l.sides.0)
            .collect()
    }

    /// See `State::new_address_on_start`.
    fn new_address_on_start(&self) {
        self.st.lock().unwrap().new_address_on_start = true;
    }

    /// A side that closes a link the other one made only forgets it; the link
    /// stays up until its central closes it (Windows and the Apple platforms).
    fn peripherals_cannot_close(&self) {
        self.st.lock().unwrap().peripherals_cannot_close = true;
    }

    /// New links carry this many bytes per second.
    fn set_rate(&self, rate: f64) {
        self.st.lock().unwrap().rate = Some(rate);
    }

    fn carried(&self) -> u64 {
        self.st.lock().unwrap().carried.load(Ordering::Relaxed)
    }

    fn links_made(&self, a: usize, b: usize) -> usize {
        let st = self.st.lock().unwrap();
        st.links_made
            .get(&(a.min(b), a.max(b)))
            .copied()
            .unwrap_or(0)
    }

    /// From now on the peripheral side of new links is told this chunk
    /// size.
    fn peripheral_reports(&self, max_chunk: u16) {
        self.st.lock().unwrap().peripheral_reports = Some(max_chunk);
    }

    fn largest_sent(&self, side: usize) -> usize {
        self.st
            .lock()
            .unwrap()
            .largest_sent
            .get(&side)
            .copied()
            .unwrap_or(0)
    }

    fn link_count(&self, a: usize, b: usize) -> usize {
        let key = (a.min(b), a.max(b));
        let st = self.st.lock().unwrap();
        st.links
            .iter()
            .filter(|l| (l.sides.0.min(l.sides.1), l.sides.0.max(l.sides.1)) == key)
            .count()
    }

    fn command(self: &Arc<Self>, side: usize, cmd: BleCommand) {
        let mut st = self.st.lock().unwrap();
        match cmd {
            BleCommand::Start { scan } => {
                st.switches.push((side, Some(scan), Instant::now()));
                let was = st.sides[side].started;
                st.sides[side].started = true;
                st.sides[side].scanning = scan;
                // Every `Start` is answered with the adapter's state, as on
                // Android and the Apple platforms.
                let on = st.sides[side].adapter;
                if let Some(tx) = &st.sides[side].events {
                    let _ = tx.send(BleEvent::Adapter { on });
                }
                if !was && st.new_address_on_start {
                    let others: Vec<usize> = (0..st.sides.len())
                        .filter(|o| {
                            *o != side
                                && st.sides[*o].scanning
                                && st.in_range.contains(&(side.min(*o), side.max(*o)))
                                && st
                                    .links
                                    .iter()
                                    .any(|l| l.sides == (side, *o) || l.sides == (*o, side))
                        })
                        .collect();
                    for o in others {
                        Self::link(&mut st, o, side);
                    }
                }
            }
            BleCommand::Stop => {
                st.switches.push((side, None, Instant::now()));
                st.sides[side].started = false;
                st.sides[side].scanning = false;
            }
            BleCommand::Send { link, data } => {
                assert!(data.len() <= MAX_CHUNK as usize, "chunk too large");
                let largest = st.largest_sent.entry(side).or_default();
                *largest = (*largest).max(data.len());
                for l in &st.links {
                    if l.sides.0 == side && l.ids.0 == link {
                        let _ = l.pipes.0.send(data);
                        return;
                    }
                    if l.sides.1 == side && l.ids.1 == link {
                        let _ = l.pipes.1.send(data);
                        return;
                    }
                }
            }
            BleCommand::Disconnect { link, ban } => {
                st.disconnects.push((side, link, ban));
                let found = st.links.iter().position(|l| {
                    (l.sides.0 == side && l.ids.0 == link) || (l.sides.1 == side && l.ids.1 == link)
                });
                if let Some(i) = found {
                    let (a, b) = st.links[i].sides;
                    let other = if a == side { b } else { a };
                    if ban {
                        st.sides[side].banned.insert(other);
                    }
                    if a == side {
                        st.sides[side]
                            .backoff
                            .insert(other, Instant::now() + BACKOFF);
                        // Scanning goes on: what is in range is found again
                        // as soon as the time is over.
                        let radio = self.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(BACKOFF).await;
                            Self::link_all(&mut radio.st.lock().unwrap());
                        });
                    } else if st.peripherals_cannot_close && !ban {
                        st.links[i].forgotten = true;
                        if let Some(tx) = &st.sides[side].events {
                            let _ = tx.send(BleEvent::LinkDown { link });
                        }
                        return;
                    }
                    Self::teardown(&mut st, i);
                }
            }
        }
        Self::link_all(&mut st);
    }

    fn teardown(st: &mut State, i: usize) {
        let l = st.links.remove(i);
        l.alive.store(false, Ordering::SeqCst);
        for (side, id) in [(l.sides.0, l.ids.0), (l.sides.1, l.ids.1)] {
            if let Some(tx) = &st.sides[side].events {
                let _ = tx.send(BleEvent::LinkDown { link: id });
            }
        }
    }

    /// Links every pair in range where one side scans and the other
    /// advertises; the scanning side is the central, unless it is leaving
    /// the other one alone for now.
    fn link_all(st: &mut State) {
        let pairs: Vec<(usize, usize)> = st.in_range.iter().copied().collect();
        for (a, b) in pairs {
            let finds = |x: usize, y: usize| {
                st.sides[x].scanning
                    && st.sides[y].started
                    && st.sides[x].adapter
                    && st.sides[y].adapter
                    && st.sides[x]
                        .backoff
                        .get(&y)
                        .is_none_or(|until| *until <= Instant::now())
                    && !st.links.iter().any(|l| l.sides == (x, y))
            };
            let (a, b, both) = match (finds(a, b), finds(b, a)) {
                (true, both) => (a, b, both),
                (false, true) => (b, a, false),
                (false, false) => continue,
            };
            let ready = !st.sides[a].banned.contains(&b)
                && !st.sides[b].banned.contains(&a)
                && !st
                    .links
                    .iter()
                    .any(|l| !l.forgotten && (l.sides == (a, b) || l.sides == (b, a)));
            if !ready {
                continue;
            }
            Self::link(st, a, b);
            if st.new_address_on_start && both {
                // Both scan and advertise: each connects to the other.
                Self::link(st, b, a);
            }
        }
    }

    fn link(st: &mut State, a: usize, b: usize) {
        *st.links_made.entry((a.min(b), a.max(b))).or_default() += 1;
        let (ida, idb) = (st.next_link, st.next_link + 1);
        st.next_link += 2;
        let alive = Arc::new(AtomicBool::new(true));
        let mute = (
            Arc::new(AtomicBool::new(st.muted.contains(&(a, b)))),
            Arc::new(AtomicBool::new(st.muted.contains(&(b, a)))),
        );
        let (ea, eb) = (
            st.sides[a].events.clone().unwrap(),
            st.sides[b].events.clone().unwrap(),
        );
        let _ = ea.send(BleEvent::LinkUp {
            link: ida,
            central: true,
            max_chunk: MAX_CHUNK,
        });
        let _ = eb.send(BleEvent::LinkUp {
            link: idb,
            central: false,
            max_chunk: st.peripheral_reports.unwrap_or(MAX_CHUNK),
        });
        let rate = st.rate.unwrap_or(RATE);
        let ab = pipe(
            rate,
            st.carried.clone(),
            alive.clone(),
            mute.0.clone(),
            ea.clone(),
            ida,
            eb.clone(),
            idb,
        );
        let ba = pipe(
            rate,
            st.carried.clone(),
            alive.clone(),
            mute.1.clone(),
            eb,
            idb,
            ea,
            ida,
        );
        st.links.push(Active {
            sides: (a, b),
            ids: (ida, idb),
            alive,
            forgotten: false,
            mute,
            pipes: (ab, ba),
        });
    }
}

/// One direction of a link: delivers chunks at `rate` and confirms them to
/// the sender.
#[allow(clippy::too_many_arguments)]
fn pipe(
    rate: f64,
    carried: Arc<AtomicU64>,
    alive: Arc<AtomicBool>,
    mute: Arc<AtomicBool>,
    from: mpsc::UnboundedSender<BleEvent>,
    from_link: u32,
    to: mpsc::UnboundedSender<BleEvent>,
    to_link: u32,
) -> mpsc::UnboundedSender<Vec<u8>> {
    let (tx, mut rx) = mpsc::unbounded_channel::<Vec<u8>>();
    tokio::spawn(async move {
        let mut next = tokio::time::Instant::now();
        loop {
            // Paced against a running clock that may lag behind by a few
            // tens of milliseconds, so a sleep that overshoots (coarse
            // timers on Windows) is made up for by the next chunks.
            let data = match rx.try_recv() {
                Ok(data) => data,
                Err(mpsc::error::TryRecvError::Empty) => match rx.recv().await {
                    Some(data) => {
                        next = next.max(tokio::time::Instant::now() - BURST);
                        data
                    }
                    None => return,
                },
                Err(mpsc::error::TryRecvError::Disconnected) => return,
            };
            next += Duration::from_secs_f64(data.len() as f64 / rate);
            if next > tokio::time::Instant::now() + Duration::from_millis(5) {
                tokio::time::sleep_until(next).await;
            }
            if !alive.load(Ordering::SeqCst) {
                return;
            }
            carried.fetch_add(data.len() as u64, Ordering::Relaxed);
            let _ = from.send(BleEvent::Sent {
                link: from_link,
                count: 1,
            });
            if mute.load(Ordering::SeqCst) {
                continue;
            }
            let _ = to.send(BleEvent::Chunk {
                link: to_link,
                data,
            });
        }
    });
    tx
}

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

/// Gives `host` (side `at`) a second device over the same radio, which
/// stays in range of `host` only: `host` has a group, so it asks its user
/// before a text code lets another device in. Keep the returned device
/// alive.
async fn with_group(radio: &Arc<Radio>, host: &Arc<Peer>, at: usize) -> Arc<Peer> {
    let other = Arc::new(Peer::start("omega", host.opts.clone()).await);
    let side = radio.attach(&other);
    radio.set_range(at, side, true);
    pair(host, &other).await;
    other
}

/// Two nodes in range of each other, paired over Bluetooth.
async fn paired_pair() -> (Arc<Radio>, Arc<Peer>, Arc<Peer>, usize, usize) {
    paired_pair_with(opts()).await
}

async fn paired_pair_with(opts: Opts) -> (Arc<Radio>, Arc<Peer>, Arc<Peer>, usize, usize) {
    let radio = Arc::new(Radio::default());
    let a = Arc::new(Peer::start("alpha", opts.clone()).await);
    let b = Arc::new(Peer::start("beta", opts).await);
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    radio.set_range(sa, sb, true);
    pair(&a, &b).await;
    (radio, a, b, sa, sb)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_texts_and_a_file_over_bluetooth_alone() {
    let (_radio, a, b, _, _) = paired_pair().await;
    // A session over Bluetooth is its own kind of connection.
    assert!(
        wait_until(LONG, || a.peer_state(&b) == ConnState::Bluetooth
            && b.peer_state(&a) == ConnState::Bluetooth)
        .await
    );

    let hello = a.say("hello over bluetooth");
    b.wait_holds(hello).await;
    let back = b.say("and back");
    a.wait_holds(back).await;

    let src = b.outside().join("photo.jpg");
    make_file(&src, 300 * KB, 7);
    let ids = b.send_files(vec![src.clone()], SendTo::All).await.unwrap();
    a.wait_file(ids[0], FileState::Done).await;
    let got = a.file(ids[0]).local_path.unwrap();
    assert_eq!(hash(&got), hash(&src));
    assert_eq!(a.file(ids[0]).done_path, Some(ConnState::Bluetooth));
}

/// Over Bluetooth alone, a device that has a group uses the code of one
/// that is on its own: that one is in the group afterwards, and knows the
/// other members too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_with_a_group_takes_in_the_one_whose_code_it_used_over_bluetooth() {
    let (radio, a, _b, sa, _) = paired_pair().await;
    let lonely = start("gamma").await;
    let sl = radio.attach(&lonely);
    radio.set_range(sa, sl, true);

    let ticket = lonely.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    a.pair(&ticket).await.expect("pairing succeeds");
    synced(&[&a, &lonely]).await;
    assert_eq!(lonely.member_count(), 3);
    assert!(wait_until(LONG, || lonely.peer_state(&a) == ConnState::Bluetooth).await);
    let hello = lonely.say("hello from the new one");
    a.wait_holds(hello).await;
}

/// A device that was removed comes back with one new pairing over
/// Bluetooth alone, as it does over a network: the device whose code it
/// used keeps the link it introduced itself on (it once dropped such a
/// link at once, and the pairing hung until it timed out).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_pairs_again_over_bluetooth() {
    let (radio, a, b, _, _) = paired_pair().await;
    a.remove_member(b.id()).await.unwrap();
    assert!(wait_until(LONG, || a.member_count() == 1).await);
    // Should beta not have heard of it over Bluetooth yet, leaving stands
    // in for learning it.
    b.node.leave_circle().await.unwrap();
    assert!(wait_until(LONG, || b.member_count() == 1).await);

    // About the speed of a phone and a Mac: the pairing spans several of
    // the periodic checks that dropped the link.
    radio.set_rate(8_000.0);
    let ticket = a.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    tokio::time::timeout(LONG, b.pair(&ticket))
        .await
        .expect("the pairing ends in time")
        .expect("pairing succeeds");
    synced(&[&a, &b]).await;
    assert_eq!(a.member_count(), 2);
    assert_eq!(b.member_count(), 2);
    let hello = b.say("back over bluetooth");
    a.wait_holds(hello).await;
}

/// A device removed while Bluetooth is the only way between the two learns
/// that it is out, as it would over a network: the device that removed it
/// recognizes it on a new link just so that its connection is refused with
/// the removal. Nothing else reaches it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_removed_over_bluetooth_alone_learns_it() {
    let (radio, a, b, sa, _) = paired_pair().await;
    // Alpha keeps Bluetooth on after the removal: it has another device,
    // which is away.
    let omega = with_group(&radio, &a, sa).await;
    synced(&[&a, &b]).await;
    omega.node.shutdown().await;
    let mut b_events = b.events();
    a.remove_member(b.id()).await.unwrap();
    assert!(wait_until(LONG, || a.member_count() == 2).await);
    wait_event(&mut b_events, LONG, |e| match e {
        Event::Error { code, .. } if *code == ErrorCode::RemovedFromCircle => Some(()),
        _ => None,
    })
    .await
    .expect("the removed device is told");
    assert_eq!(b.member_count(), 1);
    let after = a.say("not for beta any more");
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!b.item_ids().contains(&after));
}

/// A removed device that does not know it yet (Bluetooth only) uses the
/// code of the device that removed it, which has other devices: it is shown
/// the removal, and pairs again at once. (It once got "both devices belong
/// to other devices", or a pairing that left the two disagreeing.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_that_does_not_know_it_pairs_again_over_bluetooth() {
    let (radio, a, b, sa, _) = paired_pair().await;
    let _omega = with_group(&radio, &a, sa).await;
    synced(&[&a, &b]).await;
    a.remove_member(b.id()).await.unwrap();
    assert!(wait_until(LONG, || a.member_count() == 2).await);

    let ticket = a.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    tokio::time::timeout(LONG, b.pair(&ticket))
        .await
        .expect("the pairing ends in time")
        .expect("pairing succeeds");
    synced(&[&a, &b]).await;
    assert_eq!(a.member_count(), 3);
    assert_eq!(b.member_count(), 3);
    let hello = b.say("back over bluetooth");
    a.wait_holds(hello).await;
}

/// The user is asked once per file: a yes given while the file was held
/// on Bluetooth also holds when the connection (or only the sender) moves
/// to the relay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_yes_holds_for_every_slow_line() {
    let limit = Arc::new(std::sync::atomic::AtomicU64::new(256 * KB as u64));
    let (_radio, a, b, _, _) = paired_pair_with(
        Opts {
            ble: true,
            no_ip: true,
            confirm_threshold: Some(256 * KB as u64),
            // The `Default` policy, with no relay to talk to.
            relay: Some(iroh::RelayMap::empty()),
            ..Opts::default()
        }
        .send_limit(&limit),
    )
    .await;
    let src = b.outside().join("large.bin");
    let size = 640 * KB;
    make_file(&src, size, 12);
    let mut events = a.events();
    let id = b.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    assert!(
        wait_until(LONG, || {
            a.file_state(id) == Some(FileState::NeedRelayConfirm)
                && a.file(id).path == ConnState::Bluetooth
        })
        .await
    );
    a.node.confirm_relay(id, true).unwrap();
    // The sender serves up to the limit, then the connection moves to the
    // relay, as both ends see it.
    assert!(wait_until(LONG, || b.debug_bytes_served() >= 256 * KB as u64).await);
    // (Events of the first question are behind us.)
    while events.try_recv().is_some() {}
    a.debug_set_path_override(Some(ConnState::Relay));
    b.debug_set_path_override(Some(ConnState::Relay));
    limit.store(u64::MAX, std::sync::atomic::Ordering::Relaxed);
    a.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&a.file(id).local_path.unwrap()), hash(&src));
    let asked_again = wait_event(&mut events, Duration::from_millis(200), |ev| {
        matches!(ev, Event::RelayConfirmNeeded { item, .. } if *item == id).then_some(())
    })
    .await;
    assert!(asked_again.is_none(), "asked once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_resumes_after_the_link_was_cut() {
    let (radio, a, b, sa, sb) = paired_pair().await;
    let src = b.outside().join("video.bin");
    // Progress is reported in 256 KB steps; the cut comes at the first one,
    // with enough of the file left that it cannot be in flight already.
    let size = 640 * KB;
    make_file(&src, size, 8);
    let id = b.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];

    // Cut the link half way.
    assert!(wait_until(LONG, || a.bytes_done(id) > 0).await);
    radio.set_range(sa, sb, false);
    let at_cut = a.bytes_done(id);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_ne!(a.file_state(id), Some(FileState::Done));
    assert!(a.bytes_done(id) < size as u64, "{at_cut}");

    // Back in range: a new link, and the file completes.
    radio.set_range(sa, sb, true);
    a.wait_file(id, FileState::Done).await;
    let got = a.file(id).local_path.unwrap();
    assert_eq!(hash(&got), hash(&src));
    assert_eq!(radio.link_count(sa, sb), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_and_the_first_session_need_no_more_than_two_links() {
    let radio = Arc::new(Radio::default());
    radio.new_address_on_start();
    let a = start("alpha").await;
    let b = start("beta").await;
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    // The host has a device already, so its user is asked.
    let _omega = with_group(&radio, &a, sa).await;
    // Slow enough that the first session comes up a second or so after the
    // pairing, as on real devices.
    radio.set_rate(5_000.0);
    radio.set_range(sa, sb, true);
    // The user takes two seconds to accept: the ticket is used up meanwhile
    // and the joiner is not a member yet.
    let ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut events = a.events();
    let host = async {
        let id = wait_event(&mut events, LONG, |e| match e {
            ferrybeam_core::Event::PairingRequest { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .await
        .expect("a request");
        tokio::time::sleep(Duration::from_secs(2)).await;
        a.respond_pairing_wait(id, true).await
    };
    let (joined, answered) = tokio::join!(b.pair(&ticket), host);
    joined.expect("joins");
    answered.expect("confirmed");
    synced(&[&a, &b]).await;
    let text = a.say("settled");
    b.wait_holds(text).await;
    // Give a late stop / start a chance to show.
    tokio::time::sleep(Duration::from_secs(3)).await;
    let made = radio.links_made(sa, sb);
    assert!(made <= 2, "{made} links made");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn of_two_links_built_at_once_both_sides_keep_the_same_one() {
    let radio = Arc::new(Radio::default());
    // Both scan and advertise: each connects to the other at once.
    radio.new_address_on_start();
    let a = start("alpha").await;
    let b = start("beta").await;
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    radio.set_range(sa, sb, true);
    pair(&a, &b).await;
    assert!(
        wait_until(Duration::from_secs(5), || radio.link_count(sa, sb) == 1).await,
        "{} links left",
        radio.link_count(sa, sb)
    );
    // The one left has the device with the smaller id as its central; the
    // other was closed without a ban.
    let smaller = if a.id() < b.id() { sa } else { sb };
    assert_eq!(radio.centrals(sa, sb), vec![smaller]);
    let closed = radio.disconnects();
    assert!(
        !closed.is_empty() && closed.iter().all(|(_, _, ban)| !ban),
        "{closed:?}"
    );
    assert_eq!(radio.links_made(sa, sb), 2);

    let src = b.outside().join("doc.pdf");
    make_file(&src, 300 * KB, 11);
    let id = b.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];
    a.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&a.file(id).local_path.unwrap()), hash(&src));
    assert_eq!(radio.link_count(sa, sb), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_side_told_a_small_chunk_size_uses_the_one_its_peer_reports() {
    let radio = Arc::new(Radio::default());
    radio.peripheral_reports(20);
    let a = start("alpha").await;
    let b = start("beta").await;
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    radio.set_range(sa, sb, true);
    pair(&a, &b).await;
    // `beta` is the peripheral (told 20); after the HELLOs it sends chunks
    // of the size `alpha` reported.
    let text = b.say("large chunks");
    a.wait_holds(text).await;
    assert_eq!(radio.largest_sent(sb), MAX_CHUNK as usize);
}

/// Neither recognizes the other: the one that shows no code closes its links
/// after the recognition timeout, without a ban, and connects again only
/// after the back-off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_strangers_link_is_closed_and_made_again_only_after_the_back_off() {
    // `alpha` has a member that is away, so it looks for it over
    // Bluetooth; the stranger is busy pairing a device of its own.
    let (radio, a, b, sa, sb) = paired_pair().await;
    b.node.shutdown().await;
    radio.set_range(sa, sb, false);
    let stranger = start("stranger").await;
    let ss = radio.attach(&stranger);
    let _ticket = stranger
        .create_pairing_ticket(TicketKind::Text)
        .await
        .unwrap();
    // Each connects to the other. The stranger shows a code, so it keeps
    // both links; it goes on holding the one it made, which `alpha` can only
    // forget.
    radio.new_address_on_start();
    radio.peripherals_cannot_close();
    radio.set_range(sa, ss, true);
    wait_both_connected(&radio, sa, ss).await;

    let (up, before) = (Instant::now(), radio.disconnects().len());
    let closed = || -> Vec<(usize, bool)> {
        radio.disconnects()[before..]
            .iter()
            .map(|(side, _, ban)| (*side, *ban))
            .collect()
    };
    assert!(
        wait_until(Duration::from_secs(15), || closed().len() == 2).await,
        "{:?}",
        closed()
    );
    assert!(up.elapsed() >= Duration::from_secs(9), "{:?}", up.elapsed());
    assert_eq!(closed(), vec![(sa, false); 2]);

    let since = Instant::now();
    assert!(
        wait_until(Duration::from_secs(40), || radio.links_made(sa, ss) == 3).await,
        "the radio links the two again"
    );
    let apart = since.elapsed();
    assert!(apart >= Duration::from_secs(27), "{apart:?}");
    assert_eq!(closed().len(), 2);
    assert_eq!(a.member_count(), 2);
    assert_eq!(stranger.member_count(), 1);
}

/// No link was closed with a ban.
fn no_ban(radio: &Radio) {
    let closed = radio.disconnects();
    assert!(closed.iter().all(|(_, _, ban)| !ban), "{closed:?}");
}

/// Waits until each of two sides has connected to the other.
async fn wait_both_connected(radio: &Radio, a: usize, b: usize) {
    assert!(
        wait_until(Duration::from_secs(5), || {
            let centrals = radio.centrals(a, b);
            centrals.len() == 2 && centrals.contains(&a) && centrals.contains(&b)
        })
        .await,
        "centrals {:?}",
        radio.centrals(a, b)
    );
}

/// Waits until the radio links two sides that do not know each other and one
/// of them closes the link (recognition times out after 10 s).
async fn wait_closed(radio: &Radio, a: usize, b: usize) {
    let before = radio.disconnects().len();
    assert!(
        wait_until(Duration::from_secs(5), || radio.link_count(a, b) > 0).await,
        "the radio links the two"
    );
    assert!(
        wait_until(Duration::from_secs(20), || radio.disconnects().len()
            > before)
        .await,
        "the link is closed"
    );
}

/// `joiner` (side `sj`) uses the code of `host` (side `sh`): the two are
/// together afterwards. A failure says what the radio saw.
async fn joins(
    radio: &Radio,
    (host, sh): (&Peer, usize),
    (joiner, sj): (&Peer, usize),
    code: &str,
) {
    let from = Instant::now();
    let before = radio.links_made(sh, sj);
    // More than a join waits for a link by itself.
    let joined = tokio::time::timeout(LONG + Duration::from_secs(30), joiner.pair(code))
        .await
        .expect("the pairing ends in time");
    if let Err(e) = joined {
        panic!(
            "pairing failed after {:?}: {e} (code {:?}); host is side {sh}, joiner side {sj}; \
             links before {before}, since {}; disconnects (side, link, ban) {:?}",
            from.elapsed(),
            e.code(),
            radio.links_made(sh, sj) - before,
            radio.disconnects(),
        );
    }
    println!(
        "joined after {:?}, {} links before, {} since",
        from.elapsed(),
        before,
        radio.links_made(sh, sj) - before
    );
    synced(&[host, joiner]).await;
    no_ban(radio);
}

/// Two new devices next to each other, both with their pairing page open
/// (each shows a code of its own): one uses the other's code right away,
/// before their link times out as a stranger's.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_that_both_show_a_code_pair_over_bluetooth() {
    let radio = Arc::new(Radio::default());
    let host = start("alpha").await;
    let joiner = start("beta").await;
    let (sh, sj) = (radio.attach(&host), radio.attach(&joiner));
    let _own = joiner
        .create_pairing_ticket(TicketKind::Text)
        .await
        .unwrap();
    let code = host.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    radio.set_range(sh, sj, true);
    assert!(wait_until(Duration::from_secs(5), || radio.link_count(sh, sj) == 1).await);

    joins(&radio, (&host, sh), (&joiner, sj), &code).await;
}

/// Two new devices next to each other, both with their pairing page open
/// for longer than the recognition timeout: they cannot place each other but
/// keep their link, and a code used then pairs over it at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_devices_that_showed_codes_for_a_while_pair_over_the_link_they_have() {
    let radio = Arc::new(Radio::default());
    let host = start("alpha").await;
    let joiner = start("beta").await;
    let (sh, sj) = (radio.attach(&host), radio.attach(&joiner));
    let _own = joiner
        .create_pairing_ticket(TicketKind::Text)
        .await
        .unwrap();
    let code = host.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    radio.set_range(sh, sj, true);
    tokio::time::sleep(Duration::from_secs(13)).await;
    assert_eq!(radio.disconnects(), vec![]);
    assert_eq!(radio.link_count(sh, sj), 1);
    assert_eq!(radio.links_made(sh, sj), 1);

    let from = Instant::now();
    joins(&radio, (&host, sh), (&joiner, sj), &code).await;
    let took = from.elapsed();
    assert!(took < Duration::from_secs(5), "{took:?}");
}

/// The codes are withdrawn (the pairing page is closed): the link kept for
/// them goes at once if nobody was recognized on it in time.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_kept_while_a_code_is_shown_is_closed_with_the_code() {
    let radio = Arc::new(Radio::default());
    let a = start("alpha").await;
    let b = start("beta").await;
    let (sa, sb) = (radio.attach(&a), radio.attach(&b));
    let _a_code = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let _b_code = b.create_pairing_ticket(TicketKind::Text).await.unwrap();
    radio.set_range(sa, sb, true);
    tokio::time::sleep(Duration::from_secs(13)).await;
    assert_eq!(radio.disconnects(), vec![]);
    assert_eq!(radio.link_count(sa, sb), 1);

    let from = Instant::now();
    a.node.void_pairing_tickets();
    assert!(
        wait_until(Duration::from_secs(5), || !radio.disconnects().is_empty()).await,
        "the link is closed"
    );
    let took = from.elapsed();
    println!("closed {took:?} after the code was withdrawn");
    assert!(took < Duration::from_secs(2), "{took:?}");
    let closed = radio.disconnects();
    assert!(
        closed.iter().all(|(side, _, ban)| *side == sa && !ban),
        "{closed:?}"
    );
}

/// A code keeps only links whose handshake went through: one on which the
/// other side is never heard is closed after the recognition timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_without_a_handshake_is_closed_although_a_code_is_shown() {
    let radio = Arc::new(Radio::default());
    let a = start("alpha").await;
    let b = start("beta").await;
    let (sa, sb) = (radio.attach(&a), radio.attach(&b));
    let _a_code = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let _b_code = b.create_pairing_ticket(TicketKind::Text).await.unwrap();
    radio.set_muted(sb, sa, true);
    radio.set_range(sa, sb, true);
    assert!(wait_until(Duration::from_secs(5), || radio.link_count(sa, sb) == 1).await);
    // Which of the two closes it first is open: `a` hears nothing at all,
    // so `b` gets no AUTH from it.
    let up = Instant::now();
    wait_closed(&radio, sa, sb).await;
    assert!(up.elapsed() >= Duration::from_secs(9), "{:?}", up.elapsed());
    no_ban(&radio);
}

/// A device looks for a member that is away when a new device with its
/// pairing page open comes near: the two cannot place each other, and the
/// first one, which shows no code, closes their link. Only then it shows
/// one, and the new device uses it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_met_during_a_search_pairs_over_bluetooth_with_a_later_code() {
    let (radio, host, away, sh, sa) = paired_pair().await;
    away.node.shutdown().await;
    radio.set_range(sh, sa, false);
    let joiner = start("gamma").await;
    let sj = radio.attach(&joiner);
    let _own = joiner
        .create_pairing_ticket(TicketKind::Text)
        .await
        .unwrap();
    radio.set_range(sh, sj, true);
    wait_closed(&radio, sh, sj).await;
    assert_eq!(radio.disconnects().last().unwrap().0, sh);

    let code = host.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    joins(&radio, (&host, sh), (&joiner, sj), &code).await;
}

/// Only the host shows a code; the new device next to it has none and no
/// group, so its Bluetooth is off until it uses the code. However long the
/// two were in range before, nothing was linked.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_without_a_code_of_its_own_pairs_over_bluetooth_after_a_while() {
    let radio = Arc::new(Radio::default());
    let host = start("alpha").await;
    let joiner = start("beta").await;
    let (sh, sj) = (radio.attach(&host), radio.attach(&joiner));
    let code = host.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    radio.set_range(sh, sj, true);
    tokio::time::sleep(Duration::from_secs(13)).await;
    assert_eq!(radio.links_made(sh, sj), 0);
    assert_eq!(radio.disconnects(), vec![]);

    joins(&radio, (&host, sh), (&joiner, sj), &code).await;
}

/// The longest wait for a link: the two connected to each other, and the
/// joiner, which looks for a member that is away and has no code of its own,
/// could not place the host and closed the links. The host still holds the
/// link it made, so it does not connect again, and the joiner, which uses
/// the code right after the close, does not for another 30 s.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_outlasts_the_back_off_after_the_joiner_closed_its_link() {
    let (radio, joiner, away, sj, sa) = paired_pair().await;
    away.node.shutdown().await;
    radio.set_range(sj, sa, false);
    let host = start("gamma").await;
    let sh = radio.attach(&host);
    let code = host.create_pairing_ticket(TicketKind::Qr).await.unwrap();
    joins_after_the_back_off(&radio, (&host, sh), (&joiner, sj), sj, async { code }).await;
}

/// The same the other way round: the host looked for a member and closed the
/// links, then shows the code.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_outlasts_the_back_off_after_the_host_closed_its_link() {
    let (radio, host, away, sh, sa) = paired_pair().await;
    away.node.shutdown().await;
    radio.set_range(sh, sa, false);
    let joiner = start("gamma").await;
    let sj = radio.attach(&joiner);
    let _own = joiner
        .create_pairing_ticket(TicketKind::Text)
        .await
        .unwrap();
    let code = async { host.create_pairing_ticket(TicketKind::Qr).await.unwrap() };
    joins_after_the_back_off(&radio, (&host, sh), (&joiner, sj), sh, code).await;
}

/// Brings the two in range of each other, waits until `closer` has closed
/// the links both made, and has `joiner` use `code` right after that.
async fn joins_after_the_back_off(
    radio: &Radio,
    (host, sh): (&Peer, usize),
    (joiner, sj): (&Peer, usize),
    closer: usize,
    code: impl std::future::Future<Output = String>,
) {
    radio.new_address_on_start();
    radio.peripherals_cannot_close();
    let before = radio.disconnects().len();
    radio.set_range(sh, sj, true);
    wait_both_connected(radio, sh, sj).await;
    assert!(
        wait_until(Duration::from_secs(15), || radio.disconnects().len()
            == before + 2)
        .await,
        "the links are closed"
    );
    let closed = radio.disconnects();
    assert!(
        closed[before..].iter().all(|(side, _, _)| *side == closer),
        "{closed:?}"
    );

    let code = code.await;
    let from = Instant::now();
    joins(radio, (host, sh), (joiner, sj), &code).await;
    // It did have to wait for the back-off.
    let took = from.elapsed();
    assert!(took >= Duration::from_secs(27), "{took:?}");
}

/// Joins `joiner` to `host` with a ticket whose direct addresses are
/// replaced by `addrs`; returns the host's view of the outcome (the answer
/// waits for the joiner's confirmation).
async fn join_with_addrs(
    host: &Peer,
    joiner: &Peer,
    addrs: Vec<std::net::SocketAddr>,
) -> ferrybeam_core::Result<()> {
    let ticket = host.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut t = ferrybeam_core::ticket::PairingTicket::decode(&ticket).unwrap();
    t.direct_addrs = addrs;
    let ticket = t.encode();
    let mut events = host.events();
    let answer = async {
        loop {
            if let Some(ferrybeam_core::Event::PairingRequest { request_id, .. }) =
                events.recv().await
            {
                return host.respond_pairing_wait(request_id, true).await;
            }
        }
    };
    let (joined, answered) = tokio::join!(joiner.pair(&ticket), answer);
    joined.expect("joins");
    answered
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_over_bluetooth_is_confirmed_when_ip_works_too() {
    let opts = Opts {
        ble: true,
        ..Opts::offline()
    };
    let radio = Arc::new(Radio::default());
    let a = Arc::new(Peer::start("alpha", opts.clone()).await);
    let b = Arc::new(Peer::start("beta", opts).await);
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    // The host has a device already, so its user is asked (and the answer
    // tells how the pairing went).
    let _omega = with_group(&radio, &a, sa).await;
    radio.set_range(sa, sb, true);
    // The ticket's address cannot be reached: Bluetooth connects first,
    // and iroh then finds the IP path by itself.
    let nowhere = vec!["192.0.2.1:9".parse().unwrap()];
    join_with_addrs(&a, &b, nowhere)
        .await
        .expect("the host sees the join confirmed");
    synced(&[&a, &b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_is_confirmed_although_the_joiners_packets_were_lost_for_a_while() {
    // What a path that only works one way does to the confirmation: the
    // joiner's packets to the host are lost from the moment the host has
    // the request until two seconds after the joiner adopted the circle.
    let opts = opts();
    let radio = Arc::new(Radio::default());
    let a = Arc::new(Peer::start("alpha", opts.clone()).await);
    let b = Arc::new(Peer::start("beta", opts).await);
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    // The host has a device already, so its user is asked.
    let _omega = with_group(&radio, &a, sa).await;
    radio.set_range(sa, sb, true);
    let ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut a_events = a.events();
    let mut b_events = b.events();
    let host = async {
        let id = wait_event(&mut a_events, LONG, |e| match e {
            ferrybeam_core::Event::PairingRequest { request_id, .. } => Some(*request_id),
            _ => None,
        })
        .await
        .expect("a request");
        radio.set_muted(sb, sa, true);
        a.respond_pairing_wait(id, true).await
    };
    let unmute = async {
        wait_event(&mut b_events, LONG, |e| {
            matches!(e, ferrybeam_core::Event::CircleChanged).then_some(())
        })
        .await
        .expect("the joiner adopts the circle");
        tokio::time::sleep(Duration::from_secs(2)).await;
        radio.set_muted(sb, sa, false);
    };
    let (joined, answered, ()) = tokio::join!(b.pair(&ticket), host, unmute);
    joined.expect("joins");
    answered.expect("the host sees the join confirmed");
    synced(&[&a, &b]).await;
}

/// A pairing whose Bluetooth link goes away while the joiner waits for the
/// answer fails within seconds, not at QUIC's idle timeout (30 s): the
/// user is told at once instead of watching a spinner.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pairing_whose_link_is_gone_fails_within_seconds() {
    let radio = Arc::new(Radio::default());
    let a = Arc::new(Peer::start("alpha", opts()).await);
    let b = Arc::new(Peer::start("beta", opts()).await);
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    // The host has a device already, so its user is asked: the joiner
    // waits for the answer.
    let _omega = with_group(&radio, &a, sa).await;
    radio.set_range(sa, sb, true);
    let ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut a_events = a.events();
    let cut = async {
        wait_event(&mut a_events, LONG, |e| match e {
            Event::PairingRequest { .. } => Some(()),
            _ => None,
        })
        .await
        .expect("a request");
        radio.set_range(sa, sb, false);
        Instant::now()
    };
    let (joined, cut_at) = tokio::join!(b.pair(&ticket), cut);
    let err = joined.expect_err("the pairing fails");
    assert_eq!(err.code(), ErrorCode::PairingInterrupted, "{err}");
    let took = cut_at.elapsed();
    assert!(took < Duration::from_secs(10), "noticed after {took:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn while_a_member_is_away_a_device_advertises_and_scans_in_windows() {
    // Short schedule: 2 s without a break, then 2 s of every 6 s.
    let opts = Opts {
        ble_scan: Some((
            Duration::from_secs(2),
            Duration::from_secs(2),
            Duration::from_secs(6),
        )),
        ..opts()
    };
    let radio = Arc::new(Radio::default());
    let a = Arc::new(Peer::start("alpha", opts.clone()).await);
    let b = Arc::new(Peer::start("beta", opts.clone()).await);
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    radio.set_range(sa, sb, true);
    pair(&a, &b).await;
    // `beta` goes away: `alpha` looks for it.
    b.node.shutdown().await;
    radio.set_range(sa, sb, false);
    let from = radio.switches(sa).len();
    let after = |r: &Radio| radio_switches_from(r, sa, from);

    // Scanning stops after the first 2 s, advertising goes on ...
    assert!(
        wait_until(Duration::from_secs(10), || after(&radio)
            .contains(&Some(false)))
        .await,
        "{:?}",
        after(&radio)
    );
    // ... and scanning comes back in windows.
    assert!(
        wait_until(Duration::from_secs(10), || {
            let sw = after(&radio);
            let off = sw.iter().position(|s| *s == Some(false));
            off.is_some_and(|i| sw[i..].contains(&Some(true)))
        })
        .await,
        "{:?}",
        after(&radio)
    );
    // Never stopped meanwhile.
    assert!(!after(&radio).contains(&None), "{:?}", after(&radio));
    // The break between the windows lasts the rest of the period (4 s, a
    // little more with the jitter), although the platform answered the
    // `Start { scan: false }` with `Adapter { on: true }`: that is no reason
    // to look without a break again (a Pixel 8 went back to scanning a
    // second later and stayed there).
    let timed: Vec<(Option<bool>, Instant)> =
        radio.timed_switches(sa).into_iter().skip(from).collect();
    let off = timed.iter().position(|(s, _)| *s == Some(false)).unwrap();
    let on = off
        + timed[off..]
            .iter()
            .position(|(s, _)| *s == Some(true))
            .unwrap();
    let gap = timed[on].1 - timed[off].1;
    assert!(gap >= Duration::from_secs(3), "{gap:?}: {timed:?}");

    // A device that scans finds `alpha` between two windows: here a
    // stranger with a ticket of its own.
    let stranger = Arc::new(Peer::start("stranger", opts).await);
    let ss = radio.attach(&stranger);
    let _ticket = stranger
        .create_pairing_ticket(TicketKind::Text)
        .await
        .unwrap();
    assert!(
        wait_until(Duration::from_secs(10), || radio
            .set_range_while_not_scanning(sa, ss))
        .await
    );
    assert_eq!(radio.link_count(sa, ss), 1);
    assert_eq!(radio.centrals(sa, ss), vec![ss]);

    // A ticket: scanning without a break.
    let _ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    assert!(
        wait_until(Duration::from_secs(1), || radio.switches(sa).last()
            == Some(&Some(true)))
        .await
    );
    // (A check that began before the ticket may still land; give it a
    // moment.)
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let from = radio.switches(sa).len();
    tokio::time::sleep(Duration::from_secs(7)).await;
    let since = radio_switches_from(&radio, sa, from);
    assert!(since.iter().all(|s| *s == Some(true)), "{since:?}");
    assert_eq!(radio.switches(sa).last(), Some(&Some(true)));
}

/// Bluetooth switched off and on again during a search: it looks without a
/// break again, from the beginning; the reports that answer each `Start`
/// do not.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn bluetooth_coming_back_starts_a_search_over() {
    // Short schedule: 2 s without a break, then 1 s of every 8 s.
    let opts = Opts {
        ble_scan: Some((
            Duration::from_secs(2),
            Duration::from_secs(1),
            Duration::from_secs(8),
        )),
        ..opts()
    };
    let (radio, _a, b, sa, sb) = paired_pair_with(opts).await;
    b.node.shutdown().await;
    radio.set_range(sa, sb, false);
    let from = radio.switches(sa).len();
    // Between two windows: advertising only.
    assert!(
        wait_until(Duration::from_secs(10), || radio_switches_from(
            &radio, sa, from
        )
        .contains(&Some(false)))
        .await,
        "{:?}",
        radio_switches_from(&radio, sa, from)
    );
    let from = radio.switches(sa).len();
    radio.set_adapter(sa, false);
    tokio::time::sleep(Duration::from_millis(500)).await;
    radio.set_adapter(sa, true);
    // Scanning again within about a second, well before the next window ...
    assert!(
        wait_until(Duration::from_secs(3), || radio.switches(sa).last()
            == Some(&Some(true)))
        .await,
        "{:?}",
        radio_switches_from(&radio, sa, from)
    );
    let at = Instant::now();
    // ... and without a break for the first 2 s of the new search.
    assert!(
        wait_until(Duration::from_secs(6), || radio.switches(sa).last()
            == Some(&Some(false)))
        .await
    );
    assert!(
        at.elapsed() >= Duration::from_millis(1500),
        "{:?}",
        radio_switches_from(&radio, sa, from)
    );
}

/// The `Start` / `Stop` `side` was told from the `from`th on.
fn radio_switches_from(radio: &Radio, side: usize, from: usize) -> Vec<Option<bool>> {
    radio.switches(side).into_iter().skip(from).collect()
}

/// What stands between the devices and their relay; closed, nobody reaches
/// the relay (no internet).
struct Gate {
    open: tokio::sync::watch::Sender<bool>,
    relays: iroh::RelayMap,
}

impl Gate {
    async fn before(relay: &Relay) -> Gate {
        let url = relay.map.urls::<Vec<_>>()[0].clone();
        let upstream = format!("{}:{}", url.host_str().unwrap(), url.port().unwrap());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url: iroh::RelayUrl = format!("https://{}", listener.local_addr().unwrap())
            .parse()
            .unwrap();
        let (open, rx) = tokio::sync::watch::channel(true);
        tokio::spawn(async move {
            while let Ok((mut near, _)) = listener.accept().await {
                let (mut rx, upstream) = (rx.clone(), upstream.clone());
                tokio::spawn(async move {
                    if !*rx.borrow() {
                        return;
                    }
                    let Ok(mut far) = tokio::net::TcpStream::connect(upstream).await else {
                        return;
                    };
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut near, &mut far) => {}
                        _ = rx.wait_for(|open| !*open) => {}
                    }
                });
            }
        });
        Gate {
            open,
            relays: iroh::RelayMap::from(url),
        }
    }
}

/// Airplane mode on and off again, for two devices that only ever reach
/// each other over the relay: the session moves to Bluetooth, and back to
/// the relay when that can be reached again, without being interrupted.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_returns_from_bluetooth_to_the_relay() {
    let relay = relay().await;
    let gate = Gate::before(&relay).await;
    let opts = Opts {
        relay: Some(gate.relays.clone()),
        ble: true,
        no_ip: true,
        ..Opts::default()
    };
    let radio = Arc::new(Radio::default());
    let phone = Arc::new(Peer::start("phone", opts.clone()).await);
    let mac = Arc::new(Peer::start("mac", opts).await);
    let (sp, sm) = (radio.attach(&phone), radio.attach(&mac));
    phone.wait_relay().await;
    mac.wait_relay().await;
    pair(&mac, &phone).await;
    let both = |state| phone.peer_state(&mac) == state && mac.peer_state(&phone) == state;
    assert!(wait_until(LONG, || both(ConnState::Relay)).await);

    radio.set_range(sp, sm, true);
    gate.open.send(false).unwrap();
    // Both lost the relay, so both are told, and a moment later: a system
    // reports a change after it happened, when what still arrived over the
    // old network has been dealt with.
    tokio::time::sleep(Duration::from_millis(500)).await;
    phone.network_changed().await;
    mac.network_changed().await;
    assert!(wait_until(LONG, || both(ConnState::Bluetooth)).await);
    // iroh tries to add the relay when the session is made over Bluetooth.
    // Wait until it has given up: before that, the relay would come back
    // without this device doing anything.
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(both(ConnState::Bluetooth));

    let mut events = phone.events();
    gate.open.send(true).unwrap();
    phone.network_changed().await;
    assert!(
        wait_until(LONG, || both(ConnState::Relay)).await,
        "phone sees {:?}, mac sees {:?}",
        phone.peer_state(&mac),
        mac.peer_state(&phone)
    );

    // The session itself has the relay now: it lives on without Bluetooth,
    // after the connection that brought the relay back is closed.
    tokio::time::sleep(Duration::from_secs(1)).await;
    radio.set_range(sp, sm, false);
    let text = phone.say("back on the network");
    mac.wait_holds(text).await;
    assert!(both(ConnState::Relay));
    while let Some(event) = events.try_recv() {
        if let Event::PeerState { state, .. } = event {
            assert_ne!(state, ConnState::Offline, "the session was interrupted");
        }
    }
}

// ------------------------------------- one device cut off from the network

/// What a [`Line`] does with its device's traffic.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Traffic {
    Flows,
    /// Nothing passes and nobody is told, as when Android blocks an app in
    /// the background: connections stay up and go on when it flows again.
    Stalls,
    /// Connections break and new ones are refused.
    Breaks,
}

/// One device's own way to the relays (an HTTP proxy): cuts this device off
/// while the others keep the same relays.
struct Line {
    traffic: tokio::sync::watch::Sender<Traffic>,
    url: String,
}

impl Line {
    /// `slow`: relays (`host:port`) this device is that far away from.
    async fn new(slow: Vec<(String, Duration)>) -> Line {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (traffic, rx) = tokio::sync::watch::channel(Traffic::Flows);
        tokio::spawn(async move {
            while let Ok((near, _)) = listener.accept().await {
                let mut broken = rx.clone();
                let serve = Self::serve(near, rx.clone(), slow.clone());
                tokio::spawn(async move {
                    tokio::select! {
                        _ = serve => {}
                        _ = broken.wait_for(|t| *t == Traffic::Breaks) => {}
                    }
                });
            }
        });
        Line { traffic, url }
    }

    async fn serve(
        mut near: tokio::net::TcpStream,
        traffic: tokio::sync::watch::Receiver<Traffic>,
        slow: Vec<(String, Duration)>,
    ) -> Option<()> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(near.read_u8().await.ok()?);
        }
        traffic
            .clone()
            .wait_for(|t| *t == Traffic::Flows)
            .await
            .ok()?;
        let head = String::from_utf8(head).ok()?;
        let target = head
            .strip_prefix("CONNECT ")?
            .split(' ')
            .next()?
            .to_string();
        let far = tokio::net::TcpStream::connect(&target).await.ok()?;
        near.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.ok()?;
        let delay = slow
            .iter()
            .find(|(t, _)| *t == target)
            .map_or(Duration::ZERO, |(_, d)| *d);
        let (nr, nw) = near.into_split();
        let (fr, fw) = far.into_split();
        tokio::select! {
            _ = Self::copy(nr, fw, traffic.clone(), delay) => {}
            _ = Self::copy(fr, nw, traffic, delay) => {}
        }
        Some(())
    }

    async fn copy(
        mut from: tokio::net::tcp::OwnedReadHalf,
        mut to: tokio::net::tcp::OwnedWriteHalf,
        mut traffic: tokio::sync::watch::Receiver<Traffic>,
        delay: Duration,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut buf = vec![0; 64 * KB];
        while let Ok(n @ 1..) = from.read(&mut buf).await {
            tokio::time::sleep(delay).await;
            if traffic.wait_for(|t| *t == Traffic::Flows).await.is_err()
                || to.write_all(&buf[..n]).await.is_err()
            {
                return;
            }
        }
    }

    fn set(&self, traffic: Traffic) {
        mark(&format!("line: {traffic:?}"));
        self.traffic.send(traffic).unwrap();
    }
}

/// A line in the test's output and in its log (`RUST_LOG`).
fn mark(what: &str) {
    tracing::info!(target: "bench", "==== {what}");
    eprintln!("{what}");
}

/// Two members that reach each other over the relays or Bluetooth, only one
/// of which (the phone) loses its network. As in the field, another member is
/// away (so Bluetooth keeps searching and links come up although the session
/// does not need them), the phone has the smaller id, and dialing has the
/// library's own timing.
struct Bench {
    phone: Arc<Peer>,
    pc: Arc<Peer>,
    phone_line: Line,
    pc_line: Line,
    radio: Arc<Radio>,
    sides: (usize, usize),
    away: ferrybeam_core::DeviceId,
    _relays: Vec<Relay>,
}

/// Starts a node, again and again until its id (hex) suits `fits`.
async fn start_with(
    opts: impl Fn() -> Opts,
    name: &str,
    fits: impl Fn(&String) -> bool,
) -> Arc<Peer> {
    loop {
        let peer = Peer::start(name, opts()).await;
        if fits(&peer.id().to_string()) {
            return Arc::new(peer);
        }
        peer.shutdown().await;
    }
}

/// How long the devices may take to leave Bluetooth once the phone has its
/// network back.
const RETURN: Duration = Duration::from_secs(90);

impl Bench {
    /// With two relays the PC is at home on the first and the phone on the
    /// second, and the path over the second is the faster one: the session
    /// runs over a relay the PC only visits.
    async fn start(relay_count: usize) -> Bench {
        Self::start_with(relay_count, Opts::default(), Opts::default()).await
    }

    /// `pc`, `phone`: what else their nodes are started with.
    async fn start_with(relay_count: usize, pc: Opts, phone: Opts) -> Bench {
        let _ = tracing_subscriber::fmt()
            .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
            .with_ansi(false)
            .with_writer(std::io::stderr)
            .try_init();
        let map = iroh::RelayMap::empty();
        let (mut relays, mut hosts) = (Vec::new(), Vec::new());
        for _ in 0..relay_count {
            let relay = relay().await;
            let url = relay.map.urls::<Vec<_>>()[0].clone();
            hosts.push(format!(
                "{}:{}",
                url.host_str().unwrap(),
                url.port().unwrap()
            ));
            map.extend(&relay.map);
            relays.push(relay);
        }
        let ms = Duration::from_millis;
        let pc_slow = hosts.get(1).map(|h| (h.clone(), ms(40)));
        let phone_slow = hosts.get(1).map(|_| (hosts[0].clone(), ms(150)));
        let pc_line = Line::new(pc_slow.into_iter().collect()).await;
        let phone_line = Line::new(phone_slow.into_iter().collect()).await;
        let opts = |line: &Line, more: &Opts| Opts {
            relay: Some(map.clone()),
            relay_proxy: Some(line.url.clone()),
            real_timing: true,
            ble: true,
            no_ip: true,
            ..more.clone()
        };
        // Until the ids are in the wanted order.
        let pc = start_with(|| opts(&pc_line, &pc), "pc", |id| id.as_str() >= "8").await;
        let own = pc.id().to_string();
        let phone = start_with(|| opts(&phone_line, &phone), "phone", |id| *id < own).await;
        let away = Peer::start("away", opts(&pc_line, &Opts::default())).await;
        for p in [&*pc, &*phone, &away] {
            p.wait_relay().await;
        }
        // The PC joins: the phone may be set not to get through to anyone.
        pair(&phone, &pc).await;
        pair(&pc, &away).await;
        synced(&[&pc, &phone]).await;
        let away_id = away.id();
        away.shutdown().await;

        let radio = Arc::new(Radio::default());
        let sides = (radio.attach(&phone), radio.attach(&pc));
        let bench = Bench {
            phone,
            pc,
            phone_line,
            pc_line,
            radio,
            sides,
            away: away_id,
            _relays: relays,
        };
        assert!(wait_until(LONG, || bench.both(ConnState::Relay)).await);
        mark("both on the relay");
        bench.radio.set_range(sides.0, sides.1, true);
        bench
    }

    fn both(&self, state: ConnState) -> bool {
        self.phone.peer_state(&self.pc) == state && self.pc.peer_state(&self.phone) == state
    }

    async fn wait_linked(&self) {
        assert!(
            wait_until(LONG, || self.radio.link_count(self.sides.0, self.sides.1)
                > 0)
            .await
        );
        // The HELLO exchange.
        tokio::time::sleep(Duration::from_secs(2)).await;
    }

    /// Cuts the phone off and waits until the session runs over Bluetooth
    /// and iroh has given up on the relay paths it tried for it.
    async fn cut(&self) {
        self.phone_line.set(Traffic::Stalls);
        self.wait_bluetooth().await;
        tokio::time::sleep(Duration::from_secs(20)).await;
        assert!(self.both(ConnState::Bluetooth));
    }

    async fn wait_bluetooth(&self) {
        assert!(
            wait_until(Duration::from_secs(120), || self.both(ConnState::Bluetooth)).await,
            "not on bluetooth: {}",
            self.states()
        );
        mark("both on bluetooth");
    }

    /// Cuts the phone off and brings the two near each other only once both
    /// have given the old session up. Neither then goes on using a relay path
    /// that died with it, so every attempt to leave Bluetooth crosses the
    /// radio, where [`Self::wait_attempt`] sees it.
    async fn cut_then_meet(&self) {
        self.radio.set_range(self.sides.0, self.sides.1, false);
        self.phone_line.set(Traffic::Stalls);
        assert!(
            wait_until(Duration::from_secs(120), || self.both(ConnState::Offline)).await,
            "{}",
            self.states()
        );
        mark("both offline");
        self.radio.set_range(self.sides.0, self.sides.1, true);
        self.wait_bluetooth().await;
    }

    /// Waits for the next attempt to leave Bluetooth, seen by its size (over
    /// 20 KB; the session alone needs 50 B/s); returns about when it began.
    async fn wait_attempt(&self) -> Instant {
        let mut seen = std::collections::VecDeque::from([self.radio.carried()]);
        let give_up = Instant::now() + Duration::from_secs(120);
        loop {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let now = self.radio.carried();
            seen.push_back(now);
            if now - seen[0] > 10_000 {
                let began = Instant::now();
                // Until it has all crossed, so it is not seen twice.
                self.wait_radio_idle().await;
                return began;
            }
            if seen.len() > 30 {
                seen.pop_front();
            }
            assert!(Instant::now() < give_up, "no attempt to leave bluetooth");
        }
    }

    async fn wait_radio_idle(&self) {
        loop {
            let before = self.radio.carried();
            tokio::time::sleep(Duration::from_secs(2)).await;
            if self.radio.carried() - before < 2_000 {
                return;
            }
        }
    }

    /// Waits until there was no attempt to leave Bluetooth for `quiet`.
    async fn wait_no_attempt(&self, quiet: Duration) {
        while tokio::time::timeout(quiet, self.wait_attempt())
            .await
            .is_ok()
        {}
        mark("no attempts any more");
    }

    fn states(&self) -> String {
        format!(
            "phone sees {:?}, pc sees {:?}",
            self.phone.peer_state(&self.pc),
            self.pc.peer_state(&self.phone)
        )
    }

    /// Gives the phone its network back, telling nobody, and waits for both
    /// to leave Bluetooth.
    async fn reopen(&self) {
        self.phone_line.set(Traffic::Flows);
        self.returned().await;
    }

    async fn returned(&self) {
        let since = Instant::now();
        let ok = wait_until(RETURN, || self.both(ConnState::Relay)).await;
        mark(&format!(
            "returned={ok} after {:.1} s: {}",
            since.elapsed().as_secs_f64(),
            self.states()
        ));
        assert!(ok, "still on bluetooth after {RETURN:?}: {}", self.states());
    }
}

/// The phone alone loses its network for a while.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cut_phone_returns_from_bluetooth() {
    let b = Bench::start(2).await;
    b.cut().await;
    b.reopen().await;
}

/// The same with the hint a system gives when the network changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "1 minute; the same way back as in the test without the hint"]
async fn cut_phone_returns_from_bluetooth_when_told() {
    let b = Bench::start(2).await;
    b.cut().await;
    b.phone_line.set(Traffic::Flows);
    b.phone.network_changed().await;
    b.returned().await;
}

/// The phone goes to the background and comes back again and again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "7 minutes"]
async fn cut_phone_returns_after_every_one_of_many_cuts() {
    let b = Bench::start(2).await;
    for round in 1..=6 {
        mark(&format!("round {round}"));
        b.cut().await;
        b.reopen().await;
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

/// The phone's network comes back only for moments, too short to return,
/// and then for good.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "6 minutes"]
async fn cut_phone_returns_after_short_visits() {
    let b = Bench::start(2).await;
    b.cut().await;
    for secs in [1, 2, 3, 4, 6, 8] {
        b.phone_line.set(Traffic::Flows);
        tokio::time::sleep(Duration::from_secs(secs)).await;
        b.phone_line.set(Traffic::Stalls);
        tokio::time::sleep(Duration::from_secs(45)).await;
    }
    b.wait_bluetooth().await;
    b.reopen().await;
}

/// The PC's relay connection drops and comes back while the phone is cut
/// off.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "2 minutes"]
async fn cut_phone_returns_after_the_pc_lost_its_relay_too() {
    let b = Bench::start(2).await;
    b.cut().await;
    b.pc_line.set(Traffic::Breaks);
    tokio::time::sleep(Duration::from_secs(3)).await;
    b.pc_line.set(Traffic::Flows);
    // Until the PC's own attempts to bring the relay back are over.
    tokio::time::sleep(Duration::from_secs(60)).await;
    b.reopen().await;
}

/// The Bluetooth link is replaced many times while the phone is cut off,
/// and second links come and go.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "2 minutes"]
async fn cut_phone_returns_after_many_bluetooth_links() {
    let b = Bench::start(2).await;
    b.radio.new_address_on_start();
    b.cut().await;
    for _ in 0..15 {
        b.radio.set_range(b.sides.0, b.sides.1, false);
        tokio::time::sleep(Duration::from_secs(1)).await;
        b.radio.set_range(b.sides.0, b.sides.1, true);
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
    mark(&format!(
        "{} links made",
        b.radio.links_made(b.sides.0, b.sides.1)
    ));
    b.wait_bluetooth().await;
    b.reopen().await;
}

/// The PC notices first that the session is dead and dials again over
/// Bluetooth, while the phone still holds the old connection with its relay
/// path.
async fn pc_dials_first(relay_count: usize) -> Bench {
    let b = Bench::start(relay_count).await;
    // A session made over the relay has only the relay it was made over; one
    // that came back from Bluetooth has them all and uses the fastest.
    b.cut().await;
    b.reopen().await;
    // The PC started a while ago: it has made its own checks for sessions
    // left with Bluetooth, which follow a connection to its home relay.
    tokio::time::sleep(Duration::from_secs(90)).await;
    // The session's Bluetooth path ends (a later link does not bring it
    // back), so the phone does not hear over it that the PC gave up.
    b.radio.set_range(b.sides.0, b.sides.1, false);
    tokio::time::sleep(Duration::from_secs(20)).await;
    b.radio.set_range(b.sides.0, b.sides.1, true);
    b.wait_linked().await;
    b.phone_line.set(Traffic::Stalls);
    tokio::time::sleep(Duration::from_secs(8)).await;
    assert!(b.both(ConnState::Relay), "{}", b.states());
    b.pc.check_presence();
    b.wait_bluetooth().await;
    // Dialing the member that is away takes the PC to every relay. After an
    // hour it is dialed only every five minutes, and in between the PC is at
    // its home relay alone: iroh leaves another one after a minute without
    // use. Here the member is removed instead of waiting that long.
    b.pc.remove_member(b.away).await.unwrap();
    tokio::time::sleep(Duration::from_secs(90)).await;
    assert!(b.both(ConnState::Bluetooth), "{}", b.states());
    b
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "5 minutes"]
async fn cut_phone_returns_after_the_pc_dialed_first() {
    pc_dials_first(2).await.reopen().await;
}

/// The same with a single relay, which the PC never leaves.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "5 minutes"]
async fn cut_phone_returns_after_the_pc_dialed_first_with_one_relay() {
    pc_dials_first(1).await.reopen().await;
}

/// Asserts that neither side saw the session interrupted since `events`
/// were taken.
fn uninterrupted(events: &mut [ferrybeam_core::EventStream]) {
    for events in events {
        while let Some(event) = events.try_recv() {
            if let Event::PeerState { state, .. } = event {
                assert_ne!(state, ConnState::Offline, "the session was interrupted");
            }
        }
    }
}

/// After news, attempts to leave Bluetooth follow a second after each other.
const SOON: [Duration; 5] = [Duration::from_secs(1); 5];
/// No attempts after news.
const NEVER: [Duration; 5] = [Duration::from_secs(24 * 3600); 5];

fn returns(waits: [Duration; 5], period: Duration) -> Opts {
    Opts {
        bluetooth_return_waits: Some(waits),
        bluetooth_return_period: Some(period),
        ..Opts::default()
    }
}

/// A session on Bluetooth that only the PC can bring back, and has not yet:
/// the phone has its network again but makes no attempts. (In the field they
/// failed: iroh sent them over a relay path that had died with an earlier
/// connection.) `period`: time between the PC's attempts without news, if it
/// makes such attempts in this test; the next one is then half a minute away
/// at least when this returns.
async fn only_the_pc_can(period: Option<Duration>) -> Bench {
    let never = returns(NEVER, NEVER[0]);
    let b = Bench::start_with(1, returns(SOON, period.unwrap_or(NEVER[0])), never).await;
    b.cut_then_meet().await;
    // An attempt opens the relay for the session too and iroh goes on trying
    // that for 15 s, after which only a new attempt can bring it back.
    // Attempts after news are 11 s apart at most here (10 s for one that
    // fails), so once there was none for longer than both, those are over.
    b.wait_no_attempt(Duration::from_secs(20)).await;
    if period.is_some() {
        b.wait_attempt().await;
        b.wait_no_attempt(Duration::from_secs(20)).await;
    }
    b.phone_line.set(Traffic::Flows);
    assert!(wait_until(LONG, || b.phone.relay_connected()).await);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(b.both(ConnState::Bluetooth), "{}", b.states());
    b
}

/// The other side is asked, by the presence check of an app that returns to
/// the foreground.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_session_leaves_bluetooth_when_the_other_side_is_asked() {
    let b = only_the_pc_can(None).await;
    let mut events = [b.phone.events(), b.pc.events()];
    b.phone.check_presence();
    b.returned().await;
    uninterrupted(&mut events);
}

/// Nothing tells the PC, which tries again on its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "3 minutes"]
async fn a_session_leaves_bluetooth_without_news() {
    let b = only_the_pc_can(Some(Duration::from_secs(60))).await;
    let mut events = [b.phone.events(), b.pc.events()];
    b.returned().await;
    uninterrupted(&mut events);
}

/// While the phone has no network the PC goes on trying, and the session
/// goes on over Bluetooth.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "3 minutes"]
async fn attempts_to_leave_bluetooth_do_not_disturb_the_session() {
    let period = Duration::from_secs(10);
    let b = Bench::start_with(1, returns(SOON, period), returns(SOON, period)).await;
    b.cut_then_meet().await;
    let mut events = [b.phone.events(), b.pc.events()];
    // Attempts without news start 20 s apart (each takes 10 s), those after
    // news 11 s.
    let mut slow = 0;
    let mut last = b.wait_attempt().await;
    while slow < 3 {
        let next = b.wait_attempt().await;
        slow += usize::from(next - last > Duration::from_secs(16));
        last = next;
        assert!(b.both(ConnState::Bluetooth), "{}", b.states());
        let text = b.pc.say("over bluetooth");
        b.phone.wait_holds(text).await;
    }
    uninterrupted(&mut events);
}
