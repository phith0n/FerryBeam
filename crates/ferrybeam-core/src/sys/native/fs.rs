//! Files and directories: `std::fs`, and `tokio::fs` for file bytes read
//! or written by async tasks.
//!
//! Three kinds of calls:
//!
//! * **Names, metadata and directories** ([`metadata`], [`read_dir`],
//!   [`rename`], [`create_new`], ...) and **whole small files** ([`read`],
//!   [`write`], [`write_synced`]) are synchronous and expected to be quick.
//! * **File bytes in an async task** go through [`File`] and
//!   [`OpenOptions`]: opening, reading, writing and syncing are all awaited
//!   and never block the task's thread.
//! * **File bytes in a blocking section**
//!   ([`crate::sys::task::Spawner::spawn_blocking_io`]) go through
//!   [`BlockingFile`]: opening is awaited ([`open_blocking`],
//!   [`create_new_blocking`]), reading and writing are plain `std::io`.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

/// What [`metadata`] reports about a file or directory.
pub(crate) type Metadata = std::fs::Metadata;
/// An entry of [`read_dir`].
pub(crate) type DirEntry = std::fs::DirEntry;
/// A file whose bytes an async task reads or writes.
pub(crate) type File = tokio::fs::File;
/// How a [`File`] is opened.
pub(crate) type OpenOptions = tokio::fs::OpenOptions;
/// A file whose bytes a blocking section reads or writes (`std::io::Read`,
/// `Write`, `Seek`).
pub(crate) type BlockingFile = std::fs::File;

/// A value that differs whenever the content of a file may differ from
/// what it was when the value was last taken: the modification time in
/// nanoseconds since 1970 (negative before; 0 when the system has none).
pub(crate) fn change_stamp(meta: &Metadata) -> i64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => i64::try_from(d.as_nanos()).unwrap_or(i64::MAX),
            Err(e) => -i64::try_from(e.duration().as_nanos()).unwrap_or(i64::MAX),
        },
        Err(_) => 0,
    }
}

/// Waits until every change made through this module has reached the file
/// system. They reach it at once here.
pub(crate) async fn settle() {}

// ------------------------------------------- names, metadata, directories

/// Metadata of `path`, following symbolic links.
pub(crate) fn metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    std::fs::metadata(path)
}

/// Metadata of `path` itself (a symbolic link is not followed).
pub(crate) fn symlink_metadata(path: impl AsRef<Path>) -> io::Result<Metadata> {
    std::fs::symlink_metadata(path)
}

/// [`metadata`] for an async task that must not wait for a slow volume.
pub(crate) async fn metadata_async(path: impl AsRef<Path>) -> io::Result<Metadata> {
    tokio::fs::metadata(path).await
}

/// Whether `path` is a regular file (following symbolic links).
pub(crate) fn is_file(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_file()
}

/// Whether `path` is a directory (following symbolic links).
pub(crate) fn is_dir(path: impl AsRef<Path>) -> bool {
    path.as_ref().is_dir()
}

/// The entries of a directory.
pub(crate) fn read_dir(path: impl AsRef<Path>) -> io::Result<std::fs::ReadDir> {
    std::fs::read_dir(path)
}

/// Creates one directory; its parent must exist.
pub(crate) fn create_dir(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::create_dir(path)
}

/// Creates a directory and its missing parents.
pub(crate) fn create_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

/// Creates `dir` (and missing parents) readable by the owner only (`0700`)
/// on Unix. Existing directories are left as they are. On Windows the
/// directory inherits the ACL of its parent; the default locations (under
/// the user profile) are accessible to the user only.
pub(crate) fn create_private_dir(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

/// Removes a file.
pub(crate) fn remove_file(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::remove_file(path)
}

/// Removes an empty directory.
pub(crate) fn remove_dir(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::remove_dir(path)
}

/// Removes a directory and everything in it.
pub(crate) fn remove_dir_all(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::remove_dir_all(path)
}

/// Renames a file or directory (fails across volumes).
pub(crate) fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> io::Result<()> {
    std::fs::rename(from, to)
}

/// The real, absolute form of an existing path (symbolic links resolved).
pub(crate) fn canonicalize(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    std::fs::canonicalize(path)
}

/// The absolute form of a path, which need not exist.
pub(crate) fn absolute(path: impl AsRef<Path>) -> io::Result<PathBuf> {
    std::path::absolute(path)
}

/// Claims a name: creates a new, empty file, failing with `AlreadyExists`
/// when anything has that name.
pub(crate) fn create_new(path: impl AsRef<Path>) -> io::Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map(drop)
}

