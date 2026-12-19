//! The membership model: who is a member of the circle, decided from the
//! admissions on the verified logs and from removals.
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
//!    rooted tag of its own. It counts for good. It names one tag of one
//!    device and a **cut-off** `(seq, hash)`: a position in that device's
//!    hash-chained log. A device that leaves removes itself; the cut-off is
//!    that operation.
//! 3. **State of a tag.** No removal: *live*. One cut-off: *cut* there. Two
//!    different cut-offs, a cut-off at position 0, or proof that the device
//!    signed two different operations for a position up to the cut-off:
//!    *void*, which is a cut-off before everything.
//! 4. **Members.** A device is a member when it has a live tag whose whole
//!    admission chain holds: every `MemberAdd` on the way up was signed
//!    under a tag that is live, or lies on the signer's log within the
//!    cut-off of that tag.
//!
//! # Two kinds of evidence
//!
//! * **Admissions count only on the verified log of their signer.** The
//!   evaluation is given the admissions a device has committed to the
//!   hash-chained logs it holds, and nothing else: an admission that is
//!   merely signed makes nobody a member. (Rule 1 alone is weaker on
//!   purpose: it is what makes a *removal* count, see below.)
//! * **Removals travel on their own**, as certificates: the removal with
//!   the admissions that root its signer ([`verify_certificate`]). A
//!   removal signed beyond its signer's cut-off, or by a device that never
//!   was a member in good standing, counts all the same; that is the price
//!   of "a removed device never comes back".
//!
//! [`evaluate`] is a function of the admissions held, the cut-offs known
//! per tag and what the logs say about each cut-off ([`Logs`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::types::{CircleId, DeviceId};

/// Hash of an operation; for a `MemberAdd` also the tag of the admission.
pub type Tag = [u8; 32];

/// The all-zero hash: "before the first operation".
pub const ZERO: Tag = [0u8; 32];

/// Longest admission chain (founder → … → device) that is recognised.
pub const MAX_DEPTH: usize = 128;

/// An admission (`MemberAdd`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Add {
    /// Signer.
    pub author: DeviceId,
    /// Position in the signer's log.
    pub seq: u64,
    /// Hash of the operation: the tag it creates.
    pub hash: Tag,
    /// Tag the signer acts under.
    pub auth: Tag,
    /// Device being admitted.
    pub device: DeviceId,
}

/// A removal (`MemberRemove`) as the rules see it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Removal {
    /// Signer.
    pub author: DeviceId,
    /// Tag the signer acts under.
    pub auth: Tag,
    /// Device being removed.
    pub device: DeviceId,
    /// The tag of `device` that is revoked.
    pub tag: Tag,
    /// The cut-off (for a device that leaves: the removal itself).
    pub cut: (u64, Tag),
}

/// How the verified log held for a device relates to a cut-off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pin {
    /// The log reaches the position and has that hash there.
    Confirmed,
    /// The log has another hash there, or cannot lead to it.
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
    /// Undecided: a log is not held up to a cut-off yet.
    Pending,
    /// Some admission on the way up does not count, for good.
    Broken,
}

/// A rooted tag whose admission is on a held log.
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

/// Membership status of a device.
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
        /// A live tag of it whose chain is undecided.
        pending: Option<Tag>,
    },
}

/// Result of [`evaluate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Every device with a tag whose chain is not broken.
    pub devices: BTreeMap<DeviceId, Status>,
    /// Every rooted tag whose admission is held.
    pub tags: BTreeMap<Tag, TagInfo>,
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

    /// The live tags of `device` whose chain is not broken: what removing
    /// it has to revoke. (Tags that are removed already are left alone: a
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

