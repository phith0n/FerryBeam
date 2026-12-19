//! Unit tests of the ledger (membership log): hash chains, merging,
//! membership.
//!
//! The membership rules themselves are tested in `membership.rs`; here the
//! same situations are played through real signed operations and the
//! database, including the attacks found in review. The ledger holds no
//! content any more: where a test needs an ordinary entry in a log it
//! writes a `DeviceInfo` operation (a "note", see `Dev::note`). Messages
//! are tested in `store_msgs_tests.rs`.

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
        learned: Vec::new(),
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

#[test]
fn operations_of_unknown_devices_wait_and_are_not_applied() {
    let a = dev("a");
    let stranger = dev("stranger");
    let op = stranger.note("hello from outside");
    let out = a.ingest(std::slice::from_ref(&op));
    assert!(out.is_noop());
    assert_eq!(out.deferred.len(), 1);
    assert!(a.notes().is_empty());
    assert!(!a.store.version_vector().unwrap().contains_key(&stranger.id));
    // Once the device is admitted, what it wrote before flows in.
    stranger.join(&a);
    assert_eq!(a.notes(), vec!["hello from outside"]);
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
    let c1 = c.note("c1");
    let c2 = c.note("c2");
    let c3 = c.note("c3");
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
    assert_eq!(a.notes(), vec!["c1"]);

    // b learns of the removal: nothing it already holds is deleted, but it
    // neither advertises nor forwards the part beyond the cut-off.
    let out = b.ingest(std::slice::from_ref(&removal));
    assert_eq!(out.removed_members, vec![c.id]);
    assert_eq!(b.notes(), vec!["c1", "c2", "c3"]);
    assert_eq!(b.active(), a.active());
    assert_eq!(b.store.version_vector().unwrap()[&c.id], c1.seq);
    assert!(!b.all_ops().iter().any(|op| op.id() == c2.id()));
    let c4 = c.note("c4");
    assert_eq!(b.ingest(std::slice::from_ref(&c4)).refused, 1);
    // A device that joins later gets c's log up to the cut-off, verified
    // backwards from the cut-off hash; a forged operation below it never
    // enters.
    let late = dev("late");
    let fake = c.forge(c1.seq, c1.prev, note_body("fake"));
    late.join(&a);
    late.ingest(std::slice::from_ref(&fake));
    assert_eq!(late.notes(), vec!["c1"]);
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
        a.note(&format!("note {i}"));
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
    assert_eq!(b.notes().len(), 5, "nothing is erased");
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
    a.note("a's history");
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
    assert_eq!(b.notes(), vec!["a's history"]);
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
    let secret = c.note("not for m");
    assert_eq!(secret.learned, a.tags(&m.id));
    // d gets c's text alone (as from the mailbox); it still takes m for a
    // member.
    let out = d.ingest(std::slice::from_ref(&secret));
    assert!(out.is_noop() && out.gated);
    assert!(d.active().contains(&m.id));
    assert!(d.notes().is_empty());
    m.pull(&d);
    assert!(m.notes().is_empty(), "nothing to pass on");
    // With the certificate (from anybody) the text is applied.
    let out = d.groups(&c.tail());
    assert_eq!(out.removed_members, vec![m.id]);
    assert_eq!(d.notes(), vec!["not for m"]);
    // The next operation of c announces nothing again.
    assert!(c.note("more").learned.is_empty());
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
    let m1 = m.note("m1");
    let z = dev("z");
    let add_z = z.join(&m);
    let m2 = m.note("m2");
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
    let texts: Vec<Op> = (0..N).map(|i| m.note(&format!("t{i}"))).collect();
    a.ingest(&texts);
    let removal = a.remove(&m.id).remove(0);
    d.ingest(std::slice::from_ref(&removal));
    let started = std::time::Instant::now();
    // Newest first, without the oldest; then everything once more.
    for round in 0..2 {
        for op in texts[1..].iter().rev() {
            d.ingest(std::slice::from_ref(op));
        }
        assert!(d.notes().is_empty(), "round {round}");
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
        let op = Op::create(&sk, 5, 1, [7; 32], note_body(&format!("{i}"))).unwrap();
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
    let to_b = m.forge(ms + 1, mh, note_body("for b"));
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
    assert_eq!(b.notes(), vec!["for b"], "nothing is replaced");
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
    b.note("b's own");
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
    assert_eq!(b.notes(), vec!["b's own"]);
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
    h.note("after");
    a.pull(&h);
    b.pull(&h);
    assert_eq!(a.view().members(), h.view().members());
    assert!(a.notes().contains(&"after".to_string()));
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
    a.ingest(&[m.forge(ms + 1, mh, note_body("to a"))]);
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
            Some(note_body(&format!("m{i}"))),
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
    assert!(a.note("a goes on").learned.is_empty(), "nothing to pass on");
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
        Some(note_body("after z was removed")),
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
/// in. (The exception for authors of files downloaded meanwhile is gone:
/// the ledger holds no files, and nothing can be received while joining.)
#[test]
fn a_failed_join_is_undone() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    b.note("b's text");
    sync(&a, &b);
    let j = dev("j");
    j.note("j's own");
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
    assert_eq!(j.notes(), vec!["j's own"]);
    assert_eq!(j.active(), BTreeSet::from([j.id]));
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
    let fork_a = m.forge(ms + 1, mh, note_body("fork a"));
    let fork_b = m.forge(ms + 1, mh, note_body("fork b"));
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
    b.note("b writes");
    c.note("c writes");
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
            let out = a.store.ingest(&[op], at).unwrap();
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
    let out = a.store.ingest(&[again], 5_000).unwrap();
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
    let ops: Vec<Op> = (0..5).map(|i| stranger.note(&format!("t{i}"))).collect();
    let out = a.ingest(&ops);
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
    // Admitted: the waiting operations are committed and leave the area.
    stranger.join(&a);
    assert_eq!(a.notes().len(), 5);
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
    // While leaving nothing is sent.
    a.store.begin_leave(&a.sk).unwrap();
    assert!(matches!(
        a.store.send_msgs(&a.sk, &SendTo::All, text()),
        Err(Error::InvalidState(_))
    ));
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
    // From a device that is not a member.
    let x = dev("x");
    let stranger = x.forge_msg(circle, 5, vec![b.id], MsgBody::Text { text: "hi".into() });
    assert_eq!(
        b.hear(std::slice::from_ref(&stranger), Some(x.id)),
        vec![Verdict::Refused]
    );
    assert_eq!(b.hear(&[stranger], None), vec![Verdict::Refused]);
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
    b.store.reset_to_solo().unwrap();
    a.store.reset_to_solo().unwrap();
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
    let cancelled = a.store.reset_to_solo().unwrap();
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
    assert_eq!(a.delivery(&text, &b.id), DeliveryState::Mailed);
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
    assert_eq!(ack(&b, &file, FileDone), vec![file.id()]);
    assert_eq!(a.delivery(&file, &b.id), DeliveryState::Fetched);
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
        DeliveryState::Mailed,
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

/// Decision of 2026-11-18 (`docs/p2p-design.md` 6.4): only a recipient that
/// is out for good loses its undelivered messages. One whose standing is
/// merely undecided here (its admission lies below a cut-off beyond the log
/// held here) keeps them waiting: nothing goes to it, nothing of it is
/// taken in, and once the log arrives and it counts again they go.
#[test]
fn p2_an_undecided_recipient_keeps_its_deliveries() {
    let (a, b, c) = trio();
    // d joins through b: its admission is on b's log.
    let d = dev("d");
    d.join(&b);
    d.note("d");
    sync_all(&[&a, &b, &c, &d]);
    assert!(a.active().contains(&d.id));
    // b writes on; c gets that part of b's log, a does not.
    b.note("b1");
    b.note("b2");
    c.pull(&b);
    let msg = a.say(SendTo::All, "for everybody");
    assert_eq!(msg.recipients.len(), 3);
    // c removes b at the end of the log c holds: beyond what a holds, so
    // for a the cut-off cannot be checked yet and d hangs below it.
    let removal = c.remove(&b.id).remove(0);
    a.ingest(std::slice::from_ref(&removal));
    assert!(!a.active().contains(&b.id));
    assert!(
        !a.active().contains(&d.id),
        "d is undecided: not a member now"
    );
    assert_eq!(
        a.delivery(&msg, &b.id),
        DeliveryState::Cancelled,
        "b is out for good"
    );
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Waiting, "kept");
    assert_eq!(a.delivery(&msg, &c.id), DeliveryState::Waiting);
    // Meanwhile nothing of d is taken in, and nothing is answered (review
    // finding L1: the reason is a passing one, d tries again later).
    let from_d = d.say(SendTo::Devices(vec![a.id]), "from d");
    assert_eq!(
        a.hear(std::slice::from_ref(&from_d), Some(d.id)),
        vec![Verdict::Later]
    );
    assert!(!a.holds(&from_d.id()));
    assert_eq!(d.delivery(&from_d, &a.id), DeliveryState::Waiting);
    // The rest of b's log arrives: the cut-off checks out, d counts again,
    // and what waited for it goes.
    a.pull(&c);
    assert!(a.active().contains(&d.id));
    assert!(!a.active().contains(&b.id));
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Waiting);
    assert!(a
        .store
        .outgoing_to(&d.id)
        .unwrap()
        .iter()
        .any(|m| m.id() == msg.id()));
    assert!(a.store.outgoing_to(&b.id).unwrap().is_empty());
    assert_eq!(
        d.hear(std::slice::from_ref(&msg), Some(a.id)),
        vec![Verdict::Received]
    );
    assert_eq!(
        a.store
            .apply_acks(&d.id, &[(msg.id(), proto::MsgAckState::Received)])
            .unwrap(),
        vec![msg.id()]
    );
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Delivered);
    // What d wrote meanwhile goes now.
    assert_eq!(
        a.hear(std::slice::from_ref(&from_d), Some(d.id)),
        vec![Verdict::Received]
    );
    assert!(a.holds(&from_d.id()));
    // A removal of d now is for good.
    let later = a.say(SendTo::All, "later");
    a.remove(&d.id);
    assert_eq!(a.delivery(&later, &d.id), DeliveryState::Cancelled);
    assert_eq!(a.delivery(&later, &c.id), DeliveryState::Waiting);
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

