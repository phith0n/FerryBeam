//! Independent review of the membership model (rule set Ω) after the
//! fourth round of fixes and after messages moved out of the ledger
//! (commits 9e8db8b, 28e5f9a).
//!
//! Two kinds of tests live here:
//!
//! * `defect_*`: they **pass on the current code because the defect
//!   happens** (known items that are not being fixed).
//! * `fixed_*`: they were `defect_*` until the fixes of
//!   `docs/p2p-design.md` section 18; the attack steps are unchanged, the
//!   assertions now check that the defect no longer happens.
//! * `attempt_*` / `regression_*`: attacks that did not break anything (or
//!   checks of a fix of the fourth round). They pass because the code holds,
//!   and stay as regression tests.
//!
//! Most tests drive `Store` directly (deterministic, no network), the way
//! `src/store_tests.rs` does; the ones named `node_*` use real nodes, an
//! in-process relay and, where needed, a hand-written protocol peer.

mod common;

use std::{collections::BTreeSet, time::Duration};

use common::*;
use ferrybeam_core::{
    hlc, keystore,
    membership::{Tag, ZERO},
    msg::MsgBody,
    op::{Op, OpBody, MAX_OP_BYTES},
    proto,
    store::{Outcome, Store},
    types::{DeliveryState, SendTo},
    CircleId, DeviceId, PlainKeyProtector, Platform, ALPN_SYNC,
};
use iroh::SecretKey;
use prost::Message;

// ---------------------------------------------------------------- store-level helpers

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

fn now() -> u64 {
    hlc::wall_ms()
}

fn note_body(s: &str) -> OpBody {
    OpBody::DeviceInfo {
        name: s.into(),
        platform: Platform::Cli,
        relay_url: None,
    }
}

impl Dev {
    fn note(&self, s: &str) -> Op {
        self.store.append_local(&self.sk, note_body(s)).unwrap().0
    }

    fn add(&self, other: &Dev) -> Op {
        self.store
            .append_member_add(&self.sk, other.id, "joiner", Platform::Android)
            .unwrap()
            .0
    }

    fn remove(&self, other: &DeviceId) -> Vec<Op> {
        self.store.append_member_remove(&self.sk, *other).unwrap().0
    }

