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
//! Version 2 is identical except for the version byte, the strings
//! (`"ferrybeam envelope v2 key"`, `"ferrybeam envelope v2"`) and the
//! plaintext, which is a `proto::OpBatch` holding several signed operations.
//! It is used when several small operations go to the same recipient at
//! once; a single operation is always sealed as version 1.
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
const VERSION_BATCH: u8 = 2;
const HEADER_LEN: usize = 1 + 32;
const TAG_LEN: usize = 16;
const KEY_CONTEXT: &str = "ferrybeam envelope v1 key";
const AAD_PREFIX: &[u8] = b"ferrybeam envelope v1";
const KEY_CONTEXT_V2: &str = "ferrybeam envelope v2 key";
const AAD_PREFIX_V2: &[u8] = b"ferrybeam envelope v2";
/// Most operations accepted from one batch envelope.
const MAX_BATCH_OPS: usize = 1024;

fn aad(version: u8, recipient: &DeviceId) -> Vec<u8> {
    let prefix = if version == VERSION_BATCH {
        AAD_PREFIX_V2
    } else {
        AAD_PREFIX
    };
    let mut v = Vec::with_capacity(prefix.len() + 32);
    v.extend_from_slice(prefix);
    v.extend_from_slice(recipient.as_bytes());
    v
}

fn derive_key(
    version: u8,
    shared: &[u8; 32],
    eph_pub: &[u8; 32],
    recipient: &DeviceId,
) -> Zeroizing<[u8; 32]> {
    let context = if version == VERSION_BATCH {
        KEY_CONTEXT_V2
    } else {
        KEY_CONTEXT
    };
    let mut material = Zeroizing::new([0u8; 96]);
    material[..32].copy_from_slice(shared);
    material[32..64].copy_from_slice(eph_pub);
    material[64..].copy_from_slice(recipient.as_bytes());
    Zeroizing::new(blake3::derive_key(context, material.as_slice()))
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
    seal_plain(VERSION, &plain, recipient, MAX_ENVELOPE_BYTES)
}

/// Size of the envelope [`seal_batch`] would produce for `ops`.
pub fn sealed_len(ops: &[Op]) -> usize {
    match ops {
        [one] => HEADER_LEN + one.to_signed().encoded_len() + TAG_LEN,
        _ => {
            let batch = proto::OpBatch {
                ops: ops.iter().map(Op::to_signed).collect(),
            };
            HEADER_LEN + batch.encoded_len() + TAG_LEN
        }
    }
}

/// Encrypts several operations for `recipient` into one envelope of at most
/// `max_len` bytes (never more than [`MAX_ENVELOPE_BYTES`]). One operation
/// gives a version 1 envelope, exactly like [`seal`]; more give version 2.
pub fn seal_batch(ops: &[Op], recipient: &DeviceId, max_len: usize) -> Result<Vec<u8>> {
    let max_len = max_len.min(MAX_ENVELOPE_BYTES);
    match ops {
        [] => Err(Error::InvalidArgument("no operation to seal".into())),
        [one] => seal_plain(
            VERSION,
            &one.to_signed().encode_to_vec(),
            recipient,
            max_len,
        ),
        _ => {
            let batch = proto::OpBatch {
                ops: ops.iter().map(Op::to_signed).collect(),
            };
            seal_plain(VERSION_BATCH, &batch.encode_to_vec(), recipient, max_len)
        }
    }
}

fn seal_plain(version: u8, plain: &[u8], recipient: &DeviceId, max_len: usize) -> Result<Vec<u8>> {
    if HEADER_LEN + plain.len() + TAG_LEN > max_len {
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
    let key = derive_key(version, &shared, &eph_pub, recipient);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key.as_slice()));
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&[0u8; 12]),
            Payload {
                msg: plain,
                aad: &aad(version, recipient),
            },
        )
        .map_err(|_| Error::Crypto("envelope encryption failed".into()))?;
    let mut out = Vec::with_capacity(HEADER_LEN + ct.len());
    out.push(version);
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Decrypts an envelope addressed to the holder of `secret` and verifies the
/// signature of the operation inside. Only accepts version 1 (one
/// operation); [`open_all`] accepts both versions.
pub fn open(envelope: &[u8], secret: &SecretKey) -> Result<Op> {
    if envelope.len() <= MAX_ENVELOPE_BYTES
        && envelope.len() >= HEADER_LEN + TAG_LEN
        && envelope[0] != VERSION
    {
        return Err(Error::Crypto("unknown envelope version".into()));
    }
    let plain = decrypt(envelope, secret)?;
    let signed = proto::SignedOp::decode(plain.as_slice())?;
    Op::verify(&signed)
}

