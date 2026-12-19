//! Integration tests: Bluetooth as the only way between devices. A radio in
//! memory stands in for the platforms: it links nodes that are "in range"
//! and both told to start, carries chunks at about 100 KB/s, and can cut
//! links. The nodes have no IP transports and no relay.

mod common;

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use common::*;
use ferrybeam_core::{BleCommand, BleDriver, BleEvent, ConnState, FileState, SendTo};
use tokio::sync::mpsc;

/// Bytes per second a link carries in each direction.
const RATE: f64 = 100_000.0;
const MAX_CHUNK: u16 = 244;
/// How far behind its clock a link may fall and catch up at full speed.
const BURST: Duration = Duration::from_millis(30);

struct Side {
    started: bool,
    events: Option<mpsc::UnboundedSender<BleEvent>>,
    /// Sides this one refused to link with again (`Disconnect{ban}`).
    banned: HashSet<usize>,
}

struct Active {
    sides: (usize, usize),
    ids: (u32, u32),
    alive: Arc<AtomicBool>,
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
    next_link: u32,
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
                events: Some(tx),
                banned: HashSet::new(),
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
                .filter(|i| st.links[*i].sides == key)
                .collect();
            for i in gone.into_iter().rev() {
                Self::teardown(&mut st, i);
            }
        }
        Self::link_all(&mut st);
    }

    /// Whether `by` refused to link with `other`.
    fn banned(&self, by: usize, other: usize) -> bool {
        self.st.lock().unwrap().sides[by].banned.contains(&other)
    }

    fn link_count(&self, a: usize, b: usize) -> usize {
        let key = (a.min(b), a.max(b));
        let st = self.st.lock().unwrap();
        st.links.iter().filter(|l| l.sides == key).count()
    }

    fn command(&self, side: usize, cmd: BleCommand) {
        let mut st = self.st.lock().unwrap();
        match cmd {
            BleCommand::Start => st.sides[side].started = true,
            BleCommand::Stop => st.sides[side].started = false,
            BleCommand::Send { link, data } => {
                assert!(data.len() <= MAX_CHUNK as usize, "chunk too large");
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

    /// Links every pair in range where both advertise and scan.
    fn link_all(st: &mut State) {
        let pairs: Vec<(usize, usize)> = st.in_range.iter().copied().collect();
        for (a, b) in pairs {
            let ready = st.sides[a].started
                && st.sides[b].started
                && !st.sides[a].banned.contains(&b)
                && !st.sides[b].banned.contains(&a)
                && !st.links.iter().any(|l| l.sides == (a, b));
            if !ready {
                continue;
            }
            let (ida, idb) = (st.next_link, st.next_link + 1);
            st.next_link += 2;
            let alive = Arc::new(AtomicBool::new(true));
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
                max_chunk: MAX_CHUNK,
            });
            let ab = pipe(alive.clone(), ea.clone(), ida, eb.clone(), idb);
            let ba = pipe(alive.clone(), eb, idb, ea, ida);
            st.links.push(Active {
                sides: (a, b),
                ids: (ida, idb),
                alive,
                pipes: (ab, ba),
            });
        }
    }
}

/// One direction of a link: delivers chunks at `RATE` and confirms them to
/// the sender.
fn pipe(
    alive: Arc<AtomicBool>,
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
            next += Duration::from_secs_f64(data.len() as f64 / RATE);
            if next > tokio::time::Instant::now() + Duration::from_millis(5) {
                tokio::time::sleep_until(next).await;
            }
            if !alive.load(Ordering::SeqCst) {
                return;
            }
            let _ = from.send(BleEvent::Sent {
                link: from_link,
                count: 1,
            });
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

/// Two nodes in range of each other, paired over Bluetooth.
async fn paired_pair() -> (Arc<Radio>, Arc<Peer>, Arc<Peer>, usize, usize) {
    let radio = Arc::new(Radio::default());
    let a = start("alpha").await;
    let b = start("beta").await;
    let sa = radio.attach(&a);
    let sb = radio.attach(&b);
    radio.set_range(sa, sb, true);
    pair(&a, &b).await;
    (radio, a, b, sa, sb)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_texts_and_a_file_over_bluetooth_alone() {
    let (_radio, a, b, _, _) = paired_pair().await;
    assert_eq!(a.peer_state(&b), ConnState::Direct);
    assert_eq!(b.peer_state(&a), ConnState::Direct);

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
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_transfer_resumes_after_the_link_was_cut() {
    let (radio, a, b, sa, sb) = paired_pair().await;
    let src = b.outside().join("video.bin");
    let size = 400 * KB;
    make_file(&src, size, 8);
    let id = b.send_files(vec![src.clone()], SendTo::All).await.unwrap()[0];

    // Cut the link half way.
    assert!(wait_until(LONG, || a.bytes_done(id) >= 120 * KB as u64).await);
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
async fn a_stranger_is_disconnected_with_a_ban() {
    // `alpha` has a member that is away, so it looks for it over
    // Bluetooth; the stranger is busy pairing a device of its own.
    let (radio, a, b, sa, sb) = paired_pair().await;
    b.node.shutdown().await;
    radio.set_range(sa, sb, false);
    let stranger = start("stranger").await;
    let ss = radio.attach(&stranger);
    let _ticket = stranger.create_pairing_ticket().await.unwrap();
    radio.set_range(sa, ss, true);

    assert!(
        wait_until(Duration::from_secs(5), || radio.link_count(sa, ss) == 1).await,
        "the radio links the two"
    );
    // Neither recognizes the other: whichever reaches the recognition
    // timeout (10 s) first closes the link with a ban (the same code runs
    // on both), and the two stay apart.
    assert!(
        wait_until(Duration::from_secs(15), || radio.banned(sa, ss)
            || radio.banned(ss, sa))
        .await,
        "the link is closed with a ban"
    );
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(radio.link_count(sa, ss), 0);
    assert_eq!(a.member_count(), 2);
    assert_eq!(stranger.member_count(), 1);
}
