//! Unit tests of the ledger (membership log): hash chains, merging,
//! membership, messages.
//!
//! The membership rules themselves are tested in `membership.rs`; here the
//! same situations are played through real signed operations and the
//! database. The ledger holds no content: where a test needs an ordinary
//! entry in a log it writes a `DeviceInfo` operation (a "note", see
//! `Dev::note`).

use super::*;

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

/// An ordinary ledger entry: device information carrying `s` as the name.
fn note_body(s: &str) -> OpBody {
    OpBody::DeviceInfo {
        name: s.into(),
        platform: Platform::Cli,
        relay_url: None,
    }
}

/// An operation of `sk` at `seq` after `prev` whose payload is `size`
/// bytes larger than an empty one (an unknown field: a body of a newer
/// version), to fill the waiting area.
fn big_op(sk: &SecretKey, seq: u64, prev: Tag, size: usize) -> Op {
    use prost::Message;
    let mut payload = proto::OpPayload {
        author: sk.public().as_bytes().to_vec(),
        seq,
        timestamp: hlc::compose(1, 0),
        prev: prev.to_vec(),
        body: None,
    }
    .encode_to_vec();
    // Field 99, length delimited.
    prost::encoding::encode_key(99, prost::encoding::WireType::LengthDelimited, &mut payload);
    prost::encoding::encode_varint(size as u64, &mut payload);
    payload.resize(payload.len() + size, b'x');
    let mut input = crate::op::OP_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    Op::verify(&proto::SignedOp { payload, signature }).unwrap()
}

impl Dev {
    /// Appends an ordinary entry to this device's log.
    fn note(&self, s: &str) -> Op {
        self.store.append_local(&self.sk, note_body(s)).unwrap().0
    }

    fn add(&self, other: &Dev) -> Op {
        self.store
            .append_member_add(&self.sk, other.id, "joiner", Platform::Android)
            .unwrap()
            .0
    }

    fn remove(&self, other: &DeviceId) -> Op {
        self.store.append_member_remove(&self.sk, *other).unwrap().0
    }

    /// Joins `host`'s circle the way pairing does: the host signs the
    /// admission, this device adopts the circle the host describes (a
    /// member at once), then fetches the logs.
    fn join(&self, host: &Dev) -> Op {
        let add = host.add(self);
        self.store
            .adopt_circle(&host.store.snapshot().unwrap(), &add)
            .unwrap();
        assert!(self.is_in(), "a member at once");
        self.pull(host);
        add
    }

    /// What a sync session sends of the logs to a peer that has nothing.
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

    /// Takes in what `from` sends in a sync session.
    fn pull(&self, from: &Dev) -> Outcome {
        self.store
            .ingest(&from.all_ops(), Some(from.id), now())
            .unwrap()
    }

    /// The notes on the logs this device holds (committed operations
    /// only), in timestamp order.
    fn notes(&self) -> Vec<String> {
        let conn = self.store.lock().unwrap();
        let mut stmt = conn
            .prepare("SELECT payload, sig FROM ops ORDER BY ts, author, seq")
            .unwrap();
        let rows = stmt
            .query_map([], |r| {
                Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Vec<u8>>(1)?))
            })
            .unwrap();
        rows.filter_map(|row| {
            let (payload, sig) = row.unwrap();
            match Op::from_stored(payload, sig).unwrap().body {
                OpBody::DeviceInfo { name, .. } => Some(name),
                _ => None,
            }
        })
        .collect()
    }

    fn active(&self) -> BTreeSet<DeviceId> {
        self.store
            .active_members()
            .unwrap()
            .into_iter()
            .map(|m| m.device)
            .collect()
    }

    /// True while this device takes itself for a member.
    fn is_in(&self) -> bool {
        self.active().contains(&self.id)
    }

    /// Takes in operations from the mailbox (nobody vouches for them).
    fn ingest(&self, ops: &[Op]) -> Outcome {
        self.store.ingest(ops, None, now()).unwrap()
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

    fn circle(&self) -> CircleId {
        self.store.circle_id().unwrap()
    }

    /// Signs an operation by hand, without storing it (what a device does
    /// that no longer plays by the rules).
    fn forge(&self, seq: u64, prev: Tag, body: OpBody) -> Op {
        Op::create(&self.sk, seq, hlc::compose(1, 0), prev, body).unwrap()
    }
}

/// Full exchange in both directions.
fn sync(a: &Dev, b: &Dev) {
    for _ in 0..2 {
        a.pull(b);
        b.pull(a);
    }
}

fn sync_all(devs: &[&Dev]) {
    for _ in 0..2 {
        for a in devs {
            for b in devs {
                if a.id != b.id {
                    a.pull(b);
                }
            }
        }
    }
}

// ---------------------------------------------------------------- basics

#[test]
fn first_start_creates_a_solo_circle() {
    let a = dev("alpha");
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert_eq!(a.store.member(&a.id).unwrap().unwrap().name, "alpha");
    assert!(!a.store.ensure_circle("other", Platform::Cli).unwrap());
    assert!(a.store.membership_proof().unwrap().is_none());
}

#[test]
fn local_operations_form_a_hash_chain() {
    let a = dev("a");
    let ops: Vec<Op> = (0..20).map(|i| a.note(&format!("m{i}"))).collect();
    assert_eq!(ops[0].seq, 1);
    assert_eq!(ops[0].prev, ZERO);
    for pair in ops.windows(2) {
        assert_eq!(pair[1].seq, pair[0].seq + 1);
        assert_eq!(pair[1].prev, pair[0].hash);
        assert!(pair[1].ts > pair[0].ts);
    }
    assert_eq!(a.store.version_vector().unwrap()[&a.id], 20);
    assert_eq!(a.tip(&a.id), (20, ops[19].hash));
}

#[test]
fn merge_is_independent_of_order_and_duplicates() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    sync(&a, &b);
    c.join(&b);
    for i in 0..5 {
        a.note(&format!("a{i}"));
        b.note(&format!("b{i}"));
        c.note(&format!("c{i}"));
    }
    sync_all(&[&a, &b, &c]);
    let expected_texts = a.notes();
    assert_eq!(expected_texts.len(), 15);
    assert_eq!(b.notes(), expected_texts);
    assert_eq!(c.notes(), expected_texts);
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id, c.id]));
    assert_eq!(
        a.store.version_vector().unwrap(),
        c.store.version_vector().unwrap()
    );

    let all = a.all_ops();
    let mut reversed = all.clone();
    reversed.reverse();
    let mut shuffled = all.clone();
    let mut state = 0x9e3779b97f4a7c15u64;
    for i in (1..shuffled.len()).rev() {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        shuffled.swap(i, (state >> 33) as usize % (i + 1));
    }
    let mut doubled = shuffled.clone();
    doubled.extend(all.iter().cloned());
    let mut fresh: Vec<DeviceId> = Vec::new();
    for (label, order) in [
        ("reversed", reversed),
        ("shuffled", shuffled),
        ("doubled", doubled),
    ] {
        // A fresh device joins and receives everything one operation at a
        // time in that order: the worst case for dependencies.
        let d = dev("d");
        d.join(&a);
        fresh.push(d.id);
        for op in &order {
            d.ingest(std::slice::from_ref(op));
        }
        d.ingest(&a.all_ops());
        assert_eq!(d.notes(), expected_texts, "{label}: logs differ");
        let mut members = d.active();
        for f in &fresh {
            members.remove(f);
        }
        assert_eq!(members, BTreeSet::from([a.id, b.id, c.id]), "{label}");
        for dev in [&b, &c] {
            assert_eq!(
                d.store.max_seq(&dev.id).unwrap(),
                a.store.max_seq(&dev.id).unwrap(),
                "{label}"
            );
        }
    }
}

#[test]
fn duplicates_change_nothing() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let op = a.note("once");
    let first = b.ingest(std::slice::from_ref(&op));
    assert_eq!(
        first.applied.iter().map(Op::id).collect::<Vec<_>>(),
        vec![op.id()]
    );
    let count = b.store.op_count().unwrap();
    let second = b.ingest(&[op.clone(), op.clone()]);
    assert!(second.is_noop());
    assert_eq!(b.store.op_count().unwrap(), count);
    assert_eq!(b.notes(), vec!["once"]);
}

