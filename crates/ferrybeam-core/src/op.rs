//! Operations: the signed, hash-chained entries of each device's log.
//!
//! Every operation names the hash of its author's previous operation
//! (`prev`), so one device's log is a chain: whoever knows the hash of entry
//! `n` knows that entries `1..=n` can never be changed, reordered or
//! extended in between. Removing a device from the circle relies on this
//! (see [`crate::membership`]).

use iroh::{SecretKey, Signature};
use prost::Message;

use crate::{
    error::{Error, Result},
    membership::{Add, Removal, Tag, ZERO},
    proto::{self, op_payload::Body},
    types::{CircleId, DeviceId, ItemId, Platform},
};

/// Domain separation prefix of operation signatures.
pub const OP_DOMAIN: &[u8] = b"ferrybeam/op/2\0";
/// Domain separation prefix of operation hashes.
const HASH_DOMAIN: &[u8] = b"ferrybeam/op-hash/1\0";
/// Largest encoded operation payload accepted from a peer. (Unchanged
/// since operations carried text; the ledger now holds small operations
/// only, but an operation of a newer version may be larger.)
pub const MAX_OP_BYTES: usize = 1024 * 1024 + 8 * 1024;
/// Largest device name (bytes).
pub const MAX_DEVICE_NAME_BYTES: usize = 128;
/// Largest relay url (bytes).
pub const MAX_URL_BYTES: usize = 512;
/// Most admission tags one removal can revoke.
pub const MAX_REMOVED_TAGS: usize = 1;
/// Most tags one operation may announce as removed (see [`Op::learned`]).
pub const MAX_LEARNED: usize = 128;

/// Kind of an operation, as stored in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum OpKind {
    /// Not understood by this version (kept and forwarded, no local effect).
    /// Codes 1, 2 and 3 (text, file, tombstone) are retired: content
    /// travels as messages (see [`crate::msg`]).
    Unknown = 0,
    /// Member added.
    MemberAdd = 4,
    /// Member removed.
    MemberRemove = 5,
    /// Device name / platform / relay url.
    DeviceInfo = 6,
}

/// Decoded body of an operation. The ledger holds membership changes and
/// device information only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpBody {
    /// Admits a device to a circle.
    MemberAdd {
        /// Circle the op belongs to.
        circle: CircleId,
        /// Admitted device.
        device: DeviceId,
        /// Name the device announced when pairing.
        name: String,
        /// Platform the device announced when pairing.
        platform: Platform,
        /// Admission tag the author acts under.
        auth: Tag,
    },
    /// Removes a device from a circle (the author itself when leaving).
    MemberRemove {
        /// Circle the op belongs to.
        circle: CircleId,
        /// Removed device.
        device: DeviceId,
        /// Admission tag the author acts under.
        auth: Tag,
        /// Admissions of `device` that are revoked.
        tags: Vec<Tag>,
        /// Last operation of `device` the author had verified.
        cutoff_seq: u64,
        /// Hash of that operation (zero when `cutoff_seq` is 0).
        cutoff_hash: Tag,
    },
    /// Announces name, platform and relay url of the author.
    DeviceInfo {
        /// Device name.
        name: String,
        /// Platform.
        platform: Platform,
        /// Relay url in use.
        relay_url: Option<String>,
    },
    /// A body this version does not understand or that violates a limit.
    Unknown,
}

fn tag_from(bytes: &[u8]) -> Option<Tag> {
    bytes.try_into().ok()
}

fn learned_from(tags: &[Vec<u8>]) -> Option<Vec<Tag>> {
    if tags.len() > MAX_LEARNED {
        return None;
    }
    tags.iter().map(|t| tag_from(t)).collect()
}

impl OpBody {
    /// Database kind code.
    pub fn kind(&self) -> OpKind {
        match self {
            OpBody::MemberAdd { .. } => OpKind::MemberAdd,
            OpBody::MemberRemove { .. } => OpKind::MemberRemove,
            OpBody::DeviceInfo { .. } => OpKind::DeviceInfo,
            OpBody::Unknown => OpKind::Unknown,
        }
    }

