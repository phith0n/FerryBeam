//! What travels on one Bluetooth link (`docs/ble-design.md` 3.2, 3.3,
//! version 2): chunk framing, the encrypted channel and the handshake that
//! tells which device is on the other end. Pure code without I/O;
//! [`crate::ble_mgr`] drives it.
//!
//! Every chunk starts with a type byte. A message starts with a first chunk
//! `[type, len_hi, len_lo, ...]` carrying its total length, followed by as
//! many `[0x02, ...]` continuation chunks as needed. A link never
//! interleaves two messages. Only `HELLO` is in the clear; everything after
//! it travels in `SEALED` messages.
//!
//! Primitives (none implemented here): X25519 and the Ed25519 to X25519
//! conversion from `curve25519-dalek` / `ed25519-dalek` (as in
//! `envelope.rs`), BLAKE3 in its key derivation mode (`derive_key`, used as
//! the KDF) and its keyed mode (`keyed_hash`, used as the MAC), and
//! ChaCha20-Poly1305.

use std::collections::HashSet;

use chacha20poly1305::{
    aead::{Aead, KeyInit, Payload},
    ChaCha20Poly1305, Key, Nonce,
};
use curve25519_dalek::montgomery::MontgomeryPoint;
use iroh::SecretKey;
use zeroize::Zeroizing;

use crate::types::DeviceId;

/// `HELLO`, in the clear: version (1 byte), ephemeral X25519 key (32), the
/// sender's `max_chunk` for this link (2, big endian).
pub(crate) const T_HELLO: u8 = 0x10;
/// `SEALED`: `[counter, 8 bytes big endian][ChaCha20-Poly1305 of
/// (inner type ‖ content)]`.
pub(crate) const T_SEALED: u8 = 0x20;
/// Continuation of whatever message the last first chunk began.
pub(crate) const T_CONT: u8 = 0x02;

/// Inner types (inside `SEALED`).
/// A QUIC packet.
pub(crate) const I_PACKET: u8 = 0x01;
/// `AUTH`: 16-byte tags (see [`Handshake::auth_content`]).
pub(crate) const I_AUTH: u8 = 0x11;
/// `INTRO`: the 32-byte device id of a device being paired.
pub(crate) const I_INTRO: u8 = 0x12;
/// `PING`: `[number 4][messages sealed on this link before it 8]`;
/// answered with `PONG` (link liveness, see `ble_mgr`).
pub(crate) const I_PING: u8 = 0x13;
/// `PONG`: `[number of the PING 4][messages opened on this link so far 8]`.
pub(crate) const I_PONG: u8 = 0x14;

/// Version in `HELLO`. A link whose other end speaks another version is
/// never recognized (and is dropped after the timeout).
pub(crate) const VERSION: u8 = 2;
/// Length of a `HELLO`.
const HELLO_LEN: usize = 1 + 32 + 2;
/// Bytes of the first chunk taken by the type and the length.
const FIRST_HEADER: usize = 3;
const COUNTER_LEN: usize = 8;
const AEAD_TAG_LEN: usize = 16;
/// What a `SEALED` message adds to its content: counter, inner type, AEAD
/// tag.
pub(crate) const SEAL_OVERHEAD: usize = COUNTER_LEN + 1 + AEAD_TAG_LEN;

/// Length of an `AUTH` tag.
pub(crate) const TAG_LEN: usize = 16;
/// `AUTH` carries at least this many tags, then multiples of it ...
const TAGS_STEP: usize = 8;
/// ... and at most this many.
pub(crate) const MAX_TAGS: usize = 64;
/// Tags kept per link from the other side's `AUTH`s.
const MAX_PEER_TAGS: usize = 4 * MAX_TAGS;

// Contexts of the key derivations: one per purpose, never reused.
const CTX_TRANSCRIPT: &str = "ferrybeam ble link v2 transcript";
const CTX_KEY_C2P: &str = "ferrybeam ble link v2 key central-to-peripheral";
const CTX_KEY_P2C: &str = "ferrybeam ble link v2 key peripheral-to-central";
const CTX_STATIC: &str = "ferrybeam ble link v2 static pair key";
const CTX_TICKET: &str = "ferrybeam ble link v2 pairing ticket key";
const MAC_AUTH: &[u8] = b"auth";
/// Ticket tags sent by the host, and by the joiner: separate domains, so a
/// tag can never be taken for one sent the other way.
const MAC_TICKET_HOST: &[u8] = b"ticket from host";
const MAC_TICKET_JOINER: &[u8] = b"ticket from joiner";
const ROLE_CENTRAL: u8 = 1;
const ROLE_PERIPHERAL: u8 = 2;

/// Cuts one message into chunks of at most `max_chunk` bytes. `body` must
/// be shorter than 64 KiB and `max_chunk` at least 4.
pub(crate) fn split(kind: u8, body: &[u8], max_chunk: usize) -> Vec<Vec<u8>> {
    debug_assert!(body.len() <= u16::MAX as usize && max_chunk > FIRST_HEADER);
    let len = (body.len() as u16).to_be_bytes();
    let first = body.len().min(max_chunk - FIRST_HEADER);
    let mut out = Vec::with_capacity(1 + (body.len() - first).div_ceil(max_chunk - 1));
    let mut chunk = Vec::with_capacity(FIRST_HEADER + first);
    chunk.push(kind);
    chunk.extend_from_slice(&len);
    chunk.extend_from_slice(&body[..first]);
    out.push(chunk);
    for part in body[first..].chunks(max_chunk - 1) {
        let mut chunk = Vec::with_capacity(1 + part.len());
        chunk.push(T_CONT);
        chunk.extend_from_slice(part);
        out.push(chunk);
    }
    out
}