#[test]
fn an_operation_waits_until_it_links_to_the_log() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let base = a.store.max_seq(&a.id).unwrap();
    let o1 = a.note("one");
    let o2 = a.note("two");
    let o3 = a.note("three");
    // The newest arrives first (say, through the mailbox): it cannot be
    // verified against the log yet, so it has no effect.
    let out = b.ingest(std::slice::from_ref(&o3));
    assert!(out.is_noop());
    assert!(b.notes().is_empty());
    assert_eq!(b.store.version_vector().unwrap()[&a.id], base);
    b.ingest(std::slice::from_ref(&o2));
    assert!(b.notes().is_empty());
    // The missing link arrives: all three are applied, in order.
    let out = b.ingest(std::slice::from_ref(&o1));
    assert_eq!(out.applied.len(), 3);
    assert_eq!(b.notes(), vec!["one", "two", "three"]);
    assert_eq!(b.store.version_vector().unwrap()[&a.id], o3.seq);
}

#[test]
fn operations_that_do_not_link_are_never_applied() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let (seq, tip) = b.tip(&a.id);
    // Right position, wrong predecessor.
    let unlinked = a.forge(seq + 1, [9; 32], note_body("x"));
    assert!(b.ingest(std::slice::from_ref(&unlinked)).is_noop());
    // The real next operation is not blocked by it.
    let real = a.note("real");
    assert_eq!(real.prev, tip);
    assert_eq!(b.ingest(std::slice::from_ref(&real)).applied.len(), 1);
    // A second, different operation for a position already held changes
    // nothing either.
    let rival = a.forge(seq + 1, tip, note_body("rival"));
    assert!(b.ingest(std::slice::from_ref(&rival)).is_noop());
    assert_eq!(b.notes(), vec!["real"]);
}

/// What a device that is not a member signed is kept (a member passed it
/// on) but makes nobody a member.
#[test]
fn operations_of_strangers_change_nothing() {
    let a = dev("a");
    let stranger = dev("stranger");
    let op = stranger.note("hello from outside");
    a.ingest(std::slice::from_ref(&op));
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    // Once the device is admitted, its name shows.
    stranger.join(&a);
    a.pull(&stranger);
    assert!(a.active().contains(&stranger.id));
}

#[test]
fn device_info_follows_the_authors_own_log_order() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let info = |d: &Dev, name: &str, relay: Option<&str>| {
        d.store
            .append_local(
                &d.sk,
                OpBody::DeviceInfo {
                    name: name.into(),
                    platform: Platform::Windows,
                    relay_url: relay.map(str::to_owned),
                },
            )
            .unwrap()
            .0
    };
    let first = info(&b, "old name", None);
    let second = info(&b, "new name", Some("https://relay.example/"));
    let out = a.ingest(&[second, first]);
    assert!(out.members_changed);
    let row = a.store.member(&b.id).unwrap().unwrap();
    assert_eq!(row.name, "new name");
    assert_eq!(row.platform, Platform::Windows);
    assert_eq!(row.relay_url.as_deref(), Some("https://relay.example/"));
}

// ---------------------------------------------------------------- membership

/// A device that joins trusts the host it paired with: the members the
/// host lists are members at once, and the devices it lists as removed
/// stay out, before any log arrives.
#[test]
fn a_joiner_is_a_member_at_once_and_knows_who_was_removed() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    a.remove(&c.id);
    let d = dev("d");
    let add = a.add(&d);
    d.store
        .adopt_circle(&a.store.snapshot().unwrap(), &add)
        .unwrap();
    assert_eq!(d.active(), BTreeSet::from([a.id, b.id, d.id]));
    assert!(d.store.is_removed(&c.id).unwrap());
    assert_eq!(
        d.store.removal_of(&c.id).unwrap().map(|op| op.author),
        Some(a.id)
    );
    // Its admission is what it shows to members that have not synced yet.
    let proof = d.store.membership_proof().unwrap().unwrap();
    assert_eq!(Op::verify(&proof).unwrap(), add);
    // The logs come later and change nothing.
    d.pull(&a);
    assert_eq!(d.active(), BTreeSet::from([a.id, b.id, d.id]));
}

/// Without a new pairing a removed device stays out: nothing it signs is
/// taken any more, what it signs admits nobody (itself included).
#[test]
fn a_removed_device_stays_out_without_a_new_pairing() {
    let (a, b, c) = trio();
    let before = c.note("written before the removal");
    a.remove(&c.id);
    assert!(!a.active().contains(&c.id));
    assert!(a.store.is_removed(&c.id).unwrap());
    // Nothing it signs is taken, from anybody.
    let after = c.note("written after");
    let stranger = dev("new identity");
    let admits = c.add(&stranger);
    for ops in [
        vec![before.clone()],
        vec![after.clone()],
        vec![admits.clone()],
    ] {
        let out = a.store.ingest(&ops, Some(b.id), now()).unwrap();
        assert!(out.is_noop());
        assert_eq!(out.refused, 1);
    }
    assert!(a
        .store
        .accept_member_ops(&[admits])
        .unwrap()
        .added_members
        .is_empty());
    assert!(!a.active().contains(&stranger.id));
    // It cannot sign itself back in, however new its admission.
    let self_made = c.forge(
        1_000,
        [5; 32],
        OpBody::MemberAdd {
            circle: a.circle(),
            device: c.id,
            name: "c".into(),
            platform: Platform::Cli,
        },
    );
    a.store
        .accept_member_ops(std::slice::from_ref(&self_made))
        .unwrap();
    a.ingest(std::slice::from_ref(&self_made));
    assert!(a.store.is_removed(&c.id).unwrap());
    // Another member that learns of it agrees.
    b.pull(&a);
    assert!(b.store.is_removed(&c.id).unwrap());
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
}

/// A new pairing brings a removed device back at once: a member signs a
/// new admission, newer than the removal; the others agree once they have
/// it, and what the device signs is taken again.
#[test]
fn a_new_pairing_brings_a_removed_device_back() {
    let (a, b, c) = trio();
    let removal = a.remove(&c.id);
    b.pull(&a);
    assert!(b.store.is_removed(&c.id).unwrap());
    // c learns it and starts over on its own.
    assert!(c.ingest(std::slice::from_ref(&removal)).removed_self);
    c.store.reset_to_solo(Some(&removal)).unwrap();
    // b pairs it again (sign, c adopts, b stores).
    let add = b
        .store
        .sign_member_add(&b.sk, c.id, "c again", Platform::Cli)
        .unwrap();
    assert!(add.ts > removal.ts);
    let mut snapshot = b.store.snapshot().unwrap();
    snapshot
        .names
        .push((c.id, "c again".into(), Platform::Cli, None));
    c.store.adopt_circle(&snapshot, &add).unwrap();
    b.store.commit_member_add(&b.sk, &add).unwrap();
    assert!(b.active().contains(&c.id) && !b.store.is_removed(&c.id).unwrap());
    assert!(c.is_in());
    // a, which removed it, takes it back once it has the admission (from
    // b's log, or presented by c).
    a.store
        .accept_member_ops(std::slice::from_ref(&add))
        .unwrap();
    assert!(a.active().contains(&c.id) && !a.store.is_removed(&c.id).unwrap());
    // What c signs is taken again.
    let back = c.note("back");
    assert_eq!(a.ingest(std::slice::from_ref(&back)).refused, 0);
    // A device that left comes back the same way.
    let (leave, _) = b.store.append_member_remove(&b.sk, b.id).unwrap();
    a.ingest(std::slice::from_ref(&leave));
    assert!(a.store.is_removed(&b.id).unwrap());
    let again = a
        .store
        .sign_member_add(&a.sk, b.id, "b again", Platform::Cli)
        .unwrap();
    a.store.commit_member_add(&a.sk, &again).unwrap();
    assert!(a.active().contains(&b.id));
}

/// The devices a removed device admitted before it was removed stay.
#[test]
fn what_a_removed_device_admitted_before_stays() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&b);
    sync_all(&[&a, &b, &c]);
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id, c.id]));
    a.remove(&b.id);
    assert_eq!(a.active(), BTreeSet::from([a.id, c.id]));
    c.pull(&a);
    assert_eq!(c.active(), BTreeSet::from([a.id, c.id]));
}

