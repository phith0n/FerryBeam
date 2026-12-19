//! Independent security review of the point-to-point message model
//! (`docs/p2p-design.md` 14.1 / 14.3), commits 9e8db8b and 28e5f9a.
//!
//! Every test is an attack. Two kinds:
//!
//! * `defect_...` / `limit_...`: the attack works on the current code. The
//!   test asserts that it works (so it passes today); the comment says what
//!   the correct behaviour would be. When the defect is fixed the test
//!   fails and has to be turned around.
//! * `fixed_...`: they were `defect_...` / `limit_...` until the fixes of
//!   `docs/p2p-design.md` section 18; the attack steps are unchanged, the
//!   assertions now check that the defect no longer happens.
//! * `holds_...`: the attack was tried and the protection held. The test
//!   asserts the protection, for regression.
//!
//! Most attacks run against `Store` directly (signed operations and
//! messages, no network), the way `src/store_tests.rs` does, because that
//! is where every receiving rule lives and the clock can be controlled.
//! The ones that need the real wire (envelopes, file requests, streams)
//! run over the in-process relay like the other integration tests.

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
    op::{Op, OpBody},
    proto::{self, msg_payload::Body, MsgAckState},
    store::{Store, Verdict},
    CircleId, DeliveryState, DeviceId, Error, FileState, ItemContent, ItemId, Platform, Scope,
    SendTo, Settings,
};
use iroh::SecretKey;
use prost::Message;

// ------------------------------------------------------------ store harness

const DAY_MS: u64 = 24 * 3600 * 1000;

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
    store.ensure_circle(name, Platform::Cli).unwrap();
    Dev { sk, id, store }
}

impl Dev {
    fn note(&self, s: &str) -> Op {
        self.store
            .append_local(
                &self.sk,
                OpBody::DeviceInfo {
                    name: s.into(),
                    platform: Platform::Cli,
                    relay_url: None,
                },
            )
            .unwrap()
            .0
    }

    fn add(&self, other: &Dev) -> Op {
        self.store
            .append_member_add(&self.sk, other.id, "joiner", Platform::Cli)
            .unwrap()
            .0
    }

    fn remove(&self, other: &DeviceId) -> Vec<Op> {
        self.store.append_member_remove(&self.sk, *other).unwrap().0
    }

    fn join(&self, host: &Dev) {
        let add = host.add(self);
        self.store
            .begin_join(&host.store.snapshot().unwrap(), &add, host.id, now())
            .unwrap();
        self.pull(host);
        assert_eq!(self.store.joining().unwrap(), None);
    }

    fn all_ops(&self) -> Vec<Op> {
        let mut out = Vec::new();
        for (author, limit) in self.store.authors().unwrap() {
            out.extend(
                self.store
                    .ops_after(&author, 0, limit, 100_000, usize::MAX)
                    .unwrap(),
            );
        }
        out
    }

    /// What a sync session with `from` brings: certificates, logs,
    /// certificates.
    fn pull(&self, from: &Dev) {
        let tail = from.store.membership_tail().unwrap();
        self.store.ingest_groups(&tail, now()).unwrap();
        self.store.ingest(&from.all_ops(), now()).unwrap();
        self.store.ingest_groups(&tail, now()).unwrap();
    }

    fn active(&self) -> BTreeSet<DeviceId> {
        self.store
            .active_members()
            .unwrap()
            .into_iter()
            .map(|m| m.device)
            .collect()
    }