    fn join(&self, host: &Dev) -> Op {
        let add = host.add(self);
        self.store
            .begin_join(&host.store.snapshot().unwrap(), &add, host.id, now())
            .unwrap();
        self.pull(host);
        assert_eq!(self.store.joining().unwrap(), None);
        add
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

    fn tail(&self) -> Vec<Vec<Op>> {
        self.store.membership_tail().unwrap()
    }

    fn pull(&self, from: &Dev) {
        let tail = from.tail();
        self.groups(&tail);
        self.ingest(&from.all_ops());
        self.groups(&tail);
    }

    fn active(&self) -> BTreeSet<DeviceId> {
        self.store
            .active_members()
            .unwrap()
            .into_iter()
            .map(|m| m.device)
            .collect()
    }

    fn ingest(&self, ops: &[Op]) -> Outcome {
        self.store.ingest(ops, now()).unwrap()
    }

    fn groups(&self, groups: &[Vec<Op>]) -> Outcome {
        self.store.ingest_groups(groups, now()).unwrap()
    }

    fn tip(&self, of: &DeviceId) -> (u64, Tag) {
        let seq = self.store.max_seq(of).unwrap();
        let hash = self
            .store
            .op_at(of, seq)
            .unwrap()
            .map(|op| op.hash)
            .unwrap_or(ZERO);
        (seq, hash)
    }

    fn tags(&self, of: &DeviceId) -> Vec<Tag> {
        self.store.tags_of(of).unwrap()
    }

    fn circle(&self) -> CircleId {
        self.store.circle_id().unwrap()
    }

    fn forge(&self, seq: u64, prev: Tag, body: OpBody) -> Op {
        Op::create(&self.sk, seq, hlc::compose(1, 0), prev, body).unwrap()
    }

    fn forge_removal(
        &self,
        seq: u64,
        prev: Tag,
        auth: Tag,
        target: &DeviceId,
        tag: Tag,
        cut: (u64, Tag),
    ) -> Op {
        self.forge(
            seq,
            prev,
            OpBody::MemberRemove {
                circle: self.circle(),
                device: *target,
                auth,
                tags: vec![tag],
                cutoff_seq: cut.0,
                cutoff_hash: cut.1,
            },
        )
    }

    fn forge_add(&self, seq: u64, prev: Tag, auth: Tag, device: &DeviceId) -> Op {
        self.forge(
            seq,
            prev,
            OpBody::MemberAdd {
                circle: self.circle(),
                device: *device,
                name: "forged".into(),
                platform: Platform::Cli,
                auth,
            },
        )
    }

    /// The refusal `self` would send to `other` (with the admission
    /// `other` presents), as `other` takes it in.
    fn refusal_for(&self, other: &Dev) -> Vec<Vec<Op>> {
        let proof = other
            .store
            .membership_proof()
            .unwrap()
            .and_then(|p| Op::verify(&p).ok());
        self.store
            .rejection_proofs(&other.id, proof.as_ref())
            .unwrap()
    }

    fn say_all(&self, text: &str) -> ferrybeam_core::msg::Msg {
        self.store
            .send_msgs(
                &self.sk,
                &SendTo::All,
                vec![(MsgBody::Text { text: text.into() }, None)],
            )
            .unwrap()
            .remove(0)
    }

    fn delivery(&self, msg: &ferrybeam_core::msg::Msg, to: &DeviceId) -> DeliveryState {
        self.store
            .deliveries(msg.stamp)
            .unwrap()
            .into_iter()
            .find(|d| d.device == *to)
            .map(|d| d.state)
            .expect("a delivery")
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

/// An operation of `sk` at `seq` after `prev` with an unknown body field of
/// `size` bytes (what a newer version, or anybody, may write).
fn big_op(sk: &SecretKey, seq: u64, prev: Tag, size: usize) -> Op {
    Op::verify(&big_signed(sk, seq, prev, size)).unwrap()
}

/// The signed form of [`big_op`], not checked.
fn big_signed(sk: &SecretKey, seq: u64, prev: Tag, size: usize) -> proto::SignedOp {
    let mut payload = proto::OpPayload {
        author: sk.public().as_bytes().to_vec(),
        seq,
        timestamp: hlc::compose(1, 0),
        prev: prev.to_vec(),
        learned: Vec::new(),
        body: None,
    }
    .encode_to_vec();
    prost::encoding::encode_key(99, prost::encoding::WireType::LengthDelimited, &mut payload);
    prost::encoding::encode_varint(size as u64, &mut payload);
    payload.resize(payload.len() + size, b'x');
    let mut input = ferrybeam_core::op::OP_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    proto::SignedOp { payload, signature }
}

// ================================================================ A. fourth round, item 3

/// Item 3: a device whose admission sits at a forked position gets the
/// proof of the fork *first*, then the certificates (so a size limit that
/// keeps a prefix never drops the fork). Taking it in records the fork
/// and puts the device out.
#[test]
fn regression_item3_the_fork_comes_first_in_a_refusal() {
    let a = dev("a");
    let m = dev("m");
    let other = dev("other");
    m.join(&a);
    other.join(&a);
    sync_all(&[&a, &m, &other]);
    // (a also removes `other`: a certificate that is not about n and must
    // not push the fork out of first place.)
    let (ms, mh) = a.tip(&m.id);
    let n = dev("n");
    n.join(&m);
    // a holds another operation of m at the position of n's admission.
    a.ingest(&[m.forge(ms + 1, mh, note_body("to a"))]);
    a.remove(&other.id);
    a.remove(&m.id);
    let proofs = a.refusal_for(&n);
    assert!(proofs.len() >= 2, "{}", proofs.len());
    let first = &proofs[0];
    assert_eq!(first.len(), 2, "the fork proof is the first group");
    assert_eq!(first[0].author, m.id);
    assert_eq!(first[0].seq, first[1].seq);
    assert_ne!(first[0].hash, first[1].hash);
    // Then the certificate that concerns n's chain.
    assert!(proofs[1..].iter().any(|g| g
        .last()
        .and_then(|op| op.as_removal(&a.circle()))
        .is_some_and(|r| r.device == m.id)));
    // n takes it in: the fork is recorded (m's tag is void for n) and n
    // is out.
    let out = n.groups(&proofs);
    assert!(out.removed_self);
    assert!(out.forked.contains(&m.id) || n.store.leaving().unwrap());
}

// ================================================================ A. fourth round, item 4

/// Item 4 (B4), the order of announcements. Before the fix `noted` kept
/// **one** announcer per tag, so which member's announcement held a tag
/// back depended on which operation was applied first, and two devices
/// holding the same logs and certificates disagreed on whether the removed
/// device `z` is a member (against 13.6, fourth bullet).
///
/// Fixed (18.2 B4): every (tag, announcer) pair is kept and the tag is held
/// back while *any* announcer is a member, so v1 and v2 agree.
#[test]
fn fixed_noted_keeps_every_announcer_and_order_does_not_change_the_member_list() {
    let f = dev("f");
    let b = dev("b");
    let c = dev("c");
    let r = dev("r");
    let x = dev("x");
    let v1 = dev("v1");
    let v2 = dev("v2");
    for d in [&b, &c, &r, &x, &v1, &v2] {
        d.join(&f);
    }
    sync_all(&[&f, &b, &c, &r, &x, &v1, &v2]);

    // z joins through x; r removes it; b and c learn it from r and write
    // on (their next operations announce z's tag as removed).
    let z = dev("z");
    let add_z = z.join(&x);
    r.pull(&x);
    r.remove(&z.id);
    b.pull(&r);
    c.pull(&r);
    let nb = b.note("b, after z was removed");
    let nc = c.note("c, after z was removed");
    assert_eq!(nb.learned, vec![add_z.hash]);
    assert_eq!(nc.learned, vec![add_z.hash]);

    // v1 and v2 get the two operations (say, from the mailbox) in
    // different orders; neither holds z's admission yet.
    assert!(!v1.ingest(std::slice::from_ref(&nc)).is_noop());
    assert!(!v1.ingest(std::slice::from_ref(&nb)).is_noop());
    assert!(!v2.ingest(std::slice::from_ref(&nb)).is_noop());
    assert!(!v2.ingest(std::slice::from_ref(&nc)).is_noop());
    // x's log arrives (z's admission). Both hold z back: fine so far.
    v1.ingest(&x.all_ops());
    v2.ingest(&x.all_ops());
    assert!(!v1.active().contains(&z.id));
    assert!(!v2.active().contains(&z.id));

    // f removes c, and both get exactly that.
    f.remove(&c.id);
    let f_ops = f.all_ops();
    v1.ingest(&f_ops);
    v2.ingest(&f_ops);
    let f_tail = f.tail();
    v1.groups(&f_tail);
    v2.groups(&f_tail);

    // Same logs (every log held, compared position and hash; the version
    // vectors differ only in that it lists z on v1), same certificates ...
    for d in [&f, &b, &c, &r, &x, &z, &v1, &v2] {
        assert_eq!(v1.tip(&d.id), v2.tip(&d.id));
    }
    assert_eq!(v1.store.op_count().unwrap(), v2.store.op_count().unwrap());
    let hashes = |d: &Dev| -> BTreeSet<Tag> {
        d.tail()
            .iter()
            .filter_map(|g| g.last().map(|op| op.hash))
            .collect()
    };
    assert_eq!(hashes(&v1), hashes(&v2));
    assert!(!v1.active().contains(&c.id) && !v2.active().contains(&c.id));
    // ... same member list: b (still a member) announced the tag on both,
    // so z is held back on both, whatever came first.
    assert!(!v1.active().contains(&z.id), "v1 holds z back");
    assert!(!v2.active().contains(&z.id), "v2 holds z back");
    assert_eq!(v1.active(), v2.active());

    // Once the certificate arrives, both still agree.
    v1.pull(&r);
    v2.pull(&r);
    assert!(!v1.active().contains(&z.id));
    assert_eq!(v1.active(), v2.active());
}

/// Item 4, the other half: a tag on a log held here that a member
/// announced is never "noted": the operation waits for the certificate
/// (and is not applied in the meantime), however the announcer phrases it.
/// A non-member cannot use announcements to hold anybody back.
#[test]
fn attempt_item4_announcements_by_removed_devices_hold_nobody_back() {
    let f = dev("f");
    let m = dev("m");
    let x = dev("x");
    let v = dev("v");
    for d in [&m, &x, &v] {
        d.join(&f);
    }
    sync_all(&[&f, &m, &x, &v]);
    // m announces a tag that does not exist on v yet (in an operation
    // within the log v accepts), then is removed with a cut-off after it.
    let z = dev("z");
    let add_z = z.join(&x);
    let (ms, mh) = v.tip(&m.id);
    let said = Op::create_with(
        &m.sk,
        ms + 1,
        hlc::compose(1, 0),
        mh,
        vec![add_z.hash],
        Some(note_body("m says z is out")),
    )
    .unwrap();
    assert!(!v.ingest(std::slice::from_ref(&said)).is_noop());
    f.ingest(std::slice::from_ref(&said));
    f.remove(&m.id);
    v.pull(&f);
    assert!(!v.active().contains(&m.id));
    // x's log with z's admission: m is out, so its word holds nobody back.
    v.ingest(&x.all_ops());
    assert!(v.active().contains(&z.id));
    // And m signing more announcements after its cut-off is refused.
    let later = Op::create_with(
        &m.sk,
        ms + 2,
        hlc::compose(2, 0),
        said.hash,
        vec![v.tags(&x.id)[0]],
        Some(note_body("m says x is out")),
    )
    .unwrap();
    assert_eq!(v.ingest(std::slice::from_ref(&later)).refused, 1);
    assert!(v.active().contains(&x.id));
}

// ================================================================ A. fourth round, item 7 (walked)

/// Item 7, `walked`: an author that is out, with every position up to its
/// cut-off filled in the waiting area but the chain broken at the bottom.
/// The walk is only repeated when the waiting area of that author changed;
/// each *new* operation of it (anybody who can hand this device operations
/// of the removed author can sign them, e.g. the removed device itself
/// through a member that does not know yet) changes it and costs a walk of
/// up to `cut - held` steps. Bounded by 4096 waiting operations per author;
/// this test only measures it (attempt; see the report, "low").
#[test]
fn attempt_item7_new_junk_for_a_cut_log_costs_one_walk_each() {
    let a = dev("a");
    let m = dev("m");
    let d = dev("d");
    m.join(&a);
    d.join(&a);
    sync_all(&[&a, &m, &d]);
    const N: usize = 2000;
    let real: Vec<Op> = (0..N).map(|i| m.note(&format!("t{i}"))).collect();
    a.ingest(&real);
    let removal = a.remove(&m.id).remove(0);
    d.ingest(std::slice::from_ref(&removal));
    d.groups(&a.tail());
    // Everything but the first real operation.
    d.ingest(&real[1..]);
    let base = real[0].seq;
    let (_, prev0) = (base, real[0].prev);
    // Without anything at the first position: no walk at all.
    let junk = |i: u32| m.forge(base, prev0, note_body(&format!("junk {i}")));
    let started = std::time::Instant::now();
    // Every position filled now (junk at the bottom); each further junk
    // operation changes the waiting area of m: one walk each.
    const K: u32 = 100;
    for i in 0..K {
        d.ingest(std::slice::from_ref(&junk(i)));
    }
    let with_walks = started.elapsed();
    eprintln!("{K} junk operations against a {N}-long cut log: {with_walks:?}");
    // Still nothing of m beyond what d held, and the real chain still
    // commits once its first operation arrives.
    assert_eq!(d.store.max_seq(&m.id).unwrap(), base - 1);
    d.ingest(std::slice::from_ref(&real[0]));
    assert_eq!(d.store.max_seq(&m.id).unwrap(), real[N - 1].seq);
    assert!(
        with_walks < Duration::from_secs(60),
        "a walk per operation is bounded: {with_walks:?}"
    );
}

// ================================================================ A. item 5: leaving

/// Leaving ends only on a refusal that shows a removal this device holds
/// as its reason for being out. A "removal" signed by a key that is not
/// rooted in the circle does not count and does not end anything; a valid
/// removal of somebody else does not either.
#[test]
fn attempt_leaving_is_not_ended_by_an_unrelated_or_unrooted_removal() {
    let a = dev("a");
    let l = dev("l");
    let o = dev("o");
    l.join(&a);
    o.join(&a);
    sync_all(&[&a, &l, &o]);
    l.store.begin_leave(&l.sk).unwrap();
    assert!(l.store.leaving().unwrap());
    // A stranger "removes" l.
    let stranger = dev("stranger");
    let fake = Op::create(
        &stranger.sk,
        5,
        hlc::compose(1, 0),
        [3; 32],
        OpBody::MemberRemove {
            circle: l.circle(),
            device: l.id,
            auth: [4; 32],
            tags: vec![a.tags(&l.id)[0]],
            cutoff_seq: 1,
            cutoff_hash: [5; 32],
        },
    )
    .unwrap();
    l.groups(&[vec![fake.clone()]]);
    assert!(!l.store.farewell_delivered(&[fake.hash]).unwrap());
    // a removes o (valid) and shows that: not l's reason.
    let rm_o = a.remove(&o.id).remove(0);
    l.groups(&a.tail());
    assert!(!l.store.farewell_delivered(&[rm_o.hash]).unwrap());
    // Its own leave, shown back: yes.
    let own = l.store.own_leave_ops().unwrap();
    assert_eq!(own.len(), 1);
    assert!(l.store.farewell_delivered(&[own[0].hash]).unwrap());
}

/// C1 / B1. A device `m` that was removed (but `l` does not know it yet)
/// forges a removal of `l` (it is rooted, so the removal counts: 13.7.1)
/// and answers `l`'s connection with a refusal that carries it. In that
/// single refusal `l` learns it is out, enters leaving, and ends leaving
/// at once (`m` is "a member" to `l` and shows a removal `l` holds as its
/// reason). Before the fix the explanation was lost with the reset and
/// the honest members kept `l` on their list for good.
///
/// Fixed (18.2 B1 (a)): when the leave ends, the certificate is kept for
/// the old circle (`farewell_for`), mailed and shown with every
/// `CircleMismatch` refusal; an honest member that takes it in drops `l`.
/// Not done (B1 (b)): `m` itself can still confirm the end of the leave,
/// so `l` still goes off on its own at once (accepted residual risk).
#[test]
fn fixed_c1_a_removed_device_ejects_a_member_but_the_members_learn_it() {
    let a = dev("a");
    let l = dev("l");
    let m = dev("m");
    let h = dev("h");
    for d in [&l, &m, &h] {
        d.join(&a);
    }
    l.note("l's own");
    sync_all(&[&a, &l, &m, &h]);
    let old_circle = a.circle();
    // a removes m; h hears of it, l does not.
    a.remove(&m.id);
    h.pull(&a);
    assert!(!h.active().contains(&m.id));
    assert!(l.store.is_active_member(&m.id).unwrap());

    // m (rooted, removed) removes l at l's real tip, beyond its own
    // cut-off: the removal counts all the same (rule 2).
    let m_tag = l.tags(&m.id)[0];
    let l_tag = l.tags(&l.id)[0];
    let removal = m.forge_removal(1_000, [7; 32], m_tag, &l.id, l_tag, l.tip(&l.id));
    let refusal = vec![vec![removal.clone()]];
    let out = l.groups(&refusal);
    assert!(out.removed_self);
    // The node now calls `farewell`: the cut-off is on l's own log, so l
    // signs nothing.
    assert!(!l.store.farewell(&l.sk).unwrap());
    assert!(l.store.leaving().unwrap());
    // What `handle_reject` checks: the refusing device is a member in l's
    // view, and the refusal shows a removal l holds as its reason.
    assert!(l.store.is_active_member(&m.id).unwrap());
    let shown: Vec<Tag> = refusal
        .iter()
        .filter_map(|g| g.last().map(|op| op.hash))
        .collect();
    // Still so (B1 (b) not done): the removed device itself confirms the
    // end of the leave.
    assert!(l.store.farewell_delivered(&shown).unwrap());
    assert!(l.store.own_leave_ops().unwrap().is_empty());
    // `finish_leave`: the explanation is kept for the old circle and
    // returned (to be mailed).
    let (mailed, _) = l.store.end_leave().unwrap().expect("was leaving");
    assert!(!l.store.leaving().unwrap());
    assert_ne!(l.circle(), old_circle);
    let shows_removal = |groups: &[Vec<Op>]| {
        groups
            .iter()
            .any(|g| g.last().map(|op| op.hash) == Some(removal.hash))
    };
    assert!(shows_removal(&mailed), "the mailed farewell carries it");
    let kept = l.store.farewell_for(&old_circle).unwrap();
    assert!(shows_removal(&kept), "kept for the old circle");
    assert_eq!(
        l.store.own_leave_op(&old_circle).unwrap().map(|op| op.hash),
        Some(removal.hash)
    );
    // What an old member gets from the refusal (or the mailbox): it learns
    // that l is out.
    assert!(a.active().contains(&l.id) && h.active().contains(&l.id));
    a.groups(&kept);
    h.groups(&mailed);
    assert!(!a.active().contains(&l.id), "a learns l is out");
    assert!(!h.active().contains(&l.id), "h learns l is out");
}

// ================================================================ B. "undecided" vs "out for good"

/// B: a removed device cannot make itself "undecided" (and so keep the
/// deliveries meant for it waiting, and get them later). Attempts by the
/// removed device `m` (it holds its key and its tag is rooted):
/// 1. a minted identity admits `m` again;
/// 2. `m` voids its own tag (a second cut-off);
/// 3. `m` cuts its admitter's tag at a position nobody holds (the
///    honest devices below become undecided, 13.7.7);
/// 4. `m` shows a fork of its own log below the cut-off.
///
/// In every case `m` stays out for good, its deliveries are cancelled and
/// stay cancelled.
#[test]
fn attempt_a_removed_device_cannot_stay_undecided() {
    let a = dev("a");
    let x = dev("x");
    let m = dev("m");
    let w = dev("w");
    x.join(&a);
    m.join(&x);
    w.join(&x);
    m.note("m's own");
    sync_all(&[&a, &x, &m, &w]);
    let msg = a.say_all("for everybody");
    a.remove(&m.id);
    assert!(!a.store.not_out_for_good().unwrap().contains(&m.id));
    assert_eq!(a.delivery(&msg, &m.id), DeliveryState::Cancelled);
    let m_tag = a.tags(&m.id)[0];
    let (ms, mh) = m.tip(&m.id);

    // 1. m mints k after its cut-off; k admits m.
    let k = dev("k");
    let add_k = m.forge_add(ms + 1, mh, m_tag, &k.id);
    let readd = Op::create(
        &k.sk,
        1,
        hlc::compose(1, 0),
        ZERO,
        OpBody::MemberAdd {
            circle: a.circle(),
            device: m.id,
            name: "back".into(),
            platform: Platform::Cli,
            auth: add_k.hash,
        },
    )
    .unwrap();
    a.ingest(&[add_k.clone(), readd.clone()]);
    a.groups(&[vec![add_k.clone(), readd.clone()]]);
    // 2. m voids its own tag.
    let void = m.forge_removal(ms + 2, add_k.hash, m_tag, &m.id, m_tag, (0, ZERO));
    a.groups(&[vec![void]]);
    // 3. m cuts x (its admitter) far beyond x's log.
    let x_tag = a.tags(&x.id)[0];
    let cut_x = m.forge_removal(
        ms + 3,
        [1; 32],
        m_tag,
        &x.id,
        x_tag,
        (1_000_000, [0x42; 32]),
    );
    a.groups(&[vec![cut_x]]);
    // 4. a fork of m below its cut-off.
    if ms >= 1 {
        let held = a.store.op_at(&m.id, ms).unwrap().unwrap();
        let rival = m.forge(ms, held.prev, note_body("rival"));
        a.ingest(std::slice::from_ref(&rival));
    }

    let keep = a.store.not_out_for_good().unwrap();
    assert!(!keep.contains(&m.id), "m is out for good");
    assert!(!keep.contains(&k.id));
    assert!(!a.active().contains(&m.id));
    assert_eq!(a.delivery(&msg, &m.id), DeliveryState::Cancelled);
    assert!(a
        .store
        .outgoing_to(&m.id)
        .unwrap()
        .iter()
        .all(|o| o.id() != msg.id()));
    // What 3. did to the honest devices below x is 13.7.7: undecided, so
    // their deliveries wait (that is the documented price).
    assert!(!a.active().contains(&w.id));
    assert!(keep.contains(&w.id));
    assert_eq!(a.delivery(&msg, &w.id), DeliveryState::Waiting);
}

/// B (B5 / L2). Before the fix `cancel_undelivered` was only called when
/// the *active* set changed, so a recipient that went from "undecided" to
/// "out for good" without passing through "active" kept its deliveries
/// `waiting`, and got them should it be admitted again.
///
/// Fixed (18.1 L2): after every change of the evaluation the deliveries to
/// devices that are out for good are cancelled, and stay cancelled.
#[test]
fn fixed_undecided_then_out_for_good_loses_its_deliveries() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    let d = dev("d");
    d.join(&b);
    sync_all(&[&a, &b, &c, &d]);
    b.note("b1");
    b.note("b2");
    c.pull(&b);
    let msg = a.say_all("for everybody");
    // c removes b at the end of the log c holds: beyond a's, so d hangs
    // below a cut-off a cannot check: undecided.
    let removal = c.remove(&b.id).remove(0);
    a.ingest(std::slice::from_ref(&removal));
    assert!(!a.active().contains(&d.id));
    assert!(a.store.not_out_for_good().unwrap().contains(&d.id));
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Waiting);
    // Now a gets proof that b forked below that cut-off: b's tag is void,
    // d's chain is broken for good.
    let (bs, _) = a.tip(&b.id);
    let held = a.store.op_at(&b.id, bs).unwrap().unwrap();
    let rival = b.forge(bs, held.prev, note_body("rival"));
    let out = a.ingest(std::slice::from_ref(&rival));
    assert!(out.forked.is_empty(), "b is not active here any more");
    assert!(!a.store.not_out_for_good().unwrap().contains(&d.id));
    assert!(!a.active().contains(&d.id));
    // d is out for good: its delivery is cancelled.
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Cancelled);
    // Should a admit d again, the old message does not go to it.
    a.add(&d);
    assert!(a.active().contains(&d.id));
    assert!(a
        .store
        .outgoing_to(&d.id)
        .unwrap()
        .iter()
        .all(|o| o.id() != msg.id()));
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Cancelled);
}

