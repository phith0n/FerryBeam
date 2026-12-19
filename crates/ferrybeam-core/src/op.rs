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
/// Largest text (UTF-8 bytes) of one `Text` operation.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// Largest encoded operation payload accepted from a peer.
pub const MAX_OP_BYTES: usize = MAX_TEXT_BYTES + 8 * 1024;
/// Largest announced file name (bytes).
pub const MAX_NAME_BYTES: usize = 1024;
/// Largest announced relative path (bytes).
pub const MAX_REL_PATH_BYTES: usize = 4096;
/// Largest device name (bytes).
pub const MAX_DEVICE_NAME_BYTES: usize = 128;
/// Largest relay url (bytes).
pub const MAX_URL_BYTES: usize = 512;
/// Largest MIME string (bytes).
pub const MAX_MIME_BYTES: usize = 255;
/// Largest batch id (bytes).
pub const MAX_BATCH_ID_BYTES: usize = 32;
/// Most admission tags one removal can revoke.
pub const MAX_REMOVED_TAGS: usize = 1;
/// Most tags one operation may announce as removed (see [`Op::learned`]).
pub const MAX_LEARNED: usize = 128;
/// Most devices one file entry may name as its recipients.
pub const MAX_RECIPIENTS: usize = 64;

/// Kind of an operation, as stored in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum OpKind {
    /// Not understood by this version (kept and forwarded, no local effect).
    Unknown = 0,
    /// Text message.
    Text = 1,
    /// File entry.
    File = 2,
    /// Tombstone.
    Delete = 3,
    /// Member added.
    MemberAdd = 4,
    /// Member removed.
    MemberRemove = 5,
    /// Device name / platform / relay url.
    DeviceInfo = 6,
}

