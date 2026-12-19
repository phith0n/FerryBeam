//! Unit tests of the operation log: hash chains, merging, membership.
//!
//! The membership rules themselves are tested in `membership.rs`; here the
//! same situations are played through real signed operations and the
//! database, including the attacks found in review.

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

impl Dev {
    fn text(&self, s: &str) -> Op {
        self.store
            .append_local(&self.sk, OpBody::Text { text: s.into() }, None)
            .unwrap()
            .0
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

    /// Joins `host`'s circle the way pairing does.
    fn join(&self, host: &Dev) -> Op {
        let add = host.add(self);
        self.store
            .adopt_circle(&host.store.snapshot().unwrap(), now())
            .unwrap();
        add
    }

    /// Everything this device would send to a peer that has nothing.
    fn all_ops(&self) -> Vec<Op> {
        let mut out = Vec::new();
        for (author, limit) in self.store.authors().unwrap() {
            out.extend(
                self.store
                    .ops_after(&author, 0, limit, 100_000, usize::MAX)
                    .unwrap(),
            );
        }
        out.extend(self.store.membership_tail().unwrap());
        out
    }

    fn texts(&self) -> Vec<String> {
        self.store
            .timeline(None, 500)
            .unwrap()
            .into_iter()
            .rev()
            .filter_map(|i| match i.content {
                ItemContent::Text { text } => Some(text),
                _ => None,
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

    fn ingest(&self, ops: &[Op]) -> Outcome {
        self.store.ingest(ops, now()).unwrap()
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

    /// Signs the next operation of this device's log by hand, without
    /// storing it (what a device does that no longer plays by the rules).
    fn forge(&self, seq: u64, prev: Tag, body: OpBody) -> Op {
        Op::create(&self.sk, seq, hlc::compose(1, 0), prev, body).unwrap()
    }

    /// The membership view of this device.
    fn view(&self) -> View {
        let conn = self.store.lock().unwrap();
        let circle = circle_id(&conn).unwrap();
        membership_state(&conn, &circle).unwrap().2
    }

    /// The rooted tags of `of` as this device knows them.
    fn tags(&self, of: &DeviceId) -> Vec<Tag> {
        self.view()
            .tags
            .iter()
            .filter(|(_, i)| i.device == *of)
            .map(|(t, _)| *t)
            .collect()
    }

    /// A removal of `target` signed by hand with a chosen cut-off on the
    /// target's real log.
    fn forge_removal(&self, seq: u64, prev: Tag, target: &Dev, cutoff_seq: u64) -> Op {
        let cutoff_hash = if cutoff_seq == 0 {
            ZERO
        } else {
            target
                .store
                .op_at(&target.id, cutoff_seq)
                .unwrap()
                .unwrap()
                .hash
        };
        self.forge_removal_at(seq, prev, &target.id, (cutoff_seq, cutoff_hash))
    }

    /// A removal of `target` signed by hand with any cut-off.
    fn forge_removal_at(&self, seq: u64, prev: Tag, target: &DeviceId, cut: (u64, Tag)) -> Op {
        self.forge(
            seq,
            prev,
            OpBody::MemberRemove {
                circle: self.store.circle_id().unwrap(),
                device: *target,
                auth: self.tags(&self.id)[0],
                tags: self.tags(target),
                cutoff_seq: cut.0,
                cutoff_hash: cut.1,
            },
        )
    }

    /// What a sync session sends to a peer that has nothing: the logs.
    fn log_ops(&self) -> Vec<Op> {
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

    /// Takes in what `from` would send in a sync session: its logs, then
    /// (as one batch) the operations that do not travel with the logs.
    fn pull(&self, from: &Dev) {
        self.ingest(&from.log_ops());
        self.ingest(&from.store.membership_tail().unwrap());
    }
}

/// Full exchange in both directions.
fn sync(a: &Dev, b: &Dev) {
    for _ in 0..3 {
        a.pull(b);
        b.pull(a);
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

// ---------------------------------------------------------------- basics

#[test]
fn first_start_creates_a_solo_circle() {
    let a = dev("alpha");
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert_eq!(a.store.founder().unwrap(), a.id);
    assert_eq!(a.store.member(&a.id).unwrap().unwrap().name, "alpha");
    assert!(!a.store.ensure_circle("other", Platform::Cli).unwrap());
    assert!(a.store.membership_proof().unwrap().is_none());
}

#[test]
fn local_operations_form_a_hash_chain() {
    let a = dev("a");
    let ops: Vec<Op> = (0..20).map(|i| a.text(&format!("m{i}"))).collect();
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
        a.text(&format!("a{i}"));
        b.text(&format!("b{i}"));
        c.text(&format!("c{i}"));
    }
    let doomed = b.text("to be deleted");
    sync_all(&[&a, &b, &c]);
    a.store
        .append_local(
            &a.sk,
            OpBody::Delete {
                target: doomed.id(),
            },
            None,
        )
        .unwrap();
    sync_all(&[&a, &b, &c]);
    let expected_texts = a.texts();
    assert_eq!(expected_texts.len(), 15);
    assert_eq!(b.texts(), expected_texts);
    assert_eq!(c.texts(), expected_texts);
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
        assert_eq!(d.texts(), expected_texts, "{label}: timeline differs");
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
    let op = a.text("once");
    let first = b.ingest(std::slice::from_ref(&op));
    assert_eq!(first.new_items, vec![op.id()]);
    let count = b.store.op_count().unwrap();
    let second = b.ingest(&[op.clone(), op.clone()]);
    assert!(second.is_noop());
    assert_eq!(b.store.op_count().unwrap(), count);
    assert_eq!(b.texts(), vec!["once"]);
}

#[test]
fn an_operation_waits_until_it_links_to_the_log() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let base = a.store.max_seq(&a.id).unwrap();
    let o1 = a.text("one");
    let o2 = a.text("two");
    let o3 = a.text("three");
    // The newest arrives first (say, through the mailbox): it cannot be
    // verified against the log yet, so it has no effect.
    let out = b.ingest(std::slice::from_ref(&o3));
    assert!(out.is_noop());
    assert!(b.texts().is_empty());
    assert_eq!(b.store.version_vector().unwrap()[&a.id], base);
    b.ingest(std::slice::from_ref(&o2));
    assert!(b.texts().is_empty());
    // The missing link arrives: all three are applied, in order.
    let out = b.ingest(std::slice::from_ref(&o1));
    assert_eq!(out.applied.len(), 3);
    assert_eq!(b.texts(), vec!["one", "two", "three"]);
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
    let unlinked = a.forge(seq + 1, [9; 32], OpBody::Text { text: "x".into() });
    assert!(b.ingest(std::slice::from_ref(&unlinked)).is_noop());
    // The real next operation is not blocked by it.
    let real = a.text("real");
    assert_eq!(real.prev, tip);
    assert_eq!(b.ingest(std::slice::from_ref(&real)).applied.len(), 1);
    // A second, different operation for a position already held changes
    // nothing either.
    let rival = a.forge(
        seq + 1,
        tip,
        OpBody::Text {
            text: "rival".into(),
        },
    );
    assert!(b.ingest(std::slice::from_ref(&rival)).is_noop());
    assert_eq!(b.texts(), vec!["real"]);
}

#[test]
fn delete_works_before_and_after_its_target() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    sync(&a, &b);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    let target = b.text("secret");
    a.ingest(std::slice::from_ref(&target));
    let (delete, out) = a
        .store
        .append_local(
            &a.sk,
            OpBody::Delete {
                target: target.id(),
            },
            None,
        )
        .unwrap();
    assert_eq!(out.deleted, vec![target.id()]);
    assert!(a.texts().is_empty());
    // On c the tombstone (a's log) arrives before the target (b's log).
    c.ingest(std::slice::from_ref(&delete));
    c.ingest(std::slice::from_ref(&target));
    assert!(c.texts().is_empty());
    assert!(c.store.item(&target.id()).unwrap().is_none());
}

#[test]
fn operations_of_unknown_devices_wait_and_are_not_applied() {
    let a = dev("a");
    let stranger = dev("stranger");
    let op = stranger.text("hello from outside");
    let out = a.ingest(std::slice::from_ref(&op));
    assert!(out.is_noop());
    assert_eq!(out.deferred.len(), 1);
    assert!(a.texts().is_empty());
    assert!(!a.store.version_vector().unwrap().contains_key(&stranger.id));
    // Once the device is admitted, what it wrote before flows in.
    stranger.join(&a);
    assert_eq!(a.texts(), vec!["hello from outside"]);
}

#[test]
fn a_stranger_cannot_admit_itself_or_remove_members() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let x = dev("x");
    let circle = a.store.circle_id().unwrap();
    let genesis = membership::genesis_tag(&circle, &a.id);
    // Under the founder's tag, under a made-up tag, and removing a member.
    let self_add = x.forge(
        1,
        ZERO,
        OpBody::MemberAdd {
            circle,
            device: x.id,
            name: "x".into(),
            platform: Platform::Cli,
            auth: genesis,
        },
    );
    let kick = x.forge(
        2,
        self_add.hash,
        OpBody::MemberRemove {
            circle,
            device: b.id,
            auth: genesis,
            tags: vec![genesis],
            cutoff_seq: 0,
            cutoff_hash: ZERO,
        },
    );
    let out = a.ingest(&[self_add, kick]);
    assert!(out.is_noop());
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
}

#[test]
fn joiner_computes_the_hosts_member_list_from_the_snapshot() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.text("written while alone");
    let old_circle = b.store.circle_id().unwrap();
    let add_b = b.join(&a);
    assert_ne!(b.store.circle_id().unwrap(), old_circle);
    assert_eq!(b.store.founder().unwrap(), a.id);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
    // The proof for later handshakes is the host's admission.
    let proof = b.store.membership_proof().unwrap().unwrap();
    assert_eq!(Op::verify(&proof).unwrap(), add_b);
    // Its own content is kept and flows into the new circle.
    sync(&a, &b);
    assert_eq!(a.texts(), vec!["written while alone"]);
    // A third device joins through b, which was not the founder.
    c.join(&b);
    assert_eq!(c.active(), BTreeSet::from([a.id, b.id, c.id]));
    sync_all(&[&a, &b, &c]);
    assert_eq!(a.active(), c.active());
    // A snapshot that does not admit the joiner is refused.
    let d = dev("d");
    assert!(matches!(
        d.store.adopt_circle(&a.store.snapshot().unwrap(), now()),
        Err(Error::Protocol(_))
    ));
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
                None,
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

// ---------------------------------------------------------------- removal

#[test]
fn removal_cuts_at_the_verified_log_and_deletes_nothing() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    sync(&a, &b);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    let c1 = c.text("c1");
    let c2 = c.text("c2");
    let c3 = c.text("c3");
    // a saw c1 only; b saw all three.
    a.ingest(std::slice::from_ref(&c1));
    b.ingest(&[c1.clone(), c2.clone(), c3.clone()]);

    let removal = a.remove(&c.id);
    assert!(matches!(
        &removal.body,
        OpBody::MemberRemove { cutoff_seq, cutoff_hash, .. }
            if *cutoff_seq == c1.seq && *cutoff_hash == c1.hash
    ));
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
    // What c signed after the cut-off is refused by a...
    let out = a.ingest(&[c2.clone(), c3.clone()]);
    assert!(out.is_noop());
    assert_eq!(out.refused, 2);
    assert_eq!(a.texts(), vec!["c1"]);

    // ...b learns of the removal: nothing it already holds is deleted.
    let out = b.ingest(std::slice::from_ref(&removal));
    assert_eq!(out.removed_members, vec![c.id]);
    assert_eq!(b.texts(), vec!["c1", "c2", "c3"]);
    assert_eq!(b.active(), a.active());
    let row = b.store.member(&c.id).unwrap().unwrap();
    assert_eq!(row.cutoff, Some((c1.seq, c1.hash)));
    // But it neither advertises nor forwards the part beyond the cut-off.
    assert_eq!(b.store.version_vector().unwrap()[&c.id], c1.seq);
    assert!(!b.all_ops().iter().any(|op| op.id() == c2.id()));
    // And it takes nothing more from c either.
    let c4 = c.text("c4");
    assert_eq!(b.ingest(std::slice::from_ref(&c4)).refused, 1);
}

/// Review finding 1: a member skips sequence numbers before it is removed
/// and uses the reserved ones afterwards.
#[test]
fn reserved_sequence_numbers_are_worthless_after_removal() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    sync(&a, &m);
    let m1 = m.text("hi");
    a.ingest(std::slice::from_ref(&m1));
    // M "jumps ahead": an operation far beyond its log. It never links to
    // the log, so it never becomes part of it.
    let jump = m.forge(
        1000,
        [7; 32],
        OpBody::Text {
            text: "jump".into(),
        },
    );
    assert!(a.ingest(std::slice::from_ref(&jump)).is_noop());
    assert_eq!(a.store.max_seq(&m.id).unwrap(), m1.seq);

    let removal = a.remove(&m.id);
    assert!(matches!(
        &removal.body,
        OpBody::MemberRemove { cutoff_seq, .. } if *cutoff_seq == m1.seq
    ));

    // Afterwards M signs, at positions inside the gap it left, an admission
    // of a fresh identity and assorted other operations. Whatever sequence
    // number or timestamp they carry, they are beyond the cut-off.
    let x = dev("x");
    let circle = a.store.circle_id().unwrap();
    let m_auth = Op::verify(&m.store.membership_proof().unwrap().unwrap())
        .unwrap()
        .hash;
    let add_x = m.forge(
        m1.seq + 1,
        m1.hash,
        OpBody::MemberAdd {
            circle,
            device: x.id,
            name: "evil".into(),
            platform: Platform::Cli,
            auth: m_auth,
        },
    );
    let text = m.forge(
        m1.seq + 2,
        add_x.hash,
        OpBody::Text {
            text: "still here".into(),
        },
    );
    for op in [&add_x, &text, &jump] {
        let out = a.ingest(std::slice::from_ref(op));
        assert!(out.is_noop(), "{:?}", op.body.kind());
    }
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert!(a.store.member(&x.id).unwrap().is_none());
    assert_eq!(a.texts(), vec!["hi"]);
    // X cannot use the admission as a proof either: it is not on M's log
    // as far as it counts.
    assert!(!a.store.is_active_member(&x.id).unwrap());
}

/// Review finding 2: a device that left keeps signing.
#[test]
fn a_device_that_left_has_no_authority_left() {
    let a = dev("a");
    let l = dev("l");
    l.join(&a);
    sync(&a, &l);
    let before = l.text("before leaving");
    let leave = l.remove(&l.id);
    a.ingest(&[before.clone(), leave.clone()]);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert_eq!(
        a.store.member(&l.id).unwrap().unwrap().cutoff,
        Some((leave.seq, leave.hash))
    );
    // Much later it signs an admission and a text, continuing its log.
    let x = dev("x");
    let circle = a.store.circle_id().unwrap();
    let l_auth = match &leave.body {
        OpBody::MemberRemove { auth, .. } => *auth,
        _ => unreachable!(),
    };
    let add_x = l.forge(
        leave.seq + 1,
        leave.hash,
        OpBody::MemberAdd {
            circle,
            device: x.id,
            name: "evil".into(),
            platform: Platform::Cli,
            auth: l_auth,
        },
    );
    let text = l.forge(
        leave.seq + 2,
        add_x.hash,
        OpBody::Text {
            text: "after leaving".into(),
        },
    );
    let out = a.ingest(&[add_x, text]);
    assert!(out.is_noop());
    assert_eq!(out.refused, 2);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert_eq!(a.texts(), vec!["before leaving"]);
}

#[test]
fn mutual_removal_converges_whatever_arrives_first() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    let d = dev("d");
    b.join(&a);
    sync(&a, &b);
    c.join(&a);
    d.join(&a);
    sync_all(&[&a, &b, &c, &d]);
    // b and c remove each other without having heard of the other's
    // removal.
    let rb = b.remove(&c.id);
    let rc = c.remove(&b.id);
    // a hears b first, d hears c first.
    a.ingest(std::slice::from_ref(&rb));
    a.ingest(std::slice::from_ref(&rc));
    d.ingest(std::slice::from_ref(&rc));
    d.ingest(std::slice::from_ref(&rb));
    b.ingest(std::slice::from_ref(&rc));
    c.ingest(std::slice::from_ref(&rb));
    let expected = BTreeSet::from([a.id, d.id]);
    for dev in [&a, &b, &c, &d] {
        assert_eq!(dev.active(), expected);
    }
    // A device that joins later and gets everything at once agrees.
    let e = dev("e");
    e.join(&a);
    e.ingest(&a.all_ops());
    assert_eq!(e.active(), BTreeSet::from([a.id, d.id, e.id]));
}

#[test]
fn removed_devices_log_is_fetched_exactly_up_to_the_cut_off() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    b.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &m]);
    let m1 = m.text("m1");
    let m2 = m.text("m2");
    let m3 = m.text("m3");
    a.ingest(&[m1.clone(), m2.clone()]);
    let removal = a.remove(&m.id); // cut at m2
    b.ingest(std::slice::from_ref(&removal));
    assert_eq!(b.texts(), Vec::<String>::new());
    // Somebody offers b a forged "m2" (signed by m, linking to m1) and the
    // real one, newest first.
    let forged = m.forge(
        m2.seq,
        m1.hash,
        OpBody::Text {
            text: "forged".into(),
        },
    );
    b.ingest(std::slice::from_ref(&forged));
    b.ingest(std::slice::from_ref(&m3));
    b.ingest(std::slice::from_ref(&m2));
    assert!(b.texts().is_empty(), "nothing is taken until it verifies");
    b.ingest(std::slice::from_ref(&m1));
    // Exactly the log the remover cut: m1 and the real m2.
    assert_eq!(b.texts(), vec!["m1", "m2"]);
    assert_eq!(b.store.version_vector().unwrap()[&m.id], m2.seq);
}

