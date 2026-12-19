//! Free space of the volume that holds a directory, and the reserve
//! downloads leave on it. The system is asked by [`crate::sys::disk`].

pub(crate) use crate::sys::disk::{space, Space};

/// The reserve a download must leave free: `configured`, but at most a
/// tenth of the volume so small volumes (phones, SD cards) still work.
pub(crate) fn reserve(configured: u64, total: u64) -> u64 {
    if total == 0 {
        configured
    } else {
        configured.min(total / 10)
    }
}

/// Whether `needed` more bytes fit while leaving the reserve free.
pub(crate) fn fits(space: Space, needed: u64, configured_reserve: u64) -> bool {
    let reserve = reserve(configured_reserve, space.total);
    space.free >= needed.saturating_add(reserve)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1024 * 1024 * 1024;

    #[test]
    fn real_volume_reports_space() {
        let dir = tempfile::tempdir().unwrap();
        let s = space(dir.path()).expect("free space of the temp directory");
        assert!(s.total > 0 && s.free <= s.total, "{s:?}");
        // A path that does not exist yet is answered by its existing parent.
        let deeper = space(&dir.path().join("a").join("b")).unwrap();
        assert_eq!(deeper.total, s.total);
    }

    #[test]
    fn reserve_is_capped_on_small_volumes() {
        assert_eq!(reserve(GIB, 1000 * GIB), GIB);
        assert_eq!(reserve(GIB, 4 * GIB), 4 * GIB / 10);
        assert_eq!(reserve(GIB, 0), GIB);
    }

    #[test]
    fn fit_leaves_the_reserve() {
        let s = Space {
            free: 10 * GIB,
            total: 100 * GIB,
        };
        assert!(fits(s, 9 * GIB, GIB));
        assert!(!fits(s, 9 * GIB + 1, GIB));
        assert!(!fits(s, u64::MAX, GIB));
        assert!(fits(s, 0, GIB));
    }
}