    fn to_proto(&self) -> Option<Body> {
        Some(match self {
            OpBody::MemberAdd {
                circle,
                device,
                name,
                platform,
                auth,
            } => Body::MemberAdd(proto::MemberAddBody {
                circle_id: circle.as_bytes().to_vec(),
                device: device.as_bytes().to_vec(),
                name: name.clone(),
                platform: platform.as_str().to_string(),
                auth: auth.to_vec(),
            }),
            OpBody::MemberRemove {
                circle,
                device,
                auth,
                tags,
                cutoff_seq,
                cutoff_hash,
            } => Body::MemberRemove(proto::MemberRemoveBody {
                circle_id: circle.as_bytes().to_vec(),
                device: device.as_bytes().to_vec(),
                auth: auth.to_vec(),
                tags: tags.iter().map(|t| t.to_vec()).collect(),
                cutoff_seq: *cutoff_seq,
                cutoff_hash: cutoff_hash.to_vec(),
            }),
            OpBody::DeviceInfo {
                name,
                platform,
                relay_url,
            } => Body::DeviceInfo(proto::DeviceInfoBody {
                name: name.clone(),
                platform: platform.as_str().to_string(),
                relay_url: relay_url.clone().unwrap_or_default(),
            }),
            OpBody::Unknown => return None,
        })
    }

    /// Decodes a wire body. Bodies that break a limit become `Unknown`: the
    /// operation is still stored (so the author's log has no hole) but has no
    /// effect.
    fn from_proto(body: Option<Body>) -> OpBody {
        fn inner(body: Body) -> Option<OpBody> {
            Some(match body {
                Body::MemberAdd(m) => {
                    if m.name.len() > MAX_DEVICE_NAME_BYTES {
                        return None;
                    }
                    let device = DeviceId::from_slice(&m.device).ok()?;
                    device.to_public().ok()?;
                    OpBody::MemberAdd {
                        circle: CircleId::from_slice(&m.circle_id).ok()?,
                        device,
                        name: m.name,
                        platform: Platform::parse_lossy(&m.platform),
                        auth: tag_from(&m.auth)?,
                    }
                }
                Body::MemberRemove(m) => {
                    if m.tags.len() != MAX_REMOVED_TAGS {
                        return None;
                    }
                    OpBody::MemberRemove {
                        circle: CircleId::from_slice(&m.circle_id).ok()?,
                        device: DeviceId::from_slice(&m.device).ok()?,
                        auth: tag_from(&m.auth)?,
                        tags: m
                            .tags
                            .iter()
                            .map(|t| tag_from(t))
                            .collect::<Option<Vec<Tag>>>()?,
                        cutoff_seq: m.cutoff_seq,
                        cutoff_hash: tag_from(&m.cutoff_hash)?,
                    }
                }
                Body::DeviceInfo(d) => {
                    if d.name.len() > MAX_DEVICE_NAME_BYTES || d.relay_url.len() > MAX_URL_BYTES {
                        return None;
                    }
                    OpBody::DeviceInfo {
                        name: d.name,
                        platform: Platform::parse_lossy(&d.platform),
                        relay_url: (!d.relay_url.is_empty()).then_some(d.relay_url),
                    }
                }
            })
        }
        body.and_then(inner).unwrap_or(OpBody::Unknown)
    }

    /// Checks the limits for a locally created body.
    fn validate_local(&self) -> Result<()> {
        match self {
            OpBody::MemberAdd { name, .. } | OpBody::DeviceInfo { name, .. } => {
                if name.len() > MAX_DEVICE_NAME_BYTES {
                    return Err(Error::TooLarge("device name is too long".into()));
                }
                if let OpBody::DeviceInfo {
                    relay_url: Some(u), ..
                } = self
                {
                    if u.len() > MAX_URL_BYTES {
                        return Err(Error::TooLarge("relay url is too long".into()));
                    }
                }
            }
            OpBody::MemberRemove { tags, .. } => {
                if tags.len() != MAX_REMOVED_TAGS {
                    return Err(Error::InvalidArgument(
                        "a removal revokes exactly one admission".into(),
                    ));
                }
            }
            OpBody::Unknown => {
                return Err(Error::InvalidArgument(
                    "cannot create an unknown operation".into(),
                ))
            }
        }
        Ok(())
    }
}

