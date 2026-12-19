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

    fn remove(&self, other: &DeviceId) -> Vec<Op> {
        self.store.append_member_remove(&self.sk, *other).unwrap().0
    }

    /// Joins `host`'s circle the way pairing does: the host signs the
    /// admission, this device is told the circle and its founder, and
    /// fetches the logs from the host.
    fn join(&self, host: &Dev) -> Op {
        let add = host.add(self);
        self.store
            .begin_join(&host.store.snapshot().unwrap(), &add, host.id, now())
            .unwrap();
        assert_eq!(self.store.joining().unwrap(), Some(host.id));
        self.pull(host);
        assert_eq!(
            self.store.joining().unwrap(),
            None,
            "the logs show the admission"
        );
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

    fn tail(&self) -> Vec<Vec<Op>> {
        self.store.membership_tail().unwrap()
    }

    /// Takes in what `from` sends in a sync session: certificates, the
    /// logs, certificates again.
    fn pull(&self, from: &Dev) {
        let tail = from.tail();
        self.groups(&tail);
        self.ingest(&from.all_ops());
        self.groups(&tail);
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

    /// True while this device takes itself for a member (and is not
    /// leaving: a device that learns it is out starts leaving at once and
    /// keeps itself on its list until that is done).
    fn is_in(&self) -> bool {
        self.active().contains(&self.id) && !self.store.leaving().unwrap()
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

    /// The membership view of this device.
    fn view(&self) -> View {
        let conn = self.store.lock().unwrap();
        let circle = circle_id(&conn).unwrap();
        membership_state(&conn, &circle).unwrap()
    }

    /// The tags of `of` on the logs this device holds (the founder's:
    /// the genesis tag).
    fn tags(&self, of: &DeviceId) -> Vec<Tag> {
        self.view()
            .tags
            .iter()
            .filter(|(_, i)| i.device == *of)
            .map(|(t, _)| *t)
            .collect()
    }

    fn circle(&self) -> CircleId {
        self.store.circle_id().unwrap()
    }

    /// Signs an operation by hand, without storing it (what a device does
    /// that no longer plays by the rules).
    fn forge(&self, seq: u64, prev: Tag, body: OpBody) -> Op {
        Op::create(&self.sk, seq, hlc::compose(1, 0), prev, body).unwrap()
    }

    /// A removal of `tag` of `target` signed by hand under `auth`, with
    /// any cut-off.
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

    /// An admission of `device` signed by hand under `auth`.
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

    /// What `self` (who refuses `other`) hands to it, and `other` takes in:
    /// the outcome of `other` dialing `self`.
    fn refuses(&self, other: &Dev) -> Option<Outcome> {
        if self.active().contains(&other.id) {
            return None;
        }
        let proof = other
            .store
            .membership_proof()
            .unwrap()
            .and_then(|p| Op::verify(&p).ok());
        let proofs = self
            .store
            .rejection_proofs(&other.id, proof.as_ref())
            .unwrap();
        Some(other.groups(&proofs))
    }
}

/// A device with the same key in a circle of `like` (its store is only
/// used for signing by hand).
fn puppet(like: &Dev) -> Dev {
    let d = dev("puppet");
    let conn = d.store.lock().unwrap();
    meta_set(&conn, "circle_id", like.circle().as_bytes()).unwrap();
    drop(conn);
    d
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

// ---------------------------------------------------------------- membership

/// A chain of `n` identities minted by `by` (under its tag `auth`, signed
/// beyond its log): the admissions, and the last identity with its tag.
fn mint_chain(by: &Dev, auth: Tag, like: &Dev, n: usize) -> (Vec<Op>, Dev, Tag) {
    let (seq, tip) = by.tip(&by.id);
    let mut adds = Vec::new();
    let mut auth = auth;
    let mut last = puppet(like);
    adds.push(by.forge_add(seq + 1, if seq == 0 { ZERO } else { tip }, auth, &last.id));
    auth = adds[0].hash;
    for _ in 1..n {
        let next = puppet(like);
        let add = last.forge_add(1, ZERO, auth, &next.id);
        auth = add.hash;
        adds.push(add);
        last = next;
    }
    (adds, last, auth)
}

#[test]
fn a_joiner_is_a_member_only_once_it_holds_the_logs() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let c = dev("c");
    let add = b.add(&c);
    c.store
        .begin_join(&b.store.snapshot().unwrap(), &add, b.id, now())
        .unwrap();
    // Nothing fetched yet: it knows the founder, and treats itself and
    // its host as connected. It is no member and can admit nobody.
    assert_eq!(c.store.joining().unwrap(), Some(b.id));
    assert_eq!(c.view().members(), BTreeSet::from([a.id]));
    assert_eq!(c.active(), BTreeSet::from([a.id, b.id, c.id]));
    assert!(c
        .store
        .append_member_add(&c.sk, dev("x").id, "x", Platform::Cli)
        .is_err());
    c.pull(&b);
    assert_eq!(c.store.joining().unwrap(), None);
    assert_eq!(c.view().members(), BTreeSet::from([a.id, b.id, c.id]));
    // a, who has not seen b's log since, cannot take c's word for it.
    assert!(!a.active().contains(&c.id));
    a.ingest(std::slice::from_ref(&add));
    a.groups(&[vec![add.clone()]]);
    // c hands over b's log (it holds it): now a sees the admission.
    a.pull(&c);
    assert!(a.active().contains(&c.id));
}

#[test]
fn removal_cuts_at_the_verified_log_and_deletes_nothing() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    let c1 = c.text("c1");
    let c2 = c.text("c2");
    let c3 = c.text("c3");
    // a saw c1 only; b saw all three.
    a.ingest(std::slice::from_ref(&c1));
    b.ingest(&[c1.clone(), c2.clone(), c3.clone()]);

    let removal = a.remove(&c.id).remove(0);
    assert!(matches!(
        &removal.body,
        OpBody::MemberRemove { cutoff_seq, cutoff_hash, .. }
            if *cutoff_seq == c1.seq && *cutoff_hash == c1.hash
    ));
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
    let out = a.ingest(&[c2.clone(), c3.clone()]);
    assert!(out.is_noop());
    assert_eq!(out.refused, 2);
    assert_eq!(a.texts(), vec!["c1"]);

    // b learns of the removal: nothing it already holds is deleted, but it
    // neither advertises nor forwards the part beyond the cut-off.
    let out = b.ingest(std::slice::from_ref(&removal));
    assert_eq!(out.removed_members, vec![c.id]);
    assert_eq!(b.texts(), vec!["c1", "c2", "c3"]);
    assert_eq!(b.active(), a.active());
    assert_eq!(b.store.version_vector().unwrap()[&c.id], c1.seq);
    assert!(!b.all_ops().iter().any(|op| op.id() == c2.id()));
    let c4 = c.text("c4");
    assert_eq!(b.ingest(std::slice::from_ref(&c4)).refused, 1);
    // A device that joins later gets c's log up to the cut-off, verified
    // backwards from the cut-off hash; a forged operation below it never
    // enters.
    let late = dev("late");
    let fake = c.forge(
        c1.seq,
        c1.prev,
        OpBody::Text {
            text: "fake".into(),
        },
    );
    late.join(&a);
    late.ingest(std::slice::from_ref(&fake));
    assert_eq!(late.texts(), vec!["c1"]);
}

/// Review 3, item 1: an admission that is not on its signer's log makes
/// nobody a member and stands in the way of nothing.
#[test]
fn an_admission_off_its_signers_log_counts_for_nothing() {
    let a = dev("a");
    let m = dev("m");
    let b = dev("b");
    m.join(&a);
    b.join(&a);
    sync_all(&[&a, &b, &m]);
    let x = dev("x");
    let (ms, _) = a.tip(&m.id);
    let loose = m.forge_add(ms + 1000, [9; 32], m.tags(&m.id)[0], &x.id);
    a.ingest(std::slice::from_ref(&loose));
    a.groups(&[vec![loose.clone()]]);
    b.ingest(std::slice::from_ref(&loose));
    assert!(!a.active().contains(&x.id) && !b.active().contains(&x.id));
    // m is removed like anybody else, by anybody.
    assert_eq!(a.remove(&m.id).len(), 1);
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
    sync(&a, &b);
    assert_eq!(b.active(), a.active());
    // The forged identity is shown the removal of the tag it hangs on.
    let proofs = a.store.rejection_proofs(&x.id, Some(&loose)).unwrap();
    assert!(proofs.iter().any(|g| g
        .last()
        .is_some_and(|op| op.as_removal(&a.circle()).is_some())));
}

/// Review 3, item 11: a device with several live tags is removed with one
/// removal each, or not at all.
#[test]
fn a_device_with_several_tags_is_removed_completely() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    a.add(&m);
    a.add(&m);
    assert_eq!(a.tags(&m.id).len(), 3);
    assert_eq!(a.remove(&m.id).len(), 3);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert!(matches!(
        a.store.append_member_remove(&a.sk, m.id),
        Err(Error::NotMember)
    ));
}

