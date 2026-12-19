//! What travels on one Bluetooth link: chunk framing and the handshake that
//! tells which device is on the other end (`docs/ble-design.md` 3.2, 3.3).
//! Pure code without I/O; [`crate::ble_mgr`] drives it.
//!
//! Every chunk starts with a type byte. A message (a QUIC packet or a link
//! control message) starts with a first chunk `[type, len_hi, len_lo, ...]`
//! carrying its total length, followed by as many `[0x02, ...]`
//! continuation chunks as needed. A link never interleaves two messages.

use iroh::{PublicKey, SecretKey, Signature};

use crate::types::DeviceId;

/// First chunk of a QUIC packet.
pub(crate) const T_PACKET: u8 = 0x01;
/// Continuation of whatever message the last first chunk began.
pub(crate) const T_CONT: u8 = 0x02;
/// `HELLO`: version (1 byte) and a 16-byte random value.
pub(crate) const T_HELLO: u8 = 0x10;
/// `PROOF`: a 64-byte Ed25519 signature (see [`proof_payload`]).
pub(crate) const T_PROOF: u8 = 0x11;
/// `INTRO`: the 32-byte device id of a device being paired.
pub(crate) const T_INTRO: u8 = 0x12;
/// `PING`: no content; answered with `PONG` (link liveness).
pub(crate) const T_PING: u8 = 0x13;
/// `PONG`: no content.
pub(crate) const T_PONG: u8 = 0x14;

/// Version in `HELLO`. A link whose other end speaks another version is
/// never recognized (and is dropped after the timeout).
pub(crate) const VERSION: u8 = 1;
pub(crate) const NONCE_LEN: usize = 16;
/// Bytes of the first chunk taken by the type and the length.
const FIRST_HEADER: usize = 3;

/// Signatures on links are made over this prefix, so they can never be
/// mistaken for (or replayed as) a signature made for anything else with
/// the same device key (TLS handshakes, ledger operations, server requests).
const PROOF_PREFIX: &[u8] = b"ferrybeam/ble-link-proof/1\0";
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
            T_PACKET | T_HELLO | T_PROOF | T_INTRO | T_PING | T_PONG => {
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

/// What a device signs to prove it holds its key on a link: the prefix,
/// the verifier's random value, the signer's random value and the signer's
/// role on the link.
pub(crate) fn proof_payload(
    verifier_nonce: &[u8; NONCE_LEN],
    signer_nonce: &[u8; NONCE_LEN],
    signer_central: bool,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(PROOF_PREFIX.len() + 2 * NONCE_LEN + 1);
    out.extend_from_slice(PROOF_PREFIX);
    out.extend_from_slice(verifier_nonce);
    out.extend_from_slice(signer_nonce);
    out.push(if signer_central {
        ROLE_CENTRAL
    } else {
        ROLE_PERIPHERAL
    });
    out
}

/// How the device on the other end of a link was recognized.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Recognized {
    /// It is one of the candidates (members, the host of a join).
    Candidate,
    /// It introduced itself while this device had a pairing ticket out.
    Intro,
}

/// The handshake of one link (3.3), from this device's side.
#[derive(Debug)]
pub(crate) struct Handshake {
    central: bool,
    my_nonce: [u8; NONCE_LEN],
    peer_nonce: Option<[u8; NONCE_LEN]>,
    proof: Option<Signature>,
    intro: Option<DeviceId>,
    /// The device on the other end, once recognized.
    pub device: Option<(DeviceId, Recognized)>,
    /// `INTRO` was queued already.
    pub intro_sent: bool,
}

impl Handshake {
    /// Starts a handshake; returns it with the body of this side's `HELLO`.
    pub fn new(central: bool, my_nonce: [u8; NONCE_LEN]) -> (Self, Vec<u8>) {
        let mut hello = Vec::with_capacity(1 + NONCE_LEN);
        hello.push(VERSION);
        hello.extend_from_slice(&my_nonce);
        (
            Self {
                central,
                my_nonce,
                peer_nonce: None,
                proof: None,
                intro: None,
                device: None,
                intro_sent: false,
            },
            hello,
        )
    }

    /// The other side's `HELLO`: returns the body of this side's `PROOF`.
    /// `None` for a repeated or malformed hello, or another version.
    pub fn on_hello(&mut self, body: &[u8], secret: &SecretKey) -> Option<Vec<u8>> {
        if self.peer_nonce.is_some() || body.len() != 1 + NONCE_LEN || body[0] != VERSION {
            return None;
        }
        let nonce: [u8; NONCE_LEN] = body[1..].try_into().ok()?;
        self.peer_nonce = Some(nonce);
        let sig = secret.sign(&proof_payload(&nonce, &self.my_nonce, self.central));
        Some(sig.to_bytes().to_vec())
    }

    /// The other side's `PROOF` (checked by [`Handshake::recognize`]).
    pub fn on_proof(&mut self, body: &[u8]) {
        if self.peer_nonce.is_none() || self.proof.is_some() {
            return;
        }
        if let Ok(bytes) = <[u8; Signature::LENGTH]>::try_from(body) {
            self.proof = Some(Signature::from_bytes(&bytes));
        }
    }