    fn circle(&self) -> CircleId {
        self.store.circle_id().unwrap()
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
    fn forge(&self, circle: CircleId, stamp: u64, to: &[DeviceId], body: MsgBody) -> Msg {
        let mut to = to.to_vec();
        to.sort();
        Msg::create(&self.sk, circle, stamp, to, false, body).unwrap()
    }

    fn retract(&self, circle: CircleId, stamp: u64, to: &[DeviceId], target: ItemId) -> Msg {
        self.forge(circle, stamp, to, MsgBody::Retract { target })
    }
}

/// Signs raw payload fields (bodies `Msg::create` refuses to build).
fn sign_raw(
    sk: &SecretKey,
    circle: CircleId,
    stamp: u64,
    to: &[DeviceId],
    to_all: bool,
    body: Option<Body>,
) -> proto::SignedMsg {
    let mut to = to.to_vec();
    to.sort();
    let payload = proto::MsgPayload {
        circle_id: circle.as_bytes().to_vec(),
        author: sk.public().as_bytes().to_vec(),
        stamp,
        recipients: to.iter().map(|d| d.as_bytes().to_vec()).collect(),
        to_all,
        body,
    }
    .encode_to_vec();
    let mut input = MSG_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    proto::SignedMsg { payload, signature }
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
    for (d, name) in [(&a, "a"), (&b, "b"), (&c, "c")] {
        d.note(name);
    }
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

fn random_device() -> DeviceId {
    DeviceId::from(SecretKey::generate().public())
}

// ===================================================================
// 1. Receiving rules (design 5, property 1)
// ===================================================================

/// Rules 3-6 for every combination that should be refused, on both paths.
/// Includes a message from a key that is not a member at all, a member's
/// message for somebody else, a message of another circle, and a member's
/// message relayed by a third member on a direct connection.
#[test]
fn holds_p1_every_refusal_branch_on_both_paths() {
    let (a, b, c) = trio();
    let stranger = dev("stranger");
    let circle = b.circle();
    let cases: Vec<(&str, Msg)> = vec![
        (
            "non-member author",
            stranger.forge(circle, stamp(), &[b.id], MsgBody::Text { text: "x".into() }),
        ),
        (
            "not for this device",
            a.forge(circle, stamp(), &[c.id], MsgBody::Text { text: "x".into() }),
        ),
        (
            "other circle",
            a.forge(
                CircleId::random(),
                stamp(),
                &[b.id],
                MsgBody::Text { text: "x".into() },
            ),
        ),
    ];
    for (what, msg) in &cases {
        for via in [None, Some(msg.author)] {
            assert_eq!(
                b.hear(std::slice::from_ref(msg), via),
                vec![Verdict::Refused],
                "{what} via {via:?}"
            );
            assert!(!b.holds(&msg.id()), "{what}");
        }
    }
    // Rule 6: on a direct connection only the author itself may hand over
    // its message, even though the message is valid and meant for b.
    let relayed = a.say(SendTo::Devices(vec![b.id, c.id]), "relay me");
    assert_eq!(
        b.hear(std::slice::from_ref(&relayed), Some(c.id)),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(&relayed.id()));
    // A retraction (of a message b holds) relayed by a third device on a
    // direct connection is refused too, before it can act.
    let mine = b.say(SendTo::Devices(vec![a.id, c.id]), "b's message");
    let r = a.retract(circle, stamp(), &[b.id], mine.id());
    assert_eq!(
        b.hear(std::slice::from_ref(&r), Some(c.id)),
        vec![Verdict::Refused]
    );
    assert!(b.holds(&mine.id()));
}

/// The mailbox path has no "author is the peer" rule (design 5, step 6):
/// any device that can put an envelope into b's mailbox (any member, or
/// the server replaying) can hand b any valid message of a member that
/// names b. What remains: the signature, the circle, the author being a
/// member here and b being on the list. This test pins exactly that: the
/// depositor gets nothing beyond "deliver what was meant for b anyway".
#[test]
fn holds_p1_mailbox_accepts_only_what_names_this_device_whoever_deposits_it() {
    let (a, b, c) = trio();
    // c holds a's message to b and c; c (or the server) puts it into b's
    // mailbox: b takes it, as it would from a. Design: accepted.
    let both = a.say(SendTo::Devices(vec![b.id, c.id]), "to b and c");
    assert_eq!(
        c.hear(std::slice::from_ref(&both), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&both), None),
        vec![Verdict::Received]
    );
    assert!(b.holds(&both.id()));
    // c cannot use the mailbox to give b a's message to c alone.
    let only_c = a.say(SendTo::Devices(vec![c.id]), "to c only");
    assert_eq!(
        b.hear(std::slice::from_ref(&only_c), None),
        vec![Verdict::Refused]
    );
    // Nor change who a message is for: the list is under a's signature.
    let mut tampered = only_c.clone();
    tampered.recipients = vec![b.id];
    let signed = tampered.to_signed();
    assert!(
        Msg::verify(&signed).is_ok(),
        "list not in the bytes, only in the struct"
    );
    let decoded = Msg::verify(&signed).unwrap();
    assert_eq!(
        decoded.recipients,
        vec![c.id],
        "the signed bytes still say c"
    );
    assert_eq!(b.hear(&[decoded], None), vec![Verdict::Refused]);
}

/// The same id with other content (a member signing twice): the first
/// stays, the second is refused, on both paths. A replay of the first is
/// answered `received` without a second copy.
#[test]
fn holds_p1_same_id_other_content_is_refused_and_the_first_stays() {
    let (a, b, _c) = trio();
    let s = stamp();
    let first = a.forge(
        b.circle(),
        s,
        &[b.id],
        MsgBody::Text {
            text: "first".into(),
        },
    );
    let second = a.forge(
        b.circle(),
        s,
        &[b.id],
        MsgBody::Text {
            text: "second".into(),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&first), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&second), None),
        vec![Verdict::Refused]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&second), Some(a.id)),
        vec![Verdict::Refused]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&first), None),
        vec![Verdict::Received]
    );
    match b.store.item(&first.id()).unwrap().unwrap().content {
        ItemContent::Text { text } => assert_eq!(text, "first"),
        other => panic!("{other:?}"),
    }
    assert_eq!(b.store.msg_count().unwrap(), 1);
}

// ===================================================================
// 2. Removal and membership races (properties 2 and 7)
// ===================================================================

/// After b knows c is removed: c's messages, its retractions (even of a
/// message c was a party to) and its answers have no effect, on any path.
#[test]
fn holds_p7_a_removed_key_has_no_effect_at_all() {
    let (a, b, c) = trio();
    let circle = b.circle();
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
    let from_c = c.forge(
        circle,
        stamp(),
        &[a.id, b.id],
        MsgBody::Text { text: "c".into() },
    );
    for via in [None, Some(c.id)] {
        assert_eq!(
            b.hear(std::slice::from_ref(&from_c), via),
            vec![Verdict::Refused]
        );
    }
    // c's retraction of the shared message: c was a party, but is out.
    let r = c.retract(circle, stamp(), &[a.id, b.id], shared.id());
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

/// Answers move only the answering device's own delivery, and only
/// forward: a member cannot mark a's delivery to somebody else as
/// delivered, cannot move a delivered one back to `refused`, and cannot
/// mark a text as `fetched`.
#[test]
fn holds_p6_acks_only_move_the_answering_devices_own_delivery_forward() {
    let (a, b, c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id, c.id]), "to b and c");
    // c answers for b's delivery: only c's moves.
    a.store
        .apply_acks(&c.id, &[(msg.id(), MsgAckState::Received)])
        .unwrap();
    assert_eq!(a.delivery(&msg, &b.id), DeliveryState::Waiting);
    assert_eq!(a.delivery(&msg, &c.id), DeliveryState::Delivered);
    // Not backwards, not to `fetched` for a text.
    a.store
        .apply_acks(
            &c.id,
            &[
                (msg.id(), MsgAckState::Refused),
                (msg.id(), MsgAckState::FileDone),
            ],
        )
        .unwrap();
    assert_eq!(a.delivery(&msg, &c.id), DeliveryState::Delivered);
    // An answer about another author's message (same stamp) is ignored.
    let fake = ItemId::new(b.id, msg.stamp);
    assert!(a
        .store
        .apply_acks(&c.id, &[(fake, MsgAckState::Received)])
        .unwrap()
        .is_empty());
    // A stranger (not a recipient) answering changes nothing.
    let stranger = random_device();
    assert!(a
        .store
        .apply_acks(&stranger, &[(msg.id(), MsgAckState::Refused)])
        .unwrap()
        .is_empty());
    assert_eq!(a.delivery(&msg, &b.id), DeliveryState::Waiting);
}

