//! Sealed envelopes for the offline mailbox (design section 4.3).
//!
//! An envelope carries one signed operation, encrypted so that only the
//! recipient device can read it. The server that stores it learns nothing
//! about the content and cannot forge one, because the operation inside is
//! signed by its author.
//!
//! Format (version 1):
//!
//! ```text
//! 0x01 || ephemeral X25519 public key (32) || ChaCha20-Poly1305(ciphertext || tag)
//! ```
//!
//! * The recipient's X25519 public key is derived from its Ed25519 device key
//!   (Edwards to Montgomery map); the recipient derives the matching X25519
//!   secret from its Ed25519 secret.
//! * `shared = X25519(ephemeral secret, recipient public)`.
//! * `key = BLAKE3-derive-key("ferrybeam envelope v1 key", shared || ephemeral public || recipient Ed25519 public)`.
//! * The nonce is all zero: every envelope uses a fresh ephemeral key, so a
//!   key is never used twice.
//! * Associated data: `"ferrybeam envelope v1" || recipient Ed25519 public`.
//!
//! Known limitation (accepted by the design): the recipient key is static, so
//! there is no forward secrecy.

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use curve25519_dalek::montgomery::MontgomeryPoint;
use iroh::SecretKey;
use prost::Message;
use zeroize::Zeroizing;

use crate::{
    error::{Error, Result},
    op::Op,
    proto,
    types::DeviceId,
};

/// Largest envelope the mailbox accepts (design: 16 KB).
pub const MAX_ENVELOPE_BYTES: usize = 16 * 1024;
const VERSION: u8 = 1;
const HEADER_LEN: usize = 1 + 32;
const TAG_LEN: usize = 16;
const KEY_CONTEXT: &str = "ferrybeam envelope v1 key";
const AAD_PREFIX: &[u8] = b"ferrybeam envelope v1";

fn aad(recipient: &DeviceId) -> Vec<u8> {
    let mut v = Vec::with_capacity(AAD_PREFIX.len() + 32);
    v.extend_from_slice(AAD_PREFIX);
    v.extend_from_slice(recipient.as_bytes());
    v
}

fn derive_key(shared: &[u8; 32], eph_pub: &[u8; 32], recipient: &DeviceId) -> Zeroizing<[u8; 32]> {
    let mut material = Zeroizing::new([0u8; 96]);
    material[..32].copy_from_slice(shared);
    material[32..64].copy_from_slice(eph_pub);
    material[64..].copy_from_slice(recipient.as_bytes());
    Zeroizing::new(blake3::derive_key(KEY_CONTEXT, material.as_slice()))
}

fn recipient_x25519(recipient: &DeviceId) -> Result<MontgomeryPoint> {
    let key = recipient
        .to_public()
        .map_err(|_| Error::Crypto("recipient is not a valid device key".into()))?;
    Ok(key.as_verifying_key().to_montgomery())
}

/// Returns true when sealing `op` would stay within the mailbox limit.
pub fn fits_in_envelope(op: &Op) -> bool {
    HEADER_LEN + op.to_signed().encoded_len() + TAG_LEN <= MAX_ENVELOPE_BYTES
}

