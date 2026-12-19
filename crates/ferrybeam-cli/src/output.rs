//! Results, errors, exit codes and human readable formatting.

use std::fmt;

use ferrybeam_core::{
    ConnState, DeliveryState, ErrorCode, FileState, ItemContent, ItemId, Platform, TimelineItem,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Exit codes (documented in `--help` and docs/reference/cli.md).
pub mod exit {
    /// Success.
    pub const OK: i32 = 0;
    /// The operation failed.
    pub const FAILED: i32 = 1;
    /// Bad usage or invalid argument.
    pub const USAGE: i32 = 2;
    /// A wait timed out.
    pub const TIMEOUT: i32 = 3;
    /// The data directory has no identity yet.
    pub const NOT_INITIALIZED: i32 = 4;
    /// Local channel / data directory ownership problems.
    pub const CHANNEL: i32 = 5;
    /// Stopped because the user has to decide something.
    pub const NEEDS_ACTION: i32 = 6;
}

/// Successful result of a command: a JSON value plus its human rendering.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Output {
    /// Machine readable result (printed with `--json`).
    pub data: Value,
    /// Human readable result (printed without `--json`).
    pub human: String,
}

impl Output {
    /// Builds an output.
    pub fn new(data: Value, human: impl Into<String>) -> Self {
        Self {
            data,
            human: human.into(),
        }
    }
}

/// A failed command.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CliError {
    /// Stable snake_case code: one of the core library codes or a CLI code
    /// (`usage`, `not_initialized`, `timeout`, `unauthorized`, `channel`,
    /// `not_running`, `already_running`, `needs_daemon`,
    /// `relay_confirm_needed`, `canceled`).
    pub code: String,
    /// Human readable explanation (summary, then the detail).
    pub message: String,
    /// Process exit code.
    pub exit: i32,
}

impl CliError {
    /// Builds an error.
    pub fn new(code: &str, message: impl Into<String>, exit: i32) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            exit,
        }
    }

    /// Usage error.
    pub fn usage(message: impl Into<String>) -> Self {
        Self::new("usage", message, exit::USAGE)
    }

    /// JSON form: `{"error":{"code":…,"message":…}}`.
    pub fn to_json(&self) -> Value {
        serde_json::json!({ "error": { "code": self.code, "message": self.message } })
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}]", self.message, self.code)
    }
}

impl From<ferrybeam_core::Error> for CliError {
    fn from(e: ferrybeam_core::Error) -> Self {
        let code = e.code();
        let exit = match code {
            ErrorCode::InvalidArgument | ErrorCode::InvalidTicket => exit::USAGE,
            ErrorCode::DataDirLocked => exit::CHANNEL,
            _ => exit::FAILED,
        };
        let summary = describe(code);
        let detail = e.to_string();
        let message = if summary.is_empty() {
            detail
        } else {
            format!("{summary} ({detail})")
        };
        Self::new(code.as_str(), message, exit)
    }
}