/// Puts the chunks of one link back together into messages.
#[derive(Debug, Default)]
pub(crate) struct Reassembler {
    /// The message being collected: its type, total length, bytes so far.
    cur: Option<(u8, usize, Vec<u8>)>,
}

impl Reassembler {
    /// Takes the next chunk. Returns a message once it is complete. Broken
    /// input (a continuation without a first chunk, more bytes than
    /// announced, a new first chunk before the last message was complete)
    /// drops the message in progress; the link goes on with the next first
    /// chunk. Chunks of unknown types are ignored.
    pub fn push(&mut self, chunk: &[u8]) -> Option<(u8, Vec<u8>)> {
        let (&kind, rest) = chunk.split_first()?;
        match kind {
            T_CONT => {
                let (_, total, buf) = self.cur.as_mut()?;
                if buf.len() + rest.len() > *total {
                    self.cur = None;
                    return None;
                }
                buf.extend_from_slice(rest);
                if buf.len() == *total {
                    let (kind, _, buf) = self.cur.take()?;
                    return Some((kind, buf));
                }
                None
            }
            T_HELLO | T_SEALED => {
                self.cur = None;
                if rest.len() < 2 {
                    return None;
                }
                let total = u16::from_be_bytes([rest[0], rest[1]]) as usize;
                let part = &rest[2..];
                if part.len() > total {
                    return None;
                }
                if part.len() == total {
                    return Some((kind, part.to_vec()));
                }
                let mut buf = Vec::with_capacity(total);
                buf.extend_from_slice(part);
                self.cur = Some((kind, total, buf));
                None
            }
            // Unknown: ignored. Whatever continuation chunks may follow it
            // belong to nothing that was started here.
            _ => {
                self.cur = None;
                None
            }
        }
    }
}

fn x25519(scalar: &[u8; 32], point: &[u8; 32]) -> Option<Zeroizing<[u8; 32]>> {
    let shared = Zeroizing::new(MontgomeryPoint(*point).mul_clamped(*scalar).to_bytes());
    // A low order point gives an all-zero result: refused.
    (!shared.iter().all(|b| *b == 0)).then_some(shared)
}

/// The key this device shares with `peer` alone: X25519 of their device
/// keys (Ed25519 converted to X25519, as in `envelope.rs`), bound to both
/// ids. Both sides compute the same value. `None` for an id that is no
/// valid key.
pub(crate) fn static_key(secret: &SecretKey, peer: &DeviceId) -> Option<Zeroizing<[u8; 32]>> {
    let me = DeviceId::from(secret.public());
    let peer_point = peer.to_public().ok()?.as_verifying_key().to_montgomery();
    let scalar = Zeroizing::new(secret.as_signing_key().to_scalar_bytes());
    let shared = x25519(&scalar, &peer_point.to_bytes())?;
    let (lo, hi) = if me.as_bytes() <= peer.as_bytes() {
        (me, *peer)
    } else {
        (*peer, me)
    };
    let mut material = Zeroizing::new([0u8; 96]);
    material[..32].copy_from_slice(shared.as_slice());
    material[32..64].copy_from_slice(lo.as_bytes());
    material[64..].copy_from_slice(hi.as_bytes());
    Some(Zeroizing::new(blake3::derive_key(
        CTX_STATIC,
        material.as_slice(),
    )))
}

/// The key of a pairing ticket on links (never used for anything else; the
/// pairing protocol compares the secret itself).
pub(crate) fn ticket_key(secret: &[u8]) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(blake3::derive_key(CTX_TICKET, secret))
}

fn role(central: bool) -> u8 {
    if central {
        ROLE_CENTRAL
    } else {
        ROLE_PERIPHERAL
    }
}

fn mac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; TAG_LEN] {
    let mut h = blake3::Hasher::new_keyed(key);
    for part in parts {
        h.update(part);
    }
    let full = h.finalize();
    let mut tag = [0u8; TAG_LEN];
    tag.copy_from_slice(&full.as_bytes()[..TAG_LEN]);
    tag
}

/// The tag `sender`, in role `central` on a link with transcript `th`,
/// sends to prove it shares the static key `key` with the other side. The
/// sender's id is in it: both sides of a pair share `key`, so without it a
/// device's own tag, carried to another link, would pass for the other
/// device's.
pub(crate) fn auth_tag(
    key: &[u8; 32],
    th: &[u8; 32],
    central: bool,
    sender: &DeviceId,
) -> [u8; TAG_LEN] {
    mac(key, &[MAC_AUTH, th, &[role(central)], sender.as_bytes()])
}

/// The tag a holder of a pairing ticket sends (see [`ticket_key`]): the
/// host's (`from_host`) and the joiner's are of different domains.
pub(crate) fn ticket_tag(
    key: &[u8; 32],
    th: &[u8; 32],
    central: bool,
    from_host: bool,
) -> [u8; TAG_LEN] {
    let label = if from_host {
        MAC_TICKET_HOST
    } else {
        MAC_TICKET_JOINER
    };
    mac(key, &[label, th, &[role(central)]])
}

