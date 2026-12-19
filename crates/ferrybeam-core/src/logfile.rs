//! The diagnostics log a host application keeps in `<data_dir>/logs/`
//! (docs/development/app.md, "Logs and connection diagnostics"): masking
//! applied to every line before it is written anywhere, a size-capped writer that keeps one previous file, and
//! a reader for the end of the log.
//!
//! The core only provides these pieces; the host installs the `tracing`
//! subscriber that feeds them (the app's bridge does, the command line client
//! logs to stderr).

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Folder of the log below the data directory.
pub const LOG_DIR: &str = "logs";
/// Name of the current log file; the previous one has `.1` appended.
pub const LOG_FILE: &str = "ferrybeam.log";
/// Size at which the current file becomes the previous one. Both together
/// stay at or under twice this.
pub const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

/// Makes a log line safe to keep and to paste somewhere:
///
/// * public IPv4 addresses become `a.b.x.x` (private, loopback, link-local
///   and carrier-grade NAT ranges are kept);
/// * global IPv6 addresses keep their first two groups, `2001:db8:x:x…`
///   (loopback, link-local and unique-local ones are kept);
/// * hex strings of device-id length (keys, ids, hashes) are cut to their
///   first 8 characters; so are iroh's 10-character short ids.
///
/// Ports are kept. The rules match what the app showed before this log
/// existed (the IP rules of the old `maskPublicAddr`).
pub fn mask(line: &str) -> String {
    let b = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut copied = 0;
    let mut i = 0;
    while i < b.len() {
        let found = ipv6_at(line, i)
            .or_else(|| ipv4_at(line, i))
            .or_else(|| hex_id_at(line, i));
        match found {
            Some((end, replacement)) => {
                out.push_str(&line[copied..i]);
                out.push_str(&replacement);
                copied = end;
                i = end;
            }
            None => i += 1,
        }
    }
    out.push_str(&line[copied..]);
    out
}

fn prev(b: &[u8], i: usize) -> Option<u8> {
    i.checked_sub(1).map(|p| b[p])
}

fn run_end(b: &[u8], start: usize, part_of: impl Fn(u8) -> bool) -> usize {
    b[start..]
        .iter()
        .position(|c| !part_of(*c))
        .map_or(b.len(), |n| start + n)
}

/// A public IPv4 address starting at `i`: `(end, masked)`.
fn ipv4_at(line: &str, i: usize) -> Option<(usize, String)> {
    let b = line.as_bytes();
    if !b[i].is_ascii_digit() || prev(b, i).is_some_and(|p| p.is_ascii_digit() || p == b'.') {
        return None;
    }
    let run = run_end(b, i, |c| c.is_ascii_digit() || c == b'.');
    if b.get(run).is_some_and(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // A full stop after the address is not part of it.
    let end = if b[run - 1] == b'.' { run - 1 } else { run };
    let ip: Ipv4Addr = line[i..end].parse().ok()?;
    let [a, b2, ..] = ip.octets();
    (!is_local(IpAddr::V4(ip))).then(|| (end, format!("{a}.{b2}.x.x")))
}

/// Addresses that say nothing about where the user is, kept as they are:
/// private, loopback, link-local, carrier-grade NAT (also used by VPNs such
/// as Tailscale), unique-local IPv6, unspecified.
pub(crate) fn is_local(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || (a == 100 && (64..=127).contains(&b))
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            ip.is_loopback()
                || ip.is_unspecified()
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] & 0xfe00) == 0xfc00
        }
    }
}

/// A global IPv6 address starting at `i`: `(end, masked)`.
fn ipv6_at(line: &str, i: usize) -> Option<(usize, String)> {
    let b = line.as_bytes();
    let part = |c: u8| c.is_ascii_hexdigit() || c == b':';
    if !part(b[i])
        || prev(b, i).is_some_and(|p| p.is_ascii_alphanumeric() || p == b':' || p == b'.')
    {
        return None;
    }
    let mut end = run_end(b, i, part);
    // Followed by a dot: an IPv4-mapped address, left to the IPv4 rule.
    if b.get(end)
        .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'.')
    {
        return None;
    }
    if line[i..end].matches(':').count() < 2 {
        return None;
    }
    let ip: Ipv6Addr = match line[i..end].parse() {
        Ok(ip) => ip,
        Err(_) if b[end - 1] == b':' => {
            end -= 1;
            line[i..end].parse().ok()?
        }
        Err(_) => return None,
    };
    let s = ip.segments();
    (!is_local(IpAddr::V6(ip))).then(|| (end, format!("{:x}:{:x}:x:x…", s[0], s[1])))
}