/// B, `membership_views` did not change the evaluation: for the states a
/// device goes through (member, held back by an announcement, undecided
/// below a cut-off, out), `tags_of`/`active` and `not_out_for_good` agree
/// with what the rules say. (Regression for the split in 28e5f9a.)
#[test]
fn regression_membership_views_split_keeps_the_member_list() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    let z = dev("z");
    let add_z = z.join(&b);
    // c announces z as removed before a holds b's log.
    let (cs, ch) = a.tip(&c.id);
    let said = Op::create_with(
        &c.sk,
        cs + 1,
        hlc::compose(1, 0),
        ch,
        vec![add_z.hash],
        Some(note_body("z is out")),
    )
    .unwrap();
    a.ingest(std::slice::from_ref(&said));
    a.ingest(&b.all_ops());
    // Held back: not active, but not out for good either.
    assert!(!a.active().contains(&z.id));
    assert!(a.store.not_out_for_good().unwrap().contains(&z.id));
    // The removal arrives (b removes z): out for good.
    b.remove(&z.id);
    a.pull(&b);
    assert!(!a.active().contains(&z.id));
    assert!(!a.store.not_out_for_good().unwrap().contains(&z.id));
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id, c.id]));
}

// ================================================================ B. MAX_OP_BYTES

/// B (B3), operation size. Before the fix `MAX_OP_BYTES` was 1 MiB + 8 KiB
/// and a member could append operations of 1 MiB that every device kept
/// for good and passed on to every device that joined later.
///
/// Fixed (18.2 B3): `MAX_OP_BYTES` is 16 KiB; a 1 MiB operation does not
/// verify, so it never reaches the ledger (one under the limit still does).
#[test]
fn fixed_ledger_refuses_megabyte_operations_from_a_member() {
    let a = dev("a");
    let b = dev("b");
    let late = dev("late");
    b.join(&a);
    sync_all(&[&a, &b]);
    assert_eq!(MAX_OP_BYTES, 16 * 1024);
    let (seq, prev) = a.tip(&b.id);
    let huge = big_signed(&b.sk, seq + 1, prev, 1024 * 1024);
    assert!(huge.payload.len() > 1024 * 1024);
    assert!(Op::verify(&huge).is_err(), "a 1 MiB operation is refused");
    // Under the limit: taken as before (that is all a member can add).
    let op = big_op(&b.sk, seq + 1, prev, MAX_OP_BYTES - 200);
    assert!(op.payload.len() <= MAX_OP_BYTES);
    let out = a.ingest(std::slice::from_ref(&op));
    assert_eq!(out.applied.len(), 1);
    late.join(&a);
    assert!(late
        .all_ops()
        .iter()
        .all(|o| o.payload.len() <= MAX_OP_BYTES));
}

