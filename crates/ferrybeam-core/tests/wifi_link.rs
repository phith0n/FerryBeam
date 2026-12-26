//! Integration tests: the Wi-Fi link. The nodes reach each other over a
//! relay only, with a Bluetooth radio in memory to tell whether they are
//! near each other; a platform driver in memory "starts" and "joins" a network by
//! reporting the loopback address, so the link endpoints find each other
//! there. A file that arrives on a direct path came over the link: there is
//! no other.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::{
    net::Ipv6Addr,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, Weak,
    },
    time::Duration,
};

use common::{radio::Radio, *};
use ferrybeam_core::{
    ConnState, Event, FileState, ItemId, Platform, SendTo, Tuning, WifiLinkCommand, WifiLinkDriver,
    WifiLinkEvent,
};

/// What the platform does with a `Host` or `Join`.
#[derive(Clone, Copy)]
enum Answer {
    /// `Up` after this long.
    Up(Duration),
    /// `Down`: it does not work, or the user said no.
    Down,
    /// `Up`, and the network is gone again at once.
    UpThenDown,
    /// `Up`, and the driver is taken away at once.
    UpThenDetach,
}

const AT_ONCE: Answer = Answer::Up(Duration::ZERO);

struct Platforms {
    peer: Weak<Peer>,
    answer: Answer,
    commands: Mutex<Vec<WifiLinkCommand>>,
    rt: tokio::runtime::Handle,
}

impl WifiLinkDriver for Platforms {
    fn command(&self, cmd: WifiLinkCommand) {
        let started = cmd != WifiLinkCommand::Stop;
        self.commands.lock().unwrap().push(cmd);
        if !started {
            return;
        }
        let (peer, answer) = (self.peer.clone(), self.answer);
        self.rt.spawn(async move {
            if let Answer::Up(after) = answer {
                tokio::time::sleep(after).await;
            }
            let Some(peer) = peer.upgrade() else {
                return;
            };
            if !matches!(answer, Answer::Down) {
                peer.wifi_link_event(WifiLinkEvent::Up {
                    addr: Ipv6Addr::LOCALHOST,
                    scope: 0,
                });
            }
            match answer {
                Answer::Up(_) => {}
                Answer::Down | Answer::UpThenDown => peer.wifi_link_event(WifiLinkEvent::Down),
                Answer::UpThenDetach => peer.wifi_link_detach(),
            }
        });
    }
}

impl Platforms {
    fn attach(peer: &Arc<Peer>, answer: Answer) -> Arc<Self> {
        let driver = Arc::new(Self {
            peer: Arc::downgrade(peer),
            answer,
            commands: Mutex::default(),
            rt: tokio::runtime::Handle::current(),
        });
        peer.wifi_link_attach(driver.clone());
        let host = platform_of(peer) == Platform::Windows;
        peer.wifi_link_event(WifiLinkEvent::Able { host, join: !host });
        driver
    }

    /// Networks started or joined.
    fn starts(&self) -> usize {
        let commands = self.commands.lock().unwrap();
        let starts = commands.iter().filter(|c| **c != WifiLinkCommand::Stop);
        starts.count()
    }

    fn stopped(&self) -> bool {
        self.commands.lock().unwrap().last() == Some(&WifiLinkCommand::Stop)
    }
}

fn platform_of(peer: &Peer) -> Platform {
    peer.device().unwrap().platform
}

fn on(opts: &Opts, platform: Platform, tune: fn(&mut Tuning)) -> Opts {
    Opts {
        adjust: Some(Arc::new(move |cfg| {
            cfg.platform = platform;
            tune(&mut cfg.tuning);
        })),
        ble: true,
        ..opts.clone().relay_only()
    }
}

/// A computer and a phone, paired, with nothing but the relay between them.
async fn pair_up(opts: Opts) -> (Arc<Peer>, Arc<Peer>) {
    pair_tuned(opts, |_| {}).await
}

