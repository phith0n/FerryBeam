//! Unit tests of the operation log: merging, membership, derived state.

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

impl Dev {
    fn text(&self, s: &str) -> Op {
        self.store
            .append_local(&self.sk, OpBody::Text { text: s.into() }, None)
            .unwrap()
            .0
    }

    fn add(&self, other: &Dev, name: &str) -> Op {
        let circle = self.store.circle_id().unwrap();
        self.store
            .append_local(
                &self.sk,
                OpBody::MemberAdd {
                    circle,
                    device: other.id,
                    name: name.into(),
                    platform: Platform::Android,
                },
                None,
            )
            .unwrap()
            .0
    }

    fn remove(&self, other: &DeviceId, last_seq: u64) -> Op {
        let circle = self.store.circle_id().unwrap();
        self.store
            .append_local(
                &self.sk,
                OpBody::MemberRemove {
                    circle,
                    device: *other,
                    last_seq,
                },
                None,
            )
            .unwrap()
            .0
    }

    /// Joins `host`'s circle the way pairing does.
    fn join(&self, host: &Dev) -> Op {
        let add = host.add(self, "joiner");
        let members: Vec<_> = host
            .store
            .active_members()
            .unwrap()
            .into_iter()
            .map(|m| (m.device, m.name, m.platform, m.relay_url))
            .collect();
        self.store
            .adopt_circle(
                host.store.circle_id().unwrap(),
                &members,
                &add,
                hlc::wall_ms(),
            )
            .unwrap();
        add
    }

    fn all_ops(&self) -> Vec<Op> {
        let mut out = Vec::new();
        for (author, _) in self.store.authors().unwrap() {
            out.extend(
                self.store
                    .ops_after(&author, 0, 10_000, usize::MAX)
                    .unwrap(),
            );
        }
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
        self.store.ingest(ops, hlc::wall_ms()).unwrap()
    }
}

/// Full exchange in both directions.
fn sync(a: &Dev, b: &Dev) {
    a.ingest(&b.all_ops());
    b.ingest(&a.all_ops());
    a.ingest(&b.all_ops());
}

#[test]
fn first_start_creates_a_solo_circle() {
    let a = dev("alpha");
    assert_eq!(a.active(), BTreeSet::from([a.id]));
    let me = a.store.member(&a.id).unwrap().unwrap();
    assert_eq!(me.name, "alpha");
    assert!(!a.store.ensure_circle("other", Platform::Cli).unwrap());
    assert_eq!(a.store.member(&a.id).unwrap().unwrap().name, "alpha");
}

#[test]
fn local_ops_get_increasing_seq_and_timestamps() {
    let a = dev("a");
    let ops: Vec<Op> = (0..50).map(|i| a.text(&format!("m{i}"))).collect();
    for (i, pair) in ops.windows(2).enumerate() {
        assert_eq!(pair[1].seq, pair[0].seq + 1, "seq at {i}");
        assert!(pair[1].ts > pair[0].ts, "timestamp at {i}");
    }
    assert_eq!(a.store.version_vector().unwrap()[&a.id], 50);
    assert_eq!(a.texts().len(), 50);
    assert_eq!(a.texts()[0], "m0");
    assert_eq!(a.texts()[49], "m49");
}