/// One-line explanation of a core error code.
pub fn describe(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidArgument => "invalid argument",
        ErrorCode::InvalidTicket => "this is not a valid pairing ticket",
        ErrorCode::TicketExpired => "the ticket has expired; create a new one on the other device",
        ErrorCode::TicketRefused => "the other device does not accept this ticket (already used, revoked, or wrong key)",
        ErrorCode::PairingRejected => "the other device rejected the join request",
        ErrorCode::PairingTimeout => "the other device did not answer the join request in time",
        ErrorCode::PairingUnreachable => "cannot reach the device in the ticket",
        ErrorCode::PairingBusy => "a device is busy (another pairing is in progress); try again later",
        ErrorCode::NotMember => "the device is not a member of the circle",
        ErrorCode::NoRecipients => "no device to send to: this device has not paired with any other device yet, or the recipient list holds only this device",
        ErrorCode::NotFound => "item or request not found",
        ErrorCode::InvalidState => "this operation is not possible in the current state",
        ErrorCode::DataDirLocked => "the data directory is in use by another process",
        ErrorCode::TooLarge => "size or count limit exceeded",
        ErrorCode::SourceUnavailable => "the source file was changed or deleted",
        ErrorCode::HashMismatch => "the received file failed verification",
        ErrorCode::InsufficientSpace => "not enough free disk space; the download stopped",
        ErrorCode::KeyProtector => "cannot read the device key",
        ErrorCode::Storage => "database error",
        ErrorCode::Io => "file system error",
        ErrorCode::Network => "network error",
        ErrorCode::Protocol => "the peer sent invalid data",
        ErrorCode::Crypto => "decryption or signature verification failed",
        ErrorCode::Unsupported => "not supported yet",
        ErrorCode::Shutdown => "the node has shut down",
        ErrorCode::RemovedFromCircle => "this device was removed from the circle",
        ErrorCode::PairingInterrupted => {
            "pairing was interrupted before it finished and neither side changed; create a new ticket and pair again"
        }
        ErrorCode::MailboxFull => "the other device's server mailbox is full; retrying automatically later",
        ErrorCode::MailboxForbidden => "the server refused delivery to this device (it is not registered or no longer in the circle)",
        _ => "",
    }
}

/// Label of a connection state.
pub fn conn_label(s: ConnState) -> &'static str {
    match s {
        ConnState::Direct => "direct",
        ConnState::Bluetooth => "Bluetooth",
        ConnState::Relay => "relay",
        ConnState::Offline => "offline",
    }
}

/// Label of a file state.
pub fn state_label(s: FileState) -> &'static str {
    match s {
        FileState::Local => "sent from this device",
        FileState::Remote => "not downloaded",
        FileState::Queued => "queued",
        FileState::Downloading => "downloading",
        FileState::WaitingDirect => "waiting for a faster link",
        FileState::NeedRelayConfirm => "waiting for confirmation to use a slow link",
        FileState::WaitingPeer => "waiting for the other device to come online",
        FileState::Done => "downloaded",
        FileState::Failed => "failed",
        FileState::SourceUnavailable => "source file unavailable",
    }
}

/// JSON string form of a serializable enum (`"direct_only"` etc.).
pub fn enum_str<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        _ => String::new(),
    }
}

/// Platform name.
pub fn platform_str(p: Platform) -> String {
    enum_str(&p)
}

/// `1.5 MiB` style size.
pub fn human_size(n: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < UNITS.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else {
        format!("{v:.1} {}", UNITS[i])
    }
}

/// Local time of a Unix millisecond timestamp.
pub fn human_time(ms: u64) -> String {
    use chrono::{Local, TimeZone};
    match Local.timestamp_millis_opt(ms as i64).single() {
        Some(t) => t.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => ms.to_string(),
    }
}

/// Digits of the send time (Unix milliseconds) shown in a short item id.
pub const SHORT_MS_DIGITS: usize = 7;

/// Short display form of an item id, accepted back by every command that
/// takes an item id: `<author, first 8 hex>:<code>`.
///
/// The code is the last [`SHORT_MS_DIGITS`] digits of the send time in Unix
/// milliseconds (the upper 48 bits of the stamp), followed by `.<n>` when
/// the stamp's counter (lower 16 bits) is not zero, i.e. for the second,
/// third, ... message of the same millisecond (files of one `send`).
///
/// A plain decimal suffix of the stamp is not used: the stamp is
/// `ms << 16 | counter`, so its last 6 decimal digits repeat every 15.6
/// seconds of send time.
pub fn short_item(id: &ItemId) -> String {
    format!("{}:{}", id.author.short(), short_code(id.seq))
}

