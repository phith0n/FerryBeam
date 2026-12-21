//! Key protectors for the device identity key (docs/reference/core-api.md,
//! "KeyProtector")
//! and the standard folder lookups (Windows known folders, the Linux XDG
//! data directory).
//!
//! * Windows: DPAPI (`CryptProtectData`, current user scope).
//! * Android: the key is sealed with ChaCha20-Poly1305 under a 32-byte
//!   key-encryption key (KEK). Kotlin keeps the KEK wrapped by an AES key
//!   that lives in the Android Keystore (`KeyVault.kt`) and hands the
//!   unwrapped KEK over before the node starts. Doing the Keystore call in
//!   Kotlin avoids calling back into Java from Tokio threads.
//! * macOS (and later iOS): the same sealing; Swift keeps the KEK in the
//!   keychain (`macos/Runner/KeyVault.swift`). Without a
//!   KEK the node does not start (`keychain_unavailable`): unlike Android,
//!   there is no fallback to an unprotected key file.
//! * Linux: the core's `PlainKeyProtector`. The key file is protected by
//!   file permissions (file 0600, set by the core, in a data directory
//!   created 0700 by `FbNode::start`); there is no keyring or
//!   key-encryption key.
//! * Anything else (or Android without a KEK): the core's
//!   `PlainKeyProtector`.

use std::sync::Arc;

use ferrybeam_core::KeyProtector;

use crate::api::node::FbError;

/// The key protector for the node, plus what is needed to explain a failed
/// start (see [`Protector::map_start_error`]).
pub(crate) struct Protector {
    pub(crate) inner: Arc<dyn KeyProtector>,
    #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
    sealed: Option<Arc<sealed::Sealed>>,
}

impl Protector {
    #[cfg_attr(any(target_os = "macos", target_os = "ios"), allow(dead_code))]
    fn plain(inner: Arc<dyn KeyProtector>) -> Self {
        Protector {
            inner,
            sealed: None,
        }
    }

    // Windows seals with DPAPI instead (only the unit tests use this there).
    #[cfg_attr(windows, allow(dead_code))]
    fn sealed(sealed: sealed::Sealed) -> Self {
        let sealed = Arc::new(sealed);
        Protector {
            inner: sealed.clone(),
            sealed: Some(sealed),
        }
    }

    /// On macOS (and iOS), an identity key that does not open with the
    /// keychain's key-encryption key is reported as `identity_key_mismatch`
    /// instead of the core's `key_protector`: the start page offers to wipe
    /// the data directory for `key_protector`, and a wrong key from the
    /// keychain must never lead the user into replacing this device's
    /// identity. Other platforms keep the core's code.
    pub(crate) fn map_start_error(&self, error: FbError) -> FbError {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if self.sealed.as_ref().is_some_and(|s| s.unseal_failed()) {
            return FbError {
                code: "identity_key_mismatch".into(),
                message: "This device's identity key does not open with the key in the keychain."
                    .into(),
            };
        }
        error
    }
}

pub(crate) fn protector(key_encryption_key: Option<Vec<u8>>) -> Result<Protector, FbError> {
    #[cfg(windows)]
    {
        let _ = key_encryption_key;
        Ok(Protector::plain(Arc::new(dpapi::Dpapi)))
    }
    #[cfg(not(windows))]
    {
        match key_encryption_key {
            Some(kek) => Ok(Protector::sealed(sealed::Sealed::new(&kek)?)),
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            None => Err(FbError {
                code: "keychain_unavailable".into(),
                message: "The keychain did not provide the key that protects this device's \
                          identity, so FerryBeam cannot start."
                    .into(),
            }),
            #[cfg(not(any(target_os = "macos", target_os = "ios")))]
            None => {
                // Linux has no key-encryption key by design; elsewhere a
                // missing one is worth a warning. Through `tracing`, so the
                // line also reaches the persistent log (diag.rs).
                #[cfg(target_os = "linux")]
                tracing::info!("identity key is protected by file permissions (owner only)");
                #[cfg(not(target_os = "linux"))]
                log::warn!(target: "ferrybeam", "no key-encryption key; identity key is stored unencrypted");
                Ok(Protector::plain(Arc::new(
                    ferrybeam_core::PlainKeyProtector,
                )))
            }
        }
    }
}