/// Second review, N1: the stolen device cuts a bystander (the founder)
/// below the admission of the device that removed it.
#[test]
fn n1_cutting_a_bystander_does_not_keep_the_attacker_in() {
    let a = dev("a");
    let c = dev("c");
    c.join(&a);
    let m1 = dev("m1");
    m1.join(&a);
    sync_all(&[&a, &c, &m1]);
    let x = dev("x");
    x.join(&a);
    sync_all(&[&a, &c, &x]);
    x.remove(&m1.id);
    sync_all(&[&a, &c, &x]);
    assert_eq!(c.active(), BTreeSet::from([a.id, c.id, x.id]));
    let cut = m1.tip(&a.id);
    let (ms, mh) = m1.tip(&m1.id);
    let r1 = m1.forge_removal(
        ms + 1,
        mh,
        m1.tags(&m1.id)[0],
        &a.id,
        m1.tags(&a.id)[0],
        cut,
    );
    c.groups(&[vec![r1]]);
    assert_eq!(c.view().members(), BTreeSet::from([c.id]));
    sync_all(&[&a, &c, &x]);
    for d in [&a, &c, &x] {
        assert_eq!(d.view().members(), BTreeSet::from([c.id]));
    }
    assert!(!a.is_in() && !x.is_in() && c.is_in());
}

/// Second review, N1b: a removal made long ago is not undone by cutting
/// its signer below it.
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
    let cut = x.tip(&a.id);
    let (xs, xh) = x.tip(&x.id);
    let r = x.forge_removal(xs + 1, xh, x.tags(&x.id)[0], &a.id, x.tags(&a.id)[0], cut);
    b.groups(&[vec![r]]);
    sync(&a, &b);
    for d in [&a, &b] {
        assert_eq!(d.view().members(), BTreeSet::from([b.id]));
    }
    assert_eq!(b.texts().len(), 5, "nothing is erased");
}

