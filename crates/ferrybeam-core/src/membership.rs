//! The membership model: who is a member of the circle, decided from signed
//! membership operations and the verified logs alone.
//!
//! # Rules
//!
//! The circle has a *founder*. Every other device got in through a
//! `MemberAdd`; the hash of that operation is the device's **tag**. The
//! founder's tag is the *genesis* value derived from the circle id. Every
//! membership operation names the tag its author acts under (`auth`).
//!
//! 1. **Rooted.** A tag is *rooted* when a chain of correctly signed
//!    `MemberAdd` operations of this circle leads from the founder to it
//!    (each one signed by the device the previous one admitted, under that
//!    tag), at most [`MAX_DEPTH`] long. Nothing else is looked at: no
//!    removal and no cut-off can make a rooted tag unrooted.
//! 2. **Removals.** A `MemberRemove` counts when its author acts under a
//!    rooted tag of its own. It counts for good; nothing that happens to its
//!    author later (or earlier) changes that. It names tags of one device
//!    and a **cut-off** `(seq, hash)`: a position in that device's
//!    hash-chained log. A device that leaves removes itself; the cut-off is
//!    that operation.
//! 3. **State of a tag.** No removal: *live*. Exactly one cut-off among
//!    all its removals: *cut* there. Two different cut-offs, a cut-off at
//!    position 0, or proof that the device signed two different operations
//!    for a position up to the cut-off: *void*, which is a cut-off before
//!    everything.
//! 4. **Members.** A device is a member when it has a live tag whose whole
//!    admission chain holds: every `MemberAdd` on the way up was signed
//!    under a tag that is live, or lies on the signer's log within the
//!    cut-off of that tag (at a position up to the cut-off, on the chain
//!    of operations that ends in the cut-off hash).
//!
//! There is no rule by which one operation makes a *removal* invalid, so
//! there are no cycles to resolve: rule 1 only grows with more operations,
//! rule 2 depends on rule 1 only, rule 3 on rule 2, rule 4 on all three.
//!
//! # What follows
//!
//! * A removed tag never becomes live again. Whatever the removed device
//!   signs afterwards lies beyond the cut-off (or on another chain than the
//!   one the cut-off pins), so nobody it admits is a member.
//! * A second removal with another cut-off cannot move the cut-off to a
//!   chain of the remover's choosing; it can only void the tag (which every
//!   rooted device may do anyway, with a cut-off at 0).
//! * Every device that was ever admitted can remove any other device, for
//!   good, and so dissolve the circle. This is the price of the first
//!   point: "signed after it was removed" and "signed concurrently" cannot
//!   be told apart, and here the removal always wins.
//!
//! # Evaluation
//!
//! [`evaluate`] is a function of the *set* of operations and of what the
//! verified logs say about each cut-off ([`Logs`]); the order in which
//! anything arrived plays no part. Where a log is not held far enough to
//! decide, the answer is *pending*, which counts as "not a member" for
//! everybody else.

use std::collections::{BTreeMap, BTreeSet};

use crate::types::{CircleId, DeviceId};

/// Hash of an operation; for a `MemberAdd` also the tag of the admission.
pub type Tag = [u8; 32];

/// The all-zero hash: "before the first operation".
pub const ZERO: Tag = [0u8; 32];

/// Longest admission chain (founder → … → device) that is recognised.
pub const MAX_DEPTH: usize = 128;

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
        /// Last sequence number of `device` that counts.
        cutoff_seq: u64,
        /// Hash of `device`'s operation at `cutoff_seq` (zero for 0).
        cutoff_hash: Tag,
    },
}

/// How an operation relates to the verified log held for its author.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// It is the operation held at its position.
    Attached,
    /// Another operation is held at its position.
    Conflict,
    /// The log is not held that far, but the device this one joined
    /// through has verified it.
    Vouched,
    /// The log is not held that far.
    Loose,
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
    /// Relation to the held log of the signer.
    pub held: Held,
}

/// How the verified log held for a device relates to a cut-off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// The log reaches the position and has that hash there.
    Confirmed,
    /// The log reaches the position and has another hash there.
    Contradicted,
    /// The log does not reach the position yet.
    Open,
}

/// What the evaluation needs to know about the verified logs.
pub trait Logs {
    /// Relation of the log held for `device` to the cut-off `(seq, hash)`.
    fn pin(&self, device: &DeviceId, seq: u64, hash: &Tag) -> Pin;
    /// Lowest position for which two different operations signed by
    /// `device` are known.
    fn fork(&self, device: &DeviceId) -> Option<u64>;
}