/// A long hex string (key, device id, hash) starting at `i`: `(end, first
/// 8 characters)`.
fn hex_id_at(line: &str, i: usize) -> Option<(usize, String)> {
    let b = line.as_bytes();
    if !b[i].is_ascii_alphanumeric() || prev(b, i).is_some_and(|p| p.is_ascii_alphanumeric()) {
        return None;
    }
    let end = run_end(b, i, |c| c.is_ascii_alphanumeric());
    let s = &line[i..end];
    let len = s.len();
    let hex = s.bytes().all(|c| c.is_ascii_hexdigit());
    // Plain numbers (sizes, timestamps) stay; ids have letters.
    let letters = s.bytes().any(|c| c.is_ascii_alphabetic());
    (hex && (len >= 16 || (len >= 10 && letters))).then(|| (end, s[..8].to_string()))
}

/// `2026-11-17 08:30:05.123Z`: UTC, millisecond resolution.
pub fn timestamp(t: SystemTime) -> String {
    let ms = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()) as i64;
    let (days, ms_of_day) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    let secs = ms_of_day / 1000;
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}.{:03}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
        ms_of_day % 1000
    )
}

/// Appends lines to `<dir>/ferrybeam.log`. When the file would grow past
/// `max_bytes` it becomes `ferrybeam.log.1` (replacing the previous one)
/// and a new file is started. Write errors are ignored: the log must never
/// break the application.
#[derive(Debug)]
pub struct LogFile {
    path: PathBuf,
    file: Option<File>,
    size: u64,
    max_bytes: u64,
}

impl LogFile {
    /// Opens (creating `dir` if needed) for appending, with [`MAX_LOG_BYTES`].
    pub fn open(dir: &Path) -> io::Result<Self> {
        Self::with_limit(dir, MAX_LOG_BYTES)
    }

    /// Like [`LogFile::open`] with another size limit (tests).
    pub fn with_limit(dir: &Path, max_bytes: u64) -> io::Result<Self> {
        fs::create_dir_all(dir)?;
        let path = dir.join(LOG_FILE);
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path,
            file: Some(file),
            size,
            max_bytes,
        })
    }

    /// Appends `line` and a newline.
    pub fn write_line(&mut self, line: &str) {
        let len = line.len() as u64 + 1;
        if self.size > 0 && self.size + len > self.max_bytes {
            self.rotate();
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        let mut buf = Vec::with_capacity(line.len() + 1);
        buf.extend_from_slice(line.as_bytes());
        buf.push(b'\n');
        if file.write_all(&buf).is_ok() {
            self.size += len;
        }
    }

    fn rotate(&mut self) {
        // Closed first: Windows does not rename a file that is open.
        self.file = None;
        let _ = fs::rename(&self.path, previous(&self.path));
        self.file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&self.path)
            .ok();
        self.size = 0;
    }
}

fn previous(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    PathBuf::from(name)
}

/// The last `max_bytes` (at most) of the log in `dir`, previous file first,
/// starting at a line boundary. Empty when there is no log.
pub fn read_tail(dir: &Path, max_bytes: u64) -> String {
    let current = dir.join(LOG_FILE);
    let mut out = Vec::new();
    let current_len = fs::metadata(&current).map_or(0, |m| m.len());
    if current_len < max_bytes {
        tail(&previous(&current), max_bytes - current_len, &mut out);
    }
    tail(&current, max_bytes, &mut out);
    let mut start = 0;
    if out.len() as u64 >= max_bytes || current_len >= max_bytes {
        // The first line was probably cut.
        if let Some(nl) = out.iter().position(|c| *c == b'\n') {
            start = nl + 1;
        }
    }
    String::from_utf8_lossy(&out[start..]).into_owned()
}