/// The removed device learns it from the removal alone (a refusal shows
/// it, or the mailbox brings it, even out of the order of the remover's
/// log), and starts over on its own, keeping the removal to show former
/// members.
#[test]
fn the_removed_device_learns_it_and_starts_over() {
    let (a, b, c) = trio();
    // Operations of a that c will never get before the removal.
    a.note("gap 1");
    a.note("gap 2");
    let removal = a.remove(&c.id);
    let old = c.circle();
    let out = c.ingest(std::slice::from_ref(&removal));
    assert!(out.removed_self);
    // (The node starts over at once.)
    c.store.reset_to_solo(Some(&removal)).unwrap();
    assert_eq!(c.active(), BTreeSet::from([c.id]));
    assert_ne!(c.circle(), old);
    assert_eq!(c.store.farewell_for(&old).unwrap(), Some(removal.clone()));
    // A removal signed by somebody c does not take for a member is
    // nothing: a stranger cannot put a device out.
    let stranger = dev("stranger");
    let fake = stranger.forge(
        1,
        ZERO,
        OpBody::MemberRemove {
            circle: b.circle(),
            device: b.id,
        },
    );
    assert!(
        !b.store
            .accept_member_ops(std::slice::from_ref(&fake))
            .unwrap()
            .removed_self
    );
    assert!(!b.ingest(&[fake]).removed_self);
    assert!(b.is_in());
}

/// Leaving is a removal of oneself, and holds at once everywhere it
/// arrives.
#[test]
fn leaving_is_a_removal_of_oneself() {
    let (a, b, c) = trio();
    let to_c = a.say(SendTo::All, "for everybody");
    let (leave, out) = c.store.append_member_remove(&c.sk, c.id).unwrap();
    assert!(out.removed_self);
    let out = a.ingest(std::slice::from_ref(&leave));
    assert_eq!(out.removed_members, vec![c.id]);
    assert_eq!(a.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    assert_eq!(a.delivery(&to_c, &b.id), DeliveryState::Waiting);
    assert!(a.store.is_removed(&c.id).unwrap());
}

/// A device is the authority on its own log: when it presents another one
/// itself, the copy held here goes; anybody else's version is ignored.
#[test]
fn a_device_is_the_authority_on_its_own_log() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    for i in 0..4 {
        b.note(&format!("old {i}"));
    }
    a.pull(&b);
    let held = a.store.max_seq(&b.id).unwrap();
    assert!(held >= 4);
    // b starts over with the same identity (its data was lost).
    let b2 = Dev {
        sk: b.sk.clone(),
        id: b.id,
        store: Store::open_in_memory(b.id).unwrap(),
    };
    b2.store.ensure_circle("b again", Platform::Cli).unwrap();
    let fresh = b2.note("fresh");
    assert_eq!(fresh.seq, 1);
    // From the mailbox, or passed on by somebody else: ignored.
    assert!(a.ingest(std::slice::from_ref(&fresh)).is_noop());
    assert_eq!(a.store.max_seq(&b.id).unwrap(), held);
    // From b itself: its word counts.
    let out = a
        .store
        .ingest(std::slice::from_ref(&fresh), Some(b.id), now())
        .unwrap();
    assert_eq!(out.rewound, vec![b.id]);
    assert_eq!(a.tip(&b.id), (1, fresh.hash));
    // What it says in a hello is enough, too.
    for i in 0..3 {
        b.note(&format!("again {i}"));
    }
    let a2 = dev("a2");
    b.join(&a2);
    a2.pull(&b);
    assert!(a2.store.max_seq(&b.id).unwrap() > 1);
    assert!(a2.store.drop_divergent_log(&b.id, 1, &fresh.hash).unwrap());
    assert_eq!(a2.store.max_seq(&b.id).unwrap(), 0);
    // A hello that agrees changes nothing.
    a2.pull(&b);
    let (seq, tip) = b.tip(&b.id);
    assert!(!a2.store.drop_divergent_log(&b.id, seq, &tip).unwrap());
    // Nobody is the authority on this device's own log but itself.
    assert!(!a.store.drop_divergent_log(&a.id, 0, &ZERO).unwrap());
}

/// Pairing a member again (it starts over under the same identity)
/// replaces what was held of its log.
#[test]
fn pairing_the_same_device_again_replaces_its_old_log() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    for i in 0..3 {
        b.note(&format!("old {i}"));
    }
    a.pull(&b);
    let b2 = Dev {
        sk: b.sk.clone(),
        id: b.id,
        store: Store::open_in_memory(b.id).unwrap(),
    };
    b2.store.ensure_circle("b again", Platform::Cli).unwrap();
    let fresh = b2.note("fresh");
    let add = a
        .store
        .sign_member_add(&a.sk, b2.id, "b again", Platform::Cli)
        .unwrap();
    b2.store
        .adopt_circle(
            &{
                let mut s = a.store.snapshot().unwrap();
                s.names.push((b2.id, "b again".into(), Platform::Cli, None));
                s
            },
            &add,
        )
        .unwrap();
    a.store.commit_member_add(&a.sk, &add).unwrap();
    assert_eq!(a.store.max_seq(&b.id).unwrap(), 0, "the old log is gone");
    a.pull(&b2);
    assert_eq!(a.tip(&b.id), (fresh.seq, fresh.hash));
    assert!(a.active().contains(&b.id) && b2.is_in());
}

/// An admission a device presents when it connects counts when a member
/// signed it (the logs that hold it may not have arrived yet); one signed
/// by anybody else counts for nothing.
#[test]
fn a_presented_admission_counts_when_a_member_signed_it() {
    let (a, b, _c) = trio();
    let d = dev("d");
    let add = a.add(&d);
    let out = b
        .store
        .accept_member_ops(std::slice::from_ref(&add))
        .unwrap();
    assert_eq!(out.added_members, vec![d.id]);
    // Signed by itself, or by a stranger: nothing.
    let e = dev("e");
    let self_made = e.forge(
        1,
        ZERO,
        OpBody::MemberAdd {
            circle: b.circle(),
            device: e.id,
            name: "e".into(),
            platform: Platform::Cli,
        },
    );
    assert!(b
        .store
        .accept_member_ops(std::slice::from_ref(&self_made))
        .unwrap()
        .added_members
        .is_empty());
    assert!(b.ingest(&[self_made]).added_members.is_empty());
    assert!(!b.active().contains(&e.id));
    // For another circle: nothing.
    let other = dev("other");
    let elsewhere = other.add(&e);
    assert!(b
        .store
        .accept_member_ops(&[elsewhere])
        .unwrap()
        .added_members
        .is_empty());
}

/// An admission that was signed but not stored (the joiner did not
/// confirm) leaves nothing behind.
#[test]
fn an_unconfirmed_admission_leaves_nothing() {
    let a = dev("a");
    let b = dev("b");
    let before = a.store.max_seq(&a.id).unwrap();
    let _add = a
        .store
        .sign_member_add(&a.sk, b.id, "b", Platform::Cli)
        .unwrap();
    assert_eq!(a.store.max_seq(&a.id).unwrap(), before);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    // A later operation takes the position; committing the old signature
    // signs the admission again at the end.
    a.note("meanwhile");
    a.store.commit_member_add(&a.sk, &_add).unwrap();
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
}

#[test]
fn settings_and_peer_addresses_roundtrip() {
    let a = dev("a");
    a.store.set_setting("k", Some("v1")).unwrap();
    a.store.set_setting("k", Some("v2")).unwrap();
    assert_eq!(a.store.setting("k").unwrap().as_deref(), Some("v2"));
    a.store.set_setting("k", None).unwrap();
    assert_eq!(a.store.setting("k").unwrap(), None);
    let peer = DeviceId::from_bytes([9; 32]);
    for i in 0..(MAX_PEER_ADDRS as u64 + 4) {
        a.store
            .remember_peer_addr(&peer, &format!("10.0.0.{i}:1000"), i)
            .unwrap();
    }
    assert_eq!(a.store.peer_addrs(&peer).unwrap().len(), MAX_PEER_ADDRS);
}

#[test]
fn database_survives_reopen_and_closes_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let (circle, first);
    {
        let store = Store::open(&path, id).unwrap();
        store.ensure_circle("a", Platform::Cli).unwrap();
        circle = store.circle_id().unwrap();
        first = store.append_local(&sk, note_body("persisted")).unwrap().0;
        store.close();
        assert!(matches!(store.circle_id(), Err(Error::Shutdown)));
        store.close(); // closing twice is fine
    }
    let store = Store::open(&path, id).unwrap();
    assert_eq!(store.circle_id().unwrap(), circle);
    assert_eq!(store.active_members().unwrap().len(), 1);
    // The log continues where it stopped.
    let (op, _) = store.append_local(&sk, note_body("next")).unwrap();
    assert_eq!((op.seq, op.prev), (2, first.hash));
    assert!(op.ts > first.ts);
    store.close();
    // No handle is left: the file and its companions can be removed.
    std::fs::remove_file(&path).unwrap();
    assert!(!dir.path().join("t.db-wal").exists());
    std::fs::remove_dir(dir.path()).unwrap();
}

