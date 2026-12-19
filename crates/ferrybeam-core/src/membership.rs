//! The membership model: who is a member of the circle, decided from signed
//! membership operations alone.
//!
//! # Model
//!
//! * The circle has a *founder*. Every other member got in through a
//!   `MemberAdd` signed by somebody who was a member. The hash of that
//!   operation is the member's **tag**; the founder's tag is the *genesis*
//!   value derived from the circle id.
//! * Every membership operation names the tag its author acts under
//!   (`auth`). It proves that the author had seen its own admission, and it
//!   ties the operation to one "tenure": operations signed while a device
//!   was out of the circle can never become valid later, even if the device
//!   is re-admitted (re-admission creates a new tag).
//! * `MemberRemove` names the target, the tags it revokes and a **cut-off**:
//!   the position `(seq, hash)` in the target's hash-chained log up to which
//!   the remover had verified it. Everything the target signed after the
//!   cut-off is void. Nothing in this decision uses a timestamp or any other
//!   value the target can choose after the fact: the target's log is a hash
//!   chain, so the cut-off pins its entire past.
//! * A removal cannot pretend to know less than its author provably knew:
//!   the cut-off may not lie before an operation of the target that the
//!   author acknowledged earlier in its own log (`MemberAck`), nor before
//!   an operation of the target that its own admission descends from. So a
//!   removal cannot be used to void what the target did long ago.
//! * A removed device has exactly one way left to influence the circle: a
//!   removal of the very device that removed it, claiming not to have seen
//!   its own removal (each removal lies beyond the other's cut-off). This is
//!   indistinguishable from two members removing each other at the same
//!   moment, so both removals stand and **both devices are out**. It cannot
//!   remove anybody else, and it cannot add anybody.
//!
//! # Evaluation
//!
//! [`evaluate`] is a pure function of the *set* of membership operations, so
//! every device that holds the same set computes the same member list,
//! whatever order the operations arrived in.
//!
//! Operation `o` by `X` under tag `u` at sequence `s` is **valid** iff
//!
//! 1. `u` is a valid tag naming `X` (genesis for the founder, or the hash of
//!    a valid `MemberAdd` naming `X`), and
//! 2. no valid removal of `X` that revokes `u` has a cut-off below `s`.
//!
//! Condition 2 makes validity depend on other operations' validity. The
//! dependencies are followed in order; where they form a cycle (removals
//! that void each other) every removal in the cycle is valid and every
//! `MemberAdd` in it is void.

use std::collections::{BTreeMap, BTreeSet};

use crate::types::{CircleId, DeviceId};

/// Hash of an operation; for a `MemberAdd` also the tag of the admission.
pub type Tag = [u8; 32];

/// The all-zero hash: "before the first operation".
pub const ZERO: Tag = [0u8; 32];

/// What a membership operation does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MKind {
    /// Admits `device`.
    Add {
        /// Device being admitted.
        device: DeviceId,
    },
    /// Removes `device` (the author itself when leaving).
    Remove {
        /// Device being removed.
        device: DeviceId,
        /// Admissions of `device` that are revoked.
        tags: Vec<Tag>,
        /// Last sequence number of `device` the remover had verified.
        cutoff_seq: u64,
        /// Hash of `device`'s operation at `cutoff_seq` (zero for 0).
        cutoff_hash: Tag,
    },
}

/// A membership operation as the evaluation sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MOp {
    /// Signer.
    pub author: DeviceId,
    /// Position in the signer's log.
    pub seq: u64,
    /// Hash of the operation.
    pub hash: Tag,
    /// Tag the signer acts under.
    pub auth: Tag,
    /// Add or remove.
    pub kind: MKind,
}

/// Membership status of a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Member. `tags` are its admissions that are not revoked.
    Active {
        /// Live admissions.
        tags: Vec<Tag>,
    },
    /// Was a member. Its log counts up to the cut-off and no further.
    Removed {
        /// Last valid sequence number.
        cutoff_seq: u64,
        /// Hash its log must have at `cutoff_seq`.
        cutoff_hash: Tag,
    },
}

/// Result of [`evaluate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Every device that is or was a member.
    pub devices: BTreeMap<DeviceId, Status>,
    /// Hashes of the membership operations that are valid.
    pub valid: BTreeSet<Tag>,
}

