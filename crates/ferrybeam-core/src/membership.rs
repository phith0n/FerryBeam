//! The membership model: who is a member of the circle (rules in
//! `docs/core-api.md` section 13).
//!
//! * **Roots.** A device that starts a circle of its own is its root. A
//!   device that joins takes the member list its host gave it as roots: it
//!   just paired with that host in person and trusts it.
//! * **Admissions.** A `MemberAdd` signed by a device that is a root or was
//!   itself admitted makes the named device admitted. Admissions are taken
//!   from the logs held here and from admissions a device presents when it
//!   connects (signed by a member).
//! * **Removals.** A `MemberRemove` signed by an admitted device removes the
//!   admission the named device had at that time. The newer of the two wins
//!   per device (by the operations' timestamps): a later admission, which
//!   only a member can sign through a new pairing, brings the device back;
//!   nothing else does.
//! * **Members** are the admitted devices (roots included) whose latest
//!   admission is newer than their latest removal.
//!
//! What a device admitted before it was removed stays admitted. While a
//! device is removed, nothing it signs is taken in (see `Store::ingest`).

use std::collections::{BTreeMap, BTreeSet};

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
    /// The operation's timestamp (hybrid logical clock).
    pub ts: u64,
}

/// Result of [`evaluate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    /// Roots and every device admitted by an admitted device.
    pub admitted: BTreeSet<DeviceId>,
    /// Devices whose latest removal is newer than their latest admission,
    /// with that removal's timestamp.
    pub removed: BTreeMap<DeviceId, u64>,
}

impl View {
    /// True when `device` is a member.
    pub fn is_member(&self, device: &DeviceId) -> bool {
        self.admitted.contains(device) && !self.removed.contains_key(device)
    }

    /// The members.
    pub fn members(&self) -> BTreeSet<DeviceId> {
        self.admitted
            .iter()
            .filter(|d| !self.removed.contains_key(d))
            .copied()
            .collect()
    }
}

/// Evaluates the membership from the roots, the membership operations
/// held, and the removals kept on their own (`kept`: device → timestamp of
/// its removal, as a host listed them when this device joined).
pub fn evaluate(
    roots: &BTreeSet<DeviceId>,
    ops: &[MemberOp],
    kept: &BTreeMap<DeviceId, u64>,
) -> View {
    let mut admitted = roots.clone();
    loop {
        let before = admitted.len();
        // Nobody admits itself (a removed device cannot sign itself back).
        for op in ops.iter().filter(|op| op.author != op.device) {
            if !op.removal && admitted.contains(&op.author) {
                admitted.insert(op.device);
            }
        }
        if admitted.len() == before {
            break;
        }
    }
    // Latest admission and removal per device (roots count as admitted at
    // the very beginning).
    let mut added: BTreeMap<DeviceId, u64> = roots.iter().map(|d| (*d, 0)).collect();
    let mut removed = kept.clone();
    for op in ops
        .iter()
        .filter(|op| admitted.contains(&op.author) && (op.removal || op.author != op.device))
    {
        let map = if op.removal { &mut removed } else { &mut added };
        let at = map.entry(op.device).or_insert(op.ts);
        *at = (*at).max(op.ts);
    }
    removed.retain(|device, at| added.get(device).is_none_or(|a| *at >= *a));
    View { admitted, removed }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    fn add(author: u8, device: u8, ts: u64) -> MemberOp {
        MemberOp {
            author: d(author),
            device: d(device),
            removal: false,
            ts,
        }
    }

    fn remove(author: u8, device: u8, ts: u64) -> MemberOp {
        MemberOp {
            author: d(author),
            device: d(device),
            removal: true,
            ts,
        }
    }

    fn roots(ids: &[u8]) -> BTreeSet<DeviceId> {
        ids.iter().map(|n| d(*n)).collect()
    }

    fn none() -> BTreeMap<DeviceId, u64> {
        BTreeMap::new()
    }

    #[test]
    fn admissions_chain_from_the_roots_in_any_order() {
        let ops = [add(2, 3, 3), add(1, 2, 2), add(3, 4, 4)];
        let view = evaluate(&roots(&[1]), &ops, &none());
        assert_eq!(view.members(), roots(&[1, 2, 3, 4]));
    }

    #[test]
    fn an_admission_by_a_stranger_counts_for_nothing() {
        let ops = [add(9, 5, 5), remove(9, 1, 6)];
        let view = evaluate(&roots(&[1]), &ops, &none());
        assert_eq!(view.members(), roots(&[1]));
        assert!(view.removed.is_empty());
    }

    #[test]
    fn a_removal_keeps_what_the_device_admitted_before() {
        let ops = [add(1, 2, 1), add(2, 3, 2), remove(1, 2, 3)];
        let view = evaluate(&roots(&[1]), &ops, &none());
        assert_eq!(view.members(), roots(&[1, 3]));
        assert!(!view.is_member(&d(2)));
        // The kept list alone is enough.
        let kept = BTreeMap::from([(d(2), 5)]);
        let view = evaluate(&roots(&[1]), &[add(1, 2, 1)], &kept);
        assert!(!view.is_member(&d(2)));
    }

    #[test]
    fn a_newer_admission_brings_a_removed_device_back() {
        // Admitted again by a member, after the removal: back.
        let ops = [add(1, 2, 1), remove(1, 2, 3), add(1, 2, 5)];
        let view = evaluate(&roots(&[1]), &ops, &none());
        assert!(view.is_member(&d(2)));
        // An admission older than the removal does not.
        let ops = [add(1, 2, 4), remove(1, 2, 5)];
        assert!(!evaluate(&roots(&[1]), &ops, &none()).is_member(&d(2)));
        // Nor one signed by the removed device itself, or by a stranger.
        let ops = [add(1, 2, 1), remove(1, 2, 3), add(2, 2, 9), add(7, 2, 9)];
        assert!(!evaluate(&roots(&[1]), &ops, &none()).is_member(&d(2)));
        // A kept removal is lifted the same way.
        let kept = BTreeMap::from([(d(2), 5)]);
        let view = evaluate(&roots(&[1]), &[add(1, 2, 6)], &kept);
        assert!(view.is_member(&d(2)));
    }

    #[test]
    fn leaving_is_removing_oneself_and_pairing_again_undoes_it() {
        let ops = [add(1, 2, 1), remove(2, 2, 2)];
        let view = evaluate(&roots(&[1]), &ops, &none());
        assert_eq!(view.members(), roots(&[1]));
        let ops = [add(1, 2, 1), remove(2, 2, 2), add(1, 2, 3)];
        assert!(evaluate(&roots(&[1]), &ops, &none()).is_member(&d(2)));
    }
}