/// First review, finding 3: the removed device removes its remover, cut
/// as low as keeps its own admission. Both removals stand.
#[test]
fn a_counter_removal_takes_the_remover_out_and_brings_nobody_back() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    let add_b = b.join(&a);
    sync(&a, &b);
    m.join(&b);
    sync_all(&[&a, &b, &m]);
    a.text("a's history");
    sync_all(&[&a, &b, &m]);
    let rm_m = a.remove(&m.id).remove(0);
    let (ms, mh) = m.tip(&m.id);
    let at = a.store.op_at(&a.id, add_b.seq).unwrap().unwrap().hash;
    let rm_a = m.forge_removal(
        ms + 1,
        mh,
        m.tags(&m.id)[0],
        &a.id,
        m.tags(&a.id)[0],
        (add_b.seq, at),
    );
    let out = b.groups(&[vec![rm_a.clone()]]);
    assert_eq!(out.removed_members, vec![a.id]);
    assert!(!out.removed_self, "b's admission lies within the cut-off");
    // a's removal of m lies beyond a's cut-off, and counts all the same.
    b.groups(&[vec![rm_m]]);
    assert_eq!(b.active(), BTreeSet::from([b.id]));
    assert!(a.groups(&[vec![rm_a]]).removed_self);
    assert_eq!(b.texts(), vec!["a's history"]);
    // m signs on: it admits nobody, and its own log is closed.
    let x = dev("x");
    let add_x = m.forge_add(ms + 2, mh, m.tags(&m.id)[0], &x.id);
    b.ingest(std::slice::from_ref(&add_x));
    b.groups(&[vec![add_x]]);
    assert_eq!(b.active(), BTreeSet::from([b.id]));
}

/// Review 3, item 5: whatever removes a device, the device is handed the
/// whole certificate when it connects, however long the chain behind it.
#[test]
fn a_removed_device_is_handed_the_whole_certificate() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    b.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &m]);
    a.remove(&m.id);
    let (mut unit, last, auth) = mint_chain(&m, m.tags(&m.id)[0], &a, 100);
    let removal = last.forge_removal(2, [1; 32], auth, &b.id, a.tags(&b.id)[0], (0, ZERO));
    unit.push(removal.clone());
    assert!(a.groups(&[unit]).members_changed);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    let proofs = a.store.rejection_proofs(&b.id, None).unwrap();
    let cert = proofs
        .iter()
        .find(|g| g.last().is_some_and(|op| op.hash == removal.hash))
        .expect("the removal is there");
    assert_eq!(
        cert.len(),
        102,
        "m's admission, the 100 it minted, the removal: the whole chain"
    );
    assert_eq!(cert.last().unwrap().hash, removal.hash);
    assert!(b.is_in());
    assert!(a.refuses(&b).unwrap().removed_self);
}

/// Review 3, item 2: the certificates travel whole, however many there
/// are; no limit cuts an honest removal out.
#[test]
fn the_certificates_of_many_removals_all_travel() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    let victims: Vec<Dev> = (0..24)
        .map(|_| {
            let v = dev("v");
            v.join(&a);
            v
        })
        .collect();
    sync(&a, &m);
    a.remove(&m.id);
    let (chain, last, auth) = mint_chain(&m, m.tags(&m.id)[0], &a, 100);
    for (i, v) in victims.iter().enumerate() {
        let removal = last.forge_removal(
            2 + i as u64,
            [1; 32],
            auth,
            &v.id,
            a.tags(&v.id)[0],
            (0, ZERO),
        );
        let mut unit = chain.clone();
        unit.push(removal);
        a.groups(&[unit]);
    }
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    let tail = a.tail();
    assert!(tail.iter().map(Vec::len).sum::<usize>() > 2048);
    for v in &victims {
        assert!(tail.iter().any(|g| g
            .last()
            .and_then(|op| op.as_removal(&a.circle()))
            .is_some_and(|r| r.device == v.id)));
    }
    // A device that joins now, and one of the victims, see it all.
    let e = dev("e");
    e.join(&a);
    assert_eq!(e.active(), BTreeSet::from([a.id, e.id]));
    assert!(a.refuses(&victims[7]).unwrap().removed_self);
}

/// Review 3, item 4: what a device writes after it learned of a removal
/// is not applied (nor passed on) by a device that has not learned of it.
#[test]
fn content_does_not_travel_past_what_its_author_knew() {
    let a = dev("a");
    let c = dev("c");
    let d = dev("d");
    let m = dev("m");
    c.join(&a);
    d.join(&a);
    m.join(&a);
    sync_all(&[&a, &c, &d, &m]);
    a.remove(&m.id);
    sync(&a, &c);
    let secret = c.text("not for m");
    assert_eq!(secret.learned, a.tags(&m.id));
    // d gets c's text alone (as from the mailbox); it still takes m for a
    // member.
    let out = d.ingest(std::slice::from_ref(&secret));
    assert!(out.is_noop() && out.gated);
    assert!(d.active().contains(&m.id));
    assert!(d.texts().is_empty());
    m.pull(&d);
    assert!(m.texts().is_empty(), "nothing to pass on");
    // With the certificate (from anybody) the text is applied.
    let out = d.groups(&c.tail());
    assert_eq!(out.removed_members, vec![m.id]);
    assert_eq!(d.texts(), vec!["not for m"]);
    // The next operation of c announces nothing again.
    assert!(c.text("more").learned.is_empty());
}

/// Review 3, item 9: a tag that is void takes no further cut-offs; nothing
/// is kept, nothing is sent again.
#[test]
fn a_void_tag_takes_no_more_cut_offs() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    b.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &m]);
    a.remove(&m.id);
    let (ms, mh) = m.tip(&m.id);
    let (tm, tb) = (m.tags(&m.id)[0], a.tags(&b.id)[0]);
    let cut = |i: u64| m.forge_removal(ms + 1 + i, mh, tm, &b.id, tb, (1000 - i, [i as u8; 32]));
    assert!(a.groups(&[vec![cut(0)]]).tail_changed);
    assert!(a.groups(&[vec![cut(1)]]).tail_changed);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    let tail = a.tail().len();
    for i in 2..200 {
        let out = a.groups(&[vec![cut(i)]]);
        assert!(!out.tail_changed && !out.members_changed);
    }
    assert_eq!(a.tail().len(), tail);
}