// ================================================================ node-level

fn members(p: &Peer) -> Vec<DeviceId> {
    let mut ids: Vec<_> = p.circle().unwrap().members.iter().map(|m| m.id).collect();
    ids.sort();
    ids
}

fn alone(p: &Peer) -> bool {
    let c = p.circle().unwrap();
    c.members.len() == 1 && !c.leaving
}

/// A hand-written device with `key` that dials `target` on the sync
/// protocol (relay and direct addresses as the node reports them).
async fn dial_raw(
    key: SecretKey,
    relay: &Relay,
    target: &Peer,
) -> (iroh::Endpoint, iroh::endpoint::Connection) {
    use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode, RelayUrl, TransportAddr};
    let ep = Endpoint::builder(presets::Minimal)
        .secret_key(key)
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .unwrap();
    let info = target.device().unwrap();
    let mut addrs = Vec::new();
    if let Some(url) = info
        .relay_url
        .as_deref()
        .and_then(|u| u.parse::<RelayUrl>().ok())
    {
        addrs.push(TransportAddr::Relay(url));
    }
    for s in &info.direct_addrs {
        if let Ok(sa) = s.parse() {
            addrs.push(TransportAddr::Ip(sa));
        }
    }
    let addr = EndpointAddr::from_parts(target.id().to_public().unwrap(), addrs);
    let conn = ep.connect(addr, ALPN_SYNC).await.unwrap();
    (ep, conn)
}