/// (count, bytes) of the waiting area: from the statistics and recounted.
fn pending_totals(d: &Dev) -> ((i64, i64), (i64, i64)) {
    let conn = d.store.lock().unwrap();
    let stats = conn
        .query_row(
            "SELECT n, bytes FROM pending_stats WHERE author = x''",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()
        .unwrap()
        .unwrap_or((0, 0));
    let real = conn
        .query_row(
            "SELECT COUNT(*), COALESCE(SUM(length(payload)), 0) FROM pending",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    (stats, real)
}

fn pending_of(d: &Dev, author: &DeviceId) -> i64 {
    let conn = d.store.lock().unwrap();
    conn.query_row(
        "SELECT COUNT(*) FROM pending WHERE author = ?1",
        [blob(author)],
        |r| r.get(0),
    )
    .unwrap()
}

/// Review finding B: the waiting area for operations of unknown authors is
/// bounded in bytes. When it is full, the operations of the author that
/// arrived longest ago are dropped, so it cannot be blocked for good by
/// whoever filled it first.
#[test]
fn waiting_area_is_bounded_in_bytes_and_drops_the_oldest_first() {
    let a = dev("a");
    // Operations are at most 16 KiB now: three strangers with 900 each
    // (about 14 MiB per stranger) overflow the 32 MiB area.
    const PER: u64 = 900;
    let size = crate::op::MAX_OP_BYTES - 256;
    let strangers: Vec<Dev> = (0..3).map(|i| dev(&format!("s{i}"))).collect();
    let mut stashed = 0u64;
    for (i, s) in strangers.iter().enumerate() {
        for j in 0..PER {
            // Not linkable (a predecessor nobody has): they wait.
            let op = big_op(&s.sk, 2 + j, [7; 32], size);
            let at = 1_000 * (i as u64 + 1) + j;
            let out = a.store.ingest(&[op], None, at).unwrap();
            assert!(out.is_noop());
            stashed += out.stashed_bytes;
            if j % 100 == 0 || j == PER - 1 {
                let (stats, real) = pending_totals(&a);
                assert_eq!(stats, real, "statistics follow the table");
                assert!(real.1 <= MAX_PENDING_BYTES, "{} bytes waiting", real.1);
            }
        }
    }
    assert!(
        stashed > MAX_PENDING_BYTES as u64,
        "every new one was taken"
    );
    // The oldest were dropped, the newest are kept.
    assert_eq!(pending_of(&a, &strangers[0].id), 0);
    assert_eq!(pending_of(&a, &strangers[2].id), PER as i64);
    // The same operation again is not counted twice.
    let again = big_op(&strangers[2].sk, 2 + PER - 1, [7; 32], size);
    let out = a.store.ingest(&[again], None, 5_000).unwrap();
    assert_eq!(out.stashed_bytes, 0);
}

/// The statistics stay right across a reopen and when waiting operations
/// are committed.
#[test]
fn waiting_area_statistics_follow_commits_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let path = dir.path().join("db.sqlite");
    let a = Dev {
        store: Store::open(&path, id).unwrap(),
        sk,
        id,
    };
    a.store.ensure_circle("a", Platform::Cli).unwrap();
    let stranger = dev("stranger");
    let ops: Vec<Op> = (0..6).map(|i| stranger.note(&format!("t{i}"))).collect();
    // Without the first one, the others wait.
    let out = a.ingest(&ops[1..]);
    assert!(out.stashed_bytes > 0);
    let (stats, real) = pending_totals(&a);
    assert_eq!(stats, real);
    assert_eq!(real.0, 5);
    a.store.close();
    let a = Dev {
        store: Store::open(&path, id).unwrap(),
        sk: a.sk,
        id,
    };
    let (stats, real) = pending_totals(&a);
    assert_eq!(stats, real);
    assert_eq!(real.0, 5);
    // The first one arrives: the waiting operations are committed and
    // leave the area.
    a.ingest(&ops[..1]);
    assert_eq!(a.notes().len(), 6);
    let (stats, real) = pending_totals(&a);
    assert_eq!(stats, (0, 0));
    assert_eq!(real, (0, 0));
}

// ---------------------------------------------------------------- stored paths

#[test]
fn kept_files_are_stored_relative_to_the_data_directory() {
    let root = std::env::temp_dir().join("fb-codec").join("data");
    let codec = PathCodec::new(root.clone());
    let inside = root
        .join("files")
        .join("received")
        .join("ab-1")
        .join("照片.jpg");
    let text = codec.encode(&inside).unwrap();
    assert_eq!(text, "files/received/ab-1/照片.jpg");
    assert_eq!(codec.decode(&text), Some(inside.clone()));
    // The same text resolves under a moved data directory.
    let moved = PathCodec::new(std::env::temp_dir().join("elsewhere"));
    assert_eq!(
        moved.decode(&text),
        Some(
            std::env::temp_dir()
                .join("elsewhere")
                .join("files/received/ab-1/照片.jpg")
        )
    );
    // Outside `files/` (or the data directory) stays absolute.
    for outside in [
        root.join("identity.key"),
        root.join("files"),
        std::env::temp_dir().join("desktop").join("a.txt"),
        root.join("files").join("..").join("identity.key"),
    ] {
        let text = codec.encode(&outside).unwrap();
        assert!(Path::new(&text).is_absolute(), "{outside:?} -> {text}");
        assert_eq!(codec.decode(&text), Some(outside));
    }
    // Malformed relative text never leaves the data directory.
    for bad in [
        "",
        "files",
        "identity.key",
        "files/../identity.key",
        "files/./x",
        "files//x",
        "files/a\\..\\..\\x",
        "files/C:x",
        "other/x",
        "../files/x",
    ] {
        assert_eq!(codec.decode(bad), None, "{bad:?}");
    }
}

/// A database with another layout is refused, with a message that says
/// what to do.
#[test]
fn other_layouts_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ferrybeam.db");
    let id = DeviceId::from(SecretKey::generate().public());
    {
        let store = Store::open(&path, id).unwrap();
        store.ensure_circle("a", Platform::Cli).unwrap();
        store.close();
    }
    assert!(Store::open(&path, id).is_ok());
    for other in [1, 99] {
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", other).unwrap();
        }
        match Store::open(&path, id) {
            Err(Error::Storage(message)) => assert!(message.contains("delete the data directory")),
            result => panic!("layout {other}: {result:?}"),
        }
    }
}

// ---------------------------------------------------------------- messages
//
// `docs/p2p-design.md` 14.1 lists eight properties; the tests below that
// cover one say so in their name (`p1_` ... `p8_`). The end-to-end tests in
// `tests/messages.rs` cover them again over real connections.

use super::msgs::{MAX_RETRACTS_PER_SENDER, RETRACT_TTL_MS};
use crate::msg::{Msg, MsgBody};
use crate::types::{DeliveryState, Scope, SendTo};

impl Dev {
    /// Sends a text (through the store, as `Node::send_text` does).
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

    /// Takes in messages that came on a direct connection with `via`
    /// (`None`: from the mailbox) and returns the answers.
    fn hear(&self, msgs: &[Msg], via: Option<DeviceId>) -> Vec<Verdict> {
        self.store
            .receive_msgs(msgs, via, now())
            .unwrap()
            .verdicts
            .into_iter()
            .map(|(_, v)| v)
            .collect()
    }