/// The ephemeral key in a `HELLO` (to refuse one of this device's own).
pub(crate) fn hello_ephemeral(body: &[u8]) -> Option<[u8; 32]> {
    (body.len() == HELLO_LEN).then(|| body[1..33].try_into().ok())?
}

/// How the device on the other end of a link was recognized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recognized {
    /// It is one of the candidates (members, the host of a join).
    Candidate,
    /// It introduced itself while this device had a pairing ticket out.
    Intro,
}

/// Keys of one link after the `HELLO`s.
struct Keys {
    th: [u8; 32],
    send: ChaCha20Poly1305,
    recv: ChaCha20Poly1305,
}

/// What a device knows to recognize the other end of a link.
pub(crate) struct Recognizer<'a> {
    pub me: DeviceId,
    pub secret: &'a SecretKey,
    /// Members (and the host of a join under way) with their static keys.
    pub candidates: &'a [(DeviceId, Zeroizing<[u8; 32]>)],
    /// The join under way: its host and the ticket key.
    pub join: Option<(DeviceId, &'a [u8; 32])>,
    /// Keys of this device's pairing tickets that have not expired.
    pub tickets: &'a [Zeroizing<[u8; 32]>],
}

/// One link, from this device's side: the handshake (3.3) and the channel
/// it sets up.
pub(crate) struct Handshake {
    central: bool,
    eph_secret: Zeroizing<[u8; 32]>,
    eph_public: [u8; 32],
    keys: Option<Keys>,
    send_counter: u64,
    recv_counter: Option<u64>,
    /// Messages opened on this link.
    opened: u64,
    peer_tags: Vec<[u8; TAG_LEN]>,
    intro: Option<DeviceId>,
    /// The device on the other end, once recognized.
    pub device: Option<(DeviceId, Recognized)>,
    /// `INTRO` was queued already.
    pub intro_sent: bool,
}

impl std::fmt::Debug for Handshake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Handshake")
            .field("central", &self.central)
            .field("keyed", &self.keys.is_some())
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

impl Handshake {
    /// Starts a handshake with a fresh ephemeral key; returns it with the
    /// body of this side's `HELLO`, which carries `max_chunk`, the largest
    /// chunk the platform reported for this link.
    pub fn new(central: bool, max_chunk: u16) -> (Self, Vec<u8>) {
        let eph_secret = Zeroizing::new(rand::random::<[u8; 32]>());
        let eph_public = MontgomeryPoint::mul_base_clamped(*eph_secret).to_bytes();
        let mut hello = Vec::with_capacity(HELLO_LEN);
        hello.push(VERSION);
        hello.extend_from_slice(&eph_public);
        hello.extend_from_slice(&max_chunk.to_be_bytes());
        (
            Self {
                central,
                eph_secret,
                eph_public,
                keys: None,
                send_counter: 0,
                recv_counter: None,
                opened: 0,
                peer_tags: Vec::new(),
                intro: None,
                device: None,
                intro_sent: false,
            },
            hello,
        )
    }

    /// The other side's `HELLO`: derives the keys of the link and returns
    /// the `max_chunk` the other side reported. `None` for a repeated or
    /// malformed hello, another version, or a key that gives no usable
    /// shared secret.
    pub fn on_hello(&mut self, body: &[u8]) -> Option<u16> {
        if self.keys.is_some() || body.len() != HELLO_LEN || body[0] != VERSION {
            return None;
        }
        let peer: [u8; 32] = body[1..33].try_into().ok()?;
        let max_chunk = u16::from_be_bytes([body[33], body[34]]);
        let shared = x25519(&self.eph_secret, &peer)?;
        let (c, p) = if self.central {
            (self.eph_public, peer)
        } else {
            (peer, self.eph_public)
        };
        let th = blake3::derive_key(CTX_TRANSCRIPT, &[c, p].concat());
        let mut material = Zeroizing::new([0u8; 64]);
        material[..32].copy_from_slice(shared.as_slice());
        material[32..].copy_from_slice(&th);
        let c2p = Zeroizing::new(blake3::derive_key(CTX_KEY_C2P, material.as_slice()));
        let p2c = Zeroizing::new(blake3::derive_key(CTX_KEY_P2C, material.as_slice()));
        let (send, recv) = if self.central { (c2p, p2c) } else { (p2c, c2p) };
        self.keys = Some(Keys {
            th,
            send: ChaCha20Poly1305::new(Key::from_slice(send.as_slice())),
            recv: ChaCha20Poly1305::new(Key::from_slice(recv.as_slice())),
        });
        Some(max_chunk)
    }

    /// This side's ephemeral public key.
    pub fn ephemeral(&self) -> [u8; 32] {
        self.eph_public
    }

    /// Messages sealed on this link so far.
    pub fn sealed(&self) -> u64 {
        self.send_counter
    }

    /// Messages opened on this link so far.
    pub fn opened(&self) -> u64 {
        self.opened
    }

    /// Whether the keys of the link are there (the `HELLO`s crossed).
    pub fn keyed(&self) -> bool {
        self.keys.is_some()
    }

