//! Marks received files the way browsers and AirDrop do, so the system
//! checks them before they are opened (macOS: Gatekeeper; the quarantine
//! extended attribute). Other systems: nothing to do here.
//!
//! Only received files and the folders created for them are marked, and only
//! inside the download directory (never the download directory itself): the
//! partial file is marked right before it is renamed to its final name, so
//! the attribute (which belongs to the file, not the name) is there from the
//! moment the final name exists; a folder is marked right after it is
//! created (`xfer::create_received_dirs`). Failing to mark is logged and does
//! not fail the download: the file still lands, as in browsers.

use std::path::Path;

/// Name of the extended attribute.
#[cfg(target_os = "macos")]
const ATTR: &std::ffi::CStr = c"com.apple.quarantine";

/// `<flags>;<hex Unix seconds>;<agent>;<event UUID, may be empty>`.
///
/// Flags `0081`. Checked on macOS 15 by reading the attribute back through
/// Foundation (`NSURLQuarantinePropertiesKey`) and by letting Foundation
/// write one itself:
/// - 0x0001 marks a download. Foundation's own quarantine (any type)
///   writes 0x0281: 0x0001 | 0x0080, plus 0x0200, which goes with the event
///   record it keeps in the user's quarantine database (we keep none).
/// - 0x0002 makes the system report the file as quarantined by a
///   *sandboxed* app (`LSQuarantineTypeSandboxed`). This app is not
///   sandboxed, so the `0083` some browsers write is not used.
/// - 0x0040 means "the user already approved opening it": with it the
///   system reports no quarantine at all. It is not set, so the first open
///   goes through the system's check; the system sets it afterwards.
#[cfg(target_os = "macos")]
pub(crate) fn value(now_secs: u64) -> String {
    format!("0081;{now_secs:08x};FerryBeam;")
}

/// Marks `path` (a received file, or a folder created for one) as coming
/// from another device.
#[cfg(target_os = "macos")]
pub(crate) fn mark(path: &Path) {
    use std::os::unix::ffi::OsStrExt;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let value = value(now);
    let Ok(c_path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        tracing::warn!("cannot mark a received item: path contains NUL");
        return;
    };
    // SAFETY: both strings are NUL-terminated and live across the call; the
    // value pointer and length describe `value`'s bytes. Position 0 and no
    // options: set (or replace) the whole attribute, following symlinks is
    // irrelevant because the file was just created by this process.
    let rc = unsafe {
        libc::setxattr(
            c_path.as_ptr(),
            ATTR.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            0,
        )
    };
    if rc != 0 {
        tracing::warn!(
            "cannot mark a received item for the system's check: {}",
            std::io::Error::last_os_error()
        );
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn mark(_path: &Path) {}

/// The attribute's value, if any (tests).
#[cfg(all(test, target_os = "macos"))]
pub(crate) fn read_mark(path: &Path) -> Option<String> {
    tests::read(path)
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    pub(super) fn read(path: &Path) -> Option<String> {
        use std::os::unix::ffi::OsStrExt;
        let c_path = std::ffi::CString::new(path.as_os_str().as_bytes()).unwrap();
        let mut buf = vec![0u8; 256];
        // SAFETY: valid NUL-terminated strings and a buffer of the given size.
        let n = unsafe {
            libc::getxattr(
                c_path.as_ptr(),
                ATTR.as_ptr(),
                buf.as_mut_ptr().cast(),
                buf.len(),
                0,
                0,
            )
        };
        (n >= 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
    }

    #[test]
    fn value_format() {
        assert_eq!(value(0x6553_f100), "0081;6553f100;FerryBeam;");
        assert_eq!(value(1), "0081;00000001;FerryBeam;");
    }

    #[test]
    fn marks_a_file_and_survives_rename() {
        let dir = tempfile::tempdir().unwrap();
        let part = dir.path().join("setup.pkg.fbpart");
        std::fs::write(&part, b"x").unwrap();
        assert_eq!(read(&part), None);
        mark(&part);
        let final_path = dir.path().join("setup.pkg");
        std::fs::rename(&part, &final_path).unwrap();
        let v = read(&final_path).expect("attribute present");
        assert!(v.starts_with("0081;") && v.ends_with(";FerryBeam;"), "{v}");
    }

    #[test]
    fn failure_is_not_fatal() {
        mark(Path::new("/nonexistent/ferrybeam/file"));
    }
}