#[test]
fn merge_is_independent_of_order_and_duplicates() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    sync(&a, &b);
    c.join(&a);
    // Everyone writes concurrently without seeing the others.
    for i in 0..5 {
        a.text(&format!("a{i}"));
        b.text(&format!("b{i}"));
        c.text(&format!("c{i}"));
    }
    let del_target = b.text("to be deleted");
    a.ingest(std::slice::from_ref(&del_target));
    a.store
        .append_local(
            &a.sk,
            OpBody::Delete {
                target: del_target.id(),
            },
            None,
        )
        .unwrap();

    let mut all: Vec<Op> = Vec::new();
    for d in [&a, &b, &c] {
        for op in d.all_ops() {
            if !all.iter().any(|o| o.id() == op.id()) {
                all.push(op);
            }
        }
    }

    // Reference: device a after receiving everything in log order.
    a.ingest(&all);
    let expected_texts = a.texts();
    let expected_members = a.active();
    let expected_vv = a.store.version_vector().unwrap();
    assert_eq!(expected_texts.len(), 15);
    assert!(!expected_texts.contains(&"to be deleted".to_string()));
    assert_eq!(expected_members.len(), 3);

    // A pseudo-random but deterministic shuffle.
    let mut shuffled = all.clone();
    let mut state = 0x9e3779b97f4a7c15u64;
    for i in (1..shuffled.len()).rev() {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        shuffled.swap(i, (state >> 33) as usize % (i + 1));
    }
    let mut reversed = all.clone();
    reversed.reverse();
    let mut doubled = all.clone();
    doubled.extend(all.iter().cloned());

    let mut fresh: Vec<DeviceId> = Vec::new();
    for (label, order) in [
        ("reversed", reversed),
        ("shuffled", shuffled),
        ("doubled", doubled),
    ] {
        // Fresh devices receive the same set in different orders, one
        // operation at a time (the worst case for dependencies), repeated
        // until nothing is left over.
        for name in ["d", "e"] {
            let d = dev(name);
            d.join(&a);
            let mut pending = order.clone();
            pending.extend(a.all_ops());
            for _ in 0..10 {
                let mut next = Vec::new();
                for op in &pending {
                    let out = d.ingest(std::slice::from_ref(op));
                    next.extend(out.deferred);
                }
                if next.is_empty() {
                    break;
                }
                pending = next;
            }
            assert_eq!(d.texts(), expected_texts, "{label}: timeline differs");
            fresh.push(d.id);
            let mut members = d.active();
            let mut vv = d.store.version_vector().unwrap();
            for f in &fresh {
                members.remove(f);
                vv.remove(f);
            }
            assert_eq!(members, expected_members, "{label}: members differ");
            // `a` wrote one more operation per fresh device (its MemberAdd).
            let a_seq = vv.remove(&a.id);
            let mut expected = expected_vv.clone();
            expected.remove(&a.id);
            assert_eq!(vv, expected, "{label}: version vector differs");
            assert_eq!(a_seq, Some(a.store.max_seq(&a.id).unwrap()), "{label}");
        }
    }
}

#[test]
fn duplicates_change_nothing() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    let op = a.text("once");
    let first = b.ingest(std::slice::from_ref(&op));
    assert_eq!(first.applied.len(), 1);
    assert_eq!(first.new_items, vec![op.id()]);
    let count = b.store.op_count().unwrap();
    let second = b.ingest(&[op.clone(), op.clone()]);
    assert!(second.is_noop());
    assert!(second.new_items.is_empty());
    assert_eq!(b.store.op_count().unwrap(), count);
    assert_eq!(b.texts(), vec!["once"]);
}

#[test]
fn gaps_are_stored_but_not_counted_as_contiguous() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    let base = a.store.max_seq(&a.id).unwrap();
    let o1 = a.text("one");
    let o2 = a.text("two");
    let o3 = a.text("three");
    // Bring b up to date with a's log before the three texts.
    let earlier = a
        .store
        .ops_after(&a.id, 0, base as usize, usize::MAX)
        .unwrap();
    b.ingest(&earlier);
    assert_eq!(b.store.version_vector().unwrap()[&a.id], base);

    b.ingest(std::slice::from_ref(&o3));
    // Visible immediately (e.g. it came through the mailbox)...
    assert_eq!(b.texts(), vec!["three"]);
    // ...but the version vector still asks for the missing ones.
    assert_eq!(b.store.version_vector().unwrap()[&a.id], base);
    assert_eq!(b.store.max_seq(&a.id).unwrap(), o3.seq);

    b.ingest(std::slice::from_ref(&o1));
    assert_eq!(b.store.version_vector().unwrap()[&a.id], o1.seq);
    b.ingest(std::slice::from_ref(&o2));
    assert_eq!(b.store.version_vector().unwrap()[&a.id], o3.seq);
    assert_eq!(b.texts(), vec!["one", "two", "three"]);
}