/// Encrypts a signed operation for `recipient`.
///
/// Fails with [`Error::TooLarge`] when the envelope would exceed
/// [`MAX_ENVELOPE_BYTES`]; such operations wait for a direct sync instead.
pub fn seal(op: &Op, recipient: &DeviceId) -> Result<Vec<u8>> {
    let plain = op.to_signed().encode_to_vec();
    if HEADER_LEN + plain.len() + TAG_LEN > MAX_ENVELOPE_BYTES {
        return Err(Error::TooLarge(
            "operation does not fit into a mailbox envelope".into(),
        ));
    }
    let recipient_point = recipient_x25519(recipient)?;
    let eph_secret = Zeroizing::new(rand::random::<[u8; 32]>());
    let eph_pub = MontgomeryPoint::mul_base_clamped(*eph_secret).to_bytes();
    let shared = Zeroizing::new(recipient_point.mul_clamped(*eph_secret).to_bytes());
    if shared.iter().all(|b| *b == 0) {
        return Err(Error::Crypto("recipient key is a low order point".into()));
    }
    let key = derive_key(&shared, &eph_pub, recipient);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key.as_slice()));
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&[0u8; 12]),
            Payload {
                msg: &plain,
                aad: &aad(recipient),
            },
        )
        .map_err(|_| Error::Crypto("envelope encryption failed".into()))?;
    let mut out = Vec::with_capacity(HEADER_LEN + ct.len());
    out.push(VERSION);
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts an envelope addressed to the holder of `secret` and verifies the
/// signature of the operation inside.
pub fn open(envelope: &[u8], secret: &SecretKey) -> Result<Op> {
    if envelope.len() > MAX_ENVELOPE_BYTES {
        return Err(Error::TooLarge("envelope exceeds the mailbox limit".into()));
    }
    if envelope.len() < HEADER_LEN + TAG_LEN {
        return Err(Error::Crypto("envelope is too short".into()));
    }
    if envelope[0] != VERSION {
        return Err(Error::Crypto("unknown envelope version".into()));
    }
    let mut eph_pub = [0u8; 32];
    eph_pub.copy_from_slice(&envelope[1..HEADER_LEN]);
    let me = DeviceId::from(secret.public());
    let scalar = Zeroizing::new(secret.as_signing_key().to_scalar_bytes());
    let shared = Zeroizing::new(MontgomeryPoint(eph_pub).mul_clamped(*scalar).to_bytes());
    if shared.iter().all(|b| *b == 0) {
        return Err(Error::Crypto("envelope uses a low order point".into()));
    }
    let key = derive_key(&shared, &eph_pub, &me);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key.as_slice()));
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&[0u8; 12]),
            Payload {
                msg: &envelope[HEADER_LEN..],
                aad: &aad(&me),
            },
        )
        .map_err(|_| Error::Crypto("envelope cannot be decrypted".into()))?;
    let signed = proto::SignedOp::decode(plain.as_slice())?;
    Op::verify(&signed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::op::OpBody;

    fn text_op(author: &SecretKey, len: usize) -> Op {
        Op::create(
            author,
            3,
            99 << 16,
            OpBody::Text {
                text: "t".repeat(len),
            },
        )
        .unwrap()
    }

    #[test]
    fn seal_open_roundtrip() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let op = text_op(&author, 100);
        let env = seal(&op, &DeviceId::from(recipient.public())).unwrap();
        assert_eq!(env[0], VERSION);
        let back = open(&env, &recipient).unwrap();
        assert_eq!(back, op);
    }

    #[test]
    fn content_is_not_visible_and_envelopes_differ() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let op = Op::create(
            &author,
            1,
            1,
            OpBody::Text {
                text: "a very secret sentence".into(),
            },
        )
        .unwrap();
        let a = seal(&op, &rid).unwrap();
        let b = seal(&op, &rid).unwrap();
        assert_ne!(a, b, "ephemeral keys must make envelopes unique");
        assert!(!a.windows(6).any(|w| w == b"secret"));
        // The author id is inside the ciphertext, not in the clear.
        assert!(!a
            .windows(32)
            .any(|w| w == author.public().as_bytes().as_slice()));
    }

    #[test]
    fn wrong_recipient_cannot_open() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let other = SecretKey::generate();
        let env = seal(&text_op(&author, 10), &DeviceId::from(recipient.public())).unwrap();
        assert!(matches!(open(&env, &other), Err(Error::Crypto(_))));
    }

    #[test]
    fn any_bit_flip_is_detected() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let env = seal(&text_op(&author, 10), &DeviceId::from(recipient.public())).unwrap();
        for i in [0usize, 1, 20, HEADER_LEN, HEADER_LEN + 5, env.len() - 1] {
            let mut bad = env.clone();
            bad[i] ^= 0x01;
            assert!(open(&bad, &recipient).is_err(), "flip at {i} not detected");
        }
        assert!(open(&env[..env.len() - 1], &recipient).is_err());
        assert!(open(&[], &recipient).is_err());
        assert!(open(&[VERSION; 40], &recipient).is_err());
    }

    #[test]
    fn server_cannot_forge_an_operation() {
        // Anyone can encrypt to the recipient, but the inner operation must
        // carry a valid author signature.
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let author = SecretKey::generate();
        let mut op = text_op(&author, 10);
        op.signature[0] ^= 1;
        let env = seal(&op, &rid).unwrap();
        assert!(matches!(open(&env, &recipient), Err(Error::Crypto(_))));
    }

    #[test]
    fn size_limit_is_enforced() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let small = text_op(&author, 15 * 1024);
        assert!(fits_in_envelope(&small));
        let env = seal(&small, &rid).unwrap();
        assert!(env.len() <= MAX_ENVELOPE_BYTES);
        open(&env, &recipient).unwrap();

        let big = text_op(&author, 17 * 1024);
        assert!(!fits_in_envelope(&big));
        assert!(matches!(seal(&big, &rid), Err(Error::TooLarge(_))));
        assert!(matches!(
            open(&vec![VERSION; MAX_ENVELOPE_BYTES + 1], &recipient),
            Err(Error::TooLarge(_))
        ));
    }

    #[test]
    fn largest_fitting_text_is_just_under_16k() {
        let author = SecretKey::generate();
        let rid = DeviceId::from(SecretKey::generate().public());
        // Find the boundary and make sure both sides agree with `seal`.
        let mut len = 16 * 1024;
        while !fits_in_envelope(&text_op(&author, len)) {
            len -= 1;
        }
        assert!(seal(&text_op(&author, len), &rid).unwrap().len() <= MAX_ENVELOPE_BYTES);
        assert!(seal(&text_op(&author, len + 1), &rid).is_err());
        assert!(len > 16 * 1024 - 300, "overhead should be small, got {len}");
    }
}