    fn says(&self, scope: Scope) -> Vec<String> {
        self.store
            .timeline(&scope, None, 500)
            .unwrap()
            .into_iter()
            .rev()
            .filter_map(|i| match i.content {
                ItemContent::Text { text } => Some(text),
                _ => None,
            })
            .collect()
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

    /// Signs a message by hand (what a device that does not follow the
    /// rules can send).
    fn forge_msg(&self, circle: CircleId, stamp: u64, to: Vec<DeviceId>, body: MsgBody) -> Msg {
        let mut to = to;
        to.sort();
        Msg::create(&self.sk, circle, stamp, to, false, body).unwrap()
    }
}

/// Three devices in one circle, with each other's logs.
fn trio() -> (Dev, Dev, Dev) {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    // Each tells its name (pairing names it "joiner").
    for (d, name) in [(&a, "a"), (&b, "b"), (&c, "c")] {
        d.note(name);
    }
    sync_all(&[&a, &b, &c]);
    (a, b, c)
}

#[test]
fn sending_needs_somebody_to_send_to() {
    let a = dev("a");
    // Alone: nobody to send to (`docs/p2p-design.md` 15, item 5).
    assert!(matches!(
        a.store.send_msgs(
            &a.sk,
            &SendTo::All,
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::NoRecipients)
    ));
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let text = || vec![(MsgBody::Text { text: "x".into() }, None)];
    // Only this device named: nobody.
    assert!(matches!(
        a.store
            .send_msgs(&a.sk, &SendTo::Devices(vec![a.id]), text()),
        Err(Error::NoRecipients)
    ));
    // A device that is not a member.
    assert!(matches!(
        a.store
            .send_msgs(&a.sk, &SendTo::Devices(vec![dev("x").id]), text()),
        Err(Error::NotMember)
    ));
    // Duplicates and this device itself are dropped.
    let msg = a
        .store
        .send_msgs(&a.sk, &SendTo::Devices(vec![b.id, a.id, b.id]), text())
        .unwrap()
        .remove(0);
    assert_eq!(msg.recipients, vec![b.id]);
    assert!(!msg.to_all);
}

/// "All devices" is the members at the moment of sending; a device that
/// joins later is not on the list.
#[test]
fn to_all_means_the_members_at_that_moment() {
    let (a, b, c) = trio();
    let first = a.say(SendTo::All, "before d");
    let mut expected = vec![b.id, c.id];
    expected.sort();
    assert_eq!(first.recipients, expected);
    assert!(first.to_all);
    let d = dev("d");
    d.join(&a);
    let second = a.say(SendTo::All, "after d");
    assert!(second.recipients.contains(&d.id));
    assert!(!first.recipients.contains(&d.id));
    // Both ends know the message by the same id, and stamps grow.
    assert_eq!(
        b.hear(std::slice::from_ref(&first), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(b.store.item(&first.id()).unwrap().unwrap().id, first.id());
    assert!(second.stamp > first.stamp);
}

/// Property 1: only messages with a valid signature, from a member, for
/// this device, of this circle are kept; on a direct connection the author
/// has to be the device at the other end.
#[test]
fn p1_only_what_is_meant_for_this_device_is_kept() {
    let (a, b, c) = trio();
    let circle = a.circle();
    // For c only: b refuses it.
    let to_c = a.say(SendTo::Devices(vec![c.id]), "for c");
    assert_eq!(
        b.hear(std::slice::from_ref(&to_c), Some(a.id)),
        vec![Verdict::Refused]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&to_c), None),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(&to_c.id()));
    // From a, but brought by c (no device passes on another's messages).
    let to_b = a.say(SendTo::Devices(vec![b.id]), "for b");
    assert_eq!(
        b.hear(std::slice::from_ref(&to_b), Some(c.id)),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(&to_b.id()));
    // The mailbox has no such check: signature and membership decide.
    assert_eq!(
        b.hear(std::slice::from_ref(&to_b), None),
        vec![Verdict::Received]
    );
    assert!(b.holds(&to_b.id()));
    // From a device that is not a member (and was never removed: it may
    // be a member this device has not heard of yet): not taken, and not
    // answered, so a real member would send it again later.
    let x = dev("x");
    let stranger = x.forge_msg(circle, 5, vec![b.id], MsgBody::Text { text: "hi".into() });
    assert_eq!(
        b.hear(std::slice::from_ref(&stranger), Some(x.id)),
        vec![Verdict::Later]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&stranger), None),
        vec![Verdict::Later]
    );
    assert!(!b.holds(&stranger.id()));
    // "From" this device itself.
    let own = b.forge_msg(circle, 6, vec![a.id], MsgBody::Text { text: "me".into() });
    assert_eq!(b.hear(&[own], None), vec![Verdict::Refused]);
    // A tampered signature does not even get this far.
    let mut bad = a.say(SendTo::Devices(vec![b.id]), "x").to_signed();
    bad.signature[1] ^= 1;
    assert!(Msg::verify(&bad).is_err());
    assert_eq!(b.says(Scope::Everything), vec!["for b"]);
}

/// Property 8: a message is bound to the circle it was sent in.
#[test]
fn p8_a_message_replayed_in_another_circle_does_nothing() {
    let (a, b, _c) = trio();
    let old = a.say(SendTo::Devices(vec![b.id]), "old circle");
    // a and b end up in another circle together.
    let e = dev("e");
    b.store.reset_to_solo(None).unwrap();
    a.store.reset_to_solo(None).unwrap();
    b.join(&e);
    a.join(&e);
    sync_all(&[&a, &b, &e]);
    assert!(b.active().contains(&a.id));
    // The old message is replayed to b: it belongs to the other circle.
    assert_eq!(
        b.hear(std::slice::from_ref(&old), Some(a.id)),
        vec![Verdict::Refused]
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&old), None),
        vec![Verdict::Refused]
    );
    assert!(!b.holds(&old.id()));
    // A message of the new circle goes through.
    let new = a.say(SendTo::Devices(vec![b.id]), "new circle");
    assert_eq!(new.circle, e.circle());
    assert_eq!(b.hear(&[new], Some(a.id)), vec![Verdict::Received]);
}

/// Messages a device held when it changed circles stay; what was not
/// delivered is cancelled.
#[test]
fn changing_circles_keeps_messages_and_cancels_deliveries() {
    let (a, b, c) = trio();
    let got = b.say(SendTo::Devices(vec![a.id]), "to a");
    a.hear(std::slice::from_ref(&got), Some(b.id));
    let mine = a.say(SendTo::All, "to everybody");
    a.store
        .apply_acks(&b.id, &[(mine.id(), proto::MsgAckState::Received)])
        .unwrap();
    assert_eq!(a.delivery(&mine, &b.id), DeliveryState::Delivered);
    assert_eq!(a.delivery(&mine, &c.id), DeliveryState::Waiting);
    let cancelled = a.store.reset_to_solo(None).unwrap();
    assert_eq!(cancelled, vec![mine.id()]);
    assert_eq!(
        a.delivery(&mine, &b.id),
        DeliveryState::Delivered,
        "delivered stays"
    );
    assert_eq!(a.delivery(&mine, &c.id), DeliveryState::Cancelled);
    assert!(a.store.outgoing_to(&c.id).unwrap().is_empty());
    assert_eq!(a.says(Scope::Everything), vec!["to a", "to everybody"]);
    // The names of the old circle are still known.
    let item = a.store.item(&got.id()).unwrap().unwrap();
    assert_eq!(item.author_name, "b");
    assert_eq!(item.recipients[0].name, "a");
}

