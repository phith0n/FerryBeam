//! End-to-end tests of the membership layer with real nodes: certificates
//! passed on by a third device, refusals, leaving, waiting for removals
//! without a resend loop, a join interrupted by a restart.

mod common;

use std::time::Duration;

use common::*;
use ferrybeam_core::{
    keystore, op::Op, op::OpBody, proto, ErrorCode, Event, PlainKeyProtector, ALPN_SYNC,
};
use iroh::{endpoint::presets, Endpoint, RelayMode};
use prost::Message;

fn members(p: &Peer) -> Vec<ferrybeam_core::DeviceId> {
    let mut ids: Vec<_> = p.circle().unwrap().members.iter().map(|m| m.id).collect();
    ids.sort();
    ids
}

fn sorted(mut ids: Vec<ferrybeam_core::DeviceId>) -> Vec<ferrybeam_core::DeviceId> {
    ids.sort();
    ids
}

/// On its own again: one member (itself), not leaving.
fn alone(p: &Peer) -> bool {
    let c = p.circle().unwrap();
    c.members.len() == 1 && !c.leaving
}

/// Fourth review, item 1, with real nodes: a certificate whose signer is
/// rooted by admissions only one device holds is passed on whole by that
/// device; devices that never held those admissions verify it.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_certificate_passed_on_by_a_third_device_can_be_verified() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let h = Peer::start("holder", Opts::relay(&relay)).await;
    let m = Peer::start("stolen", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &h).await;
    pair(&a, &m).await;
    synced(&[&a, &b, &h, &m]).await;
    let b_tag = a.debug_tags(b.id())[0];
    let m_id = m.id();

    // a and b are away; m admits k, and only h sees that part of m's log.
    let (a, b) = (a.stop().await, b.stop().await);
    let k = Peer::start("minted", Opts::relay(&relay)).await;
    pair(&m, &k).await;
    synced(&[&h, &m, &k]).await;
    let k_tag = h.debug_tags(k.id())[0];
    let k_id = k.id();
    let (h, m, k) = (h.stop().await, m.stop().await, k.stop().await);

    // a comes back alone and removes m: its cut-off lies before k's
    // admission, which therefore travels no further with m's log.
    let a = a.start().await;
    a.remove_member(m_id).await.unwrap();
    let b = b.start().await;
    synced(&[&a, &b]).await;
    let a = a.stop().await;
    let h = h.start().await;
    synced(&[&b, &h]).await;
    assert!(!members(&h).contains(&k_id));

    // k (rooted all the same) removes b, and hands h nothing but the
    // removal: h verifies it with the admissions it holds.
    let (k_key, _) = keystore::load_or_create(&k.dir(), &PlainKeyProtector).unwrap();
    let removal = Op::create(
        &k_key,
        100,
        1,
        [7; 32],
        OpBody::MemberRemove {
            circle: h.circle().unwrap().id,
            device: b.id(),
            auth: k_tag,
            tags: vec![b_tag],
            cutoff_seq: 0,
            cutoff_hash: [0; 32],
        },
    )
    .unwrap();
    h.debug_ingest_groups(&[vec![removal]]).unwrap();
    assert!(!members(&h).contains(&b.id()));

    // b holds neither m's admission of k nor anything of k: it is told by
    // h, verifies it, and is out (and leaves for good).
    let ok = wait_until(LONG, || alone(&b)).await;
    assert!(ok, "b learned it was removed: {:?}", b.circle());
    // a, back, learns it from h as well and agrees with h.
    let a = a.start().await;
    let ok = wait_until(LONG, || !members(&a).contains(&b.id())).await;
    assert!(ok, "a verified the certificate h passed on");
    assert_eq!(members(&a), members(&h));
    let _ = m;
}

/// A device that was removed while it was away is told when it connects,
/// leaves, and is on its own afterwards; the event says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_removed_device_learns_it_from_a_refusal_and_leaves() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let c_id = c.id();
    let c = c.stop().await;
    a.remove_member(c_id).await.unwrap();
    let c = c.start().await;
    let mut events = c.events();
    let ok = wait_until(LONG, || alone(&c)).await;
    assert!(ok, "c is on its own: {:?}", c.circle());
    let told = wait_event(&mut events, LONG, |e| match e {
        Event::Error { code, .. } if *code == ErrorCode::RemovedFromCircle => Some(()),
        _ => None,
    })
    .await;
    assert!(told.is_some());
    assert_eq!(sorted(vec![a.id(), b.id()]), members(&a));
    assert_ne!(c.circle().unwrap().id, a.circle().unwrap().id);
}

/// Leaving with a member online: done when `leave_circle` returns.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_with_a_member_online() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let before = b.say("before");
    a.wait_holds(before).await;
    synced(&[&a, &b]).await;
    b.leave_circle().await.unwrap();
    assert!(alone(&b), "{:?}", b.circle());
    let ok = wait_until(LONG, || members(&a) == vec![a.id()]).await;
    assert!(ok);
    assert_eq!(b.texts(), vec!["before"]);
}

/// Leaving with nobody reachable: `leave_circle` returns, the device stays
/// leaving (also across a restart) and is done once a member is back.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_with_nobody_online_completes_later() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let a = a.stop().await;
    b.leave_circle().await.unwrap();
    let circle = b.circle().unwrap();
    assert!(circle.leaving, "not delivered yet");
    let b = b.stop().await.start().await;
    assert!(b.circle().unwrap().leaving, "still leaving after a restart");
    let a = a.start().await;
    let ok = wait_until(LONG, || alone(&b)).await;
    assert!(ok, "{:?}", b.circle());
    assert_eq!(members(&a), vec![a.id()]);
}