fn tail(path: &Path, max_bytes: u64, out: &mut Vec<u8>) {
    let Ok(mut f) = File::open(path) else {
        return;
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(max_bytes);
    if f.seek(SeekFrom::Start(from)).is_ok() {
        let _ = f.take(max_bytes).read_to_end(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_ipv4_is_masked_private_kept() {
        assert_eq!(mask("addr=203.0.113.7:4433 ok"), "addr=203.0.x.x:4433 ok");
        assert_eq!(mask("from 8.8.8.8."), "from 8.8.x.x.");
        assert_eq!(mask("v4:93.184.216.34"), "v4:93.184.x.x");
        for kept in [
            "10.1.2.3:1",
            "127.0.0.1",
            "172.16.0.9",
            "172.31.255.1",
            "192.168.1.20:7842",
            "169.254.3.4",
            "100.64.0.1",
            "100.127.9.9",
        ] {
            assert_eq!(mask(kept), kept);
        }
        assert_eq!(mask("172.32.0.9"), "172.32.x.x");
        assert_eq!(mask("100.128.0.1"), "100.128.x.x");
        // Not addresses.
        for kept in ["1.2.3.4.5", "v1.2.3", "a.b.x.x", "999.1.1.1", "took 1.25s"] {
            assert_eq!(mask(kept), kept);
        }
    }

    #[test]
    fn global_ipv6_is_shortened_local_kept() {
        assert_eq!(
            mask("addr=[2001:db8:1234:5678::1]:443"),
            "addr=[2001:db8:x:x…]:443"
        );
        assert_eq!(mask("ip 2a01:4f8:c0c:1::2 up"), "ip 2a01:4f8:x:x… up");
        for kept in [
            "[fe80::1c2d:3e4f]:5",
            "fd12:3456::1",
            "fc00::9",
            "[::1]:80",
            "::",
            "12:34:56",
        ] {
            assert_eq!(mask(kept), kept);
        }
        // IPv4-mapped: the IPv4 rule applies.
        assert_eq!(mask("::ffff:203.0.113.7"), "::ffff:203.0.x.x");
    }

    #[test]
    fn ids_and_keys_are_cut_to_eight_characters() {
        let id = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
        assert_eq!(mask(&format!("item={id}:12")), "item=a1b2c3d4:12");
        assert_eq!(mask("peer=3fa9c0d1e2"), "peer=3fa9c0d1");
        assert_eq!(mask("peer=3fa9c0d1"), "peer=3fa9c0d1");
        // Plain numbers and words stay.
        for kept in [
            "bytes=1073741824",
            "ms=1763370000123",
            "deadbeef",
            "fastdecaf",
        ] {
            assert_eq!(mask(kept), kept);
        }
        assert_eq!(mask("中转 ✓ 203.0.113.7"), "中转 ✓ 203.0.x.x");
    }

    #[test]
    fn short_item_ids_survive_masking_and_differ() {
        let author = crate::DeviceId::from_slice(&[0xab; 32]).unwrap();
        // Two messages a second apart: the full stamps share their first
        // eight digits, the short forms do not.
        let a = crate::ItemId::new(author, crate::hlc::compose(1_763_620_000_000, 0));
        let b = crate::ItemId::new(author, crate::hlc::compose(1_763_620_001_000, 0));
        assert_eq!(mask(&format!("item={a}")), mask(&format!("item={b}")));
        let (sa, sb) = (a.short(), b.short());
        assert_ne!(sa, sb);
        assert_eq!(mask(&format!("item={sa}")), format!("item={sa}"));
        assert!(sa.starts_with("abababab:"));
    }

    #[test]
    fn timestamp_is_utc_civil_time() {
        let t = UNIX_EPOCH + std::time::Duration::from_millis(1_763_370_005_123);
        assert_eq!(timestamp(t), "2025-11-17 09:00:05.123Z");
        assert_eq!(timestamp(UNIX_EPOCH), "1970-01-01 00:00:00.000Z");
        let leap = UNIX_EPOCH + std::time::Duration::from_secs(951_782_400);
        assert_eq!(timestamp(leap), "2000-02-29 00:00:00.000Z");
    }

    #[test]
    fn rotation_keeps_one_previous_file() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("logs");
        let mut log = LogFile::with_limit(&logs, 100).unwrap();
        // 16 bytes per line: 6 lines fit, the 7th starts a new file.
        for i in 0..14 {
            log.write_line(&format!("line {i:02} ......."));
        }
        let read = |name: &str| fs::read_to_string(logs.join(name)).unwrap();
        assert_eq!(read(LOG_FILE), "line 12 .......\nline 13 .......\n");
        assert_eq!(read("ferrybeam.log.1").lines().count(), 6);
        assert!(read("ferrybeam.log.1").starts_with("line 06"));
        assert_eq!(fs::read_dir(&logs).unwrap().count(), 2);

        // Reopening continues the size count.
        drop(log);
        let mut log = LogFile::with_limit(&logs, 100).unwrap();
        for i in 14..18 {
            log.write_line(&format!("line {i:02} ......."));
        }
        assert_eq!(read(LOG_FILE).lines().count(), 6);
        log.write_line("line 18 .......");
        assert_eq!(read(LOG_FILE), "line 18 .......\n");
        assert!(read("ferrybeam.log.1").starts_with("line 12"));

        // The tail spans both files, oldest first, whole lines only.
        let all = read_tail(&logs, 1000);
        assert!(all.starts_with("line 12") && all.ends_with("line 18 .......\n"));
        assert_eq!(all.lines().count(), 7);
        // 40 bytes: 24 of the previous file, cut to whole lines.
        assert_eq!(read_tail(&logs, 40), "line 17 .......\nline 18 .......\n");
        assert_eq!(read_tail(&dir.path().join("none"), 1000), "");
    }
}
