//! Sealed envelopes for the offline mailbox.
//!
//! An envelope carries roster rows and messages for one recipient
//! device, encrypted so that only that device can read it. The server that
//! stores it learns nothing about the content and cannot forge any of it,
//! because every roster row and message inside is signed by its writer.
//!
//! Format (version 4, the only one):
//!
//! ```text
//! 0x04 || ephemeral X25519 public key (32) || ChaCha20-Poly1305(ciphertext || tag)
//! ```
//!
//! * The plaintext is a `proto::Parcel { msgs, roster }`.
//! * The recipient's X25519 public key is derived from its Ed25519 device key
//!   (Edwards to Montgomery map); the recipient derives the matching X25519
//!   secret from its Ed25519 secret.
//! * `shared = X25519(ephemeral secret, recipient public)`.
//! * `key = BLAKE3-derive-key("ferrybeam envelope v4 key", shared || ephemeral public || recipient Ed25519 public)`.
//! * The nonce is all zero: every envelope uses a fresh ephemeral key, so a
//!   key is never used twice.
//! * Associated data: `"ferrybeam envelope v4" || recipient Ed25519 public`.
//!
//! Opening checks the envelope as a whole (decryption, form, size); the
//! signatures of the items inside are checked one by one by the caller, and
//! an item that fails is dropped alone.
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
    msg::Msg,
    proto,
    roster::Hello,
    types::DeviceId,
};

/// Largest envelope the mailbox accepts (design: 16 KB).
pub const MAX_ENVELOPE_BYTES: usize = 16 * 1024;
const VERSION: u8 = 4;
const HEADER_LEN: usize = 1 + 32;
const TAG_LEN: usize = 16;
const KEY_CONTEXT: &str = "ferrybeam envelope v4 key";
const AAD_PREFIX: &[u8] = b"ferrybeam envelope v4";
/// Most messages accepted from one envelope.
const MAX_ITEMS: usize = 1024;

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

fn parcel(roster: Option<&Hello>, msgs: &[Msg]) -> proto::Parcel {
    proto::Parcel {
        msgs: msgs.iter().map(Msg::to_signed).collect(),
        roster: roster.map(Hello::to_proto),
    }
}

/// Size of the envelope [`seal`] would produce for these items.
pub fn sealed_len(roster: Option<&Hello>, msgs: &[Msg]) -> usize {
    HEADER_LEN + parcel(roster, msgs).encoded_len() + TAG_LEN
}

/// True when one message alone fits into an envelope of `max_len` bytes.
pub fn msg_fits(msg: &Msg, max_len: usize) -> bool {
    sealed_len(None, std::slice::from_ref(msg)) <= max_len.min(MAX_ENVELOPE_BYTES)
}