/// State of a tag (rule 3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TagState {
    /// Not removed.
    Live,
    /// Removed; the device's log counts up to here.
    Cut {
        /// Last position that counts.
        seq: u64,
        /// Hash the log must have there.
        hash: Tag,
    },
    /// Removed; nothing the device signed under it counts.
    Void,
}

/// Whether the admission chain of a tag holds (rule 4).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chain {
    /// Every admission on the way up counts.
    Valid,
    /// Undecided: a log is not held far enough.
    Pending,
    /// Some admission on the way up does not count, for good.
    Broken,
}

/// A rooted tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TagInfo {
    /// Device the tag admits.
    pub device: DeviceId,
    /// Length of the admission chain (0 for the founder).
    pub depth: usize,
    /// Rule 3.
    pub state: TagState,
    /// Rule 4.
    pub chain: Chain,
}

/// Membership status of a device that has (or may have) been a member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// Member. `tags` are its live tags with a valid chain.
    Member {
        /// Tags it may act under.
        tags: Vec<Tag>,
    },
    /// Not a member.
    Out {
        /// Its log counts up to here (nothing when `None`).
        limit: Option<(u64, Tag)>,
        /// It has a live tag whose chain is undecided.
        pending: Option<Tag>,
    },
}

/// Result of [`evaluate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Every device with a tag whose chain is not broken.
    pub devices: BTreeMap<DeviceId, Status>,
    /// Every rooted tag.
    pub tags: BTreeMap<Tag, TagInfo>,
    /// Hashes of the removals that count (rule 2).
    pub removals: BTreeSet<Tag>,
    /// For every tag whose chain is not broken: the removals that set its
    /// state (one per cut-off, at most two).
    pub cuts: BTreeMap<Tag, Vec<Tag>>,
    /// Operations that decide the result and may not reach other devices
    /// through the logs: for every tag that matters the removals that set
    /// its state (at most two) and the admissions that root their signers.
    pub carry: BTreeSet<Tag>,
    /// Operations worth keeping although they are not part of a held log:
    /// `carry`, admissions signed under a live tag, vouched admissions.
    pub keep: BTreeSet<Tag>,
}

impl View {
    /// True when `device` is a member.
    pub fn is_member(&self, device: &DeviceId) -> bool {
        matches!(self.devices.get(device), Some(Status::Member { .. }))
    }

    /// The members.
    pub fn members(&self) -> BTreeSet<DeviceId> {
        self.devices
            .iter()
            .filter(|(_, s)| matches!(s, Status::Member { .. }))
            .map(|(d, _)| *d)
            .collect()
    }

    /// A tag `device` may act under, if it is a member.
    pub fn auth_tag(&self, device: &DeviceId) -> Option<Tag> {
        match self.devices.get(device) {
            Some(Status::Member { tags }) => tags.first().copied(),
            _ => None,
        }
    }

