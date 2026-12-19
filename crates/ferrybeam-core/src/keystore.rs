//! Device identity and how its secret key is kept on disk.
//!
//! The 32 byte Ed25519 secret is handed to a [`KeyProtector`] before it is
//! written to `<data_dir>/identity.key`. Platform integrations provide the
//! protector (DPAPI on Windows, a Keystore wrapped AES key on Android); the
//! command line client uses [`PlainKeyProtector`], which relies on the file
//! being readable by the current user only.

use std::{
    fmt, fs,
    io::Write,
    path::{Path, PathBuf},
};

use iroh::SecretKey;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

const MAGIC: &[u8; 4] = b"FBK1";
const KEY_FILE: &str = "identity.key";
/// Upper bound for a wrapped key blob; anything larger is not ours.
const MAX_WRAPPED_BYTES: u64 = 64 * 1024;

/// Wraps and unwraps the device secret key for storage.
///
/// `wrap` receives the 32 secret bytes and returns an opaque blob;
/// `unwrap` must return exactly the bytes given to `wrap`. Implementations
/// must be callable from any thread and must not log their input or output.
pub trait KeyProtector: Send + Sync + 'static {
    /// Protects `plain` for storage.
    fn wrap(&self, plain: &[u8]) -> std::result::Result<Vec<u8>, String>;
    /// Recovers the bytes passed to `wrap`.
    fn unwrap(&self, wrapped: &[u8]) -> std::result::Result<Vec<u8>, String>;
}

/// Stores the key as is and relies on file permissions (owner only).
///
/// Used by the command line client. The key file is created with mode `0600`
/// on Unix; on Windows inherited ACL entries are removed and only the current
/// user is granted access (via `icacls`). The file is restricted while it is
/// still empty; if that fails, no key is written and the start fails with
/// [`Error::KeyProtector`].
#[derive(Debug, Clone, Copy, Default)]
pub struct PlainKeyProtector;

impl KeyProtector for PlainKeyProtector {
    fn wrap(&self, plain: &[u8]) -> std::result::Result<Vec<u8>, String> {
        Ok(plain.to_vec())
    }
    fn unwrap(&self, wrapped: &[u8]) -> std::result::Result<Vec<u8>, String> {
        Ok(wrapped.to_vec())
    }
}

/// Path of the key file inside a data directory.
pub fn key_file_path(data_dir: &Path) -> PathBuf {
    data_dir.join(KEY_FILE)
}

/// True when the data directory already holds a device identity.
pub fn identity_exists(data_dir: &Path) -> bool {
    key_file_path(data_dir).is_file()
}