async fn pair_tuned(opts: Opts, tune: fn(&mut Tuning)) -> (Arc<Peer>, Arc<Peer>) {
    let (radio, pc, phone) = pair_apart(opts, tune).await;
    radio.set_range(0, 1, true);
    (pc, phone)
}

/// The two (sides 0 and 1 of the radio) out of each other's reach.
async fn pair_apart(opts: Opts, tune: fn(&mut Tuning)) -> (Arc<Radio>, Arc<Peer>, Arc<Peer>) {
    let pc = Peer::start("computer", on(&opts, Platform::Windows, tune)).await;
    let phone = Peer::start("phone", on(&opts, Platform::Android, tune)).await;
    pair(&pc, &phone).await;
    let (pc, phone) = (Arc::new(pc), Arc::new(phone));
    let radio = Arc::new(Radio::default());
    radio.attach(&pc);
    radio.attach(&phone);
    (radio, pc, phone)
}

/// The id of the session with `other` once it has settled: right after
/// pairing both sides may have dialed, and one of the two sessions goes.
async fn session(p: &Peer, other: &Peer) -> Option<u64> {
    loop {
        let id = p.debug_session_id(other.id());
        tokio::time::sleep(Duration::from_secs(1)).await;
        if id.is_some() && p.debug_session_id(other.id()) == id {
            return id;
        }
    }
}

/// Long enough that a link is there before the user would be asked.
fn patient(relay: &Relay) -> Opts {
    Opts {
        relay_grace: Some(Duration::from_secs(20)),
        ..Opts::relay(relay)
    }
}

async fn send(from: &Peer, size: usize) -> ItemId {
    let path = from.outside().join(format!("file-{size}.bin"));
    make_file(&path, size, size as u64);
    from.send_files(vec![path], SendTo::All).await.unwrap()[0]
}

fn intact(from: &Peer, to: &Peer, id: ItemId) {
    let source = from.file(id).local_path.unwrap();
    assert_eq!(hash(&to.file(id).local_path.unwrap()), hash(&source));
}

/// Waits for the end of the download and returns the path of its last bytes;
/// also says whether the user was asked anything on the way.
async fn finish(
    to: &Peer,
    events: &mut ferrybeam_core::EventStream,
    id: ItemId,
) -> (ConnState, bool) {
    let mut asked = false;
    let path = wait_event(events, LONG, |ev| match ev {
        Event::RelayConfirmNeeded { .. } => {
            asked = true;
            None
        }
        Event::Error { code, message, .. } => panic!("reported: {code:?} {message}"),
        Event::TransferProgress {
            item,
            state: FileState::Done,
            path,
            ..
        } if *item == id => Some(*path),
        _ => None,
    })
    .await;
    match path {
        Some(path) => (path, asked),
        None => panic!("the file did not arrive: {}", to.report(id)),
    }
}

/// Bytes in the partial file of the only download of `p`.
fn partial(p: &Peer) -> u64 {
    part_files(&p.received_dir())
        .first()
        .and_then(|f| std::fs::metadata(f).ok())
        .map_or(0, |m| m.len())
}

/// The link's one connection was made by the host, whoever fetches on it.
fn dialed_by_the_computer(pc: &Peer, phone: &Peer) {
    let dialed = |p: &Peer| p.debug_wifi_link().map(|(dialed, _)| dialed);
    assert_eq!((dialed(pc), dialed(phone)), (Some(true), Some(false)));
}