/// FINDING (low): a refusal is final even when its reason passes.
///
/// Scenario (the one of 28e5f9a, seen from the other side): d is a member
/// whose standing is undecided at a for a while (a holds less of a log
/// than a removal's cut-off needs). A message of d reaches a on a direct
/// connection in that window (a session is closed only 300 ms after the
/// member list changes, `net::reconcile_peers`, and `receive_msgs` reads
/// the member list at that moment): a answers `refused` (rule 4), d records
/// `refused` for good and never sends it again, although a counts d as a
/// member again moments later.
///
/// Fixed (18.1 L1): an author that is only undecided gets `Later`: nothing
/// is stored and nothing is answered, so d keeps the delivery `waiting`
/// and sends it again once d counts again.
#[test]
fn fixed_refusal_for_a_passing_reason_is_not_final() {
    let (a, b, c) = trio();
    let d = dev("d");
    d.join(&b);
    d.note("d");
    sync_all(&[&a, &b, &c, &d]);
    assert!(a.active().contains(&d.id));
    b.note("b1");
    b.note("b2");
    c.pull(&b);
    let removal = c.remove(&b.id).remove(0);
    a.store
        .ingest(std::slice::from_ref(&removal), now())
        .unwrap();
    assert!(!a.active().contains(&d.id), "d is undecided at a");
    assert!(a.store.not_out_for_good().unwrap().contains(&d.id));
    // d (which counts itself a member) sends to a over the session.
    let from_d = d.say(SendTo::Devices(vec![a.id]), "from d");
    let verdicts = a.hear(std::slice::from_ref(&from_d), Some(d.id));
    assert_eq!(verdicts, vec![Verdict::Later]);
    assert!(!a.holds(&from_d.id()), "nothing stored");
    // No answer goes back (`take_msgs` drops `Later`): d keeps waiting.
    assert_eq!(d.delivery(&from_d, &a.id), DeliveryState::Waiting);
    // Moments later d counts again at a.
    a.pull(&c);
    assert!(a.active().contains(&d.id));
    // d sends it again and a takes it.
    let again = d.store.outgoing_to(&a.id).unwrap();
    assert!(again.iter().any(|m| m.id() == from_d.id()));
    assert_eq!(a.hear(&again, Some(d.id)), vec![Verdict::Received]);
    assert!(a.holds(&from_d.id()));
}

/// FINDING (low): a device that is first undecided and then out for good
/// keeps its deliveries `waiting`.
///
/// `cancel_undelivered` runs only when the set of active members changes
/// (`store.rs` `finish_outcome`). When d goes "member -> undecided" the set
/// changes and d's deliveries are (rightly, 28e5f9a) kept. When d then goes
/// "undecided -> removed" the active set does not change (d was not in
/// it), so nothing cancels them: they stay `waiting` ("waiting for the
/// other device") for 30 days, then show `expired` ("not delivered")
/// instead of `cancelled`, and the file of such a message is protected
/// from cleanup for 30 days. Nothing reaches d (it is not active, so no
/// session and no mailbox).
///
/// Fixed (18.1 L2): deliveries to a device that is out for good are
/// cancelled after every change of the evaluation, not only when the
/// active set changes.
#[test]
fn fixed_undecided_then_removed_device_loses_waiting_deliveries() {
    let (a, b, c) = trio();
    let d = dev("d");
    d.join(&b);
    d.note("d");
    sync_all(&[&a, &b, &c, &d]);
    let msg = a.say(SendTo::All, "for everybody");
    assert!(msg.recipients.contains(&d.id));
    b.note("b1");
    b.note("b2");
    c.pull(&b);
    let removal = c.remove(&b.id).remove(0);
    a.store
        .ingest(std::slice::from_ref(&removal), now())
        .unwrap();
    assert!(!a.active().contains(&d.id));
    assert!(
        a.store.not_out_for_good().unwrap().contains(&d.id),
        "undecided"
    );
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Waiting, "28e5f9a");
    // c (which counts d) removes d; a takes in that removal.
    let active_before = a.active();
    let removal_of_d = c.remove(&d.id);
    a.store.ingest(&removal_of_d, now()).unwrap();
    a.pull(&c);
    assert_eq!(a.active(), active_before, "the active set did not change");
    assert!(
        !a.store.not_out_for_good().unwrap().contains(&d.id),
        "d is out for good now"
    );
    // Cancelled at once.
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Cancelled);
    // And it stays cancelled (not "not delivered" after 30 days).
    a.store
        .expire_deliveries(now() + 31 * DAY_MS, Duration::from_secs(30 * 24 * 3600))
        .unwrap();
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Cancelled);
}

