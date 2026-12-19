//! A peer process dies without saying goodbye and comes straight back: the
//! surviving side still holds the dead connection and must not let it keep
//! the new one out.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use ferrybeam_core::{proto, ConnState, DeviceId, PlainKeyProtector, ALPN_SYNC};
use iroh::{
    endpoint::{presets, Connection, ConnectionError, RecvStream, SendStream},
    Endpoint, EndpointAddr, RelayMode, TransportAddr,
};
use prost::Message;
use tokio::runtime::Runtime;

fn runtime() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

/// How long until both sides are connected and in sync again.
async fn time_to_sync(a: &Peer, b: &Peer, limit: Duration) -> Option<Duration> {
    let started = Instant::now();
    let (a_id, b_id) = (a.id(), b.id());
    let ok = wait_until(limit, || {
        let sees = |p: &Peer, other| {
            p.circle().is_ok_and(|c| {
                c.members
                    .iter()
                    .any(|m| m.id == other && m.state != ConnState::Offline && m.in_sync)
            })
        };
        sees(a, b_id) && sees(b, a_id)
    })
    .await;
    ok.then(|| started.elapsed())
}

#[test]
fn crashed_peer_reconnects_at_once_whoever_dialed_the_old_session() {
    let driver = runtime();
    let relay = driver.block_on(relay());
    let rt_x = runtime();
    let rt_y = runtime();
    let x = rt_x.block_on(Peer::start("x", Opts::relay(&relay)));
    let y = rt_y.block_on(Peer::start("y", Opts::relay(&relay)));
    // The survivor is the device with the smaller id: that is the side whose
    // own dial wins a tie, i.e. the side that used to turn the restarted
    // peer away.
    let (mut survivor, mut rt_survivor, mut crasher, mut rt_crasher) = if x.id() < y.id() {
        (x, rt_x, y, rt_y)
    } else {
        (y, rt_y, x, rt_x)
    };
    driver.block_on(pair(&survivor, &crasher));
    survivor.say("before any crash");
    driver.block_on(synced(&[&survivor, &crasher]));
    let limit = Duration::from_secs(8);

    for round in 0..3 {
        // Arrange for the session to be one the survivor dialed itself. A
        // clean restart of the survivor makes it dial first; repeat until
        // the tie really went that way.
        let mut arranged = false;
        for _ in 0..6 {
            if survivor.debug_session_dialer(crasher.id()) == Some(survivor.id()) {
                arranged = true;
                break;
            }
            let stopped = rt_survivor.block_on(survivor.stop());
            rt_survivor = runtime();
            survivor = rt_survivor.block_on(stopped.start());
            driver
                .block_on(time_to_sync(&survivor, &crasher, Duration::from_secs(20)))
                .expect("reconnect after a clean restart");
        }
        assert!(
            arranged,
            "could not arrange a session dialed by the survivor"
        );

        // The crasher's process is killed and started again immediately.
        let dead = crasher.crash(rt_crasher);
        rt_crasher = runtime();
        crasher = rt_crasher.block_on(dead.start());
        let took = driver.block_on(time_to_sync(&survivor, &crasher, limit));
        assert!(
            took.is_some(),
            "round {round}: no reconnect within {limit:?} after a crash (old session dialed by the survivor)"
        );

        // Second crash right away: now the old session is one the crasher
        // dialed. This direction must be just as quick.
        assert_eq!(
            survivor.debug_session_dialer(crasher.id()),
            Some(crasher.id())
        );
        let dead = crasher.crash(rt_crasher);
        rt_crasher = runtime();
        crasher = rt_crasher.block_on(dead.start());
        let took = driver.block_on(time_to_sync(&survivor, &crasher, limit));
        assert!(
            took.is_some(),
            "round {round}: no reconnect within {limit:?} after a crash (old session dialed by the crasher)"
        );

        // And messages still get through.
        let text = format!("after crash round {round}");
        let id = crasher.say(&text);
        driver.block_on(synced(&[&survivor, &crasher]));
        driver.block_on(survivor.wait_holds(id));
        assert_eq!(survivor.texts().last(), Some(&text));
    }
    rt_survivor.block_on(survivor.shutdown());
    rt_crasher.block_on(crasher.shutdown());
}

// ---------------------------------------------------------------- probe

async fn send_frame<M: Message>(send: &mut SendStream, msg: &M) {
    let body = msg.encode_to_vec();
    send.write_all(&(body.len() as u32).to_be_bytes())
        .await
        .unwrap();
    send.write_all(&body).await.unwrap();
}

async fn read_frame(recv: &mut RecvStream) -> Option<proto::SyncFrame> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.ok()?;
    let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut body).await.ok()?;
    proto::SyncFrame::decode(body.as_slice()).ok()
}

/// A hello without a roster (the node knows the device already).
fn hello(instance: &[u8]) -> proto::SyncFrame {
    proto::SyncFrame {
        kind: Some(proto::sync_frame::Kind::Hello(proto::SyncHello {
            roster: None,
            instance: instance.to_vec(),
        })),
    }
}

/// Reads frames forever, answering pings while `answering` is set. The
/// streams stay open either way.
async fn serve_frames(
    mut send: SendStream,
    mut recv: RecvStream,
    answering: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    use std::sync::atomic::Ordering;
    while let Some(frame) = read_frame(&mut recv).await {
        if !answering.load(Ordering::Relaxed) {
            continue;
        }
        if let Some(proto::sync_frame::Kind::Ping(ping)) = frame.kind {
            let pong = proto::SyncFrame {
                kind: Some(proto::sync_frame::Kind::Pong(ping)),
            };
            send_frame(&mut send, &pong).await;
        }
    }
}