/// The trio, and d admitted by b; b writes on, c gets that part of b's log
/// and removes b at its end: for a, d is undecided (below a cut-off a
/// cannot check yet).
fn undecided_d() -> (Dev, Dev, Dev, Dev) {
    let (a, b, c) = trio();
    let d = dev("d");
    d.join(&b);
    d.note("d");
    sync_all(&[&a, &b, &c, &d]);
    b.note("b1");
    b.note("b2");
    c.pull(&b);
    (a, b, c, d)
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

/// L1: a passing reason (an author whose standing is undecided here, a
/// device in the middle of joining) gets no answer, so the author keeps
/// the message and sends it again; final reasons are still refused.
#[test]
fn l1_passing_reasons_get_no_answer() {
    let (a, _b, c, d) = undecided_d();
    let removal = c.remove(&_b.id).remove(0);
    a.ingest(std::slice::from_ref(&removal));
    assert!(!a.active().contains(&d.id));
    let from_d = d.say(SendTo::Devices(vec![a.id]), "from d");
    for via in [Some(d.id), None] {
        assert_eq!(
            a.hear(std::slice::from_ref(&from_d), via),
            vec![Verdict::Later]
        );
    }
    assert!(!a.holds(&from_d.id()));
    // Out for good (removed): refused.
    let x = dev("x");
    let gone = x.forge_msg(
        a.circle(),
        hlc::compose(now(), 0),
        vec![a.id],
        MsgBody::Text { text: "x".into() },
    );
    assert_eq!(
        a.hear(std::slice::from_ref(&gone), None),
        vec![Verdict::Refused]
    );
    // Joining: nothing now, nothing final.
    let host = dev("host");
    let joiner = dev("joiner");
    let add = host.add(&joiner);
    joiner
        .store
        .begin_join(&host.store.snapshot().unwrap(), &add, host.id, now())
        .unwrap();
    let m = host.forge_msg(
        host.circle(),
        hlc::compose(now(), 0),
        vec![joiner.id],
        MsgBody::Text { text: "hi".into() },
    );
    for via in [Some(host.id), None] {
        assert_eq!(
            joiner.hear(std::slice::from_ref(&m), via),
            vec![Verdict::Later]
        );
    }
    // Leaving: final.
    let (p, q, _r) = trio();
    let to_q = p.say(SendTo::Devices(vec![q.id]), "to q");
    q.store.begin_leave(&q.sk).unwrap();
    assert_eq!(
        q.hear(std::slice::from_ref(&to_q), Some(p.id)),
        vec![Verdict::Refused]
    );
}

/// L2 / B5: a recipient that goes from "undecided" to "out for good"
/// without ever being a member again loses its undelivered messages.
#[test]
fn l2_undecided_then_out_for_good_is_cancelled() {
    let (a, b, c, d) = undecided_d();
    let msg = a.say(SendTo::All, "for everybody");
    let removal = c.remove(&b.id).remove(0);
    a.ingest(std::slice::from_ref(&removal));
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Waiting, "undecided");
    let active_before = a.active();
    // c removes d too; a learns it: the member list does not change (d
    // was not a member here), d is out for good now.
    let removal_of_d = c.remove(&d.id);
    a.ingest(&removal_of_d);
    a.pull(&c);
    assert_eq!(a.active(), active_before);
    assert!(!a.store.not_out_for_good().unwrap().contains(&d.id));
    assert_eq!(a.delivery(&msg, &d.id), DeliveryState::Cancelled);
    assert!(!a.store.owes(&d.id, msg.stamp).unwrap());
    // A fork proof that voids the tag d hangs on does the same (B5).
    let (a2, b2, c2, d2) = undecided_d();
    let msg2 = a2.say(SendTo::All, "for everybody");
    let removal2 = c2.remove(&b2.id).remove(0);
    a2.ingest(std::slice::from_ref(&removal2));
    assert_eq!(a2.delivery(&msg2, &d2.id), DeliveryState::Waiting);
    let (bs, _) = a2.tip(&b2.id);
    let held = a2.store.op_at(&b2.id, bs).unwrap().unwrap();
    let rival = b2.forge(bs, held.prev, note_body("rival"));
    a2.ingest(std::slice::from_ref(&rival));
    assert!(!a2.store.not_out_for_good().unwrap().contains(&d2.id));
    assert_eq!(a2.delivery(&msg2, &d2.id), DeliveryState::Cancelled);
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
    // And should one still be around when the message arrives (here: the
    // sender is undecided when it arrives), it does not act unless the
    // sender is a member at that moment.
    assert_eq!(
        b.hear(std::slice::from_ref(&old), Some(a.id)),
        vec![Verdict::Received]
    );
    assert!(b.holds(&old.id()));
    let (a2, b2, c2, d2) = undecided_d();
    let msg = a2.say(SendTo::All, "to everybody");
    let rd = d2.forge_msg(
        a2.circle(),
        msg.stamp + 1,
        vec![a2.id],
        MsgBody::Retract {
            target: ItemId::new(c2.id, msg.stamp + 5),
        },
    );
    a2.hear(std::slice::from_ref(&rd), Some(d2.id));
    assert_eq!(a2.store.saved_retracts().unwrap(), 1, "d is a member yet");
    let removal = c2.remove(&b2.id).remove(0);
    a2.ingest(std::slice::from_ref(&removal));
    assert_eq!(a2.store.saved_retracts().unwrap(), 1, "undecided: kept");
    let target = c2.forge_msg(
        a2.circle(),
        msg.stamp + 5,
        vec![a2.id, d2.id],
        MsgBody::Text { text: "t".into() },
    );
    assert_eq!(
        a2.hear(std::slice::from_ref(&target), Some(c2.id)),
        vec![Verdict::Received]
    );
    assert!(
        a2.holds(&target.id()),
        "d is not a member now: its word does not count"
    );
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

/// B2: a certificate (removal with the admissions that root its signer)
/// larger than 256 KiB is not taken, whatever the way it comes.
#[test]
fn b2_oversized_certificates_are_not_taken() {
    let f = dev("f");
    let m = dev("m");
    let v = dev("v");
    let t = dev("t");
    for d in [&m, &v, &t] {
        d.join(&f);
    }
    sync_all(&[&f, &m, &v, &t]);
    f.remove(&m.id);
    v.pull(&f);
    let circle = v.circle();
    // m mints a chain of identities, each admission padded to near the
    // operation limit; the last one removes t.
    let mut auth = v.tags(&m.id)[0];
    let mut signer = m.sk.clone();
    let mut group = Vec::new();
    for i in 0..20u64 {
        let k = SecretKey::generate();
        let body = OpBody::MemberAdd {
            circle,
            device: DeviceId::from(k.public()),
            name: "n".repeat(crate::op::MAX_DEVICE_NAME_BYTES),
            platform: Platform::Cli,
            auth,
        };
        let add = padded(&signer, 10_000 + i, body, crate::op::MAX_OP_BYTES - 1024);
        auth = add.hash;
        group.push(add);
        signer = k;
    }
    let t_tag = v.tags(&t.id)[0];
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
            cutoff_seq: 0,
            cutoff_hash: ZERO,
        },
    )
    .unwrap();
    group.push(removal.clone());
    let bytes: usize = group.iter().map(Op::wire_len).sum();
    assert!(bytes > MAX_CERTIFICATE_BYTES, "{bytes}");
    assert!(!v.groups(std::slice::from_ref(&group)).members_changed);
    assert!(v.active().contains(&t.id));
    // Also not as a batch of operations (the mailbox way).
    v.ingest(&group);
    assert!(v.active().contains(&t.id));
    assert!(v
        .tail()
        .iter()
        .all(|g| g.last().map(|o| o.hash) != Some(removal.hash)));
    // An honest certificate is far below the limit: f's removal of m.
    assert!(v
        .tail()
        .iter()
        .all(|g| g.iter().map(Op::wire_len).sum::<usize>() < 16 * 1024));
}