#[cfg_attr(windows, allow(dead_code))]
mod sealed {
    use std::sync::atomic::{AtomicBool, Ordering};

    use chacha20poly1305::{
        aead::{Aead, AeadCore, KeyInit, OsRng},
        ChaCha20Poly1305, Key, Nonce,
    };
    use ferrybeam_core::KeyProtector;

    use crate::api::node::FbError;

    const MAGIC: &[u8; 4] = b"FBS1";
    const NONCE_LEN: usize = 12;

    pub(crate) struct Sealed {
        cipher: ChaCha20Poly1305,
        /// Set when a sealed identity key failed to open (wrong KEK or a
        /// tampered file), as opposed to a file in another format.
        unseal_failed: AtomicBool,
    }

    impl Sealed {
        pub(crate) fn new(kek: &[u8]) -> Result<Self, FbError> {
            if kek.len() != 32 {
                return Err(FbError {
                    code: "key_protector".into(),
                    message: format!("key-encryption key must be 32 bytes, got {}", kek.len()),
                });
            }
            Ok(Sealed {
                cipher: ChaCha20Poly1305::new(Key::from_slice(kek)),
                unseal_failed: AtomicBool::new(false),
            })
        }

        #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
        pub(crate) fn unseal_failed(&self) -> bool {
            self.unseal_failed.load(Ordering::SeqCst)
        }
    }

    impl KeyProtector for Sealed {
        fn wrap(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            let nonce = ChaCha20Poly1305::generate_nonce(&mut OsRng);
            let sealed = self
                .cipher
                .encrypt(&nonce, plain)
                .map_err(|_| "sealing the identity key failed".to_string())?;
            let mut out = Vec::with_capacity(MAGIC.len() + NONCE_LEN + sealed.len());
            out.extend_from_slice(MAGIC);
            out.extend_from_slice(&nonce);
            out.extend_from_slice(&sealed);
            Ok(out)
        }

        fn unwrap(&self, wrapped: &[u8]) -> Result<Vec<u8>, String> {
            if wrapped.len() < MAGIC.len() + NONCE_LEN || &wrapped[..MAGIC.len()] != MAGIC {
                return Err("identity key is not sealed with a key-encryption key".into());
            }
            let (nonce, sealed) = wrapped[MAGIC.len()..].split_at(NONCE_LEN);
            self.cipher
                .decrypt(Nonce::from_slice(nonce), sealed)
                .map_err(|_| {
                    self.unseal_failed.store(true, Ordering::SeqCst);
                    "identity key cannot be unsealed (wrong key-encryption key?)".into()
                })
        }
    }
}

#[cfg(windows)]
mod dpapi {
    use std::ptr;

    use ferrybeam_core::KeyProtector;
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };

    /// Separates FerryBeam's blobs from other DPAPI users of the account.
    const ENTROPY: &[u8] = b"ferrybeam identity key v1";

    pub(crate) struct Dpapi;

    fn run(input: &[u8], protect: bool) -> Result<Vec<u8>, String> {
        let data_in = CRYPT_INTEGER_BLOB {
            cbData: input.len() as u32,
            pbData: input.as_ptr() as *mut u8,
        };
        let entropy = CRYPT_INTEGER_BLOB {
            cbData: ENTROPY.len() as u32,
            pbData: ENTROPY.as_ptr() as *mut u8,
        };
        let mut out = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: ptr::null_mut(),
        };
        // SAFETY: all pointers are valid for the duration of the call; the
        // output buffer is allocated by DPAPI and released with LocalFree.
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &data_in,
                    ptr::null(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            } else {
                CryptUnprotectData(
                    &data_in,
                    ptr::null_mut(),
                    &entropy,
                    ptr::null(),
                    ptr::null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut out,
                )
            }
        };
        if ok == 0 {
            return Err(format!("DPAPI failed: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: DPAPI returned `cbData` bytes at `pbData`.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            ptr::write_bytes(out.pbData, 0, out.cbData as usize);
            LocalFree(out.pbData.cast());
            Ok(bytes)
        }
    }

    impl KeyProtector for Dpapi {
        fn wrap(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
            run(plain, true)
        }

        fn unwrap(&self, wrapped: &[u8]) -> Result<Vec<u8>, String> {
            run(wrapped, false)
        }
    }
}