/// Deletes the device identity of a data directory (the next start makes a
/// new one).
pub fn remove_identity(data_dir: &Path) -> Result<()> {
    match fs::remove_file(key_file_path(data_dir)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Loads the device key, creating a new one on first start.
///
/// Returns the key and whether it was newly created.
pub fn load_or_create(data_dir: &Path, protector: &dyn KeyProtector) -> Result<(SecretKey, bool)> {
    let path = key_file_path(data_dir);
    if path.is_file() {
        return Ok((load(&path, protector)?, false));
    }
    let secret = SecretKey::generate();
    store(&path, &secret, protector)?;
    Ok((secret, true))
}

fn load(path: &Path, protector: &dyn KeyProtector) -> Result<SecretKey> {
    let meta = fs::metadata(path)?;
    if meta.len() > MAX_WRAPPED_BYTES {
        return Err(Error::KeyProtector("key file is too large".into()));
    }
    let data = fs::read(path)?;
    let wrapped = data
        .strip_prefix(MAGIC.as_slice())
        .ok_or_else(|| Error::KeyProtector("key file has an unknown format".into()))?;
    let plain = Zeroizing::new(protector.unwrap(wrapped).map_err(Error::KeyProtector)?);
    let bytes: Zeroizing<[u8; 32]> = Zeroizing::new(
        plain
            .as_slice()
            .try_into()
            .map_err(|_| Error::KeyProtector("unwrapped key has the wrong length".into()))?,
    );
    Ok(SecretKey::from_bytes(&bytes))
}

fn store(path: &Path, secret: &SecretKey, protector: &dyn KeyProtector) -> Result<()> {
    let plain = Zeroizing::new(secret.to_bytes());
    let wrapped = protector
        .wrap(plain.as_slice())
        .map_err(Error::KeyProtector)?;
    // Verify the protector round-trips before trusting it with the only copy.
    let check = Zeroizing::new(protector.unwrap(&wrapped).map_err(Error::KeyProtector)?);
    if check.as_slice() != plain.as_slice() {
        return Err(Error::KeyProtector(
            "key protector did not return the wrapped key".into(),
        ));
    }
    // A protector that stores the key as is (or embeds it) relies on the
    // file permissions alone: then they must be in place before the key is
    // written, or nothing is written.
    let plaintext = wrapped.windows(plain.len()).any(|w| w == plain.as_slice());
    let tmp = path.with_extension("key.tmp");
    let _ = fs::remove_file(&tmp);
    drop(create_private(&tmp)?);
    if let Err(e) = restrict_permissions(&tmp) {
        if plaintext {
            let _ = fs::remove_file(&tmp);
            return Err(Error::KeyProtector(format!(
                "cannot make the key file private, not writing the key: {e}"
            )));
        }
        tracing::warn!("could not restrict key file permissions: {e}");
    }
    let written = (|| -> std::io::Result<()> {
        // The file exists already, so its (restricted) permissions are kept.
        let mut f = fs::OpenOptions::new().write(true).open(&tmp)?;
        f.write_all(MAGIC)?;
        f.write_all(&wrapped)?;
        f.sync_all()
    })();
    if let Err(e) = written {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Creates a new, empty file that only the owner can access (`0600` on
/// Unix; on Windows the ACL is restricted separately).
fn create_private(path: &Path) -> Result<fs::File> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    Ok(opts.open(path)?)
}

/// Creates `dir` (and missing parents) readable by the owner only (`0700`)
/// on Unix. Existing directories are left as they are. On Windows the
/// directory inherits the ACL of its parent; the default locations (under
/// the user profile) are accessible to the user only.
pub(crate) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir)
    }
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o600))
}

#[cfg(windows)]
fn restrict_permissions(path: &Path) -> std::io::Result<()> {
    // Drop inherited entries and grant full control to the current user only.
    let user =
        std::env::var("USERNAME").map_err(|_| std::io::Error::other("USERNAME is not set"))?;
    let principal = match std::env::var("USERDOMAIN") {
        Ok(domain) if !domain.is_empty() => format!("{domain}\\{user}"),
        _ => user,
    };
    let status = std::process::Command::new("icacls")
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
        Err(std::io::Error::other(format!("icacls {status}")))
    }
}

#[cfg(not(any(unix, windows)))]
fn restrict_permissions(_path: &Path) -> std::io::Result<()> {
    Err(std::io::Error::other(
        "file permissions are not supported on this platform",
    ))
}

/// Exclusive lock on a data directory. Held for the lifetime of a node so two
/// processes never run the same identity and database at once.
pub struct DataDirLock {
    _file: fs::File,
}

impl fmt::Debug for DataDirLock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DataDirLock")
    }
}

