//! Pairing answers versus shutdown, half-finished pairings, shutdown speed,
//! and what a restart writes to the roster.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::time::{Duration, Instant};

use common::*;
use ferrybeam_core::{
    proto, ticket::PairingTicket, ConnState, DeviceId, Error, ErrorCode, Event, FileState,
    PlainKeyProtector, ALPN_PAIR,
};
use iroh::{
    endpoint::{presets, RecvStream, SendStream},
    Endpoint, EndpointAddr, RelayMode, TransportAddr,
};
use prost::Message;

async fn next_request(events: &mut ferrybeam_core::EventStream) -> u64 {
    wait_event(events, LONG, |ev| match ev {
        Event::PairingRequest { request_id, .. } => Some(*request_id),
        _ => None,
    })
    .await
    .expect("a pairing request")
}

/// The host accepts and shuts down in the same breath: the answer still
/// reaches the joiner, so both sides agree that the pairing happened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn accepting_and_shutting_down_at_once_completes_the_pairing() {
    let relay = relay().await;
    for round in 0..3 {
        let a = Peer::start("alpha", Opts::relay(&relay)).await;
        let b = Peer::start("beta", Opts::relay(&relay)).await;
        // With a device of its own already, the host asks.
        let _a2 = grouped(&a).await;
        let mut a_events = a.events();
        let ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
        let host = async {
            let request = next_request(&mut a_events).await;
            a.respond_pairing(request, true).unwrap();
            let started = Instant::now();
            a.shutdown().await;
            started.elapsed()
        };
        let (joined, shutdown_took) = tokio::join!(b.pair(&ticket), host);
        joined.unwrap_or_else(|e| panic!("round {round}: join failed: {e}"));
        assert_eq!(b.member_count(), 3);
        assert!(
            shutdown_took < Duration::from_secs(4),
            "shutdown waited {shutdown_took:?}"
        );
        // The host really recorded it too.
        let a = a.stop().await.start().await;
        assert_eq!(a.member_count(), 3);
        synced(&[&a, &b]).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn respond_pairing_wait_reports_how_the_answer_fared() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    // With a device of its own already, the host asks.
    let _a2 = grouped(&a).await;
    let mut a_events = a.events();

    // Refusal: resolves once it was sent; the joiner sees the refusal.
    let ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let host = async {
        let request = next_request(&mut a_events).await;
        a.respond_pairing_wait(request, false).await
    };
    let (joined, answered) = tokio::join!(b.pair(&ticket), host);
    assert!(matches!(joined, Err(Error::PairingRejected)), "{joined:?}");
    answered.expect("the refusal was delivered");
    assert_eq!(a.member_count(), 2);

    // Acceptance: resolves after the joiner confirmed, i.e. the joiner has
    // already adopted the circle when the host's call returns.
    let ticket = a.create_pairing_ticket(TicketKind::Text).await.unwrap();
    let host = async {
        let request = next_request(&mut a_events).await;
        let result = a.respond_pairing_wait(request, true).await;
        (result, b.member_count())
    };
    let (joined, (answered, joiner_members)) = tokio::join!(b.pair(&ticket), host);
    joined.expect("join succeeds");
    answered.expect("the joiner confirmed");
    assert_eq!(
        joiner_members, 3,
        "the joiner had adopted the circle already"
    );
    assert!(matches!(
        a.respond_pairing_wait(12345, true).await,
        Err(Error::NotFound(_))
    ));
}

// ---------------------------------------------------------------- raw helpers

async fn raw_endpoint(relay: &Relay, secret: iroh::SecretKey, alpns: Vec<Vec<u8>>) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .alpns(alpns)
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .expect("raw endpoint binds")
}

async fn send_frame<M: Message>(send: &mut SendStream, msg: &M) {
    let body = msg.encode_to_vec();
    send.write_all(&(body.len() as u32).to_be_bytes())
        .await
        .unwrap();
    send.write_all(&body).await.unwrap();
}

async fn read_frame<M: Message + Default>(recv: &mut RecvStream) -> Option<M> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.ok()?;
    let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut body).await.ok()?;
    M::decode(body.as_slice()).ok()
}