/// Properties 2 and 7: once a device knows another was removed, nothing
/// more goes to it (undelivered messages are cancelled) and nothing it
/// sends is taken in.
#[test]
fn p2_p7_a_removed_device_gets_nothing_and_is_not_heard() {
    let (a, b, c) = trio();
    let to_c = a.say(SendTo::All, "before");
    let early = c.say(SendTo::Devices(vec![a.id]), "c wrote this before");
    a.remove(&c.id);
    assert_eq!(a.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    assert_eq!(a.delivery(&to_c, &b.id), DeliveryState::Waiting);
    assert!(a.store.outgoing_to(&c.id).unwrap().is_empty());
    // New messages to all do not name it.
    assert_eq!(a.say(SendTo::All, "after").recipients, vec![b.id]);
    assert!(matches!(
        a.store.send_msgs(
            &a.sk,
            &SendTo::Devices(vec![c.id]),
            vec![(MsgBody::Text { text: "x".into() }, None)]
        ),
        Err(Error::NotMember)
    ));
    // What c sends (before or after) is not taken in, directly or by mail.
    let late = c.say(SendTo::Devices(vec![a.id]), "c after");
    for msg in [early, late] {
        assert_eq!(
            a.hear(std::slice::from_ref(&msg), Some(c.id)),
            vec![Verdict::Refused]
        );
        assert_eq!(
            a.hear(std::slice::from_ref(&msg), None),
            vec![Verdict::Refused]
        );
        assert!(!a.holds(&msg.id()));
    }
    // Nor are its retractions or answers.
    let r = c.forge_msg(
        a.circle(),
        u64::MAX >> 2,
        vec![a.id],
        MsgBody::Retract { target: to_c.id() },
    );
    assert_eq!(a.hear(&[r], None), vec![Verdict::Refused]);
    assert!(a.holds(&to_c.id()));
    let changed = a
        .store
        .apply_acks(&c.id, &[(to_c.id(), proto::MsgAckState::Received)])
        .unwrap();
    assert!(changed.is_empty());
    assert_eq!(a.delivery(&to_c, &c.id), DeliveryState::Cancelled);
    // b, who has not learned of the removal yet, still hears c.
    let to_b = c.say(SendTo::Devices(vec![b.id]), "for b");
    assert_eq!(b.hear(&[to_b], Some(c.id)), vec![Verdict::Received]);
}

/// The state of a delivery only moves forward.
#[test]
fn deliveries_only_move_forward() {
    let (a, b, c) = trio();
    let text = a.say(SendTo::All, "t");
    let ack =
        |who: &Dev, msg: &Msg, state| a.store.apply_acks(&who.id, &[(msg.id(), state)]).unwrap();
    use proto::MsgAckState::*;
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Waiting);
    assert_eq!(
        a.store.mark_mailed(&b.id, &[text.stamp]).unwrap(),
        vec![text.id()]
    );
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Sent);
    assert_eq!(ack(&b, &text, Received), vec![text.id()]);
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Delivered);
    // Not back to mailed, not on to fetched (it is no file), not refused.
    assert!(a
        .store
        .mark_mailed(&b.id, &[text.stamp])
        .unwrap()
        .is_empty());
    assert!(ack(&b, &text, FileDone).is_empty());
    assert!(ack(&b, &text, Refused).is_empty());
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Delivered);
    // Only a recipient's own answer counts: b cannot answer for c.
    assert!(a
        .store
        .apply_acks(&b.id, &[(ItemId::new(a.id, text.stamp), Received)])
        .unwrap()
        .is_empty());
    assert_eq!(a.delivery(&text, &c.id), DeliveryState::Waiting);
    // Answers about messages of others do nothing.
    let other = b.say(SendTo::Devices(vec![c.id]), "b to c");
    assert!(a
        .store
        .apply_acks(&c.id, &[(other.id(), Received)])
        .unwrap()
        .is_empty());
    // A file goes on to fetched.
    let source = LocalSource {
        path: PathBuf::from(if cfg!(windows) {
            "C:\\data\\f.bin"
        } else {
            "/data/f.bin"
        }),
        size: 3,
        mtime_ns: 1,
    };
    let file = a
        .store
        .send_msgs(
            &a.sk,
            &SendTo::Devices(vec![b.id]),
            vec![(
                MsgBody::File {
                    name: "f.bin".into(),
                    size: 3,
                    mime: "application/octet-stream".into(),
                    batch_id: None,
                    rel_path: None,
                    blake3: [7; 32],
                },
                Some(source),
            )],
        )
        .unwrap()
        .remove(0);
    assert_eq!(
        a.store.file(&file.id()).unwrap().unwrap().state,
        FileState::Local
    );
    // A file's entry acknowledged: still on its way to the user.
    assert_eq!(ack(&b, &file, Received), vec![file.id()]);
    assert_eq!(a.delivery(&file, &b.id), DeliveryState::Sent);
    assert_eq!(ack(&b, &file, FileDone), vec![file.id()]);
    assert_eq!(a.delivery(&file, &b.id), DeliveryState::Delivered);
    assert!(ack(&b, &file, Received).is_empty(), "no step back");
    // Refused is final; expiring touches only what still waits.
    let refused = a.say(SendTo::Devices(vec![c.id]), "r");
    assert_eq!(ack(&c, &refused, Refused), vec![refused.id()]);
    assert!(ack(&c, &refused, Received).is_empty());
    let mailed = a.say(SendTo::Devices(vec![c.id]), "m");
    a.store.mark_mailed(&c.id, &[mailed.stamp]).unwrap();
    let waiting = a.say(SendTo::Devices(vec![c.id]), "w");
    let expired = a
        .store
        .expire_deliveries(now() + 1000, std::time::Duration::from_millis(1))
        .unwrap();
    assert!(expired.contains(&waiting.id()) && expired.contains(&text.id()));
    assert_eq!(a.delivery(&waiting, &c.id), DeliveryState::Expired);
    assert_eq!(
        a.delivery(&mailed, &c.id),
        DeliveryState::Sent,
        "mailed never expires"
    );
    assert_eq!(a.delivery(&refused, &c.id), DeliveryState::Refused);
    // Expired is final too.
    assert!(ack(&c, &waiting, Received).is_empty());
    assert!(!a.store.any_waiting(&[waiting.id(), mailed.id()]).unwrap());
}

/// Property 5: a message deleted here stays deleted, however often (and
/// by whatever way) it arrives again.
#[test]
fn p5_a_deleted_message_does_not_come_back() {
    let (a, b, _c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id]), "once");
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    b.store.delete_msg(&msg.id()).unwrap();
    assert!(!b.holds(&msg.id()));
    assert!(b.store.is_gone(&msg.id()).unwrap());
    // Again directly, again from the mailbox, twice in one batch: answered
    // as received (the sender is done) but not stored.
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        b.hear(&[msg.clone(), msg.clone()], None),
        vec![Verdict::Received, Verdict::Received]
    );
    assert!(!b.holds(&msg.id()));
    assert!(b.says(Scope::Everything).is_empty());
    assert!(matches!(
        b.store.delete_msg(&msg.id()),
        Err(Error::NotFound(_))
    ));
    // The author deletes its own copy: undelivered deliveries go with it.
    let unsent = a.say(SendTo::All, "never sent");
    a.store.delete_msg(&unsent.id()).unwrap();
    assert!(a
        .store
        .outgoing_to(&b.id)
        .unwrap()
        .iter()
        .all(|m| m.id() != unsent.id()));
    assert!(!a.store.any_waiting(&[unsent.id()]).unwrap());
}

/// A message held twice under one id with different content: the second is
/// refused and changes nothing.
#[test]
fn a_different_message_under_a_known_id_is_refused() {
    let (a, b, _c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id]), "first");
    b.hear(std::slice::from_ref(&msg), Some(a.id));
    let rival = a.forge_msg(
        a.circle(),
        msg.stamp,
        vec![b.id],
        MsgBody::Text {
            text: "second".into(),
        },
    );
    assert_eq!(b.hear(&[rival], Some(a.id)), vec![Verdict::Refused]);
    assert_eq!(b.hear(&[msg], Some(a.id)), vec![Verdict::Received]);
    assert_eq!(b.says(Scope::Everything), vec!["first"]);
}

/// "Delete from every device", and retractions arriving in every order.
#[test]
fn retractions_take_effect_in_any_order() {
    let (a, b, c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id, c.id]), "withdraw me");
    b.hear(std::slice::from_ref(&msg), Some(a.id));
    // b deletes it everywhere: the retraction goes to a and c.
    let (_, retract) = b.store.delete_everywhere(&b.sk, &msg.id()).unwrap();
    let retract = retract.expect("others to tell");
    let mut others = vec![a.id, c.id];
    others.sort();
    assert_eq!(retract.recipients, others);
    assert!(!b.holds(&msg.id()));
    // It is not shown anywhere.
    assert!(b.says(Scope::Everything).is_empty());
    // a holds the message: it goes, and so do its undelivered deliveries.
    assert_eq!(
        a.hear(std::slice::from_ref(&retract), Some(b.id)),
        vec![Verdict::Received]
    );
    assert!(!a.holds(&msg.id()));
    assert!(a.store.outgoing_to(&c.id).unwrap().is_empty());
    // c gets the retraction before the message: it is kept, and the message
    // never appears.
    assert_eq!(
        c.hear(std::slice::from_ref(&retract), None),
        vec![Verdict::Received]
    );
    assert_eq!(c.store.saved_retracts().unwrap(), 1);
    assert_eq!(
        c.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(!c.holds(&msg.id()));
    assert_eq!(c.store.saved_retracts().unwrap(), 0);
    assert!(c.store.is_gone(&msg.id()).unwrap());
    // Duplicates of either change nothing.
    assert_eq!(
        c.hear(&[retract.clone(), msg.clone()], None),
        vec![Verdict::Received; 2]
    );
    assert!(!c.holds(&msg.id()));
    assert_eq!(c.store.saved_retracts().unwrap(), 0);
    // A retraction of something deleted here already does nothing either.
    assert_eq!(a.hear(&[retract], Some(b.id)), vec![Verdict::Received]);
}