/// Review finding 3 (first review): the removed device answers with a
/// removal of its remover, cut as low as keeps its own admission, and
/// reaches another member first. Both removals stand, whatever arrives
/// first; nothing is erased.
#[test]
fn counter_removal_takes_the_remover_out_but_not_the_attacker_back_in() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    let add_b = b.join(&a);
    sync(&a, &b);
    m.join(&b); // b paired m: m's membership hangs on a's admission of b
    sync_all(&[&a, &b, &m]);
    a.text("a's history");
    sync_all(&[&a, &b, &m]);

    let rm_m = a.remove(&m.id);
    let (m_seq, m_tip) = m.tip(&m.id);
    let rm_a = m.forge_removal(m_seq + 1, m_tip, &a, add_b.seq);

    // b hears m first.
    let out = b.ingest(std::slice::from_ref(&rm_a));
    assert_eq!(out.removed_members, vec![a.id]);
    assert!(!out.removed_self, "b's admission lies within the cut-off");
    assert_eq!(b.texts(), vec!["a's history"]);
    // Then a's removal of m arrives. It lies beyond a's cut-off, and it
    // counts all the same.
    b.ingest(std::slice::from_ref(&rm_m));
    assert_eq!(b.active(), BTreeSet::from([b.id]));
    // a hears of m's removal of it.
    let out = a.ingest(std::slice::from_ref(&rm_a));
    assert!(out.removed_self);
    assert_eq!(a.active(), b.active());
    assert_eq!(b.texts(), vec!["a's history"]);

    // The other arrival order, on a device that joins later.
    let late = dev("late");
    late.join(&b);
    late.pull(&b);
    assert_eq!(late.active(), BTreeSet::from([b.id, late.id]));
    // a's log counts up to the cut-off the attacker chose; what a wrote
    // after it stays where it is held and is not passed on.
    assert!(late.texts().is_empty());

    // m's later attempts. Admitting somebody does nothing.
    let x = dev("x");
    let circle = b.store.circle_id().unwrap();
    let add_x = m.forge(
        m_seq + 2,
        rm_a.hash,
        OpBody::MemberAdd {
            circle,
            device: x.id,
            name: "evil".into(),
            platform: Platform::Cli,
            auth: m.tags(&m.id)[0],
        },
    );
    for d in [&b, &late] {
        d.ingest(std::slice::from_ref(&add_x));
        assert!(d.active().contains(&b.id));
        assert!(d.store.member(&x.id).unwrap().is_none());
        assert!(!d.active().contains(&m.id));
    }
    // The known price of "a removal always counts": m can still remove
    // others (it cannot get back in, and neither can anybody it names).
    let rm_b = m.forge_removal(m_seq + 3, add_x.hash, &b, 0);
    let out = late.ingest(std::slice::from_ref(&rm_b));
    assert!(out.removed_self, "late was admitted by b");
    assert!(!late.active().contains(&m.id) && !late.active().contains(&x.id));
}