/// "Could not reach the host" and "reached it, then the connection broke"
/// are different failures with different codes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unreachable_and_interrupted_pairings_are_told_apart() {
    let relay = relay().await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;

    // A host that accepts the connection, reads the request and then goes
    // away without answering.
    let host_key = iroh::SecretKey::generate();
    let host = raw_endpoint(&relay, host_key.clone(), vec![ALPN_PAIR.to_vec()]).await;
    let ticket = |addrs: Vec<std::net::SocketAddr>| {
        PairingTicket {
            host: DeviceId::from(host_key.public()),
            relay_url: None,
            direct_addrs: addrs,
            secret: [9; 16],
            expires_at_ms: u64::MAX / 2,
        }
        .encode()
    };
    let local: Vec<std::net::SocketAddr> = host
        .bound_sockets()
        .into_iter()
        .filter(|a| a.is_ipv4())
        .map(|a| std::net::SocketAddr::from(([127, 0, 0, 1], a.port())))
        .collect();
    let serve = async {
        let conn = host.accept().await.unwrap().await.unwrap();
        let (_send, mut recv) = conn.accept_bi().await.unwrap();
        let request: proto::PairRequest = read_frame(&mut recv).await.expect("request");
        assert_eq!(request.secret, vec![9; 16]);
        conn.close(0u32.into(), b"");
    };
    let reachable = ticket(local);
    let (joined, ()) = tokio::join!(b.pair(&reachable), serve);
    match joined {
        Err(e @ Error::PairingInterrupted(_)) => {
            assert_eq!(e.code(), ErrorCode::PairingInterrupted);
            assert_eq!(e.code().as_str(), "pairing_interrupted");
            assert_eq!(ErrorCode::parse("pairing_interrupted"), Some(e.code()));
        }
        other => panic!("expected an interrupted pairing, got {other:?}"),
    }
    host.close().await;
    assert_eq!(b.member_count(), 1, "nothing changed on the joiner");

    // Nobody listens at the address in the ticket.
    let nowhere = ticket(vec!["127.0.0.1:9".parse().unwrap()]);
    let joined = b.pair(&nowhere).await;
    match joined {
        Err(e @ Error::PairingUnreachable(_)) => {
            assert_eq!(e.code(), ErrorCode::PairingUnreachable)
        }
        other => panic!("expected an unreachable host, got {other:?}"),
    }
}

/// The joiner disappears after the host accepted but before it confirmed
/// that it adopted the circle: the host keeps nothing of it (both sides are
/// as before), and pairing again simply works.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unconfirmed_pairing_leaves_both_sides_unchanged() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    // With a device of its own already, the host asks (and the answer can
    // be waited for).
    let _a2 = grouped(&a).await;
    // The joiner's identity exists before its node ever runs, so the test
    // can speak for it by hand.
    let b_stopped = Stopped::new("beta", Opts::relay(&relay));
    let (b_key, created) =
        ferrybeam_core::keystore::load_or_create(&b_stopped.dir(), &PlainKeyProtector).unwrap();
    assert!(created);
    let b_id = DeviceId::from(b_key.public());

    let mut a_events = a.events();
    let ticket =
        PairingTicket::decode(&a.create_pairing_ticket(TicketKind::Text).await.unwrap()).unwrap();
    let raw = raw_endpoint(&relay, b_key, Vec::new()).await;
    let addrs = ticket.direct_addrs.iter().copied().map(TransportAddr::Ip);
    let conn = raw
        .connect(
            EndpointAddr::from_parts(ticket.host.to_public().unwrap(), addrs),
            ALPN_PAIR,
        )
        .await
        .unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let request = proto::PairRequest {
        secret: ticket.secret.to_vec(),
    };
    send_frame(&mut send, &request).await;
    // Its roster (empty: a device on its own without a profile yet).
    send_frame(&mut send, &proto::RosterHello::default()).await;
    let request_id = next_request(&mut a_events).await;
    let host = a.respond_pairing_wait(request_id, true);
    let joiner = async {
        let reply: proto::PairResponse = read_frame(&mut recv).await.expect("reply");
        assert_eq!(reply.status, proto::PairStatus::Accepted as i32);
        // ...and here the joiner dies, without having stored anything.
        conn.close(3u32.into(), b"");
    };
    let (answered, ()) = tokio::join!(host, joiner);
    assert!(
        matches!(answered, Err(Error::PairingInterrupted(_))),
        "{answered:?}"
    );
    raw.close().await;
    // Nothing was kept: the host lists only its own two devices.
    assert_eq!(a.member_count(), 2);
    assert!(!a.circle().unwrap().members.iter().any(|m| m.id == b_id));
    // (The test made beta's key by hand, without a database: its node
    // starts with a new identity, as after clearing its data.)
    let b = b_stopped.start().await;
    assert_eq!(b.member_count(), 1);

    // Pairing again with a new ticket works at once.
    pair(&a, &b).await;
    assert_eq!(a.member_count(), 3);
    assert_eq!(b.member_count(), 3);
    let text = a.say("alpha, after pairing again");
    b.wait_holds(text).await;
}