/// The file goes over the link without anyone being asked, and the sync
/// session does not notice.
async fn goes_over_the_link(phone_receives: bool) {
    let relay = relay().await;
    let (pc, phone) = pair_up(patient(&relay)).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let (from, to) = if phone_receives {
        (&pc, &phone)
    } else {
        (&phone, &pc)
    };
    let before = session(&pc, &phone).await;
    let mut events = to.events();
    let id = send(from, 6 * MB).await;
    let (path, asked) = finish(to, &mut events, id).await;
    assert_eq!(path, ConnState::Direct);
    assert!(!asked, "no question for a file the link takes");
    intact(from, to, id);
    assert_eq!((host.starts(), joiner.starts()), (1, 1));
    assert_eq!(pc.debug_session_id(phone.id()), before);
    assert_eq!(pc.peer_state(&phone), ConnState::Relay);
    dialed_by_the_computer(&pc, &phone);

    // While it stands it takes files the other way too, small ones as well.
    let mut events = from.events();
    let back = send(to, 2 * MB).await;
    let (path, _) = finish(from, &mut events, back).await;
    assert_eq!(path, ConnState::Direct);
    intact(to, from, back);
    assert_eq!((host.starts(), joiner.starts()), (1, 1));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_phone_receives_over_the_link() {
    goes_over_the_link(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_computer_receives_over_the_link() {
    goes_over_the_link(false).await;
}

/// Both fetch a file from each other at the same time, over the one
/// connection; both had asked for the link.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn both_receive_at_once_on_one_connection() {
    let relay = relay().await;
    let (pc, phone) = pair_up(patient(&relay).slow_send(100)).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let (mut pc_events, mut phone_events) = (pc.events(), phone.events());
    let (down, up) = tokio::join!(send(&pc, 6 * MB), send(&phone, 6 * MB + 1));
    let direct = |p: &Peer| p.uploads().iter().any(|u| u.path == ConnState::Direct);
    let ok = wait_until(LONG, || direct(&pc) && direct(&phone)).await;
    assert!(ok, "{} | {}", pc.report(up), phone.report(down));
    dialed_by_the_computer(&pc, &phone);
    let (a, b) = tokio::join!(
        finish(&phone, &mut phone_events, down),
        finish(&pc, &mut pc_events, up)
    );
    assert_eq!((a.0, b.0), (ConnState::Direct, ConnState::Direct));
    intact(&pc, &phone, down);
    intact(&phone, &pc, up);
    assert_eq!((host.starts(), joiner.starts()), (1, 1));
}

/// The phone's link endpoint takes one connection, from the link's host: a
/// stranger, another member and a second one from the host are turned away,
/// and the link does not notice.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_link_endpoint_turns_everyone_else_away() {
    use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode, SecretKey};
    let relay = relay().await;
    let (pc, phone) = pair_up(patient(&relay)).await;
    let tablet = Peer::start("tablet", patient(&relay).relay_only()).await;
    pair(&pc, &tablet).await;
    synced(&[&pc, &phone, &tablet]).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let _joiner = Platforms::attach(&phone, AT_ONCE);
    let mut events = phone.events();
    let id = send(&pc, 6 * MB).await;
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    let (_, addr) = pc.debug_wifi_link().unwrap();
    for key in [
        SecretKey::generate(),
        key_of(&tablet.dir()),
        key_of(&pc.dir()),
    ] {
        let endpoint = Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .relay_mode(RelayMode::Disabled)
            .bind()
            .await
            .unwrap();
        let to = EndpointAddr::new(key_of(&phone.dir()).public()).with_ip_addr(addr);
        let conn = endpoint
            .connect(to, ferrybeam_core::ALPN_XFER)
            .await
            .unwrap();
        let closed = tokio::time::timeout(Duration::from_secs(3), conn.closed()).await;
        assert!(
            matches!(
                closed,
                Ok(iroh::endpoint::ConnectionError::ApplicationClosed(_))
            ),
            "{closed:?}"
        );
        endpoint.close().await;
    }
    let mut events = phone.events();
    let id = send(&pc, 2 * MB).await;
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    assert_eq!(host.starts(), 1);
}

/// The question about the slow line is already on screen when the link comes
/// up: the file goes on by itself.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pending_question_goes_away_with_the_link() {
    let relay = relay().await;
    let (pc, phone) = pair_up(Opts::relay(&relay)).await;
    let _host = Platforms::attach(&pc, AT_ONCE);
    let _joiner = Platforms::attach(&phone, Answer::Up(Duration::from_secs(2)));
    let mut events = phone.events();
    let id = send(&pc, 6 * MB).await;
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    let (path, asked) = finish(&phone, &mut events, id).await;
    assert!(asked);
    assert_eq!(path, ConnState::Direct);
    intact(&pc, &phone, id);
}