#[test]
fn delete_works_before_and_after_its_target() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    let target = a.text("secret");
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
    assert!(a.store.item(&target.id()).unwrap().is_none());

    // The tombstone arrives first on b.
    b.ingest(std::slice::from_ref(&delete));
    b.ingest(std::slice::from_ref(&target));
    assert!(b.texts().is_empty());
    // Deleting twice is harmless.
    let again = a
        .store
        .append_local(
            &a.sk,
            OpBody::Delete {
                target: target.id(),
            },
            None,
        )
        .unwrap()
        .0;
    b.ingest(std::slice::from_ref(&again));
    assert!(b.texts().is_empty());
}

#[test]
fn ops_from_unknown_authors_are_deferred_not_applied() {
    let a = dev("a");
    let stranger = dev("stranger");
    let op = stranger.text("hello from outside");
    let out = a.ingest(std::slice::from_ref(&op));
    assert!(out.is_noop());
    assert_eq!(out.deferred.len(), 1);
    assert!(a.texts().is_empty());
    assert_eq!(a.store.max_seq(&stranger.id).unwrap(), 0);
}

#[test]
fn a_stranger_cannot_add_itself_or_remove_members() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let stranger = dev("x");
    let circle = a.store.circle_id().unwrap();
    // The stranger signs membership operations for a's circle.
    let self_add = Op::create(
        &stranger.sk,
        1,
        hlc::compose(hlc::wall_ms(), 0),
        OpBody::MemberAdd {
            circle,
            device: stranger.id,
            name: "x".into(),
            platform: Platform::Cli,
        },
    )
    .unwrap();
    let kick = Op::create(
        &stranger.sk,
        2,
        hlc::compose(hlc::wall_ms(), 1),
        OpBody::MemberRemove {
            circle,
            device: b.id,
            last_seq: 0,
        },
    )
    .unwrap();
    let out = a.ingest(&[self_add, kick]);
    assert!(out.is_noop());
    assert!(!out.members_changed);
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
}

#[test]
fn batch_with_member_add_unlocks_the_new_authors_ops() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    sync(&a, &b);
    // c writes before and after joining through a; b learns everything in
    // one batch where c's operations come first.
    c.text("c before joining");
    let add = c.join(&a);
    c.text("c after joining");
    let mut batch = c.store.ops_after(&c.id, 0, 100, usize::MAX).unwrap();
    batch.push(add);
    let out = b.ingest(&batch);
    assert!(out.deferred.is_empty());
    assert!(out.members_changed);
    assert_eq!(out.added_members, vec![c.id]);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id, c.id]));
    assert_eq!(b.texts(), vec!["c before joining", "c after joining"]);
}

#[test]
fn member_remove_refuses_later_ops_and_purges_stored_ones() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    b.join(&a);
    sync(&a, &b);
    c.join(&a);
    sync(&a, &c);
    sync(&a, &b);

    let c1 = c.text("c1");
    let c2 = c.text("c2");
    let c3 = c.text("c3");
    // a saw c1 only; b saw all three.
    a.ingest(std::slice::from_ref(&c1));
    b.ingest(&[c1.clone(), c2.clone(), c3.clone()]);
    assert_eq!(b.texts(), vec!["c1", "c2", "c3"]);

    let removal = a.remove(&c.id, a.store.max_seq(&c.id).unwrap());
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
    // Later operations of c are refused by a...
    let out = a.ingest(&[c2.clone(), c3.clone()]);
    assert!(out.is_noop());
    assert_eq!(out.refused, 2);
    assert_eq!(a.texts(), vec!["c1"]);

    // ...and b drops the ones it already had, converging with a.
    let out = b.ingest(std::slice::from_ref(&removal));
    assert!(out.members_changed);
    assert_eq!(out.removed_members, vec![c.id]);
    assert!(!out.removed_self);
    assert_eq!(b.texts(), vec!["c1"]);
    assert_eq!(b.store.version_vector().unwrap()[&c.id], c1.seq);
    assert_eq!(b.active(), a.active());
    // What c wrote while it was a member stays.
    assert!(b.store.item(&c1.id()).unwrap().is_some());
    // The removed device is still known (for names), but inactive.
    let row = b.store.member(&c.id).unwrap().unwrap();
    assert!(!row.active);
    assert_eq!(row.last_seq, Some(c1.seq));
}