    /// The live tags of `device` whose chain is not broken: what a removal
    /// of it has to list. (Tags that are already removed are left alone: a
    /// second, different cut-off would void them.)
    pub fn live_tags(&self, device: &DeviceId) -> Vec<Tag> {
        self.tags
            .iter()
            .filter(|(_, i)| {
                i.device == *device && i.state == TagState::Live && i.chain != Chain::Broken
            })
            .map(|(t, _)| *t)
            .collect()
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

/// The cut-off a removal sets.
pub fn cutoff_of(op: &MOp) -> Option<(u64, Tag)> {
    match &op.kind {
        MKind::Remove {
            device,
            cutoff_seq,
            cutoff_hash,
            ..
        } => Some(if *device == op.author {
            // Leaving: the removal itself is the last thing that counts.
            (op.seq, op.hash)
        } else if *cutoff_seq == 0 {
            (0, ZERO)
        } else {
            (*cutoff_seq, *cutoff_hash)
        }),
        MKind::Add { .. } => None,
    }
}

struct Eval<'a> {
    founder: DeviceId,
    genesis: Tag,
    adds: BTreeMap<Tag, &'a MOp>,
    /// Rule 1, memoized: device and depth of a rooted tag.
    rooted: BTreeMap<Tag, Option<(DeviceId, usize)>>,
}

impl<'a> Eval<'a> {
    /// Rule 1.
    fn root(&mut self, tag: &Tag) -> Option<(DeviceId, usize)> {
        if let Some(known) = self.rooted.get(tag) {
            return *known;
        }
        // Walk up until something known; never further than a chain may be
        // long.
        let mut path: Vec<&'a MOp> = Vec::new();
        let mut at = *tag;
        let mut base = None;
        while path.len() <= MAX_DEPTH {
            if at == self.genesis {
                base = Some((self.founder, 0));
                break;
            }
            if let Some(known) = self.rooted.get(&at) {
                base = *known;
                break;
            }
            let Some(add) = self.adds.get(&at) else {
                break;
            };
            path.push(add);
            at = add.auth;
        }
        if base.is_none() && path.len() > MAX_DEPTH {
            // Too deep to tell from here; only the start is certainly out.
            self.rooted.insert(*tag, None);
            return None;
        }
        // Unwind: each admission must be signed by the device its `auth`
        // names.
        let mut below = base;
        for add in path.iter().rev() {
            let MKind::Add { device } = &add.kind else {
                below = None;
                self.rooted.insert(add.hash, None);
                continue;
            };
            below = match below {
                Some((signer, depth)) if signer == add.author && depth < MAX_DEPTH => {
                    Some((*device, depth + 1))
                }
                _ => None,
            };
            self.rooted.insert(add.hash, below);
        }
        if path.is_empty() {
            self.rooted.insert(*tag, base);
        }
        self.rooted.get(tag).copied().flatten()
    }
}

/// Computes the member list.
///
/// * `ops`: the membership operations of this circle that are known, with
///   their relation to the held logs. Duplicates (same hash) are ignored.
/// * `logs`: what the verified logs say about cut-offs.
pub fn evaluate(founder: &DeviceId, genesis: &Tag, ops: &[MOp], logs: &dyn Logs) -> View {
    let mut by_hash: BTreeMap<Tag, &MOp> = BTreeMap::new();
    for op in ops {
        by_hash.entry(op.hash).or_insert(op);
    }
    let adds: BTreeMap<Tag, &MOp> = by_hash
        .iter()
        // Nobody admits itself.
        .filter(|(_, o)| matches!(&o.kind, MKind::Add { device } if *device != o.author))
        .map(|(h, o)| (*h, *o))
        .collect();
    let mut ev = Eval {
        founder: *founder,
        genesis: *genesis,
        adds,
        rooted: BTreeMap::new(),
    };

    // Rule 1 for every admission.
    let add_tags: Vec<Tag> = ev.adds.keys().copied().collect();
    for tag in &add_tags {
        ev.root(tag);
    }
    let mut device_of: BTreeMap<Tag, (DeviceId, usize)> = BTreeMap::new();
    device_of.insert(*genesis, (*founder, 0));
    for tag in &add_tags {
        if let Some(found) = ev.root(tag) {
            device_of.insert(*tag, found);
        }
    }

    // Rule 2: the removals that count and, per tag, the (at most two)
    // lowest cut-offs with one removal each that carries them.
    let mut view = View::default();
    let mut cuts: BTreeMap<Tag, BTreeMap<(u64, Tag), Tag>> = BTreeMap::new();
    for (hash, op) in &by_hash {
        let MKind::Remove { device, tags, .. } = &op.kind else {
            continue;
        };
        let signer_ok = device_of
            .get(&op.auth)
            .is_some_and(|(signer, _)| *signer == op.author);
        let Some(cut) = cutoff_of(op).filter(|_| signer_ok) else {
            continue;
        };
        view.removals.insert(*hash);
        for tag in tags {
            if device_of.get(tag).is_some_and(|(d, _)| d == device) {
                let entry = cuts.entry(*tag).or_default();
                entry.entry(cut).or_insert(*hash);
                while entry.len() > 2 {
                    entry.pop_last();
                }
            }
        }
    }

    // Rule 3.
    let state_of = |tag: &Tag| -> TagState {
        let Some(found) = cuts.get(tag) else {
            return TagState::Live;
        };
        let Some(((seq, hash), _)) = found.first_key_value() else {
            return TagState::Live;
        };
        if found.len() > 1 || *seq == 0 {
            return TagState::Void;
        }
        let forked = device_of
            .get(tag)
            .and_then(|(device, _)| logs.fork(device))
            .is_some_and(|at| at <= *seq);
        if forked {
            TagState::Void
        } else {
            TagState::Cut {
                seq: *seq,
                hash: *hash,
            }
        }
    };

    // Rule 4, from the founder downwards (shallow tags first).
    let mut order: Vec<(usize, Tag)> = device_of.iter().map(|(t, (_, d))| (*d, *t)).collect();
    order.sort();
    for (depth, tag) in order {
        let device = device_of[&tag].0;
        let state = state_of(&tag);
        let chain = if tag == *genesis {
            Chain::Valid
        } else {
            let add = ev.adds[&tag];
            let above = view.tags.get(&add.auth).copied();
            let link = match above.map(|a| a.state) {
                None => Chain::Broken,
                Some(TagState::Live) => Chain::Valid,
                Some(TagState::Void) => Chain::Broken,
                Some(TagState::Cut { seq, hash }) => {
                    if add.seq > seq {
                        Chain::Broken
                    } else {
                        match (add.held, logs.pin(&add.author, seq, &hash)) {
                            (Held::Conflict, _) | (_, Pin::Contradicted) => Chain::Broken,
                            (Held::Attached, Pin::Confirmed) => Chain::Valid,
                            (Held::Loose, Pin::Confirmed) => Chain::Broken,
                            (Held::Vouched, _) => Chain::Valid,
                            (_, Pin::Open) => Chain::Pending,
                        }
                    }
                }
            };
            match (above.map(|a| a.chain), link) {
                (Some(Chain::Valid), link) => link,
                (Some(Chain::Pending), Chain::Valid | Chain::Pending) => Chain::Pending,
                _ => Chain::Broken,
            }
        };
        view.tags.insert(
            tag,
            TagInfo {
                device,
                depth,
                state,
                chain,
            },
        );
    }

    // The devices.
    for (tag, info) in &view.tags {
        if info.chain == Chain::Broken {
            continue;
        }
        let entry = view.devices.entry(info.device).or_insert(Status::Out {
            limit: None,
            pending: None,
        });
        match (info.state, info.chain, &mut *entry) {
            (TagState::Live, Chain::Valid, Status::Member { tags }) => tags.push(*tag),
            (TagState::Live, Chain::Valid, _) => *entry = Status::Member { tags: vec![*tag] },
            (TagState::Live, _, Status::Out { pending, .. }) => {
                pending.get_or_insert(*tag);
            }
            (TagState::Cut { seq, hash }, Chain::Valid, Status::Out { limit, .. })
                if limit.is_none_or(|(s, h)| (seq, hash) > (s, h)) =>
            {
                *limit = Some((seq, hash));
            }
            _ => {}
        }
    }

    // What has to be kept and passed on.
    for (tag, info) in &view.tags {
        if info.chain == Chain::Broken {
            continue;
        }
        if let Some(found) = cuts.get(tag) {
            view.cuts.insert(*tag, found.values().copied().collect());
        }
        for removal in cuts.get(tag).into_iter().flat_map(|c| c.values()) {
            view.carry.insert(*removal);
            let mut at = by_hash[removal].auth;
            while let Some(add) = ev.adds.get(&at) {
                if !view.carry.insert(add.hash) {
                    break;
                }
                at = add.auth;
            }
        }
    }
    view.keep = view.carry.clone();
    for (tag, add) in &ev.adds {
        let Some(info) = view.tags.get(tag) else {
            continue;
        };
        let under_live = view
            .tags
            .get(&add.auth)
            .is_some_and(|a| a.state == TagState::Live && a.chain != Chain::Broken);
        if under_live || (add.held == Held::Vouched && info.chain != Chain::Broken) {
            view.keep.insert(*tag);
        }
    }
    view
}

/// The operations that show why `device` is not a member: the removals of
/// its tags and of the tags above them, with the admissions that root their
/// signers.
pub fn explain(view: &View, ops: &[MOp], device: &DeviceId) -> BTreeSet<Tag> {
    let by_hash: BTreeMap<Tag, &MOp> = ops.iter().map(|o| (o.hash, o)).collect();
    let mut out = BTreeSet::new();
    for (tag, info) in &view.tags {
        if info.device != *device {
            continue;
        }
        let mut at = *tag;
        for _ in 0..=MAX_DEPTH {
            for removal in view.cuts.get(&at).into_iter().flatten() {
                out.insert(*removal);
                let mut up = by_hash.get(removal).map(|o| o.auth);
                for _ in 0..=MAX_DEPTH {
                    let Some(add) = up.and_then(|t| by_hash.get(&t)) else {
                        break;
                    };
                    out.insert(add.hash);
                    up = Some(add.auth);
                }
            }
            let Some(add) = by_hash.get(&at) else {
                break;
            };
            at = add.auth;
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const A: u8 = 1;
    pub(crate) const B: u8 = 2;
    pub(crate) const C: u8 = 3;
    pub(crate) const M: u8 = 4;
    pub(crate) const X: u8 = 5;
    pub(crate) const M2: u8 = 6;

    pub(crate) fn dev(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// The honest log of every device: position → hash. An operation is
    /// "attached" when it is the one at its position.
    #[derive(Default)]
    pub(crate) struct World {
        founder: Option<DeviceId>,
        pub genesis: Tag,
        pub ops: Vec<MOp>,
        logs: BTreeMap<DeviceId, BTreeMap<u64, Tag>>,
        forks: BTreeMap<DeviceId, u64>,
        next: u8,
    }

    impl Logs for World {
        fn pin(&self, device: &DeviceId, seq: u64, hash: &Tag) -> Pin {
            match self.logs.get(device).and_then(|l| l.get(&seq)) {
                Some(h) if h == hash => Pin::Confirmed,
                Some(_) => Pin::Contradicted,
                None => Pin::Open,
            }
        }
        fn fork(&self, device: &DeviceId) -> Option<u64> {
            self.forks.get(device).copied()
        }
    }

    impl World {
        pub fn new(founder: DeviceId) -> Self {
            let circle = CircleId::from_bytes([9; 16]);
            Self {
                founder: Some(founder),
                genesis: genesis_tag(&circle, &founder),
                ..Default::default()
            }
        }

        fn fresh(&mut self) -> Tag {
            self.next += 1;
            [self.next; 32]
        }

        /// An operation on the honest log of `author`.
        fn put(&mut self, author: DeviceId, seq: u64, auth: Tag, kind: MKind) -> Tag {
            let hash = self.fresh();
            self.logs.entry(author).or_default().insert(seq, hash);
            self.ops.push(MOp {
                author,
                seq,
                hash,
                auth,
                kind,
                held: Held::Attached,
            });
            hash
        }

        /// An operation that is not on the honest log (signed later, on a
        /// fork or beyond what anybody holds).
        fn forge(&mut self, author: DeviceId, seq: u64, auth: Tag, kind: MKind) -> Tag {
            let hash = self.fresh();
            let held = if self.logs.get(&author).is_some_and(|l| l.contains_key(&seq)) {
                Held::Conflict
            } else {
                Held::Loose
            };
            self.ops.push(MOp {
                author,
                seq,
                hash,
                auth,
                kind,
                held,
            });
            hash
        }

        pub fn add(&mut self, by: DeviceId, seq: u64, auth: Tag, device: DeviceId) -> Tag {
            self.put(by, seq, auth, MKind::Add { device })
        }

        /// Removal on the honest log of `by`, cutting `device` at the
        /// honest position `cut`.
        pub fn remove(
            &mut self,
            by: DeviceId,
            seq: u64,
            auth: Tag,
            device: DeviceId,
            tags: &[Tag],
            cut: u64,
        ) -> Tag {
            let cutoff_hash = self.hash_at(&device, cut);
            self.put(
                by,
                seq,
                auth,
                MKind::Remove {
                    device,
                    tags: tags.to_vec(),
                    cutoff_seq: cut,
                    cutoff_hash,
                },
            )
        }

        /// Removal signed off the honest log of `by` with any cut-off.
        pub fn forge_remove(
            &mut self,
            by: DeviceId,
            seq: u64,
            auth: Tag,
            device: DeviceId,
            tags: &[Tag],
            cut: (u64, Tag),
        ) -> Tag {
            self.forge(
                by,
                seq,
                auth,
                MKind::Remove {
                    device,
                    tags: tags.to_vec(),
                    cutoff_seq: cut.0,
                    cutoff_hash: cut.1,
                },
            )
        }

        pub fn hash_at(&self, device: &DeviceId, seq: u64) -> Tag {
            if seq == 0 {
                return ZERO;
            }
            self.logs[device][&seq]
        }

        pub fn view(&self) -> View {
            evaluate(&self.founder.unwrap(), &self.genesis, &self.ops, self)
        }

        pub fn members(&self) -> Vec<DeviceId> {
            self.view().members().into_iter().collect()
        }

        /// The result may not depend on the order of the operations.
        pub fn assert_order_independent(&self) {
            let expected = self.view();
            let mut ops = self.ops.clone();
            let n = ops.len();
            let mut state = 0x9e37_79b9_7f4a_7c15_u64;
            for _ in 0..40 {
                for i in (1..n).rev() {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    ops.swap(i, (state % (i as u64 + 1)) as usize);
                }
                let view = evaluate(&self.founder.unwrap(), &self.genesis, &ops, self);
                assert_eq!(view, expected);
                // Duplicates change nothing either.
                let mut twice = ops.clone();
                twice.extend(ops.iter().take(n / 2).cloned());
                assert_eq!(
                    evaluate(&self.founder.unwrap(), &self.genesis, &twice, self),
                    expected
                );
            }
        }
    }

    #[test]
    fn founder_alone_and_plain_admissions() {
        let mut w = World::new(dev(A));
        assert_eq!(w.members(), vec![dev(A)]);
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        w.add(dev(B), 1, tb, dev(C));
        assert_eq!(w.members(), vec![dev(A), dev(B), dev(C)]);
        w.assert_order_independent();
    }

    #[test]
    fn strangers_and_self_admission_do_nothing() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        // A stranger admits itself, admits others, removes the founder.
        w.forge(dev(X), 1, g, MKind::Add { device: dev(X) });
        let fake = w.forge(dev(X), 2, g, MKind::Add { device: dev(M) });
        w.forge_remove(dev(M), 1, fake, dev(A), &[g], (0, ZERO));
        w.forge_remove(dev(X), 3, g, dev(A), &[g], (0, ZERO));
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A)]));
        assert!(v.removals.is_empty());
        assert!(v.keep.is_empty(), "nothing of it is worth keeping");
    }

    #[test]
    fn removal_cuts_what_the_removed_device_signs_afterwards() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        // A has seen M's log up to 1 and removes it.
        w.remove(dev(A), 2, g, dev(M), &[tm], 1);
        // Afterwards M admits a fresh identity: beyond the cut-off, on a
        // fork below it, and under a made-up position.
        let t2 = w.forge(dev(M), 2, tm, MKind::Add { device: dev(M2) });
        w.forge(dev(M), 1, tm, MKind::Add { device: dev(X) });
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B)]));
        assert_eq!(v.tags[&tb].chain, Chain::Valid);
        assert_eq!(v.tags[&t2].chain, Chain::Broken);
        assert!(!v.devices.contains_key(&dev(M2)));
        w.assert_order_independent();
    }

    #[test]
    fn leaving_cuts_at_the_removal_itself() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(B), 1, tb, dev(C));
        // B leaves with its operation 2.
        w.put(
            dev(B),
            2,
            tb,
            MKind::Remove {
                device: dev(B),
                tags: vec![tb],
                cutoff_seq: 0,
                cutoff_hash: ZERO,
            },
        );
        w.forge(dev(B), 3, tb, MKind::Add { device: dev(X) });
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(C)]));
        assert_eq!(v.tags[&tc].chain, Chain::Valid);
        w.assert_order_independent();
    }

    /// Review N1: the stolen device removes a bystander below the admission
    /// of the device that removed it. Both removals stand.
    #[test]
    fn n1_removing_a_bystander_does_not_keep_the_attacker_in() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let _tc = w.add(dev(A), 1, g, dev(C));
        let tm = w.add(dev(A), 2, g, dev(M));
        let tx = w.add(dev(A), 3, g, dev(X));
        w.remove(dev(X), 1, tx, dev(M), &[tm], 0);
        // M cuts A right after its own admission, before X's.
        let cut = (2, w.hash_at(&dev(A), 2));
        w.forge_remove(dev(M), 1, tm, dev(A), &[g], cut);
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(C)]));
        assert_eq!(v.tags[&tm].state, TagState::Void, "cut at 0 by X");
        assert_eq!(v.tags[&tx].chain, Chain::Broken);
        w.assert_order_independent();
    }

    /// Review N1b: a removal made long ago is not undone by cutting its
    /// author below it.
    #[test]
    fn n1b_an_old_removal_stays() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm = w.add(dev(A), 2, g, dev(M));
        let tx = w.add(dev(A), 3, g, dev(X));
        w.remove(dev(A), 4, g, dev(M), &[tm], 0);
        w.remove(dev(A), 5, g, dev(X), &[tx], 0);
        let cut = (3, w.hash_at(&dev(A), 3));
        w.forge_remove(dev(X), 1, tx, dev(A), &[g], cut);
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(B)]));
        assert_ne!(v.tags[&tm].state, TagState::Live);
        assert_eq!(v.tags[&tb].chain, Chain::Valid);
        w.assert_order_independent();
    }

    #[test]
    fn mutual_removal_takes_both_out() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(A), 2, g, dev(C));
        w.remove(dev(A), 3, g, dev(B), &[tb], 0);
        let cut = (2, w.hash_at(&dev(A), 2));
        w.put(
            dev(B),
            1,
            tb,
            MKind::Remove {
                device: dev(A),
                tags: vec![g],
                cutoff_seq: cut.0,
                cutoff_hash: cut.1,
            },
        );
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(C)]));
        assert_eq!(v.tags[&tc].chain, Chain::Valid);
        w.assert_order_independent();
    }

    /// An identity forged after the removal can sign removals (it is
    /// rooted) but is never a member, and gives its maker nothing new.
    #[test]
    fn forged_accomplice_is_rooted_but_never_a_member() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm = w.add(dev(A), 2, g, dev(M));
        w.remove(dev(A), 3, g, dev(M), &[tm], 0);
        let t2 = w.forge(dev(M), 1, tm, MKind::Add { device: dev(M2) });
        // M2 "re-admits" M and removes B.
        let again = w.forge(dev(M2), 1, t2, MKind::Add { device: dev(M) });
        let r = w.forge_remove(dev(M2), 2, t2, dev(B), &[tb], (0, ZERO));
        let v = w.view();
        assert!(v.removals.contains(&r));
        assert_eq!(v.members(), BTreeSet::from([dev(A)]));
        assert_eq!(v.tags[&again].chain, Chain::Broken);
        // The removal and the admission that roots its signer travel on.
        assert!(v.carry.contains(&r) && v.carry.contains(&t2));
        w.assert_order_independent();
    }

    /// The reason for "two different cut-offs void the tag": a lower
    /// cut-off pinned to a fork that contains a fresh admission must not
    /// replace the honest one.
    #[test]
    fn a_lower_cut_off_on_a_fork_admits_nobody() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        // M's honest log: positions 1 (admits B), 2, 3.
        w.logs.get_mut(&dev(M)).unwrap().insert(2, [0xa2; 32]);
        w.logs.get_mut(&dev(M)).unwrap().insert(3, [0xa3; 32]);
        w.remove(dev(A), 2, g, dev(M), &[tm], 3);
        assert_eq!(w.members(), vec![dev(A), dev(B)]);
        // The thief forks M's log at 2 with an admission and "leaves" with
        // a cut-off on that fork, lower than the honest one.
        let t2 = w.forge(dev(M), 2, tm, MKind::Add { device: dev(M2) });
        w.forge_remove(dev(M2), 1, t2, dev(M), &[tm], (2, t2));
        let v = w.view();
        assert_eq!(v.tags[&tm].state, TagState::Void);
        assert_eq!(v.members(), BTreeSet::from([dev(A)]));
        assert_eq!(
            v.tags[&tb].chain,
            Chain::Broken,
            "the price: B has to pair again"
        );
        // Even a device whose copy of M's log is the fork sees it that way.
        let mut poisoned = World::new(dev(A));
        poisoned.ops = w.ops.clone();
        for op in &mut poisoned.ops {
            if op.hash == t2 {
                op.held = Held::Attached;
            }
        }
        poisoned
            .logs
            .insert(dev(M), BTreeMap::from([(1, tb), (2, t2)]));
        assert_eq!(poisoned.view().members(), BTreeSet::from([dev(A)]));
        w.assert_order_independent();
    }

    #[test]
    fn a_bogus_cut_off_hash_voids_what_hangs_below_but_keeps_the_removal() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tm = w.add(dev(A), 2, g, dev(M));
        w.remove(dev(A), 3, g, dev(M), &[tm], 0);
        w.forge_remove(dev(M), 1, tm, dev(A), &[g], (2, [0x42; 32]));
        let v = w.view();
        assert_eq!(
            v.tags[&g].state,
            TagState::Cut {
                seq: 2,
                hash: [0x42; 32]
            }
        );
        assert!(v.members().is_empty(), "A is out; B cannot be verified");
        assert_eq!(v.tags[&tb].chain, Chain::Broken);
        w.assert_order_independent();
    }

    #[test]
    fn an_undecided_cut_off_is_pending_not_broken() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        // The removal cuts M at 5; this device holds M's log up to 1 only.
        w.forge_remove(dev(A), 2, g, dev(M), &[tm], (5, [0x55; 32]));
        let v = w.view();
        assert_eq!(v.tags[&tb].chain, Chain::Pending);
        assert_eq!(
            v.devices[&dev(B)],
            Status::Out {
                limit: None,
                pending: Some(tb)
            }
        );
        // Once the log is there and matches, B is a member again.
        for s in 2..5 {
            w.logs.get_mut(&dev(M)).unwrap().insert(s, [s as u8; 32]);
        }
        w.logs.get_mut(&dev(M)).unwrap().insert(5, [0x55; 32]);
        assert!(w.view().is_member(&dev(B)));
        // A vouched admission counts before the log is there.
        w.logs.get_mut(&dev(M)).unwrap().retain(|s, _| *s < 1);
        for op in &mut w.ops {
            if op.hash == tb {
                op.held = Held::Vouched;
            }
        }
        assert!(w.view().is_member(&dev(B)));
    }

    #[test]
    fn a_known_fork_below_the_cut_off_voids_the_tag() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        w.logs.get_mut(&dev(M)).unwrap().insert(2, [0xa2; 32]);
        w.remove(dev(A), 2, g, dev(M), &[tm], 2);
        assert!(w.view().is_member(&dev(B)));
        w.forks.insert(dev(M), 3);
        assert!(
            w.view().is_member(&dev(B)),
            "a fork beyond the cut-off is irrelevant"
        );
        w.forks.insert(dev(M), 2);
        let v = w.view();
        assert_eq!(v.tags[&tm].state, TagState::Void);
        assert_eq!(v.tags[&tb].chain, Chain::Broken);
    }

    #[test]
    fn readmission_is_a_new_tag_and_old_signatures_stay_void() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        w.remove(dev(A), 2, g, dev(B), &[tb], 0);
        // While out, B signs an admission under its old tag.
        w.forge(dev(B), 1, tb, MKind::Add { device: dev(X) });
        let tb2 = w.add(dev(A), 3, g, dev(B));
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B)]));
        assert_eq!(v.auth_tag(&dev(B)), Some(tb2));
        assert_eq!(v.live_tags(&dev(B)), vec![tb2]);
        w.assert_order_independent();
    }

    #[test]
    fn chains_longer_than_the_limit_are_not_rooted() {
        let mut w = World::new(dev(A));
        let mut tag = w.genesis;
        let mut signer = dev(A);
        let mut last = dev(A);
        for i in 0..(MAX_DEPTH + 5) {
            let next = DeviceId::from_bytes({
                let mut b = [0x80u8; 32];
                b[0] = (i % 251) as u8;
                b[1] = (i / 251) as u8;
                b
            });
            let hash = {
                let mut h = [0x70u8; 32];
                h[0] = (i % 251) as u8;
                h[1] = (i / 251) as u8;
                h
            };
            w.ops.push(MOp {
                author: signer,
                seq: 1,
                hash,
                auth: tag,
                kind: MKind::Add { device: next },
                held: Held::Loose,
            });
            tag = hash;
            signer = next;
            last = next;
        }
        let v = w.view();
        assert_eq!(v.members().len(), MAX_DEPTH + 1);
        assert!(!v.is_member(&last));
        w.assert_order_independent();
    }

    /// Second review, N7: a removal touches the tags it names, if they are
    /// tags of the device it names, and nothing else.
    #[test]
    fn a_removal_touches_only_the_named_tags_of_the_named_device() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(A), 2, g, dev(C));
        // "Remove B", naming C's tag, a made-up tag, and nothing.
        w.remove(dev(A), 3, g, dev(B), &[tc], 0);
        w.remove(dev(A), 4, g, dev(B), &[[0xee; 32]], 0);
        w.remove(dev(A), 5, g, dev(B), &[], 0);
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B), dev(C)]));
        assert_eq!(v.tags[&tb].state, TagState::Live);
        assert!(v.carry.is_empty());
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