    /// The body of a `SEALED` message carrying `content` as `inner`. `None`
    /// before the keys are there.
    pub fn seal(&mut self, inner: u8, content: &[u8]) -> Option<Vec<u8>> {
        let keys = self.keys.as_ref()?;
        let counter = self.send_counter;
        self.send_counter = self.send_counter.checked_add(1)?;
        let mut plain = Zeroizing::new(Vec::with_capacity(1 + content.len()));
        plain.push(inner);
        plain.extend_from_slice(content);
        let ct = keys
            .send
            .encrypt(
                &nonce(counter),
                Payload {
                    msg: plain.as_slice(),
                    aad: &keys.th,
                },
            )
            .ok()?;
        let mut out = Vec::with_capacity(COUNTER_LEN + ct.len());
        out.extend_from_slice(&counter.to_be_bytes());
        out.extend_from_slice(&ct);
        Some(out)
    }

    /// Opens a `SEALED` message: its inner type and content. `None` for
    /// anything that does not decrypt, and for a counter not larger than
    /// every one seen before (replayed or out of order).
    pub fn open(&mut self, body: &[u8]) -> Option<(u8, Vec<u8>)> {
        let keys = self.keys.as_ref()?;
        if body.len() < COUNTER_LEN + 1 + AEAD_TAG_LEN {
            return None;
        }
        let counter = u64::from_be_bytes(body[..COUNTER_LEN].try_into().ok()?);
        if self.recv_counter.is_some_and(|seen| counter <= seen) {
            return None;
        }
        let mut plain = keys
            .recv
            .decrypt(
                &nonce(counter),
                Payload {
                    msg: &body[COUNTER_LEN..],
                    aad: &keys.th,
                },
            )
            .ok()?;
        self.recv_counter = Some(counter);
        self.opened += 1;
        if plain.is_empty() {
            return None;
        }
        let inner = plain.remove(0);
        Some((inner, plain))
    }

    /// The content of this side's (`me`) `AUTH`: one tag per candidate
    /// (static key), per ticket of this device (`host_tickets`, host
    /// domain) and for the ticket of the join under way (`join_ticket`,
    /// joiner domain), filled up with random tags to at least 8 and then a
    /// multiple of 8, at most 64, in random order. Beyond 64 the ticket
    /// tags come first, then the candidates in the order given.
    pub fn auth_content(
        &self,
        me: &DeviceId,
        statics: &[&[u8; 32]],
        host_tickets: &[&[u8; 32]],
        join_ticket: Option<&[u8; 32]>,
    ) -> Option<Vec<u8>> {
        let th = &self.keys.as_ref()?.th;
        let mut tags: Vec<[u8; TAG_LEN]> = host_tickets
            .iter()
            .map(|k| ticket_tag(k, th, self.central, true))
            .chain(join_ticket.map(|k| ticket_tag(k, th, self.central, false)))
            .chain(statics.iter().map(|k| auth_tag(k, th, self.central, me)))
            .take(MAX_TAGS)
            .collect();
        let want = tags.len().max(1).div_ceil(TAGS_STEP) * TAGS_STEP;
        while tags.len() < want.min(MAX_TAGS) {
            tags.push(rand::random());
        }
        use rand::seq::SliceRandom;
        tags.shuffle(&mut rand::rng());
        Some(tags.concat())
    }

    /// The other side's `AUTH` (checked by [`Handshake::recognize`]).
    pub fn on_auth(&mut self, content: &[u8]) {
        if !content.len().is_multiple_of(TAG_LEN) || content.len() > MAX_TAGS * TAG_LEN {
            return;
        }
        let known: HashSet<[u8; TAG_LEN]> = self.peer_tags.iter().copied().collect();
        for tag in content.as_chunks::<TAG_LEN>().0 {
            if !known.contains(tag) {
                self.peer_tags.push(*tag);
            }
        }
        if self.peer_tags.len() > MAX_PEER_TAGS {
            let excess = self.peer_tags.len() - MAX_PEER_TAGS;
            self.peer_tags.drain(..excess);
        }
    }

    /// The other side's `INTRO` (accepted by [`Handshake::recognize`] only
    /// while a ticket is out, see there).
    pub fn on_intro(&mut self, content: &[u8]) {
        if self.intro.is_some() {
            return;
        }
        if let Ok(device) = DeviceId::from_slice(content) {
            self.intro = Some(device);
        }
    }

    /// Whether the other side showed the joiner-domain tag of one of
    /// `tickets` (this device's live tickets): a device pairing with this
    /// one, not a stranger.
    pub fn shows_ticket(&self, tickets: &[Zeroizing<[u8; 32]>]) -> bool {
        let Some(keys) = self.keys.as_ref() else {
            return false;
        };
        tickets
            .iter()
            .any(|k| self.peer_sent(&ticket_tag(k, &keys.th, !self.central, false)))
    }

    /// Whether the other side sent anything to recognize it by.
    pub fn has_auth(&self) -> bool {
        !self.peer_tags.is_empty()
    }

    fn peer_sent(&self, tag: &[u8; TAG_LEN]) -> bool {
        // Constant time per comparison; which tag matched is not secret
        // from the other side anyway.
        self.peer_tags
            .iter()
            .fold(false, |found, t| found | ct_eq(t, tag))
    }