/// Second review, N2 (and third, item 3): a removed device floods
/// certificates and minted identities; what is kept stays bounded by the
/// tags on the held logs, and a batch costs the same whatever came before.
#[test]
fn a_flood_is_bounded() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    let b = dev("b");
    b.join(&a);
    sync_all(&[&a, &b, &m]);
    a.remove(&m.id);
    let circle = a.circle();
    let tm = m.tags(&m.id)[0];
    let (ms, mh) = m.tip(&m.id);
    let rows = |d: &Dev, table: &str| -> i64 {
        d.store
            .lock()
            .unwrap()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    let before = (rows(&a, "mops"), rows(&a, "cuts"), rows(&a, "pending"));
    let mut seq = ms;
    let mut times = Vec::new();
    let started = std::time::Instant::now();
    const BATCHES: usize = 100;
    for _ in 0..BATCHES {
        let mut groups = Vec::new();
        let mut loose = Vec::new();
        for _ in 0..10 {
            // An identity minted beyond the cut-off, with an admission by
            // it, and removals: of itself, of a made-up tag, of a made-up
            // device under b's tag.
            let p_sk = SecretKey::generate();
            let p = DeviceId::from(p_sk.public());
            seq += 1;
            let mint = m.forge_add(seq, mh, tm, &p);
            let sign = |body: OpBody| Op::create(&p_sk, 1, hlc::compose(1, 0), ZERO, body).unwrap();
            let removal = |device: DeviceId, tag: Tag| {
                sign(OpBody::MemberRemove {
                    circle,
                    device,
                    auth: mint.hash,
                    tags: vec![tag],
                    cutoff_seq: 0,
                    cutoff_hash: ZERO,
                })
            };
            groups.push(vec![mint.clone(), removal(p, mint.hash)]);
            groups.push(vec![mint.clone(), removal(p, [3; 32])]);
            groups.push(vec![mint.clone(), removal(p, a.tags(&b.id)[0])]);
            loose.push(mint);
        }
        let t = std::time::Instant::now();
        a.groups(&groups);
        a.ingest(&loose);
        times.push(t.elapsed());
    }
    let total = started.elapsed();
    let after = (rows(&a, "mops"), rows(&a, "cuts"), rows(&a, "pending"));
    let early: std::time::Duration = times[5..15].iter().sum();
    let late: std::time::Duration = times[BATCHES - 10..].iter().sum();
    eprintln!(
        "flood: {} groups and {} loose admissions in {BATCHES} batches: {total:?}; ten batches early {early:?}, at the end {late:?}; kept (mops, cuts, pending) {before:?} -> {after:?}",
        BATCHES * 30,
        BATCHES * 10
    );
    assert_eq!(before, after, "nothing of it is kept");
    assert!(late <= early * 3 + std::time::Duration::from_millis(200));
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
}

/// Second review, N6 and third, item 12: a cut-off whose hash matches
/// nothing, or belongs to another position. The removal counts; what hangs
/// below cannot be verified and is out, for good (not "undecided").
#[test]
fn a_cut_off_that_cannot_be_right_is_dead_not_pending() {
    let a = dev("a");
    let m = dev("m");
    let d = dev("d");
    m.join(&a);
    d.join(&a);
    sync_all(&[&a, &m, &d]);
    let m1 = m.text("m1");
    let z = dev("z");
    let add_z = z.join(&m);
    let m2 = m.text("m2");
    a.pull(&m);
    assert!(a.active().contains(&z.id));
    // a (by hand): "m's log counts up to m2's position", with the hash of
    // the operation before it.
    let (a_seq, a_tip) = a.tip(&a.id);
    let wrong = a.forge_removal(
        a_seq + 1,
        a_tip,
        a.tags(&a.id)[0],
        &m.id,
        a.tags(&m.id)[0],
        (m2.seq, add_z.hash),
    );
    // d holds nothing of m's log beyond its start: for it the cut-off is
    // undecided at first.
    d.ingest(std::slice::from_ref(&wrong));
    assert!(!d.active().contains(&m.id));
    let (cut_seq, cut_hash) = (m2.seq, add_z.hash);
    let pin = |dev: &Dev| pin_state(&dev.store.lock().unwrap(), &m.id, cut_seq, &cut_hash).unwrap();
    assert_eq!(pin(&d), Pin::Open);
    // Then m's operations arrive: the hash is that of another position.
    d.ingest(&[m1, add_z.clone(), m2]);
    assert_eq!(pin(&d), Pin::Contradicted);
    assert!(!d.active().contains(&z.id));
    assert!(
        d.store.max_seq(&m.id).unwrap() < add_z.seq,
        "nothing of it entered"
    );
    // a, who holds m's log, sees the contradiction at once.
    a.ingest(std::slice::from_ref(&wrong));
    assert_eq!(pin(&a), Pin::Contradicted);
    assert!(!a.active().contains(&z.id));
    assert!(
        !a.all_ops().iter().any(|op| op.author == m.id),
        "not passed on either"
    );
}

/// Review 3, item 8: operations of a removed device below its cut-off that
/// arrive in an order that never completes the chain cost no walk each.
#[test]
fn a_cut_log_arriving_out_of_order_costs_little() {
    let a = dev("a");
    let m = dev("m");
    let d = dev("d");
    m.join(&a);
    d.join(&a);
    sync_all(&[&a, &m, &d]);
    const N: usize = 1500;
    let texts: Vec<Op> = (0..N).map(|i| m.text(&format!("t{i}"))).collect();
    a.ingest(&texts);
    let removal = a.remove(&m.id).remove(0);
    d.ingest(std::slice::from_ref(&removal));
    let started = std::time::Instant::now();
    // Newest first, without the oldest; then everything once more.
    for round in 0..2 {
        for op in texts[1..].iter().rev() {
            d.ingest(std::slice::from_ref(op));
        }
        assert!(d.texts().is_empty(), "round {round}");
    }
    let elapsed = started.elapsed();
    eprintln!(
        "cut log: {} single-operation batches that complete nothing: {elapsed:?}",
        2 * (N - 1)
    );
    assert!(elapsed < std::time::Duration::from_secs(20), "{elapsed:?}");
    d.ingest(std::slice::from_ref(&texts[0]));
    assert_eq!(d.store.max_seq(&m.id).unwrap(), texts[N - 1].seq);
}

