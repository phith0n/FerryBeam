//! The device roster end to end: one test per guarantee ("Guarantees" in
//! `docs/architecture/membership.md`), over real connections. (The merge
//! rules themselves are tested in `src/roster.rs`, the same situations
//! through the database in `src/store_tests.rs`.)

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::time::Duration;

use common::*;
use ferrybeam_core::{
    envelope, hlc, proto,
    roster::{Hello, Profile, Record, Status},
    DeviceId, ErrorCode, Event, Platform, ALPN_SYNC,
};
use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode, TransportAddr};
use prost::Message;

/// Waits until `peer` has been told that it was removed.
async fn told_removed(events: &mut ferrybeam_core::EventStream) -> bool {
    wait_event(events, LONG, |ev| match ev {
        Event::Error { code, .. } if *code == ErrorCode::RemovedFromCircle => Some(()),
        _ => None,
    })
    .await
    .is_some()
}

/// Guarantee 1: pairing succeeds at the first attempt, whatever happened
/// before: after a removal, after leaving, and between two devices that
/// each have a group (the groups become one). (After a mutual removal:
/// guarantee 5.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn g1_pairing_always_succeeds() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    // Removed: one pairing brings it back.
    a.remove_member(b.id()).await.unwrap();
    assert!(wait_until(LONG, || a.member_count() == 1 && b.member_count() == 1).await);
    pair(&a, &b).await;
    // Left: one pairing brings it back, the other way round this time.
    b.leave_circle().await.unwrap();
    assert!(wait_until(LONG, || a.member_count() == 1 && b.member_count() == 1).await);
    pair(&b, &a).await;
    // Two groups: alpha (with beta) uses the code of gamma (with delta).
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    let d = Peer::start("delta", Opts::relay(&relay)).await;
    pair(&c, &d).await;
    pair(&c, &a).await;
    synced(&[&a, &b, &c, &d]).await;
    for p in [&a, &b, &c, &d] {
        assert_eq!(p.member_count(), 4, "{}", p.name);
    }
}

/// Guarantee 2: devices that exchanged rosters (directly or through
/// another device) hold the same one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn g2_three_devices_converge() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    // Gamma joins through beta; alpha hears of it from either.
    pair(&b, &c).await;
    c.rename("gamma renamed").unwrap();
    synced(&[&a, &b, &c]).await;
    let same = wait_until(LONG, || {
        let r = a.debug_roster();
        b.debug_roster() == r && c.debug_roster() == r
    })
    .await;
    assert!(same, "the rosters differ");
    assert!(a
        .circle()
        .unwrap()
        .members
        .iter()
        .any(|m| m.name == "gamma renamed"));
}

async fn raw_endpoint(relay: &Relay, secret: iroh::SecretKey) -> Endpoint {
    Endpoint::builder(presets::Minimal)
        .secret_key(secret)
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .expect("raw endpoint binds")
}

fn addr_of(peer: &Peer) -> EndpointAddr {
    let info = peer.device().unwrap();
    let addrs = info
        .direct_addrs
        .iter()
        .filter_map(|a| a.parse().ok())
        .map(TransportAddr::Ip);
    EndpointAddr::from_parts(info.id.to_public().unwrap(), addrs)
}

/// Guarantee 3: a device without a valid code never becomes a member: the
/// records it signs (also ones that vouch for each other, or remove a
/// member) count for nothing, over a sync connection and in the mailbox.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn g3_a_stranger_never_gets_in() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let before = a.debug_roster();
    let (x, y) = (iroh::SecretKey::generate(), iroh::SecretKey::generate());
    let (x_id, y_id) = (DeviceId::from(x.public()), DeviceId::from(y.public()));
    let stamp = hlc::compose(hlc::wall_ms(), 0);
    let forged = Hello {
        records: vec![
            Record::sign(&x, y_id, Status::Present, stamp),
            Record::sign(&y, x_id, Status::Present, stamp),
            Record::sign(&x, a.id(), Status::Removed, stamp),
            Record::sign(&x, b.id(), Status::Removed, stamp),
        ],
        profiles: vec![Profile::sign(&x, "intruder", Platform::Cli, None, stamp)],
    };

    // A sync connection: closed without an answer.
    let raw = raw_endpoint(&relay, x).await;
    let conn = raw.connect(addr_of(&a), ALPN_SYNC).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let hello = proto::SyncFrame {
        kind: Some(proto::sync_frame::Kind::Hello(proto::SyncHello {
            roster: Some(forged.to_proto()),
            instance: Vec::new(),
        })),
    };
    let body = hello.encode_to_vec();
    send.write_all(&(body.len() as u32).to_be_bytes())
        .await
        .unwrap();
    send.write_all(&body).await.unwrap();
    let mut len = [0u8; 4];
    let answered = tokio::time::timeout(Duration::from_secs(10), recv.read_exact(&mut len))
        .await
        .expect("the node closes the connection");
    assert!(answered.is_err(), "nothing is answered");
    raw.close().await;

    // The mailbox.
    let sealed = envelope::seal_roster(&forged, &a.id(), envelope::MAX_ENVELOPE_BYTES).unwrap();
    let _ = a.ingest_envelope(&sealed);

    // (Profiles may change meanwhile: a relay address is announced late.)
    let after = a.debug_roster();
    assert_eq!(after.records, before.records, "nothing of it was taken in");
    assert!(after
        .profiles
        .iter()
        .all(|p| p.subject != x_id && p.subject != y_id));
    assert_eq!(a.member_count(), 2);
    synced(&[&a, &b]).await;
    assert_eq!(b.member_count(), 2);
}

