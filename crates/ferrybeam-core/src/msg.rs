//! Messages: texts, file entries and retractions, sent from their author to
//! the devices it names (`docs/p2p-design.md` 4).
//!
//! A message is signed by its author and names its recipients. It is not
//! part of any log: it travels only between its author and its recipients
//! (directly, or through the recipient's server mailbox), and every party
//! holds the same signed bytes. `(author, stamp)` identifies it; the stamp
//! is the author's hybrid logical clock, so it is unique per author and
//! orders the timeline.

use iroh::{SecretKey, Signature};
use prost::Message;

use crate::{
    error::{Error, Result},
    proto::{self, msg_payload::Body},
    types::{CircleId, DeviceId, ItemId},
};

/// Domain separation prefix of message signatures.
pub const MSG_DOMAIN: &[u8] = b"ferrybeam/msg/1\0";
/// Largest text (UTF-8 bytes) of one text message.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;
/// Largest signed payload of a text message.
pub const MAX_TEXT_MSG_BYTES: usize = MAX_TEXT_BYTES + 256 * 1024;
/// Largest signed payload of any other message.
pub const MAX_MSG_BYTES: usize = 64 * 1024;
/// Most recipients of one message (and so, in practice, most other
/// devices in a circle a message can go to at once).
pub const MAX_RECIPIENTS: usize = 64;
/// Largest announced file name (bytes).
pub const MAX_NAME_BYTES: usize = 1024;
/// Largest announced relative path (bytes).
pub const MAX_REL_PATH_BYTES: usize = 4096;
/// Largest MIME string (bytes).
pub const MAX_MIME_BYTES: usize = 255;
/// Largest batch id (bytes).
pub const MAX_BATCH_ID_BYTES: usize = 32;

/// Kind of a message, as stored in the database.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i64)]
pub enum MsgKind {
    /// Not understood by this version: kept and acknowledged, no effect.
    Unknown = 0,
    /// Text.
    Text = 1,
    /// File entry.
    File = 2,
    /// Retraction of another message.
    Retract = 3,
}

impl MsgKind {
    /// From the database code.
    pub fn from_code(code: i64) -> MsgKind {
        match code {
            1 => MsgKind::Text,
            2 => MsgKind::File,
            3 => MsgKind::Retract,
            _ => MsgKind::Unknown,
        }
    }
}

/// Decoded body of a message. A message whose body breaks a limit does not
/// verify; one whose body is of a kind this version does not know is
/// `Unknown` (acknowledged, not stored).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MsgBody {
    /// A text.
    Text {
        /// The text.
        text: String,
    },
    /// A file entry (metadata only; the bytes are fetched on demand).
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
        /// BLAKE3 hash of the content, signed with the message, so the
        /// content can be checked whoever serves it.
        blake3: [u8; 32],
    },
    /// Withdraws `target` from every device involved in it.
    Retract {
        /// The message withdrawn.
        target: ItemId,
    },
    /// A body this version does not understand or that breaks a limit.
    Unknown,
}

impl MsgBody {
    /// Database kind code.
    pub fn kind(&self) -> MsgKind {
        match self {
            MsgBody::Text { .. } => MsgKind::Text,
            MsgBody::File { .. } => MsgKind::File,
            MsgBody::Retract { .. } => MsgKind::Retract,
            MsgBody::Unknown => MsgKind::Unknown,
        }
    }

    fn to_proto(&self) -> Option<Body> {
        Some(match self {
            MsgBody::Text { text } => Body::Text(proto::TextBody { text: text.clone() }),
            MsgBody::File {
                name,
                size,
                mime,
                batch_id,
                rel_path,
                blake3,
            } => Body::File(proto::FileBody {
                name: name.clone(),
                size: *size,
                mime: mime.clone(),
                batch_id: batch_id.clone().unwrap_or_default(),
                rel_path: rel_path.clone().unwrap_or_default(),
                blake3: blake3.to_vec(),
            }),
            MsgBody::Retract { target } => Body::Retract(proto::RetractBody {
                target_author: target.author.as_bytes().to_vec(),
                target_stamp: target.seq,
            }),
            MsgBody::Unknown => return None,
        })
    }

