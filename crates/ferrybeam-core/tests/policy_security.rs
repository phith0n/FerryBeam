//! Integration tests: relay policies, protocol level access control, and the
//! offline delivery seam.

mod common;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::*;
use ferrybeam_core::{
    mailbox::{DeliveryError, DeliveryFuture, MailboxMessage},
    proto, ConnState, DeviceId, Error, Event, FileState, OfflineDelivery, PlainKeyProtector,
    RelayChoice, RelayPolicy, Settings, SlowFiles, ALPN_SYNC, ALPN_XFER,
};
use iroh::{
    endpoint::{presets, Connection},
    Endpoint, EndpointAddr, RelayMode, TransportAddr,
};
use prost::Message;

async fn wait_relay_confirm(
    events: &mut ferrybeam_core::EventStream,
) -> (ferrybeam_core::ItemId, u64) {
    wait_event(events, LONG, |ev| match ev {
        Event::RelayConfirmNeeded { item, size, .. } => Some((*item, *size)),
        _ => None,
    })
    .await
    .expect("a relay confirmation request")
}

/// `Default` policy on a connection that really runs through the relay:
/// small files pass, large files ask first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn default_policy_small_files_use_the_relay_large_ones_ask() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    // Beta has no IP transport: everything it does goes through the relay.
    let b = Peer::start("beta", Opts::relay(&relay).relay_only()).await;
    pair(&a, &b).await;
    assert_eq!(
        b.peer_state(&a),
        ConnState::Relay,
        "path detection reports the relay"
    );
    assert_eq!(a.peer_state(&b), ConnState::Relay);

    // Below the threshold: transferred over the relay without asking.
    let small = a.outside().join("small.bin");
    make_file(&small, 300 * KB, 1);
    let mut b_events = b.events();
    let small_id = a
        .send_files(vec![small.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(small_id, FileState::Done).await;
    assert_eq!(hash(&b.file(small_id).local_path.unwrap()), hash(&small));
    while let Some(ev) = b_events.try_recv() {
        assert!(
            !matches!(ev, Event::RelayConfirmNeeded { .. }),
            "small files must not ask"
        );
    }

    // At or above the threshold: paused, the user is asked.
    let big = a.outside().join("big.bin");
    make_file(&big, THRESHOLD as usize + 200 * KB, 2);
    let big_id = a
        .send_files(vec![big.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    let (asked, size) = wait_relay_confirm(&mut b_events).await;
    assert_eq!(asked, big_id);
    assert_eq!(size, THRESHOLD + 200 * KB as u64);
    b.wait_file(big_id, FileState::NeedRelayConfirm).await;
    // The waiting item and its events say which path is in the way.
    assert_eq!(b.file(big_id).path, ConnState::Relay);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(b.file_state(big_id), Some(FileState::NeedRelayConfirm));
    assert_eq!(b.bytes_done(big_id), 0, "no file bytes before the answer");
    assert_eq!(a.debug_bytes_served(), 300 * KB as u64);

    // "Continue over the relay."
    b.confirm_relay(big_id, true, ConnState::Relay).unwrap();
    b.wait_file(big_id, FileState::Done).await;
    let via = wait_event(&mut b_events, LONG, |ev| match ev {
        Event::TransferProgress {
            item,
            state: FileState::Done,
            path,
            ..
        } if *item == big_id => Some(*path),
        _ => None,
    })
    .await;
    assert_eq!(
        via,
        Some(ConnState::Relay),
        "progress events carry the path"
    );
    // The download lets go of its entry (and with it the live path) just
    // after it announced `Done`.
    assert!(
        wait_until(LONG, || b.file(big_id).path == ConnState::Offline).await,
        "no transfer is running any more"
    );
    assert_eq!(hash(&b.file(big_id).local_path.unwrap()), hash(&big));

    // Another large file: "wait for a direct connection."
    let big2 = a.outside().join("big2.bin");
    make_file(&big2, THRESHOLD as usize, 3);
    let big2_id = a
        .send_files(vec![big2.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    let (asked, _) = wait_relay_confirm(&mut b_events).await;
    assert_eq!(asked, big2_id);
    b.confirm_relay(big2_id, false, ConnState::Relay).unwrap();
    b.wait_file(big2_id, FileState::WaitingDirect).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(b.bytes_done(big2_id), 0);
    // The path becomes direct (on both ends): the transfer starts by itself.
    a.debug_set_path_override(Some(ConnState::Direct));
    b.debug_set_path_override(Some(ConnState::Direct));
    b.wait_file(big2_id, FileState::Done).await;
    assert_eq!(hash(&b.file(big2_id).local_path.unwrap()), hash(&big2));
    assert!(matches!(
        b.confirm_relay(
            ferrybeam_core::ItemId::new(a.id(), 9999),
            true,
            ConnState::Relay
        ),
        Err(Error::NotFound(_))
    ));
}

/// `DirectOnly`: text syncs over the relay, file bytes wait for a direct
/// path and start automatically once there is one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_only_holds_files_until_the_path_is_direct() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay).relay_only().slow_never()).await;
    pair(&a, &b).await;
    assert_eq!(b.peer_state(&a), ConnState::Relay);

    // Messages and small operations still flow over the relay.
    let id = a.say("text is fine over the relay");
    b.wait_holds(id).await;
    assert_eq!(b.texts(), vec!["text is fine over the relay"]);

    // Even a tiny file does not.
    let src = a.outside().join("tiny.bin");
    make_file(&src, 20 * KB, 1);
    let mut b_events = b.events();
    let id = a
        .send_files(vec![src.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(id, FileState::WaitingDirect).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(b.file_state(id), Some(FileState::WaitingDirect));
    assert_eq!(b.bytes_done(id), 0);
    assert_eq!(a.debug_bytes_served(), 0, "no file byte left the sender");
    let parts = part_files(&b.received_dir());
    assert!(parts
        .iter()
        .all(|p| std::fs::metadata(p).unwrap().len() == 0));
    while let Some(ev) = b_events.try_recv() {
        assert!(!matches!(ev, Event::RelayConfirmNeeded { .. }));
    }
    // Answering "continue over relay" does not override DirectOnly.
    b.confirm_relay(id, true, ConnState::Relay).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(b.file_state(id), Some(FileState::WaitingDirect));

    // The path turns direct (on both ends): it starts without any further
    // action.
    a.debug_set_path_override(Some(ConnState::Direct));
    b.debug_set_path_override(Some(ConnState::Direct));
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));

    // Switching the policy at run time takes effect for waiting downloads.
    a.debug_set_path_override(None);
    b.debug_set_path_override(None);
    let src2 = a.outside().join("second.bin");
    make_file(&src2, 20 * KB, 2);
    let id2 = a
        .send_files(vec![src2.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(id2, FileState::WaitingDirect).await;
    b.set_settings(Settings {
        slow_files: SlowFiles::AskAbove(THRESHOLD - 1),
        ..b.settings()
    })
    .await
    .unwrap();
    b.wait_file(id2, FileState::Done).await;
    assert_eq!(hash(&b.file(id2).local_path.unwrap()), hash(&src2));
}

/// `SlowFiles::Unlimited`: nothing asks, whatever the size; and the limit
/// is the receiving device's setting (the sender keeps its own default).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unlimited_never_asks_on_a_slow_line() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay).relay_only()).await;
    pair(&a, &b).await;
    assert_eq!(b.peer_state(&a), ConnState::Relay);
    b.set_settings(Settings {
        slow_files: SlowFiles::Unlimited,
        ..b.settings()
    })
    .await
    .unwrap();
    let src = a.outside().join("big.bin");
    make_file(&src, 2 * MB, 6);
    let mut b_events = b.events();
    let id = a
        .send_files(vec![src.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));
    assert_eq!(b.file(id).done_path, Some(ConnState::Relay));
    while let Some(ev) = b_events.try_recv() {
        assert!(!matches!(ev, Event::RelayConfirmNeeded { .. }));
    }
}

/// The sending side enforces `DirectOnly` as well: it answers the request
/// but keeps the bytes back while its path is the relay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn direct_only_sender_keeps_bytes_back_on_the_relay() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_never()).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    a.debug_set_path_override(Some(ConnState::Relay));

    let src = a.outside().join("held.bin");
    make_file(&src, 600 * KB, 1);
    let id = a
        .send_files(vec![src.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    // The sender tells the receiver why nothing comes. The receiver asks
    // again every 1.5 s; the whole time (also while it asks) it shows the
    // line the sender holds the file on.
    b.wait_file(id, FileState::WaitingDirect).await;
    let until = std::time::Instant::now() + Duration::from_secs(4);
    while std::time::Instant::now() < until {
        assert_eq!(
            b.file(id).path,
            ConnState::Relay,
            "the receiver shows the sender's path"
        );
        tokio::task::yield_now().await;
    }
    assert_eq!(a.debug_bytes_served(), 0);
    assert_eq!(b.bytes_done(id), 0);

    // The sender's path becomes direct. (Set, not the real one: under load
    // iroh may stay on the relay for longer than the test waits.)
    a.debug_set_path_override(Some(ConnState::Direct));
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));
    assert_eq!(a.debug_bytes_served(), 600 * KB as u64);
}

/// A path change in the middle of a transfer is re-evaluated immediately
/// and does not break the transfer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn path_change_mid_transfer_pauses_and_continues() {
    let relay = relay().await;
    let total = 8 * MB;
    let a = Peer::start("alpha", Opts::relay(&relay).slow_send(40)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    // Both sides on a direct path. Set, not the real one: right after
    // pairing, and under load for longer, iroh may still (or again) be on
    // the relay.
    a.debug_set_path_override(Some(ConnState::Direct));
    b.debug_set_path_override(Some(ConnState::Direct));
    let src = a.outside().join("movie.mkv");
    make_file(&src, total, 9);
    let mut b_events = b.events();
    let id = a
        .send_files(vec![src.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];

    // Starts on the direct path without asking.
    let started = wait_event(&mut b_events, LONG, |ev| match ev {
        Event::TransferProgress {
            item,
            state: FileState::Downloading,
            bytes_done,
            ..
        } if *item == id && *bytes_done >= 512 * KB as u64 => Some(*bytes_done),
        _ => None,
    })
    .await
    .expect("progress events while downloading");
    assert!(
        started < total as u64 / 2,
        "transfer ran too fast for this test"
    );
    // The connection falls back to the relay.
    b.debug_set_path_override(Some(ConnState::Relay));
    let (asked, _) = wait_relay_confirm(&mut b_events).await;
    assert_eq!(asked, id);
    b.wait_file(id, FileState::NeedRelayConfirm).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let paused_at = b.bytes_done(id);
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert_eq!(b.bytes_done(id), paused_at, "nothing is read while paused");
    assert!(paused_at >= started && paused_at < total as u64);
    assert_eq!(
        std::fs::metadata(&part_files(&b.received_dir())[0])
            .unwrap()
            .len(),
        paused_at
    );

    // Direct again: continues where it stopped, on the same stream.
    b.debug_set_path_override(Some(ConnState::Direct));
    b.wait_file(id, FileState::Done).await;
    assert_eq!(hash(&b.file(id).local_path.unwrap()), hash(&src));
    assert_eq!(
        a.debug_bytes_served(),
        total as u64,
        "the sender served every byte exactly once"
    );
}

// ---------------------------------------------------------------- raw protocol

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

async fn send_frame<M: Message>(send: &mut iroh::endpoint::SendStream, msg: &M) {
    let body = msg.encode_to_vec();
    send.write_all(&(body.len() as u32).to_be_bytes())
        .await
        .unwrap();
    send.write_all(&body).await.unwrap();
}

async fn read_frame<M: Message + Default>(recv: &mut iroh::endpoint::RecvStream) -> Option<M> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.ok()?;
    let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut body).await.ok()?;
    M::decode(body.as_slice()).ok()
}

/// Tries the sync handshake; returns the reject frame the node answered with.
async fn try_sync(
    conn: &Connection,
    circle: &[u8],
    proof: Option<proto::SignedOp>,
) -> Option<proto::SyncReject> {
    let (mut send, mut recv) = conn.open_bi().await.ok()?;
    let hello = proto::SyncFrame {
        kind: Some(proto::sync_frame::Kind::Hello(proto::SyncHello {
            circle_id: circle.to_vec(),
            vv: Vec::new(),
            proof,
            instance: Vec::new(),
            removals: Vec::new(),
        })),
    };
    send_frame(&mut send, &hello).await;
    let reply: proto::SyncFrame =
        tokio::time::timeout(Duration::from_secs(10), read_frame(&mut recv))
            .await
            .ok()??;
    match reply.kind {
        Some(proto::sync_frame::Kind::Reject(r)) => Some(r),
        other => panic!("expected a rejection, got {other:?}"),
    }
}

/// Tries to request a file; returns true if the node served any reply.
async fn try_xfer(endpoint: &Endpoint, target: EndpointAddr, item: ferrybeam_core::ItemId) -> bool {
    let Ok(conn) = endpoint.connect(target, ALPN_XFER).await else {
        return false;
    };
    let Ok((mut send, mut recv)) = conn.open_bi().await else {
        return false;
    };
    let request = proto::XferRequest {
        author: item.author.as_bytes().to_vec(),
        seq: item.seq,
        offset: 0,
        policy: 0,
        relay_ok: true,
        bt_ok: true,
    };
    let body = request.encode_to_vec();
    if send
        .write_all(&(body.len() as u32).to_be_bytes())
        .await
        .is_err()
        || send.write_all(&body).await.is_err()
    {
        return false;
    }
    let reply: Option<proto::XferHeader> =
        tokio::time::timeout(Duration::from_secs(5), read_frame(&mut recv))
            .await
            .ok()
            .flatten();
    reply.is_some()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn strangers_and_removed_devices_are_refused_on_every_protocol() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let src = a.outside().join("private.bin");
    make_file(&src, 50 * KB, 1);
    let item = a
        .send_files(vec![src], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(item, FileState::Done).await;
    c.wait_file(item, FileState::Done).await;
    let circle = a.circle().unwrap().id;
    let served_to_members = a.debug_bytes_served();
    assert_eq!(served_to_members, 100 * KB as u64);

    // 1. A stranger with its own key.
    let stranger = raw_endpoint(&relay, iroh::SecretKey::generate()).await;
    let conn = stranger.connect(addr_of(&a), ALPN_SYNC).await.unwrap();
    let reject = try_sync(&conn, circle.as_bytes(), None)
        .await
        .expect("a reject frame");
    assert_eq!(reject.code, proto::RejectCode::NotMember as i32);
    assert!(reject.proofs.is_empty());
    // The node closes the connection; nothing else is answered.
    let closed = tokio::time::timeout(Duration::from_secs(10), conn.closed()).await;
    assert!(closed.is_ok(), "connection is closed after the rejection");
    assert!(!try_xfer(&stranger, addr_of(&a), item).await);
    // A wrong circle id is refused too.
    let conn = stranger.connect(addr_of(&a), ALPN_SYNC).await.unwrap();
    let reject = try_sync(&conn, &[7u8; 16], None)
        .await
        .expect("a reject frame");
    assert_eq!(reject.code, proto::RejectCode::CircleMismatch as i32);
    // A stranger replaying somebody else's membership proof gains nothing.
    let c_log_len = a.debug_log_tip(c.id()).0;
    stranger.close().await;

    // 2. Gamma is removed while it is switched off, so it cannot react.
    let c_id = c.id();
    let c_stopped = c.stop().await;
    a.remove_member(c_id).await.unwrap();
    let ok = wait_until(LONG, || b.member_count() == 2).await;
    assert!(ok);
    // Somebody uses gamma's key (the device itself, or a thief).
    let (c_key, created) =
        ferrybeam_core::keystore::load_or_create(&c_stopped.dir(), &PlainKeyProtector).unwrap();
    assert!(!created);
    assert_eq!(DeviceId::from(c_key.public()), c_id);
    let removed = raw_endpoint(&relay, c_key).await;
    for target in [&a, &b] {
        let conn = removed.connect(addr_of(target), ALPN_SYNC).await.unwrap();
        let reject = try_sync(&conn, circle.as_bytes(), None)
            .await
            .expect("a reject frame");
        assert_eq!(reject.code, proto::RejectCode::NotMember as i32);
        // The rejection carries the certificate of the removal (the removal
        // is its last operation), so the device can learn it.
        let proof = reject.proofs.first().cloned().expect("removal proof");
        let op = ferrybeam_core::op::Op::verify(proof.ops.last().expect("a removal")).unwrap();
        assert!(matches!(
            op.body,
            ferrybeam_core::op::OpBody::MemberRemove { device, .. } if device == c_id
        ));
        assert!(!try_xfer(&removed, addr_of(target), item).await);
    }
    removed.close().await;
    assert_eq!(
        a.debug_bytes_served(),
        served_to_members,
        "no file byte for non-members"
    );
    assert_eq!(
        a.debug_log_tip(c_id).0,
        c_log_len,
        "nothing signed with the removed key was taken"
    );

    // 3. When gamma itself comes back it finds out and starts over alone.
    let c = c_stopped.start().await;
    let ok = wait_until(LONG, || c.member_count() == 1).await;
    assert!(ok, "gamma: {:?}", c.circle());
    assert_ne!(c.circle().unwrap().id, circle);
    assert_eq!(a.member_count(), 2);
    // a and b are (still, or again) connected. On which path is up to
    // iroh: under load it can be the relay for a while.
    assert!(
        wait_until(LONG, || a.peer_state(&b) != ConnState::Offline).await,
        "the circle itself is unaffected"
    );
}

// ---------------------------------------------------------------- offline delivery seam

#[derive(Debug, Default)]
struct RecordingMailbox {
    boxes: Mutex<HashMap<DeviceId, Vec<Vec<u8>>>>,
}

impl RecordingMailbox {
    fn take(&self, recipient: &DeviceId) -> Vec<Vec<u8>> {
        self.boxes
            .lock()
            .unwrap()
            .remove(recipient)
            .unwrap_or_default()
    }
}

impl OfflineDelivery for RecordingMailbox {
    fn deliver<'a>(&'a self, recipient: DeviceId, envelope: Vec<u8>) -> DeliveryFuture<'a, ()> {
        Box::pin(async move {
            self.boxes
                .lock()
                .unwrap()
                .entry(recipient)
                .or_default()
                .push(envelope);
            Ok(())
        })
    }
    fn wake<'a>(&'a self, _recipient: DeviceId) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn fetch<'a>(&'a self, _limit: u32) -> DeliveryFuture<'a, (Vec<MailboxMessage>, bool)> {
        Box::pin(async { Err(DeliveryError::Unavailable) })
    }
    fn ack<'a>(&'a self, _up_to_id: u64) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
    fn register<'a>(
        &'a self,
        _allow: Vec<DeviceId>,
        _push_token: Option<String>,
    ) -> DeliveryFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mailbox_envelopes_and_direct_sync_give_the_same_result() {
    let relay = relay().await;
    let mailbox = Arc::new(RecordingMailbox::default());
    let a = Peer::start(
        "alpha",
        Opts {
            delivery: Some(mailbox.clone()),
            ..Opts::relay(&relay)
        },
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let b_id = b.id();
    // Operations written while beta was still connecting (its own
    // `MemberAdd`, for one) may have been mailed; start from a clean slate.
    mailbox.take(&b_id);
    let online = a.say("while both are online");
    b.wait_holds(online).await;
    synced(&[&a, &b]).await;
    assert!(
        mailbox.take(&b_id).is_empty(),
        "nothing is mailed to a connected peer"
    );

    // Beta goes offline; alpha keeps writing.
    let b_stopped = b.stop().await;
    let ok = wait_until(LONG, || {
        a.circle().unwrap().members[1].state == ConnState::Offline
    })
    .await;
    assert!(ok);
    let first = a.say("first offline message");
    let huge = "x".repeat(20 * KB);
    let big = a.say(&huge);
    let second = a.say("second offline message");
    let ok = wait_until(LONG, || {
        mailbox.boxes.lock().unwrap().get(&b_id).map(Vec::len) == Some(2)
    })
    .await;
    assert!(
        ok,
        "two small messages are sealed for beta; the 20 KB text is not"
    );
    // Handed to the mailbox: "sent", not yet "delivered"; the large one
    // waits for beta.
    let ok = wait_until(LONG, || {
        [first, second].iter().all(|id| {
            a.node.item(*id).unwrap().unwrap().deliveries[0].state
                == ferrybeam_core::DeliveryState::Sent
        })
    })
    .await;
    assert!(ok);
    assert_eq!(
        a.node.item(big).unwrap().unwrap().deliveries[0].state,
        ferrybeam_core::DeliveryState::Waiting
    );
    let envelopes = mailbox.take(&b_id);
    for env in &envelopes {
        assert!(env.len() <= 16 * KB);
        assert!(
            !env.windows(7).any(|w| w == b"offline"),
            "content is encrypted"
        );
    }
    let a_stopped = a.stop().await;

    // Beta wakes up alone and reads its mailbox, in whatever order and
    // twice. Each message shows at once, in the order it was written.
    let b = b_stopped.start().await;
    assert_eq!(b.texts(), vec!["while both are online"]);
    assert!(b.ingest_envelope(&envelopes[1]).unwrap());
    assert_eq!(b.texts().len(), 2);
    assert!(b.ingest_envelope(&envelopes[0]).unwrap());
    assert!(
        !b.ingest_envelope(&envelopes[0]).unwrap(),
        "duplicates are ignored"
    );
    assert!(!b.ingest_envelope(&envelopes[1]).unwrap());
    assert_eq!(
        b.texts(),
        vec![
            "while both are online",
            "first offline message",
            "second offline message"
        ]
    );
    // Envelopes for somebody else or damaged ones are rejected.
    let mut damaged = envelopes[0].clone();
    let last = damaged.len() - 1;
    damaged[last] ^= 1;
    assert!(matches!(b.ingest_envelope(&damaged), Err(Error::Crypto(_))));
    assert!(matches!(b.ingest_envelope(b"junk"), Err(Error::Crypto(_))));

    // Alpha returns: the direct connection delivers the same messages again
    // plus the large one. The result is one copy of each, in the same
    // order, and each is confirmed now.
    let a = a_stopped.start().await;
    synced(&[&a, &b]).await;
    b.wait_holds(big).await;
    for id in [online, first, big, second] {
        a.wait_delivery(id, &b, ferrybeam_core::DeliveryState::Delivered)
            .await;
    }
    assert_eq!(a.texts().len(), 4);
    assert_eq!(a.texts(), b.texts());
    assert_eq!(a.item_ids(), b.item_ids());
    assert_eq!(a.debug_op_count(), b.debug_op_count());
    assert_eq!(b.texts()[2], huge);

    // Reserved for phase two.
    assert!(matches!(
        a.set_push_token(None).await,
        Err(Error::Unsupported(_))
    ));
    assert!(matches!(
        a.handle_push("{}").await,
        Err(Error::Unsupported(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn settings_persist_and_switching_to_offline_rebinds() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    // The relay is in the device info as soon as it is chosen, before the
    // connection to it is up.
    a.wait_relay().await;
    assert!(wait_until(LONG, || a.relay_connected()).await);

    let defaults = a.settings();
    assert_eq!(defaults.relay_policy, RelayPolicy::Default);
    assert_eq!(defaults.relay, RelayChoice::Official);
    assert_eq!(defaults.server_url, None);
    assert_eq!(
        defaults.auto_download_limit, None,
        "desktop default: no limit"
    );
    assert!(matches!(
        a.set_settings(Settings {
            relay: RelayChoice::Custom("not a url".into()),
            ..defaults.clone()
        })
        .await,
        Err(Error::InvalidArgument(_))
    ));
    let wanted = Settings {
        relay_policy: RelayPolicy::Offline,
        slow_files: SlowFiles::Unlimited,
        auto_download_limit: Some(5 * MB as u64),
        relay: RelayChoice::IrohPublic,
        server_url: Some("https://fb.example".into()),
    };
    synced(&[&a, &b]).await;
    let old_session = b.debug_session_id(a.id());
    assert!(old_session.is_some());
    a.set_settings(wanted.clone()).await.unwrap();
    assert_eq!(a.settings(), wanted);
    // The endpoint was rebound without a relay; the peers find each other
    // again directly (the port is kept, so the remembered address works).
    assert!(a.device().unwrap().relay_url.is_none());
    assert!(!a.relay_connected(), "no relay under Offline");
    // The old connection went with the old endpoint: beta is on a new
    // session. (Whether beta reports alpha offline in between depends on
    // timing: if the new connection is in before the old session's task
    // has wound up, it simply takes over.)
    let replaced = wait_until(LONG, || {
        b.debug_session_id(a.id())
            .is_some_and(|id| Some(id) != old_session)
    })
    .await;
    assert!(replaced, "beta's connection to alpha was replaced");
    synced(&[&a, &b]).await;
    let id = a.say("still talking");
    b.wait_holds(id).await;
    assert_eq!(b.texts(), vec!["still talking"]);

    // Everything is still there after a restart.
    let a = a.stop().await.start().await;
    assert_eq!(a.settings(), wanted);
    assert_eq!(a.device().unwrap().name, "alpha");
    synced(&[&a, &b]).await;

    // Going back to "nothing chosen" (the official relay and server) is
    // not stored as a value: it reads back as unset after a restart.
    let back = Settings {
        relay: RelayChoice::Official,
        server_url: None,
        ..wanted
    };
    a.set_settings(back.clone()).await.unwrap();
    let a = a.stop().await.start().await;
    assert_eq!(a.settings(), back);
}

/// Review finding 4: the two ends of a connection choose their paths
/// independently. The bytes travel on the path the *sender* is on, so the
/// sender decides, applying the stricter of both policies.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sender_enforces_both_policies_when_the_path_views_differ() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    // From here on alpha (the sender) is on the relay while beta sees a
    // direct path. Both are set: the real paths are whatever iroh chose,
    // and under load they go back and forth between the two (logged:
    // direct, then relay for more than 30 s).
    a.debug_set_path_override(Some(ConnState::Relay));
    b.debug_set_path_override(Some(ConnState::Direct));

    // 1. Both `Default`, large file: beta's own view would not ask, but
    //    nothing leaves alpha until beta's user agrees.
    let big = a.outside().join("big.bin");
    make_file(&big, THRESHOLD as usize + 300 * KB, 1);
    let mut b_events = b.events();
    let big_id = a
        .send_files(vec![big.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    let (asked, _) = wait_relay_confirm(&mut b_events).await;
    assert_eq!(asked, big_id);
    b.wait_file(big_id, FileState::NeedRelayConfirm).await;
    assert_eq!(
        a.debug_bytes_served(),
        0,
        "nothing was sent over the relay unasked"
    );
    assert_eq!(b.file(big_id).path, ConnState::Relay);
    b.confirm_relay(big_id, true, ConnState::Relay).unwrap();
    b.wait_file(big_id, FileState::Done).await;
    assert_eq!(hash(&b.file(big_id).local_path.unwrap()), hash(&big));
    // The receiver records the path the data really took.
    assert_eq!(b.file(big_id).done_path, Some(ConnState::Relay));
    let served = a.debug_bytes_served();
    assert_eq!(served, THRESHOLD + 300 * KB as u64);

    // A small file needs no question.
    let small = a.outside().join("small.bin");
    make_file(&small, 100 * KB, 2);
    let small_id = a
        .send_files(vec![small], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(small_id, FileState::Done).await;
    assert_eq!(b.file(small_id).done_path, Some(ConnState::Relay));

    // 2. Beta switches to `DirectOnly` (alpha stays `Default`): alpha
    //    honours beta's policy on alpha's own path, even for a tiny file
    //    and even though beta sees a direct path.
    b.set_settings(Settings {
        slow_files: SlowFiles::Never,
        ..b.settings()
    })
    .await
    .unwrap();
    let served = a.debug_bytes_served();
    let tiny = a.outside().join("tiny.bin");
    make_file(&tiny, 10 * KB, 3);
    let tiny_id = a
        .send_files(vec![tiny.clone()], ferrybeam_core::SendTo::All)
        .await
        .unwrap()[0];
    b.wait_file(tiny_id, FileState::WaitingDirect).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(
        a.debug_bytes_served(),
        served,
        "DirectOnly: not one byte over the relay"
    );
    // Consent given earlier or now does not override `DirectOnly`.
    b.confirm_relay(tiny_id, true, ConnState::Relay).unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(a.debug_bytes_served(), served);
    // Alpha's path becomes direct: it starts by itself.
    a.debug_set_path_override(Some(ConnState::Direct));
    b.wait_file(tiny_id, FileState::Done).await;
    assert_eq!(hash(&b.file(tiny_id).local_path.unwrap()), hash(&tiny));
    assert_eq!(b.file(tiny_id).done_path, Some(ConnState::Direct));
}
