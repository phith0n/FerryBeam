//! A Bluetooth radio in memory for the integration tests: it stands in for
//! the platforms and links nodes that are "in range" when one of them scans
//! and the other advertises (a `Start` advertises; `Start { scan: true }`
//! also scans), carries chunks at about 100 KB/s, and can cut links. Like
//! Android and the Apple platforms it answers every `Start` with the
//! adapter's state (`Adapter { on: true }` while Bluetooth is usable).

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

use ferrybeam_core::{BleCommand, BleDriver, BleEvent};
use tokio::sync::mpsc;

use super::Peer;

/// Bytes per second a link carries in each direction (unless the test sets
/// another rate).
pub const RATE: f64 = 100_000.0;
pub const MAX_CHUNK: u16 = 244;
/// How far behind its clock a link may fall and catch up at full speed.
const BURST: Duration = Duration::from_millis(30);

struct Side {
    /// Advertising (told to start).
    started: bool,
    /// Scanning and connecting to what it finds.
    scanning: bool,
    events: Option<mpsc::UnboundedSender<BleEvent>>,
    /// Sides this one refused to link with again (`Disconnect{ban}`).
    banned: HashSet<usize>,
    /// Bluetooth is usable (not switched off).
    adapter: bool,
}

struct Active {
    sides: (usize, usize),
    ids: (u32, u32),
    alive: Arc<AtomicBool>,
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
pub struct Radio {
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
    pub fn attach(self: &Arc<Self>, peer: &Arc<Peer>) -> usize {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let side = {
            let mut st = self.st.lock().unwrap();
            st.sides.push(Side {
                started: false,
                scanning: false,
                events: Some(tx),
                banned: HashSet::new(),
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
    pub fn set_range(&self, a: usize, b: usize, on: bool) {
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
    pub fn set_range_while_not_scanning(&self, side: usize, other: usize) -> bool {
        let mut st = self.st.lock().unwrap();
        if st.sides[side].scanning {
            return false;
        }
        st.in_range.insert((side.min(other), side.max(other)));
        Self::link_all(&mut st);
        true
    }

    /// Every `Start` and `Stop` `side` was told: `Some(scan)` for a start.
    pub fn switches(&self, side: usize) -> Vec<Option<bool>> {
        self.timed_switches(side)
            .into_iter()
            .map(|(sw, _)| sw)
            .collect()
    }

    /// [`Self::switches`] with the time each came.
    pub fn timed_switches(&self, side: usize) -> Vec<(Option<bool>, Instant)> {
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
    pub fn set_adapter(&self, side: usize, on: bool) {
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

    /// Whether `by` refused to link with `other`.
    pub fn banned(&self, by: usize, other: usize) -> bool {
        self.st.lock().unwrap().sides[by].banned.contains(&other)
    }

    /// Loses (or delivers again) everything `from` sends to `to`, on the
    /// links there are and on new ones; the platform still reports `Sent`.
    pub fn set_muted(&self, from: usize, to: usize, on: bool) {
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
    pub fn disconnects(&self) -> Vec<(usize, u32, bool)> {
        self.st.lock().unwrap().disconnects.clone()
    }

    /// The central side of each link between two sides.
    pub fn centrals(&self, a: usize, b: usize) -> Vec<usize> {
        let st = self.st.lock().unwrap();
        st.links
            .iter()
            .filter(|l| l.sides == (a, b) || l.sides == (b, a))
            .map(|l| l.sides.0)
            .collect()
    }

    /// See `State::new_address_on_start`.
    pub fn new_address_on_start(&self) {
        self.st.lock().unwrap().new_address_on_start = true;
    }

    /// New links carry this many bytes per second.
    pub fn set_rate(&self, rate: f64) {
        self.st.lock().unwrap().rate = Some(rate);
    }

    pub fn carried(&self) -> u64 {
        self.st.lock().unwrap().carried.load(Ordering::Relaxed)
    }

    pub fn links_made(&self, a: usize, b: usize) -> usize {
        let st = self.st.lock().unwrap();
        st.links_made
            .get(&(a.min(b), a.max(b)))
            .copied()
            .unwrap_or(0)
    }

    /// From now on the peripheral side of new links is told this chunk
    /// size.
    pub fn peripheral_reports(&self, max_chunk: u16) {
        self.st.lock().unwrap().peripheral_reports = Some(max_chunk);
    }

    pub fn largest_sent(&self, side: usize) -> usize {
        self.st
            .lock()
            .unwrap()
            .largest_sent
            .get(&side)
            .copied()
            .unwrap_or(0)
    }

    pub fn link_count(&self, a: usize, b: usize) -> usize {
        let key = (a.min(b), a.max(b));
        let st = self.st.lock().unwrap();
        st.links
            .iter()
            .filter(|l| (l.sides.0.min(l.sides.1), l.sides.0.max(l.sides.1)) == key)
            .count()
    }

    fn command(&self, side: usize, cmd: BleCommand) {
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
    /// advertises; the scanning side is the central.
    fn link_all(st: &mut State) {
        let pairs: Vec<(usize, usize)> = st.in_range.iter().copied().collect();
        for (a, b) in pairs {
            let finds = |x: usize, y: usize| {
                st.sides[x].scanning
                    && st.sides[y].started
                    && st.sides[x].adapter
                    && st.sides[y].adapter
            };
            let (a, b) = if finds(a, b) {
                (a, b)
            } else if finds(b, a) {
                (b, a)
            } else {
                continue;
            };
            let ready = !st.sides[a].banned.contains(&b)
                && !st.sides[b].banned.contains(&a)
                && !st
                    .links
                    .iter()
                    .any(|l| l.sides == (a, b) || l.sides == (b, a));
            if !ready {
                continue;
            }
            Self::link(st, a, b);
            if st.new_address_on_start && st.sides[b].scanning && st.sides[a].started {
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