#[test]
fn waiting_area_statistics_rows_do_not_pile_up() {
    let a = dev("a");
    for i in 0..300u32 {
        let sk = SecretKey::generate();
        let op = Op::create(
            &sk,
            5,
            1,
            [7; 32],
            OpBody::Text {
                text: format!("{i}"),
            },
        )
        .unwrap();
        assert_eq!(a.ingest(std::slice::from_ref(&op)).deferred.len(), 1);
    }
    let rows = |d: &Dev| -> i64 {
        d.store
            .lock()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM pending_stats WHERE author != x''",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(rows(&a), 300);
    a.store
        .lock()
        .unwrap()
        .execute("DELETE FROM pending", [])
        .unwrap();
    assert_eq!(rows(&a), 0);
}

/// Review 3, item 6: a member that shows different logs to different
/// devices is found out when the two compare the ends of their logs; the
/// proof travels, and once the member is removed its tag is void for all.
#[test]
fn a_member_showing_different_logs_is_found_out() {
    let a = dev("a");
    let b = dev("b");
    let m = dev("m");
    b.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &m]);
    let z = dev("z");
    let (ms, mh) = a.tip(&m.id);
    let to_a = m.forge_add(ms + 1, mh, m.tags(&m.id)[0], &z.id);
    let to_b = m.forge(
        ms + 1,
        mh,
        OpBody::Text {
            text: "for b".into(),
        },
    );
    a.ingest(std::slice::from_ref(&to_a));
    b.ingest(std::slice::from_ref(&to_b));
    assert!(a.active().contains(&z.id) && !b.active().contains(&z.id));
    // b tells a where its copy of m's log ends; a holds something else.
    let tips = b.store.version_tips().unwrap();
    let (_, seq, tip) = tips.iter().find(|(d, _, _)| *d == m.id).copied().unwrap();
    let ours = a.store.tip_conflict(&m.id, seq, &tip).unwrap().unwrap();
    assert_eq!(ours.hash, to_a.hash);
    let out = b.ingest(std::slice::from_ref(&ours));
    assert_eq!(out.forked, vec![m.id]);
    assert!(out.tail_changed);
    assert_eq!(a.groups(&b.tail()).forked, vec![m.id]);
    // m is still a member: nobody removed it. Once somebody does, nothing
    // it signed under that tag counts, on either side.
    assert!(a.active().contains(&m.id));
    a.remove(&m.id);
    sync(&a, &b);
    assert_eq!(a.view().members(), BTreeSet::from([a.id, b.id]));
    assert_eq!(b.view().members(), a.view().members());
    assert_eq!(b.texts(), vec!["for b"], "nothing is replaced");
}

/// A cut-off that does not fit the log of the device it cuts (beyond its
/// end, or another hash) leaves the devices below undecided. The device
/// itself knows better: it answers with a removal of its own tag, which
/// voids it, and everybody below is told they are out.
#[test]
fn a_device_cut_beyond_its_log_settles_it() {
    let a = dev("a");
    let b = dev("b");
    let d = dev("d");
    let m = dev("m");
    b.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &m]);
    d.join(&b);
    sync_all(&[&a, &b, &d, &m]);
    a.remove(&m.id);
    sync_all(&[&a, &b, &d]);
    let (ms, mh) = m.tip(&m.id);
    let beyond = m.forge_removal(
        ms + 1,
        mh,
        m.tags(&m.id)[0],
        &b.id,
        a.tags(&b.id)[0],
        (1_000_000, [0x42; 32]),
    );
    a.groups(&[vec![beyond.clone()]]);
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    d.groups(&[vec![beyond]]);
    assert!(d.is_in(), "d cannot tell yet");
    // b is told, sees that the cut-off is not its log, and says so.
    assert!(a.refuses(&b).unwrap().removed_self);
    assert!(b.store.farewell(&b.sk).unwrap());
    assert!(b.store.leaving().unwrap());
    // b's next connection attempt carries it; then d is told for good.
    a.groups(&b.store.own_removals().unwrap());
    assert!(a.refuses(&d).unwrap().removed_self);
    assert!(!d.is_in());
    // Leaving from that moment on: it never sees its old circle without
    // itself.
    assert!(d.store.leaving().unwrap() && d.active().contains(&d.id));
}

/// Review 3, item 10: leaving is not done until a member has been told.
#[test]
fn leaving_lasts_until_a_member_knows() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    b.text("b's own");
    let (ops, _) = b.store.begin_leave(&b.sk).unwrap();
    assert_eq!(ops.len(), 1);
    assert!(b.store.leaving().unwrap());
    assert!(
        b.active().contains(&b.id),
        "still the old circle, so the removal can be delivered"
    );
    assert_eq!(b.circle(), a.circle());
    // It travels with b's log, or in what b presents when it connects.
    a.groups(&b.store.own_removals().unwrap());
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    assert!(a.refuses(&b).is_some());
    b.store.reset_to_solo().unwrap();
    assert!(!b.store.leaving().unwrap());
    assert_eq!(b.texts(), vec!["b's own"]);
}