/// Second review, N1: the stolen device removes a bystander (the founder)
/// below the admission of the device that removed it.
#[test]
fn n1_cutting_a_bystander_below_the_remover_does_not_keep_the_attacker_in() {
    let a = dev("a");
    let c = dev("c");
    c.join(&a);
    let m1 = dev("m1");
    m1.join(&a);
    sync_all(&[&a, &c, &m1]);
    // -- m1 is stolen; it sees nothing from here on --
    let x = dev("x");
    x.join(&a);
    sync_all(&[&a, &c, &x]);
    x.remove(&m1.id);
    sync_all(&[&a, &c, &x]);
    assert_eq!(c.active(), BTreeSet::from([a.id, c.id, x.id]));

    // The thief removes a, cutting a's log where m1 last saw it (right
    // after its own admission, before x's).
    let (a_seq, a_hash) = m1.tip(&a.id);
    let (m_seq, m_tip) = m1.tip(&m1.id);
    let r1 = m1.forge_removal_at(m_seq + 1, m_tip, &a.id, (a_seq, a_hash));
    c.ingest(std::slice::from_ref(&r1));
    assert_eq!(c.active(), BTreeSet::from([c.id]), "m1 is not back");
    sync_all(&[&a, &c, &x]);
    for d in [&a, &c, &x] {
        assert_eq!(d.view().members(), BTreeSet::from([c.id]));
        assert!(!d.store.is_active_member(&m1.id).unwrap());
    }
    // c sends nothing of what it writes from now on towards m1: m1 is not
    // a member, so no session is accepted; and m1's log beyond the cut-off
    // is not taken.
    let (ms, mh) = c.tip(&m1.id);
    let after = m1.forge(
        ms + 1,
        mh,
        OpBody::Text {
            text: "still here".into(),
        },
    );
    assert_eq!(c.ingest(std::slice::from_ref(&after)).refused, 1);
}

