//! Pairing tickets: `ferrybeam:pair:<base64url>`.

use std::net::SocketAddr;

use data_encoding::BASE64URL_NOPAD;
use prost::Message;

use crate::{
    error::{Error, Result},
    proto,
    types::DeviceId,
};

/// Text prefix of every pairing ticket.
pub const TICKET_PREFIX: &str = "ferrybeam:pair:";
/// Length of the one time secret.
pub const SECRET_LEN: usize = 16;
/// Most direct addresses put into (and accepted from) a ticket.
pub const MAX_TICKET_ADDRS: usize = 8;
/// Longest ticket string accepted.
pub const MAX_TICKET_CHARS: usize = 2048;
/// The one time secret and the expiry are the last fields of the encoded
/// ticket: whatever is shown of a ticket's text must leave out at least
/// this many characters at its end, so that what is on screen is not enough
/// to pair (the app shows the text code with its end masked). 48 characters
/// are 36 bytes; the two fields take at most 18 + 11.
pub const SECRET_TAIL_CHARS: usize = 48;

/// Which of a device's codes a ticket is. Every kind has its own lifetime
/// (`Tuning::ticket_ttl`, `Tuning::qr_ticket_ttl`) and its own share of the
/// tickets that can be outstanding at once.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TicketKind {
    /// Shown as a QR code, which the app replaces every half minute.
    Qr,
    /// Passed on as text (copied and pasted, typed on a command line).
    Text,
}

/// A decoded pairing ticket.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingTicket {
    /// Device that created the ticket and will be dialed.
    pub host: DeviceId,
    /// Relay the host is reachable through, if any.
    pub relay_url: Option<String>,
    /// Direct socket addresses of the host (LAN addresses first).
    pub direct_addrs: Vec<SocketAddr>,
    /// One time secret.
    pub secret: [u8; SECRET_LEN],
    /// Expiry, Unix milliseconds.
    pub expires_at_ms: u64,
}

// The secret must never end up in logs.
impl std::fmt::Debug for PairingTicket {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PairingTicket")
            .field("host", &self.host)
            .field("relay_url", &self.relay_url)
            .field("direct_addrs", &self.direct_addrs)
            .field("secret", &"<redacted>")
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

impl PairingTicket {
    /// Encodes the ticket as `ferrybeam:pair:<base64url>`.
    pub fn encode(&self) -> String {
        let msg = proto::PairTicket {
            host: self.host.as_bytes().to_vec(),
            relay_url: self.relay_url.clone().unwrap_or_default(),
            direct_addrs: self
                .direct_addrs
                .iter()
                .take(MAX_TICKET_ADDRS)
                .map(|a| a.to_string())
                .collect(),
            secret: self.secret.to_vec(),
            expires_at_ms: self.expires_at_ms,
        };
        format!(
            "{TICKET_PREFIX}{}",
            BASE64URL_NOPAD.encode(&msg.encode_to_vec())
        )
    }

    /// Parses a ticket string. Surrounding whitespace is ignored. Does not
    /// check the expiry time.
    pub fn decode(s: &str) -> Result<Self> {
        let s = s.trim();
        if s.len() > MAX_TICKET_CHARS {
            return Err(Error::InvalidTicket);
        }
        let body = s.strip_prefix(TICKET_PREFIX).ok_or(Error::InvalidTicket)?;
        let bytes = BASE64URL_NOPAD
            .decode(body.trim_end_matches('=').as_bytes())
            .map_err(|_| Error::InvalidTicket)?;
        let msg = proto::PairTicket::decode(bytes.as_slice()).map_err(|_| Error::InvalidTicket)?;
        let host = DeviceId::from_slice(&msg.host).map_err(|_| Error::InvalidTicket)?;
        host.to_public().map_err(|_| Error::InvalidTicket)?;
        let secret: [u8; SECRET_LEN] = msg
            .secret
            .as_slice()
            .try_into()
            .map_err(|_| Error::InvalidTicket)?;
        // Unparsable addresses (e.g. from a newer version) are skipped.
        let direct_addrs = msg
            .direct_addrs
            .iter()
            .filter_map(|a| a.parse().ok())
            .take(MAX_TICKET_ADDRS)
            .collect();
        Ok(Self {
            host,
            relay_url: (!msg.relay_url.is_empty()).then_some(msg.relay_url),
            direct_addrs,
            secret,
            expires_at_ms: msg.expires_at_ms,
        })
    }