/// The part after the colon of [`short_item`].
pub fn short_code(stamp: u64) -> String {
    let ms = (stamp >> 16).to_string();
    let tail = &ms[ms.len().saturating_sub(SHORT_MS_DIGITS)..];
    match stamp & 0xffff {
        0 => tail.to_string(),
        n => format!("{tail}.{n}"),
    }
}

/// A parsed short item id (see [`short_item`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortItem {
    /// Lowercase hex prefix of the author.
    pub author: String,
    /// What follows the colon.
    pub code: ShortCode,
}

/// The part after the colon of a short item id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortCode {
    /// The whole stamp (more than 13 digits, as in the full id).
    Stamp(u64),
    /// A suffix of the send time in milliseconds, and the counter (0 when
    /// not written).
    Ms {
        /// Decimal digits the millisecond time ends with.
        suffix: String,
        /// The stamp's counter.
        counter: u64,
    },
}

impl ShortItem {
    /// Parses `<hex prefix>:<code>`; `None` when it has another form.
    pub fn parse(s: &str) -> Option<ShortItem> {
        let (author, code) = s.trim().split_once(':')?;
        let author = author.to_ascii_lowercase();
        if author.is_empty() || author.len() > 64 || !author.chars().all(|c| c.is_ascii_hexdigit())
        {
            return None;
        }
        let digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
        let code = match code.split_once('.') {
            None if digits(code) && code.len() > 13 => ShortCode::Stamp(code.parse().ok()?),
            None if digits(code) => ShortCode::Ms {
                suffix: code.to_string(),
                counter: 0,
            },
            Some((ms, n)) if digits(ms) && ms.len() <= 13 && digits(n) => ShortCode::Ms {
                suffix: ms.to_string(),
                counter: n.parse().ok()?,
            },
            _ => return None,
        };
        Some(ShortItem { author, code })
    }

    /// True when `id` has this short form.
    pub fn matches(&self, id: &ItemId) -> bool {
        if !id.author.to_string().starts_with(&self.author) {
            return false;
        }
        match &self.code {
            ShortCode::Stamp(s) => id.seq == *s,
            ShortCode::Ms { suffix, counter } => {
                id.seq & 0xffff == *counter && (id.seq >> 16).to_string().ends_with(suffix.as_str())
            }
        }
    }
}

/// Label of a delivery state (the CLI keeps the technical terms).
pub fn delivery_label(s: DeliveryState) -> &'static str {
    match s {
        DeliveryState::Waiting => "waiting (recipient offline, not sent yet)",
        DeliveryState::Sent => {
            "sent (in the recipient's mailbox, or the file is still transferring)"
        }
        DeliveryState::Delivered => "delivered",
        DeliveryState::Expired => "expired, not delivered",
        DeliveryState::Cancelled => "cancelled",
        DeliveryState::Refused => "refused",
    }
}

/// Who a message went to and, for this device's messages, how far it got
/// to each recipient: `to all devices: B (delivered), C (waiting…)`.
pub fn recipients_human(item: &TimelineItem) -> String {
    let parts: Vec<String> = item
        .recipients
        .iter()
        .map(|r| {
            let name = if r.is_self {
                "this device".to_string()
            } else {
                r.name.clone()
            };
            match item.deliveries.iter().find(|d| d.device == r.device) {
                Some(d) => format!("{name} ({})", delivery_label(d.state)),
                None => name,
            }
        })
        .collect();
    let to = if item.to_all { "to all devices" } else { "to" };
    format!("{to}: {}", parts.join(", "))
}