/// A download already running on the relay moves to the link and keeps what
/// it has.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_running_download_moves_to_the_link() {
    let relay = relay().await;
    let limit = Arc::new(AtomicU64::new(3 * MB as u64));
    let opts = Opts::relay(&relay).slow_unlimited().send_limit(&limit);
    let (pc, phone) = pair_up(opts).await;
    let _host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, Answer::Up(Duration::from_secs(1)));
    let mut events = phone.events();
    let id = send(&pc, 9 * MB).await;
    let ok = wait_until(LONG, || partial(&phone) >= 2 * MB as u64).await;
    assert!(ok, "{}", phone.report(id));
    assert!(wait_until(LONG, || joiner.starts() == 1).await);
    // The second stream reaches the limit again, over the link.
    let moved = wait_until(LONG, || {
        pc.uploads().iter().any(|u| u.path == ConnState::Direct)
    })
    .await;
    assert!(moved, "{} | {}", phone.report(id), pc.report(id));
    limit.store(u64::MAX, Ordering::Relaxed);
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    intact(&pc, &phone, id);
    let again = pc.debug_bytes_served() - 9 * MB as u64;
    assert!(again <= 2 * MB as u64, "{again} bytes were sent twice");
}

/// The user says no to the phone's prompt: the file waits for consent as
/// without the feature, and the prompt does not come back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_declined_link_changes_nothing() {
    let relay = relay().await;
    let (pc, phone) = pair_up(Opts::relay(&relay)).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, Answer::Down);
    let mut events = phone.events();
    let id = send(&pc, 6 * MB).await;
    assert!(wait_until(LONG, || joiner.starts() == 1 && host.stopped()).await);
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    // The computer wants one as well: the phone does not even answer.
    let other = send(&phone, 6 * MB + 1).await;
    pc.wait_file(other, FileState::NeedRelayConfirm).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!((host.starts(), joiner.starts()), (1, 1));
    phone.confirm_relay(id, true).unwrap();
    let (path, asked) = finish(&phone, &mut events, id).await;
    assert_eq!((path, asked), (ConnState::Relay, true));
    intact(&pc, &phone, id);
}

/// The phone runs a version without the feature (no driver: every frame is
/// ignored). The computer asks once and starts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_member_that_never_answers_gets_no_network() {
    let relay = relay().await;
    let (pc, phone) = pair_tuned(Opts::relay(&relay), |t| {
        t.wifi_link_setup_timeout = Duration::from_secs(1);
    })
    .await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let mut events = pc.events();
    let id = send(&phone, 6 * MB).await;
    pc.wait_file(id, FileState::NeedRelayConfirm).await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    // `Want`, and `End` when it gave up.
    assert_eq!(pc.debug_wifi_link_frames(), 2);
    assert!(host.commands.lock().unwrap().is_empty());
    assert_eq!(phone.debug_wifi_link_frames(), 0);
    pc.confirm_relay(id, true).unwrap();
    assert_eq!(finish(&pc, &mut events, id).await.0, ConnState::Relay);
}