/// The undecided state of 28e5f9a does not let anything flow to or from
/// the device meanwhile (sending side), and messages written meanwhile
/// do not name it.
#[test]
fn holds_p2_nothing_flows_to_an_undecided_device() {
    let (a, b, c) = trio();
    let d = dev("d");
    d.join(&b);
    d.note("d");
    sync_all(&[&a, &b, &c, &d]);
    let before = a.say(SendTo::All, "before");
    b.note("b1");
    c.pull(&b);
    let removal = c.remove(&b.id).remove(0);
    a.store
        .ingest(std::slice::from_ref(&removal), now())
        .unwrap();
    assert!(!a.active().contains(&d.id));
    assert_eq!(a.delivery(&before, &d.id), DeliveryState::Waiting);
    // The mailbox flush only takes members (server_link::prune filters
    // with the active set); the session needs `authorize` (active only).
    // What the store would hand out is still listed, so the guard is the
    // caller's: check the listing is the only thing that still names d.
    assert!(a
        .store
        .mailable()
        .unwrap()
        .iter()
        .any(|(dv, _)| *dv == d.id));
    let during = a.say(SendTo::All, "during");
    assert!(!during.recipients.contains(&d.id));
    assert!(matches!(
        a.store.send_msgs(
            &a.sk,
            &SendTo::Devices(vec![d.id]),
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::NotMember)
    ));
}

// ===================================================================
// 3. Deleting and withdrawing (properties 5 and 6)
// ===================================================================

/// Retractions by a device that is not a party never act, whatever the
/// order (saved first, or after the target), and do not block a valid
/// retraction by a party.
#[test]
fn holds_p6_non_party_retractions_never_act_in_any_order() {
    let (a, b, c) = trio();
    let circle = b.circle();
    // a writes to b only; c is not a party.
    let t1 = a.say(SendTo::Devices(vec![b.id]), "t1");
    // c's retraction arrives first, then the message.
    let r1 = c.retract(circle, stamp(), &[b.id], t1.id());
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
    let r2 = c.retract(circle, stamp(), &[b.id], t1.id());
    b.hear(std::slice::from_ref(&r2), Some(c.id));
    assert!(b.holds(&t1.id()));
    assert_eq!(
        b.store.saved_retracts().unwrap(),
        0,
        "not saved when the target is held"
    );
    // b's own message to a: c tries to withdraw it from b.
    let mine = b.say(SendTo::Devices(vec![a.id]), "b to a");
    let r3 = c.retract(circle, stamp(), &[b.id], mine.id());
    b.hear(std::slice::from_ref(&r3), Some(c.id));
    assert!(b.holds(&mine.id()));
    assert_eq!(b.delivery(&mine, &a.id), DeliveryState::Waiting);
    // A non-party retraction saved first, then a party's: the party's wins
    // when the message arrives.
    let t2 = a.say(SendTo::Devices(vec![b.id]), "t2");
    let r4 = c.retract(circle, stamp(), &[b.id], t2.id());
    let r5 = a.retract(circle, stamp(), &[b.id], t2.id());
    b.hear(&[r4, r5], None);
    b.hear(std::slice::from_ref(&t2), Some(a.id));
    assert!(!b.holds(&t2.id()));
    assert!(b.store.is_gone(&t2.id()).unwrap());
    // A retraction of a retraction does nothing (the retraction is not
    // even stored by its recipients).
    let r6 = a.retract(circle, stamp(), &[b.id], t1.id());
    let r7 = a.retract(circle, stamp(), &[b.id], r6.id());
    b.hear(std::slice::from_ref(&r7), Some(a.id));
    b.hear(std::slice::from_ref(&r6), Some(a.id));
    assert!(!b.holds(&t1.id()), "r6 still works");
}

/// Deleted or withdrawn messages do not come back: not by a resend, not
/// by a mailbox replay, not by a third member re-depositing them, not
/// after the device changed circles.
#[test]
fn holds_p5_nothing_deleted_comes_back() {
    let (a, b, c) = trio();
    let circle = b.circle();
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
    // After b leaves the circle the record stays; the old message is
    // refused anyway (other circle now).
    b.store.begin_leave(&b.sk).unwrap();
    b.store.reset_to_solo().unwrap();
    assert_ne!(b.circle(), circle);
    assert!(b.store.is_gone(&t.id()).unwrap());
    assert_eq!(
        b.hear(std::slice::from_ref(&t), None),
        vec![Verdict::Refused]
    );
}

/// LIMIT (hint): a saved retraction lives 60 days (design 8.2). A message
/// that a party withdrew before it reached this device, and that arrives
/// more than 60 days later (a mailbox that held it back: the server is
/// not trusted; or an author that was offline that long and never got the
/// retraction), is shown. Property 5 holds only within that window.
///
/// Expected (if this matters): when a retraction is dropped for age, keep
/// its target id in `gone` instead (40 bytes, the same as any deletion),
/// so the message is never taken in later; the 60-day limit then only
/// bounds the per-sender list, not the protection.
#[test]
fn limit_p5_a_withdrawal_that_came_first_expires_after_60_days() {
    let (a, b, c) = trio();
    let circle = b.circle();
    let t = a.say(
        SendTo::Devices(vec![b.id, c.id]),
        "withdrawn before b saw it",
    );
    let t0 = now();
    let r = c.retract(circle, stamp(), &[a.id, b.id], t.id());
    b.hear_at(std::slice::from_ref(&r), None, t0);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    // (Within 60 days the late message would be dropped: see
    // `holds_p6_non_party_retractions_never_act_in_any_order`, last part.)
    // 61 days later (the node prunes periodically, `node.rs` 675-693).
    b.store.prune_retracts(t0 + 61 * DAY_MS).unwrap();
    assert_eq!(b.store.saved_retracts().unwrap(), 0);
    assert_eq!(
        b.hear_at(std::slice::from_ref(&t), None, t0 + 61 * DAY_MS),
        vec![Verdict::Received]
    );
    assert!(b.holds(&t.id()), "the withdrawn message appears");
}