/// An operation of `sk` with `body` whose payload is padded with an unknown
/// field up to about `size` bytes.
fn padded(sk: &SecretKey, seq: u64, body: OpBody, size: usize) -> Op {
    let op = Op::create(sk, seq, hlc::compose(1, 0), [9; 32], body).unwrap();
    let mut payload = op.payload.clone();
    let pad = size.saturating_sub(payload.len() + 8);
    prost::encoding::encode_key(99, prost::encoding::WireType::LengthDelimited, &mut payload);
    prost::encoding::encode_varint(pad as u64, &mut payload);
    payload.resize(payload.len() + pad, b'p');
    let mut input = crate::op::OP_DOMAIN.to_vec();
    input.extend_from_slice(&payload);
    let signature = sk.sign(&input).to_bytes().to_vec();
    Op::verify(&proto::SignedOp { payload, signature }).unwrap()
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
        learned: Vec::new(),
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

/// B4: every member that announced a tag as removed holds it back, so the
/// order in which their operations arrived does not change the member list.
#[test]
fn b4_any_announcer_holds_a_tag_back_whatever_the_order() {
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
    let z = dev("z");
    z.join(&x);
    r.pull(&x);
    r.remove(&z.id);
    b.pull(&r);
    c.pull(&r);
    let nb = b.note("b, after z was removed");
    let nc = c.note("c, after z was removed");
    v1.ingest(std::slice::from_ref(&nc));
    v1.ingest(std::slice::from_ref(&nb));
    v2.ingest(std::slice::from_ref(&nb));
    v2.ingest(std::slice::from_ref(&nc));
    v1.ingest(&x.all_ops());
    v2.ingest(&x.all_ops());
    assert!(!v1.active().contains(&z.id) && !v2.active().contains(&z.id));
    // f removes c (one of the two announcers): b still holds z back, on
    // both devices.
    f.remove(&c.id);
    for v in [&v1, &v2] {
        v.ingest(&f.all_ops());
        v.groups(&f.tail());
    }
    assert!(!v1.active().contains(&z.id), "b still holds z back on v1");
    assert!(!v2.active().contains(&z.id));
    assert_eq!(v1.active(), v2.active());
    // Both announcements are noted, per announcer.
    let rows = |d: &Dev| -> i64 {
        d.store
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM noted", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(rows(&v1), 2);
    assert_eq!(rows(&v2), 2);
}

/// B1 (a): a device that finds itself removed by a device the others
/// already removed, and ends its leave on that one's word, keeps the
/// explanation; a former member that connects later is shown it (with the
/// "other circle" refusal) and learns that the device is out.
#[test]
fn b1_the_explanation_survives_the_end_of_the_leave() {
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
    a.remove(&m.id);
    h.pull(&a);
    assert!(l.store.is_active_member(&m.id).unwrap());
    // m (removed, still rooted) removes l and shows it in a refusal.
    let m_tag = l.tags(&m.id)[0];
    let l_tag = l.tags(&l.id)[0];
    let removal = m.forge_removal(1_000, [7; 32], m_tag, &l.id, l_tag, l.tip(&l.id));
    assert!(l.groups(&[vec![removal.clone()]]).removed_self);
    assert!(!l.store.farewell(&l.sk).unwrap());
    assert!(l.store.farewell_delivered(&[removal.hash]).unwrap());
    // The leave ends (one transaction; a second call changes nothing).
    let (farewell, _) = l.store.end_leave().unwrap().expect("it was leaving");
    assert!(l.store.end_leave().unwrap().is_none());
    assert!(farewell
        .iter()
        .any(|g| g.last().map(|o| o.hash) == Some(removal.hash)));
    assert_ne!(l.circle(), old_circle);
    // Kept for the old circle.
    let kept = l.store.farewell_for(&old_circle).unwrap();
    assert_eq!(kept, farewell);
    assert_eq!(
        l.store.own_leave_op(&old_circle).unwrap().map(|o| o.hash),
        Some(removal.hash)
    );
    // a connects to l: l answers "other circle" with it; a learns.
    assert!(a.active().contains(&l.id));
    a.groups(&kept);
    assert!(!a.active().contains(&l.id), "a learned that l is out");
    // The same as a mailbox envelope (every operation of it in one batch).
    let flat: Vec<Op> = kept.iter().flatten().cloned().collect();
    h.ingest(&flat);
    assert!(!h.active().contains(&l.id), "h learned it from the mailbox");
}

/// B1 (a), a device that left on its own: its removal of itself is kept
/// with the explanation too.
#[test]
fn b1_a_device_that_left_keeps_its_removal_of_itself() {
    let a = dev("a");
    let l = dev("l");
    l.join(&a);
    sync_all(&[&a, &l]);
    let old = l.circle();
    let (ops, _) = l.store.begin_leave(&l.sk).unwrap();
    l.store.end_leave().unwrap().unwrap();
    let kept = l.store.farewell_for(&old).unwrap();
    assert!(kept
        .iter()
        .any(|g| g.last().map(|o| o.hash) == Some(ops[0].hash)));
    a.groups(&kept);
    assert!(!a.active().contains(&l.id));
}