/// Nothing is sent without a driver, whatever the other side asks.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_a_driver_nothing_happens() {
    let relay = relay().await;
    let (pc, phone) = pair_up(Opts::relay(&relay)).await;
    let id = send(&pc, 6 * MB).await;
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(pc.debug_wifi_link_frames(), 0);
    assert_eq!(phone.debug_wifi_link_frames(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_small_file_makes_no_link() {
    let relay = relay().await;
    let (pc, phone) = pair_up(Opts::relay(&relay)).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    // Held back on the relay, and still not worth a link.
    let id = send(&pc, 3 * MB).await;
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!((host.starts(), joiner.starts()), (0, 0));
    assert_eq!(phone.debug_wifi_link_frames(), 0);
}

/// Starts a 9 MiB file from the computer and returns once the link has
/// carried 4 MiB of it, where the sender stops until `limit` is raised.
async fn half_way(pc: &Peer, phone: &Peer) -> ItemId {
    let id = send(pc, 9 * MB).await;
    let ok = wait_until(LONG, || {
        partial(phone) >= 3 * MB as u64 && pc.uploads().iter().any(|u| u.path == ConnState::Direct)
    })
    .await;
    assert!(ok, "{} | {}", phone.report(id), pc.report(id));
    id
}

/// The network goes away in the middle of a transfer: the file is held on
/// the relay by the usual rule and goes on from where it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lost_network_leaves_the_file_to_the_usual_rules() {
    let relay = relay().await;
    let limit = Arc::new(AtomicU64::new(4 * MB as u64));
    let opts = Opts {
        relay_grace: Some(Duration::from_secs(5)),
        ..Opts::relay(&relay)
    };
    let (pc, phone) = pair_up(opts.send_limit(&limit)).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let before = session(&pc, &phone).await;
    let mut events = phone.events();
    let id = half_way(&pc, &phone).await;
    // For good: a link that was ready may be made again right away.
    phone.wifi_link_event(WifiLinkEvent::Able {
        host: false,
        join: false,
    });
    phone.wifi_link_event(WifiLinkEvent::Down);
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    let kept = partial(&phone);
    assert!(kept >= 3 * MB as u64, "kept {kept}");
    assert!(host.stopped(), "the other side was told");
    limit.store(u64::MAX, Ordering::Relaxed);
    phone.confirm_relay(id, true).unwrap();
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Relay);
    intact(&pc, &phone, id);
    assert_eq!((host.starts(), joiner.starts()), (1, 1));
    assert_eq!(pc.debug_session_id(phone.id()), before);
}

/// The link goes silent (the computer's node stands still for a few
/// seconds): the phone gives the link up long before the session would be,
/// and the file goes on over the relay.
#[test]
fn a_silent_link_is_noticed_and_left() {
    let runtime = |threads| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(threads)
            .enable_all()
            .build()
            .unwrap()
    };
    let frozen = runtime(1);
    runtime(4).block_on(async {
        let relay = relay().await;
        let limit = Arc::new(AtomicU64::new(4 * MB as u64));
        let opts = Opts::relay(&relay).slow_unlimited().send_limit(&limit);
        let tune = |t: &mut Tuning| {
            t.wifi_link_idle_timeout = Duration::from_secs(1);
            t.wifi_link_keep_alive = Duration::from_millis(200);
        };
        let pc = Peer::start("computer", on(&opts, Platform::Windows, tune));
        let pc = Arc::new(frozen.spawn(pc).await.unwrap());
        let phone = on(&opts, Platform::Android, tune);
        let phone = Arc::new(Peer::start("phone", phone).await);
        pair(&pc, &phone).await;
        let radio = Arc::new(Radio::default());
        let sides = (radio.attach(&pc), radio.attach(&phone));
        radio.set_range(sides.0, sides.1, true);
        let _host = Platforms::attach(&pc, AT_ONCE);
        let joiner = Platforms::attach(&phone, AT_ONCE);
        let before = session(&phone, &pc).await;
        let mut events = phone.events();
        // On the relay the file runs up to the limit first; the link takes
        // over there.
        let id = half_way(&pc, &phone).await;
        frozen.spawn(async { std::thread::sleep(Duration::from_secs(5)) });
        let started = std::time::Instant::now();
        assert!(wait_until(LONG, || joiner.stopped()).await);
        let noticed = started.elapsed();
        assert!(noticed < Duration::from_secs(4), "after {noticed:?}");
        limit.store(u64::MAX, Ordering::Relaxed);
        assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Relay);
        intact(&pc, &phone, id);
        assert_eq!(phone.debug_session_id(pc.id()), before);
        assert_eq!(joiner.starts(), 1);

        // Stopping a node does not wait for a link endpoint that gets no
        // answer. (A ready link ends without a pause, so there is a new one.)
        limit.store(4 * MB as u64, Ordering::Relaxed);
        half_way(&pc, &phone).await;
        frozen.spawn(async { std::thread::sleep(Duration::from_secs(8)) });
        let started = std::time::Instant::now();
        phone.shutdown().await;
        let took = started.elapsed();
        assert!(took < Duration::from_millis(2500), "{took:?}");
        assert!(joiner.stopped());
        pc.shutdown().await;
    });
    frozen.shutdown_background();
}