/// A decoded operation whose signature has been checked (or that was loaded
/// from the local database, which only ever holds checked operations).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    /// Author device.
    pub author: DeviceId,
    /// Sequence number in the author's log, from 1.
    pub seq: u64,
    /// Hybrid logical timestamp (display order only; never used to decide
    /// membership).
    pub ts: u64,
    /// Hash of the author's previous operation (zero for the first).
    pub prev: Tag,
    /// Hash of this operation.
    pub hash: Tag,
    /// Tags the author learned to be removed since its previous operation.
    /// The operation is applied only by a device that knows a removal of
    /// each of them: content does not travel past what its author knew
    /// about who is out.
    pub learned: Vec<Tag>,
    /// Decoded body.
    pub body: OpBody,
    /// Exact signed bytes.
    pub payload: Vec<u8>,
    /// Ed25519 signature over `OP_DOMAIN || payload`.
    pub signature: Vec<u8>,
}

fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(OP_DOMAIN.len() + payload.len());
    msg.extend_from_slice(OP_DOMAIN);
    msg.extend_from_slice(payload);
    msg
}

/// Hash of an operation: BLAKE3 over its exact signed bytes.
pub fn op_hash(payload: &[u8]) -> Tag {
    let mut h = blake3::Hasher::new();
    h.update(HASH_DOMAIN);
    h.update(payload);
    *h.finalize().as_bytes()
}

impl Op {
    /// Creates and signs a new local operation that follows the operation
    /// with hash `prev` (zero for the first one).
    pub fn create(secret: &SecretKey, seq: u64, ts: u64, prev: Tag, body: OpBody) -> Result<Op> {
        Self::create_with(secret, seq, ts, prev, Vec::new(), Some(body))
    }

    /// Like [`Op::create`], announcing `learned`. Without a body the
    /// operation only carries the announcement.
    pub fn create_with(
        secret: &SecretKey,
        seq: u64,
        ts: u64,
        prev: Tag,
        learned: Vec<Tag>,
        body: Option<OpBody>,
    ) -> Result<Op> {
        if let Some(body) = &body {
            body.validate_local()?;
        }
        if learned.len() > MAX_LEARNED {
            return Err(Error::TooLarge("too many announcements".into()));
        }
        let author = DeviceId::from(secret.public());
        let payload = proto::OpPayload {
            author: author.as_bytes().to_vec(),
            seq,
            timestamp: ts,
            prev: prev.to_vec(),
            learned: learned.iter().map(|t| t.to_vec()).collect(),
            body: body.as_ref().and_then(OpBody::to_proto),
        }
        .encode_to_vec();
        let body = body.unwrap_or(OpBody::Unknown);
        if payload.len() > MAX_OP_BYTES {
            return Err(Error::TooLarge("operation is too large".into()));
        }
        let signature = secret.sign(&signing_input(&payload)).to_bytes().to_vec();
        Ok(Op {
            author,
            seq,
            ts,
            prev,
            hash: op_hash(&payload),
            learned,
            body,
            payload,
            signature,
        })
    }

