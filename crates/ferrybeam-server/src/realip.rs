//! Working out the real client address behind a reverse proxy.
//!
//! Without this every request would appear to come from the proxy and the
//! per-IP rate limit would throttle all users together (or, if a client
//! supplied header were trusted blindly, could be bypassed by lying).
//!
//! Rule: the configured header is only believed when the TCP peer is one of
//! the configured trusted proxies. The header may hold a comma separated
//! chain (`X-Forwarded-For: client, proxy1, proxy2`); it is read from the
//! right and the first address that is not itself a trusted proxy is the
//! client. Anything a client put on the left of the chain is thus ignored.

use std::net::IpAddr;

use axum::http::{HeaderMap, HeaderName};
use ipnet::IpNet;

/// Resolves the client address of a request.
#[derive(Debug, Clone)]
pub struct ClientIpResolver {
    header: Option<HeaderName>,
    trusted: Vec<IpNet>,
}

impl ClientIpResolver {
    /// `header` empty = always use the TCP peer address.
    pub fn new(header: &str, trusted: &[IpNet]) -> Self {
        let header = (!header.trim().is_empty())
            .then(|| HeaderName::from_bytes(header.trim().as_bytes()).ok())
            .flatten();
        ClientIpResolver {
            header,
            trusted: trusted.to_vec(),
        }
    }

    fn is_trusted(&self, ip: IpAddr) -> bool {
        self.trusted.iter().any(|net| net.contains(&ip))
    }

    /// The client address for a request that arrived from `peer`.
    pub fn resolve(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let peer = canonical(peer);
        let Some(header) = &self.header else {
            return peer;
        };
        if !self.is_trusted(peer) {
            return peer;
        }
        // Several header lines are equivalent to one comma separated line.
        let mut chain: Vec<&str> = Vec::new();
        for value in headers.get_all(header) {
            let Ok(text) = value.to_str() else {
                return peer;
            };
            chain.extend(text.split(','));
        }
        for entry in chain.iter().rev() {
            match parse_addr(entry) {
                Some(ip) if self.is_trusted(ip) => continue,
                Some(ip) => return ip,
                // Garbage in the chain: stop trusting anything further left.
                None => return peer,
            }
        }
        peer
    }
}

/// Maps IPv4-mapped IPv6 addresses (seen on dual-stack sockets) to IPv4.
fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        IpAddr::V4(_) => ip,
    }
}

/// Accepts `1.2.3.4`, `1.2.3.4:5678`, `2001:db8::1`, `[2001:db8::1]`,
/// `[2001:db8::1]:5678`.
fn parse_addr(entry: &str) -> Option<IpAddr> {
    let entry = entry.trim();
    if let Ok(ip) = entry.parse::<IpAddr>() {
        return Some(canonical(ip));
    }
    if let Ok(sock) = entry.parse::<std::net::SocketAddr>() {
        return Some(canonical(sock.ip()));
    }
    let inner = entry.strip_prefix('[')?.strip_suffix(']')?;
    inner.parse::<IpAddr>().ok().map(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            map.append(*k, v.parse().unwrap());
        }
        map
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn nets(list: &[&str]) -> Vec<IpNet> {
        list.iter().map(|s| s.parse().unwrap()).collect()
    }

    #[test]
    fn no_header_configured_uses_peer() {
        let r = ClientIpResolver::new("", &[]);
        let h = headers(&[("x-forwarded-for", "1.1.1.1")]);
        assert_eq!(r.resolve(ip("9.9.9.9"), &h), ip("9.9.9.9"));
        assert_eq!(r.resolve(ip("::ffff:9.9.9.9"), &h), ip("9.9.9.9"));
    }

    #[test]
    fn header_from_untrusted_peer_is_ignored() {
        let r = ClientIpResolver::new("X-Forwarded-For", &nets(&["10.0.0.0/8"]));
        let h = headers(&[("x-forwarded-for", "1.1.1.1")]);
        assert_eq!(r.resolve(ip("9.9.9.9"), &h), ip("9.9.9.9"));
    }

    #[test]
    fn rightmost_untrusted_entry_wins() {
        let r = ClientIpResolver::new("X-Forwarded-For", &nets(&["10.0.0.0/8", "127.0.0.1/32"]));
        // Client forged "6.6.6.6"; the outer proxy appended the real address.
        let h = headers(&[("x-forwarded-for", "6.6.6.6, 203.0.113.5, 10.0.0.2")]);
        assert_eq!(r.resolve(ip("10.0.0.1"), &h), ip("203.0.113.5"));

        // Split across several header lines.
        let h = headers(&[
            ("x-forwarded-for", "6.6.6.6"),
            ("x-forwarded-for", "203.0.113.5"),
        ]);
        assert_eq!(r.resolve(ip("127.0.0.1"), &h), ip("203.0.113.5"));
    }

    #[test]
    fn single_value_headers_and_odd_formats() {
        let r = ClientIpResolver::new("X-Real-IP", &nets(&["127.0.0.1/32", "::1/128"]));
        assert_eq!(
            r.resolve(ip("127.0.0.1"), &headers(&[("x-real-ip", "198.51.100.4")])),
            ip("198.51.100.4")
        );
        assert_eq!(
            r.resolve(ip("::1"), &headers(&[("x-real-ip", "[2001:db8::7]:4000")])),
            ip("2001:db8::7")
        );
        assert_eq!(
            r.resolve(
                ip("127.0.0.1"),
                &headers(&[("x-real-ip", "198.51.100.4:1234")])
            ),
            ip("198.51.100.4")
        );
    }

    #[test]
    fn missing_or_garbage_header_falls_back_to_peer() {
        let r = ClientIpResolver::new("X-Forwarded-For", &nets(&["127.0.0.1/32"]));
        assert_eq!(
            r.resolve(ip("127.0.0.1"), &HeaderMap::new()),
            ip("127.0.0.1")
        );
        assert_eq!(
            r.resolve(ip("127.0.0.1"), &headers(&[("x-forwarded-for", "unknown")])),
            ip("127.0.0.1")
        );
        // Only trusted entries: nothing better than the peer.
        assert_eq!(
            r.resolve(
                ip("127.0.0.1"),
                &headers(&[("x-forwarded-for", "127.0.0.1")])
            ),
            ip("127.0.0.1")
        );
        // Garbage to the right of a plausible address: do not trust the rest.
        assert_eq!(
            r.resolve(
                ip("127.0.0.1"),
                &headers(&[("x-forwarded-for", "8.8.8.8, not-an-ip")])
            ),
            ip("127.0.0.1")
        );
    }
}