/// Decoded body of an operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpBody {
    /// Text message.
    Text {
        /// The text.
        text: String,
    },
    /// File entry (metadata only).
    File {
        /// File name as on the sender.
        name: String,
        /// Size in bytes.
        size: u64,
        /// MIME type.
        mime: String,
        /// Batch id shared by the files of one send action.
        batch_id: Option<Vec<u8>>,
        /// Relative path inside a folder, `/` separated, includes the name.
        rel_path: Option<String>,
        /// BLAKE3 hash of the file content. Signed with the entry, so the
        /// content can be checked whoever serves it.
        blake3: [u8; 32],
        /// Devices the sender meant the file for: only they download it
        /// automatically. Empty = every device. A hint, not access
        /// control: every member sees the entry and may download it.
        recipients: Vec<DeviceId>,
    },
    /// Deletes a timeline item.
    Delete {
        /// Item to delete.
        target: ItemId,
    },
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
            OpBody::Text { .. } => OpKind::Text,
            OpBody::File { .. } => OpKind::File,
            OpBody::Delete { .. } => OpKind::Delete,
            OpBody::MemberAdd { .. } => OpKind::MemberAdd,
            OpBody::MemberRemove { .. } => OpKind::MemberRemove,
            OpBody::DeviceInfo { .. } => OpKind::DeviceInfo,
            OpBody::Unknown => OpKind::Unknown,
        }
    }

    fn to_proto(&self) -> Option<Body> {
        Some(match self {
            OpBody::Text { text } => Body::Text(proto::TextBody { text: text.clone() }),
            OpBody::File {
                name,
                size,
                mime,
                batch_id,
                rel_path,
                blake3,
                recipients,
            } => Body::File(proto::FileBody {
                name: name.clone(),
                size: *size,
                mime: mime.clone(),
                batch_id: batch_id.clone().unwrap_or_default(),
                rel_path: rel_path.clone().unwrap_or_default(),
                blake3: blake3.to_vec(),
                recipients: recipients.iter().map(|d| d.as_bytes().to_vec()).collect(),
            }),
            OpBody::Delete { target } => Body::Delete(proto::DeleteBody {
                target_author: target.author.as_bytes().to_vec(),
                target_seq: target.seq,
            }),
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
                Body::Text(t) => {
                    if t.text.len() > MAX_TEXT_BYTES {
                        return None;
                    }
                    OpBody::Text { text: t.text }
                }
                Body::File(f) => {
                    if f.name.is_empty()
                        || f.name.len() > MAX_NAME_BYTES
                        || f.mime.len() > MAX_MIME_BYTES
                        || f.batch_id.len() > MAX_BATCH_ID_BYTES
                        || f.rel_path.len() > MAX_REL_PATH_BYTES
                        || f.recipients.len() > MAX_RECIPIENTS
                    {
                        return None;
                    }
                    let recipients = f
                        .recipients
                        .iter()
                        .map(|d| DeviceId::from_slice(d).ok())
                        .collect::<Option<Vec<_>>>()?;
                    OpBody::File {
                        name: f.name,
                        size: f.size,
                        mime: f.mime,
                        batch_id: (!f.batch_id.is_empty()).then_some(f.batch_id),
                        rel_path: (!f.rel_path.is_empty()).then_some(f.rel_path),
                        // An entry without a content hash cannot be verified
                        // and is not shown.
                        blake3: tag_from(&f.blake3)?,
                        recipients,
                    }
                }
                Body::Delete(d) => OpBody::Delete {
                    target: ItemId::new(DeviceId::from_slice(&d.target_author).ok()?, d.target_seq),
                },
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
            OpBody::Text { text } => {
                if text.is_empty() {
                    return Err(Error::InvalidArgument("text is empty".into()));
                }
                if text.len() > MAX_TEXT_BYTES {
                    return Err(Error::TooLarge(format!(
                        "text is {} bytes, the limit is {MAX_TEXT_BYTES}",
                        text.len()
                    )));
                }
            }
            OpBody::File {
                name,
                mime,
                rel_path,
                batch_id,
                recipients,
                ..
            } => {
                if recipients.len() > MAX_RECIPIENTS {
                    return Err(Error::TooLarge("too many recipients".into()));
                }
                if name.is_empty() {
                    return Err(Error::InvalidArgument("file name is empty".into()));
                }
                if name.len() > MAX_NAME_BYTES {
                    return Err(Error::TooLarge("file name is too long".into()));
                }
                if mime.len() > MAX_MIME_BYTES {
                    return Err(Error::TooLarge("mime type is too long".into()));
                }
                if rel_path
                    .as_ref()
                    .is_some_and(|p| p.len() > MAX_REL_PATH_BYTES)
                {
                    return Err(Error::TooLarge("relative path is too long".into()));
                }
                if batch_id
                    .as_ref()
                    .is_some_and(|b| b.len() > MAX_BATCH_ID_BYTES)
                {
                    return Err(Error::TooLarge("batch id is too long".into()));
                }
            }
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
            OpBody::Delete { .. } => {}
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

/// Recipients of a stored file operation (`ops.payload`); empty for every
/// device, and for anything that is not a file entry.
pub fn file_recipients(payload: &[u8]) -> Vec<DeviceId> {
    proto::OpPayload::decode(payload)
        .ok()
        .map(|p| OpBody::from_proto(p.body))
        .and_then(|body| match body {
            OpBody::File { recipients, .. } => Some(recipients),
            _ => None,
        })
        .unwrap_or_default()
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

    /// `(author, seq)`.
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

    fn text(secret: &SecretKey, seq: u64, prev: Tag, s: &str) -> Op {
        Op::create(secret, seq, 1 << 16, prev, OpBody::Text { text: s.into() }).unwrap()
    }

    #[test]
    fn sign_and_verify_roundtrip() {
        let sk = SecretKey::generate();
        let op = text(&sk, 1, ZERO, "hello");
        let back = Op::verify(&op.to_signed()).unwrap();
        assert_eq!(back, op);
        assert_eq!(back.author, DeviceId::from(sk.public()));
        assert_eq!(back.kind(), OpKind::Text);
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
            body: Some(Body::Text(proto::TextBody {
                text: "evil".into(),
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
        let too_long = "x".repeat(MAX_TEXT_BYTES + 1);
        assert!(matches!(
            Op::create(&sk, 1, 1, ZERO, OpBody::Text { text: too_long }),
            Err(Error::TooLarge(_))
        ));
        assert!(matches!(
            Op::create(
                &sk,
                1,
                1,
                ZERO,
                OpBody::Text {
                    text: String::new()
                }
            ),
            Err(Error::InvalidArgument(_))
        ));
    }

    #[test]
    fn over_limit_or_incomplete_remote_body_becomes_unknown_but_verifies() {
        let sk = SecretKey::generate();
        let file = |name: String, hash: Vec<u8>| {
            let payload = proto::OpPayload {
                learned: Vec::new(),
                author: sk.public().as_bytes().to_vec(),
                seq: 3,
                timestamp: 5,
                prev: [4u8; 32].to_vec(),
                body: Some(Body::File(proto::FileBody {
                    name,
                    size: 1,
                    mime: String::new(),
                    batch_id: vec![],
                    rel_path: String::new(),
                    blake3: hash,
                    recipients: vec![],
                })),
            }
            .encode_to_vec();
            let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
            Op::verify(&proto::SignedOp { payload, signature }).unwrap()
        };
        assert_eq!(
            file("n".repeat(MAX_NAME_BYTES + 1), vec![1; 32]).body,
            OpBody::Unknown
        );
        // A file entry without a content hash cannot be verified later.
        assert_eq!(file("a.txt".into(), vec![]).body, OpBody::Unknown);
        assert!(matches!(
            file("a.txt".into(), vec![1; 32]).body,
            OpBody::File { .. }
        ));
    }

    #[test]
    fn file_recipients_are_checked_and_read_back() {
        let sk = SecretKey::generate();
        let file = |recipients: Vec<Vec<u8>>| {
            let payload = proto::OpPayload {
                learned: Vec::new(),
                author: sk.public().as_bytes().to_vec(),
                seq: 1,
                timestamp: 1,
                prev: [0u8; 32].to_vec(),
                body: Some(Body::File(proto::FileBody {
                    name: "a.bin".into(),
                    size: 1,
                    mime: String::new(),
                    batch_id: vec![],
                    rel_path: String::new(),
                    blake3: vec![1; 32],
                    recipients,
                })),
            }
            .encode_to_vec();
            let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
            Op::verify(&proto::SignedOp { payload, signature }).unwrap()
        };
        let mac = DeviceId::from(SecretKey::generate().public());
        let op = file(vec![mac.as_bytes().to_vec()]);
        assert!(matches!(&op.body, OpBody::File { recipients, .. } if recipients == &vec![mac]));
        assert_eq!(file_recipients(&op.payload), vec![mac]);
        // Not a device id, or too many: the entry has no effect.
        assert_eq!(file(vec![vec![1; 5]]).body, OpBody::Unknown);
        assert_eq!(
            file(vec![mac.as_bytes().to_vec(); MAX_RECIPIENTS + 1]).body,
            OpBody::Unknown
        );
        assert!(file_recipients(&file(vec![]).payload).is_empty());
    }

    #[test]
    fn all_bodies_roundtrip() {
        let sk = SecretKey::generate();
        let other = DeviceId::from(SecretKey::generate().public());
        let circle = CircleId::random();
        let bodies = vec![
            OpBody::File {
                name: "a.txt".into(),
                size: 9,
                mime: "text/plain".into(),
                batch_id: Some(vec![1, 2, 3]),
                rel_path: Some("d/a.txt".into()),
                blake3: [5; 32],
                recipients: vec![other],
            },
            OpBody::Delete {
                target: ItemId::new(other, 4),
            },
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