    /// Verifies an operation received from an untrusted source.
    pub fn verify(signed: &proto::SignedOp) -> Result<Op> {
        if signed.payload.len() > MAX_OP_BYTES {
            return Err(Error::Protocol("operation payload is too large".into()));
        }
        let sig_bytes: [u8; 64] = signed
            .signature
            .as_slice()
            .try_into()
            .map_err(|_| Error::Crypto("signature must be 64 bytes".into()))?;
        let payload = proto::OpPayload::decode(signed.payload.as_slice())?;
        let author = DeviceId::from_slice(&payload.author)
            .map_err(|_| Error::Protocol("operation author must be 32 bytes".into()))?;
        if payload.seq == 0 || i64::try_from(payload.seq).is_err() {
            return Err(Error::Protocol("operation sequence is out of range".into()));
        }
        if i64::try_from(payload.timestamp).is_err() {
            return Err(Error::Protocol(
                "operation timestamp is out of range".into(),
            ));
        }
        let prev = tag_from(&payload.prev)
            .ok_or_else(|| Error::Protocol("operation must name its predecessor".into()))?;
        if (payload.seq == 1) != (prev == ZERO) {
            return Err(Error::Protocol(
                "only the first operation has no predecessor".into(),
            ));
        }
        let key = author
            .to_public()
            .map_err(|_| Error::Crypto("operation author is not a valid key".into()))?;
        key.verify(
            &signing_input(&signed.payload),
            &Signature::from_bytes(&sig_bytes),
        )
        .map_err(|_| Error::Crypto("operation signature does not verify".into()))?;
        Ok(Op {
            author,
            seq: payload.seq,
            ts: payload.timestamp,
            prev,
            hash: op_hash(&signed.payload),
            learned: learned_from(&payload.learned)
                .ok_or_else(|| Error::Protocol("malformed announcement".into()))?,
            body: OpBody::from_proto(payload.body),
            payload: signed.payload.clone(),
            signature: signed.signature.clone(),
        })
    }

    /// Rebuilds an operation from database columns (no signature check).
    pub fn from_stored(payload: Vec<u8>, signature: Vec<u8>) -> Result<Op> {
        let p = proto::OpPayload::decode(payload.as_slice())
            .map_err(|e| Error::Storage(format!("corrupt stored operation: {e}")))?;
        let author = DeviceId::from_slice(&p.author)
            .map_err(|_| Error::Storage("corrupt stored operation author".into()))?;
        let prev = tag_from(&p.prev)
            .ok_or_else(|| Error::Storage("corrupt stored operation link".into()))?;
        Ok(Op {
            author,
            seq: p.seq,
            ts: p.timestamp,
            prev,
            hash: op_hash(&payload),
            learned: learned_from(&p.learned)
                .ok_or_else(|| Error::Storage("corrupt stored announcement".into()))?,
            body: OpBody::from_proto(p.body),
            payload,
            signature,
        })
    }

    /// Wire form.
    pub fn to_signed(&self) -> proto::SignedOp {
        proto::SignedOp {
            payload: self.payload.clone(),
            signature: self.signature.clone(),
        }
    }

    /// `(author, seq)`: the position in the author's log (not a timeline
    /// item: timeline items are messages, see [`crate::msg`]).
    pub fn id(&self) -> ItemId {
        ItemId::new(self.author, self.seq)
    }

    /// Database kind code.
    pub fn kind(&self) -> OpKind {
        self.body.kind()
    }

    /// Approximate wire size, for batching.
    pub fn wire_len(&self) -> usize {
        self.payload.len() + self.signature.len() + 8
    }

    /// This operation as an admission of `circle`.
    pub fn as_add(&self, circle: &CircleId) -> Option<Add> {
        match &self.body {
            OpBody::MemberAdd {
                circle: c,
                device,
                auth,
                ..
            } if c == circle => Some(Add {
                author: self.author,
                seq: self.seq,
                hash: self.hash,
                auth: *auth,
                device: *device,
            }),
            _ => None,
        }
    }