/// Fourth review, item 1 (s1 / t7): a certificate is verified with the
/// admissions this device holds as well as those it was handed; what is
/// kept and passed on is the whole chain, so that a device that holds none
/// of it can verify it too.
#[test]
fn a_certificate_is_passed_on_whole() {
    let a = dev("a");
    let b = dev("b");
    let h = dev("h");
    let m = dev("m");
    b.join(&a);
    h.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &h, &m]);
    // m admits k; only h gets to see that part of m's log.
    let k = dev("k");
    let add_k = k.join(&m);
    h.pull(&m);
    assert!(h.active().contains(&k.id));
    // a removes m, cutting before that admission.
    a.remove(&m.id);
    sync(&a, &b);
    h.pull(&a);
    assert!(!h.active().contains(&k.id) && !h.active().contains(&m.id));
    // k is rooted all the same. It removes b and shows that to h alone,
    // without the admissions that root it (h holds them).
    let (ks, kh) = k.tip(&k.id);
    let removal = k.forge_removal(ks + 1, kh, add_k.hash, &b.id, h.tags(&b.id)[0], (0, ZERO));
    assert!(h.groups(&[vec![removal.clone()]]).members_changed);
    assert!(!h.active().contains(&b.id));
    let kept = h
        .tail()
        .into_iter()
        .find(|g| g.last().is_some_and(|op| op.hash == removal.hash))
        .unwrap();
    assert_eq!(kept.len(), 3, "m's admission, k's admission, the removal");
    // A device that holds none of it can verify it.
    let fresh = dev("fresh");
    {
        let mut conn = fresh.store.lock().unwrap();
        let tx = conn.transaction().unwrap();
        meta_set(&tx, "circle_id", a.circle().as_bytes()).unwrap();
        meta_set(&tx, "founder", a.id.as_bytes()).unwrap();
        evaluate_members(&tx, fresh.id).unwrap();
        tx.commit().unwrap();
    }
    fresh.ingest(&a.all_ops());
    assert!(fresh.groups(std::slice::from_ref(&kept)).members_changed);
    // Everybody else can verify it too, and h's later operations (which
    // say that b's tag is removed) are applied everywhere.
    h.text("after");
    a.pull(&h);
    b.pull(&h);
    assert_eq!(a.view().members(), h.view().members());
    assert!(a.texts().contains(&"after".to_string()));
    // The same aimed at h itself (s2): h shows the others why it is out,
    // and recognizes its removal in a refusal.
    let (ks, kh) = k.tip(&k.id);
    let at_h = k.forge_removal(ks + 2, kh, add_k.hash, &h.id, a.tags(&h.id)[0], (0, ZERO));
    let out = h.groups(&[vec![at_h.clone()]]);
    assert!(out.removed_self);
    h.store.farewell(&h.sk).unwrap();
    a.groups(&h.store.own_removals().unwrap());
    assert!(!a.active().contains(&h.id));
    let shown: Vec<Tag> = a
        .store
        .rejection_proofs(&h.id, None)
        .unwrap()
        .iter()
        .filter_map(|g| g.last().map(|op| op.hash))
        .collect();
    assert!(h.store.farewell_delivered(&shown).unwrap());
    assert!(!h.store.farewell_delivered(&[[9; 32]]).unwrap());
    assert!(!h.store.farewell_delivered(&[]).unwrap());
}

/// Fourth review, item 3 (t8): a device whose admission sits at a forked
/// position is handed the proof of the fork *and* the certificates.
#[test]
fn a_refusal_carries_the_fork_and_the_certificates() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    sync(&a, &m);
    let (ms, mh) = a.tip(&m.id);
    // m admits n at a position where it shows a something else.
    let n = dev("n");
    n.join(&m);
    a.ingest(&[m.forge(
        ms + 1,
        mh,
        OpBody::Text {
            text: "to a".into(),
        },
    )]);
    a.remove(&m.id);
    assert!(n.is_in());
    let proof = Op::verify(&n.store.membership_proof().unwrap().unwrap()).unwrap();
    let proofs = a.store.rejection_proofs(&n.id, Some(&proof)).unwrap();
    assert!(proofs
        .iter()
        .any(|g| g.len() == 2 && g[0].seq == g[1].seq && g[0].author == m.id));
    assert!(proofs.iter().any(|g| g
        .last()
        .is_some_and(|op| op.as_removal(&a.circle()).is_some())));
    assert!(a.refuses(&n).unwrap().removed_self);
}

/// Fourth review, item 4 (p4c): tags a member announces as removed that
/// are on no log held here are noted (32 bytes each, limited per author),
/// never turned into certificates, and never announced again by this
/// device. An author beyond the limit is not applied any further.
#[test]
fn announced_tags_that_do_not_exist_are_bounded_and_not_echoed() {
    let a = dev("a");
    let m = dev("m");
    m.join(&a);
    sync(&a, &m);
    let rows = |table: &str| -> i64 {
        a.store
            .lock()
            .unwrap()
            .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    };
    let (mut seq, mut prev) = a.tip(&m.id);
    let mut applied = 0;
    for i in 0..12u32 {
        let learned: Vec<Tag> = (0..128u32)
            .map(|j| {
                let mut t = [0x5a; 32];
                t[..4].copy_from_slice(&(i * 128 + j).to_be_bytes());
                t
            })
            .collect();
        let op = Op::create_with(
            &m.sk,
            seq + 1,
            hlc::compose(1, 0),
            prev,
            learned,
            Some(OpBody::Text {
                text: format!("m{i}"),
            }),
        )
        .unwrap();
        seq += 1;
        prev = op.hash;
        // With a "certificate" for one of them: not kept (not on a log).
        let fake = m.forge_removal(
            1_000_000 + u64::from(i),
            [1; 32],
            m.tags(&m.id)[0],
            &a.id,
            op.learned[0],
            (0, ZERO),
        );
        a.groups(&[vec![fake]]);
        if !a.ingest(std::slice::from_ref(&op)).is_noop() {
            applied += 1;
        }
    }
    assert_eq!(applied, 8, "1024 tags; then no more of this author");
    assert_eq!(rows("noted"), MAX_NOTED_PER_AUTHOR);
    assert_eq!(rows("cuts"), 0);
    assert_eq!(a.store.stalled_author().unwrap(), Some(m.id));
    assert!(a.text("a goes on").learned.is_empty(), "nothing to pass on");
    assert!(a.is_in());
}