    /// The other side's `INTRO` (accepted by [`Handshake::recognize`] only
    /// while a pairing ticket is out).
    pub fn on_intro(&mut self, body: &[u8]) {
        if self.intro.is_some() {
            return;
        }
        if let Ok(device) = DeviceId::from_slice(body) {
            self.intro = Some(device);
        }
    }

    /// Whether the other side sent a proof that is still unchecked.
    pub fn has_proof(&self) -> bool {
        self.proof.is_some()
    }

    /// Tries to tell who is on the other end: the candidate whose key the
    /// proof verifies with, or, when `intro_allowed`, the device that
    /// introduced itself if the proof verifies with its key. `me` is never
    /// accepted.
    pub fn recognize(
        &mut self,
        candidates: &[(DeviceId, PublicKey)],
        intro_allowed: bool,
        me: &DeviceId,
    ) -> Option<(DeviceId, Recognized)> {
        if self.device.is_some() {
            return self.device;
        }
        let (Some(peer_nonce), Some(proof)) = (self.peer_nonce, self.proof) else {
            return None;
        };
        let payload = proof_payload(&self.my_nonce, &peer_nonce, !self.central);
        let found = candidates
            .iter()
            .filter(|(d, _)| d != me)
            .find(|(_, key)| key.verify(&payload, &proof).is_ok())
            .map(|(d, _)| (*d, Recognized::Candidate))
            .or_else(|| {
                let device = self.intro.filter(|d| intro_allowed && d != me)?;
                let key = device.to_public().ok()?;
                key.verify(&payload, &proof)
                    .is_ok()
                    .then_some((device, Recognized::Intro))
            });
        self.device = found;
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(secret: &SecretKey) -> (DeviceId, PublicKey) {
        (DeviceId::from(secret.public()), secret.public())
    }

    fn reassemble(r: &mut Reassembler, chunks: &[Vec<u8>]) -> Vec<(u8, Vec<u8>)> {
        chunks.iter().filter_map(|c| r.push(c)).collect()
    }

    #[test]
    fn packets_survive_splitting_at_every_chunk_size() {
        let body: Vec<u8> = (0..1500u32).map(|i| (i * 7) as u8).collect();
        for max in [20usize, 21, 185, 244, 509] {
            let chunks = split(T_PACKET, &body, max);
            assert!(chunks.iter().all(|c| c.len() <= max));
            let mut r = Reassembler::default();
            assert_eq!(reassemble(&mut r, &chunks), vec![(T_PACKET, body.clone())]);
        }
        // Small and empty messages fit in their first chunk.
        let mut r = Reassembler::default();
        assert_eq!(
            r.push(&split(T_INTRO, &[9; 5], 20)[0]),
            Some((T_INTRO, vec![9; 5]))
        );
        assert_eq!(
            r.push(&split(T_PACKET, &[], 20)[0]),
            Some((T_PACKET, vec![]))
        );
    }

    #[test]
    fn broken_input_drops_one_message_and_the_next_one_arrives() {
        let a: Vec<u8> = vec![1; 300];
        let b: Vec<u8> = vec![2; 300];
        let ca = split(T_PACKET, &a, 100);
        let cb = split(T_PACKET, &b, 100);
        let mut r = Reassembler::default();

        // Truncated: the first message loses its last chunk; the next one
        // starts and arrives whole.
        let mut seq = ca[..ca.len() - 1].to_vec();
        seq.extend(cb.clone());
        assert_eq!(reassemble(&mut r, &seq), vec![(T_PACKET, b.clone())]);

        // Out of order: a continuation before its first chunk is dropped,
        // and so is the message whose chunks came in the wrong order.
        let seq = vec![ca[1].clone(), ca[0].clone(), ca[2].clone(), ca[1].clone()];
        assert_eq!(reassemble(&mut r, &seq), vec![]);
        assert_eq!(reassemble(&mut r, &cb), vec![(T_PACKET, b.clone())]);

        // More bytes than announced.
        let mut long = ca.clone();
        long.insert(2, ca[1].clone());
        assert_eq!(reassemble(&mut r, &long), vec![]);
        assert_eq!(reassemble(&mut r, &ca), vec![(T_PACKET, a.clone())]);

        // A first chunk whose own part is longer than the total.
        assert_eq!(r.push(&[T_PACKET, 0, 1, 7, 7]), None);
        assert_eq!(r.push(&[T_PACKET, 0]), None);
        assert_eq!(r.push(&[]), None);

        // Unknown types are ignored; they also end a message in progress.
        let mut seq = vec![ca[0].clone(), vec![0x7f, 1, 2, 3]];
        seq.extend(ca[1..].iter().cloned());
        assert_eq!(reassemble(&mut r, &seq), vec![]);
        let mut seq = vec![vec![0x30, 0, 2, 1, 1]];
        seq.extend(cb.iter().cloned());
        assert_eq!(reassemble(&mut r, &seq), vec![(T_PACKET, b)]);
    }

    /// Runs the handshake of a link between `a` (central) and `b`. Returns
    /// what each side recognized; `intro` makes `a` introduce itself once
    /// it recognized `b`.
    #[allow(clippy::type_complexity)]
    fn run(
        a: &SecretKey,
        a_candidates: &[(DeviceId, PublicKey)],
        b: &SecretKey,
        b_candidates: &[(DeviceId, PublicKey)],
        b_ticket: bool,
        intro: bool,
        forge_a: Option<&SecretKey>,
    ) -> (
        Option<(DeviceId, Recognized)>,
        Option<(DeviceId, Recognized)>,
    ) {
        let (ida, pka) = device(a);
        let (idb, _) = device(b);
        let (mut ha, hello_a) = Handshake::new(true, [1; NONCE_LEN]);
        let (mut hb, hello_b) = Handshake::new(false, [2; NONCE_LEN]);
        let proof_a = ha.on_hello(&hello_b, forge_a.unwrap_or(a)).unwrap();
        let proof_b = hb.on_hello(&hello_a, b).unwrap();
        // Repeated hellos change nothing.
        assert!(ha.on_hello(&hello_b, a).is_none());
        ha.on_proof(&proof_b);
        hb.on_proof(&proof_a);
        let got_a = ha.recognize(a_candidates, false, &ida);
        if intro && got_a.is_some() {
            hb.on_intro(ida.as_bytes());
        }
        let got_b = hb.recognize(b_candidates, b_ticket, &idb);
        let _ = pka;
        (got_a, got_b)
    }

    #[test]
    fn members_recognize_each_other() {
        let a = SecretKey::generate();
        let b = SecretKey::generate();
        let c = SecretKey::generate();
        let (got_a, got_b) = run(
            &a,
            &[device(&c), device(&b)],
            &b,
            &[device(&a), device(&c)],
            false,
            false,
            None,
        );
        assert_eq!(got_a, Some((device(&b).0, Recognized::Candidate)));
        assert_eq!(got_b, Some((device(&a).0, Recognized::Candidate)));
    }

    #[test]
    fn a_new_device_is_recognized_by_introducing_itself_while_a_ticket_is_out() {
        let joiner = SecretKey::generate();
        let host = SecretKey::generate();
        // The joiner knows the host (from the ticket); the host knows nobody.
        let (got_joiner, got_host) = run(&joiner, &[device(&host)], &host, &[], true, true, None);
        assert_eq!(got_joiner, Some((device(&host).0, Recognized::Candidate)));
        assert_eq!(got_host, Some((device(&joiner).0, Recognized::Intro)));
        // Without a ticket the introduction counts for nothing.
        let (_, got_host) = run(&joiner, &[device(&host)], &host, &[], false, true, None);
        assert_eq!(got_host, None);
    }

    #[test]
    fn strangers_and_forged_proofs_are_not_recognized() {
        let a = SecretKey::generate();
        let b = SecretKey::generate();
        let stranger = SecretKey::generate();
        // A device nobody knows: not recognized (and it does not learn who
        // the other one is either).
        let (got_s, got_b) = run(&stranger, &[], &b, &[device(&a)], false, false, None);
        assert_eq!((got_s, got_b), (None, None));
        // Someone claiming to be `a` without its key, also when it
        // introduces itself as `a` while a ticket is out.
        let mut ha = Handshake::new(true, [1; NONCE_LEN]).0;
        let (mut hb, hello_b) = Handshake::new(false, [2; NONCE_LEN]);
        let forged = ha.on_hello(&hello_b, &stranger).unwrap();
        hb.on_hello(&Handshake::new(true, [1; NONCE_LEN]).1, &b);
        hb.on_proof(&forged);
        hb.on_intro(device(&a).0.as_bytes());
        assert_eq!(hb.recognize(&[device(&a)], true, &device(&b).0), None);
        // A proof made for another link (other random values) or the
        // other role does not verify either.
        let (_, got_b) = run(
            &a,
            &[device(&b)],
            &b,
            &[device(&a)],
            false,
            false,
            Some(&stranger),
        );
        assert_eq!(got_b, None);
        let mut hb = Handshake::new(false, [2; NONCE_LEN]).0;
        hb.on_hello(&Handshake::new(true, [1; NONCE_LEN]).1, &b);
        let wrong_role = a.sign(&proof_payload(&[2; NONCE_LEN], &[1; NONCE_LEN], false));
        hb.on_proof(&wrong_role.to_bytes());
        assert_eq!(hb.recognize(&[device(&a)], false, &device(&b).0), None);
        let wrong_prefix = a.sign(&[[2u8; NONCE_LEN], [1; NONCE_LEN]].concat());
        let mut hb = Handshake::new(false, [2; NONCE_LEN]).0;
        hb.on_hello(&Handshake::new(true, [1; NONCE_LEN]).1, &b);
        hb.on_proof(&wrong_prefix.to_bytes());
        assert_eq!(hb.recognize(&[device(&a)], false, &device(&b).0), None);
    }
}