#[test]
fn additions_made_by_a_member_after_its_cut_off_are_undone() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    let d = dev("d");
    b.join(&a);
    sync(&a, &b);
    c.join(&a);
    sync(&a, &c);
    sync(&a, &b);
    // c (say, a stolen phone) adds d; b hears about it, a does not.
    let add_d = d.join(&c);
    let d_text = d.text("from d");
    b.ingest(&[add_d.clone(), d_text.clone()]);
    assert!(b.active().contains(&d.id));
    assert_eq!(b.texts(), vec!["from d"]);

    // a removes c without having seen that addition.
    let removal = a.remove(&c.id, a.store.max_seq(&c.id).unwrap());
    b.ingest(std::slice::from_ref(&removal));
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
    // d is unknown again; further operations of d are not accepted.
    let more = d.text("more from d");
    let out = b.ingest(std::slice::from_ref(&more));
    assert!(out.is_noop());
}

#[test]
fn removed_device_learns_it_and_keeps_its_own_log() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    a.text("from a");
    b.text("b1");
    sync(&a, &b);
    b.text("b2 (never synced)");
    let own_ops = b.store.max_seq(&b.id).unwrap();
    let removal = a.remove(&b.id, a.store.max_seq(&b.id).unwrap());
    let out = b.ingest(std::slice::from_ref(&removal));
    assert!(out.removed_self);
    // Its own operations above the cut-off are not purged locally.
    assert_eq!(b.store.max_seq(&b.id).unwrap(), own_ops);

    let old_circle = b.store.circle_id().unwrap();
    let new_circle = b.store.reset_to_solo().unwrap();
    assert_ne!(old_circle, new_circle);
    assert_eq!(b.active(), BTreeSet::from([b.id]));
    // Only its own content remains.
    assert_eq!(b.texts(), vec!["b1", "b2 (never synced)"]);
    assert!(b.store.membership_proof().unwrap().is_none());
    // Operations of the old circle are no longer accepted.
    let late = a.text("late");
    assert!(b.ingest(std::slice::from_ref(&late)).is_noop());
}

#[test]
fn membership_ops_of_another_circle_are_ignored() {
    let a = dev("a");
    let b = dev("b");
    let c = dev("c");
    // b once had its own circle with c in it.
    let old_add = b.add(&c, "c");
    assert!(b.active().contains(&c.id));
    // Then b joins a's circle; its whole log (including that add) syncs.
    b.join(&a);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
    let out = a.ingest(&b.all_ops());
    assert!(out.applied.iter().any(|o| o.id() == old_add.id()));
    assert_eq!(a.active(), BTreeSet::from([a.id, b.id]));
    // c is not a member of a's circle and cannot write into it.
    let c_op = c.text("hi");
    assert!(a.ingest(std::slice::from_ref(&c_op)).is_noop());
}

#[test]
fn re_adding_a_removed_device_restores_it() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
    sync(&a, &b);
    let b1 = b.text("b1");
    a.ingest(std::slice::from_ref(&b1));
    a.remove(&b.id, b1.seq);
    assert!(!a.active().contains(&b.id));
    let b2 = b.text("b2");
    assert_eq!(a.ingest(std::slice::from_ref(&b2)).refused, 1);

    // Paired again later.
    a.add(&b, "b");
    assert!(a.active().contains(&b.id));
    assert_eq!(a.store.member(&b.id).unwrap().unwrap().last_seq, None);
    let out = a.ingest(std::slice::from_ref(&b2));
    assert_eq!(out.applied.len(), 1);
    assert_eq!(a.texts(), vec!["b1", "b2"]);
}