impl View {
    /// True when `device` is a member.
    pub fn is_active(&self, device: &DeviceId) -> bool {
        matches!(self.devices.get(device), Some(Status::Active { .. }))
    }

    /// The members.
    pub fn active(&self) -> BTreeSet<DeviceId> {
        self.devices
            .iter()
            .filter(|(_, s)| matches!(s, Status::Active { .. }))
            .map(|(d, _)| *d)
            .collect()
    }

    /// A live admission tag of `device`, if it is a member.
    pub fn auth_tag(&self, device: &DeviceId) -> Option<Tag> {
        match self.devices.get(device) {
            Some(Status::Active { tags }) => tags.first().copied(),
            _ => None,
        }
    }

    /// All valid admissions of `device`, revoked or not (what a removal of
    /// it has to list).
    pub fn all_tags(
        &self,
        device: &DeviceId,
        founder: &DeviceId,
        genesis: &Tag,
        ops: &[MOp],
    ) -> Vec<Tag> {
        let mut tags: Vec<Tag> = ops
            .iter()
            .filter(|o| self.valid.contains(&o.hash))
            .filter(|o| matches!(&o.kind, MKind::Add { device: d } if d == device))
            .map(|o| o.hash)
            .collect();
        if device == founder {
            tags.push(*genesis);
        }
        tags.sort();
        tags.dedup();
        tags
    }
}

/// The founder's tag.
pub fn genesis_tag(circle: &CircleId, founder: &DeviceId) -> Tag {
    let mut h = blake3::Hasher::new();
    h.update(b"ferrybeam/genesis/1\0");
    h.update(circle.as_bytes());
    h.update(founder.as_bytes());
    *h.finalize().as_bytes()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Verdict {
    Unknown,
    Valid,
    Void,
}

/// Where an operation's authority comes from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Genesis,
    Add(usize),
    Missing,
}