/// Rule 1: the device `tag` admits and the length of its admission chain,
/// if the chain leads to the founder. `lookup` finds an admission by hash.
pub fn rooted(
    founder: &DeviceId,
    genesis: &Tag,
    tag: &Tag,
    lookup: &dyn Fn(&Tag) -> Option<Add>,
) -> Option<(DeviceId, usize)> {
    let mut path: Vec<Add> = Vec::new();
    let mut at = *tag;
    while at != *genesis {
        if path.len() >= MAX_DEPTH {
            return None;
        }
        let add = lookup(&at).filter(|a| a.hash == at && a.device != a.author)?;
        at = add.auth;
        path.push(add);
    }
    // From the founder downwards: each admission is signed by the device
    // the one above admitted.
    let mut device = *founder;
    for add in path.iter().rev() {
        if add.author != device {
            return None;
        }
        device = add.device;
    }
    Some((device, path.len()))
}

/// Rule 2 for a removal that arrives on its own: it counts when the
/// admissions in `chain` (together with those `held` on logs) root the tag
/// its signer acts under, and that tag is the signer's.
pub fn verify_certificate(
    founder: &DeviceId,
    genesis: &Tag,
    removal: &Removal,
    chain: &[Add],
    held: &dyn Fn(&Tag) -> Option<Add>,
) -> bool {
    let lookup = |tag: &Tag| {
        chain
            .iter()
            .find(|a| a.hash == *tag)
            .copied()
            .or_else(|| held(tag))
    };
    rooted(founder, genesis, &removal.auth, &lookup).is_some_and(|(d, _)| d == removal.author)
}