    /// True when the ticket is past its expiry at wall clock `now_ms`.
    pub fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

/// Orders candidate addresses for a ticket: private IPv4 first (what a phone
/// on the same Wi-Fi or hotspot can reach), then other IPv4, then IPv6;
/// loopback and unspecified addresses last / dropped. Keeps at most
/// [`MAX_TICKET_ADDRS`].
pub fn select_ticket_addrs(addrs: impl IntoIterator<Item = SocketAddr>) -> Vec<SocketAddr> {
    fn rank(a: &SocketAddr) -> u8 {
        match a.ip() {
            std::net::IpAddr::V4(v4) if v4.is_private() || v4.is_link_local() => 0,
            std::net::IpAddr::V4(v4) if v4.is_loopback() => 4,
            std::net::IpAddr::V4(_) => 1,
            std::net::IpAddr::V6(v6) if v6.is_loopback() => 5,
            // fe80::/10 needs a scope id to be dialable; least useful.
            std::net::IpAddr::V6(v6) if (v6.segments()[0] & 0xffc0) == 0xfe80 => 3,
            std::net::IpAddr::V6(_) => 2,
        }
    }
    let mut list: Vec<SocketAddr> = addrs
        .into_iter()
        .filter(|a| !a.ip().is_unspecified() && a.port() != 0)
        .collect();
    list.sort_by_key(|a| (rank(a), *a));
    list.dedup();
    list.truncate(MAX_TICKET_ADDRS);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> PairingTicket {
        PairingTicket {
            host: DeviceId::from(iroh::SecretKey::generate().public()),
            relay_url: Some("https://relay.example.org/".into()),
            direct_addrs: vec![
                "192.168.1.20:51000".parse().unwrap(),
                "[2001:db8::1]:51000".parse().unwrap(),
            ],
            secret: [7u8; SECRET_LEN],
            expires_at_ms: 1_800_000_000_000,
        }
    }

    #[test]
    fn roundtrip() {
        let t = sample();
        let s = t.encode();
        assert!(s.starts_with(TICKET_PREFIX));
        assert!(s[TICKET_PREFIX.len()..]
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_eq!(PairingTicket::decode(&s).unwrap(), t);
        assert_eq!(PairingTicket::decode(&format!("  {s}\n")).unwrap(), t);
    }

    #[test]
    fn roundtrip_without_relay_or_addrs() {
        let mut t = sample();
        t.relay_url = None;
        t.direct_addrs.clear();
        assert_eq!(PairingTicket::decode(&t.encode()).unwrap(), t);
    }

    #[test]
    fn malformed_tickets_are_rejected() {
        let good = sample().encode();
        for bad in [
            "",
            "ferrybeam:pair:",
            "ferrybeam:pair:!!!!",
            "http://example.com",
            &good[..good.len() - 7],
            &good.replace("ferrybeam:pair:", "ferrybeam:join:"),
        ] {
            assert!(
                matches!(PairingTicket::decode(bad), Err(Error::InvalidTicket)),
                "{bad:?} should be rejected"
            );
        }
        let long = format!("{TICKET_PREFIX}{}", "A".repeat(MAX_TICKET_CHARS));
        assert!(PairingTicket::decode(&long).is_err());
    }

    #[test]
    fn wrong_secret_length_is_rejected() {
        let msg = proto::PairTicket {
            host: sample().host.as_bytes().to_vec(),
            relay_url: String::new(),
            direct_addrs: vec![],
            secret: vec![1, 2, 3],
            expires_at_ms: 1,
        };
        let s = format!(
            "{TICKET_PREFIX}{}",
            BASE64URL_NOPAD.encode(&msg.encode_to_vec())
        );
        assert!(PairingTicket::decode(&s).is_err());
    }

    /// What the app relies on when it shows a text code with its end
    /// masked: the secret lies within the last `SECRET_TAIL_CHARS`
    /// characters, whatever else the ticket holds.
    #[test]
    fn the_secret_is_at_the_end_of_the_text() {
        let mut bare = sample();
        bare.relay_url = None;
        bare.direct_addrs.clear();
        let mut full = sample();
        full.direct_addrs = (0..MAX_TICKET_ADDRS as u16)
            .map(|i| format!("[2001:db8::{i:x}]:{}", 50000 + i).parse().unwrap())
            .collect();
        let mut late = sample();
        late.expires_at_ms = u64::MAX;
        for mut t in [bare, sample(), full, late] {
            // A secret that cannot be mistaken for anything else in there.
            t.secret = *b"\xF1\xE2\xD3\xC4\xB5\xA6\x97\x88\x79\x6A\x5B\x4C\x3D\x2E\x1F\x0A";
            let text = t.encode();
            let body = &text[TICKET_PREFIX.len()..];
            assert!(body.len() > SECRET_TAIL_CHARS);
            let bytes = BASE64URL_NOPAD.decode(body.as_bytes()).unwrap();
            let at = bytes
                .windows(SECRET_LEN)
                .position(|w| w == t.secret)
                .expect("the secret is in the ticket");
            // Characters that hold no bit of the secret: whole groups of
            // four (three bytes) before the byte it starts at.
            let clean_chars = at / 3 * 4;
            assert!(
                body.len() - clean_chars <= SECRET_TAIL_CHARS,
                "the secret starts {} characters before the end",
                body.len() - clean_chars
            );
            // What is left when the tail is cut off is no ticket, and does
            // not contain the secret.
            let shown = &text[..text.len() - SECRET_TAIL_CHARS];
            assert!(!PairingTicket::decode(shown).is_ok_and(|d| d.secret == t.secret));
        }
    }

    #[test]
    fn expiry() {
        let t = sample();
        assert!(!t.is_expired(t.expires_at_ms - 1));
        assert!(t.is_expired(t.expires_at_ms));
    }

    #[test]
    fn debug_does_not_leak_secret() {
        let t = sample();
        let dbg = format!("{t:?}");
        assert!(dbg.contains("redacted"));
        assert!(!dbg.contains("7, 7"));
    }

    #[test]
    fn address_selection_prefers_lan() {
        let addrs: Vec<SocketAddr> = [
            "[::1]:1000",
            "127.0.0.1:1000",
            "8.8.8.8:1000",
            "0.0.0.0:1000",
            "192.168.43.1:1000",
            "[fe80::1]:1000",
            "[2001:db8::5]:1000",
            "10.0.0.5:1000",
            "10.0.0.5:1000",
            "10.0.0.6:0",
        ]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect();
        let picked = select_ticket_addrs(addrs);
        let text: Vec<String> = picked.iter().map(|a| a.to_string()).collect();
        assert_eq!(
            text,
            vec![
                "10.0.0.5:1000",
                "192.168.43.1:1000",
                "8.8.8.8:1000",
                "[2001:db8::5]:1000",
                "[fe80::1]:1000",
                "127.0.0.1:1000",
                "[::1]:1000",
            ]
        );
    }
}