/// A refusal that does not show this device's removal (here from a device
/// that answers every connection with an empty refusal) does not end
/// leaving; a member that recorded the removal does.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn leaving_does_not_end_on_a_refusal_that_shows_nothing() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let d = Peer::start("delta", Opts::relay(&relay)).await;
    let e = Peer::start("epsilon", Opts::relay(&relay)).await;
    pair(&a, &d).await;
    pair(&a, &e).await;
    synced(&[&a, &d, &e]).await;
    let (a, e) = (a.stop().await, e.stop().await);

    // e's key answers d's connections with refusals that show nothing.
    let (e_key, _) = keystore::load_or_create(&e.dir(), &PlainKeyProtector).unwrap();
    let fake = Endpoint::builder(presets::Minimal)
        .secret_key(e_key)
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .alpns(vec![ALPN_SYNC.to_vec()])
        .bind()
        .await
        .unwrap();
    let refusals = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counter = refusals.clone();
    let server = fake.clone();
    let task = tokio::spawn(async move {
        while let Some(incoming) = server.accept().await {
            let Ok(conn) = incoming.await else { continue };
            let Ok((mut send, mut recv)) = conn.accept_bi().await else {
                continue;
            };
            let mut len = [0u8; 4];
            if recv.read_exact(&mut len).await.is_err() {
                continue;
            }
            let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
            if recv.read_exact(&mut body).await.is_err() {
                continue;
            }
            let reject = proto::SyncFrame {
                kind: Some(proto::sync_frame::Kind::Reject(proto::SyncReject {
                    code: proto::RejectCode::NotMember as i32,
                    proofs: Vec::new(),
                })),
            }
            .encode_to_vec();
            let _ = send.write_all(&(reject.len() as u32).to_be_bytes()).await;
            let _ = send.write_all(&reject).await;
            let _ = send.finish();
            counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let _ = tokio::time::timeout(Duration::from_secs(2), conn.closed()).await;
        }
    });

    d.leave_circle().await.unwrap();
    let ok = wait_until(LONG, || {
        refusals.load(std::sync::atomic::Ordering::Relaxed) >= 2
    })
    .await;
    assert!(ok, "d connected to the fake member");
    assert!(
        d.circle().unwrap().leaving,
        "an empty refusal proves nothing"
    );

    // a is back: it records the removal and shows it in its refusal.
    let a = a.start().await;
    let ok = wait_until(LONG, || alone(&d)).await;
    assert!(ok, "{:?}", d.circle());
    let ok = wait_until(LONG, || !members(&a).contains(&d.id())).await;
    assert!(ok);
    task.abort();
    fake.close().await;
    let _ = e;
}

/// An operation waiting for a removal nobody can supply: the peer is asked
/// once to send everything again, not over and over; the user is told
/// which member it is about.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn waiting_for_a_removal_does_not_loop() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let c_id = c.id();
    let c = c.stop().await;
    // c's next operation (by hand) says b's tag is removed. No such
    // removal exists anywhere.
    let (c_key, _) = keystore::load_or_create(&c.dir(), &PlainKeyProtector).unwrap();
    let (seq, tip) = a.debug_log_tip(c_id);
    let op = Op::create_with(
        &c_key,
        seq + 1,
        1,
        tip,
        vec![a.debug_tags(b.id())[0]],
        Some(OpBody::DeviceInfo {
            name: "never applied".into(),
            platform: ferrybeam_core::Platform::Cli,
            relay_url: None,
        }),
    )
    .unwrap();
    let mut events = a.events();
    a.debug_ingest(&[op]).unwrap();
    let before = b.debug_backlogs_sent();
    // b goes on writing to its log (renames: ledger operations).
    for i in 0..16 {
        b.rename(&format!("b {i}")).unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    let b_id = b.id();
    let name_of = |p: &Peer, id: ferrybeam_core::DeviceId| {
        p.circle()
            .unwrap()
            .members
            .into_iter()
            .find(|m| m.id == id)
            .map(|m| m.name)
    };
    let ok = wait_until(LONG, || name_of(&a, b_id).as_deref() == Some("b 15")).await;
    assert!(ok, "b's operations are applied all the same");
    let resent = b.debug_backlogs_sent() - before;
    assert!(resent <= 2, "b sent its whole backlog {resent} times");
    let about = wait_event(&mut events, Duration::from_secs(5), |e| match e {
        Event::Error { code, device, .. } if *code == ErrorCode::SyncStalled => *device,
        _ => None,
    })
    .await;
    assert_eq!(about, Some(c_id));
    assert_ne!(name_of(&a, c_id).as_deref(), Some("never applied"));
}

/// A join interrupted by a restart is given up after the timeout: the
/// device is on its own again.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_join_interrupted_by_a_restart_is_given_up() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let opts = Opts {
        join_sync_timeout: Some(Duration::from_secs(2)),
        ..Opts::relay(&relay)
    };
    let j = Peer::start("joiner", opts).await;
    // Something of its own in its log.
    j.rename("mine").unwrap();
    let before = j.circle().unwrap().id;
    // An admission that a never signed: the join cannot complete.
    let (j_key, _) = keystore::load_or_create(&j.dir(), &PlainKeyProtector).unwrap();
    let fake = Op::create(
        &j_key,
        99,
        1,
        [1; 32],
        OpBody::DeviceInfo {
            name: "not an admission".into(),
            platform: ferrybeam_core::Platform::Cli,
            relay_url: None,
        },
    )
    .unwrap();
    j.debug_begin_join(a.id(), &fake).unwrap();
    let j = j.stop().await.start().await;
    let ok = wait_until(LONG, || {
        let c = j.circle().unwrap();
        c.members.len() == 1 && c.id != before
    })
    .await;
    assert!(ok, "{:?}", j.circle());
    assert_eq!(j.device().unwrap().name, "mine", "its own log is kept");
}