/// Nobody uses the link any more: it ends on both sides, and the next large
/// file makes a new one right away.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_link_ends_and_can_be_made_again() {
    let relay = relay().await;
    let (pc, phone) = pair_tuned(patient(&relay), |t| {
        t.wifi_link_idle = Duration::from_secs(2);
    })
    .await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let mut events = pc.events();
    let id = send(&phone, 6 * MB).await;
    assert_eq!(finish(&pc, &mut events, id).await.0, ConnState::Direct);
    assert!(!host.stopped());
    assert!(wait_until(LONG, || host.stopped() && joiner.stopped()).await);
    let again = send(&phone, 6 * MB + 1).await;
    assert_eq!(finish(&pc, &mut events, again).await.0, ConnState::Direct);
    assert_eq!(host.starts(), 2);
}

/// Removing the member, detaching the driver and stopping the node each end
/// a link that is up, on both sides.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_link_does_not_outlive_what_it_needs() {
    let relay = relay().await;
    for what in ["remove", "detach", "shutdown"] {
        let (pc, phone) = pair_up(patient(&relay)).await;
        let host = Platforms::attach(&pc, AT_ONCE);
        let joiner = Platforms::attach(&phone, AT_ONCE);
        let id = send(&pc, 6 * MB).await;
        phone.wait_file(id, FileState::Done).await;
        assert!(!host.stopped() && !joiner.stopped());
        match what {
            "remove" => pc.remove_member(phone.id()).await.unwrap(),
            "detach" => pc.wifi_link_detach(),
            _ => {
                pc.shutdown().await;
                assert!(host.stopped(), "stopped when shutdown returns");
            }
        }
        let ok = wait_until(LONG, || host.stopped() && joiner.stopped()).await;
        assert!(ok, "after {what}");
    }
}

fn far(t: &mut Tuning) {
    t.wifi_link_near_wait = Duration::from_secs(3);
}

