//! Independent security review of the point-to-point message model
//! (`docs/architecture/messaging.md`). Properties `pN` are listed in
//! `src/store_tests.rs`; "step N" is a step of the receiving rules.
//!
//! Every test is an attack that was tried and held (`holds_...`); the test
//! asserts the protection, for regression.
//!
//! Most attacks run against `Store` directly (roster rows and signed
//! messages, no network), the way `src/store_tests.rs` does, because that
//! is where every receiving rule lives and the clock can be controlled.
//! The ones that need the real wire (envelopes, file requests, streams)
//! run over the in-process relay like the other integration tests.

// Tests use the system directly (see `clippy.toml`).
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

mod common;

use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

use common::*;
use ferrybeam_core::{
    envelope, hlc,
    msg::{Msg, MsgBody, MSG_DOMAIN},
    proto::MsgAckState,
    store::{Store, Verdict},
    DeliveryState, DeviceId, Error, FileState, ItemId, Platform, SendTo, Settings,
};
use iroh::SecretKey;

// ------------------------------------------------------------ store harness

fn now() -> u64 {
    hlc::wall_ms()
}

/// One device: its key and its database (in memory).
struct Dev {
    sk: SecretKey,
    id: DeviceId,
    store: Store,
}

fn dev(name: &str) -> Dev {
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let store = Store::open_in_memory(id).unwrap();
    store.init_profile(&sk, name, Platform::Cli).unwrap();
    Dev { sk, id, store }
}

impl Dev {
    fn remove(&self, other: &DeviceId) {
        self.store
            .remove_member(&self.sk, other, now())
            .unwrap()
            .expect("a member");
    }

    /// Pairs with `host` the way `pair.rs` does: this device used a code
    /// `host` showed.
    fn join(&self, host: &Dev) {
        let req = self.store.roster_hello();
        let (accept, e1) = host
            .store
            .pair_host_accept(&host.sk, &self.id, &req, now())
            .unwrap();
        let (e2, _) = self
            .store
            .pair_joiner_commit(&self.sk, &host.id, &accept, &e1, now())
            .unwrap();
        host.store
            .pair_host_commit(&host.sk, &req, &e1, &e2, now())
            .unwrap();
    }

    /// What a sync session with `from` brings: its roster.
    fn pull(&self, from: &Dev) {
        self.store
            .merge_roster(&self.sk, &from.store.roster_hello(), now())
            .unwrap();
    }

    fn active(&self) -> BTreeSet<DeviceId> {
        self.store
            .active_members()
            .unwrap()
            .into_iter()
            .map(|m| m.device)
            .collect()
    }

    fn say(&self, to: SendTo, text: &str) -> Msg {
        self.store
            .send_msgs(
                &self.sk,
                &to,
                vec![(MsgBody::Text { text: text.into() }, None)],
            )
            .unwrap()
            .remove(0)
    }

    fn hear_at(&self, msgs: &[Msg], via: Option<DeviceId>, at: u64) -> Vec<Verdict> {
        self.store
            .receive_msgs(msgs, via, at)
            .unwrap()
            .verdicts
            .into_iter()
            .map(|(_, v)| v)
            .collect()
    }

    fn hear(&self, msgs: &[Msg], via: Option<DeviceId>) -> Vec<Verdict> {
        self.hear_at(msgs, via, now())
    }

    fn holds(&self, id: &ItemId) -> bool {
        self.store.item(id).unwrap().is_some()
    }

    fn delivery(&self, msg: &Msg, to: &DeviceId) -> DeliveryState {
        self.store
            .deliveries(msg.stamp)
            .unwrap()
            .into_iter()
            .find(|d| d.device == *to)
            .map(|d| d.state)
            .expect("a delivery")
    }

    /// A message signed by this device by hand: what a device that does
    /// not play by the rules (or a thief of its key) can send.
    fn forge(&self, stamp: u64, to: &[DeviceId], body: MsgBody) -> Msg {
        let mut to = to.to_vec();
        to.sort();
        Msg::create(&self.sk, stamp, to, false, body).unwrap()
    }