/// Property 6: only a party to a message can withdraw it.
#[test]
fn p6_a_retraction_by_somebody_else_does_nothing() {
    let (a, b, c) = trio();
    let private = a.say(SendTo::Devices(vec![b.id]), "a and b only");
    b.hear(std::slice::from_ref(&private), Some(a.id));
    // c (a member, but not a party) tries to withdraw it from b.
    let r = c.forge_msg(
        c.circle(),
        1 << 40,
        vec![b.id],
        MsgBody::Retract {
            target: private.id(),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&r), Some(c.id)),
        vec![Verdict::Received]
    );
    assert!(b.holds(&private.id()));
    // The same retraction arriving first is kept, but does not stop the
    // message.
    let later = a.say(SendTo::Devices(vec![b.id]), "later");
    // (A retraction is written after its target: its stamp is later.)
    let r2 = c.forge_msg(
        c.circle(),
        later.stamp + 1,
        vec![b.id],
        MsgBody::Retract { target: later.id() },
    );
    b.hear(&[r2], None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    b.hear(std::slice::from_ref(&later), Some(a.id));
    assert!(b.holds(&later.id()));
    // c cannot use "delete everywhere" on what it does not hold.
    assert!(matches!(
        c.store.delete_everywhere(&c.sk, &private.id()),
        Err(Error::NotFound(_))
    ));
    // The recipient can withdraw the author's message from the author.
    let (_, r) = b.store.delete_everywhere(&b.sk, &private.id()).unwrap();
    assert_eq!(a.hear(&[r.unwrap()], Some(b.id)), vec![Verdict::Received]);
    assert!(!a.holds(&private.id()));
}

/// Retractions kept for messages that did not arrive are limited per
/// sender (oldest dropped) and in age.
#[test]
fn saved_retractions_are_bounded() {
    let (a, b, _c) = trio();
    let circle = a.circle();
    let r = |i: u64| {
        a.forge_msg(
            circle,
            1_000 + i,
            vec![b.id],
            MsgBody::Retract {
                target: ItemId::new(a.id, 10_000_000 + i),
            },
        )
    };
    let n = MAX_RETRACTS_PER_SENDER as u64 + 10;
    let batch: Vec<Msg> = (0..n).map(r).collect();
    for chunk in batch.chunks(500) {
        b.hear(chunk, None);
    }
    assert_eq!(
        b.store.saved_retracts().unwrap(),
        MAX_RETRACTS_PER_SENDER as u64
    );
    // The oldest were dropped (they arrived first; same millisecond is
    // possible, so only the count is certain), and age ends the rest.
    b.store.prune_retracts(now() + RETRACT_TTL_MS + 1).unwrap();
    assert_eq!(b.store.saved_retracts().unwrap(), 0);
}

/// The timeline in its three scopes, paged newest first, and the
/// conversation list.
#[test]
fn timeline_scopes_and_conversations() {
    let (a, b, c) = trio();
    let ids: Vec<ItemId> = (0..25)
        .map(|i| a.say(SendTo::Devices(vec![b.id]), &format!("m{i:02}")).id())
        .collect();
    let page1 = a.store.timeline(&Scope::Everything, None, 10).unwrap();
    assert_eq!(page1.len(), 10);
    assert_eq!(page1[0].id, ids[24]);
    let page2 = a
        .store
        .timeline(&Scope::Everything, Some(&page1[9].id), 10)
        .unwrap();
    assert_eq!(page2[0].id, ids[14]);
    let page3 = a
        .store
        .timeline(&Scope::Everything, Some(&page2[9].id), 10)
        .unwrap();
    assert_eq!(page3.len(), 5);
    assert!(a
        .store
        .timeline(&Scope::Everything, Some(&page3[4].id), 10)
        .unwrap()
        .is_empty());
    assert!(page1
        .iter()
        .all(|i| i.is_mine && i.author_name == "a" && !i.to_all));
    assert!(matches!(
        a.store
            .timeline(&Scope::Everything, Some(&ItemId::new(a.id, 9999)), 10),
        Err(Error::NotFound(_))
    ));
    // Recipients and deliveries come with each item.
    let item = &page1[0];
    assert_eq!(item.recipients.len(), 1);
    assert_eq!(item.recipients[0].device, b.id);
    assert_eq!(item.recipients[0].name, "b");
    assert!(!item.recipients[0].is_self);
    assert_eq!(item.deliveries.len(), 1);
    assert_eq!(item.deliveries[0].state, DeliveryState::Waiting);

    let to_all = a.say(SendTo::All, "everybody");
    // Gamma has seen it (its clock follows), so its reply sorts after.
    c.hear(std::slice::from_ref(&to_all), Some(a.id));
    let from_c = c.say(SendTo::Devices(vec![a.id]), "c to a");
    a.hear(std::slice::from_ref(&from_c), Some(c.id));
    assert_eq!(a.says(Scope::All), vec!["everybody"]);
    assert_eq!(a.says(Scope::With(c.id)), vec!["c to a"]);
    assert_eq!(a.says(Scope::With(b.id)).len(), 25);
    assert_eq!(a.says(Scope::Everything).len(), 27);
    let received = a.store.item(&from_c.id()).unwrap().unwrap();
    assert!(!received.is_mine && received.deliveries.is_empty());
    assert!(received.recipients[0].is_self);
    // Conversations: "all devices" (two other members), then c and b, most
    // recent first.
    let list = a.store.conversations().unwrap();
    let scopes: Vec<Scope> = list.iter().map(|c| c.scope).collect();
    assert_eq!(
        scopes,
        vec![Scope::With(c.id), Scope::All, Scope::With(b.id)]
    );
    assert_eq!(list[0].last.as_ref().unwrap().id, from_c.id());
    assert_eq!(list[1].last.as_ref().unwrap().id, to_all.id());
    assert!(list.iter().all(|c| c.is_member));
    assert_eq!(list[2].name, "b");
    // A device that left keeps its conversation, marked as not a member;
    // with one other member "all devices" stays while it has messages.
    a.remove(&c.id);
    let list = a.store.conversations().unwrap();
    let gone = list.iter().find(|x| x.scope == Scope::With(c.id)).unwrap();
    assert!(!gone.is_member);
    assert_eq!(gone.name, "c");
    assert_eq!(gone.platform, Some(Platform::Cli), "kept after the removal");
    assert!(list.iter().any(|x| x.scope == Scope::All));
}

/// Receiving a message moves the clock: a reply sorts after it.
#[test]
fn a_reply_sorts_after_what_it_answers() {
    let (a, b, _c) = trio();
    // a's clock runs ahead (as if its clock were a few seconds fast).
    let ahead = a.forge_msg(
        a.circle(),
        hlc::compose(now() + 5_000, 0),
        vec![b.id],
        MsgBody::Text { text: "q".into() },
    );
    b.hear(std::slice::from_ref(&ahead), Some(a.id));
    let reply = b.say(SendTo::Devices(vec![a.id]), "a");
    assert!(reply.stamp > ahead.stamp);
    assert_eq!(b.says(Scope::Everything), vec!["q", "a"]);
}

/// A file message's recipients are what serving it checks.
#[test]
fn file_recipients_are_known_to_every_party() {
    let (a, b, c) = trio();
    let file = a
        .store
        .send_msgs(
            &a.sk,
            &SendTo::Devices(vec![b.id, c.id]),
            vec![(
                MsgBody::File {
                    name: "f".into(),
                    size: 1,
                    mime: String::new(),
                    batch_id: None,
                    rel_path: None,
                    blake3: [1; 32],
                },
                None,
            )],
        )
        .unwrap()
        .remove(0);
    let out = b
        .store
        .receive_msgs(std::slice::from_ref(&file), Some(a.id), now())
        .unwrap();
    assert_eq!(out.files, vec![file.id()]);
    assert_eq!(
        b.store.file(&file.id()).unwrap().unwrap().state,
        FileState::Remote
    );
    assert_eq!(
        b.store.file_meta(&file.id()).unwrap().unwrap().blake3,
        Some([1; 32])
    );
    let mut both = vec![b.id, c.id];
    both.sort();
    assert_eq!(b.store.file_recipients(&file.id()).unwrap(), Some(both));
    assert_eq!(
        c.store.file_recipients(&file.id()).unwrap(),
        None,
        "not held"
    );
    b.store
        .set_file_state(&file.id(), FileState::Downloading, None, None)
        .unwrap();
    assert_eq!(b.store.active_files().unwrap(), vec![file.id()]);
    b.store
        .set_relay_choice(&file.id(), RelayChoice::Wait)
        .unwrap();
    assert_eq!(
        b.store.file(&file.id()).unwrap().unwrap().relay_choice,
        RelayChoice::Wait
    );
    // Deleted here: no longer listed as an active download.
    b.store.delete_msg(&file.id()).unwrap();
    assert!(b.store.active_files().unwrap().is_empty());
    assert_eq!(b.store.file_recipients(&file.id()).unwrap(), None);
}