/// Computes the member list.
///
/// * `ops`: the membership operations of this circle that are known to be
///   on their authors' logs. Duplicates (same hash) are ignored.
/// * `acked(author, before_seq, target)`: the highest sequence number of
///   `target` that `author` acknowledged in its own log before its
///   operation `before_seq` (0 if none).
pub fn evaluate(
    founder: &DeviceId,
    genesis: &Tag,
    ops: &[MOp],
    acked: &dyn Fn(&DeviceId, u64, &DeviceId) -> u64,
) -> View {
    // Deterministic order, no duplicates.
    let mut ops: Vec<&MOp> = ops.iter().collect();
    ops.sort_by_key(|op| op.hash);
    ops.dedup_by(|a, b| a.hash == b.hash);
    let n = ops.len();

    let add_by_tag: BTreeMap<Tag, usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, o)| matches!(o.kind, MKind::Add { .. }))
        .map(|(i, o)| (o.hash, i))
        .collect();

    // Effective cut-off of a removal: a device that leaves cuts itself at
    // the removal itself.
    fn cutoff(r: &MOp) -> Option<(DeviceId, &Vec<Tag>, u64, Tag)> {
        match &r.kind {
            MKind::Remove {
                device,
                tags,
                cutoff_seq,
                cutoff_hash,
            } => {
                if *device == r.author {
                    Some((*device, tags, r.seq, r.hash))
                } else {
                    Some((*device, tags, *cutoff_seq, *cutoff_hash))
                }
            }
            MKind::Add { .. } => None,
        }
    }

    let mut verdict = vec![Verdict::Unknown; n];
    let mut source = vec![Source::Missing; n];
    for (i, o) in ops.iter().enumerate() {
        source[i] = if o.auth == *genesis && o.author == *founder {
            Source::Genesis
        } else {
            match add_by_tag.get(&o.auth) {
                Some(&a) if matches!(&ops[a].kind, MKind::Add { device } if *device == o.author) => {
                    Source::Add(a)
                }
                _ => Source::Missing,
            }
        };
    }
    for (i, o) in ops.iter().enumerate() {
        let malformed = match &o.kind {
            // Nobody admits itself.
            MKind::Add { device } => *device == o.author,
            MKind::Remove {
                device, cutoff_seq, ..
            } if *device != o.author => {
                // What the author provably knew of the target's log: what
                // it acknowledged, and every operation of the target that
                // its own admission descends from.
                let mut known = acked(&o.author, o.seq, device);
                let mut at = source[i];
                let mut steps = 0;
                while let Source::Add(a) = at {
                    if ops[a].author == *device {
                        known = known.max(ops[a].seq);
                    }
                    at = source[a];
                    steps += 1;
                    if steps > n {
                        break;
                    }
                }
                *cutoff_seq < known
            }
            MKind::Remove { .. } => false,
        };
        if malformed || source[i] == Source::Missing {
            verdict[i] = Verdict::Void;
        }
    }

    // voiders[i]: removals that void operation i if they are valid.
    let mut voiders: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (ri, r) in ops.iter().enumerate() {
        let Some((target, tags, cut_seq, _)) = cutoff(r) else {
            continue;
        };
        for (oi, o) in ops.iter().enumerate() {
            if oi != ri && o.author == target && tags.contains(&o.auth) && o.seq > cut_seq {
                voiders[oi].push(ri);
            }
        }
    }

    loop {
        // Settle everything that follows from what is already decided.
        let mut progress = true;
        while progress {
            progress = false;
            for i in 0..n {
                if verdict[i] != Verdict::Unknown {
                    continue;
                }
                let src = match source[i] {
                    Source::Genesis => Verdict::Valid,
                    Source::Add(a) => verdict[a],
                    Source::Missing => Verdict::Void,
                };
                let new = if src == Verdict::Void
                    || voiders[i].iter().any(|&r| verdict[r] == Verdict::Valid)
                {
                    Verdict::Void
                } else if src == Verdict::Valid
                    && voiders[i].iter().all(|&r| verdict[r] == Verdict::Void)
                {
                    Verdict::Valid
                } else {
                    Verdict::Unknown
                };
                if new != Verdict::Unknown {
                    verdict[i] = new;
                    progress = true;
                }
            }
        }
        let unknown: Vec<usize> = (0..n).filter(|&i| verdict[i] == Verdict::Unknown).collect();
        if unknown.is_empty() {
            break;
        }
        // What is left is entangled in cycles. Take a cycle that depends on
        // nothing else undecided and resolve it: admissions caught in a
        // removal conflict are void; removals that void each other all
        // stand (both sides of a mutual removal are out).
        let deps = |i: usize| -> Vec<usize> {
            let mut d: Vec<usize> = voiders[i]
                .iter()
                .copied()
                .filter(|&r| verdict[r] == Verdict::Unknown)
                .collect();
            if let Source::Add(a) = source[i] {
                if verdict[a] == Verdict::Unknown {
                    d.push(a);
                }
            }
            d
        };
        let reach = |from: usize| -> BTreeSet<usize> {
            let mut seen = BTreeSet::new();
            let mut stack = deps(from);
            while let Some(x) = stack.pop() {
                if seen.insert(x) {
                    stack.extend(deps(x));
                }
            }
            seen
        };
        let reachable: BTreeMap<usize, BTreeSet<usize>> =
            unknown.iter().map(|&i| (i, reach(i))).collect();
        // A bottom component: everything it reaches reaches it back.
        let bottom = unknown.iter().copied().find(|i| {
            let r = &reachable[i];
            r.contains(i) && r.iter().all(|j| reachable[j].contains(i))
        });
        let Some(start) = bottom else {
            // Cannot happen (an undecided node always sits on or above a
            // cycle); refuse everything that is left rather than loop.
            for i in unknown {
                verdict[i] = Verdict::Void;
            }
            break;
        };
        let component: Vec<usize> = reachable[&start].iter().copied().collect();
        let adds: Vec<usize> = component
            .iter()
            .copied()
            .filter(|&i| matches!(ops[i].kind, MKind::Add { .. }))
            .collect();
        if adds.is_empty() {
            for i in component {
                verdict[i] = Verdict::Valid;
            }
        } else {
            for i in adds {
                verdict[i] = Verdict::Void;
            }
        }
    }

    // Derive the devices from the valid operations.
    let mut tags: BTreeMap<DeviceId, BTreeSet<Tag>> = BTreeMap::new();
    tags.entry(*founder).or_default().insert(*genesis);
    for (i, o) in ops.iter().enumerate() {
        if verdict[i] == Verdict::Valid {
            if let MKind::Add { device } = &o.kind {
                tags.entry(*device).or_default().insert(o.hash);
            }
        }
    }
    // For every tag the tightest valid removal that revokes it.
    let mut revoked: BTreeMap<(DeviceId, Tag), (u64, Tag)> = BTreeMap::new();
    for (i, r) in ops.iter().enumerate() {
        if verdict[i] != Verdict::Valid {
            continue;
        }
        if let Some((target, rtags, cut_seq, cut_hash)) = cutoff(r) {
            for t in rtags {
                let entry = revoked.entry((target, *t)).or_insert((cut_seq, cut_hash));
                if (cut_seq, cut_hash) < *entry {
                    *entry = (cut_seq, cut_hash);
                }
            }
        }
    }
    let mut view = View::default();
    for (device, device_tags) in tags {
        let live: Vec<Tag> = device_tags
            .iter()
            .filter(|t| !revoked.contains_key(&(device, **t)))
            .copied()
            .collect();
        let status = if !live.is_empty() {
            Status::Active { tags: live }
        } else {
            // Out: its log counts as far as its most recent tenure reached.
            let (cutoff_seq, cutoff_hash) = device_tags
                .iter()
                .filter_map(|t| revoked.get(&(device, *t)).copied())
                .max()
                .unwrap_or((0, ZERO));
            Status::Removed {
                cutoff_seq,
                cutoff_hash,
            }
        };
        view.devices.insert(device, status);
    }
    for (i, o) in ops.iter().enumerate() {
        if verdict[i] == Verdict::Valid {
            view.valid.insert(o.hash);
        }
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// A tiny world: per-device logs of membership operations with made-up
    /// but unique hashes.
    struct World {
        founder: DeviceId,
        genesis: Tag,
        ops: Vec<MOp>,
        next_hash: u8,
        /// (device, seq) -> hash for cut-off hashes; missing = zero.
        heads: BTreeMap<(DeviceId, u64), Tag>,
        /// (author, target) -> highest acknowledged sequence number.
        acks: BTreeMap<(DeviceId, DeviceId), u64>,
    }

    impl World {
        fn new(founder: DeviceId) -> Self {
            Self {
                founder,
                genesis: [0xEE; 32],
                ops: Vec::new(),
                next_hash: 1,
                heads: BTreeMap::new(),
                acks: BTreeMap::new(),
            }
        }

        fn hash(&mut self) -> Tag {
            let mut h = [0u8; 32];
            h[0] = self.next_hash;
            h[1] = 0xAA;
            self.next_hash += 1;
            h
        }

        fn add(&mut self, author: DeviceId, seq: u64, auth: Tag, device: DeviceId) -> Tag {
            let hash = self.hash();
            self.heads.insert((author, seq), hash);
            self.ops.push(MOp {
                author,
                seq,
                hash,
                auth,
                kind: MKind::Add { device },
            });
            hash
        }

        #[allow(clippy::too_many_arguments)]
        fn remove(
            &mut self,
            author: DeviceId,
            seq: u64,
            auth: Tag,
            device: DeviceId,
            tags: &[Tag],
            cutoff_seq: u64,
        ) -> Tag {
            let hash = self.hash();
            self.heads.insert((author, seq), hash);
            let cutoff_hash = self
                .heads
                .get(&(device, cutoff_seq))
                .copied()
                .unwrap_or(ZERO);
            self.ops.push(MOp {
                author,
                seq,
                hash,
                auth,
                kind: MKind::Remove {
                    device,
                    tags: tags.to_vec(),
                    cutoff_seq,
                    cutoff_hash,
                },
            });
            hash
        }

        fn view(&self) -> View {
            self.view_of(&self.ops)
        }

        fn view_of(&self, ops: &[MOp]) -> View {
            let acks = self.acks.clone();
            evaluate(&self.founder, &self.genesis, ops, &move |a, _, t| {
                acks.get(&(*a, *t)).copied().unwrap_or(0)
            })
        }

        fn members(&self) -> Vec<DeviceId> {
            self.view().active().into_iter().collect()
        }

        /// The view must not depend on the order the operations are listed
        /// in, nor on duplicates.
        fn assert_order_independent(&self) {
            let expected = self.view();
            let mut ops = self.ops.clone();
            let mut state = 0x9E37_79B9_7F4A_7C15u64;
            for round in 0..40 {
                for i in (1..ops.len()).rev() {
                    state = state
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    ops.swap(i, (state >> 33) as usize % (i + 1));
                }
                let mut with_dups = ops.clone();
                if round % 3 == 0 {
                    with_dups.extend(ops.iter().take(3).cloned());
                }
                assert_eq!(self.view_of(&with_dups), expected, "round {round}");
            }
        }
    }

    const A: u8 = 1;
    const B: u8 = 2;
    const C: u8 = 3;
    const M: u8 = 9;
    const X: u8 = 66;

    #[test]
    fn founder_alone() {
        let w = World::new(dev(A));
        assert_eq!(w.members(), vec![dev(A)]);
        assert_eq!(w.view().auth_tag(&dev(A)), Some(w.genesis));
    }

    #[test]
    fn add_then_remove() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(B), 1, tb, dev(C));
        assert_eq!(w.members(), vec![dev(A), dev(B), dev(C)]);
        // B removes C having seen nothing of C's log.
        w.remove(dev(B), 2, tb, dev(C), &[tc], 0);
        assert_eq!(w.members(), vec![dev(A), dev(B)]);
        assert_eq!(
            w.view().devices[&dev(C)],
            Status::Removed {
                cutoff_seq: 0,
                cutoff_hash: ZERO
            }
        );
        w.assert_order_independent();
    }

    #[test]
    fn strangers_and_self_admission_do_nothing() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        // X signs things under made-up or stolen authority.
        w.add(dev(X), 1, g, dev(X));
        w.add(dev(X), 2, tb, dev(X));
        w.add(dev(X), 3, [7; 32], dev(M));
        w.remove(dev(X), 4, tb, dev(A), &[g], 0);
        // A member admitting itself again creates no extra admission.
        let again = w.add(dev(B), 1, tb, dev(B));
        assert_eq!(w.members(), vec![dev(A), dev(B)]);
        assert!(!w.view().valid.contains(&again));
        w.assert_order_independent();
    }

    #[test]
    fn what_a_removed_member_signed_later_is_void() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        // M validly admitted B at its seq 3, before it was removed.
        let tb = w.add(dev(M), 3, tm, dev(B));
        // A removes M having verified M's log up to seq 5.
        w.remove(dev(A), 2, g, dev(M), &[tm], 5);
        // Afterwards M signs an admission and a removal of B.
        let evil_add = w.add(dev(M), 6, tm, dev(X));
        let evil_rm = w.remove(dev(M), 7, tm, dev(B), &[tb], 0);
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(A), dev(B)]));
        assert!(!v.valid.contains(&evil_add));
        assert!(!v.valid.contains(&evil_rm));
        assert!(!v.devices.contains_key(&dev(X)));
        assert_eq!(
            v.devices[&dev(M)],
            Status::Removed {
                cutoff_seq: 5,
                cutoff_hash: ZERO
            }
        );
        w.assert_order_independent();
    }

    #[test]
    fn leaving_ends_all_authority() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        // B leaves at its seq 4 and later signs an admission.
        let leave = w.remove(dev(B), 4, tb, dev(B), &[tb], 0);
        let later = w.add(dev(B), 5, tb, dev(X));
        // An operation it signed before leaving still counts.
        let earlier = w.add(dev(B), 2, tb, dev(C));
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(A), dev(C)]));
        assert!(v.valid.contains(&earlier) && !v.valid.contains(&later));
        assert_eq!(
            v.devices[&dev(B)],
            Status::Removed {
                cutoff_seq: 4,
                cutoff_hash: leave
            }
        );
        w.assert_order_independent();
    }

    #[test]
    fn counter_removal_takes_out_both_and_nobody_else() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm = w.add(dev(B), 1, tb, dev(M));
        // A removes M (seen nothing of M's log) at A's seq 2.
        let rm_m = w.remove(dev(A), 2, g, dev(M), &[tm], 0);
        // M answers: removes A claiming to have seen A's log only up to 1,
        // admits a new identity, and removes B for good measure.
        let rm_a = w.remove(dev(M), 1, tm, dev(A), &[g], 1);
        let add_x = w.add(dev(M), 2, tm, dev(X));
        let rm_b = w.remove(dev(M), 3, tm, dev(B), &[tb], 0);
        let v = w.view();
        // Both ends of the mutual removal are out; the attacker is not in,
        // its new identity is not in, the bystander is untouched.
        assert_eq!(v.active(), BTreeSet::from([dev(B)]));
        assert!(v.valid.contains(&rm_m) && v.valid.contains(&rm_a));
        assert!(!v.valid.contains(&add_x) && !v.valid.contains(&rm_b));
        assert!(!v.devices.contains_key(&dev(X)));
        w.assert_order_independent();
    }

    #[test]
    fn counter_removal_that_admits_seeing_its_removal_is_void() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        w.remove(dev(A), 2, g, dev(M), &[tm], 0);
        // M's removal of A cuts A's log at 2 or later: it had seen its own
        // removal, so this is plainly signed after the fact.
        let rm_a = w.remove(dev(M), 1, tm, dev(A), &[g], 2);
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(A)]));
        assert!(!v.valid.contains(&rm_a));
        w.assert_order_independent();
    }

    #[test]
    fn removal_cannot_predate_the_removers_own_admission() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        // A admits M at A's seq 5. M removes A claiming a cut-off of 0,
        // which would void its own admission.
        let tm = w.add(dev(A), 5, g, dev(M));
        let rm_a = w.remove(dev(M), 1, tm, dev(A), &[g], 0);
        let v = w.view();
        assert!(!v.valid.contains(&rm_a));
        assert_eq!(v.active(), BTreeSet::from([dev(A), dev(M)]));
        // With an honest cut-off it works, and M stays (A is out).
        let rm_a2 = w.remove(dev(M), 2, tm, dev(A), &[g], 5);
        let v = w.view();
        assert!(v.valid.contains(&rm_a2));
        assert_eq!(v.active(), BTreeSet::from([dev(M)]));
        w.assert_order_independent();
    }

    #[test]
    fn several_removers_can_all_be_taken_along_but_nobody_else() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(A), 2, g, dev(C));
        let tm = w.add(dev(A), 3, g, dev(M));
        // A and B both remove M.
        w.remove(dev(A), 4, g, dev(M), &[tm], 0);
        w.remove(dev(B), 1, tb, dev(M), &[tm], 0);
        assert_eq!(w.members(), vec![dev(A), dev(B), dev(C)]);
        // M counters A only: B's removal of M voids that (it is not a
        // counter to B), so only M is out.
        let counter_a = w.remove(dev(M), 1, tm, dev(A), &[g], 3);
        assert!(!w.view().valid.contains(&counter_a));
        assert_eq!(w.members(), vec![dev(A), dev(B), dev(C)]);
        // M counters B as well: now every remover is in the conflict.
        w.remove(dev(M), 2, tm, dev(B), &[tb], 0);
        // ...and tries to remove the bystander C.
        let rm_c = w.remove(dev(M), 3, tm, dev(C), &[tc], 0);
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(C)]));
        assert!(!v.valid.contains(&rm_c));
        w.assert_order_independent();
    }

    #[test]
    fn readmission_starts_a_new_tenure() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let t1 = w.add(dev(A), 1, g, dev(B));
        w.remove(dev(A), 2, g, dev(B), &[t1], 3);
        // While out, B signs an admission under its old tag.
        let limbo = w.add(dev(B), 4, t1, dev(X));
        // A pairs B again.
        let t2 = w.add(dev(A), 3, g, dev(B));
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(A), dev(B)]));
        assert_eq!(v.auth_tag(&dev(B)), Some(t2));
        assert!(!v.valid.contains(&limbo), "signed while out: never valid");
        // Under the new tag B has authority again.
        let tc = w.add(dev(B), 5, t2, dev(C));
        assert!(w.view().valid.contains(&tc));
        // The old removal does not touch the new tenure.
        assert_eq!(w.members(), vec![dev(A), dev(B), dev(C)]);
        w.assert_order_independent();
    }

    #[test]
    fn admission_caught_in_a_removal_conflict_is_void() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm = w.add(dev(A), 2, g, dev(M));
        // B removes M (cut-off 0). M, beyond that cut-off, admits X; X then
        // removes B claiming not to have seen B's removal of M.
        let rm_m = w.remove(dev(B), 1, tb, dev(M), &[tm], 0);
        let tx = w.add(dev(M), 1, tm, dev(X));
        let rm_b = w.remove(dev(X), 1, tx, dev(B), &[tb], 0);
        let v = w.view();
        assert!(v.valid.contains(&rm_m));
        assert!(!v.valid.contains(&tx) && !v.valid.contains(&rm_b));
        assert_eq!(v.active(), BTreeSet::from([dev(A), dev(B)]));
        w.assert_order_independent();
    }

    #[test]
    fn counter_removal_cannot_void_what_the_attacker_provably_knew() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm = w.add(dev(B), 1, tb, dev(M));
        let tc = w.add(dev(A), 2, g, dev(C));
        // M acknowledged A's log up to 2 (the admission of C) while it was
        // still a member in good standing.
        w.acks.insert((dev(M), dev(A)), 2);
        w.remove(dev(A), 3, g, dev(M), &[tm], 0);
        // Cut-off 0 would void A's admission of B, from which M's own
        // admission descends; cut-off 1 would void the acknowledged
        // admission of C. Both are refused outright.
        for claimed in [0, 1] {
            let lie = w.remove(dev(M), 1 + claimed, tm, dev(A), &[g], claimed);
            let v = w.view();
            assert!(!v.valid.contains(&lie), "cut-off {claimed}");
            assert_eq!(v.active(), BTreeSet::from([dev(A), dev(B), dev(C)]));
        }
        // The lowest cut-off it can claim leaves everything A did before
        // intact: A and M are out, B and C stay.
        w.remove(dev(M), 5, tm, dev(A), &[g], 2);
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(B), dev(C)]));
        assert!(v.valid.contains(&tb) && v.valid.contains(&tc));
        w.assert_order_independent();
    }

    /// Documented limit of the model: an admission the removed device had
    /// not acknowledged yet can be dragged along by its counter-removal.
    #[test]
    fn known_limit_unacknowledged_admission_is_collateral() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        // A admits C while M is away, then removes M.
        let tc = w.add(dev(A), 2, g, dev(C));
        w.remove(dev(A), 3, g, dev(M), &[tm], 0);
        w.remove(dev(M), 1, tm, dev(A), &[g], 1);
        let v = w.view();
        assert!(!v.valid.contains(&tc));
        assert!(v.active().is_empty(), "A, M and the fresh C are all out");
        w.assert_order_independent();
    }

    #[test]
    fn three_way_removal_cycle_removes_all_three() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(A), 2, g, dev(C));
        let keep = w.add(dev(A), 3, g, dev(M));
        // A removes B, B removes C, C removes A, none having seen the
        // removal aimed at itself.
        w.remove(dev(A), 4, g, dev(B), &[tb], 0);
        w.remove(dev(B), 1, tb, dev(C), &[tc], 0);
        w.remove(dev(C), 1, tc, dev(A), &[g], 3);
        let v = w.view();
        assert_eq!(v.active(), BTreeSet::from([dev(M)]));
        assert!(v.valid.contains(&keep));
        w.assert_order_independent();
    }

    /// Documented limit of the model: a second compromised device survives
    /// if its accomplice counters the remover before the second removal.
    /// (The remaining members can remove it again.)
    #[test]
    fn known_limit_accomplice_survives_a_later_removal() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm1 = w.add(dev(A), 2, g, dev(M));
        let tm2 = w.add(dev(A), 3, g, dev(X));
        w.remove(dev(A), 4, g, dev(M), &[tm1], 0);
        w.remove(dev(A), 5, g, dev(X), &[tm2], 0);
        w.remove(dev(M), 1, tm1, dev(A), &[g], 3);
        assert_eq!(w.members(), vec![dev(B), dev(X)]);
        // B finishes the job.
        w.remove(dev(B), 1, tb, dev(X), &[tm2], 0);
        assert_eq!(w.members(), vec![dev(B)]);
        w.assert_order_independent();
    }

    #[test]
    fn genesis_tag_binds_circle_and_founder() {
        let c1 = CircleId::from_bytes([1; 16]);
        let c2 = CircleId::from_bytes([2; 16]);
        assert_ne!(genesis_tag(&c1, &dev(A)), genesis_tag(&c2, &dev(A)));
        assert_ne!(genesis_tag(&c1, &dev(A)), genesis_tag(&c1, &dev(B)));
    }
}