/// Decrypts an envelope of either version and verifies every operation
/// inside. One invalid operation rejects the whole envelope.
pub fn open_all(envelope: &[u8], secret: &SecretKey) -> Result<Vec<Op>> {
    if envelope.first() != Some(&VERSION_BATCH) {
        return open(envelope, secret).map(|op| vec![op]);
    }
    let plain = decrypt(envelope, secret)?;
    let batch = proto::OpBatch::decode(plain.as_slice())?;
    if batch.ops.is_empty() || batch.ops.len() > MAX_BATCH_OPS {
        return Err(Error::Crypto("envelope batch is empty or too long".into()));
    }
    batch.ops.iter().map(Op::verify).collect()
}

fn decrypt(envelope: &[u8], secret: &SecretKey) -> Result<Zeroizing<Vec<u8>>> {
    if envelope.len() > MAX_ENVELOPE_BYTES {
        return Err(Error::TooLarge("envelope exceeds the mailbox limit".into()));
    }
    if envelope.len() < HEADER_LEN + TAG_LEN {
        return Err(Error::Crypto("envelope is too short".into()));
    }
    let version = envelope[0];
    if version != VERSION && version != VERSION_BATCH {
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
    let key = derive_key(version, &shared, &eph_pub, &me);
    let cipher = ChaCha20Poly1305::new(Key::from_slice(key.as_slice()));
    cipher
        .decrypt(
            Nonce::from_slice(&[0u8; 12]),
            Payload {
                msg: &envelope[HEADER_LEN..],
                aad: &aad(version, &me),
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| Error::Crypto("envelope cannot be decrypted".into()))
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
            [1; 32],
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
            [0; 32],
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
    fn batch_roundtrip_and_versions() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let ops: Vec<Op> = (1..=5)
            .map(|seq| {
                let text = format!("m{seq}");
                Op::create(
                    &author,
                    seq,
                    seq << 16,
                    if seq == 1 { [0; 32] } else { [7; 32] },
                    OpBody::Text { text },
                )
                .unwrap()
            })
            .collect();
        let env = seal_batch(&ops, &rid, MAX_ENVELOPE_BYTES).unwrap();
        assert_eq!(env[0], VERSION_BATCH);
        assert_eq!(env.len(), sealed_len(&ops));
        assert_eq!(open_all(&env, &recipient).unwrap(), ops);
        // `open` only knows version 1.
        assert!(matches!(open(&env, &recipient), Err(Error::Crypto(_))));
        // One operation is a plain version 1 envelope.
        let single = seal_batch(&ops[..1], &rid, MAX_ENVELOPE_BYTES).unwrap();
        assert_eq!(single[0], VERSION);
        assert_eq!(single.len(), sealed_len(&ops[..1]));
        assert_eq!(open(&single, &recipient).unwrap(), ops[0]);
        assert_eq!(open_all(&single, &recipient).unwrap(), vec![ops[0].clone()]);
        // Version swaps and tampering are detected.
        let mut swapped = env.clone();
        swapped[0] = VERSION;
        assert!(open_all(&swapped, &recipient).is_err());
        let mut flipped = env.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 1;
        assert!(open_all(&flipped, &recipient).is_err());
        assert!(open_all(&env, &SecretKey::generate()).is_err());
        // A bad signature inside rejects the whole batch.
        let mut bad = ops.clone();
        bad[2].signature[0] ^= 1;
        let env = seal_batch(&bad, &rid, MAX_ENVELOPE_BYTES).unwrap();
        assert!(matches!(open_all(&env, &recipient), Err(Error::Crypto(_))));
        // The size limit applies.
        assert!(matches!(
            seal_batch(&ops, &rid, 100),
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