/// A member that is switched off must not slow down shutting down.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_is_quick_with_an_offline_member() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let _b_stopped = b.stop().await;
    let ok = wait_until(LONG, || {
        a.circle().unwrap().members[1].state == ConnState::Offline
    })
    .await;
    assert!(ok);
    // Let a redial attempt to the dead peer get under way.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let started = Instant::now();
    a.shutdown().await;
    let took = started.elapsed();
    assert!(took < Duration::from_millis(1000), "shutdown took {took:?}");
    // The data directory is free at once.
    let a = a.stop().await.start().await;
    assert_eq!(a.member_count(), 2);
}

/// Restarting a node must not change its roster: an unchanged name and
/// relay are not announced again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_writes_nothing_to_the_roster() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    a.wait_relay().await;
    // The first start announces the relay once.
    let ok = wait_until(LONG, || {
        a.circle().is_ok_and(|c| c.members[0].relay_url.is_some())
    })
    .await;
    assert!(ok, "relay announced after the first start");
    let roster = a.debug_roster();
    let mut a = a;
    for _ in 0..2 {
        a = a.stop().await.start().await;
        a.wait_relay().await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(a.debug_roster(), roster, "a restart changed the roster");
    }
}

/// Clearing the data always makes a new device: a data directory whose
/// database is gone but whose identity key was left behind (a partial
/// delete) starts with a new identity. Restarting keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cleared_data_means_a_new_identity() {
    let a = Peer::start("alpha", Opts::offline()).await;
    let old = a.id();
    let a = a.stop().await.start().await;
    assert_eq!(a.id(), old, "a plain restart keeps the identity");
    let dir = a.dir().to_path_buf();
    let stopped = a.stop().await;
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("ferrybeam.db")
        {
            std::fs::remove_file(path).unwrap();
        }
    }
    assert!(ferrybeam_core::keystore::identity_exists(&dir));
    let a = stopped.start().await;
    assert_ne!(a.id(), old, "the data was cleared: a new device");
    assert_eq!(a.member_count(), 1);
}

async fn wait_download_progress(
    events: &mut ferrybeam_core::EventStream,
    id: ferrybeam_core::ItemId,
    at_least: u64,
    (receiver, sender): (&Peer, &Peer),
) -> u64 {
    wait_event(events, LONG, |ev| match ev {
        Event::TransferProgress {
            item,
            state: FileState::Downloading,
            bytes_done,
            ..
        } if *item == id && *bytes_done >= at_least => Some(*bytes_done),
        _ => None,
    })
    .await
    .unwrap_or_else(|| {
        panic!(
            "no download progress to {at_least} bytes: {} | {}",
            receiver.report(id),
            sender.report(id)
        )
    })
}