// ---------------------------------------------------------------- review fixes
//
// `docs/p2p-design.md` 18: one test (at least) per finding that was fixed.

/// A message of `sk` signed by hand from raw fields (bodies `Msg::create`
/// refuses to build).
fn raw_msg(
    sk: &SecretKey,
    circle: CircleId,
    stamp: u64,
    to: &[DeviceId],
    body: Option<proto::msg_payload::Body>,
) -> proto::SignedMsg {
    use prost::Message;
    let mut to = to.to_vec();
    to.sort();
    let payload = proto::MsgPayload {
        circle_id: circle.as_bytes().to_vec(),
        author: sk.public().as_bytes().to_vec(),
        stamp,
        recipients: to.iter().map(|d| d.as_bytes().to_vec()).collect(),
        to_all: false,
        body,
    }
    .encode_to_vec();
    let mut input = crate::msg::MSG_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    proto::SignedMsg { payload, signature }
}

/// M1: a text over 1 MiB, or a file entry over a field limit, is malformed
/// and refused before it gets anywhere; a body of a kind this version does
/// not know is acknowledged and not kept (nothing invisible piles up).
#[test]
fn m1_oversized_bodies_are_refused_and_unknown_ones_not_kept() {
    let (a, b, c) = trio();
    let circle = b.circle();
    let long = raw_msg(
        &c.sk,
        circle,
        hlc::compose(now(), 0),
        &[b.id],
        Some(proto::msg_payload::Body::Text(proto::TextBody {
            text: "x".repeat(crate::msg::MAX_TEXT_BYTES + 100),
        })),
    );
    assert!(matches!(Msg::verify(&long), Err(Error::Protocol(_))));
    let unknown = Msg::verify(&raw_msg(
        &c.sk,
        circle,
        hlc::compose(now(), 1),
        &[b.id],
        None,
    ))
    .unwrap();
    assert_eq!(unknown.body, MsgBody::Unknown);
    let before = b.store.msg_count().unwrap();
    for via in [Some(c.id), None] {
        assert_eq!(
            b.hear(std::slice::from_ref(&unknown), via),
            vec![Verdict::Received]
        );
    }
    assert_eq!(b.store.msg_count().unwrap(), before, "not kept");
    let out = b
        .store
        .receive_msgs(std::slice::from_ref(&unknown), None, now())
        .unwrap();
    assert_eq!(out.accepted, 0, "nothing new");
    let _ = a;
}

/// L3: made-up recipients do not become conversations, and have no name.
#[test]
fn l3_made_up_recipients_make_no_conversations() {
    let (a, b, c) = trio();
    let mut to: Vec<DeviceId> = (0..20)
        .map(|_| DeviceId::from(SecretKey::generate().public()))
        .collect();
    to.push(b.id);
    let msg = c.forge_msg(
        c.circle(),
        hlc::compose(now(), 0),
        to,
        MsgBody::Text {
            text: "spam".into(),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&msg), Some(c.id)),
        vec![Verdict::Received]
    );
    let list = b.store.conversations().unwrap();
    // "All devices", a and c only.
    assert_eq!(
        list.len(),
        3,
        "{:?}",
        list.iter().map(|c| c.scope).collect::<Vec<_>>()
    );
    let item = b.store.item(&msg.id()).unwrap().unwrap();
    assert_eq!(item.recipients.len(), 21, "the list is shown as it is");
    let unknown: Vec<_> = item.recipients.iter().filter(|r| !r.is_self).collect();
    assert!(unknown
        .iter()
        .all(|r| r.name.is_empty() && r.platform.is_none()));
    let _ = a;
}

/// L4: a retraction of a message "from the future" (its stamp later than
/// the retraction's own, beyond a small margin) is not kept: predicted ids
/// cannot be blocked ahead. An honest retraction that came first still is.
#[test]
fn l4_retractions_of_future_messages_are_not_kept() {
    let (a, b, c) = trio();
    let circle = b.circle();
    let ahead = hlc::compose(now() + 10_000, 0);
    let early = c.forge_msg(
        circle,
        hlc::compose(now(), 0),
        vec![b.id],
        MsgBody::Retract {
            target: ItemId::new(a.id, ahead),
        },
    );
    assert_eq!(
        b.hear(std::slice::from_ref(&early), Some(c.id)),
        vec![Verdict::Received]
    );
    assert_eq!(b.store.saved_retracts().unwrap(), 0, "dropped");
    // The honest case: c saw the message, withdraws it, b gets the
    // retraction first.
    let msg = a.say(SendTo::Devices(vec![b.id, c.id]), "seen by c");
    c.hear(std::slice::from_ref(&msg), Some(a.id));
    let (_, r) = c.store.delete_everywhere(&c.sk, &msg.id()).unwrap();
    let r = r.unwrap();
    assert!(r.stamp > msg.stamp);
    b.hear(std::slice::from_ref(&r), None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    b.hear(std::slice::from_ref(&msg), Some(a.id));
    assert!(!b.holds(&msg.id()));
}

/// H6: what is still owed to a recipient is known at the moment of
/// writing to the connection (the session checks it before each frame).
#[test]
fn h6_what_is_owed_follows_deletion_and_answers() {
    let (a, b, _c) = trio();
    let msg = a.say(SendTo::Devices(vec![b.id]), "x");
    assert!(a.store.owes(&b.id, msg.stamp).unwrap());
    a.store.mark_mailed(&b.id, &[msg.stamp]).unwrap();
    assert!(
        a.store.owes(&b.id, msg.stamp).unwrap(),
        "mailed: sent again to confirm"
    );
    a.store
        .apply_acks(&b.id, &[(msg.id(), proto::MsgAckState::Received)])
        .unwrap();
    assert!(!a.store.owes(&b.id, msg.stamp).unwrap());
    let other = a.say(SendTo::Devices(vec![b.id]), "y");
    a.store.delete_msg(&other.id()).unwrap();
    assert!(!a.store.owes(&b.id, other.stamp).unwrap());
}

/// H1: a retraction kept for later acts only while its sender is a member,
/// and the retractions of a device that is out for good are dropped.
#[test]
fn h1_kept_retractions_of_a_removed_party_do_nothing() {
    let (a, b, c) = trio();
    let circle = b.circle();
    let old = a.say(SendTo::All, "written before anybody knew");
    let r = c.forge_msg(
        circle,
        old.stamp + 1,
        vec![a.id, b.id],
        MsgBody::Retract { target: old.id() },
    );
    b.hear(std::slice::from_ref(&r), None);
    assert_eq!(b.store.saved_retracts().unwrap(), 1);
    b.remove(&c.id);
    assert_eq!(b.store.saved_retracts().unwrap(), 0, "dropped with c");
    assert_eq!(
        b.hear(std::slice::from_ref(&old), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(b.holds(&old.id()));
}

/// B3: the ledger takes no operation over 16 KiB.
#[test]
fn b3_large_operations_are_refused() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync_all(&[&a, &b]);
    let (seq, prev) = a.tip(&b.id);
    let fits = big_op(&b.sk, seq + 1, prev, crate::op::MAX_OP_BYTES - 256);
    assert!(fits.payload.len() <= crate::op::MAX_OP_BYTES);
    assert_eq!(a.ingest(std::slice::from_ref(&fits)).applied.len(), 1);
    // One byte more than the limit: refused before anything else.
    use prost::Message;
    let mut payload = proto::OpPayload {
        author: b.sk.public().as_bytes().to_vec(),
        seq: seq + 2,
        timestamp: 1,
        prev: [1; 32].to_vec(),
        body: None,
    }
    .encode_to_vec();
    payload.resize(crate::op::MAX_OP_BYTES + 1, 0);
    let signed = proto::SignedOp {
        payload,
        signature: vec![0; 64],
    };
    assert!(matches!(Op::verify(&signed), Err(Error::Protocol(_))));
}