/// Computes the member list.
///
/// * `adds`: the admissions of this circle on the verified logs held.
/// * `cuts`: per tag, the cut-offs of the removals that count (rule 2),
///   each with the device the removal names.
/// * `logs`: what the verified logs say about cut-offs.
pub fn evaluate(
    founder: &DeviceId,
    genesis: &Tag,
    adds: &[Add],
    cuts: &BTreeMap<Tag, Vec<(DeviceId, u64, Tag)>>,
    logs: &dyn Logs,
) -> View {
    let by_hash: BTreeMap<Tag, Add> = adds
        .iter()
        .filter(|a| a.device != a.author)
        .map(|a| (a.hash, *a))
        .collect();
    // Rule 1, memoized: shallow tags first so every lookup is one step.
    let mut device_of: BTreeMap<Tag, (DeviceId, usize)> = BTreeMap::new();
    device_of.insert(*genesis, (*founder, 0));
    let mut unresolved: Vec<&Add> = by_hash.values().collect();
    loop {
        let before = unresolved.len();
        unresolved.retain(|add| match device_of.get(&add.auth) {
            Some((signer, depth)) if *signer == add.author && *depth < MAX_DEPTH => {
                device_of.insert(add.hash, (add.device, depth + 1));
                false
            }
            Some(_) => false,
            None => true,
        });
        if unresolved.len() == before {
            break;
        }
    }

    // Rule 3.
    let state_of = |tag: &Tag, device: &DeviceId| -> TagState {
        let mut found: BTreeSet<(u64, Tag)> = BTreeSet::new();
        for (named, seq, hash) in cuts.get(tag).into_iter().flatten() {
            if named == device {
                found.insert(if *seq == 0 { (0, ZERO) } else { (*seq, *hash) });
            }
        }
        let Some((seq, hash)) = found.first().copied() else {
            return TagState::Live;
        };
        if found.len() > 1 || seq == 0 || logs.fork(device).is_some_and(|at| at <= seq) {
            TagState::Void
        } else {
            TagState::Cut { seq, hash }
        }
    };

    // Rule 4, from the founder downwards.
    let mut view = View::default();
    let mut order: Vec<(usize, Tag)> = device_of.iter().map(|(t, (_, d))| (*d, *t)).collect();
    order.sort();
    for (depth, tag) in order {
        let device = device_of[&tag].0;
        let state = state_of(&tag, &device);
        let chain = if tag == *genesis {
            Chain::Valid
        } else {
            let add = by_hash[&tag];
            let above = view.tags.get(&add.auth).copied();
            let link = match above.map(|a| a.state) {
                None | Some(TagState::Void) => Chain::Broken,
                Some(TagState::Live) => Chain::Valid,
                Some(TagState::Cut { seq, .. }) if add.seq > seq => Chain::Broken,
                Some(TagState::Cut { seq, hash }) => match logs.pin(&add.author, seq, &hash) {
                    Pin::Confirmed => Chain::Valid,
                    Pin::Contradicted => Chain::Broken,
                    Pin::Open => Chain::Pending,
                },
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
    view
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const A: u8 = 1;
    const B: u8 = 2;
    const C: u8 = 3;
    const M: u8 = 4;
    const X: u8 = 5;
    const M2: u8 = 6;

    fn dev(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    /// Held logs (position → hash), held admissions, known cut-offs.
    #[derive(Default)]
    struct World {
        founder: Option<DeviceId>,
        genesis: Tag,
        adds: Vec<Add>,
        cuts: BTreeMap<Tag, Vec<(DeviceId, u64, Tag)>>,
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
        fn new(founder: DeviceId) -> Self {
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

        /// An admission on the held log of `by`.
        fn add(&mut self, by: DeviceId, seq: u64, auth: Tag, device: DeviceId) -> Tag {
            let hash = self.fresh();
            self.logs.entry(by).or_default().insert(seq, hash);
            self.adds.push(Add {
                author: by,
                seq,
                hash,
                auth,
                device,
            });
            hash
        }

        /// Any other operation on the held log of `by`.
        fn other(&mut self, by: DeviceId, seq: u64) -> Tag {
            let hash = self.fresh();
            self.logs.entry(by).or_default().insert(seq, hash);
            hash
        }

        /// A removal that counts: cuts `tag` of `device` at the held
        /// position `at`.
        fn cut(&mut self, tag: Tag, device: DeviceId, at: u64) {
            let hash = if at == 0 {
                ZERO
            } else {
                self.logs[&device][&at]
            };
            self.cut_at(tag, device, (at, hash));
        }

        fn cut_at(&mut self, tag: Tag, device: DeviceId, cut: (u64, Tag)) {
            self.cuts
                .entry(tag)
                .or_default()
                .push((device, cut.0, cut.1));
        }

        fn view(&self) -> View {
            let view = evaluate(
                &self.founder.unwrap(),
                &self.genesis,
                &self.adds,
                &self.cuts,
                self,
            );
            // The order of the input plays no part.
            let mut adds = self.adds.clone();
            adds.reverse();
            let mut cuts = self.cuts.clone();
            for list in cuts.values_mut() {
                list.reverse();
                let twice = list.clone();
                list.extend(twice);
            }
            assert_eq!(
                evaluate(&self.founder.unwrap(), &self.genesis, &adds, &cuts, self),
                view
            );
            view
        }

        fn members(&self) -> Vec<DeviceId> {
            self.view().members().into_iter().collect()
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
    }

    #[test]
    fn admissions_that_do_not_chain_to_the_founder_do_nothing() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        // Self-admission, an admission under somebody else's tag, one under
        // a tag that does not exist.
        w.add(dev(X), 1, g, dev(X));
        w.add(dev(X), 2, g, dev(M));
        let tb = w.add(dev(A), 1, g, dev(B));
        w.add(dev(C), 1, tb, dev(M2));
        w.add(dev(B), 1, [0xee; 32], dev(M2));
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B)]));
        assert_eq!(v.tags.len(), 2);
    }

    #[test]
    fn a_cut_off_keeps_what_was_admitted_before_it() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        // M's log held here goes on: position 2 is an admission M signed
        // while this device still took it for a member.
        let t2 = w.add(dev(M), 2, tm, dev(M2));
        w.cut(tm, dev(M), 1);
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B)]));
        assert_eq!(v.tags[&tb].chain, Chain::Valid);
        assert_eq!(v.tags[&t2].chain, Chain::Broken);
        assert_eq!(
            v.devices[&dev(M)],
            Status::Out {
                limit: Some((1, tb)),
                pending: None
            }
        );
        assert!(!v.devices.contains_key(&dev(M2)));
    }

    /// Review N1: the stolen device cuts a bystander (the founder) below
    /// the admission of the device that removed it. Both removals stand.
    #[test]
    fn n1_cutting_a_bystander_does_not_keep_the_attacker_in() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        w.add(dev(A), 1, g, dev(C));
        let tm = w.add(dev(A), 2, g, dev(M));
        let tx = w.add(dev(A), 3, g, dev(X));
        w.cut(tm, dev(M), 0); // signed by X
        w.cut(g, dev(A), 2); // signed by M
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(C)]));
        assert_eq!(v.tags[&tx].chain, Chain::Broken);
    }

    /// Two different cut-offs void the tag: a second removal cannot move
    /// the cut-off onto a chain of its signer's choosing.
    #[test]
    fn two_different_cut_offs_void_the_tag() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        w.other(dev(M), 2);
        w.other(dev(M), 3);
        w.cut(tm, dev(M), 3);
        assert_eq!(w.members(), vec![dev(A), dev(B)]);
        // The same cut-off again changes nothing.
        w.cut(tm, dev(M), 3);
        assert_eq!(w.members(), vec![dev(A), dev(B)]);
        // A lower one "on a fork": void.
        w.cut_at(tm, dev(M), (2, [0x77; 32]));
        let v = w.view();
        assert_eq!(v.tags[&tm].state, TagState::Void);
        assert_eq!(v.tags[&tb].chain, Chain::Broken);
        assert_eq!(v.members(), BTreeSet::from([dev(A)]));
    }

    #[test]
    fn a_removal_touches_only_the_tag_of_the_device_it_names() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        let tc = w.add(dev(A), 2, g, dev(C));
        // "Remove B", naming C's tag; and a tag that does not exist.
        w.cut(tc, dev(B), 0);
        w.cut([0xee; 32], dev(B), 0);
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B), dev(C)]));
        assert_eq!(v.tags[&tb].state, TagState::Live);
        assert_eq!(v.tags[&tc].state, TagState::Live);
    }

    #[test]
    fn a_cut_off_that_matches_nothing_voids_what_hangs_below() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        w.other(dev(A), 2);
        w.cut_at(g, dev(A), (2, [0x42; 32]));
        let v = w.view();
        assert!(v.members().is_empty());
        assert_eq!(v.tags[&tb].chain, Chain::Broken);
    }

    #[test]
    fn a_cut_off_beyond_the_held_log_is_pending() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        w.cut_at(tm, dev(M), (5, [0x55; 32]));
        let v = w.view();
        assert_eq!(v.tags[&tb].chain, Chain::Pending);
        assert_eq!(
            v.devices[&dev(B)],
            Status::Out {
                limit: None,
                pending: Some(tb)
            }
        );
        for s in 2..5 {
            w.other(dev(M), s);
        }
        w.logs.get_mut(&dev(M)).unwrap().insert(5, [0x55; 32]);
        assert!(w.view().is_member(&dev(B)));
    }

    #[test]
    fn a_known_fork_up_to_the_cut_off_voids_the_tag() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tm = w.add(dev(A), 1, g, dev(M));
        let tb = w.add(dev(M), 1, tm, dev(B));
        w.other(dev(M), 2);
        w.cut(tm, dev(M), 2);
        assert!(w.view().is_member(&dev(B)));
        w.forks.insert(dev(M), 3);
        assert!(
            w.view().is_member(&dev(B)),
            "beyond the cut-off: irrelevant"
        );
        w.forks.insert(dev(M), 2);
        let v = w.view();
        assert_eq!(v.tags[&tm].state, TagState::Void);
        assert_eq!(v.tags[&tb].chain, Chain::Broken);
    }

    #[test]
    fn readmission_is_a_new_tag() {
        let mut w = World::new(dev(A));
        let g = w.genesis;
        let tb = w.add(dev(A), 1, g, dev(B));
        w.cut(tb, dev(B), 0);
        assert_eq!(w.members(), vec![dev(A)]);
        let tb2 = w.add(dev(A), 2, g, dev(B));
        let v = w.view();
        assert_eq!(v.members(), BTreeSet::from([dev(A), dev(B)]));
        assert_eq!(v.auth_tag(&dev(B)), Some(tb2));
        assert_eq!(v.live_tags(&dev(B)), vec![tb2]);
    }

    #[test]
    fn chains_longer_than_the_limit_are_not_rooted() {
        let mut w = World::new(dev(A));
        let mut tag = w.genesis;
        let mut signer = dev(A);
        let mut last = dev(A);
        for i in 0..(MAX_DEPTH + 5) {
            let mut b = [0x80u8; 32];
            b[0] = (i % 251) as u8;
            b[1] = (i / 251) as u8;
            let next = DeviceId::from_bytes(b);
            let mut hash = [0x70u8; 32];
            hash[0] = (i % 251) as u8;
            hash[1] = (i / 251) as u8;
            w.adds.push(Add {
                author: signer,
                seq: 1,
                hash,
                auth: tag,
                device: next,
            });
            tag = hash;
            signer = next;
            last = next;
        }
        let v = w.view();
        assert_eq!(v.members().len(), MAX_DEPTH + 1);
        assert!(!v.is_member(&last));
        // The same limit for certificates.
        let lookup = |t: &Tag| w.adds.iter().find(|a| a.hash == *t).copied();
        assert!(rooted(&dev(A), &w.genesis, &w.adds[MAX_DEPTH - 1].hash, &lookup).is_some());
        assert!(rooted(&dev(A), &w.genesis, &w.adds[MAX_DEPTH].hash, &lookup).is_none());
    }

    #[test]
    fn certificates_root_their_signer_by_signatures_alone() {
        let w = World::new(dev(A));
        let g = w.genesis;
        // M was admitted by A; after it was removed it mints M2.
        let add_m = Add {
            author: dev(A),
            seq: 2,
            hash: [1; 32],
            auth: g,
            device: dev(M),
        };
        let mint = Add {
            author: dev(M),
            seq: 99,
            hash: [2; 32],
            auth: add_m.hash,
            device: dev(M2),
        };
        let removal = Removal {
            author: dev(M2),
            auth: mint.hash,
            device: dev(B),
            tag: [3; 32],
            cut: (0, ZERO),
        };
        let nothing = |_: &Tag| None;
        let held = |t: &Tag| (*t == add_m.hash).then_some(add_m);
        assert!(verify_certificate(
            &dev(A),
            &g,
            &removal,
            &[add_m, mint],
            &nothing
        ));
        assert!(verify_certificate(&dev(A), &g, &removal, &[mint], &held));
        // Without the admission that roots the signer, or under a tag that
        // belongs to another device: no.
        assert!(!verify_certificate(
            &dev(A),
            &g,
            &removal,
            &[mint],
            &nothing
        ));
        let stolen = Removal {
            author: dev(X),
            ..removal
        };
        assert!(!verify_certificate(
            &dev(A),
            &g,
            &stolen,
            &[add_m, mint],
            &nothing
        ));
        // The founder acts under the genesis tag.
        let by_founder = Removal {
            author: dev(A),
            auth: g,
            ..removal
        };
        assert!(verify_certificate(&dev(A), &g, &by_founder, &[], &nothing));
    }

    #[test]
    fn genesis_tag_binds_circle_and_founder() {
        let c1 = CircleId::from_bytes([1; 16]);
        let c2 = CircleId::from_bytes([2; 16]);
        assert_ne!(genesis_tag(&c1, &dev(A)), genesis_tag(&c2, &dev(A)));
        assert_ne!(genesis_tag(&c1, &dev(A)), genesis_tag(&c1, &dev(B)));
    }
}