/// The two ends of the internet: the computer hears the phone's `Want`, and
/// neither starts anything. Both leave it at that for a while, and Bluetooth
/// is not kept busy.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devices_apart_make_no_link() {
    let relay = relay().await;
    let (radio, pc, phone) = pair_apart(Opts::relay(&relay), far).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let id = send(&pc, 6 * MB).await;
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    let looking = |side| radio.switches(side).last() == Some(&Some(true));
    assert!(wait_until(LONG, || looking(0) && looking(1)).await);
    let quiet = |side| radio.switches(side).last() == Some(&None);
    assert!(wait_until(LONG, || quiet(0) && quiet(1)).await);
    // `Want`, and `End` when it gave up.
    assert!(wait_until(LONG, || phone.debug_wifi_link_frames() == 2).await);
    let sent = phone.debug_wifi_link_frames();
    // They meet now, too late for this attempt.
    radio.set_range(0, 1, true);
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!((host.starts(), joiner.starts()), (0, 0));
    assert_eq!(phone.debug_wifi_link_frames(), sent);
    assert!(quiet(0) && quiet(1));
    assert_eq!(phone.file_state(id), Some(FileState::NeedRelayConfirm));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devices_that_find_each_other_in_time_make_a_link() {
    let relay = relay().await;
    let (radio, pc, phone) = pair_apart(patient(&relay), |_| {}).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let _joiner = Platforms::attach(&phone, AT_ONCE);
    let mut events = phone.events();
    let id = send(&pc, 6 * MB).await;
    assert!(wait_until(LONG, || phone.debug_wifi_link_frames() > 0).await);
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(host.starts(), 0);
    radio.set_range(0, 1, true);
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    // The link does not need Bluetooth any more.
    radio.set_range(0, 1, false);
    let next = send(&pc, 5 * MB).await;
    assert_eq!(finish(&phone, &mut events, next).await.0, ConnState::Direct);
    assert_eq!(host.starts(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn without_bluetooth_no_link_is_wanted() {
    let relay = relay().await;
    let (radio, pc, phone) = pair_apart(Opts::relay(&relay), |_| {}).await;
    radio.set_range(0, 1, true);
    radio.set_adapter(0, false);
    radio.set_adapter(1, false);
    let _host = Platforms::attach(&pc, AT_ONCE);
    let _joiner = Platforms::attach(&phone, AT_ONCE);
    let id = send(&pc, 6 * MB).await;
    phone.wait_file(id, FileState::NeedRelayConfirm).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(phone.debug_wifi_link_frames(), 0);
    assert_eq!(pc.debug_wifi_link_frames(), 0);
}

/// The usual case at home: the session has been on the relay for so long
/// that Bluetooth links nobody uses are closed right away. The one that
/// shows that the devices are near stays while the link is being made, and
/// goes afterwards.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "2 minutes"]
async fn a_long_session_on_the_relay_does_not_hide_that_the_other_is_near() {
    let relay = relay().await;
    let (radio, pc, phone) = pair_apart(patient(&relay), |_| {}).await;
    radio.set_range(0, 1, true);
    tokio::time::sleep(Duration::from_secs(125)).await;
    let _host = Platforms::attach(&pc, Answer::Up(Duration::from_secs(5)));
    let _joiner = Platforms::attach(&phone, AT_ONCE);
    let mut events = phone.events();
    let id = send(&pc, 6 * MB).await;
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    assert!(wait_until(LONG, || radio.link_count(0, 1) == 0).await);
    assert_eq!(radio.links_made(0, 1), 1);
}

/// With nothing to do the feature does not even look at the clock.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_idle_device_is_left_asleep() {
    let relay = relay().await;
    let (pc, phone) = pair_up(patient(&relay)).await;
    let _host = Platforms::attach(&pc, AT_ONCE);
    let _joiner = Platforms::attach(&phone, AT_ONCE);
    // Settled, with a finished small file behind them.
    session(&pc, &phone).await;
    let id = send(&pc, 200 * KB).await;
    phone.wait_file(id, FileState::Done).await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    let wakes = || (pc.debug_wifi_link_wakes(), phone.debug_wifi_link_wakes());
    let before = wakes();
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(wakes(), before);
}

/// A changed relay setting restarts the main endpoint: the link and the file
/// on it go on.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_main_endpoint_restarting_leaves_the_link_alone() {
    use ferrybeam_core::{RelayChoice, Settings};
    let relay = relay().await;
    let limit = Arc::new(AtomicU64::new(4 * MB as u64));
    let (pc, phone) = pair_up(patient(&relay).send_limit(&limit)).await;
    let host = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let mut events = phone.events();
    let id = half_way(&pc, &phone).await;
    let link = pc.debug_wifi_link();
    for p in [&pc, &phone] {
        let before = session(&pc, &phone).await;
        // (Tests keep their own relay whatever the setting says.)
        let relay = RelayChoice::Custom("https://relay.invalid".into());
        let settings = Settings {
            relay,
            ..p.settings()
        };
        p.set_settings(settings).await.unwrap();
        assert_ne!(session(&pc, &phone).await, before, "it did restart");
    }
    assert_eq!(pc.debug_wifi_link(), link);
    limit.store(u64::MAX, Ordering::Relaxed);
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    intact(&pc, &phone, id);
    assert_eq!(pc.debug_bytes_served(), 9 * MB as u64, "in one go");
    assert!(!host.stopped() && !joiner.stopped());
}

/// The network goes, or the driver does, while the link endpoint is only
/// being made.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_endpoint_made_too_late_is_dropped() {
    let relay = relay().await;
    for answer in [Answer::UpThenDown, Answer::UpThenDetach] {
        let (pc, phone) = pair_up(Opts::relay(&relay)).await;
        let host = Platforms::attach(&pc, AT_ONCE);
        let joiner = Platforms::attach(&phone, answer);
        let mut events = phone.events();
        let id = send(&pc, 6 * MB).await;
        assert!(wait_until(LONG, || joiner.starts() == 1 && host.stopped()).await);
        phone.wait_file(id, FileState::NeedRelayConfirm).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(pc.debug_wifi_link(), None);
        assert_eq!(phone.debug_wifi_link(), None);
        phone.confirm_relay(id, true).unwrap();
        assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Relay);
        assert_eq!((host.starts(), joiner.starts()), (1, 1));
    }
}