/// A tag announced as removed before its admission was held here does not
/// count when the admission arrives without a removal: content must not
/// reach a device its author knew to be out. It ends when the announcer
/// is no longer a member (or a removal arrives).
#[test]
fn an_announced_tag_does_not_count_before_its_removal_is_known() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    c.join(&a);
    sync_all(&[&a, &b, &c]);
    let z = dev("z");
    let add_z = z.join(&b);
    // c (by hand) announces z's tag as removed; a has not seen b's log.
    let (cs, ch) = a.tip(&c.id);
    let said = Op::create_with(
        &c.sk,
        cs + 1,
        hlc::compose(1, 0),
        ch,
        vec![add_z.hash],
        Some(OpBody::Text {
            text: "after z was removed".into(),
        }),
    )
    .unwrap();
    assert!(!a.ingest(std::slice::from_ref(&said)).is_noop());
    // b's log arrives: the admission is there, no removal is known.
    let out = a.ingest(&b.all_ops());
    assert!(!a.active().contains(&z.id), "held back");
    assert!(out.gated, "the certificate is asked for");
    // c is removed: what it said no longer holds z back.
    a.remove(&c.id);
    assert!(a.active().contains(&z.id));
}

/// A join that does not complete leaves nothing behind of what it brought
/// in, except what was already downloaded.
#[test]
fn a_failed_join_is_undone() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    b.text("b's text");
    sync(&a, &b);
    let j = dev("j");
    j.text("j's own");
    let add = b.add(&j);
    j.store
        .begin_join(&b.store.snapshot().unwrap(), &add, b.id, now())
        .unwrap();
    // Only a's log arrives; b's (which shows the admission) does not: the
    // host went away.
    let a_log = a
        .store
        .ops_after(&a.id, 0, u64::MAX, 1000, usize::MAX)
        .unwrap();
    j.ingest(&a_log);
    assert!(j.store.max_seq(&a.id).unwrap() > 0);
    assert_eq!(j.store.joining().unwrap(), Some(b.id));
    j.store.rollback_join().unwrap();
    j.store.reset_to_solo().unwrap();
    assert_eq!(j.store.max_seq(&a.id).unwrap(), 0);
    assert_eq!(j.texts(), vec!["j's own"]);
    assert_eq!(j.active(), BTreeSet::from([j.id]));

    // The same, but a file of a's was downloaded meanwhile (it is in
    // `files/`): a's log stays, so the file keeps its entry.
    let k = dev("k");
    let add = b.add(&k);
    k.store
        .begin_join(&b.store.snapshot().unwrap(), &add, b.id, now())
        .unwrap();
    k.ingest(&a_log);
    let seq = k.store.max_seq(&a.id).unwrap();
    k.store
        .lock()
        .unwrap()
        .execute(
            "INSERT INTO files (author, seq, state, local_path, src_size) VALUES (?1, ?2, 'done', 'files/x.bin', 4)",
            params![blob(&a.id), to_i64(seq).unwrap()],
        )
        .unwrap();
    k.store.rollback_join().unwrap();
    k.store.reset_to_solo().unwrap();
    assert_eq!(k.store.max_seq(&a.id).unwrap(), seq, "kept");
    assert!(k.store.file(&ItemId::new(a.id, seq)).unwrap().is_some());
}

// ---------------------------------------------------------------- schedules

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