/// Second review, N1b: a removal made long ago is not undone by another
/// removed device cutting the remover below it.
#[test]
fn n1b_an_old_removal_is_not_undone() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    let m = dev("m");
    m.join(&a);
    let x = dev("x");
    x.join(&a);
    sync_all(&[&a, &b, &m, &x]);
    a.remove(&m.id);
    for i in 0..5 {
        a.text(&format!("note {i}"));
    }
    sync(&a, &b);
    a.remove(&x.id);
    sync(&a, &b);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
    // x cuts a where x last saw it: before both removals.
    let (a_seq, a_hash) = x.tip(&a.id);
    let (xs, xh) = x.tip(&x.id);
    let r = x.forge_removal_at(xs + 1, xh, &a.id, (a_seq, a_hash));
    b.ingest(std::slice::from_ref(&r));
    sync(&a, &b);
    for d in [&a, &b] {
        assert_eq!(d.view().members(), BTreeSet::from([b.id]));
    }
    assert_eq!(b.texts().len(), 5, "nothing is erased");
}

/// Second review, N4: devices that hold the same operations compute the
/// same list, also when one of them saw more of the removed device's log
/// before it learned of the removal.
#[test]
fn n4_what_a_device_saw_beyond_the_cut_off_does_not_change_the_list() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    let d = dev("d");
    d.join(&a);
    let m = dev("m");
    m.join(&a);
    m.text("everybody sees this");
    sync_all(&[&a, &b, &d, &m]);
    // m writes more, admits somebody, and shows it to d only.
    let y = dev("y");
    let extra = m.text("only d sees this");
    let add_y = m.add(&y);
    d.ingest(&[extra, add_y]);
    assert!(d.active().contains(&y.id));
    // a never got it: its cut-off is below.
    a.remove(&m.id);
    sync_all(&[&a, &b, &d]);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id, d.id]));
    assert_eq!(d.active(), b.active());
    assert_eq!(a.active(), b.active());
    // d keeps what it has, but neither counts nor passes it on.
    assert_eq!(d.texts(), vec!["everybody sees this", "only d sees this"]);
    assert_eq!(b.texts(), vec!["everybody sees this"]);
    assert_eq!(d.store.version_vector().unwrap()[&m.id], a.tip(&m.id).0);
}