/// C1 / B1 end to end (see
/// `fixed_c1_a_removed_device_ejects_a_member_but_the_members_learn_it`).
/// `m` was removed while `l` was away. `m`'s key dials `l` (which still
/// takes `m` for a member and accepts the session), then sends one
/// `Reject{NotMember}` frame carrying a removal of `l` that `m` signed
/// itself. `l` takes it in, is out, and (B1 (b) not done) ends its leave at
/// once: it is on its own. Before the fix the member that stayed never
/// learned it.
///
/// Fixed (18.2 B1 (a)): `l` answers `a` from its new circle with the kept
/// certificate, and `a` drops `l`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_fixed_c1_a_removed_device_ejects_a_member_and_the_members_learn_it() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let l = Peer::start("lima", Opts::relay(&relay)).await;
    let m = Peer::start("mike", Opts::relay(&relay)).await;
    pair(&a, &l).await;
    pair(&a, &m).await;
    l.rename("lima, with a log").unwrap();
    synced(&[&a, &l, &m]).await;
    let (l_id, m_id) = (l.id(), m.id());
    let m_tag = a.debug_tags(m_id)[0];
    let l_tag = a.debug_tags(l_id)[0];
    let circle = a.circle().unwrap().id;

    // l is away while a removes m.
    let l = l.stop().await;
    let m = m.stop().await;
    a.remove_member(m_id).await.unwrap();
    let mut expected = vec![a.id(), l_id];
    expected.sort();
    assert_eq!(members(&a), expected);
    // a is away too when l comes back.
    let a = a.stop().await;
    let l = l.start().await;
    assert!(members(&l).contains(&m_id), "l does not know m is out");
    let l_tip = l.debug_log_tip(l_id);

    let (m_key, _) = keystore::load_or_create(&m.dir(), &PlainKeyProtector).unwrap();
    let removal = Op::create(
        &m_key,
        1_000,
        1,
        [7; 32],
        OpBody::MemberRemove {
            circle,
            device: l_id,
            auth: m_tag,
            tags: vec![l_tag],
            cutoff_seq: l_tip.0,
            cutoff_hash: l_tip.1,
        },
    )
    .unwrap();
    let (ep, conn) = dial_raw(m_key, &relay, &l).await;
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let hello = proto::SyncHello {
        circle_id: circle.as_bytes().to_vec(),
        vv: Vec::new(),
        proof: None,
        instance: vec![5; 16],
        removals: Vec::new(),
    };
    send.write_all(&frame_bytes(proto::sync_frame::Kind::Hello(hello)))
        .await
        .unwrap();
    let reply = read_sync_frame(&mut recv).await.expect("an answer");
    assert!(
        matches!(reply.kind, Some(proto::sync_frame::Kind::Hello(_))),
        "l accepts m: {reply:?}"
    );
    let reject = proto::SyncReject {
        code: proto::RejectCode::NotMember as i32,
        proofs: vec![proto::OpBatch {
            ops: vec![removal.to_signed()],
        }],
    };
    send.write_all(&frame_bytes(proto::sync_frame::Kind::Reject(reject)))
        .await
        .unwrap();
    let ok = wait_until(LONG, || alone(&l)).await;
    assert!(ok, "l is on its own (B1 (b) not done): {:?}", l.circle());
    assert_ne!(l.circle().unwrap().id, circle);
    conn.close(0u32.into(), b"");
    ep.close().await;

    // a comes back and reaches l: l answers from its new circle with the
    // kept certificate. a learns that l is out.
    let a = a.start().await;
    let ok = wait_until(LONG, || !members(&a).contains(&l_id)).await;
    assert!(ok, "a still lists l: {:?}", a.circle());
    assert_eq!(members(&a), vec![a.id()]);
}