    /// Decodes a wire body. `None` when a known body breaks a limit (the
    /// message is malformed); a body of a kind this version does not know
    /// is `Unknown`.
    fn from_proto(body: Option<Body>) -> Option<MsgBody> {
        fn inner(body: Body) -> Option<MsgBody> {
            Some(match body {
                Body::Text(t) => {
                    if t.text.is_empty() || t.text.len() > MAX_TEXT_BYTES {
                        return None;
                    }
                    MsgBody::Text { text: t.text }
                }
                Body::File(f) => {
                    if f.name.is_empty()
                        || f.name.len() > MAX_NAME_BYTES
                        || f.mime.len() > MAX_MIME_BYTES
                        || f.batch_id.len() > MAX_BATCH_ID_BYTES
                        || f.rel_path.len() > MAX_REL_PATH_BYTES
                        || i64::try_from(f.size).is_err()
                    {
                        return None;
                    }
                    MsgBody::File {
                        name: f.name,
                        size: f.size,
                        mime: f.mime,
                        batch_id: (!f.batch_id.is_empty()).then_some(f.batch_id),
                        rel_path: (!f.rel_path.is_empty()).then_some(f.rel_path),
                        // An entry without a content hash cannot be
                        // verified and is not shown.
                        blake3: f.blake3.as_slice().try_into().ok()?,
                    }
                }
                Body::Retract(r) => {
                    let author = DeviceId::from_slice(&r.target_author).ok()?;
                    if r.target_stamp == 0 || i64::try_from(r.target_stamp).is_err() {
                        return None;
                    }
                    MsgBody::Retract {
                        target: ItemId::new(author, r.target_stamp),
                    }
                }
            })
        }
        match body {
            None => Some(MsgBody::Unknown),
            Some(body) => inner(body),
        }
    }

    /// Checks the limits for a locally created body.
    fn validate_local(&self) -> Result<()> {
        match self {
            MsgBody::Text { text } => {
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
            MsgBody::File {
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
            MsgBody::Retract { .. } => {}
            MsgBody::Unknown => {
                return Err(Error::InvalidArgument(
                    "cannot create an unknown message".into(),
                ))
            }
        }
        Ok(())
    }
}

/// A decoded message whose signature has been checked (or that was loaded
/// from the local database, which only holds checked messages).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Msg {
    /// Circle the message was sent in.
    pub circle: CircleId,
    /// Author device.
    pub author: DeviceId,
    /// The author's hybrid logical clock when it sent the message.
    pub stamp: u64,
    /// Receiving devices: ascending, no duplicates, never the author.
    pub recipients: Vec<DeviceId>,
    /// The author chose "all devices".
    pub to_all: bool,
    /// Decoded body.
    pub body: MsgBody,
    /// Exact signed bytes.
    pub payload: Vec<u8>,
    /// Ed25519 signature over `MSG_DOMAIN || payload`.
    pub signature: Vec<u8>,
}

fn signing_input(payload: &[u8]) -> Vec<u8> {
    let mut msg = Vec::with_capacity(MSG_DOMAIN.len() + payload.len());
    msg.extend_from_slice(MSG_DOMAIN);
    msg.extend_from_slice(payload);
    msg
}

/// Parses and checks a recipient list: 1 to 64 device ids, ascending, no
/// duplicates, not the author.
fn recipients_from(raw: &[Vec<u8>], author: &DeviceId) -> Option<Vec<DeviceId>> {
    if raw.is_empty() || raw.len() > MAX_RECIPIENTS {
        return None;
    }
    let mut out: Vec<DeviceId> = Vec::with_capacity(raw.len());
    for bytes in raw {
        let id = DeviceId::from_slice(bytes).ok()?;
        if id == *author || out.last().is_some_and(|last| *last >= id) {
            return None;
        }
        out.push(id);
    }
    Some(out)
}

impl Msg {
    /// Creates and signs a message. `recipients` must be sorted, without
    /// duplicates and without the author (the caller expands "all
    /// devices"); 1 to 64 of them.
    pub fn create(
        secret: &SecretKey,
        circle: CircleId,
        stamp: u64,
        recipients: Vec<DeviceId>,
        to_all: bool,
        body: MsgBody,
    ) -> Result<Msg> {
        body.validate_local()?;
        let author = DeviceId::from(secret.public());
        let raw: Vec<Vec<u8>> = recipients.iter().map(|d| d.as_bytes().to_vec()).collect();
        if recipients_from(&raw, &author).is_none() {
            return Err(Error::InvalidArgument(
                "recipients must be 1 to 64 other devices, sorted, without duplicates".into(),
            ));
        }
        if stamp == 0 || i64::try_from(stamp).is_err() {
            return Err(Error::InvalidArgument("stamp is out of range".into()));
        }
        let payload = proto::MsgPayload {
            circle_id: circle.as_bytes().to_vec(),
            author: author.as_bytes().to_vec(),
            stamp,
            recipients: raw,
            to_all,
            body: body.to_proto(),
        }
        .encode_to_vec();
        let limit = if body.kind() == MsgKind::Text {
            MAX_TEXT_MSG_BYTES
        } else {
            MAX_MSG_BYTES
        };
        if payload.len() > limit {
            return Err(Error::TooLarge("message is too large".into()));
        }
        let signature = secret.sign(&signing_input(&payload)).to_bytes().to_vec();
        Ok(Msg {
            circle,
            author,
            stamp,
            recipients,
            to_all,
            body,
            payload,
            signature,
        })
    }