    /// Tries to tell who is on the other end:
    /// - a candidate whose tag (with the static key it shares with this
    ///   device, for the other side's role and the candidate as sender) the
    ///   other side sent;
    /// - the host of the join under way, when the other side sent the
    ///   ticket's host-domain tag for its role;
    /// - a device that introduced itself, when the other side sent the
    ///   joiner-domain tag of one of this device's live tickets *and* the
    ///   static-key tag for the id it introduced itself with.
    pub fn recognize(&mut self, r: &Recognizer<'_>) -> Option<(DeviceId, Recognized)> {
        if self.device.is_some() {
            return self.device;
        }
        let th = self.keys.as_ref()?.th;
        let theirs = !self.central;
        let mut found = r
            .candidates
            .iter()
            .filter(|(d, _)| *d != r.me)
            .find(|(d, k)| self.peer_sent(&auth_tag(k, &th, theirs, d)))
            .map(|(d, _)| (*d, Recognized::Candidate));
        if found.is_none() {
            if let Some((host, key)) = r.join {
                if host != r.me && self.peer_sent(&ticket_tag(key, &th, theirs, true)) {
                    found = Some((host, Recognized::Candidate));
                }
            }
        }
        if found.is_none() {
            // Only tickets that are live right now count.
            let holds_ticket = r
                .tickets
                .iter()
                .any(|k| self.peer_sent(&ticket_tag(k, &th, theirs, false)));
            if let Some(device) = self.intro.filter(|d| *d != r.me && holds_ticket) {
                if let Some(key) = static_key(r.secret, &device) {
                    if self.peer_sent(&auth_tag(&key, &th, theirs, &device)) {
                        found = Some((device, Recognized::Intro));
                    }
                }
            }
        }
        self.device = found;
        found
    }
}

fn nonce(counter: u64) -> Nonce {
    let mut n = [0u8; 12];
    n[4..].copy_from_slice(&counter.to_be_bytes());
    *Nonce::from_slice(&n)
}

