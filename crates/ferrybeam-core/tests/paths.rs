//! Integration tests: pairing and reconnecting when a direct address of the
//! other device is unreachable, or reachable in one direction only, and only
//! the relay works both ways.
//!
//! A "one-way" address is a UDP forwarder on loopback: what is sent to it is
//! passed on to the real device, what the device answers is dropped. That is
//! what a guest Wi-Fi does when it lets packets from the office network in
//! but not back out.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::{net::SocketAddr, sync::Arc};

use common::*;
use ferrybeam_core::{store::Store, ticket::PairingTicket, ConnState, Node};
use tokio::net::UdpSocket;

/// A UDP forwarder: datagrams sent to [`OneWay::addr`] go on to `target`;
/// everything `target` sends back is dropped. With `forward = false` it
/// drops everything (a black hole).
struct OneWay {
    addr: SocketAddr,
    task: tokio::task::JoinHandle<()>,
    forwarded: Arc<std::sync::atomic::AtomicU64>,
}

impl OneWay {
    async fn start(target: SocketAddr, forward: bool) -> OneWay {
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let addr = sock.local_addr().unwrap();
        let forwarded = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let count = forwarded.clone();
        let task = tokio::spawn(async move {
            let mut buf = vec![0u8; 65536];
            loop {
                let Ok((n, from)) = sock.recv_from(&mut buf).await else {
                    return;
                };
                if forward && from != target {
                    let _ = sock.send_to(&buf[..n], target).await;
                    count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
            }
        });
        OneWay {
            addr,
            task,
            forwarded,
        }
    }

    fn forwarded(&self) -> u64 {
        self.forwarded.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl Drop for OneWay {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// The loopback address of `node`'s IPv4 socket.
fn loopback_addr(node: &Node) -> SocketAddr {
    let port = node
        .device()
        .unwrap()
        .direct_addrs
        .iter()
        .filter_map(|a| a.parse::<SocketAddr>().ok())
        .find(|a| a.is_ipv4())
        .expect("an IPv4 address")
        .port();
    SocketAddr::from(([127, 0, 0, 1], port))
}

/// `ticket` with its direct addresses replaced by `addrs`.
fn with_addrs(ticket: &str, addrs: Vec<SocketAddr>) -> String {
    let mut t = PairingTicket::decode(ticket).unwrap();
    t.direct_addrs = addrs;
    t.encode()
}

/// The ticket names a direct address that delivers to the host but never
/// back (the field report: office Mac joining a phone on guest Wi-Fi). The
/// join must go through the relay instead of hanging on that address.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_works_when_the_direct_address_is_one_way() {
    let relay = relay().await;
    let host = Peer::start("host", Opts::relay(&relay)).await;
    let joiner = Peer::start("joiner", Opts::relay(&relay)).await;
    host.wait_relay().await;
    joiner.wait_relay().await;
    let one_way = OneWay::start(loopback_addr(&host), true).await;
    let ticket = host.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let ticket = with_addrs(&ticket, vec![one_way.addr]);

    let started = std::time::Instant::now();
    answering(&host.node, true, joiner.pair(&ticket))
        .await
        .expect("join succeeds over the relay");
    eprintln!(
        "joined after {:?}; {} datagrams went through the one-way address",
        started.elapsed(),
        one_way.forwarded()
    );
    synced(&[&host, &joiner]).await;
    joiner
        .send_text("over the relay", ferrybeam_core::SendTo::All)
        .unwrap();
    let ok = wait_until(LONG, || host.texts() == ["over the relay"]).await;
    assert!(ok);
}

/// Same, with an address that swallows everything.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_works_when_the_direct_address_is_a_black_hole() {
    let relay = relay().await;
    let host = Peer::start("host", Opts::relay(&relay)).await;
    let joiner = Peer::start("joiner", Opts::relay(&relay)).await;
    host.wait_relay().await;
    joiner.wait_relay().await;
    let hole = OneWay::start(loopback_addr(&host), false).await;
    let ticket = host.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let ticket = with_addrs(&ticket, vec![hole.addr]);
    answering(&host.node, true, joiner.pair(&ticket))
        .await
        .expect("join succeeds over the relay");
    synced(&[&host, &joiner]).await;
}

/// The ticket's relay cannot be reached (no internet, relay down), the
/// direct address works: the join still succeeds, over the direct path.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pairing_falls_back_to_the_direct_address_when_the_relay_is_dead() {
    let relay = relay().await;
    let host = Peer::start("host", Opts::relay(&relay)).await;
    // The joiner cannot reach any relay either (nothing listens there).
    let dead: iroh::RelayUrl = "https://127.0.0.1:9/".parse().unwrap();
    let joiner = Peer::start(
        "joiner",
        Opts {
            relay: Some(iroh::RelayMap::from(dead.clone())),
            ..Opts::default()
        },
    )
    .await;
    host.wait_relay().await;
    let ticket = host.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let mut t = PairingTicket::decode(&ticket).unwrap();
    t.relay_url = Some(dead.to_string());
    t.direct_addrs = vec![loopback_addr(&host)];
    let started = std::time::Instant::now();
    answering(&host.node, true, joiner.pair(&t.encode()))
        .await
        .expect("join succeeds directly");
    // The relay had its head start first.
    let took = started.elapsed();
    assert!(took >= std::time::Duration::from_secs(4), "{took:?}");
    synced(&[&host, &joiner]).await;
}

/// Only addresses of paths that worked both ways are remembered for later
/// connections: the one-way address from the ticket is not (offering it to
/// iroh again would stall every later dial the same way).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_way_ticket_address_is_not_remembered() {
    let relay = relay().await;
    let host = Peer::start("host", Opts::relay(&relay)).await;
    let joiner = Peer::start("joiner", Opts::relay(&relay)).await;
    host.wait_relay().await;
    joiner.wait_relay().await;
    let one_way = OneWay::start(loopback_addr(&host), true).await;
    let ticket = host.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let ticket = with_addrs(&ticket, vec![one_way.addr]);
    answering(&host.node, true, joiner.pair(&ticket))
        .await
        .expect("join succeeds");
    synced(&[&host, &joiner]).await;
    let host_id = host.id();
    let joiner_id = joiner.id();