/// After `shutdown()` nothing in the data directory is held open: it can be
/// deleted at once (on Windows an open handle would make that fail). Checked
/// in the worst case, with a transfer running on both sides.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn shutdown_releases_every_file_in_the_data_directory() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(40).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    let src = a.outside().join("big.bin");
    make_file(&src, 8 * MB, 3);
    let mut b_events = b.events();
    let id = a
        .send_files(vec![src], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    wait_download_progress(&mut b_events, id, 512 * KB as u64, (&b, &a)).await;

    // Receiver: database, partial file and download directory are free.
    assert_eq!(part_files(&b.received_dir()).len(), 1);
    b.shutdown().await;
    std::fs::remove_dir_all(b.dir()).expect("receiver data directory can be deleted");
    assert!(matches!(b.device(), Err(Error::Shutdown)));
    assert!(matches!(
        b.send_text("x", ferrybeam_core::SendTo::All),
        Err(Error::Shutdown)
    ));

    // Sender: database and the source file it was serving are free.
    a.shutdown().await;
    std::fs::remove_dir_all(a.dir()).expect("sender data directory can be deleted");

    // The shared instance behaves the same although the process-wide table
    // keeps a reference to it.
    let dir = tempfile::tempdir().unwrap();
    let shared = ferrybeam_core::Node::start_shared(config(dir.path(), "shared", &Opts::offline()))
        .await
        .unwrap();
    shared.rename("renamed").unwrap();
    shared.shutdown().await;
    std::fs::remove_dir_all(dir.path()).expect("shared instance data directory can be deleted");
    // A fresh instance on the same path starts from scratch.
    let again = ferrybeam_core::Node::start_shared(config(dir.path(), "shared", &Opts::offline()))
        .await
        .unwrap();
    assert_ne!(again.device().unwrap().name, "renamed");
    again.shutdown().await;
}

/// The sending side can see who is downloading what, as events and as a
/// query, so an app can keep itself alive while it is serving a file.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn uploads_are_visible_on_the_sending_side() {
    use ferrybeam_core::UploadState;
    let relay = relay().await;
    let total = 6 * MB as u64;
    // 24 chunks of 256 KiB with a pause of 100 ms after each: the upload
    // takes at least 2.4 s however fast the machine is, which leaves room
    // for at least two progress events (one per 0.5 s while bytes flow).
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(100).slow_unlimited()).await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    assert!(a.uploads().is_empty());
    let src = a.outside().join("clip.mov");
    make_file(&src, total as usize, 4);
    let mut a_events = a.events();
    let id = a
        .send_files(vec![src], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];

    let upload = |ev: &Event| match ev {
        Event::UploadProgress {
            upload_id,
            item,
            peer,
            state,
            bytes_sent,
            total,
            path,
        } => Some((*upload_id, *item, *peer, *state, *bytes_sent, *total, *path)),
        _ => None,
    };
    let first = wait_event(&mut a_events, LONG, upload)
        .await
        .unwrap_or_else(|| panic!("upload did not start: {} | {}", a.report(id), b.report(id)));
    assert_eq!(
        (first.1, first.2, first.3),
        (id, b.id(), UploadState::Sending)
    );
    assert_eq!((first.4, first.5), (0, total));
    assert_eq!(first.6, ConnState::Direct);
    // The same information can be read at any time.
    let ok = wait_until(LONG, || {
        a.uploads()
            .first()
            .is_some_and(|u| u.bytes_sent > 0 && u.bytes_sent < total)
    })
    .await;
    assert!(ok, "upload progress is readable: {:?}", a.uploads());
    let listed = a.uploads();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].upload_id, first.0);
    assert_eq!(
        (listed[0].item, listed[0].peer, listed[0].total),
        (id, b.id(), total)
    );

    // Progress events in between, then exactly one final event.
    let mut progress_events = 0;
    let done = wait_event(&mut a_events, LONG, |ev| {
        let u = upload(ev)?;
        if u.3 == UploadState::Sending {
            progress_events += 1;
            None
        } else {
            Some(u)
        }
    })
    .await
    .expect("upload ends");
    assert_eq!(done.3, UploadState::Done);
    assert_eq!((done.0, done.4), (first.0, total));
    assert!(
        progress_events >= 2,
        "only {progress_events} progress events"
    );
    assert!(a.uploads().is_empty());
    b.wait_file(id, FileState::Done).await;

    // A receiver that gives up half way shows as an aborted upload.
    let src2 = a.outside().join("clip2.mov");
    make_file(&src2, total as usize, 5);
    let mut b_events = b.events();
    let id2 = a
        .send_files(vec![src2], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    wait_download_progress(&mut b_events, id2, 512 * KB as u64, (&b, &a)).await;
    b.cancel(id2).unwrap();
    let ended = wait_event(&mut a_events, LONG, |ev| {
        upload(ev).filter(|u| u.1 == id2 && u.3 != UploadState::Sending)
    })
    .await
    .expect("second upload ends");
    assert_eq!(ended.3, UploadState::Aborted);
    assert!(ended.4 < total);
    let ok = wait_until(LONG, || a.uploads().is_empty()).await;
    assert!(ok);
}