#[cfg(windows)]
fn known_folder(id: &windows_sys::core::GUID) -> Option<std::path::PathBuf> {
    use windows_sys::Win32::{System::Com::CoTaskMemFree, UI::Shell::SHGetKnownFolderPath};
    let mut raw: windows_sys::core::PWSTR = std::ptr::null_mut();
    // SAFETY: on success `raw` is a NUL-terminated string we must free.
    unsafe {
        let hr = SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut raw);
        if hr < 0 || raw.is_null() {
            if !raw.is_null() {
                CoTaskMemFree(raw.cast());
            }
            return None;
        }
        let mut len = 0;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let path = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
        CoTaskMemFree(raw.cast());
        Some(path.into())
    }
}

#[cfg(windows)]
pub(crate) fn known_folder_local_app_data() -> Option<std::path::PathBuf> {
    known_folder(&windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData)
}

/// Linux: `$XDG_DATA_HOME`, or `~/.local/share` when it is unset or not
/// absolute (the XDG Base Directory specification says to ignore a relative
/// one).
#[cfg(target_os = "linux")]
pub(crate) fn xdg_data_home() -> Option<std::path::PathBuf> {
    data_home_from(std::env::var_os("XDG_DATA_HOME"), std::env::home_dir())
}

#[cfg(target_os = "linux")]
fn data_home_from(
    data_home: Option<std::ffi::OsString>,
    home: Option<std::path::PathBuf>,
) -> Option<std::path::PathBuf> {
    data_home
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            home.filter(|h| h.is_absolute())
                .map(|h| h.join(".local").join("share"))
        })
}

#[cfg(all(test, target_os = "linux"))]
mod linux_tests {
    use std::path::PathBuf;

    use super::data_home_from;

    #[test]
    fn data_home_follows_xdg_and_falls_back_to_home() {
        let home = Some(PathBuf::from("/home/ann"));
        assert_eq!(
            data_home_from(Some("/data/ann".into()), home.clone()),
            Some(PathBuf::from("/data/ann"))
        );
        for ignored in [None, Some("".into()), Some("relative/share".into())] {
            assert_eq!(
                data_home_from(ignored, home.clone()),
                Some(PathBuf::from("/home/ann/.local/share"))
            );
        }
        assert_eq!(data_home_from(None, Some(PathBuf::from("ann"))), None);
        assert_eq!(data_home_from(None, None), None);
    }

    #[test]
    fn default_dirs_use_the_application_id() {
        let dir = crate::api::node::default_dirs()
            .data_dir
            .expect("a home directory");
        assert!(dir.ends_with("/app.ferrybeam"), "{dir}");
    }

    #[test]
    fn no_key_encryption_key_uses_the_plain_key_file() {
        assert!(super::protector(None).is_ok());
    }
}

/// A fixed vector of the sealed format: an identity key sealed by an
/// installed version must keep opening. It runs on every platform; the web
/// version has the same vector (`crates/ferrybeam-web/src/protector.rs`).
#[cfg(test)]
mod sealed_tests {
    use ferrybeam_core::KeyProtector;