    let stopped = joiner.stop().await;
    let store = Store::open(&stopped.dir().join("ferrybeam.db"), joiner_id).unwrap();
    let remembered = store.peer_addrs(&host_id).unwrap();
    drop(store);
    assert!(
        !remembered.contains(&one_way.addr.to_string()),
        "remembered {remembered:?}"
    );
    // And the restarted joiner gets back in touch.
    let joiner = stopped.start().await;
    let ok = wait_until(LONG, || joiner.peer_state(&host) != ConnState::Offline).await;
    assert!(ok, "joiner reconnects");
}

/// A ticket asked for right after start-up names the relay: it waits for
/// the relay connection instead of going out with local addresses only.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ticket_made_right_after_start_names_the_relay() {
    let relay = relay().await;
    let host = Peer::start("host", Opts::relay(&relay)).await;
    let known_at_start = host.device().unwrap().relay_url.is_some();
    let ticket =
        PairingTicket::decode(&host.create_pairing_ticket(TicketKind::Text).await.unwrap())
            .unwrap();
    eprintln!("relay known right after start: {known_at_start}");
    assert!(ticket.relay_url.is_some(), "{ticket:?}");
    // A device that has no direct path at all pairs over that relay.
    let joiner = Peer::start("joiner", Opts::relay(&relay).relay_only()).await;
    joiner.wait_relay().await;
    answering(&host.node, true, joiner.pair(&ticket.encode()))
        .await
        .expect("join over the relay");
}

/// Without relays (the `Offline` policy) a ticket is made at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ticket_does_not_wait_without_relays() {
    let host = Peer::start("host", Opts::offline()).await;
    let started = std::time::Instant::now();
    let ticket =
        PairingTicket::decode(&host.create_pairing_ticket(TicketKind::Text).await.unwrap())
            .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    assert!(ticket.relay_url.is_none());
    assert!(!ticket.direct_addrs.is_empty());
}