/// [`create_new`] for a file that only the owner can access (`0600` on
/// Unix; on Windows the ACL is restricted separately, see
/// [`restrict_permissions`]).
pub(crate) fn create_private(path: &Path) -> io::Result<()> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts.open(path).map(drop)
}

/// Makes an existing file accessible to the current user only.
#[cfg(unix)]
pub(crate) fn restrict_permissions(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
}

/// Makes an existing file accessible to the current user only.
#[cfg(windows)]
pub(crate) fn restrict_permissions(path: &Path) -> io::Result<()> {
    // Drop inherited entries and grant full control to the current user only.
    let user = std::env::var("USERNAME").map_err(|_| io::Error::other("USERNAME is not set"))?;
    let principal = match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{user}"),
        _ => user,
    };
    use std::os::windows::process::CommandExt;
    // icacls is a console program: without this a GUI app flashes a console window.
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let status = std::process::Command::new("icacls")
        .creation_flags(CREATE_NO_WINDOW)
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{principal}:F"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("icacls {status}")))
    }
}

/// Makes an existing file accessible to the current user only.
#[cfg(not(any(unix, windows)))]
pub(crate) fn restrict_permissions(_path: &Path) -> io::Result<()> {
    Err(io::Error::other(
        "file permissions are not supported on this platform",
    ))
}

// ------------------------------------------------------ whole small files

/// The whole content of a small file (a key, a marker).
pub(crate) fn read(path: impl AsRef<Path>) -> io::Result<Vec<u8>> {
    std::fs::read(path)
}

/// Replaces the content of a small file, creating it if needed.
pub(crate) fn write(path: impl AsRef<Path>, contents: impl AsRef<[u8]>) -> io::Result<()> {
    std::fs::write(path, contents)
}

/// Writes `parts`, one after the other, at the start of an existing file
/// and makes them durable. Permissions of the file are kept.
pub(crate) fn write_synced(path: &Path, parts: &[&[u8]]) -> io::Result<()> {
    let mut file = std::fs::OpenOptions::new().write(true).open(path)?;
    for part in parts {
        file.write_all(part)?;
    }
    file.sync_all()
}

// ------------------------------------------ file bytes, blocking sections

/// Opens a file for reading in a blocking section.
pub(crate) async fn open_blocking(path: impl AsRef<Path>) -> io::Result<BlockingFile> {
    std::fs::File::open(path)
}

/// Creates a new file for writing in a blocking section, failing with
/// `AlreadyExists` when anything has that name.
pub(crate) async fn create_new_blocking(path: impl AsRef<Path>) -> io::Result<BlockingFile> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

/// Copies everything left in `from` to `to` in a blocking section; returns
/// the number of bytes copied.
pub(crate) async fn copy_blocking(
    from: &mut BlockingFile,
    to: &mut BlockingFile,
) -> io::Result<u64> {
    io::copy(from, to)
}

// ------------------------------------------------------------------ locks

/// An exclusive lock on a file, held until dropped: no other process (or
/// second holder in this one) can take it meanwhile.
#[derive(Debug)]
pub(crate) struct LockFile {
    _file: std::fs::File,
}

/// Why [`LockFile::try_acquire`] failed.
#[derive(Debug)]
pub(crate) enum LockError {
    /// Somebody else holds the lock.
    Held,
    /// The lock file could not be opened or created.
    Open(io::Error),
    /// The system could not lock the file.
    Lock(io::Error),
}

impl LockFile {
    /// Takes the lock on `path` (created if missing) without waiting.
    pub(crate) fn try_acquire(path: &Path) -> Result<Self, LockError> {
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .map_err(LockError::Open)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(LockError::Held),
            Err(std::fs::TryLockError::Error(e)) => Err(LockError::Lock(e)),
        }
    }
}
