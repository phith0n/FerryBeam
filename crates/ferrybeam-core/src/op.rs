//! Operations: the signed entries of each device's append-only log.

use iroh::{SecretKey, Signature};
use prost::Message;

use crate::{
    error::{Error, Result},
    proto::{self, op_payload::Body},
    types::{CircleId, DeviceId, ItemId, Platform},
};

/// Domain separation prefix of operation signatures.
pub const OP_DOMAIN: &[u8] = b"ferrybeam/op/1\0";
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
    },
    /// Deletes a timeline item.
    Delete {
        /// Item to delete.
        target: ItemId,
    },
    /// Adds a device to a circle.
    MemberAdd {
        /// Circle the op belongs to.
        circle: CircleId,
        /// Added device.
        device: DeviceId,
        /// Name the device announced when pairing.
        name: String,
        /// Platform the device announced when pairing.
        platform: Platform,
    },
    /// Removes a device from a circle.
    MemberRemove {
        /// Circle the op belongs to.
        circle: CircleId,
        /// Removed device.
        device: DeviceId,
        /// Operations of the removed device above this sequence are discarded.
        last_seq: u64,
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
            } => Body::File(proto::FileBody {
                name: name.clone(),
                size: *size,
                mime: mime.clone(),
                batch_id: batch_id.clone().unwrap_or_default(),
                rel_path: rel_path.clone().unwrap_or_default(),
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
            } => Body::MemberAdd(proto::MemberAddBody {
                circle_id: circle.as_bytes().to_vec(),
                device: device.as_bytes().to_vec(),
                name: name.clone(),
                platform: platform.as_str().to_string(),
            }),
            OpBody::MemberRemove {
                circle,
                device,
                last_seq,
            } => Body::MemberRemove(proto::MemberRemoveBody {
                circle_id: circle.as_bytes().to_vec(),
                device: device.as_bytes().to_vec(),
                last_seq: *last_seq,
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
                    {
                        return None;
                    }
                    OpBody::File {
                        name: f.name,
                        size: f.size,
                        mime: f.mime,
                        batch_id: (!f.batch_id.is_empty()).then_some(f.batch_id),
                        rel_path: (!f.rel_path.is_empty()).then_some(f.rel_path),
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
                    }
                }
                Body::MemberRemove(m) => OpBody::MemberRemove {
                    circle: CircleId::from_slice(&m.circle_id).ok()?,
                    device: DeviceId::from_slice(&m.device).ok()?,
                    last_seq: m.last_seq,
                },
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
                ..
            } => {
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
            OpBody::Delete { .. } | OpBody::MemberRemove { .. } => {}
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
    /// Sequence number in the author's log.
    pub seq: u64,
    /// Hybrid logical timestamp.
    pub ts: u64,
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

impl Op {
    /// Creates and signs a new local operation.
    pub fn create(secret: &SecretKey, seq: u64, ts: u64, body: OpBody) -> Result<Op> {
        body.validate_local()?;
        let author = DeviceId::from(secret.public());
        let payload = proto::OpPayload {
            author: author.as_bytes().to_vec(),
            seq,
            timestamp: ts,
            body: body.to_proto(),
        }
        .encode_to_vec();
        if payload.len() > MAX_OP_BYTES {
            return Err(Error::TooLarge("operation is too large".into()));
        }
        let signature = secret.sign(&signing_input(&payload)).to_bytes().to_vec();
        Ok(Op {
            author,
            seq,
            ts,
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
        if payload.seq == 0 {
            return Err(Error::Protocol("operation sequence must start at 1".into()));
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
        Ok(Op {
            author,
            seq: p.seq,
            ts: p.timestamp,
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(secret: &SecretKey, seq: u64, s: &str) -> Op {
        Op::create(secret, seq, 1 << 16, OpBody::Text { text: s.into() }).unwrap()
    }

    #[test]
    fn sign_and_verify_roundtrip() {
        let sk = SecretKey::generate();
        let op = text(&sk, 1, "hello");
        let back = Op::verify(&op.to_signed()).unwrap();
        assert_eq!(back, op);
        assert_eq!(back.author, DeviceId::from(sk.public()));
        assert_eq!(back.kind(), OpKind::Text);
    }

    #[test]
    fn tampered_payload_is_rejected() {
        let sk = SecretKey::generate();
        let mut signed = text(&sk, 1, "hello").to_signed();
        let last = signed.payload.len() - 1;
        signed.payload[last] ^= 1;
        assert!(matches!(Op::verify(&signed), Err(Error::Crypto(_))));
    }

    #[test]
    fn tampered_signature_is_rejected() {
        let sk = SecretKey::generate();
        let mut signed = text(&sk, 1, "hello").to_signed();
        signed.signature[10] ^= 0x40;
        assert!(matches!(Op::verify(&signed), Err(Error::Crypto(_))));
        signed.signature.truncate(10);
        assert!(matches!(Op::verify(&signed), Err(Error::Crypto(_))));
    }

    #[test]
    fn author_substitution_is_rejected() {
        // An attacker re-labels a victim's op as its own, or signs an op that
        // names somebody else as the author.
        let victim = SecretKey::generate();
        let attacker = SecretKey::generate();
        let payload = proto::OpPayload {
            author: victim.public().as_bytes().to_vec(),
            seq: 1,
            timestamp: 5,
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
        let op = text(&sk, 1, "hello");
        // A signature over the bare payload (no domain prefix) must not verify.
        let bare = sk.sign(&op.payload).to_bytes().to_vec();
        let forged = proto::SignedOp {
            payload: op.payload.clone(),
            signature: bare,
        };
        assert!(Op::verify(&forged).is_err());
    }

    #[test]
    fn zero_seq_and_oversize_are_rejected() {
        let sk = SecretKey::generate();
        let payload = proto::OpPayload {
            author: sk.public().as_bytes().to_vec(),
            seq: 0,
            timestamp: 5,
            body: None,
        }
        .encode_to_vec();
        let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
        assert!(Op::verify(&proto::SignedOp { payload, signature }).is_err());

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
            Op::create(&sk, 1, 1, OpBody::Text { text: too_long }),
            Err(Error::TooLarge(_))
        ));
        assert!(matches!(
            Op::create(
                &sk,
                1,
                1,
                OpBody::Text {
                    text: String::new()
                }
            ),
            Err(Error::InvalidArgument(_))
        ));
    }

    #[test]
    fn over_limit_remote_body_becomes_unknown_but_verifies() {
        let sk = SecretKey::generate();
        let payload = proto::OpPayload {
            author: sk.public().as_bytes().to_vec(),
            seq: 3,
            timestamp: 5,
            body: Some(Body::File(proto::FileBody {
                name: "n".repeat(MAX_NAME_BYTES + 1),
                size: 1,
                mime: String::new(),
                batch_id: vec![],
                rel_path: String::new(),
            })),
        }
        .encode_to_vec();
        let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
        let op = Op::verify(&proto::SignedOp { payload, signature }).unwrap();
        assert_eq!(op.body, OpBody::Unknown);
        assert_eq!(op.seq, 3);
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
            },
            OpBody::Delete {
                target: ItemId::new(other, 4),
            },
            OpBody::MemberAdd {
                circle,
                device: other,
                name: "phone".into(),
                platform: Platform::Android,
            },
            OpBody::MemberRemove {
                circle,
                device: other,
                last_seq: 17,
            },
            OpBody::DeviceInfo {
                name: "pc".into(),
                platform: Platform::Windows,
                relay_url: Some("https://relay.example".into()),
            },
        ];
        for (i, body) in bodies.into_iter().enumerate() {
            let op = Op::create(&sk, i as u64 + 1, 77, body.clone()).unwrap();
            let back = Op::verify(&op.to_signed()).unwrap();
            assert_eq!(back.body, body);
            let stored = Op::from_stored(op.payload.clone(), op.signature.clone()).unwrap();
            assert_eq!(stored, op);
        }
    }
}