    fn retract(&self, stamp: u64, to: &[DeviceId], target: ItemId) -> Msg {
        self.forge(stamp, to, MsgBody::Retract { target })
    }
}

fn sync_all(devs: &[&Dev]) {
    for _ in 0..3 {
        for a in devs {
            for b in devs {
                if a.id != b.id {
                    a.pull(b);
                }
            }
        }
    }
}

fn trio() -> (Dev, Dev, Dev) {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    assert_eq!(a.active().len(), 3);
    assert_eq!(b.active().len(), 3);
    assert_eq!(c.active().len(), 3);
    (a, b, c)
}

/// A fresh stamp for a hand-made message.
fn stamp() -> u64 {
    static LAST: std::sync::Mutex<u64> = std::sync::Mutex::new(0);
    let mut last = LAST.lock().unwrap();
    *last = hlc::compose(hlc::wall_ms(), 0).max(*last + 1);
    *last
}

// ===================================================================
// 1. Removal and membership races (properties 2 and 7)
// ===================================================================

/// After b knows c is removed: c's messages, its retractions (even of a
/// message c was a party to) and its answers have no effect, on any path.
#[test]
fn holds_p7_a_removed_key_has_no_effect_at_all() {
    let (a, b, c) = trio();
    // A message of a to b and c that both hold.
    let shared = a.say(SendTo::Devices(vec![b.id, c.id]), "shared");
    b.hear(std::slice::from_ref(&shared), Some(a.id));
    c.hear(std::slice::from_ref(&shared), Some(a.id));
    // b's own message to c, still waiting.
    let to_c = b.say(SendTo::Devices(vec![a.id, c.id]), "b to a and c");
    a.remove(&c.id);
    b.pull(&a);
    assert!(!b.active().contains(&c.id));
    assert_eq!(b.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    assert_eq!(b.delivery(&to_c, &a.id), DeliveryState::Waiting);
    // c's message (signed before or after its removal: the same).
    let from_c = c.forge(stamp(), &[a.id, b.id], MsgBody::Text { text: "c".into() });
    for via in [None, Some(c.id)] {
        assert_eq!(
            b.hear(std::slice::from_ref(&from_c), via),
            vec![Verdict::Refused]
        );
    }
    // c's retraction of the shared message: c was a party, but is out.
    let r = c.retract(stamp(), &[a.id, b.id], shared.id());
    for via in [None, Some(c.id)] {
        assert_eq!(
            b.hear(std::slice::from_ref(&r), via),
            vec![Verdict::Refused]
        );
    }
    assert!(b.holds(&shared.id()));
    assert_eq!(b.store.saved_retracts().unwrap(), 0);
    // c's answer about b's message cannot bring the cancelled delivery
    // back or move it on.
    for state in [MsgAckState::Received, MsgAckState::Refused] {
        assert!(b
            .store
            .apply_acks(&c.id, &[(to_c.id(), state)])
            .unwrap()
            .is_empty());
    }
    assert_eq!(b.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    // Nothing of b's goes to c any more, on either path.
    assert!(b.store.outgoing_to(&c.id).unwrap().is_empty());
    assert!(b.store.mailable().unwrap().iter().all(|(d, _)| *d != c.id));
    // New messages to "all" leave c out; naming it is refused.
    let later = b.say(SendTo::All, "later");
    assert_eq!(later.recipients, vec![a.id]);
    assert!(matches!(
        b.store.send_msgs(
            &b.sk,
            &SendTo::Devices(vec![c.id]),
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::NotMember)
    ));
}

// ===================================================================
// 2. Deleting and withdrawing (properties 5 and 6)
// ===================================================================

/// Retractions by a device that is not a party never act, whatever the
/// order (saved first, or after the target), and do not block a valid
/// retraction by a party.
#[test]
fn holds_p6_non_party_retractions_never_act_in_any_order() {
    let (a, b, c) = trio();
    // a writes to b only; c is not a party.
    let t1 = a.say(SendTo::Devices(vec![b.id]), "t1");
    // c's retraction arrives first, then the message.
    let r1 = c.retract(stamp(), &[b.id], t1.id());
    assert_eq!(
        b.hear(std::slice::from_ref(&r1), Some(c.id)),
        vec![Verdict::Received]
    );
    assert_eq!(b.store.saved_retracts().unwrap(), 1, "kept, not yet judged");
    assert_eq!(
        b.hear(std::slice::from_ref(&t1), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(
        b.holds(&t1.id()),
        "a non-party retraction saved first does nothing"
    );
    assert_eq!(b.store.saved_retracts().unwrap(), 0);
    // c's retraction after the message.
    let r2 = c.retract(stamp(), &[b.id], t1.id());
    b.hear(std::slice::from_ref(&r2), Some(c.id));
    assert!(b.holds(&t1.id()));
    assert_eq!(
        b.store.saved_retracts().unwrap(),
        0,
        "not saved when the target is held"
    );
    // b's own message to a: c tries to withdraw it from b.
    let mine = b.say(SendTo::Devices(vec![a.id]), "b to a");
    let r3 = c.retract(stamp(), &[b.id], mine.id());
    b.hear(std::slice::from_ref(&r3), Some(c.id));
    assert!(b.holds(&mine.id()));
    assert_eq!(b.delivery(&mine, &a.id), DeliveryState::Waiting);
    // A non-party retraction saved first, then a party's: the party's wins
    // when the message arrives.
    let t2 = a.say(SendTo::Devices(vec![b.id]), "t2");
    let r4 = c.retract(stamp(), &[b.id], t2.id());
    let r5 = a.retract(stamp(), &[b.id], t2.id());
    b.hear(&[r4, r5], None);
    b.hear(std::slice::from_ref(&t2), Some(a.id));
    assert!(!b.holds(&t2.id()));
    assert!(b.store.is_gone(&t2.id()).unwrap());
    // A retraction of a retraction does nothing (the retraction is not
    // even stored by its recipients).
    let r6 = a.retract(stamp(), &[b.id], t1.id());
    let r7 = a.retract(stamp(), &[b.id], r6.id());
    b.hear(std::slice::from_ref(&r7), Some(a.id));
    b.hear(std::slice::from_ref(&r6), Some(a.id));
    assert!(!b.holds(&t1.id()), "r6 still works");
}

/// Deleted or withdrawn messages do not come back: not by a resend, not
/// by a mailbox replay, not by a third member re-depositing them, not
/// after the device left the group and was paired again.
#[test]
fn holds_p5_nothing_deleted_comes_back() {
    let (a, b, c) = trio();
    let t = a.say(SendTo::Devices(vec![b.id, c.id]), "t");
    b.hear(std::slice::from_ref(&t), Some(a.id));
    c.hear(std::slice::from_ref(&t), Some(a.id));
    // Local delete on b; then every way back.
    b.store.delete_msg(&t.id()).unwrap();
    for via in [Some(a.id), None] {
        assert_eq!(
            b.hear(std::slice::from_ref(&t), via),
            vec![Verdict::Received]
        );
        assert!(!b.holds(&t.id()));
    }
    // Withdrawn by c (a party): a and b lose it for good.
    let u = a.say(SendTo::Devices(vec![b.id, c.id]), "u");
    b.hear(std::slice::from_ref(&u), Some(a.id));
    c.hear(std::slice::from_ref(&u), Some(a.id));
    let (_, r) = c.store.delete_everywhere(&c.sk, &u.id()).unwrap();
    let r = r.unwrap();
    a.hear(std::slice::from_ref(&r), Some(c.id));
    b.hear(std::slice::from_ref(&r), None);
    assert!(!a.holds(&u.id()) && !b.holds(&u.id()));
    assert!(a
        .store
        .outgoing_to(&b.id)
        .unwrap()
        .iter()
        .all(|m| m.id() != u.id()));
    b.hear(std::slice::from_ref(&u), None);
    assert!(!b.holds(&u.id()));
    // After b leaves the group and is paired again the record stays.
    b.store.leave(&b.sk, now()).unwrap();
    assert!(b.store.is_gone(&t.id()).unwrap());
    b.join(&a);
    assert!(b.store.is_gone(&t.id()).unwrap());
    for via in [Some(a.id), None] {
        assert_eq!(
            b.hear(std::slice::from_ref(&t), via),
            vec![Verdict::Received]
        );
        assert!(!b.holds(&t.id()));
    }
}

// ===================================================================
// 3. Resource limits (question 7)
// ===================================================================

/// Saved retractions: at most 4096 per sender, oldest first; another
/// sender's flood does not push out an honest party's retraction.
#[test]
fn holds_saved_retractions_are_bounded_per_sender_and_isolated() {
    let (a, b, c) = trio();
    let t = a.say(SendTo::Devices(vec![b.id]), "t");
    let honest = a.retract(stamp(), &[b.id], t.id());
    b.hear(std::slice::from_ref(&honest), None);
    // c floods with 5000 retractions of made-up targets.
    let flood: Vec<Msg> = (0..5000u64)
        .map(|i| c.retract(stamp(), &[b.id], ItemId::new(a.id, 1 + i)))
        .collect();
    for chunk in flood.chunks(1024) {
        b.hear(chunk, Some(c.id));
    }
    assert_eq!(b.store.saved_retracts().unwrap(), 4096 + 1);
    // The honest one is still there.
    b.hear(std::slice::from_ref(&t), Some(a.id));
    assert!(!b.holds(&t.id()));
}

// ===================================================================
// 4. Over the wire: envelopes, file access, streams
// ===================================================================

/// An envelope that mixes a valid message with forged ones (bad
/// signature, non-member, not for this device, signature of
/// another key over the same payload): only the valid one is taken in;
/// an envelope with nothing valid is an error; a replay changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn holds_p1_envelope_with_mixed_items_keeps_only_valid_ones() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let a_key = key_of(&a.dir());
    let stranger = SecretKey::generate();
    let text = |t: &str| MsgBody::Text { text: t.into() };
    let good = Msg::create(&a_key, stamp(), vec![b.id()], false, text("good")).unwrap();
    let mut bad_sig = Msg::create(&a_key, stamp(), vec![b.id()], false, text("bad")).unwrap();
    bad_sig.signature[3] ^= 1;
    let mut other_key =
        Msg::create(&a_key, stamp(), vec![b.id()], false, text("other key")).unwrap();
    other_key.signature = stranger
        .sign(&[MSG_DOMAIN, other_key.payload.as_slice()].concat())
        .to_bytes()
        .to_vec();
    let non_member =
        Msg::create(&stranger, stamp(), vec![b.id()], false, text("stranger")).unwrap();
    let not_for_b = Msg::create(
        &a_key,
        stamp(),
        vec![DeviceId::from(stranger.public())],
        false,
        text("not for b"),
    )
    .unwrap();
    let all = [
        bad_sig.clone(),
        other_key.clone(),
        non_member.clone(),
        not_for_b.clone(),
        good.clone(),
    ];
    let sealed = envelope::seal(None, &all, &b.id(), envelope::MAX_ENVELOPE_BYTES).unwrap();
    assert!(b.ingest_envelope(&sealed).unwrap(), "something new");
    assert!(b.holds(good.id()));
    for m in &all[..4] {
        assert!(b.debug_message(m.id()).is_none(), "{:?}", m.body);
    }
    // Replayed: nothing new, no duplicate. (The call reports `NotMember`
    // because nothing was accepted and something was refused: only a log
    // line, the envelope is skipped either way.)
    let _ = b.ingest_envelope(&sealed);
    assert_eq!(b.texts(), vec!["good"]);
    assert_eq!(b.debug_msg_count(), 1);
    // Only invalid items: an error, nothing stored.
    let junk = envelope::seal(None, &all[..4], &b.id(), envelope::MAX_ENVELOPE_BYTES).unwrap();
    assert!(b.ingest_envelope(&junk).is_err());
    // An envelope sealed for somebody else cannot be opened.
    let for_a = envelope::seal(
        None,
        std::slice::from_ref(&good),
        &a.id(),
        envelope::MAX_ENVELOPE_BYTES,
    )
    .unwrap();
    assert!(b.ingest_envelope(&for_a).is_err());
}

async fn no_auto_download(p: &Peer) {
    p.set_settings(Settings {
        auto_download_limit: Some(0),
        ..p.settings()
    })
    .await
    .unwrap();
}

/// File access: a member that is not on the list, asking the
/// author or another recipient, gets exactly what it gets for an id that
/// does not exist, for a text message, or for a message deleted at the
/// provider. Only the listed recipient gets the bytes.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn holds_p3_non_recipients_cannot_tell_a_file_exists() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    let src = a.outside().join("secret.bin");
    make_file(&src, 100 * KB, 3);
    let file = a
        .send_files(vec![src], SendTo::Devices(vec![b.id()]))
        .await
        .unwrap()[0];
    let text_to_c = a.say_to(&[&c], "a text for gamma");
    c.wait_holds(text_to_c).await;
    b.wait_file(file, FileState::Done).await;
    let made_up = ItemId::new(a.id(), file.seq + 1);
    let answers = [
        c.debug_request_file(a.id(), file).await.unwrap(),
        c.debug_request_file(b.id(), file).await.unwrap(),
        c.debug_request_file(a.id(), made_up).await.unwrap(),
        c.debug_request_file(a.id(), text_to_c).await.unwrap(),
        c.debug_request_file(b.id(), ItemId::new(b.id(), 1))
            .await
            .unwrap(),
    ];
    assert!(answers.iter().all(|s| s == "NotFound"), "{answers:?}");
    // The listed recipient gets it from the author.
    assert_eq!(b.debug_request_file(a.id(), file).await.unwrap(), "Ok");
    // The author itself is not on the list: b does not serve it back.
    assert_eq!(
        a.debug_request_file(b.id(), file).await.unwrap(),
        "NotFound"
    );
    // Deleted at the provider: the same answer as for nothing.
    a.delete(file).unwrap();
    assert_eq!(
        b.debug_request_file(a.id(), file).await.unwrap(),
        "NotFound"
    );
}

/// Removal while a download is running: the provider closes the transfer
/// connection of a removed member (`net::reconcile_peers` ->
/// `close_all`), so the stream that was already past every check stops.
/// (The removed device also stops its own downloads once it learns of the
/// removal, so this does not isolate the provider side; the byte count on
/// the provider is the part that does.)
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn holds_p3_a_running_download_stops_when_the_downloader_is_removed() {
    let relay = relay().await;
    let limit = Arc::new(AtomicU64::new(MB as u64));
    let a = Peer::start(
        "alpha",
        Opts::relay(&relay).send_limit(&limit).slow_unlimited(),
    )
    .await;
    let b = Peer::start("beta", Opts::relay(&relay).slow_unlimited()).await;
    let c = Peer::start("gamma", Opts::relay(&relay).slow_unlimited()).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    no_auto_download(&c).await;
    let src = a.outside().join("big.bin");
    make_file(&src, 4 * MB, 11);
    let file = a.send_files(vec![src], SendTo::All).await.unwrap()[0];
    // b downloads until the provider stops at 1 MB.
    let ok = wait_until(LONG, || a.debug_bytes_served() >= MB as u64).await;
    assert!(
        ok,
        "the provider did not reach its limit: {} | {}",
        b.report(file),
        a.report(file)
    );
    let served = a.debug_bytes_served();
    a.remove_member(b.id()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    limit.store(u64::MAX, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_ne!(b.file_state(file), Some(FileState::Done));
    assert!(
        a.debug_bytes_served() <= served + 256 * KB as u64,
        "the stream was cut: {} more bytes",
        a.debug_bytes_served() - served
    );
}