    /// This operation as a removal of `circle`.
    pub fn as_removal(&self, circle: &CircleId) -> Option<Removal> {
        match &self.body {
            OpBody::MemberRemove {
                circle: c,
                device,
                auth,
                tags,
                cutoff_seq,
                cutoff_hash,
            } if c == circle && tags.len() == 1 => Some(Removal {
                author: self.author,
                auth: *auth,
                device: *device,
                tag: tags[0],
                // Leaving: the removal itself is the last thing that counts.
                cut: if *device == self.author {
                    (self.seq, self.hash)
                } else if *cutoff_seq == 0 {
                    (0, ZERO)
                } else {
                    (*cutoff_seq, *cutoff_hash)
                },
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ledger operation that only carries a name (what the tests use as
    /// an ordinary entry of a log).
    fn text(secret: &SecretKey, seq: u64, prev: Tag, s: &str) -> Op {
        Op::create(secret, seq, 1 << 16, prev, info(s)).unwrap()
    }

    fn info(name: &str) -> OpBody {
        OpBody::DeviceInfo {
            name: name.into(),
            platform: Platform::Cli,
            relay_url: None,
        }
    }

    #[test]
    fn sign_and_verify_roundtrip() {
        let sk = SecretKey::generate();
        let op = text(&sk, 1, ZERO, "hello");
        let back = Op::verify(&op.to_signed()).unwrap();
        assert_eq!(back, op);
        assert_eq!(back.author, DeviceId::from(sk.public()));
        assert_eq!(back.kind(), OpKind::DeviceInfo);
        assert_eq!(back.hash, op_hash(&op.payload));
    }

    #[test]
    fn operations_form_a_hash_chain() {
        let sk = SecretKey::generate();
        let first = text(&sk, 1, ZERO, "one");
        let second = text(&sk, 2, first.hash, "two");
        assert_eq!(Op::verify(&second.to_signed()).unwrap().prev, first.hash);
        // The link is part of what is signed and hashed.
        let other = text(&sk, 2, [9; 32], "two");
        assert_ne!(other.hash, second.hash);
        // The first operation has no predecessor, later ones must have one.
        let bad_first = text(&sk, 1, [1; 32], "x");
        assert!(matches!(
            Op::verify(&bad_first.to_signed()),
            Err(Error::Protocol(_))
        ));
        let bad_later = text(&sk, 5, ZERO, "x");
        assert!(matches!(
            Op::verify(&bad_later.to_signed()),
            Err(Error::Protocol(_))
        ));
    }

    #[test]
    fn tampered_payload_is_rejected() {
        let sk = SecretKey::generate();
        let mut signed = text(&sk, 1, ZERO, "hello").to_signed();
        let last = signed.payload.len() - 1;
        signed.payload[last] ^= 1;
        assert!(matches!(Op::verify(&signed), Err(Error::Crypto(_))));
    }

    #[test]
    fn tampered_signature_is_rejected() {
        let sk = SecretKey::generate();
        let mut signed = text(&sk, 1, ZERO, "hello").to_signed();
        signed.signature[10] ^= 0x40;
        assert!(matches!(Op::verify(&signed), Err(Error::Crypto(_))));
        signed.signature.truncate(10);
        assert!(matches!(Op::verify(&signed), Err(Error::Crypto(_))));
    }

    #[test]
    fn author_substitution_is_rejected() {
        // An attacker signs an op that names somebody else as the author.
        let victim = SecretKey::generate();
        let attacker = SecretKey::generate();
        let payload = proto::OpPayload {
            learned: Vec::new(),
            author: victim.public().as_bytes().to_vec(),
            seq: 1,
            timestamp: 5,
            prev: ZERO.to_vec(),
            body: Some(Body::DeviceInfo(proto::DeviceInfoBody {
                name: "evil".into(),
                platform: "cli".into(),
                relay_url: String::new(),
            })),
        }
        .encode_to_vec();
        let signature = attacker.sign(&signing_input(&payload)).to_bytes().to_vec();
        let forged = proto::SignedOp { payload, signature };
        assert!(matches!(Op::verify(&forged), Err(Error::Crypto(_))));
    }

    #[test]
    fn signature_is_domain_separated() {
        let sk = SecretKey::generate();
        let op = text(&sk, 1, ZERO, "hello");
        // A signature over the bare payload (no domain prefix) must not verify.
        let bare = sk.sign(&op.payload).to_bytes().to_vec();
        let forged = proto::SignedOp {
            payload: op.payload.clone(),
            signature: bare,
        };
        assert!(Op::verify(&forged).is_err());
    }

    #[test]
    fn out_of_range_and_oversize_are_rejected() {
        let sk = SecretKey::generate();
        for (seq, ts) in [(0u64, 5u64), (u64::MAX, 5), (1, u64::MAX)] {
            let payload = proto::OpPayload {
                learned: Vec::new(),
                author: sk.public().as_bytes().to_vec(),
                seq,
                timestamp: ts,
                prev: ZERO.to_vec(),
                body: None,
            }
            .encode_to_vec();
            let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
            assert!(
                Op::verify(&proto::SignedOp { payload, signature }).is_err(),
                "seq {seq} ts {ts}"
            );
        }
        let huge = proto::SignedOp {
            payload: vec![0u8; MAX_OP_BYTES + 1],
            signature: vec![0u8; 64],
        };
        assert!(matches!(Op::verify(&huge), Err(Error::Protocol(_))));
    }

    #[test]
    fn local_limits_are_enforced() {
        let sk = SecretKey::generate();
        let too_long = "x".repeat(MAX_DEVICE_NAME_BYTES + 1);
        assert!(matches!(
            Op::create(&sk, 1, 1, ZERO, info(&too_long)),
            Err(Error::TooLarge(_))
        ));
        assert!(matches!(
            Op::create(&sk, 1, 1, ZERO, OpBody::Unknown),
            Err(Error::InvalidArgument(_))
        ));
    }

    #[test]
    fn over_limit_or_retired_remote_body_becomes_unknown_but_verifies() {
        let sk = SecretKey::generate();
        let signed = |body: Option<Body>, extra: &[u8]| {
            let mut payload = proto::OpPayload {
                learned: Vec::new(),
                author: sk.public().as_bytes().to_vec(),
                seq: 3,
                timestamp: 5,
                prev: [4u8; 32].to_vec(),
                body,
            }
            .encode_to_vec();
            payload.extend_from_slice(extra);
            let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
            Op::verify(&proto::SignedOp { payload, signature }).unwrap()
        };
        let long_name = Body::DeviceInfo(proto::DeviceInfoBody {
            name: "n".repeat(MAX_DEVICE_NAME_BYTES + 1),
            platform: "cli".into(),
            relay_url: String::new(),
        });
        assert_eq!(signed(Some(long_name), &[]).body, OpBody::Unknown);
        // A retired text body (field 10, a length-delimited message holding
        // field 1 "hi") is not understood any more: no effect, still a valid
        // link of the author's log.
        let retired = [0x52, 0x04, 0x0a, 0x02, b'h', b'i'];
        let op = signed(None, &retired);
        assert_eq!(op.body, OpBody::Unknown);
        assert_eq!(op.kind(), OpKind::Unknown);
    }

    #[test]
    fn all_bodies_roundtrip() {
        let sk = SecretKey::generate();
        let other = DeviceId::from(SecretKey::generate().public());
        let circle = CircleId::random();
        let bodies = vec![
            OpBody::MemberAdd {
                circle,
                device: other,
                name: "phone".into(),
                platform: Platform::Android,
                auth: [6; 32],
            },
            OpBody::MemberRemove {
                circle,
                device: other,
                auth: [6; 32],
                tags: vec![[7; 32]],
                cutoff_seq: 17,
                cutoff_hash: [9; 32],
            },
            OpBody::DeviceInfo {
                name: "pc".into(),
                platform: Platform::Windows,
                relay_url: Some("https://relay.example".into()),
            },
        ];
        let mut prev = ZERO;
        for (i, body) in bodies.into_iter().enumerate() {
            let op = Op::create(&sk, i as u64 + 1, 77, prev, body.clone()).unwrap();
            let back = Op::verify(&op.to_signed()).unwrap();
            assert_eq!(back.body, body);
            let stored = Op::from_stored(op.payload.clone(), op.signature.clone()).unwrap();
            assert_eq!(stored, op);
            // Only membership operations of the right circle are exposed to
            // the membership evaluation.
            let is_membership =
                matches!(body, OpBody::MemberAdd { .. } | OpBody::MemberRemove { .. });
            assert_eq!(
                op.as_add(&circle).is_some() || op.as_removal(&circle).is_some(),
                is_membership
            );
            let other = CircleId::random();
            assert!(op.as_add(&other).is_none() && op.as_removal(&other).is_none());
            prev = op.hash;
        }
    }
}