fn ct_eq(a: &[u8; TAG_LEN], b: &[u8; TAG_LEN]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(s: &SecretKey) -> DeviceId {
        DeviceId::from(s.public())
    }

    fn reassemble(r: &mut Reassembler, chunks: &[Vec<u8>]) -> Vec<(u8, Vec<u8>)> {
        chunks.iter().filter_map(|c| r.push(c)).collect()
    }

    #[test]
    fn messages_survive_splitting_at_every_chunk_size() {
        let body: Vec<u8> = (0..1500u32).map(|i| (i * 7) as u8).collect();
        for max in [20usize, 21, 185, 244, 509] {
            let chunks = split(T_SEALED, &body, max);
            assert!(chunks.iter().all(|c| c.len() <= max));
            let mut r = Reassembler::default();
            assert_eq!(reassemble(&mut r, &chunks), vec![(T_SEALED, body.clone())]);
        }
        let mut r = Reassembler::default();
        assert_eq!(
            r.push(&split(T_HELLO, &[9; 5], 20)[0]),
            Some((T_HELLO, vec![9; 5]))
        );
        assert_eq!(
            r.push(&split(T_SEALED, &[], 20)[0]),
            Some((T_SEALED, vec![]))
        );
    }

    #[test]
    fn broken_input_drops_one_message_and_the_next_one_arrives() {
        let a: Vec<u8> = vec![1; 300];
        let b: Vec<u8> = vec![2; 300];
        let ca = split(T_SEALED, &a, 100);
        let cb = split(T_SEALED, &b, 100);
        let mut r = Reassembler::default();

        // Truncated: the first message loses its last chunk; the next one
        // starts and arrives whole.
        let mut seq = ca[..ca.len() - 1].to_vec();
        seq.extend(cb.clone());
        assert_eq!(reassemble(&mut r, &seq), vec![(T_SEALED, b.clone())]);

        // Out of order: a continuation before its first chunk is dropped,
        // and so is the message whose chunks came in the wrong order.
        let seq = vec![ca[1].clone(), ca[0].clone(), ca[2].clone(), ca[1].clone()];
        assert_eq!(reassemble(&mut r, &seq), vec![]);
        assert_eq!(reassemble(&mut r, &cb), vec![(T_SEALED, b.clone())]);

        // More bytes than announced.
        let mut long = ca.clone();
        long.insert(2, ca[1].clone());
        assert_eq!(reassemble(&mut r, &long), vec![]);
        assert_eq!(reassemble(&mut r, &ca), vec![(T_SEALED, a.clone())]);

        // A first chunk whose own part is longer than the total.
        assert_eq!(r.push(&[T_SEALED, 0, 1, 7, 7]), None);
        assert_eq!(r.push(&[T_SEALED, 0]), None);
        assert_eq!(r.push(&[]), None);

        // Unknown types are ignored; they also end a message in progress.
        let mut seq = vec![ca[0].clone(), vec![0x7f, 1, 2, 3]];
        seq.extend(ca[1..].iter().cloned());
        assert_eq!(reassemble(&mut r, &seq), vec![]);
        let mut seq = vec![vec![0x30, 0, 2, 1, 1]];
        seq.extend(cb.iter().cloned());
        assert_eq!(reassemble(&mut r, &seq), vec![(T_SEALED, b)]);
    }

    /// One device in a test: its key and what it knows.
    struct Dev {
        secret: SecretKey,
        candidates: Vec<(DeviceId, Zeroizing<[u8; 32]>)>,
        join: Option<(DeviceId, Zeroizing<[u8; 32]>)>,
        tickets: Vec<Zeroizing<[u8; 32]>>,
    }

    impl Dev {
        fn new() -> Self {
            Self {
                secret: SecretKey::generate(),
                candidates: Vec::new(),
                join: None,
                tickets: Vec::new(),
            }
        }

        fn knows(mut self, other: &SecretKey) -> Self {
            let k = static_key(&self.secret, &id(other)).unwrap();
            self.candidates.push((id(other), k));
            self
        }

        fn recognizer(&self) -> Recognizer<'_> {
            Recognizer {
                me: id(&self.secret),
                secret: &self.secret,
                candidates: &self.candidates,
                join: self.join.as_ref().map(|(h, k)| (*h, &**k)),
                tickets: &self.tickets,
            }
        }

        fn auth(&self, hs: &Handshake) -> Vec<u8> {
            let statics: Vec<&[u8; 32]> = self.candidates.iter().map(|(_, k)| &**k).collect();
            let tickets: Vec<&[u8; 32]> = self.tickets.iter().map(|k| &**k).collect();
            hs.auth_content(
                &id(&self.secret),
                &statics,
                &tickets,
                self.join.as_ref().map(|(_, k)| &**k),
            )
            .unwrap()
        }
    }

    /// The keys of a link between `a` (central) and `b`, with the HELLOs
    /// crossed (`mitm`: someone swaps in an ephemeral key of its own each
    /// way, like a relay that terminates the handshake).
    fn link(mitm: bool) -> (Handshake, Handshake) {
        let (mut ha, hello_a) = Handshake::new(true, 509);
        let (mut hb, hello_b) = Handshake::new(false, 20);
        if mitm {
            let (_, fake_a) = Handshake::new(true, 509);
            let (_, fake_b) = Handshake::new(false, 20);
            assert!(ha.on_hello(&fake_b).is_some());
            assert!(hb.on_hello(&fake_a).is_some());
        } else {
            // Each side learns the chunk size the other one was told.
            assert_eq!(ha.on_hello(&hello_b), Some(20));
            assert_eq!(hb.on_hello(&hello_a), Some(509));
        }
        // A repeated hello changes nothing.
        assert_eq!(ha.on_hello(&hello_b), None);
        (ha, hb)
    }

    type Seen = Option<(DeviceId, Recognized)>;

    /// Exchanges AUTH (sealed) and lets both sides recognize.
    fn exchange(a: &Dev, ha: &mut Handshake, b: &Dev, hb: &mut Handshake) -> (Seen, Seen) {
        let auth_a = ha.seal(I_AUTH, &a.auth(ha)).unwrap();
        let auth_b = hb.seal(I_AUTH, &b.auth(hb)).unwrap();
        if let Some((I_AUTH, c)) = hb.open(&auth_a) {
            hb.on_auth(&c);
        }
        if let Some((I_AUTH, c)) = ha.open(&auth_b) {
            ha.on_auth(&c);
        }
        (ha.recognize(&a.recognizer()), hb.recognize(&b.recognizer()))
    }

    #[test]
    fn members_recognize_each_other() {
        let (sa, sb, sc) = (
            SecretKey::generate(),
            SecretKey::generate(),
            SecretKey::generate(),
        );
        let a = Dev {
            secret: sa.clone(),
            ..Dev::new()
        }
        .knows(&sc)
        .knows(&sb);
        let b = Dev {
            secret: sb.clone(),
            ..Dev::new()
        }
        .knows(&sa)
        .knows(&sc);
        let (mut ha, mut hb) = link(false);
        let (got_a, got_b) = exchange(&a, &mut ha, &b, &mut hb);
        assert_eq!(got_a, Some((id(&sb), Recognized::Candidate)));
        assert_eq!(got_b, Some((id(&sa), Recognized::Candidate)));
        // The AUTH is padded: 2 real tags travel as 8.
        assert_eq!(a.auth(&ha).len(), 8 * TAG_LEN);
    }

    #[test]
    fn a_new_device_is_recognized_through_the_ticket_and_its_introduction() {
        let (sj, sh) = (SecretKey::generate(), SecretKey::generate());
        let secret = [7u8; 16];
        let joiner = Dev {
            secret: sj.clone(),
            join: Some((id(&sh), ticket_key(&secret))),
            ..Dev::new()
        }
        .knows(&sh);
        let host = Dev {
            secret: sh.clone(),
            tickets: vec![ticket_key(&secret)],
            ..Dev::new()
        };
        let (mut hj, mut hh) = link(false);
        let (got_j, got_h) = exchange(&joiner, &mut hj, &host, &mut hh);
        // The joiner knows the host by the ticket; the host does not know
        // the joiner yet.
        assert_eq!(got_j, Some((id(&sh), Recognized::Candidate)));
        assert_eq!(got_h, None);
        // INTRO (sealed) makes the host recognize it.
        let intro = hj.seal(I_INTRO, id(&sj).as_bytes()).unwrap();
        let (kind, content) = hh.open(&intro).unwrap();
        assert_eq!(kind, I_INTRO);
        hh.on_intro(&content);
        assert_eq!(
            hh.recognize(&host.recognizer()),
            Some((id(&sj), Recognized::Intro))
        );
    }

    #[test]
    fn introductions_need_a_ticket_tag_and_the_key_of_the_claimed_id() {
        let (sj, sh, victim) = (
            SecretKey::generate(),
            SecretKey::generate(),
            SecretKey::generate(),
        );
        let secret = [7u8; 16];
        let host = Dev {
            secret: sh.clone(),
            tickets: vec![ticket_key(&secret)],
            ..Dev::new()
        };
        // Holds the ticket but claims another device's id.
        let liar = Dev {
            secret: sj.clone(),
            join: Some((id(&sh), ticket_key(&secret))),
            ..Dev::new()
        }
        .knows(&sh);
        let (mut hl, mut hh) = link(false);
        exchange(&liar, &mut hl, &host, &mut hh);
        hh.on_intro(id(&victim).as_bytes());
        assert_eq!(hh.recognize(&host.recognizer()), None);
        // It does hold the ticket: not banned as a stranger when it times out.
        assert!(hh.shows_ticket(&host.tickets));

        // Its own id, but without the ticket's tag (it has no ticket).
        let no_ticket = Dev {
            secret: sj.clone(),
            ..Dev::new()
        }
        .knows(&sh);
        let (mut hn, mut hh) = link(false);
        exchange(&no_ticket, &mut hn, &host, &mut hh);
        hh.on_intro(id(&sj).as_bytes());
        assert_eq!(hh.recognize(&host.recognizer()), None);
        assert!(!hh.shows_ticket(&host.tickets));

        // A host without a live ticket accepts no introduction at all.
        let joiner = Dev {
            secret: sj.clone(),
            join: Some((id(&sh), ticket_key(&secret))),
            ..Dev::new()
        }
        .knows(&sh);
        let closed = Dev {
            secret: sh.clone(),
            ..Dev::new()
        };
        let (mut hj, mut hh) = link(false);
        exchange(&joiner, &mut hj, &closed, &mut hh);
        hh.on_intro(id(&sj).as_bytes());
        assert_eq!(hh.recognize(&closed.recognizer()), None);
    }

    #[test]
    fn strangers_learn_nothing_and_are_not_recognized() {
        let (sa, sb, ss) = (
            SecretKey::generate(),
            SecretKey::generate(),
            SecretKey::generate(),
        );
        let a = Dev {
            secret: sa.clone(),
            ..Dev::new()
        }
        .knows(&sb);
        // The stranger knows a's id and tries the only key it could
        // compute with it: the one it would share with a.
        let stranger = Dev {
            secret: ss.clone(),
            ..Dev::new()
        }
        .knows(&sa);
        let (mut hs, mut ha) = link(false);
        let (got_s, got_a) = exchange(&stranger, &mut hs, &a, &mut ha);
        assert_eq!((got_s, got_a), (None, None));
        // Two links give unrelated tags: nothing in them stays the same.
        let first = a.auth(&ha);
        let (_, ha2) = link(false);
        let second = a.auth(&ha2);
        let set =
            |b: &[u8]| -> HashSet<Vec<u8>> { b.chunks(TAG_LEN).map(|c| c.to_vec()).collect() };
        assert!(set(&first).is_disjoint(&set(&second)));
    }

    #[test]
    fn sealed_messages_resist_tampering_replay_and_reordering() {
        let (mut ha, mut hb) = link(false);
        let m1 = ha.seal(I_PING, &[]).unwrap();
        let m2 = ha.seal(I_PACKET, b"quic").unwrap();
        let m3 = ha.seal(I_PACKET, b"more").unwrap();
        // Tampered: refused, and it does not move the counter.
        let mut bad = m2.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(hb.open(&bad), None);
        let mut bad = m2.clone();
        bad[7] ^= 1; // the counter is authenticated through the nonce
        assert_eq!(hb.open(&bad), None);
        assert_eq!(hb.open(&m2), Some((I_PACKET, b"quic".to_vec())));
        // Replayed, or older than one already seen (m1 lost and late).
        assert_eq!(hb.open(&m2), None);
        assert_eq!(hb.open(&m1), None);
        assert_eq!(hb.open(&m3), Some((I_PACKET, b"more".to_vec())));
        // The other direction has its own key: a message cannot be
        // reflected back to its sender.
        let m4 = ha.seal(I_PACKET, b"x").unwrap();
        assert_eq!(ha.open(&m4), None);
        // Nothing opens before the keys are there.
        let (mut fresh, _) = Handshake::new(false, 244);
        assert_eq!(fresh.open(&m4), None);
        assert_eq!(fresh.seal(I_PING, &[]), None);
    }

    #[test]
    fn a_relay_that_swaps_the_ephemeral_keys_recognizes_nobody_for_anyone() {
        let (sa, sb) = (SecretKey::generate(), SecretKey::generate());
        let a = Dev {
            secret: sa.clone(),
            ..Dev::new()
        }
        .knows(&sb);
        let b = Dev {
            secret: sb.clone(),
            ..Dev::new()
        }
        .knows(&sa);
        let (mut ha, mut hb) = link(true);
        // The two sides do not even share keys; and a relay that hands
        // over AUTH re-sealed with its own keys still cannot make the tags
        // fit, since they are bound to each side's transcript.
        let a_auth = a.auth(&ha);
        let b_auth = b.auth(&hb);
        hb.on_auth(&a_auth);
        ha.on_auth(&b_auth);
        assert_eq!(ha.recognize(&a.recognizer()), None);
        assert_eq!(hb.recognize(&b.recognizer()), None);
    }

    /// One device's two links, each answered with the device's own
    /// ephemeral key from the other link (what a reflecting stranger
    /// sends). `central`: the device's role on each link.
    fn reflected(central: (bool, bool)) -> (Handshake, Handshake) {
        let (mut l1, hello1) = Handshake::new(central.0, 244);
        let (mut l2, hello2) = Handshake::new(central.1, 244);
        assert_eq!(hello_ephemeral(&hello1), Some(l1.ephemeral()));
        // (The manager refuses these HELLOs outright, see `ble_mgr`; the
        // keys are taken here to show what the tags add on top.)
        assert!(l1.on_hello(&hello2).is_some());
        assert!(l2.on_hello(&hello1).is_some());
        (l1, l2)
    }

    #[test]
    fn a_reflected_auth_does_not_make_a_device_recognize_its_member() {
        let (sa, sm) = (SecretKey::generate(), SecretKey::generate());
        let a = Dev {
            secret: sa.clone(),
            ..Dev::new()
        }
        .knows(&sm);
        // Opposite roles: both links get the same keys, and what the
        // device seals on one opens on the other. Its own AUTH carried
        // across still names it as the sender: not the member's tag.
        let (mut l1, mut l2) = reflected((false, true));
        let auth = l2.seal(I_AUTH, &a.auth(&l2)).unwrap();
        let (kind, content) = l1.open(&auth).expect("same keys");
        assert_eq!(kind, I_AUTH);
        l1.on_auth(&content);
        assert_eq!(l1.recognize(&a.recognizer()), None);
        // The same roles on both links: the transcripts differ, nothing
        // even opens.
        let (mut l1, mut l2) = reflected((true, true));
        let auth = l2.seal(I_AUTH, &a.auth(&l2)).unwrap();
        assert_eq!(l1.open(&auth), None);
        let (mut l1, mut l2) = reflected((false, false));
        let ping = l2.seal(I_PING, &[0; 12]).unwrap();
        assert_eq!(l1.open(&ping), None);
    }

    #[test]
    fn ticket_tags_do_not_pass_for_the_other_side() {
        let (sh, sj) = (SecretKey::generate(), SecretKey::generate());
        let secret = [7u8; 16];
        let host = Dev {
            secret: sh.clone(),
            tickets: vec![ticket_key(&secret)],
            ..Dev::new()
        };
        // The host's own AUTH (host-domain ticket tag), reflected to it,
        // with an INTRO naming some device: not a joiner's ticket tag.
        let (mut l1, mut l2) = reflected((false, true));
        let auth = l2.seal(I_AUTH, &host.auth(&l2)).unwrap();
        let (_, content) = l1.open(&auth).unwrap();
        l1.on_auth(&content);
        l1.on_intro(id(&sh).as_bytes());
        assert_eq!(l1.recognize(&host.recognizer()), None);
        l1.on_intro(id(&sj).as_bytes());
        assert_eq!(l1.recognize(&host.recognizer()), None);
        // And a joiner does not take a joiner-domain tag for the host.
        let joiner = Dev {
            secret: sj.clone(),
            join: Some((id(&sh), ticket_key(&secret))),
            ..Dev::new()
        };
        let (mut l1, mut l2) = reflected((false, true));
        let auth = l2.seal(I_AUTH, &joiner.auth(&l2)).unwrap();
        let (_, content) = l1.open(&auth).unwrap();
        l1.on_auth(&content);
        assert_eq!(l1.recognize(&joiner.recognizer()), None);
    }

    #[test]
    fn opened_messages_are_counted() {
        let (mut ha, mut hb) = link(false);
        let m1 = ha.seal(I_PACKET, b"a").unwrap();
        let _lost = ha.seal(I_PACKET, b"b").unwrap();
        let m3 = ha.seal(I_PING, &[0; 12]).unwrap();
        assert_eq!(ha.sealed(), 3);
        hb.open(&m1).unwrap();
        hb.open(b"junk that is not a message")
            .ok_or(())
            .unwrap_err();
        hb.open(&m3).unwrap();
        assert_eq!(hb.opened(), 2);
    }

    #[test]
    fn auth_is_padded_and_capped() {
        let (ha, _) = link(false);
        let keys: Vec<Zeroizing<[u8; 32]>> =
            (0..70).map(|_| Zeroizing::new(rand::random())).collect();
        let refs: Vec<&[u8; 32]> = keys.iter().map(|k| &**k).collect();
        let me = id(&SecretKey::generate());
        for (n, tags) in [(0, 8), (1, 8), (8, 8), (9, 16), (63, 64), (70, 64)] {
            assert_eq!(
                ha.auth_content(&me, &refs[..n], &[], None).unwrap().len(),
                tags * TAG_LEN,
                "{n}"
            );
        }
    }
}