/// Second review, N5: removing the device that admitted us before its log
/// is here would cut off our own admission. It is refused, not signed.
#[test]
fn n5_removal_waits_for_the_log_of_the_device() {
    let m = dev("m");
    let a = dev("a");
    a.join(&m);
    assert_eq!(a.store.max_seq(&m.id).unwrap(), 0);
    assert!(matches!(
        a.store.append_member_remove(&a.sk, m.id),
        Err(Error::NotSynced)
    ));
    assert!(a.active().contains(&m.id));
    a.pull(&m);
    a.remove(&m.id);
    assert_eq!(a.active(), BTreeSet::from([a.id]), "m is out, a is not");
    m.pull(&a);
    assert_eq!(m.view().members(), BTreeSet::from([a.id]));
}

/// Second review, N6: a cut-off hash that matches nothing. The removal
/// counts; nothing below the removed device can be verified, so it is all
/// out (what a cut-off at 0 does too). Nothing is deleted, and no log is
/// sent again and again.
#[test]
fn n6_a_bogus_cut_off_hash_voids_what_hangs_below() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    let m = dev("m");
    m.join(&b);
    for i in 0..5 {
        a.text(&format!("history {i}"));
    }
    sync_all(&[&a, &b, &m]);
    a.remove(&m.id);
    let (ms, mh) = m.tip(&m.id);
    let s = m.store.max_seq(&a.id).unwrap();
    let r = m.forge_removal_at(ms + 1, mh, &a.id, (s, [0x42; 32]));
    b.pull(&a);
    let out = b.ingest(std::slice::from_ref(&r));
    assert!(
        out.removed_self,
        "b's admission by a cannot be verified any more"
    );
    a.ingest(std::slice::from_ref(&r));
    assert_eq!(a.view().members(), b.view().members());
    assert!(b.view().members().is_empty());
    assert_eq!(b.texts().len(), 5);
    // a's log does not count any further: it is neither offered nor asked
    // for, by either side.
    for d in [&a, &b] {
        assert!(!d
            .store
            .authors()
            .unwrap()
            .iter()
            .any(|(dev, _)| *dev == a.id));
    }
}

/// A device that showed different logs to different members: the removal
/// names one of them. Whoever holds the other finds the proof (two signed
/// operations for one position); with it everybody agrees that nothing the
/// device signed under that tag counts. Nothing is replaced or deleted.
#[test]
fn a_fork_is_proven_and_voids_the_tag_everywhere() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    b.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &m]);
    let (m_seq, m_tip) = a.tip(&m.id);
    let z = dev("z");
    let circle = a.store.circle_id().unwrap();
    // To a: an admission. To b: a text at the same position.
    let to_a = m.forge(
        m_seq + 1,
        m_tip,
        OpBody::MemberAdd {
            circle,
            device: z.id,
            name: "z".into(),
            platform: Platform::Cli,
            auth: m.tags(&m.id)[0],
        },
    );
    let to_b = m.forge(
        m_seq + 1,
        m_tip,
        OpBody::Text {
            text: "harmless".into(),
        },
    );
    a.ingest(std::slice::from_ref(&to_a));
    b.ingest(std::slice::from_ref(&to_b));
    assert!(a.active().contains(&z.id));
    a.remove(&m.id);
    assert!(
        a.active().contains(&z.id),
        "within the cut-off as a sees it"
    );
    // b learns of the removal: its copy of m's log is not the one named.
    b.pull(&a);
    assert!(!b.active().contains(&z.id));
    assert!(!b.active().contains(&m.id));
    assert_eq!(b.texts(), vec!["harmless"], "nothing is replaced");
    // a hears from b: the fork is proven, z is out for a as well.
    a.pull(&b);
    b.pull(&a);
    assert_eq!(a.view().members(), BTreeSet::from([a.id, b.id]));
    assert_eq!(b.view().members(), a.view().members());
    assert_eq!(b.texts(), vec!["harmless"]);
    // A device that joins later learns it too.
    let late = dev("late");
    late.join(&a);
    late.pull(&a);
    assert_eq!(late.active(), BTreeSet::from([a.id, b.id, late.id]));
}

/// A second removal with another cut-off cannot move the cut-off onto a
/// chain of the remover's choosing (a fork with a fresh admission in it).
#[test]
fn a_lower_cut_off_on_a_fork_admits_nobody_once_the_removal_is_known() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    let early = dev("early");
    early.join(&a);
    sync_all(&[&a, &m, &early]);
    let m1 = m.text("one");
    let m2 = m.text("two");
    let m3 = m.text("three");
    sync(&a, &m);
    let rm = a.remove(&m.id); // cut-off: m's log up to "three"
                              // The thief: a fork of m's log at "two" with an admission, and a
                              // removal of m's tag signed by the admitted identity, cut on the fork.
    let puppet = dev("m2");
    let circle = a.store.circle_id().unwrap();
    let fork = m.forge(
        m2.seq,
        m1.hash,
        OpBody::MemberAdd {
            circle,
            device: puppet.id,
            name: "m2".into(),
            platform: Platform::Cli,
            auth: m.tags(&m.id)[0],
        },
    );
    let lower = puppet.forge(
        1,
        ZERO,
        OpBody::MemberRemove {
            circle,
            device: m.id,
            auth: fork.hash,
            tags: m.tags(&m.id),
            cutoff_seq: fork.seq,
            cutoff_hash: fork.hash,
        },
    );
    // A device that holds m's real log.
    a.ingest(&[fork.clone(), lower.clone()]);
    assert_eq!(a.active(), BTreeSet::from([a.id, early.id]));
    assert_eq!(a.texts(), vec!["one", "two", "three"]);
    // A device that joins afterwards and is given the fork first, by
    // whatever way, before it has m's log.
    let fresh = dev("fresh");
    fresh.join(&a);
    fresh.ingest(&[m1.clone(), fork.clone(), lower.clone()]);
    assert!(!fresh.active().contains(&puppet.id));
    fresh.pull(&a);
    assert_eq!(fresh.active(), BTreeSet::from([a.id, early.id, fresh.id]));
    // A device that has not heard of the removal at all still takes m for
    // a member, and with it whatever m signs (nothing can prevent that).
    // As soon as the removal arrives, the puppet is out there too.
    early.ingest(&[m1.clone(), fork, lower]);
    assert!(early.active().contains(&puppet.id));
    early.ingest(&[m2, m3, rm]);
    assert!(!early.active().contains(&puppet.id));
    assert!(!early.active().contains(&m.id));
    early.pull(&a);
    assert_eq!(early.view().members(), a.view().members());
    assert_eq!(early.texts(), vec!["one"], "nothing it held is replaced");
}