// ---------------------------------------------------------------- server for deliver_farewell

struct Srv {
    running: Option<ferrybeam_server::RunningServer>,
    addr: std::net::SocketAddr,
    _dir: tempfile::TempDir,
}

impl Srv {
    async fn start() -> Srv {
        use ferrybeam_server::config::Config;
        let dir = tempfile::tempdir().unwrap();
        let mut config = Config::default();
        config.server.listen = "127.0.0.1:0".parse().unwrap();
        config.server.database = dir.path().join("server.sqlite");
        config.server.shutdown_grace_secs = 1;
        config.rate_limit.ip_per_minute = 0;
        config.rate_limit.device_per_minute = 0;
        config.rate_limit.wake_per_minute = 0;
        config.relay.auth_token = "relay-token".into();
        config.limits.cleanup_interval_secs = 3600;
        config.validate().expect("valid server config");
        let running = ferrybeam_server::start(config, ferrybeam_server::Deps::default())
            .await
            .expect("server starts");
        let addr = running.public_addr;
        Srv {
            running: Some(running),
            addr,
            _dir: dir,
        }
    }

    fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    async fn stop(&mut self) {
        if let Some(running) = self.running.take() {
            running.shutdown().await;
        }
    }
}

/// `deliver_farewell` had no automated test. A device that is still
/// leaving (nobody was online) joins another circle: the leave ends there
/// and its removal goes straight into the old members' mailboxes. The old
/// member, back later and unable to reach the device, learns it from its
/// mailbox.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_regression_farewell_reaches_the_mailbox_when_a_leave_ends_by_joining() {
    let relay = relay().await;
    let mut srv = Srv::start().await;
    let opts = Opts {
        server: Some(srv.url()),
        poll: Some(Duration::from_millis(500)),
        ..Opts::relay(&relay)
    };
    let a = Peer::start("alpha", opts.clone()).await;
    let b = Peer::start("beta", opts.clone()).await;
    let c = Peer::start("gamma", opts.clone()).await;
    pair(&a, &b).await;
    synced(&[&a, &b]).await;
    // a registered with b on its list (b may post into a's mailbox).
    let ok = wait_until(LONG, || {
        a.server_status().registered && a.debug_server_stats()["registrations"] >= 2
    })
    .await;
    assert!(ok, "{:?}", a.server_status());
    tokio::time::sleep(Duration::from_secs(1)).await;
    let a = a.stop().await;
    b.leave_circle().await.unwrap();
    assert!(b.circle().unwrap().leaving, "nobody to tell");
    // b joins c while leaving: the leave ends, the removal is mailed.
    pair(&c, &b).await;
    assert!(!b.circle().unwrap().leaving);
    tokio::time::sleep(Duration::from_secs(2)).await;
    let b_id = b.id();
    let _b = b.stop().await;
    let a = a.start().await;
    let ok = wait_until(LONG, || !members(&a).contains(&b_id)).await;
    assert!(ok, "a learned from its mailbox: {:?}", a.circle());
    srv.stop().await;
}

/// Known low item: without a server the same removal never arrives while
/// the device that left cannot be reached.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_defect_without_a_server_the_farewell_is_not_delivered() {
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    synced(&[&a, &b]).await;
    let a = a.stop().await;
    b.leave_circle().await.unwrap();
    pair(&c, &b).await;
    let b_id = b.id();
    let _b = b.stop().await;
    let a = a.start().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert!(
        members(&a).contains(&b_id),
        "DEFECT (known): a still lists b"
    );
}

// ---------------------------------------------------------------- "listen only" session

fn frame_bytes(kind: proto::sync_frame::Kind) -> Vec<u8> {
    let body = proto::SyncFrame { kind: Some(kind) }.encode_to_vec();
    let mut out = (body.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&body);
    out
}

async fn read_sync_frame(recv: &mut iroh::endpoint::RecvStream) -> Option<proto::SyncFrame> {
    let mut len = [0u8; 4];
    recv.read_exact(&mut len).await.ok()?;
    let mut body = vec![0u8; u32::from_be_bytes(len) as usize];
    recv.read_exact(&mut body).await.ok()?;
    proto::SyncFrame::decode(body.as_slice()).ok()
}