async fn close_code(conn: &Connection, within: Duration) -> Option<u64> {
    match tokio::time::timeout(within, conn.closed()).await {
        Ok(ConnectionError::ApplicationClosed(close)) => Some(close.error_code.into_inner()),
        _ => None,
    }
}

/// The peer did not restart (same instance value), but the connection this
/// device dialed to it has gone silent: e.g. a phone that switched networks.
/// A second connection from the peer is turned away only while the old one
/// still answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn silent_session_is_replaced_but_a_live_one_is_kept() {
    const DUPLICATE: u64 = 2;
    let relay = relay().await;
    let x = Peer::start("x", Opts::relay(&relay)).await;
    let y = Peer::start("y", Opts::relay(&relay)).await;
    // The node under test has the smaller id (its own dial wins ties); the
    // other device is then played by a hand-driven endpoint.
    let (node, other) = if x.id() < y.id() { (x, y) } else { (y, x) };
    pair(&node, &other).await;
    node.wait_relay().await;
    other.wait_relay().await;
    synced(&[&node, &other]).await;
    let other_id = other.id();
    // The node must have learned the other device's relay before that
    // device is replaced by the hand-driven endpoint (on a new port).
    let ok = wait_until(LONG, || {
        node.circle().is_ok_and(|c| {
            c.members
                .iter()
                .any(|m| m.id == other_id && m.relay_url.is_some())
        })
    })
    .await;
    assert!(ok, "relay of the other device is known");
    let other_stopped = other.stop().await;
    let (key, _) =
        ferrybeam_core::keystore::load_or_create(&other_stopped.dir(), &PlainKeyProtector).unwrap();
    assert_eq!(DeviceId::from(key.public()), other_id);
    let raw = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .alpns(vec![ALPN_SYNC.to_vec()])
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .unwrap();
    raw.online().await;
    let instance = [7u8; 16];

    // 1. The node dials "the other device" and gets a session it dialed.
    let first = tokio::time::timeout(LONG, raw.accept())
        .await
        .expect("the node dials the peer")
        .expect("endpoint open")
        .await
        .expect("handshake");
    let (mut send, mut recv) = first.accept_bi().await.unwrap();
    let their_hello = read_frame(&mut recv).await.expect("hello");
    assert!(matches!(
        their_hello.kind,
        Some(proto::sync_frame::Kind::Hello(ref h)) if h.instance.len() == 16
    ));
    send_frame(&mut send, &hello(&instance)).await;
    let ok = wait_until(LONG, || {
        node.debug_session_dialer(other_id) == Some(node.id())
    })
    .await;
    assert!(ok, "the node has a session it dialed itself");
    let answering = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let _responder = tokio::spawn(serve_frames(send, recv, answering.clone()));

    // 2. A second connection from the same instance while the first one
    //    answers: a duplicate, turned away.
    let node_addr = {
        let info = node.device().unwrap();
        let addrs = info
            .direct_addrs
            .iter()
            .filter_map(|a| a.parse().ok())
            .map(TransportAddr::Ip);
        EndpointAddr::from_parts(info.id.to_public().unwrap(), addrs)
    };
    let second = raw.connect(node_addr.clone(), ALPN_SYNC).await.unwrap();
    let (mut send2, mut recv2) = second.open_bi().await.unwrap();
    send_frame(&mut send2, &hello(&instance)).await;
    let reply = read_frame(&mut recv2).await.expect("hello back");
    assert!(matches!(
        reply.kind,
        Some(proto::sync_frame::Kind::Hello(_))
    ));
    assert_eq!(
        close_code(&second, Duration::from_secs(5)).await,
        Some(DUPLICATE),
        "the second connection is closed as a duplicate"
    );
    assert!(first.close_reason().is_none(), "the live session is kept");
    assert_eq!(node.debug_session_dialer(other_id), Some(node.id()));

    // 3. The first connection goes silent (still open, nobody answers).
    //    The next connection takes over after the probe times out.
    answering.store(false, std::sync::atomic::Ordering::Relaxed);
    let third = raw.connect(node_addr, ALPN_SYNC).await.unwrap();
    let (mut send3, mut recv3) = third.open_bi().await.unwrap();
    send_frame(&mut send3, &hello(&instance)).await;
    let reply = read_frame(&mut recv3).await.expect("hello back");
    assert!(matches!(
        reply.kind,
        Some(proto::sync_frame::Kind::Hello(_))
    ));
    assert_eq!(
        close_code(&first, Duration::from_secs(6)).await,
        Some(DUPLICATE),
        "the silent session is dropped in favour of the new connection"
    );
    assert!(third.close_reason().is_none());
    let ok = wait_until(Duration::from_secs(5), || {
        node.debug_session_dialer(other_id) == Some(other_id)
    })
    .await;
    assert!(ok, "the new connection is the session now");
    // And it is a working session: the node answers a ping on it.
    let ping = proto::SyncPing { nonce: 42 };
    send_frame(
        &mut send3,
        &proto::SyncFrame {
            kind: Some(proto::sync_frame::Kind::Ping(ping.clone())),
        },
    )
    .await;
    let pong = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match read_frame(&mut recv3).await.and_then(|f| f.kind) {
                Some(proto::sync_frame::Kind::Pong(p)) => return Some(p),
                Some(_) => continue,
                None => return None,
            }
        }
    })
    .await
    .expect("a frame on the new session");
    assert_eq!(pong, Some(ping));
    raw.close().await;
}