/// A finished file remembers the path it arrived on, also across restarts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn finished_file_remembers_its_path() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let src = a.outside().join("doc.pdf");
    make_file(&src, 300 * KB, 6);
    let id = a
        .send_files(vec![src], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    assert_eq!(a.file(id).done_path, None, "not a download on the sender");
    b.wait_file(id, FileState::Done).await;
    let item = b.file(id);
    assert_eq!(item.done_path, Some(ConnState::Direct));
    // The download task records `Done` before it leaves the registry that
    // `path` is read from, so `path` may still say `Direct` for a moment
    // (seen on a loaded machine). It must settle to `Offline`.
    let settled = wait_until(LONG, || b.file(id).path == ConnState::Offline).await;
    assert!(
        settled,
        "nothing is running any more: {:?}",
        b.file(id).path
    );
    let b = b.stop().await.start().await;
    assert_eq!(b.file(id).done_path, Some(ConnState::Direct));
    let json = serde_json::to_value(b.item(id).unwrap().unwrap()).unwrap();
    assert_eq!(json["done_path"], "direct");
}

/// A short drop to the relay in the middle of a large transfer (path
/// re-selection, a Wi-Fi hiccup) pauses the transfer but does not bother the
/// user: the question is only asked when the relay lasts.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn short_relay_episode_does_not_ask_the_user() {
    let relay = relay().await;
    let total = 8 * MB as u64;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(40)).await;
    let b = Peer::start(
        "beta",
        Opts {
            relay_grace: Some(Duration::from_secs(4)),
            ..Opts::relay(&relay)
        },
    )
    .await;
    pair(&a, &b).await;
    let src = a.outside().join("large.iso");
    make_file(&src, total as usize, 8);
    let mut b_events = b.events();
    let id = a
        .send_files(vec![src.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    wait_download_progress(&mut b_events, id, 512 * KB as u64, (&b, &a)).await;

    // The path drops to the relay for two seconds.
    b.debug_set_path_override(Some(ConnState::Relay));
    b.wait_file(id, FileState::WaitingDirect).await;
    assert_eq!(b.file(id).path, ConnState::Relay);
    let paused_at = b.bytes_done(id);
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        b.bytes_done(id),
        paused_at,
        "nothing is read over the relay"
    );
    b.debug_set_path_override(None);
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));
    assert_eq!(a.debug_bytes_served(), total);
    while let Some(ev) = b_events.try_recv() {
        assert!(
            !matches!(ev, Event::RelayConfirmNeeded { .. }),
            "a short relay episode must not ask the user"
        );
    }

    // When the relay does last, the question comes after the grace period.
    let src2 = a.outside().join("large2.iso");
    make_file(&src2, total as usize, 9);
    let id2 = a
        .send_files(vec![src2], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    wait_download_progress(&mut b_events, id2, 512 * KB as u64, (&b, &a)).await;
    let started = Instant::now();
    b.debug_set_path_override(Some(ConnState::Relay));
    let asked = wait_event(&mut b_events, LONG, |ev| match ev {
        Event::RelayConfirmNeeded { item, .. } if *item == id2 => Some(()),
        _ => None,
    })
    .await;
    assert!(asked.is_some());
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(3500) && waited < Duration::from_secs(8),
        "asked after {waited:?}"
    );
    b.confirm_relay(id2, true).unwrap();
    b.wait_file(id2, FileState::Done).await;
    // What is recorded is the path the sender reported for the data, which
    // stayed direct here (only the receiver's own view was on the relay).
    assert_eq!(b.file(id2).done_path, Some(ConnState::Direct));
}