/// Item 7, "listen only": a device that presents an admission signed by a
/// member whose log the acceptor does not hold far enough is answered with
/// a hello that holds the circle and the length of *that* log only (no
/// other device, no removals, no instance); only operations of that signer
/// are taken (here: also operations of another member are offered and are
/// not taken); once the admission is on the log the device is a member.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_regression_listen_only_session_says_and_takes_nothing_else() {
    use iroh::{endpoint::presets, Endpoint, EndpointAddr, RelayMode, RelayUrl, TransportAddr};
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    let c = Peer::start("gamma", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    pair(&a, &c).await;
    synced(&[&a, &b, &c]).await;
    // b is away while a admits n and c writes on.
    let b = b.stop().await;
    let n = Peer::start("november", Opts::relay(&relay)).await;
    pair(&a, &n).await;
    c.rename("gamma, renamed").unwrap();
    synced(&[&a, &c, &n]).await;
    let (a_id, c_id, n_id) = (a.id(), c.id(), n.id());
    let a = a.stop().await;
    let c = c.stop().await;
    let n = n.stop().await;
    // What n holds: its admission, a's log, c's log.
    let n_store = Store::open(&n.dir().join("ferrybeam.db"), n_id).unwrap();
    let proof = n_store.membership_proof().unwrap().unwrap();
    let a_ops = n_store
        .ops_after(&a_id, 0, u64::MAX, 100_000, usize::MAX)
        .unwrap();
    let c_ops = n_store
        .ops_after(&c_id, 0, u64::MAX, 100_000, usize::MAX)
        .unwrap();
    let circle = n_store.circle_id().unwrap();
    n_store.close();
    drop(n_store);

    let b = b.start().await;
    let c_before = b.debug_log_tip(c_id);
    let a_before = b.debug_log_tip(a_id);
    assert!(!members(&b).contains(&n_id));

    let (n_key, _) = keystore::load_or_create(&n.dir(), &PlainKeyProtector).unwrap();
    let ep = Endpoint::builder(presets::Minimal)
        .secret_key(n_key)
        .relay_mode(RelayMode::Custom(relay.map.clone()))
        .ca_tls_config(iroh::tls::CaTlsConfig::insecure_skip_verify())
        .bind()
        .await
        .unwrap();
    let info = b.device().unwrap();
    let mut addrs = Vec::new();
    if let Some(url) = info
        .relay_url
        .as_deref()
        .and_then(|u| u.parse::<RelayUrl>().ok())
    {
        addrs.push(TransportAddr::Relay(url));
    }
    for s in &info.direct_addrs {
        if let Ok(sa) = s.parse() {
            addrs.push(TransportAddr::Ip(sa));
        }
    }
    let target = EndpointAddr::from_parts(b.id().to_public().unwrap(), addrs);
    let conn = ep.connect(target, ALPN_SYNC).await.unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let hello = proto::SyncHello {
        circle_id: circle.as_bytes().to_vec(),
        vv: Vec::new(),
        proof: Some(proof),
        instance: vec![9; 16],
        removals: Vec::new(),
    };
    send.write_all(&frame_bytes(proto::sync_frame::Kind::Hello(hello)))
        .await
        .unwrap();
    let reply = read_sync_frame(&mut recv).await.expect("an answer");
    let Some(proto::sync_frame::Kind::Hello(answer)) = reply.kind else {
        panic!("expected a listen-only hello, got {reply:?}");
    };
    assert_eq!(answer.circle_id, circle.as_bytes().to_vec());
    assert!(answer.removals.is_empty());
    assert!(answer.instance.is_empty());
    assert!(answer.proof.is_none());
    assert_eq!(answer.vv.len(), 1, "{:?}", answer.vv);
    assert_eq!(answer.vv[0].author, a_id.as_bytes().to_vec());
    assert_eq!(answer.vv[0].seq, a_before.0);

    // Offer c's log first, alone: not taken.
    let ops = proto::SyncOps {
        ops: c_ops.iter().map(Op::to_signed).collect(),
        backlog_done: false,
        vv: Vec::new(),
    };
    send.write_all(&frame_bytes(proto::sync_frame::Kind::Ops(ops)))
        .await
        .unwrap();
    let have = read_sync_frame(&mut recv).await.expect("an answer");
    if let Some(proto::sync_frame::Kind::Have(h)) = &have.kind {
        assert!(h.vv.iter().all(|e| e.author == a_id.as_bytes().to_vec()));
    } else {
        panic!("expected have, got {have:?}");
    }
    assert_eq!(b.debug_log_tip(c_id), c_before, "c's log is not taken");
    // Then a's log: n becomes a member.
    let ops = proto::SyncOps {
        ops: a_ops.iter().map(Op::to_signed).collect(),
        backlog_done: false,
        vv: Vec::new(),
    };
    send.write_all(&frame_bytes(proto::sync_frame::Kind::Ops(ops)))
        .await
        .unwrap();
    let ok = wait_until(LONG, || members(&b).contains(&n_id)).await;
    assert!(ok, "{:?}", b.circle());
    assert_eq!(b.debug_log_tip(c_id), c_before);
    assert!(b.debug_log_tip(a_id).0 > a_before.0);
    // The session ends (code 6, "connect again").
    let closed = tokio::time::timeout(LONG, conn.closed()).await;
    assert!(closed.is_ok());
    ep.close().await;
    let _ = (a, c);
}

// ---------------------------------------------------------------- log_rewound

fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// Item 7, `log_rewound`. The data directory of `b` is restored from an
/// older copy. (1) If `b` signs nothing before it meets a member, the
/// member's backlog hands `b` its own lost operations back (they link to
/// its log) *before* the frame that carries the version vector, so there
/// is nothing to report and nothing is lost. (2) If `b` signs something
/// first (here a rename), it forks its own log: `b` is told
/// (`log_rewound`), and `a` holds the proof of the fork. That is what
/// 11.3 / 13.7.12 say; the test pins it down.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn node_regression_log_rewound_after_a_restore() {
    use ferrybeam_core::{ErrorCode, Event};
    let relay = relay().await;
    let a = Peer::start("alpha", Opts::relay(&relay)).await;
    let b = Peer::start("beta", Opts::relay(&relay)).await;
    pair(&a, &b).await;
    synced(&[&a, &b]).await;
    let b_id = b.id();
    let b = b.stop().await;
    let backup = b.dir().with_file_name("backup");
    copy_dir(&b.dir(), &backup);
    let b = b.start().await;
    for i in 0..3 {
        b.rename(&format!("beta {i}")).unwrap();
    }
    synced(&[&a, &b]).await;
    let ok = wait_until(LONG, || a.debug_log_tip(b_id) == b.debug_log_tip(b_id)).await;
    assert!(ok);
    let full = b.debug_log_tip(b_id);

    // (1) Restored, signs nothing: healed by the backlog.
    let b = b.stop().await;
    std::fs::remove_dir_all(b.dir()).unwrap();
    copy_dir(&backup, &b.dir());
    let b = b.start().await;
    assert!(b.debug_log_tip(b_id).0 < full.0);
    let ok = wait_until(LONG, || b.debug_log_tip(b_id) == full).await;
    assert!(
        ok,
        "b got its own operations back: {:?}",
        b.debug_log_tip(b_id)
    );

    // (2) Restored, signs first: detected.
    let b = b.stop().await;
    let a = a.stop().await;
    std::fs::remove_dir_all(b.dir()).unwrap();
    copy_dir(&backup, &b.dir());
    let b = b.start().await;
    let mut events = b.events();
    b.rename("beta, after the restore").unwrap();
    let a = a.start().await;
    let told = wait_event(&mut events, LONG, |e| match e {
        Event::Error { code, .. } if *code == ErrorCode::LogRewound => Some(()),
        _ => None,
    })
    .await;
    assert!(told.is_some(), "b is told that its log was rewound");
    let _ = a;
}

// ---------------------------------------------------------------- certificate size

/// An admission signed by `sk` with `pad` bytes of an unknown field in its
/// signed payload (it decodes and counts like any admission).
fn padded_add(
    sk: &SecretKey,
    seq: u64,
    circle: CircleId,
    device: DeviceId,
    auth: Tag,
    pad: usize,
) -> Op {
    Op::verify(&padded_add_signed(sk, seq, circle, device, auth, pad)).unwrap()
}

/// The signed form of [`padded_add`], not checked.
fn padded_add_signed(
    sk: &SecretKey,
    seq: u64,
    circle: CircleId,
    device: DeviceId,
    auth: Tag,
    pad: usize,
) -> proto::SignedOp {
    let mut payload = proto::OpPayload {
        author: sk.public().as_bytes().to_vec(),
        seq,
        timestamp: hlc::compose(1, 0),
        prev: [9; 32].to_vec(),
        learned: Vec::new(),
        body: Some(proto::op_payload::Body::MemberAdd(proto::MemberAddBody {
            circle_id: circle.as_bytes().to_vec(),
            device: device.as_bytes().to_vec(),
            name: "minted".into(),
            platform: "cli".into(),
            auth: auth.to_vec(),
        })),
    }
    .encode_to_vec();
    prost::encoding::encode_key(99, prost::encoding::WireType::LengthDelimited, &mut payload);
    prost::encoding::encode_varint(pad as u64, &mut payload);
    payload.resize(payload.len() + pad, b'p');
    let mut input = ferrybeam_core::op::OP_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    proto::SignedOp { payload, signature }
}

/// B, size of what is kept and passed on. A removed device is still rooted
/// (rule 1), so it can mint a chain of identities and have the last one
/// sign a removal (13.7.1 accepts that). Nothing limits the *bytes* of the
/// operations in such a certificate below `MAX_OP_BYTES` (1 MiB + 8 KiB):
/// padded admissions make one certificate several MiB (up to the 8 MiB
/// frame it has to arrive in). The device that takes it in keeps it for
/// good (`cuts.unit`) and sends it in every sync session, twice (before
/// and after the logs, `send_tail`), and to every device that joins.
/// Up to two per tag held. 13.6 ("retention is bounded") holds in count,
/// not in bytes.
///
/// Fixed (18.2 B2 and B3): an operation is at most 16 KiB (the 60 KiB
/// admissions of the original attack no longer verify) and a certificate
/// at most 256 KiB; a larger one (here: 40 admissions of 15 KiB) is not
/// taken, so it neither counts nor is kept nor handed on.
#[test]
fn fixed_a_certificate_cannot_be_megabytes() {
    let f = dev("f");
    let m = dev("m");
    let v = dev("v");
    let t = dev("t");
    for d in [&m, &v, &t] {
        d.join(&f);
    }
    t.note("t's own");
    sync_all(&[&f, &m, &v, &t]);
    f.remove(&m.id);
    v.pull(&f);
    assert!(!v.active().contains(&m.id));
    let circle = v.circle();

    // The original attack: admissions padded to 60 KiB do not verify any
    // more.
    let k0 = SecretKey::generate();
    let m_tag = v.tags(&m.id)[0];
    assert!(Op::verify(&padded_add_signed(
        &m.sk,
        10_000,
        circle,
        DeviceId::from(k0.public()),
        m_tag,
        60 * 1024,
    ))
    .is_err());

    // m mints 40 identities, one below the other, each admission padded
    // to 15 KiB (under the operation limit); the last one removes t.
    let mut auth = m_tag;
    let mut signer = m.sk.clone();
    let mut group = Vec::new();
    for i in 0..40u64 {
        let k = SecretKey::generate();
        let add = padded_add(
            &signer,
            10_000 + i,
            circle,
            DeviceId::from(k.public()),
            auth,
            15 * 1024,
        );
        auth = add.hash;
        group.push(add);
        signer = k;
    }
    let t_tag = v.tags(&t.id)[0];
    let t_tip = v.tip(&t.id);
    let removal = Op::create(
        &signer,
        1,
        hlc::compose(1, 0),
        ZERO,
        OpBody::MemberRemove {
            circle,
            device: t.id,
            auth,
            tags: vec![t_tag],
            cutoff_seq: t_tip.0,
            cutoff_hash: t_tip.1,
        },
    )
    .unwrap();
    group.push(removal);
    let bytes: usize = group.iter().map(Op::wire_len).sum();
    assert!(bytes > 512 * 1024, "{bytes}");
    // It arrives, but is not taken: t stays a member.
    assert!(!v.groups(&[group]).members_changed);
    assert!(v.active().contains(&t.id));
    // Nothing large is kept or handed on.
    let tail: usize = v.tail().iter().flatten().map(Op::wire_len).sum();
    assert!(tail < 256 * 1024, "the tail is {tail} bytes");
    let fresh = dev("fresh");
    fresh.join(&v);
    let fresh_tail: usize = fresh.tail().iter().flatten().map(Op::wire_len).sum();
    assert!(fresh_tail < 256 * 1024, "{fresh_tail}");
}