/// When the relay cannot be reached (no internet), the wait is bounded and
/// counted from the start of the network: later tickets come at once,
/// until the network changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ticket_wait_for_an_unreachable_relay_is_bounded() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let dead: iroh::RelayUrl = "https://127.0.0.1:9/".parse().unwrap();
    let opts = Opts {
        relay: Some(iroh::RelayMap::from(dead)),
        ..Opts::default()
    };
    let mut cfg = config(dir.path(), "host", &opts);
    cfg.tuning.ticket_relay_wait = Duration::from_millis(1500);
    let started = Instant::now();
    let node = Node::start(cfg).await.unwrap();
    let ticket =
        PairingTicket::decode(&node.create_pairing_ticket(TicketKind::Text).await.unwrap())
            .unwrap();
    let first = started.elapsed();
    assert!(
        first >= Duration::from_millis(1400) && first < Duration::from_secs(4),
        "{first:?}"
    );
    assert!(!ticket.direct_addrs.is_empty());

    let again = Instant::now();
    node.create_pairing_ticket(TicketKind::Text).await.unwrap();
    assert!(
        again.elapsed() < Duration::from_millis(300),
        "{:?}",
        again.elapsed()
    );

    // A network change starts the wait again.
    node.network_changed().await;
    let after_change = Instant::now();
    node.create_pairing_ticket(TicketKind::Text).await.unwrap();
    assert!(
        after_change.elapsed() >= Duration::from_millis(1000),
        "{:?}",
        after_change.elapsed()
    );
    node.shutdown().await;
}

/// Both devices restart and pick a home relay the other one does not know
/// about (they only learn each other's relay over a connection, and there is
/// none). The field report: phone moved from usw1 to euc1, the Mac from euc1
/// to aps1, and each kept dialing the other's old relay for minutes. Dialing
/// every relay of the configured set finds the other device anyway.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn devices_find_each_other_after_both_changed_relays() {
    let first = relay().await;
    let second = relay().await;
    // Relay only: no direct path can paper over the problem.
    let a = Peer::start("alpha", Opts::relay(&first).relay_only()).await;
    let b = Peer::start("beta", Opts::relay(&first).relay_only()).await;
    pair(&a, &b).await;
    let a_id = a.id();
    let b_id = b.id();
    let mut a = a.stop().await;
    let mut b = b.stop().await;

    // The first relay goes away; both devices are configured with the same
    // two relays and end up on the second one, while each remembers the
    // other on the first.
    drop(first);
    let both = iroh::RelayMap::from_iter(first_and_second_urls(&a.opts, &second));
    a.opts.relay = Some(both.clone());
    b.opts.relay = Some(both);
    let a = a.start().await;
    let b = b.start().await;
    a.wait_relay().await;
    b.wait_relay().await;
    let second_url = second.map.urls::<Vec<_>>()[0].to_string();
    assert_eq!(
        a.device().unwrap().relay_url.as_deref(),
        Some(second_url.as_str())
    );
    assert_eq!(
        b.device().unwrap().relay_url.as_deref(),
        Some(second_url.as_str())
    );
    let stale = |p: &Peer, other| {
        p.circle()
            .unwrap()
            .members
            .into_iter()
            .find(|m| m.id == other)
            .and_then(|m| m.relay_url)
    };
    assert_ne!(stale(&a, b_id).as_deref(), Some(second_url.as_str()));
    assert_ne!(stale(&b, a_id).as_deref(), Some(second_url.as_str()));

    let ok = wait_until(LONG, || {
        a.peer_state(&b) != ConnState::Offline && b.peer_state(&a) != ConnState::Offline
    })
    .await;
    assert!(ok, "the devices did not find each other");
    // And they learn where the other one is now.
    let ok = wait_until(LONG, || {
        stale(&a, b_id).as_deref() == Some(second_url.as_str())
            && stale(&b, a_id).as_deref() == Some(second_url.as_str())
    })
    .await;
    assert!(ok, "relay change not announced");
}

/// The relay URLs of the first map in `opts` followed by `second`'s.
fn first_and_second_urls(opts: &Opts, second: &Relay) -> Vec<iroh::RelayUrl> {
    let mut urls: Vec<iroh::RelayUrl> = opts.relay.as_ref().unwrap().urls();
    urls.extend(second.map.urls::<Vec<_>>());
    urls
}