    /// Verifies a message received from an untrusted source: size, form
    /// and recipient list, then the author's signature (`docs/p2p-design.md`
    /// 5, steps 1 and 2). Who may send it, and to whom, is checked by the
    /// store.
    pub fn verify(signed: &proto::SignedMsg) -> Result<Msg> {
        if signed.payload.len() > MAX_TEXT_MSG_BYTES {
            return Err(Error::Protocol("message is too large".into()));
        }
        let sig_bytes: [u8; 64] = signed
            .signature
            .as_slice()
            .try_into()
            .map_err(|_| Error::Crypto("signature must be 64 bytes".into()))?;
        let p = proto::MsgPayload::decode(signed.payload.as_slice())?;
        let author = DeviceId::from_slice(&p.author)
            .map_err(|_| Error::Protocol("message author must be 32 bytes".into()))?;
        let circle = CircleId::from_slice(&p.circle_id)?;
        if p.stamp == 0 || i64::try_from(p.stamp).is_err() {
            return Err(Error::Protocol("message stamp is out of range".into()));
        }
        let recipients = recipients_from(&p.recipients, &author)
            .ok_or_else(|| Error::Protocol("malformed recipient list".into()))?;
        let is_text = matches!(p.body, Some(Body::Text(_)));
        if !is_text && signed.payload.len() > MAX_MSG_BYTES {
            return Err(Error::Protocol("message is too large".into()));
        }
        let key = author
            .to_public()
            .map_err(|_| Error::Crypto("message author is not a valid key".into()))?;
        key.verify(
            &signing_input(&signed.payload),
            &Signature::from_bytes(&sig_bytes),
        )
        .map_err(|_| Error::Crypto("message signature does not verify".into()))?;
        Ok(Msg {
            circle,
            author,
            stamp: p.stamp,
            recipients,
            to_all: p.to_all,
            // A text over 1 MiB, a file entry with a field over its limit or
            // without a content hash, a malformed retraction: the message
            // is malformed (rule 1), not merely unknown.
            body: MsgBody::from_proto(p.body)
                .ok_or_else(|| Error::Protocol("message body breaks a limit".into()))?,
            payload: signed.payload.clone(),
            signature: signed.signature.clone(),
        })
    }