/// Guarantee 4: a removal takes effect at once (nothing more goes to the
/// removed device, nothing it signs is taken in), and the removed device,
/// once it connects to a device that knows, is on its own and is told.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn g4_a_removed_device_is_out_once_it_connects() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let c_id = c.id();
    let c_stopped = c.stop().await;
    a.remove_member(c_id).await.unwrap();
    assert!(wait_until(LONG, || b.member_count() == 2).await);
    let after = a.say("after the removal");
    let to: Vec<DeviceId> = a
        .node
        .item(after)
        .unwrap()
        .unwrap()
        .recipients
        .iter()
        .map(|r| r.device)
        .collect();
    assert_eq!(to, vec![b.id()]);
    // Alpha and beta are away while gamma starts, so that it cannot hear
    // of it before it is watched.
    let a_stopped = a.stop().await;
    let b_stopped = b.stop().await;
    let c = c_stopped.start().await;
    let mut c_events = c.events();
    assert_eq!(c.member_count(), 3, "gamma has not heard of it yet");
    let a = a_stopped.start().await;
    assert!(told_removed(&mut c_events).await, "gamma is told");
    assert!(wait_until(LONG, || c.member_count() == 1).await);
    assert_eq!(a.member_count(), 2);
    assert!(!c.holds(after));
    drop(b_stopped);
}

/// Guarantee 5, the 2026-11-24 case (mutual removal, then pairing): Mac and iPhone
/// removed each other while apart; the Pixel pairs with the Mac, then the
/// iPhone uses the Mac's code. The old removals are older than that
/// pairing: nobody is put out by them, and all three end up together.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn g5_a_removal_older_than_the_latest_pairing_puts_nobody_out() {
    let relay = relay().await;
    let mac = Peer::start("mac", Opts::relay(&relay)).await;
    let iphone = Peer::start("iphone", Opts::relay(&relay)).await;
    pair(&mac, &iphone).await;
    let (mac_id, iphone_id) = (mac.id(), iphone.id());
    // The Mac removes the iPhone while the iPhone is away...
    let iphone_stopped = iphone.stop().await;
    mac.remove_member(iphone_id).await.unwrap();
    // ...and the iPhone, not knowing, removes the Mac while the Mac is away.
    let mac_stopped = mac.stop().await;
    let iphone = iphone_stopped.start().await;
    iphone.remove_member(mac_id).await.unwrap();
    assert_eq!(iphone.member_count(), 1);
    let mac = mac_stopped.start().await;
    assert_eq!(mac.member_count(), 1);

    let pixel = Peer::start("pixel", Opts::relay(&relay)).await;
    pair(&mac, &pixel).await;
    let mut events = [mac.events(), iphone.events(), pixel.events()];
    pair(&mac, &iphone).await;
    synced(&[&mac, &iphone, &pixel]).await;
    for p in [&mac, &iphone, &pixel] {
        assert_eq!(p.member_count(), 3, "{}", p.name);
    }
    // Nobody was put out on the way, and nobody is later.
    tokio::time::sleep(Duration::from_millis(500)).await;
    for (p, ev) in [&mac, &iphone, &pixel].into_iter().zip(&mut events) {
        while let Some(e) = ev.try_recv() {
            assert!(
                !matches!(e, Event::Error { code, .. } if code == ErrorCode::RemovedFromCircle),
                "{} was put out",
                p.name
            );
        }
        assert_eq!(p.member_count(), 3, "{}", p.name);
    }
}

/// Guarantee 6: changes of the membership delete nothing a device holds.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn g6_membership_changes_delete_no_messages() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let from_a = a.say("from alpha");
    b.wait_holds(from_a).await;
    let from_b = b.say("from beta");
    a.wait_holds(from_b).await;
    let both = vec!["from alpha".to_string(), "from beta".to_string()];
    // Removed.
    let mut b_events = b.events();
    a.remove_member(b.id()).await.unwrap();
    assert!(told_removed(&mut b_events).await);
    assert_eq!((a.texts(), b.texts()), (both.clone(), both.clone()));
    // Paired again, then left.
    pair(&a, &b).await;
    b.leave_circle().await.unwrap();
    assert!(wait_until(LONG, || a.member_count() == 1).await);
    assert_eq!((a.texts(), b.texts()), (both.clone(), both));
}