#[test]
fn replayed_old_proof_does_not_undo_a_removal() {
    let a = dev("a");
    let b = dev("b");
    let proof = b.join(&a);
    sync(&a, &b);
    a.remove(&b.id, a.store.max_seq(&b.id).unwrap());
    // b presents the MemberAdd that once made it a member.
    let out = a.ingest(std::slice::from_ref(&proof));
    assert!(out.is_noop());
    assert!(!a.active().contains(&b.id));

    // A third device that learns the add and the removal in the opposite
    // order reaches the same conclusion.
    let c = dev("c");
    c.join(&a);
    let mut log = a.store.ops_after(&a.id, 0, 100, usize::MAX).unwrap();
    log.reverse();
    c.ingest(&log);
    assert!(!c.active().contains(&b.id));
    assert_eq!(c.active(), BTreeSet::from([a.id, c.id]));
}

#[test]
fn device_info_is_last_writer_wins() {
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
    // Arrives newest first.
    let out = a.ingest(std::slice::from_ref(&second));
    assert!(out.members_changed);
    a.ingest(std::slice::from_ref(&first));
    let row = a.store.member(&b.id).unwrap().unwrap();
    assert_eq!(row.name, "new name");
    assert_eq!(row.platform, Platform::Windows);
    assert_eq!(row.relay_url.as_deref(), Some("https://relay.example/"));
    // Device info of a stranger is not accepted at all.
    let x = dev("x");
    let x_info = info(&x, "x", None);
    assert!(a.ingest(std::slice::from_ref(&x_info)).is_noop());
}

#[test]
fn joining_keeps_own_content_and_takes_over_the_hosts_members() {
    let a = dev("a");
    let b = dev("b");
    b.text("written while alone");
    let old_circle = b.store.circle_id().unwrap();
    let add = b.join(&a);
    assert_eq!(b.store.circle_id().unwrap(), a.store.circle_id().unwrap());
    assert_ne!(b.store.circle_id().unwrap(), old_circle);
    assert_eq!(b.active(), BTreeSet::from([a.id, b.id]));
    assert_eq!(b.texts(), vec!["written while alone"]);
    // The proof for later handshakes is the host's MemberAdd.
    let proof = b.store.membership_proof().unwrap().unwrap();
    assert_eq!(Op::verify(&proof).unwrap(), add);
    // Its content flows into the new circle.
    sync(&a, &b);
    assert_eq!(a.texts(), vec!["written while alone"]);
}

#[test]
fn timeline_is_paged_newest_first() {
    let a = dev("a");
    let ids: Vec<ItemId> = (0..25).map(|i| a.text(&format!("m{i:02}")).id()).collect();
    let page1 = a.store.timeline(None, 10).unwrap();
    assert_eq!(page1.len(), 10);
    assert_eq!(page1[0].id, ids[24]);
    assert_eq!(page1[9].id, ids[15]);
    let page2 = a.store.timeline(Some(&page1[9].id), 10).unwrap();
    assert_eq!(page2[0].id, ids[14]);
    assert_eq!(page2[9].id, ids[5]);
    let page3 = a.store.timeline(Some(&page2[9].id), 10).unwrap();
    assert_eq!(page3.len(), 5);
    assert_eq!(page3[4].id, ids[0]);
    assert!(a.store.timeline(Some(&page3[4].id), 10).unwrap().is_empty());
    assert!(page1.iter().all(|i| i.is_mine && i.author_name == "a"));
    let unknown = ItemId::new(a.id, 9999);
    assert!(matches!(
        a.store.timeline(Some(&unknown), 10),
        Err(Error::NotFound(_))
    ));
}