/// FINDING (hint): stamps are predictable (wall clock milliseconds << 16,
/// counter usually 0), and a saved retraction is accepted for any id that
/// has not arrived yet. A party to future messages (here c, which gets
/// a's "all devices" messages) can place retractions for a's next stamps
/// at b ahead of time: a's next message to everybody is then dropped at b
/// without b ever showing it, and a sees `delivered` for b (b answers
/// `received`, rule 7).
///
/// Bounded: 4096 saved retractions per sender cover about 4 seconds of
/// a's clock, and c could withdraw the message right after it arrives
/// anyway (design 14.2: a compromised member can withdraw what it is a
/// party to). What is new is that b's user never sees the message at all
/// and a's user sees "delivered".
///
/// Fixed (18.1 L4): a retraction that came first is kept only if its target
/// is not later than the retraction's own stamp (plus 1 s); these are
/// dropped, so a's message is shown on b. (But see
/// `defect_l4_a_retraction_stamped_in_the_future_still_drops_predicted_messages`:
/// the retraction's own stamp is chosen by the attacker.)
#[test]
fn fixed_predicted_stamps_no_longer_let_a_party_drop_future_messages() {
    let (a, b, c) = trio();
    let circle = b.circle();
    // c covers two seconds of a's clock, starting a little ahead (so the
    // spraying is surely over by then), counter 0, in one `Msgs`-sized
    // batch per 1024.
    const WINDOW: u64 = 2048;
    let start = hlc::wall_ms() + 8_000;
    let targets: Vec<Msg> = (0..WINDOW)
        .map(|i| {
            c.retract(
                circle,
                stamp(),
                &[b.id],
                ItemId::new(a.id, hlc::compose(start + i, 0)),
            )
        })
        .collect();
    for chunk in targets.chunks(1024) {
        let v = b.hear(chunk, Some(c.id));
        assert!(v.iter().all(|v| *v == Verdict::Received));
    }
    // Answered `received`, but none of them is kept.
    assert_eq!(b.store.saved_retracts().unwrap(), 0);
    assert!(
        hlc::wall_ms() < start,
        "spraying took too long for this test"
    );
    while hlc::wall_ms() < start + 200 {
        std::thread::sleep(Duration::from_millis(20));
    }
    // a writes to everybody (its clock is older than the window).
    let msg = a.say(SendTo::All, "important");
    assert!(
        hlc::physical_ms(msg.stamp) < start + WINDOW && msg.stamp & 0xffff == 0,
        "the stamp was predicted: {}",
        msg.stamp
    );
    // c and b both get it and show it.
    assert_eq!(
        c.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(b.holds(&msg.id()), "shown on b");
    assert!(!b.store.is_gone(&msg.id()).unwrap());
}

/// NEW FINDING (re-check of L4, low): the L4 check compares the target with
/// the retraction's *own* stamp, which the retracting device chooses. The
/// same attack as above, with each retraction stamped like its target (a
/// few seconds in the future; future stamps are accepted, see H4 / 14.2),
/// passes the check: a's next message is dropped at b and a would see
/// `delivered`.
///
/// Expected: compare the target with this device's own clock at arrival
/// (`target.stamp <= compose(now_ms + margin, 0)`; an honest party can only
/// withdraw what exists already), not (only) with the retraction's stamp.
#[test]
fn defect_l4_a_retraction_stamped_in_the_future_still_drops_predicted_messages() {
    let (a, b, c) = trio();
    let circle = b.circle();
    const WINDOW: u64 = 2048;
    let start = hlc::wall_ms() + 8_000;
    let targets: Vec<Msg> = (0..WINDOW)
        .map(|i| {
            let target = hlc::compose(start + i, 0);
            // The retraction carries its target's stamp.
            c.retract(circle, target, &[b.id], ItemId::new(a.id, target))
        })
        .collect();
    for chunk in targets.chunks(1024) {
        let v = b.hear(chunk, Some(c.id));
        assert!(v.iter().all(|v| *v == Verdict::Received));
    }
    // DEFECT: all kept.
    assert_eq!(b.store.saved_retracts().unwrap(), WINDOW);
    assert!(
        hlc::wall_ms() < start,
        "spraying took too long for this test"
    );
    while hlc::wall_ms() < start + 200 {
        std::thread::sleep(Duration::from_millis(20));
    }
    let msg = a.say(SendTo::All, "important");
    assert!(
        hlc::physical_ms(msg.stamp) < start + WINDOW && msg.stamp & 0xffff == 0,
        "the stamp was predicted: {}",
        msg.stamp
    );
    assert_eq!(
        c.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(!b.holds(&msg.id()), "DEFECT: never shown on b");
    assert!(b.store.is_gone(&msg.id()).unwrap());
    a.store
        .apply_acks(&b.id, &[(msg.id(), MsgAckState::Received)])
        .unwrap();
    assert_eq!(a.delivery(&msg, &b.id), DeliveryState::Delivered);
}

/// FINDING (hint): a retraction that was saved while its sender was a
/// member still acts after this device has learned that the sender is
/// removed (`withdrawn_early` checks that the sender is a party to the
/// message, not that it is still a member). Property 7 says a removed
/// key's retractions have no effect on a device that knows of the removal.
///
/// Reach: only messages that name the removed device, i.e. written by an
/// author that did not know of the removal yet (an author that knows
/// leaves it off the list, and then the retraction is not a party's: the
/// second half of this test). Combined with the predictable stamps (see
/// `defect_predicted_stamps_...`) a device about to be removed can leave
/// such retractions behind for up to 60 days.
///
/// Fixed (18.1 H1): `withdrawn_early` counts only senders that are members
/// now, and the saved retractions of a device that is out for good are
/// dropped. (The second retraction, for a's *next* message, is now dropped
/// on arrival already: L4.)
#[test]
fn fixed_p7_saved_retraction_of_a_removed_party_no_longer_acts() {
    let (a, b, c) = trio();
    let circle = b.circle();
    // a writes to everybody (c included: a does not know anything yet).
    let old = a.say(SendTo::All, "written before anybody knew");
    // c withdraws it at b before it got there, and is then removed.
    let r = c.retract(circle, stamp(), &[a.id, b.id], old.id());
    b.hear(std::slice::from_ref(&r), None);
    // c also places a retraction for a's next message, whatever it is.
    let next_stamp = hlc::compose(hlc::wall_ms() + 2_000, 0);
    let r2 = c.retract(circle, stamp(), &[b.id], ItemId::new(a.id, next_stamp));
    b.hear(std::slice::from_ref(&r2), None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1, "r kept, r2 not (L4)");
    b.remove(&c.id);
    assert!(!b.active().contains(&c.id));
    assert_eq!(
        b.store.saved_retracts().unwrap(),
        0,
        "dropped with the removal"
    );
    // The old message arrives now: shown, the removed device's word has no
    // effect.
    assert_eq!(
        b.hear(std::slice::from_ref(&old), None),
        vec![Verdict::Received]
    );
    assert!(
        b.holds(&old.id()),
        "c's retraction does not act after c is out"
    );
    // a learns of the removal; what it writes now does not name c, so c's
    // saved retraction cannot act on it.
    a.pull(&b);
    assert!(!a.active().contains(&c.id));
    while hlc::wall_ms() < hlc::physical_ms(next_stamp) + 50 {
        std::thread::sleep(Duration::from_millis(20));
    }
    let new = a.say(SendTo::All, "written after a knew");
    assert!(!new.recipients.contains(&c.id));
    b.hear(std::slice::from_ref(&new), Some(a.id));
    assert!(b.holds(&new.id()));
}

/// Leaving and joining: nothing is taken in, nothing can be sent, and
/// everything that did not get through is cancelled. Leaving refuses for
/// good; joining is a passing reason (18.1 L1): `Later`, nothing stored,
/// nothing answered.
#[test]
fn holds_p1_nothing_is_taken_in_while_leaving_or_joining() {
    let (a, b, _c) = trio();
    let pending = b.say(SendTo::All, "from b, not delivered");
    let to_b = a.say(SendTo::Devices(vec![b.id]), "to b");
    b.store.begin_leave(&b.sk).unwrap();
    for d in b.store.deliveries(pending.stamp).unwrap() {
        assert_eq!(d.state, DeliveryState::Cancelled);
    }
    for via in [None, Some(a.id)] {
        assert_eq!(
            b.hear(std::slice::from_ref(&to_b), via),
            vec![Verdict::Refused]
        );
    }
    assert!(matches!(
        b.store.send_msgs(
            &b.sk,
            &SendTo::All,
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::InvalidState(_))
    ));
    // A device in the middle of joining.
    let host = dev("host");
    let joiner = dev("joiner");
    let add = host.add(&joiner);
    joiner
        .store
        .begin_join(&host.store.snapshot().unwrap(), &add, host.id, now())
        .unwrap();
    assert!(joiner.store.joining().unwrap().is_some());
    let m = host.forge(
        host.circle(),
        stamp(),
        &[joiner.id],
        MsgBody::Text { text: "hi".into() },
    );
    for via in [None, Some(host.id)] {
        assert_eq!(
            joiner.hear(std::slice::from_ref(&m), via),
            vec![Verdict::Later]
        );
    }
    assert!(!joiner.holds(&m.id()));
    assert_eq!(joiner.store.msg_count().unwrap(), 0);
}

// ===================================================================
// 4. The guarantee `learned` used to give (question 5)
// ===================================================================

/// FINDING (hint): what a device writes after it learned that x is
/// removed is taken in at once by a device y that has not learned it yet
/// (messages carry no `learned` and are not held back). The automatic
/// paths are covered (a never names x; files are served only to the
/// devices on the list; nothing is passed on), but y's user can pass the
/// content on to x by hand (copy, forward, "send to all"), which the old
/// ledger prevented: y could not see a's later content before it learned
/// of the removal. Over a direct connection y always gets the ledger first
/// (backlog before messages), so this needs the mailbox, and a removal that
/// a did not sign itself (a mails only its own ledger operations).
#[test]
fn limit_q5_post_removal_content_is_visible_to_a_device_that_has_not_learned() {
    let a = dev("a");
    let y = dev("y");
    let x = dev("x");
    let r = dev("r");
    y.join(&a);
    x.join(&a);
    r.join(&a);
    sync_all(&[&a, &y, &x, &r]);
    // r removes x; a learns it from r; y does not.
    r.remove(&x.id);
    a.pull(&r);
    assert!(!a.active().contains(&x.id));
    assert!(y.active().contains(&x.id));
    // a's message to everybody leaves x out (property 2 holds).
    let secret = a.say(SendTo::All, "written after a learned x is out");
    assert!(!secret.recipients.contains(&x.id));
    // y takes it in from the mailbox right away.
    assert_eq!(
        y.hear(std::slice::from_ref(&secret), None),
        vec![Verdict::Received]
    );
    // y's "all devices" still means x: a forward by y's user reaches x.
    let forward = y.say(SendTo::All, "written after a learned x is out");
    assert!(forward.recipients.contains(&x.id));
}

// ===================================================================
// 5. Resource limits (question 7)
// ===================================================================

/// FINDING (medium): messages with a body this version does not
/// understand, or that breaks a field limit, are stored for ever,
/// invisibly, and cannot be deleted.
///
/// A text body over 1 MiB (or an empty one, a file without a hash, a file
/// name over 1 KiB, ...) decodes to `MsgBody::Unknown` (`msg.rs`
/// `from_proto`), but the message itself is valid: a text-kind payload may
/// be up to 1.25 MiB (`Msg::verify`). `receive_one` stores it (`kind = 0`).
/// The timeline does not show kind 0, `delete` / `delete_everywhere` say
/// `NotFound` for it (`visible`), removing the sender does not drop it,
/// and changing circles keeps every message. No count or byte limit per
/// sender exists. One misbehaving member (or a thief of its key, before
/// the removal) fills the disk of every device it can reach with data the
/// user can neither see nor delete; the only way out is deleting the data
/// directory.
///
/// Fixed (18.1 M1): a body over a limit makes the message malformed (it does
/// not verify: refused at rule 1); a body of a kind this version does not
/// know is acknowledged and not stored.
#[test]
fn fixed_unknown_bodies_no_longer_fill_the_disk() {
    let (a, b, c) = trio();
    let circle = b.circle();
    // 1 MiB + 200 KiB of text: over the text limit, under the payload limit.
    let filler = "x".repeat(1024 * 1024 + 200 * 1024);
    let mut ids = Vec::new();
    let mut bytes = 0usize;
    for _ in 0..16 {
        let signed = sign_raw(
            &c.sk,
            circle,
            stamp(),
            &[b.id],
            false,
            Some(Body::Text(proto::TextBody {
                text: filler.clone(),
            })),
        );
        // Over the text limit: malformed, never reaches the store.
        assert!(matches!(Msg::verify(&signed), Err(Error::Protocol(_))));
        // A body of a kind this version does not know (here: none) of the
        // same size budget: acknowledged, not stored.
        let unknown = sign_raw(&c.sk, circle, stamp(), &[b.id], false, None);
        let msg = Msg::verify(&unknown).expect("a valid message");
        assert_eq!(msg.body, MsgBody::Unknown);
        bytes += signed.payload.len();
        ids.push(msg.id());
        assert_eq!(b.hear(&[msg], Some(c.id)), vec![Verdict::Received]);
    }
    assert!(bytes > 19 * 1024 * 1024);
    assert_eq!(b.store.msg_count().unwrap(), 0, "nothing stored");
    assert!(b
        .store
        .timeline(&Scope::Everything, None, 500)
        .unwrap()
        .is_empty());
    for id in &ids {
        assert!(!b.holds(id));
    }
    let _ = a;
}

/// FINDING (low): recipient lists may name devices this device does not
/// know (design 5, last paragraph), and every such device becomes a
/// conversation. One member can put up to 63 made-up devices into each
/// message; `conversations()` then lists all of them (as members that are
/// not in the circle, named by their short id) and runs one timeline query
/// per entry. No limit on how many.
///
/// Fixed (18.1 L3): `conversations()` lists only members and devices known
/// in `names`; made-up recipients get no conversation.
#[test]
fn fixed_made_up_recipients_no_longer_flood_the_conversation_list() {
    let (_a, b, c) = trio();
    let circle = b.circle();
    for _ in 0..10 {
        let mut to: Vec<DeviceId> = (0..63).map(|_| random_device()).collect();
        to.push(b.id);
        let msg = c.forge(
            circle,
            stamp(),
            &to,
            MsgBody::Text {
                text: "spam".into(),
            },
        );
        assert_eq!(b.hear(&[msg], Some(c.id)), vec![Verdict::Received]);
    }
    let list = b.store.conversations().unwrap();
    // "all devices", a, c: no device that never existed.
    assert!(list.len() <= 3, "{} conversations", list.len());
    assert_eq!(list.iter().filter(|c| !c.is_member).count(), 0);
}

/// Saved retractions: at most 4096 per sender, oldest first; another
/// sender's flood does not push out an honest party's retraction.
#[test]
fn holds_saved_retractions_are_bounded_per_sender_and_isolated() {
    let (a, b, c) = trio();
    let circle = b.circle();
    let t = a.say(SendTo::Devices(vec![b.id]), "t");
    let honest = a.retract(circle, stamp(), &[b.id], t.id());
    b.hear(std::slice::from_ref(&honest), None);
    // c floods with 5000 retractions of made-up targets.
    let flood: Vec<Msg> = (0..5000u64)
        .map(|i| c.retract(circle, stamp(), &[b.id], ItemId::new(a.id, 1 + i)))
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
// 6. Clock and replay (question 8)
// ===================================================================

/// FINDING (hint, known boundary 14.2): a member can give a message a
/// stamp decades in the future. It is accepted (only `stamp <= i64::MAX`
/// is checked), never moves anybody's clock (`hlc::MAX_DRIFT_MS`), and
/// sorts above everything written later, for good: it stays the newest
/// entry of the timeline and of the conversation list.
///
/// Expected (if this matters): refuse or clamp stamps further ahead than
/// `MAX_DRIFT_MS` of the receiver's clock at arrival.
#[test]
fn limit_far_future_stamp_stays_on_top_for_ever() {
    let (a, b, c) = trio();
    let circle = b.circle();
    let years = 50 * 365 * DAY_MS;
    let future = hlc::compose(now() + years, 0);
    let msg = c.forge(
        circle,
        future,
        &[b.id],
        MsgBody::Text {
            text: "pinned".into(),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(c.id)),
        vec![Verdict::Received]
    );
    let later = a.say(SendTo::Devices(vec![b.id]), "written later");
    b.hear(std::slice::from_ref(&later), Some(a.id));
    let top = b.store.timeline(&Scope::Everything, None, 1).unwrap();
    assert_eq!(top[0].id, msg.id(), "the future message is on top");
    // b's clock was not dragged along.
    let own = b.say(SendTo::Devices(vec![a.id]), "b writes");
    assert!(own.stamp < future);
}

// ===================================================================
// 7. Over the wire: envelopes, file access, streams
// ===================================================================

/// An envelope that mixes a valid message with forged ones (bad
/// signature, non-member, other circle, not for this device, signature of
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
    let circle = b.circle().unwrap().id;
    let text = |t: &str| MsgBody::Text { text: t.into() };
    let good = Msg::create(&a_key, circle, stamp(), vec![b.id()], false, text("good")).unwrap();
    let mut bad_sig =
        Msg::create(&a_key, circle, stamp(), vec![b.id()], false, text("bad")).unwrap();
    bad_sig.signature[3] ^= 1;
    let mut other_key = Msg::create(
        &a_key,
        circle,
        stamp(),
        vec![b.id()],
        false,
        text("other key"),
    )
    .unwrap();
    other_key.signature = stranger
        .sign(&[MSG_DOMAIN, other_key.payload.as_slice()].concat())
        .to_bytes()
        .to_vec();
    let non_member = Msg::create(
        &stranger,
        circle,
        stamp(),
        vec![b.id()],
        false,
        text("stranger"),
    )
    .unwrap();
    let other_circle = Msg::create(
        &a_key,
        CircleId::random(),
        stamp(),
        vec![b.id()],
        false,
        text("elsewhere"),
    )
    .unwrap();
    let not_for_b = Msg::create(
        &a_key,
        circle,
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
        other_circle.clone(),
        not_for_b.clone(),
        good.clone(),
    ];
    let sealed = envelope::seal(&[], &all, &b.id(), envelope::MAX_ENVELOPE_BYTES).unwrap();
    assert!(b.ingest_envelope(&sealed).unwrap(), "something new");
    assert!(b.holds(good.id()));
    for m in &all[..5] {
        assert!(b.debug_message(m.id()).is_none(), "{:?}", m.body);
    }
    // Replayed: nothing new, no duplicate. (The call reports `NotMember`
    // because nothing was accepted and something was refused: only a log
    // line, the envelope is skipped either way.)
    let _ = b.ingest_envelope(&sealed);
    assert_eq!(b.texts(), vec!["good"]);
    assert_eq!(b.debug_msg_count(), 1);
    // Only invalid items: an error, nothing stored.
    let junk = envelope::seal(&[], &all[..5], &b.id(), envelope::MAX_ENVELOPE_BYTES).unwrap();
    assert!(b.ingest_envelope(&junk).is_err());
    // An envelope sealed for somebody else cannot be opened.
    let for_a = envelope::seal(
        &[],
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

/// File access (design 9): a member that is not on the list, asking the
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
    let a = Peer::start("alpha", Opts::relay(&relay).send_limit(&limit)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    no_auto_download(&c).await;
    let src = a.outside().join("big.bin");
    make_file(&src, 4 * MB, 11);
    let file = a.send_files(vec![src], SendTo::All).await.unwrap()[0];
    // b downloads until the provider stops at 1 MB.
    let ok = wait_until(LONG, || a.debug_bytes_served() >= MB as u64).await;
    assert!(ok, "the provider reached its limit");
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

/// FINDING (hint): a stream that passed the provider's checks is not
/// checked again. When the author deletes the message on its own device
/// while a recipient is downloading it, the running stream goes on to the
/// end from the source file (which, on a desktop, is the user's own file
/// and stays). New requests are refused (previous test). The recipient is
/// a legitimate one, so nothing leaks to anybody who was not meant to have
/// it; but "this device no longer provides the file" (design 8.1) is not
/// immediate.
///
/// Fixed (18.1 H5): `delete` / `delete_everywhere` and the retraction path
/// stop running uploads of the message (`forget_files` -> `stop_uploads`).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fixed_a_running_upload_stops_on_the_authors_delete() {
    let relay = relay().await;
    let limit = Arc::new(AtomicU64::new(MB as u64));
    let a = Peer::start("alpha", Opts::relay(&relay).send_limit(&limit)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    let src = a.outside().join("big.bin");
    make_file(&src, 3 * MB, 12);
    let file = a
        .send_files(vec![src.clone()], SendTo::Devices(vec![b.id()]))
        .await
        .unwrap()[0];
    let ok = wait_until(LONG, || a.debug_bytes_served() >= MB as u64).await;
    assert!(ok, "b is downloading, the provider waits at 1 MB");
    let served = a.debug_bytes_served();
    a.delete(file).unwrap();
    assert!(!a.holds(file));
    assert!(src.is_file(), "the user's own file stays");
    limit.store(u64::MAX, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_ne!(b.file_state(file), Some(FileState::Done));
    assert!(
        a.debug_bytes_served() <= served + 256 * KB as u64,
        "the upload stopped: {} more bytes",
        a.debug_bytes_served() - served
    );
    assert_eq!(
        b.debug_request_file(a.id(), file).await.unwrap(),
        "NotFound"
    );
}