    /// Rebuilds a message from database columns (no signature check).
    pub fn from_stored(payload: Vec<u8>, signature: Vec<u8>) -> Result<Msg> {
        let corrupt = |what: &str| Error::Storage(format!("corrupt stored message: {what}"));
        let p = proto::MsgPayload::decode(payload.as_slice()).map_err(|_| corrupt("payload"))?;
        let author = DeviceId::from_slice(&p.author).map_err(|_| corrupt("author"))?;
        let circle = CircleId::from_slice(&p.circle_id).map_err(|_| corrupt("circle"))?;
        let recipients = p
            .recipients
            .iter()
            .map(|r| DeviceId::from_slice(r))
            .collect::<Result<Vec<_>>>()
            .map_err(|_| corrupt("recipients"))?;
        Ok(Msg {
            circle,
            author,
            stamp: p.stamp,
            recipients,
            to_all: p.to_all,
            body: MsgBody::from_proto(p.body).unwrap_or(MsgBody::Unknown),
            payload,
            signature,
        })
    }

    /// The `(author, stamp)` a payload claims, without any check: used to
    /// answer a message that is refused.
    pub fn peek_id(payload: &[u8]) -> Option<ItemId> {
        let p = proto::MsgPayload::decode(payload).ok()?;
        Some(ItemId::new(DeviceId::from_slice(&p.author).ok()?, p.stamp))
    }

    /// Wire form.
    pub fn to_signed(&self) -> proto::SignedMsg {
        proto::SignedMsg {
            payload: self.payload.clone(),
            signature: self.signature.clone(),
        }
    }

    /// `(author, stamp)`: the identity of the message on every device.
    pub fn id(&self) -> ItemId {
        ItemId::new(self.author, self.stamp)
    }

    /// Database kind code.
    pub fn kind(&self) -> MsgKind {
        self.body.kind()
    }

    /// Approximate wire size, for framing.
    pub fn wire_len(&self) -> usize {
        self.payload.len() + self.signature.len() + 8
    }

    /// The author and the recipients.
    pub fn parties(&self) -> impl Iterator<Item = &DeviceId> {
        std::iter::once(&self.author).chain(self.recipients.iter())
    }