#[test]
fn file_items_track_local_state() {
    let a = dev("a");
    let b = dev("b");
    b.join(&a);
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
            },
            Some(&source),
        )
        .unwrap();
    let row = a.store.file(&op.id()).unwrap().unwrap();
    assert_eq!(row.state, FileState::Local);
    assert_eq!(row.local_path.as_deref(), Some(source.path.as_path()));
    assert_eq!(row.src_size, Some(1234));

    let out = b.ingest(std::slice::from_ref(&op));
    assert_eq!(out.new_files, vec![op.id()]);
    let row = b.store.file(&op.id()).unwrap().unwrap();
    assert_eq!(row.state, FileState::Remote);
    let item = b.store.item(&op.id()).unwrap().unwrap();
    match item.content {
        ItemContent::File(f) => {
            assert_eq!(f.name, "a.bin");
            assert_eq!(f.size, 1234);
            assert_eq!(f.state, FileState::Remote);
            assert_eq!(f.bytes_done, 0);
        }
        other => panic!("unexpected {other:?}"),
    }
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
    assert_eq!(a.store.setting("k").unwrap(), None);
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
    let addrs = a.store.peer_addrs(&peer).unwrap();
    assert_eq!(addrs.len(), MAX_PEER_ADDRS);
    assert_eq!(addrs[0], format!("10.0.0.{}:1000", MAX_PEER_ADDRS + 3));
}

#[test]
fn database_survives_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let circle;
    let first_ts;
    {
        let store = Store::open(&path, id).unwrap();
        store.ensure_circle("a", Platform::Cli).unwrap();
        circle = store.circle_id().unwrap();
        let (op, _) = store
            .append_local(
                &sk,
                OpBody::Text {
                    text: "persisted".into(),
                },
                None,
            )
            .unwrap();
        first_ts = op.ts;
    }
    let store = Store::open(&path, id).unwrap();
    assert_eq!(store.circle_id().unwrap(), circle);
    assert_eq!(store.timeline(None, 10).unwrap().len(), 1);
    // Sequence numbers and the clock continue after the stored values.
    let (op, _) = store
        .append_local(
            &sk,
            OpBody::Text {
                text: "next".into(),
            },
            None,
        )
        .unwrap();
    assert_eq!(op.seq, 2);
    assert!(op.ts > first_ts);
}

#[test]
fn closing_releases_the_database_and_later_calls_fail_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("t.db");
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    let store = Store::open(&path, id).unwrap();
    store.ensure_circle("a", Platform::Cli).unwrap();
    store
        .append_local(&sk, OpBody::Text { text: "x".into() }, None)
        .unwrap();
    store.close();
    assert!(matches!(store.circle_id(), Err(Error::Shutdown)));
    assert!(matches!(store.timeline(None, 10), Err(Error::Shutdown)));
    store.close(); // closing twice is fine
                   // No handle is left: the file and its companions can be removed.
    std::fs::remove_file(&path).unwrap();
    assert!(!dir.path().join("t.db-wal").exists());
    std::fs::remove_dir(dir.path()).unwrap();
}

#[test]
fn database_from_before_the_done_path_column_is_upgraded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("old.db");
    let sk = SecretKey::generate();
    let id = DeviceId::from(sk.public());
    {
        let store = Store::open(&path, id).unwrap();
        store.ensure_circle("a", Platform::Cli).unwrap();
        store
            .append_local(
                &sk,
                OpBody::Text {
                    text: "kept".into(),
                },
                None,
            )
            .unwrap();
        store.close();
    }
    // Turn it into the older layout.
    {
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("ALTER TABLE files DROP COLUMN done_path")
            .unwrap();
    }
    let store = Store::open(&path, id).unwrap();
    let items = store.timeline(None, 10).unwrap();
    assert_eq!(items.len(), 1);
    // Opening again does not try to add the column twice.
    store.close();
    Store::open(&path, id).unwrap();
}