/// One honest circle, a member that goes bad, and what it forges; all of
/// it delivered in a random schedule (whole sync sessions, logs without
/// certificates, single operations as from the mailbox, certificates
/// alone, attacks to random devices, connection attempts). Afterwards the
/// honest devices talk until nothing changes. Returns a description when
/// they do not end up agreeing.
fn run_schedule(rng: &mut Rng) -> std::result::Result<(), String> {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    let d = dev("d");
    let m = dev("m");
    b.join(&a);
    c.join(&a);
    m.join(&a);
    sync_all(&[&a, &b, &c, &m]);
    d.join(&b);
    sync_all(&[&a, &b, &c, &d, &m]);
    let x = dev("x");
    // -- from here on m does as it likes --
    let tm = m.tags(&m.id)[0];
    let (ms, mh) = m.tip(&m.id);
    let fork_a = m.forge(
        ms + 1,
        mh,
        OpBody::Text {
            text: "fork a".into(),
        },
    );
    let fork_b = m.forge(
        ms + 1,
        mh,
        OpBody::Text {
            text: "fork b".into(),
        },
    );
    let honest: Vec<&Dev> = vec![&a, &b, &c, &d, &x];
    x.join(&a);
    if rng.chance(70) {
        sync_all(&[&a, &b, &x]);
    }
    // What the honest devices do.
    if rng.chance(80) {
        let _ = x.store.append_member_remove(&x.sk, m.id);
    }
    if rng.chance(50) {
        a.ingest(std::slice::from_ref(&fork_a));
        let _ = a.store.append_member_remove(&a.sk, m.id);
    }
    b.text("b writes");
    c.text("c writes");
    if rng.chance(30) {
        let _ = c.store.append_member_remove(&c.sk, d.id);
    }
    // What m forges.
    let (mint, puppet_dev, puppet_tag) = mint_chain(&m, tm, &a, 1 + rng.below(3));
    let cut_a = {
        let upto = m.tip(&a.id);
        let seq = 1 + rng.below(upto.0 as usize) as u64;
        let hash = a.store.op_at(&a.id, seq).unwrap().unwrap().hash;
        m.forge_removal(
            ms + 2,
            fork_a.hash,
            tm,
            &a.id,
            m.tags(&a.id)[0],
            (seq, hash),
        )
    };
    let mut attacks: Vec<Vec<Op>> = vec![vec![fork_a.clone()], vec![fork_b.clone()], vec![cut_a]];
    let with_mint = |op: Op| {
        let mut g = mint.clone();
        g.push(op);
        g
    };
    attacks.push(with_mint(puppet_dev.forge_removal(
        2,
        [1; 32],
        puppet_tag,
        &x.id,
        x.tags(&x.id)[0],
        (0, ZERO),
    )));
    attacks.push(with_mint(puppet_dev.forge_removal(
        3,
        [1; 32],
        puppet_tag,
        &m.id,
        tm,
        (ms + 1, fork_b.hash),
    )));
    attacks.push(with_mint(puppet_dev.forge_removal(
        4,
        [1; 32],
        puppet_tag,
        &b.id,
        m.tags(&b.id)[0],
        if rng.chance(50) {
            (1, [0x42; 32])
        } else {
            (1_000_000, [0x42; 32])
        },
    )));
    attacks.push(vec![m.forge_add(ms + 50, [5; 32], tm, &puppet(&a).id)]);
    let told = |dev: &Dev, out: &Outcome| {
        if out.removed_self {
            let _ = dev.store.farewell(&dev.sk);
        }
    };
    let dial = |x: &Dev, y: &Dev| {
        // x connects to y: y takes in what x presents, then accepts or
        // refuses with an explanation.
        if !y.is_in() || y.store.leaving().unwrap() {
            return;
        }
        told(y, &y.groups(&x.store.own_removals().unwrap()));
        if !y.is_in() || y.store.leaving().unwrap() {
            return;
        }
        if y.active().contains(&x.id) {
            if x.active().contains(&y.id) {
                let out = x.groups(&y.tail());
                told(x, &out);
                let out = x.ingest(&y.all_ops());
                told(x, &out);
                let out = x.groups(&y.tail());
                told(x, &out);
            }
        } else if let Some(out) = y.refuses(x) {
            told(x, &out);
        }
    };
    for _ in 0..(20 + rng.below(40)) {
        let x = honest[rng.below(honest.len())];
        let y = honest[rng.below(honest.len())];
        match rng.below(6) {
            0 | 1 => {
                if x.id != y.id {
                    dial(x, y);
                }
            }
            2 => {
                // Some operations of y's logs, in any order, no certificates.
                let mut ops = y.all_ops();
                for i in (1..ops.len()).rev() {
                    ops.swap(i, rng.below(i + 1));
                }
                ops.truncate(1 + rng.below(ops.len().max(1)));
                let out = x.ingest(&ops);
                told(x, &out);
            }
            3 => {
                let out = x.groups(&y.tail());
                told(x, &out);
            }
            _ => {
                let attack = &attacks[rng.below(attacks.len())];
                let out = if rng.chance(50) {
                    x.groups(std::slice::from_ref(attack))
                } else {
                    x.ingest(attack)
                };
                told(x, &out);
            }
        }
    }
    // Everybody talks to everybody until nothing changes.
    for _ in 0..6 {
        for x in &honest {
            for y in &honest {
                if x.id != y.id {
                    dial(x, y);
                }
            }
        }
    }
    let name = |id: &DeviceId| {
        [
            ("a", &a),
            ("b", &b),
            ("c", &c),
            ("d", &d),
            ("x", &x),
            ("m", &m),
        ]
        .iter()
        .find(|(_, dev)| dev.id == *id)
        .map(|(n, _)| *n)
        .unwrap_or("forged")
    };
    let show = |dev: &Dev| -> String {
        let mut names: Vec<&str> = dev.view().members().iter().map(name).collect();
        names.sort();
        format!(
            "{}{}:{{{}}}",
            name(&dev.id),
            if dev.is_in() { "" } else { "(out)" },
            names.join(",")
        )
    };
    let state: Vec<String> = honest.iter().map(|d| show(d)).collect();
    let inside: Vec<&&Dev> = honest
        .iter()
        .filter(|d| d.is_in() && !d.store.leaving().unwrap())
        .collect();
    for dev in &inside {
        let members = dev.view().members();
        if members.contains(&m.id) && inside.iter().any(|o| !o.view().members().contains(&m.id)) {
            return Err(format!("m is in for some: {state:?}"));
        }
        if members.contains(&m.id) {
            // Nobody removed m. It is a member and does as it likes: it
            // admits whom it wants and shows different logs to different
            // devices, which then differ until it is removed.
            continue;
        }
        if members.iter().any(|id| name(id) == "forged") {
            return Err(format!("a forged identity is a member: {state:?}"));
        }
        if !members.contains(&dev.id) {
            return Err(format!(
                "a device that is in does not list itself: {state:?}"
            ));
        }
        if inside.iter().any(|o| o.view().members() != members) {
            return Err(format!("member lists differ: {state:?}"));
        }
    }
    // Whoever the devices inside do not list knows it is out.
    if let Some(first) = inside
        .first()
        .filter(|d| !d.view().members().contains(&m.id))
    {
        let members = first.view().members();
        for dev in &honest {
            if !members.contains(&dev.id) && dev.is_in() && !dev.store.leaving().unwrap() {
                return Err(format!("a device that is out was not told: {state:?}"));
            }
        }
    }
    Ok(())
}

#[test]
fn random_schedules_converge() {
    let trials: usize = std::env::var("FERRYBEAM_SCHEDULES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(150);
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let started = std::time::Instant::now();
    for trial in 0..trials {
        let seed = rng.next() | 1;
        if let Err(what) = run_schedule(&mut Rng(seed)) {
            panic!("schedule {trial} (seed {seed:#x}): {what}");
        }
    }
    eprintln!(
        "{trials} random schedules converged in {:?}",
        started.elapsed()
    );
}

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

/// Older layouts are refused (not released yet: no upgrades), with a
/// message that says what to do.
#[test]
fn older_layouts_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ferrybeam.db");
    let id = DeviceId::from(SecretKey::generate().public());
    {
        let store = Store::open(&path, id).unwrap();
        store.ensure_circle("a", Platform::Cli).unwrap();
        store.close();
    }
    assert!(Store::open(&path, id).is_ok());
    for old in [3, 4, 5] {
        {
            let conn = Connection::open(&path).unwrap();
            conn.pragma_update(None, "user_version", old).unwrap();
        }
        match Store::open(&path, id) {
            Err(Error::Storage(message)) => assert!(message.contains("delete the data directory")),
            other => panic!("layout {old}: {other:?}"),
        }
    }
}