/// The admission a new device presents when it connects counts at once if
/// it was signed under a tag that is live; one signed by a removed device
/// never does.
#[test]
fn a_presented_admission_counts_only_under_a_live_tag() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    // c joins through b; a has not seen b's log since (and the admission
    // does not follow directly on what a holds of it).
    b.text("meanwhile");
    let c = dev("c");
    let add_c = c.join(&b);
    assert!(a.store.max_seq(&b.id).unwrap() < add_c.seq);
    let out = a.ingest(std::slice::from_ref(&add_c));
    assert_eq!(out.added_members, vec![c.id]);
    // Removing b now would cut off c: refused until b's log is here.
    assert!(matches!(
        a.store.append_member_remove(&a.sk, b.id),
        Err(Error::NotSynced)
    ));
    a.pull(&b);
    let rm_b = a.remove(&b.id);
    assert_eq!(a.active(), BTreeSet::from([a.id, c.id]));
    // b, removed, signs an admission and its puppet presents it.
    let y = dev("y");
    let (bs, bh) = a.tip(&b.id);
    let add_y = b.forge(
        bs + 1,
        bh,
        OpBody::MemberAdd {
            circle: a.store.circle_id().unwrap(),
            device: y.id,
            name: "y".into(),
            platform: Platform::Cli,
            auth: add_b_tag(&a, &b.id),
        },
    );
    let out = a.ingest(std::slice::from_ref(&add_y));
    assert!(out.added_members.is_empty());
    assert!(a.store.member(&y.id).unwrap().is_none());
    // c does not hold b's log up to the cut-off yet when it is told of
    // the removal. b had verified c's admission itself when c joined, so c
    // stays; then it checks for itself.
    let out = c.ingest(std::slice::from_ref(&rm_b));
    assert!(!out.removed_self);
    c.pull(&a);
    assert_eq!(c.view().members(), BTreeSet::from([a.id, c.id]));
}

fn add_b_tag(view_of: &Dev, of: &DeviceId) -> Tag {
    view_of.tags(of)[0]
}

/// Second review, N2: a removed device floods removals (arbitrary targets,
/// real tags with ever new cut-offs, signed by identities it mints). What
/// is kept stays small and the cost of taking in a batch does not grow
/// with what was sent before.
#[test]
fn n2_a_flood_of_removals_is_bounded() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    let b = dev("b");
    b.join(&a);
    sync_all(&[&a, &b, &m]);
    a.remove(&m.id);
    sync(&a, &b);
    let circle = a.store.circle_id().unwrap();
    let m_tag = m.tags(&m.id)[0];
    let b_tags = a.tags(&b.id);
    let (ms, mh) = m.tip(&m.id);
    let count = |d: &Dev| -> i64 {
        d.store
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM mops", [], |r| r.get(0))
            .unwrap()
    };
    let before = count(&a);
    let mut chunk_times = Vec::new();
    let mut seq = ms;
    let started = std::time::Instant::now();
    const TOTAL: usize = 4000;
    for chunk in 0..(TOTAL / 40) {
        let mut ops = Vec::new();
        for i in 0..10u64 {
            // Arbitrary target.
            let target = DeviceId::from(SecretKey::generate().public());
            seq += 1;
            ops.push(m.forge(
                seq,
                mh,
                OpBody::MemberRemove {
                    circle,
                    device: target,
                    auth: m_tag,
                    tags: vec![[3; 32]],
                    cutoff_seq: 0,
                    cutoff_hash: ZERO,
                },
            ));
            // A real tag, every time with another cut-off.
            seq += 1;
            ops.push(m.forge(
                seq,
                mh,
                OpBody::MemberRemove {
                    circle,
                    device: b.id,
                    auth: m_tag,
                    tags: b_tags.clone(),
                    cutoff_seq: 1000 + chunk as u64 * 10 + i,
                    cutoff_hash: [7; 32],
                },
            ));
            // A minted identity that removes itself.
            let puppet_sk = SecretKey::generate();
            let puppet_id = DeviceId::from(puppet_sk.public());
            seq += 1;
            let mint = m.forge(
                seq,
                mh,
                OpBody::MemberAdd {
                    circle,
                    device: puppet_id,
                    name: "p".into(),
                    platform: Platform::Cli,
                    auth: m_tag,
                },
            );
            ops.push(
                Op::create(
                    &puppet_sk,
                    1,
                    hlc::compose(1, 0),
                    ZERO,
                    OpBody::MemberRemove {
                        circle,
                        device: puppet_id,
                        auth: mint.hash,
                        tags: vec![mint.hash],
                        cutoff_seq: 0,
                        cutoff_hash: ZERO,
                    },
                )
                .unwrap(),
            );
            ops.push(mint);
        }
        let t = std::time::Instant::now();
        a.ingest(&ops);
        chunk_times.push(t.elapsed());
    }
    let total = started.elapsed();
    let kept = count(&a) - before;
    let tail = a.store.membership_tail().unwrap().len();
    let early: std::time::Duration = chunk_times[5..15].iter().sum();
    let late: std::time::Duration = chunk_times[chunk_times.len() - 10..].iter().sum();
    eprintln!(
        "flood of {TOTAL} operations in batches of 40: {total:?} in all; ten batches early {early:?}, \
         ten batches at the end {late:?}; kept {kept} membership operations, tail {tail}"
    );
    assert!(kept <= 4, "kept {kept}");
    assert!(tail <= 4, "tail {tail}");
    assert!(
        late <= early * 3 + std::time::Duration::from_millis(200),
        "cost per batch grew: {early:?} -> {late:?}"
    );
    // b's tag has two different cut-offs now: void. That is all it did.
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    // An ordinary operation afterwards costs what it always did.
    let t = std::time::Instant::now();
    let bt = b.text("x");
    a.ingest(std::slice::from_ref(&bt));
    assert!(t.elapsed() < std::time::Duration::from_millis(500));
}

