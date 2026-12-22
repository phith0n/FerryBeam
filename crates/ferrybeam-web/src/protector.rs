//! How the device's identity key is kept in a browser.
//!
//! The 32 bytes of the identity key are sealed with ChaCha20-Poly1305 under
//! a 32 byte key-encryption key (KEK) before the core writes them to
//! `identity.key`: `FBS1`, a 12 byte random nonce, the ciphertext with its
//! tag. This is the format and the behaviour of the Android and macOS apps
//! (`app/rust/src/keys.rs`).
//!
//! The KEK itself never rests in the clear: the browser keeps it encrypted
//! by a non-extractable AES-GCM key in IndexedDB (see `kek.rs`), and it is
//! handed to [`Sealed::new`] before the node starts. There is no fallback to
//! an unprotected key: without the KEK the node does not start, and an
//! identity key that does not open is never replaced.

use chacha20poly1305::{
    aead::{Aead, KeyInit},
    ChaCha20Poly1305, Key, Nonce,
};
use ferrybeam_core::KeyProtector;
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"FBS1";
const NONCE_LEN: usize = 12;
/// Length of the key-encryption key.
pub const KEK_LEN: usize = 32;

/// Seals and opens the identity key under the key-encryption key.
pub struct Sealed {
    cipher: ChaCha20Poly1305,
}

impl Sealed {
    /// `kek` must be [`KEK_LEN`] bytes.
    pub fn new(kek: &[u8]) -> Result<Self, String> {
        if kek.len() != KEK_LEN {
            return Err(format!(
                "key-encryption key must be {KEK_LEN} bytes, got {}",
                kek.len()
            ));
        }
        let kek = Zeroizing::new(<[u8; KEK_LEN]>::try_from(kek).map_err(|e| e.to_string())?);
        Ok(Self {
            cipher: ChaCha20Poly1305::new(Key::from_slice(kek.as_slice())),
        })
    }
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sealed")
    }
}

impl KeyProtector for Sealed {
    fn wrap(&self, plain: &[u8]) -> Result<Vec<u8>, String> {
        let nonce: [u8; NONCE_LEN] = rand::random();
        let sealed = self
            .cipher
            .encrypt(Nonce::from_slice(&nonce), plain)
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
            .map_err(|_| "identity key cannot be unsealed (wrong key-encryption key?)".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seals_in_the_format_of_the_apps_and_opens_again() {
        let p = Sealed::new(&[7u8; 32]).unwrap();
        let plain = [0x42u8; 32];
        let wrapped = p.wrap(&plain).unwrap();
        // Magic, nonce, 32 bytes of ciphertext, 16 bytes of tag.
        assert_eq!(&wrapped[..4], b"FBS1");
        assert_eq!(wrapped.len(), 4 + 12 + 32 + 16);
        assert!(!wrapped.windows(32).any(|w| w == plain));
        assert_eq!(p.unwrap(&wrapped).unwrap(), plain);
        // A fresh nonce every time.
        assert_ne!(p.wrap(&plain).unwrap(), wrapped);
    }

    /// `FBS1`, the nonce (12 x 0x24), then 32 x 0x11 sealed under the
    /// key-encryption key 00 01 .. 1f with ChaCha20-Poly1305 (no associated
    /// data), and the tag. Computed with another implementation; the apps
    /// have the same vector (`app/rust/src/keys.rs`).
    const SEALED: &str = "46425331242424242424242424242424\
                          3a7ba1ff23c3e11c72efa6e11cbe0477\
                          1784a531ca0fa7228542a3bcdaf1cd2f\
                          95a37c291e56aa0e36819987174989e5";

    #[test]
    fn opens_what_the_apps_protector_sealed() {
        let sealed: Vec<u8> = (0..SEALED.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&SEALED[i..i + 2], 16).unwrap())
            .collect();
        let kek: Vec<u8> = (0u8..32).collect();
        assert_eq!(
            Sealed::new(&kek).unwrap().unwrap(&sealed).unwrap(),
            [0x11u8; 32]
        );
    }

    #[test]
    fn a_wrong_key_a_changed_file_and_other_formats_do_not_open() {
        let p = Sealed::new(&[7u8; 32]).unwrap();
        let wrapped = p.wrap(&[0x42u8; 32]).unwrap();
        assert!(Sealed::new(&[8u8; 32]).unwrap().unwrap(&wrapped).is_err());
        let mut changed = wrapped.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(p.unwrap(&changed).is_err());
        // An unprotected key (the plain protector's format) is not taken.
        assert!(p.unwrap(&[0x42u8; 32]).is_err());
        assert!(p.unwrap(b"FBS1").is_err());
        assert!(Sealed::new(&[0u8; 16]).is_err());
    }
}