/// One timeline line for humans.
pub fn format_item(item: &TimelineItem) -> String {
    let who = if item.is_mine {
        format!("{} (this device)", item.author_name)
    } else {
        item.author_name.clone()
    };
    let head = format!(
        "[{}] {} {}",
        short_item(&item.id),
        human_time(item.timestamp_ms),
        who
    );
    let to = recipients_human(item);
    match &item.content {
        ItemContent::Text { text } => format!("{head}: {text}\n    {to}"),
        ItemContent::File(f) => {
            let name = f.rel_path.as_deref().unwrap_or(&f.name);
            let mut s = format!(
                "{head}: file {name} ({}) [{}",
                human_size(f.size),
                state_label(f.state)
            );
            if f.state.is_active() && f.size > 0 {
                s.push_str(&format!(
                    " {:.1}%",
                    f.bytes_done as f64 * 100.0 / f.size as f64
                ));
            }
            if f.state.is_active() && f.path != ConnState::Offline {
                s.push_str(&format!(", {}", conn_label(f.path)));
            }
            s.push(']');
            if let Some(p) = &f.local_path {
                if f.state == FileState::Done {
                    s.push_str(&format!(" → {}", p.display()));
                }
            }
            if let Some(dp) = f.done_path {
                s.push_str(&format!(" (via {})", conn_label(dp)));
            }
            if let Some(code) = f.error_code {
                s.push_str(&format!(" ({}: {})", code.as_str(), describe(code)));
            }
            s.push_str(&format!("\n    {to}"));
            s
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_size(0), "0 B");
        assert_eq!(human_size(1536), "1.5 KiB");
        assert_eq!(human_size(150 << 20), "150.0 MiB");
    }

    #[test]
    fn platforms() {
        assert_eq!(platform_str(Platform::Cli), "cli");
        assert_eq!(platform_str(Platform::Web), "web");
    }

    fn id(stamp: u64) -> ItemId {
        ItemId {
            author: ferrybeam_core::DeviceId::from_bytes([0xab; 32]),
            seq: stamp,
        }
    }

    #[test]
    fn short_item_ids() {
        // First message of a millisecond, and the third one.
        let a = id(1794730797073 << 16);
        assert_eq!(short_item(&a), "abababab:0797073");
        let b = id((1794730797073 << 16) | 2);
        assert_eq!(short_item(&b), "abababab:0797073.2");
        let full_a = format!("ab:{}", a.seq);
        let full_b = format!("ab:{}", b.seq);
        for (s, want_a, want_b) in [
            ("abababab:0797073", true, false),
            ("ab:797073", true, false),
            ("AB:73", true, false),
            ("abababab:0797073.2", false, true),
            ("ab:3.2", false, true),
            ("ab:0797073.0", true, false),
            (full_a.as_str(), true, false),
            (full_b.as_str(), false, true),
            ("cd:0797073", false, false),
            ("ab:0797074", false, false),
        ] {
            let p = ShortItem::parse(s).unwrap_or_else(|| panic!("{s} parses"));
            assert_eq!((p.matches(&a), p.matches(&b)), (want_a, want_b), "{s}");
        }
        for bad in [
            "", "ab", ":1", "xy:1", "ab:", "ab:1x", "ab:1.", "ab:.1", "ab:1.2.3",
        ] {
            assert!(ShortItem::parse(bad).is_none(), "{bad:?}");
        }
        // Stamps 15.625 s apart share their last 6 decimal digits; their
        // short forms differ.
        let c = id((1794730797073 + 15625) << 16);
        assert_eq!(a.seq % 1_000_000, c.seq % 1_000_000);
        assert_ne!(short_item(&a), short_item(&c));
    }

    #[test]
    fn core_error_maps_to_code_and_exit() {
        let e: CliError = ferrybeam_core::Error::InvalidTicket.into();
        assert_eq!(e.code, "invalid_ticket");
        assert_eq!(e.exit, exit::USAGE);
        let e: CliError = ferrybeam_core::Error::PairingRejected.into();
        assert_eq!(e.code, "pairing_rejected");
        assert_eq!(e.exit, exit::FAILED);
        let v = e.to_json();
        assert_eq!(v["error"]["code"], "pairing_rejected");
        assert!(v["error"]["message"].as_str().unwrap().contains("rejected"));
        assert_eq!(v.as_object().unwrap().len(), 1);
    }
}