    /// True when `device` is the author or a recipient.
    pub fn involves(&self, device: &DeviceId) -> bool {
        self.author == *device || self.recipients.binary_search(device).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(n: usize) -> Vec<DeviceId> {
        let mut v: Vec<DeviceId> = (0..n)
            .map(|_| DeviceId::from(SecretKey::generate().public()))
            .collect();
        v.sort();
        v
    }

    fn text(sk: &SecretKey, to: Vec<DeviceId>, s: &str) -> Msg {
        Msg::create(
            sk,
            CircleId::from_bytes([1; 16]),
            7 << 16,
            to,
            false,
            MsgBody::Text { text: s.into() },
        )
        .unwrap()
    }

    /// Signs a payload by hand (what a device that does not follow the
    /// rules can send).
    fn forge(sk: &SecretKey, p: proto::MsgPayload) -> proto::SignedMsg {
        let payload = p.encode_to_vec();
        let signature = sk.sign(&signing_input(&payload)).to_bytes().to_vec();
        proto::SignedMsg { payload, signature }
    }

    fn payload(sk: &SecretKey, recipients: Vec<Vec<u8>>, body: Option<Body>) -> proto::MsgPayload {
        proto::MsgPayload {
            circle_id: vec![1; 16],
            author: sk.public().as_bytes().to_vec(),
            stamp: 5,
            recipients,
            to_all: false,
            body,
        }
    }

    #[test]
    fn sign_and_verify_roundtrip() {
        let sk = SecretKey::generate();
        let to = ids(3);
        let msg = text(&sk, to.clone(), "hello");
        let back = Msg::verify(&msg.to_signed()).unwrap();
        assert_eq!(back, msg);
        assert_eq!(back.recipients, to);
        assert_eq!(back.id(), ItemId::new(DeviceId::from(sk.public()), 7 << 16));
        assert_eq!(
            Msg::from_stored(msg.payload.clone(), msg.signature.clone()).unwrap(),
            msg
        );
        assert_eq!(Msg::peek_id(&msg.payload), Some(msg.id()));
        assert!(back.involves(&to[1]) && back.involves(&msg.author));
        assert!(!back.involves(&ids(1)[0]));
    }

    #[test]
    fn all_bodies_roundtrip() {
        let sk = SecretKey::generate();
        let to = ids(2);
        for body in [
            MsgBody::Text { text: "t".into() },
            MsgBody::File {
                name: "a.txt".into(),
                size: 9,
                mime: "text/plain".into(),
                batch_id: Some(vec![1, 2]),
                rel_path: Some("d/a.txt".into()),
                blake3: [5; 32],
            },
            MsgBody::Retract {
                target: ItemId::new(to[0], 99),
            },
        ] {
            let msg =
                Msg::create(&sk, CircleId::random(), 3, to.clone(), true, body.clone()).unwrap();
            let back = Msg::verify(&msg.to_signed()).unwrap();
            assert_eq!(back.body, body);
            assert!(back.to_all);
        }
    }

    #[test]
    fn signature_is_domain_separated_and_tampering_is_found() {
        let sk = SecretKey::generate();
        let msg = text(&sk, ids(1), "x");
        // A signature over the bare payload does not verify.
        let bare = proto::SignedMsg {
            payload: msg.payload.clone(),
            signature: sk.sign(&msg.payload).to_bytes().to_vec(),
        };
        assert!(matches!(Msg::verify(&bare), Err(Error::Crypto(_))));
        // Nor does an operation signature over the same bytes.
        let mut op_input = crate::op::OP_DOMAIN.to_vec();
        op_input.extend_from_slice(&msg.payload);
        let as_op = proto::SignedMsg {
            payload: msg.payload.clone(),
            signature: sk.sign(&op_input).to_bytes().to_vec(),
        };
        assert!(matches!(Msg::verify(&as_op), Err(Error::Crypto(_))));
        let mut flipped = msg.to_signed();
        let last = flipped.payload.len() - 1;
        flipped.payload[last] ^= 1;
        assert!(Msg::verify(&flipped).is_err());
        // Somebody else cannot sign in the author's name.
        let attacker = SecretKey::generate();
        let mut p = payload(&attacker, vec![ids(1)[0].as_bytes().to_vec()], None);
        p.author = sk.public().as_bytes().to_vec();
        assert!(matches!(
            Msg::verify(&forge(&attacker, p)),
            Err(Error::Crypto(_))
        ));
    }

    /// Step 1 of the receiving rules: the recipient list is 1 to 64 other
    /// devices, ascending, without duplicates.
    #[test]
    fn malformed_recipient_lists_are_refused() {
        let sk = SecretKey::generate();
        let me = DeviceId::from(sk.public());
        let to = ids(65);
        let raw = |v: &[DeviceId]| v.iter().map(|d| d.as_bytes().to_vec()).collect::<Vec<_>>();
        let text = Some(Body::Text(proto::TextBody { text: "x".into() }));
        let ok = |list: Vec<Vec<u8>>| Msg::verify(&forge(&sk, payload(&sk, list, text.clone())));
        assert!(ok(raw(&to[..64])).is_ok());
        assert!(ok(Vec::new()).is_err(), "empty");
        assert!(ok(raw(&to)).is_err(), "65");
        assert!(ok(raw(&[to[1], to[0]])).is_err(), "not ascending");
        assert!(ok(raw(&[to[0], to[0]])).is_err(), "duplicate");
        let mut with_me = vec![to[0], me];
        with_me.sort();
        assert!(ok(raw(&with_me)).is_err(), "the author");
        assert!(ok(vec![vec![1; 5]]).is_err(), "not an id");
        // Creating one locally checks the same.
        let circle = CircleId::random();
        let body = MsgBody::Text { text: "x".into() };
        assert!(Msg::create(&sk, circle, 1, Vec::new(), false, body.clone()).is_err());
        assert!(Msg::create(&sk, circle, 1, to.clone(), false, body.clone()).is_err());
        assert!(Msg::create(&sk, circle, 1, vec![to[1], to[0]], false, body).is_err());
    }

    #[test]
    fn size_limits_apply_per_kind() {
        let sk = SecretKey::generate();
        let to = ids(1);
        let raw = vec![to[0].as_bytes().to_vec()];
        // A text of 1 MiB is fine.
        let big = MsgBody::Text {
            text: "x".repeat(MAX_TEXT_BYTES),
        };
        let msg = Msg::create(&sk, CircleId::random(), 1, to.clone(), false, big).unwrap();
        assert!(Msg::verify(&msg.to_signed()).is_ok());
        let too_big = MsgBody::Text {
            text: "x".repeat(MAX_TEXT_BYTES + 1),
        };
        assert!(matches!(
            Msg::create(&sk, CircleId::random(), 1, to.clone(), false, too_big),
            Err(Error::TooLarge(_))
        ));
        // Anything else is limited to 64 KiB.
        let mut p = payload(&sk, raw.clone(), None);
        p.circle_id = vec![1; 16];
        let mut signed = forge(&sk, p);
        assert!(Msg::verify(&signed).is_ok(), "an empty body is fine");
        let file = Body::File(proto::FileBody {
            name: "n".repeat(MAX_MSG_BYTES),
            size: 1,
            mime: String::new(),
            batch_id: Vec::new(),
            rel_path: String::new(),
            blake3: vec![1; 32],
        });
        signed = forge(&sk, payload(&sk, raw.clone(), Some(file)));
        assert!(matches!(Msg::verify(&signed), Err(Error::Protocol(_))));
        // A body over a field limit (or without a content hash) makes the
        // message malformed: refused (review finding M1).
        let nameless = Body::File(proto::FileBody {
            name: "a".into(),
            size: 1,
            mime: String::new(),
            batch_id: Vec::new(),
            rel_path: String::new(),
            blake3: Vec::new(),
        });
        assert!(matches!(
            Msg::verify(&forge(&sk, payload(&sk, raw.clone(), Some(nameless)))),
            Err(Error::Protocol(_))
        ));
        // A text over 1 MiB (but under the payload limit): malformed too.
        let long = Body::Text(proto::TextBody {
            text: "x".repeat(MAX_TEXT_BYTES + 1),
        });
        assert!(matches!(
            Msg::verify(&forge(&sk, payload(&sk, raw.clone(), Some(long)))),
            Err(Error::Protocol(_))
        ));
        // An empty text, an over-long file name, a retraction without a
        // valid target: malformed.
        for bad in [
            Body::Text(proto::TextBody {
                text: String::new(),
            }),
            Body::File(proto::FileBody {
                name: "n".repeat(MAX_NAME_BYTES + 1),
                size: 1,
                mime: String::new(),
                batch_id: Vec::new(),
                rel_path: String::new(),
                blake3: vec![1; 32],
            }),
            Body::Retract(proto::RetractBody {
                target_author: vec![1; 5],
                target_stamp: 1,
            }),
        ] {
            assert!(Msg::verify(&forge(&sk, payload(&sk, raw.clone(), Some(bad)))).is_err());
        }
        // A body of a kind this version does not know (here: none at all)
        // is valid and `Unknown`.
        let unknown = Msg::verify(&forge(&sk, payload(&sk, raw, None))).unwrap();
        assert_eq!(unknown.body, MsgBody::Unknown);
    }
}