    /// `FBS1`, the nonce (12 x 0x24), then 32 x 0x11 sealed under the
    /// key-encryption key 00 01 .. 1f with ChaCha20-Poly1305 (no associated
    /// data), and the tag. Computed with another implementation.
    const SEALED: &str = "46425331242424242424242424242424\
                          3a7ba1ff23c3e11c72efa6e11cbe0477\
                          1784a531ca0fa7228542a3bcdaf1cd2f\
                          95a37c291e56aa0e36819987174989e5";

    #[test]
    fn a_sealed_key_opens_from_fixed_bytes() {
        let sealed: Vec<u8> = (0..SEALED.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&SEALED[i..i + 2], 16).unwrap())
            .collect();
        let kek: Vec<u8> = (0u8..32).collect();
        let p = super::sealed::Sealed::new(&kek).unwrap();
        assert_eq!(p.unwrap(&sealed).unwrap(), [0x11u8; 32]);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use ferrybeam_core::KeyProtector;

    #[test]
    fn dpapi_round_trip() {
        let plain = [7u8; 32];
        let p = super::dpapi::Dpapi;
        let wrapped = p.wrap(&plain).unwrap();
        assert_ne!(&wrapped[..], &plain[..]);
        assert_eq!(p.unwrap(&wrapped).unwrap(), plain);
    }

    #[test]
    fn sealed_round_trip_and_wrong_key() {
        let plain = [9u8; 32];
        let p = super::sealed::Sealed::new(&[1u8; 32]).unwrap();
        let wrapped = p.wrap(&plain).unwrap();
        assert_eq!(p.unwrap(&wrapped).unwrap(), plain);
        let other = super::sealed::Sealed::new(&[2u8; 32]).unwrap();
        assert!(other.unwrap(&wrapped).is_err());
        assert!(super::sealed::Sealed::new(&[0u8; 16]).is_err());
    }

    #[test]
    fn known_folders_resolve() {
        assert!(super::known_folder_local_app_data().is_some());
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "ios")))]
mod apple_tests {
    use ferrybeam_core::KeyProtector;

    #[test]
    fn sealed_round_trip_and_wrong_key() {
        let plain = [9u8; 32];
        let p = super::sealed::Sealed::new(&[1u8; 32]).unwrap();
        let wrapped = p.wrap(&plain).unwrap();
        assert_eq!(&wrapped[..4], b"FBS1");
        assert!(!wrapped.windows(32).any(|w| w == plain));
        assert_eq!(p.unwrap(&wrapped).unwrap(), plain);
        let other = super::sealed::Sealed::new(&[2u8; 32]).unwrap();
        assert!(other.unwrap(&wrapped).is_err());
        assert!(super::sealed::Sealed::new(&[0u8; 16]).is_err());
    }

    #[test]
    fn wrong_key_is_reported_as_mismatch_not_key_protector() {
        let plain = [5u8; 32];
        let right = super::protector(Some(vec![1u8; 32])).unwrap();
        let wrapped = right.inner.wrap(&plain).unwrap();
        let wrong = super::protector(Some(vec![2u8; 32])).unwrap();
        assert!(wrong.inner.unwrap(&wrapped).is_err());
        let core_error = super::FbError {
            code: "key_protector".into(),
            message: "from the core".into(),
        };
        assert_eq!(
            wrong.map_start_error(core_error).code,
            "identity_key_mismatch"
        );
        // A file in another format is not a key mismatch.
        let other = super::protector(Some(vec![2u8; 32])).unwrap();
        assert!(other.inner.unwrap(b"FBX1something-else").is_err());
        let core_error = super::FbError {
            code: "key_protector".into(),
            message: "from the core".into(),
        };
        assert_eq!(other.map_start_error(core_error).code, "key_protector");
    }

    #[test]
    fn no_key_encryption_key_refuses_to_start() {
        let err = super::protector(None)
            .err()
            .expect("must not fall back to a plain key file");
        assert_eq!(err.code, "keychain_unavailable");
        assert!(super::protector(Some(vec![3u8; 32])).is_ok());
    }
}