/// Second review, N3: operations a removed device signs for positions
/// below its cut-off never enter the waiting area (they are a fork of what
/// is held), so they cannot crowd out the early operations of members.
#[test]
fn n3_forks_below_the_cut_off_do_not_fill_the_waiting_area() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    let b = dev("b");
    b.join(&a);
    for i in 0..3 {
        m.text(&format!("m{i}"));
    }
    sync_all(&[&a, &b, &m]);
    a.remove(&m.id);
    for i in 0..300u32 {
        let fork = m.forge(
            2,
            [(i % 250) as u8 + 1; 32],
            OpBody::Text {
                text: format!("fork{i}").repeat(2000),
            },
        );
        a.ingest(std::slice::from_ref(&fork));
    }
    assert_eq!(pending_of(&a, &m.id), 0);
    // Early operations of a member still wait and get applied.
    let _b1 = b.text("b1");
    let b2 = b.text("b2");
    let b3 = b.text("b3");
    a.ingest(std::slice::from_ref(&b3));
    a.ingest(std::slice::from_ref(&b2));
    assert_eq!(pending_of(&a, &b.id), 2);
    a.pull(&b);
    assert_eq!(a.store.max_seq(&b.id).unwrap(), b3.seq);
    assert_eq!(pending_of(&a, &b.id), 0);
}

/// Every arrival order gives the same member list, with four honest
/// devices, a stolen one and what it forges.
///
/// The batches are what devices really send: slices of logs, and
/// self-contained groups of operations that do not travel with logs. An
/// operation of the second kind that arrives without the admissions that
/// root its signer is dropped (keeping such operations would be unbounded);
/// it comes again, in a group, with every sync session. So each order ends
/// with one session with a device that holds everything.
#[test]
fn every_arrival_order_gives_the_same_member_list() {
    // Builds the situation and returns the observer with the batches it
    // has not seen yet, and the names of the devices.
    type Built = (Dev, Dev, Vec<Vec<Op>>, Vec<(&'static str, DeviceId)>);
    fn build() -> Built {
        let a = dev("a");
        let b = dev("b");
        let c = dev("c");
        let m = dev("m");
        b.join(&a);
        c.join(&a);
        m.join(&a);
        sync_all(&[&a, &b, &c, &m]);
        // c is the observer; it sees nothing of what follows until later.
        let c_has = c.store.version_vector().unwrap();
        let x = dev("x");
        x.join(&a); // after m was stolen
        a.text("a writes");
        sync_all(&[&a, &b, &x]);
        x.remove(&m.id);
        b.text("b writes");
        sync_all(&[&a, &b, &x]);
        // The thief: cut a below x's admission; mint a puppet that removes
        // x as well; fork its own log.
        let (a_seq, a_hash) = m.tip(&a.id);
        let (ms, mh) = m.tip(&m.id);
        let cut_a = m.forge_removal_at(ms + 1, mh, &a.id, (a_seq, a_hash));
        let puppet = dev("puppet");
        let circle = a.store.circle_id().unwrap();
        let mint = m.forge(
            ms + 2,
            cut_a.hash,
            OpBody::MemberAdd {
                circle,
                device: puppet.id,
                name: "p".into(),
                platform: Platform::Cli,
                auth: m.tags(&m.id)[0],
            },
        );
        let cut_x = puppet.forge(
            1,
            ZERO,
            OpBody::MemberRemove {
                circle,
                device: x.id,
                auth: mint.hash,
                tags: x.tags(&x.id),
                cutoff_seq: 0,
                cutoff_hash: ZERO,
            },
        );
        let since = |d: &Dev, author: &DeviceId| -> Vec<Op> {
            let from = c_has.get(author).copied().unwrap_or(0);
            d.store
                .ops_after(author, from, u64::MAX, 100_000, usize::MAX)
                .unwrap()
        };
        let batches = vec![
            since(&a, &a.id),
            since(&x, &x.id),
            since(&b, &b.id),
            vec![cut_a],
            vec![mint, cut_x],
        ];
        let names = vec![
            ("a", a.id),
            ("b", b.id),
            ("c", c.id),
            ("m", m.id),
            ("x", x.id),
            ("puppet", puppet.id),
        ];
        for batch in &batches {
            b.ingest(batch);
        }
        (c, b, batches, names)
    }
    fn permutations(n: usize) -> Vec<Vec<usize>> {
        if n == 1 {
            return vec![vec![0]];
        }
        let mut out = Vec::new();
        for p in permutations(n - 1) {
            for at in 0..n {
                let mut q = p.clone();
                q.insert(at, n - 1);
                out.push(q);
            }
        }
        out
    }
    let mut results: BTreeSet<Vec<&'static str>> = BTreeSet::new();
    let orders = permutations(5);
    assert_eq!(orders.len(), 120);
    for order in orders {
        let (c, relay, batches, names) = build();
        for i in &order {
            c.ingest(&batches[*i]);
        }
        // Whatever the order: the stolen device's puppet is never a member
        // once the removal of the stolen device is known here.
        let puppet = names[5].1;
        let m = names[3].1;
        assert!(c.active().contains(&m) || !c.active().contains(&puppet));
        c.pull(&relay);
        assert_eq!(
            c.view().members(),
            relay.view().members(),
            "order {order:?}"
        );
        let members = c.view().members();
        let mut who: Vec<&'static str> = names
            .iter()
            .filter(|(_, id)| members.contains(id))
            .map(|(n, _)| *n)
            .collect();
        who.sort();
        assert_eq!(
            c.active().iter().filter(|d| **d != c.id).count() + 1,
            who.len(),
            "order {order:?}"
        );
        results.insert(who);
    }
    assert_eq!(results.len(), 1, "{results:?}");
    assert_eq!(results.into_iter().next().unwrap(), vec!["b", "c"]);
}

#[test]
fn readmission_gives_a_device_its_authority_back() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let b1 = b.text("b1");
    a.ingest(std::slice::from_ref(&b1));
    let removal = a.remove(&b.id);
    let out = b.ingest(std::slice::from_ref(&removal));
    assert!(out.removed_self);
    b.store.reset_to_solo().unwrap();
    // On its own it keeps writing; none of that is accepted meanwhile.
    let b2 = b.text("b2");
    assert_eq!(a.ingest(std::slice::from_ref(&b2)).refused, 1);
    // Nothing b holds was deleted by being removed.
    assert_eq!(b.texts(), vec!["b1", "b2"]);

    // Paired again.
    b.join(&a);
    assert!(a.active().contains(&b.id));
    sync(&a, &b);
    assert_eq!(a.texts(), vec!["b1", "b2"]);
    // With its new admission it can act again.
    let c = dev("c");
    c.join(&b);
    sync_all(&[&a, &b, &c]);
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id, c.id]));
}