/// The app attaches a new driver while the old one's link is up: that link
/// ends on both sides, and the next one is made with the new driver.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_new_driver_starts_over() {
    let relay = relay().await;
    let (pc, phone) = pair_up(patient(&relay)).await;
    let old = Platforms::attach(&pc, AT_ONCE);
    let joiner = Platforms::attach(&phone, AT_ONCE);
    let mut events = phone.events();
    let id = send(&pc, 6 * MB).await;
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    let new = Platforms::attach(&pc, AT_ONCE);
    assert!(wait_until(LONG, || old.stopped() && joiner.stopped()).await);
    assert_eq!(new.starts(), 0);
    let id = send(&pc, 6 * MB + 1).await;
    assert_eq!(finish(&phone, &mut events, id).await.0, ConnState::Direct);
    assert_eq!((old.starts(), new.starts()), (1, 1));
}

/// A second phone wants a link while the computer has one: it is told so at
/// once, and gets its own when the first is gone.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_phone_waits_its_turn() {
    let relay = relay().await;
    let tune = |t: &mut Tuning| {
        t.wifi_link_idle = Duration::from_secs(4);
        t.wifi_link_retry_after = Duration::from_secs(2);
    };
    let (radio, pc, phone) = pair_apart(patient(&relay), tune).await;
    let second = on(&patient(&relay), Platform::Android, tune);
    let second = Arc::new(Peer::start("second", second).await);
    pair(&pc, &second).await;
    synced(&[&pc, &phone, &second]).await;
    let side = radio.attach(&second);
    radio.set_range(0, 1, true);
    radio.set_range(0, side, true);
    let host = Platforms::attach(&pc, AT_ONCE);
    let _joiner = Platforms::attach(&phone, AT_ONCE);
    let joiner = Platforms::attach(&second, AT_ONCE);
    let file = |size| {
        let path = pc.outside().join(format!("file-{size}.bin"));
        make_file(&path, size, 1);
        vec![path]
    };
    let mut events = (phone.events(), second.events());
    let to = SendTo::Devices(vec![phone.id()]);
    let first = pc.send_files(file(6 * MB), to).await.unwrap()[0];
    assert_eq!(
        finish(&phone, &mut events.0, first).await.0,
        ConnState::Direct
    );
    let to = SendTo::Devices(vec![second.id()]);
    let frames = pc.debug_wifi_link_frames();
    let next = pc.send_files(file(7 * MB), to).await.unwrap()[0];
    let told = wait_until(LONG, || pc.debug_wifi_link_frames() > frames).await;
    assert!(told && host.starts() == 1 && joiner.starts() == 0);
    assert!(pc.debug_wifi_link().is_some(), "the first link stands");
    assert_eq!(
        finish(&second, &mut events.1, next).await.0,
        ConnState::Direct
    );
    assert_eq!((host.starts(), joiner.starts()), (2, 1));
}
