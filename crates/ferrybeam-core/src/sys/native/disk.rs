//! Free space of the volume that holds a directory.
//!
//! Windows: `GetDiskFreeSpaceExW`; Unix (Linux, Android): `statvfs`. Both
//! report the space available to the calling user (quotas and the blocks
//! reserved for root are taken into account).

use std::path::Path;

/// Space of a volume, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Space {
    /// Bytes this process may still write.
    pub free: u64,
    /// Capacity of the volume.
    pub total: u64,
}

/// Space of the volume holding `path`. `path` need not exist yet: the
/// nearest existing ancestor is asked. `None` when the system cannot tell.
pub(crate) fn space(path: &Path) -> Option<Space> {
    let mut dir = path;
    loop {
        if dir.is_dir() {
            break;
        }
        dir = dir.parent()?;
    }
    query(dir)
}

#[cfg(windows)]
fn query(dir: &Path) -> Option<Space> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            directory: *const u16,
            free_to_caller: *mut u64,
            total: *mut u64,
            total_free: *mut u64,
        ) -> i32;
    }

    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total, mut total_free) = (0u64, 0u64, 0u64);
    // SAFETY: `wide` is a NUL terminated UTF-16 string that outlives the
    // call; the three out pointers point to live, writable u64 values.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, &mut total_free) };
    (ok != 0).then_some(Space { free, total })
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)]
fn query(dir: &Path) -> Option<Space> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(dir.as_os_str().as_bytes()).ok()?;
    // SAFETY: an all-zero `statvfs` is a valid value of the plain C struct.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL terminated path and `st` is writable.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let unit = if st.f_frsize as u64 > 0 {
        st.f_frsize as u64
    } else {
        st.f_bsize as u64
    };
    Some(Space {
        free: (st.f_bavail as u64).saturating_mul(unit),
        total: (st.f_blocks as u64).saturating_mul(unit),
    })
}

#[cfg(not(any(unix, windows)))]
fn query(_dir: &Path) -> Option<Space> {
    None
}