/// Encrypts a roster (or rows of one) and messages for `recipient` into
/// one envelope of at most `max_len` bytes (never more than
/// [`MAX_ENVELOPE_BYTES`]). Fails with [`Error::TooLarge`] when they do not
/// fit.
pub fn seal(
    roster: Option<&Hello>,
    msgs: &[Msg],
    recipient: &DeviceId,
    max_len: usize,
) -> Result<Vec<u8>> {
    let max_len = max_len.min(MAX_ENVELOPE_BYTES);
    if roster.is_none_or(Hello::is_empty) && msgs.is_empty() {
        return Err(Error::InvalidArgument("nothing to seal".into()));
    }
    if msgs.len() > MAX_ITEMS {
        return Err(Error::TooLarge("too many items for one envelope".into()));
    }
    let plain = Zeroizing::new(parcel(roster, msgs).encode_to_vec());
    if HEADER_LEN + plain.len() + TAG_LEN > max_len {
        return Err(Error::TooLarge(
            "the items do not fit into a mailbox envelope".into(),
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
                msg: plain.as_slice(),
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

/// Seals a roster alone. One that does not fit goes without its profiles
/// (the records are what decides who is a member).
pub fn seal_roster(roster: &Hello, recipient: &DeviceId, max_len: usize) -> Result<Vec<u8>> {
    match seal(Some(roster), &[], recipient, max_len) {
        Err(Error::TooLarge(_)) if !roster.profiles.is_empty() => {
            let bare = Hello {
                records: roster.records.clone(),
                profiles: Vec::new(),
            };
            seal(Some(&bare), &[], recipient, max_len)
        }
        other => other,
    }
}

/// The X25519 secret scalar that opens envelopes addressed to the holder of
/// `secret` (the unclamped lower half of SHA-512 of the Ed25519 seed; X25519
/// clamps it). A second implementation of [`open`] that only has this value
/// (the iOS notification service extension,
/// `app/ios/NotificationService/EnvelopeOpener.swift`) uses it to decrypt.
/// It is the Ed25519 signing scalar too, so it is as powerful as the device
/// key (it can sign as this device): keep it only where the identity key
/// could be kept. The fixture `tests/data/envelope-v4.json` pins the format for it.
pub fn open_key(secret: &SecretKey) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(secret.as_signing_key().to_scalar_bytes())
}

/// Decrypts an envelope addressed to the holder of `secret`. The items are
/// returned as they are: verify each one (an item that does not verify is
/// dropped alone).
pub fn open(envelope: &[u8], secret: &SecretKey) -> Result<proto::Parcel> {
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
        .map(Zeroizing::new)
        .map_err(|_| Error::Crypto("envelope cannot be decrypted".into()))?;
    let parcel = proto::Parcel::decode(plain.as_slice())
        .map_err(|_| Error::Crypto("envelope content is malformed".into()))?;
    let items = parcel.msgs.len();
    if (items == 0 && parcel.roster.is_none()) || items > MAX_ITEMS {
        return Err(Error::Crypto("envelope is empty or holds too much".into()));
    }
    Ok(parcel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        msg::MsgBody,
        roster::{Profile, Record, Status},
        types::{ItemId, Platform},
    };

    /// A roster with one record and one profile written by `author`.
    fn roster(author: &SecretKey, name: &str) -> Hello {
        Hello {
            records: vec![Record::sign(
                author,
                DeviceId::from_bytes([5; 32]),
                Status::Present,
                99 << 16,
            )],
            profiles: vec![Profile::sign(author, name, Platform::Cli, None, 99 << 16)],
        }
    }

    fn text(author: &SecretKey, to: &DeviceId, stamp: u64, len: usize) -> Msg {
        Msg::create(
            author,
            stamp,
            vec![*to],
            false,
            MsgBody::Text {
                text: "t".repeat(len),
            },
        )
        .unwrap()
    }

    // ------------------------------------------------- fixture for Swift

    const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/envelope-v4.json");

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// The parties of the fixture: fixed seeds.
    fn fixture_keys() -> (SecretKey, SecretKey) {
        (
            SecretKey::from_bytes(&[0x11; 32]),
            SecretKey::from_bytes(&[0x22; 32]),
        )
    }

    /// Regenerates `tests/data/envelope-v4.json` (the ephemeral key is
    /// random, so the bytes change every time):
    /// `cargo test -p ferrybeam-core --lib write_envelope_fixture -- --ignored`.
    /// The iOS notification service extension checks its own decryption
    /// against this file (`app/ios/NotificationService/check/check_opener.sh`).
    #[test]
    #[ignore]
    fn write_envelope_fixture() {
        let (author, recipient) = fixture_keys();
        let rid = DeviceId::from(recipient.public());
        let make =
            |stamp, to_all, body| Msg::create(&author, stamp, vec![rid], to_all, body).unwrap();
        let mut forged = make(
            4,
            false,
            MsgBody::Text {
                text: "forged".into(),
            },
        );
        forged.signature[0] ^= 1;
        let msgs = vec![
            make(
                1,
                false,
                MsgBody::Text {
                    text: "你好，FerryBeam 👋\n第二行".into(),
                },
            ),
            make(
                2,
                true,
                MsgBody::File {
                    name: "照片.jpg".into(),
                    size: 12345,
                    mime: "image/jpeg".into(),
                    batch_id: None,
                    rel_path: None,
                    blake3: [9; 32],
                },
            ),
            make(
                3,
                false,
                MsgBody::Retract {
                    target: ItemId {
                        author: DeviceId::from(author.public()),
                        seq: 1,
                    },
                },
            ),
            forged,
        ];
        let env = seal(
            Some(&roster(&author, "pc")),
            &msgs,
            &rid,
            MAX_ENVELOPE_BYTES,
        )
        .unwrap();
        let json = serde_json::json!({
            "comment": "Written by envelope::tests::write_envelope_fixture. Seeds are test-only.",
            "recipient_seed": hex(&recipient.to_bytes()),
            "recipient": rid.to_hex(),
            "open_key": hex(open_key(&recipient).as_slice()),
            "author": DeviceId::from(author.public()).to_hex(),
            "envelope": ferrybeam_api::types::b64_encode(&env),
            "expect": [
                {"kind": "text", "to_all": false, "text": "你好，FerryBeam 👋\n第二行"},
                {"kind": "file", "to_all": true, "name": "照片.jpg"},
                {"kind": "retract", "to_all": false},
            ],
        });
        std::fs::write(FIXTURE, serde_json::to_string_pretty(&json).unwrap() + "\n").unwrap();
    }

    /// The fixture still opens with today's code, and `open_key` is what
    /// the Swift side derives: if this fails, the envelope format changed
    /// and the extension must change with it.
    #[test]
    fn envelope_fixture_still_opens() {
        let fixture: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(FIXTURE).unwrap()).unwrap();
        let (author, recipient) = fixture_keys();
        assert_eq!(fixture["recipient_seed"], hex(&recipient.to_bytes()));
        assert_eq!(fixture["open_key"], hex(open_key(&recipient).as_slice()));
        assert_eq!(fixture["author"], DeviceId::from(author.public()).to_hex());
        let env = ferrybeam_api::types::b64_decode(fixture["envelope"].as_str().unwrap()).unwrap();
        let parcel = open(&env, &recipient).unwrap();
        // The roster in it, signed when the fixture was written: the same
        // rows signed today give the same bytes, and its signatures verify.
        // If this fails, what a record or a profile signs changed, and
        // devices on released versions no longer accept each other's rows.
        let hello = Hello::from_proto(parcel.roster.as_ref().unwrap());
        assert_eq!(hello, roster(&author, "pc"));
        assert!(hello.records.iter().all(Record::verify));
        assert!(hello.profiles.iter().all(Profile::verify));
        let msgs: Vec<Msg> = parcel
            .msgs
            .iter()
            .filter_map(|m| Msg::verify(m).ok())
            .collect();
        assert_eq!(parcel.msgs.len(), 4);
        assert_eq!(msgs.len(), 3, "the forged message must not verify");
        assert_eq!(
            msgs[0].body,
            MsgBody::Text {
                text: fixture["expect"][0]["text"].as_str().unwrap().into()
            }
        );
    }

    #[test]
    fn seal_open_roundtrip() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let roster = roster(&author, "pc");
        let msgs = vec![text(&author, &rid, 5, 100), text(&author, &rid, 6, 10)];
        let env = seal(Some(&roster), &msgs, &rid, MAX_ENVELOPE_BYTES).unwrap();
        assert_eq!(env[0], VERSION);
        assert_eq!(env.len(), sealed_len(Some(&roster), &msgs));
        let back = open(&env, &recipient).unwrap();
        assert_eq!(back, parcel(Some(&roster), &msgs));
        assert_eq!(Msg::verify(&back.msgs[1]).unwrap(), msgs[1]);
        assert_eq!(Hello::from_proto(&back.roster.unwrap()), roster);
    }

    #[test]
    fn content_is_not_visible_and_envelopes_differ() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let msg = Msg::create(
            &author,
            1,
            vec![rid],
            false,
            MsgBody::Text {
                text: "a very secret sentence".into(),
            },
        )
        .unwrap();
        let a = seal(None, std::slice::from_ref(&msg), &rid, MAX_ENVELOPE_BYTES).unwrap();
        let b = seal(None, std::slice::from_ref(&msg), &rid, MAX_ENVELOPE_BYTES).unwrap();
        assert_ne!(a, b, "ephemeral keys must make envelopes unique");
        assert!(!a.windows(6).any(|w| w == b"secret"));
        // The author id is inside the ciphertext, not in the clear.
        assert!(!a
            .windows(32)
            .any(|w| w == author.public().as_bytes().as_slice()));
    }

    #[test]
    fn wrong_recipient_cannot_open_and_tampering_is_detected() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let env = seal(
            None,
            &[text(&author, &rid, 1, 10)],
            &rid,
            MAX_ENVELOPE_BYTES,
        )
        .unwrap();
        assert!(matches!(
            open(&env, &SecretKey::generate()),
            Err(Error::Crypto(_))
        ));
        for i in [0usize, 1, 20, HEADER_LEN, HEADER_LEN + 5, env.len() - 1] {
            let mut bad = env.clone();
            bad[i] ^= 0x01;
            assert!(open(&bad, &recipient).is_err(), "flip at {i} not detected");
        }
        assert!(open(&env[..env.len() - 1], &recipient).is_err());
        assert!(open(&[], &recipient).is_err());
        assert!(open(&[VERSION; 40], &recipient).is_err());
        // The retired versions are unknown.
        for old in [1u8, 2, 3] {
            let mut bad = env.clone();
            bad[0] = old;
            assert!(matches!(open(&bad, &recipient), Err(Error::Crypto(_))));
        }
    }

    #[test]
    fn a_bad_item_does_not_spoil_the_others() {
        // Anyone can encrypt to the recipient, but every item must carry a
        // valid signature of its author; one that does not is dropped alone.
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let author = SecretKey::generate();
        let good = text(&author, &rid, 1, 10);
        let mut bad = text(&author, &rid, 2, 10);
        bad.signature[0] ^= 1;
        let env = seal(
            Some(&roster(&author, "y")),
            &[bad, good.clone()],
            &rid,
            MAX_ENVELOPE_BYTES,
        )
        .unwrap();
        let parcel = open(&env, &recipient).unwrap();
        let msgs: Vec<Msg> = parcel
            .msgs
            .iter()
            .filter_map(|m| Msg::verify(m).ok())
            .collect();
        assert_eq!(msgs, vec![good]);
        assert_eq!(parcel.roster.map(|r| r.records.len()), Some(1));
    }

    #[test]
    fn size_limit_is_enforced() {
        let author = SecretKey::generate();
        let recipient = SecretKey::generate();
        let rid = DeviceId::from(recipient.public());
        let small = text(&author, &rid, 1, 15 * 1024);
        assert!(msg_fits(&small, MAX_ENVELOPE_BYTES));
        let env = seal(None, std::slice::from_ref(&small), &rid, MAX_ENVELOPE_BYTES).unwrap();
        assert!(env.len() <= MAX_ENVELOPE_BYTES);
        open(&env, &recipient).unwrap();
        let big = text(&author, &rid, 2, 17 * 1024);
        assert!(!msg_fits(&big, MAX_ENVELOPE_BYTES));
        assert!(matches!(
            seal(None, &[big], &rid, MAX_ENVELOPE_BYTES),
            Err(Error::TooLarge(_))
        ));
        assert!(matches!(
            seal(None, &[small], &rid, 100),
            Err(Error::TooLarge(_))
        ));
        assert!(matches!(
            open(&vec![VERSION; MAX_ENVELOPE_BYTES + 1], &recipient),
            Err(Error::TooLarge(_))
        ));
        assert!(seal(None, &[], &rid, MAX_ENVELOPE_BYTES).is_err());
        assert!(seal(Some(&Hello::default()), &[], &rid, MAX_ENVELOPE_BYTES).is_err());
    }

    #[test]
    fn largest_fitting_text_is_just_under_16k() {
        let author = SecretKey::generate();
        let rid = DeviceId::from(SecretKey::generate().public());
        let mut len = 16 * 1024;
        while !msg_fits(&text(&author, &rid, 1, len), MAX_ENVELOPE_BYTES) {
            len -= 1;
        }
        let fits = text(&author, &rid, 1, len);
        assert!(seal(None, &[fits], &rid, MAX_ENVELOPE_BYTES).unwrap().len() <= MAX_ENVELOPE_BYTES);
        assert!(seal(
            None,
            &[text(&author, &rid, 1, len + 1)],
            &rid,
            MAX_ENVELOPE_BYTES
        )
        .is_err());
        assert!(len > 16 * 1024 - 300, "overhead should be small, got {len}");
    }
}
