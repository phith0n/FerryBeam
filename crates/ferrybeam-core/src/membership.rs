//! The membership model: who is a member of the circle (rules in
//! `docs/core-api.md` section 13).
//!
//! * **Roots.** A device that starts a circle of its own is its root. A
//!   device that joins takes the member list its host gave it as roots: it
//!   just paired with that host in person and trusts it.
//! * **Admissions.** A `MemberAdd` signed by a device that is a root or was
//!   itself admitted makes the named device admitted too. Admissions are
//!   taken from the logs held here and from admissions a device presents
//!   when it connects (signed by a member).
//! * **Removals.** A `MemberRemove` signed by such a device puts the named
//!   device on the circle's list of removed devices, for good. The list is
//!   kept apart from the logs; nothing takes a device off it.
//! * **Members** are the admitted devices (roots included) that are not on
//!   the list.
//!
//! What a device admitted before it was removed stays admitted. Once a
//! device is known to be removed, nothing it signs is taken in any more
//! (see `Store::ingest`); what was taken in before stays.

use std::collections::BTreeSet;

use crate::types::DeviceId;

/// Hash of an operation.
pub type Hash = [u8; 32];

/// The all-zero hash: "before the first operation".
pub const ZERO: Hash = [0u8; 32];

/// A membership operation as the evaluation sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct MemberOp {
    /// Signer.
    pub author: DeviceId,
    /// Device admitted or removed.
    pub device: DeviceId,
    /// A removal (else an admission).
    pub removal: bool,
}

/// Result of [`evaluate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Roots and every device admitted by an admitted device.
    pub admitted: BTreeSet<DeviceId>,
    /// The list of removed devices (the one kept, plus what `ops` add).
    pub removed: BTreeSet<DeviceId>,
}

impl View {
    /// True when `device` is a member.
    pub fn is_member(&self, device: &DeviceId) -> bool {
        self.admitted.contains(device) && !self.removed.contains(device)
    }

    /// The members.
    pub fn members(&self) -> BTreeSet<DeviceId> {
        self.admitted.difference(&self.removed).copied().collect()
    }
}

/// Evaluates the membership from the roots, the membership operations
/// held, and the list of removed devices kept so far.
pub fn evaluate(
    roots: &BTreeSet<DeviceId>,
    ops: &[MemberOp],
    removed: &BTreeSet<DeviceId>,
) -> View {
    let mut admitted = roots.clone();
    loop {
        let before = admitted.len();
        for op in ops {
            if !op.removal && admitted.contains(&op.author) {
                admitted.insert(op.device);
            }
        }
        if admitted.len() == before {
            break;
        }
    }
    let mut removed = removed.clone();
    for op in ops {
        if op.removal && admitted.contains(&op.author) {
            removed.insert(op.device);
        }
    }
    View { admitted, removed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn add(author: u8, device: u8) -> MemberOp {
        MemberOp {
            author: d(author),
            device: d(device),
            removal: false,
        }
    }

    fn remove(author: u8, device: u8) -> MemberOp {
        MemberOp {
            author: d(author),
            device: d(device),
            removal: true,
        }
    }

    fn roots(ids: &[u8]) -> BTreeSet<DeviceId> {
        ids.iter().map(|n| d(*n)).collect()
    }

    #[test]
    fn admissions_chain_from_the_roots_in_any_order() {
        let ops = [add(2, 3), add(1, 2), add(3, 4)];
        let view = evaluate(&roots(&[1]), &ops, &BTreeSet::new());
        assert_eq!(view.members(), roots(&[1, 2, 3, 4]));
    }

    #[test]
    fn an_admission_by_a_stranger_counts_for_nothing() {
        let ops = [add(9, 5), remove(9, 1)];
        let view = evaluate(&roots(&[1]), &ops, &BTreeSet::new());
        assert_eq!(view.members(), roots(&[1]));
        assert!(view.removed.is_empty());
    }

    #[test]
    fn a_removal_is_for_good_and_keeps_what_the_device_admitted_before() {
        let ops = [add(1, 2), add(2, 3), remove(1, 2)];
        let view = evaluate(&roots(&[1]), &ops, &BTreeSet::new());
        assert_eq!(view.members(), roots(&[1, 3]));
        assert!(!view.is_member(&d(2)));
        // Admitted again later: still removed.
        let ops = [add(1, 2), add(2, 3), remove(1, 2), add(3, 2)];
        let view = evaluate(&roots(&[1]), &ops, &BTreeSet::new());
        assert!(!view.is_member(&d(2)));
        // The kept list alone is enough.
        let view = evaluate(&roots(&[1]), &[add(1, 2)], &roots(&[2]));
        assert!(!view.is_member(&d(2)));
    }

    #[test]
    fn leaving_is_removing_oneself() {
        let ops = [add(1, 2), remove(2, 2)];
        let view = evaluate(&roots(&[1]), &ops, &BTreeSet::new());
        assert_eq!(view.members(), roots(&[1]));
    }
}