impl DataDirLock {
    /// Takes the lock or fails with [`Error::DataDirLocked`].
    pub fn acquire(data_dir: &Path) -> Result<Self> {
        let path = data_dir.join("lock");
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)?;
        match file.try_lock() {
            Ok(()) => Ok(Self { _file: file }),
            Err(fs::TryLockError::WouldBlock) => Err(Error::DataDirLocked),
            Err(fs::TryLockError::Error(e)) => Err(Error::Io(format!("cannot lock data dir: {e}"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_is_created_once_and_reloaded() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!identity_exists(dir.path()));
        let (a, created) = load_or_create(dir.path(), &PlainKeyProtector).unwrap();
        assert!(created);
        assert!(identity_exists(dir.path()));
        let (b, created) = load_or_create(dir.path(), &PlainKeyProtector).unwrap();
        assert!(!created);
        assert_eq!(a.public(), b.public());
    }

    struct XorProtector;
    impl KeyProtector for XorProtector {
        fn wrap(&self, plain: &[u8]) -> std::result::Result<Vec<u8>, String> {
            Ok(plain.iter().map(|b| b ^ 0x5a).chain([1, 2, 3]).collect())
        }
        fn unwrap(&self, wrapped: &[u8]) -> std::result::Result<Vec<u8>, String> {
            let body = wrapped.strip_suffix(&[1, 2, 3]).ok_or("bad blob")?;
            Ok(body.iter().map(|b| b ^ 0x5a).collect())
        }
    }

    #[test]
    fn protector_is_applied_to_the_stored_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let (key, _) = load_or_create(dir.path(), &XorProtector).unwrap();
        let on_disk = fs::read(key_file_path(dir.path())).unwrap();
        let secret = key.to_bytes();
        assert!(!on_disk.windows(32).any(|w| w == secret));
        let (again, _) = load_or_create(dir.path(), &XorProtector).unwrap();
        assert_eq!(again.public(), key.public());
        // The wrong protector cannot read it.
        assert!(matches!(
            load_or_create(dir.path(), &PlainKeyProtector),
            Err(Error::KeyProtector(_))
        ));
    }

    struct BrokenProtector;
    impl KeyProtector for BrokenProtector {
        fn wrap(&self, _plain: &[u8]) -> std::result::Result<Vec<u8>, String> {
            Err("keystore unavailable".into())
        }
        fn unwrap(&self, _wrapped: &[u8]) -> std::result::Result<Vec<u8>, String> {
            Err("keystore unavailable".into())
        }
    }

    #[test]
    fn protector_failure_is_reported_and_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(
            load_or_create(dir.path(), &BrokenProtector),
            Err(Error::KeyProtector(_))
        ));
        assert!(!identity_exists(dir.path()));
    }

    #[test]
    fn garbage_key_file_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(key_file_path(dir.path()), b"not a key").unwrap();
        assert!(load_or_create(dir.path(), &PlainKeyProtector).is_err());
    }

    /// Review finding E: the key file is private before the key is in it.
    #[cfg(windows)]
    #[test]
    fn key_file_is_owner_only_on_windows() {
        let dir = tempfile::tempdir().unwrap();
        load_or_create(dir.path(), &PlainKeyProtector).unwrap();
        let out = std::process::Command::new("icacls")
            .arg(key_file_path(dir.path()))
            .output()
            .unwrap();
        let acl = String::from_utf8_lossy(&out.stdout).to_string();
        let user = std::env::var("USERNAME").unwrap();
        assert!(acl.contains(&user), "{acl}");
        // No inherited entries and nobody else (one entry for the user).
        assert!(!acl.contains("(I)"), "{acl}");
        assert!(
            !acl.contains("Everyone") && !acl.contains("Users:"),
            "{acl}"
        );
        assert!(!dir.path().join("identity.key.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn data_dir_is_created_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("a").join("b");
        create_private_dir(&data).unwrap();
        let mode = fs::metadata(&data).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }

    #[test]
    fn leftover_temporary_key_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        // A stale temporary file (from a crash), possibly with loose rights.
        fs::write(key_file_path(dir.path()).with_extension("key.tmp"), b"junk").unwrap();
        let (a, created) = load_or_create(dir.path(), &PlainKeyProtector).unwrap();
        assert!(created);
        let (b, _) = load_or_create(dir.path(), &PlainKeyProtector).unwrap();
        assert_eq!(a.public(), b.public());
        assert!(!key_file_path(dir.path()).with_extension("key.tmp").exists());
    }

    #[cfg(unix)]
    #[test]
    fn key_file_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        load_or_create(dir.path(), &PlainKeyProtector).unwrap();
        let mode = fs::metadata(key_file_path(dir.path()))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn data_dir_lock_is_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let first = DataDirLock::acquire(dir.path()).unwrap();
        assert!(matches!(
            DataDirLock::acquire(dir.path()),
            Err(Error::DataDirLocked)
        ));
        drop(first);
        DataDirLock::acquire(dir.path()).unwrap();
    }
}