#[test]
fn operations_of_another_circle_are_ignored() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    // b once had its own circle with c in it, and removed nobody.
    c.join(&b);
    assert!(b.active().contains(&c.id));
    // Then b joins a's circle; its whole log (including that admission)
    // syncs.
    b.join(&a);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
    a.ingest(&b.all_ops());
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
    // c is not a member of a's circle and cannot write into it, not even
    // by replaying its old admission.
    let c_op = c.text("hi");
    assert!(a.ingest(std::slice::from_ref(&c_op)).is_noop());
    assert!(a.texts().is_empty());
}

// ---------------------------------------------------------------- the rest

#[test]
fn timeline_is_paged_newest_first() {
    let a = dev("a");
    let ids: Vec<ItemId> = (0..25).map(|i| a.text(&format!("m{i:02}")).id()).collect();
    let page1 = a.store.timeline(None, 10).unwrap();
    assert_eq!(page1.len(), 10);
    assert_eq!(page1[0].id, ids[24]);
    let page2 = a.store.timeline(Some(&page1[9].id), 10).unwrap();
    assert_eq!(page2[0].id, ids[14]);
    let page3 = a.store.timeline(Some(&page2[9].id), 10).unwrap();
    assert_eq!(page3.len(), 5);
    assert!(a.store.timeline(Some(&page3[4].id), 10).unwrap().is_empty());
    assert!(page1.iter().all(|i| i.is_mine && i.author_name == "a"));
    let unknown = ItemId::new(a.id, 9999);
    assert!(matches!(
        a.store.timeline(Some(&unknown), 10),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn file_items_track_local_state_and_carry_the_content_hash() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let source = LocalSource {
        path: PathBuf::from(if cfg!(windows) {
            "C:\\data\\a.bin"
        } else {
            "/data/a.bin"
        }),
        size: 1234,
        mtime_ns: 99,
    };
    let (op, _) = a
        .store
        .append_local(
            &a.sk,
            OpBody::File {
                name: "a.bin".into(),
                size: 1234,
                mime: "application/octet-stream".into(),
                batch_id: None,
                rel_path: None,
                blake3: [3; 32],
            },
            Some(&source),
        )
        .unwrap();
    let row = a.store.file(&op.id()).unwrap().unwrap();
    assert_eq!(row.state, FileState::Local);
    assert_eq!(row.hash, Some([3; 32]));

    let out = b.ingest(std::slice::from_ref(&op));
    assert_eq!(out.new_files, vec![op.id()]);
    assert_eq!(
        b.store.file(&op.id()).unwrap().unwrap().state,
        FileState::Remote
    );
    assert_eq!(
        b.store.file_meta(&op.id()).unwrap().unwrap().blake3,
        Some([3; 32])
    );
    b.store
        .set_file_state(&op.id(), FileState::Downloading, None, None)
        .unwrap();
    assert_eq!(b.store.active_files().unwrap(), vec![op.id()]);
    b.store
        .set_relay_choice(&op.id(), RelayChoice::Wait)
        .unwrap();
    assert_eq!(
        b.store.file(&op.id()).unwrap().unwrap().relay_choice,
        RelayChoice::Wait
    );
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
        first = store
            .append_local(
                &sk,
                OpBody::Text {
                    text: "persisted".into(),
                },
                None,
            )
            .unwrap()
            .0;
        store.close();
        assert!(matches!(store.circle_id(), Err(Error::Shutdown)));
        store.close(); // closing twice is fine
    }
    let store = Store::open(&path, id).unwrap();
    assert_eq!(store.circle_id().unwrap(), circle);
    assert_eq!(store.active_members().unwrap().len(), 1);
    // The log continues where it stopped.
    let (op, _) = store
        .append_local(
            &sk,
            OpBody::Text {
                text: "next".into(),
            },
            None,
        )
        .unwrap();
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
    let big = "x".repeat(crate::op::MAX_TEXT_BYTES);
    let strangers: Vec<Dev> = (0..40).map(|i| dev(&format!("s{i}"))).collect();
    let mut stashed = 0u64;
    for (i, s) in strangers.iter().enumerate() {
        let op = s.text(&big);
        let out = a.store.ingest(&[op], 1_000 + i as u64).unwrap();
        assert!(out.is_noop());
        stashed += out.stashed_bytes;
        let (stats, real) = pending_totals(&a);
        assert_eq!(stats, real, "statistics follow the table");
        assert!(real.1 <= MAX_PENDING_BYTES, "{} bytes waiting", real.1);
    }
    assert!(
        stashed > MAX_PENDING_BYTES as u64,
        "every new one was taken"
    );
    // The oldest were dropped, the newest are kept.
    assert_eq!(pending_of(&a, &strangers[0].id), 0);
    assert_eq!(pending_of(&a, &strangers[39].id), 1);
    // The same operation again is not counted twice.
    let again = strangers[39]
        .store
        .op_at(
            &strangers[39].id,
            strangers[39].store.max_seq(&strangers[39].id).unwrap(),
        )
        .unwrap()
        .unwrap();
    let out = a.store.ingest(&[again], 2_000).unwrap();
    assert_eq!(out.stashed_bytes, 0);
}

/// The statistics stay right when waiting operations are committed, and
/// are rebuilt when a database is opened.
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
    let ops: Vec<Op> = (0..5).map(|i| stranger.text(&format!("t{i}"))).collect();
    let out = a.ingest(&ops);
    assert!(out.stashed_bytes > 0);
    let (stats, real) = pending_totals(&a);
    assert_eq!(stats, real);
    assert_eq!(real.0, 5);
    // Statistics written by an older build (or none at all) are recomputed.
    a.store
        .lock()
        .unwrap()
        .execute("DELETE FROM pending_stats", [])
        .unwrap();
    a.store.close();
    let a = Dev {
        store: Store::open(&path, id).unwrap(),
        sk: a.sk,
        id,
    };
    let (stats, real) = pending_totals(&a);
    assert_eq!(stats, real);
    assert_eq!(real.0, 5);
    // Admitted: the waiting operations are committed and leave the area.
    stranger.join(&a);
    assert_eq!(a.texts().len(), 5);
    let (stats, real) = pending_totals(&a);
    assert_eq!(stats, (0, 0));
    assert_eq!(real, (0, 0));
}
