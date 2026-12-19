//! Results, errors, exit codes and human readable formatting.

use std::fmt;

use ferrybeam_core::{
    ConnState, DeliveryState, ErrorCode, FileState, ItemContent, ItemId, Platform, TimelineItem,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Exit codes (documented in `--help` and docs/cli.md).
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
    /// Human readable explanation (Chinese summary, English detail).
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
            format!("{summary}（{detail}）")
        };
        Self::new(code.as_str(), message, exit)
    }
}

/// Chinese one-line explanation of a core error code.
pub fn describe(code: ErrorCode) -> &'static str {
    match code {
        ErrorCode::InvalidArgument => "参数不合法",
        ErrorCode::InvalidTicket => "这不是有效的配对票据",
        ErrorCode::TicketExpired => "票据已过期，请在对方设备上重新生成",
        ErrorCode::TicketRefused => "对方不认这张票据（已用过、已作废或密钥不对）",
        ErrorCode::PairingRejected => "对方拒绝了加入请求",
        ErrorCode::PairingTimeout => "对方没有及时回应加入请求",
        ErrorCode::PairingUnreachable => "连不上票据里的设备",
        ErrorCode::BothInCircles => {
            "两台设备各自已在有其他设备的设备圈里；请先在其中一台上 ferrybeam leave，再配对"
        }
        ErrorCode::AlreadyPaired => "这两台设备已经在同一个设备圈里",
        ErrorCode::PairingBusy => "有一台设备正忙（正在进行另一次配对，或正在加入 / 退出设备圈）；请稍后再试",
        ErrorCode::NotMember => "该设备不是设备圈成员",
        ErrorCode::NoRecipients => {
            "没有可发的设备：本机还没有配对其他设备，或接收名单里只有本机"
        }
        ErrorCode::NotFound => "找不到该条目或请求",
        ErrorCode::InvalidState => "当前状态不能执行这个操作",
        ErrorCode::DataDirLocked => "数据目录正被另一个进程使用",
        ErrorCode::TooLarge => "超出大小或数量上限",
        ErrorCode::SourceUnavailable => "源文件已被改动或删除",
        ErrorCode::HashMismatch => "收到的文件校验失败",
        ErrorCode::InsufficientSpace => "磁盘可用空间不足，已停止下载",
        ErrorCode::KeyProtector => "无法读取设备密钥",
        ErrorCode::Storage => "数据库错误",
        ErrorCode::Io => "文件系统错误",
        ErrorCode::Network => "网络错误",
        ErrorCode::Protocol => "对端发来了不合法的数据",
        ErrorCode::Crypto => "解密或签名校验失败",
        ErrorCode::Unsupported => "暂不支持",
        ErrorCode::Shutdown => "节点已关闭",
        ErrorCode::RemovedFromCircle => "本机已被移出设备圈",
        ErrorCode::PairingInterrupted => {
            "配对在完成前中断（对方未确认加入）；请重新生成票据再配对一次，或用 remove 撤销"
        }
        ErrorCode::NotRecognized => {
            "有成员不认本机，且无法核实原因（两边成员名单不一致）；请 ferrybeam leave 后重新配对"
        }
        ErrorCode::MemberForked => {
            "发现某个成员给不同设备看了不同的日志（不守规矩），建议用 ferrybeam remove 移除它"
        }
        ErrorCode::MailboxFull => "对方的服务端信箱已满，稍后自动重试",
        ErrorCode::MailboxForbidden => "服务端拒绝向该设备投递（对方未登记或已不在圈内）",
        ErrorCode::LogRewound => {
            "本机日志比其他设备记得的短，像是数据目录从旧备份恢复过；请 ferrybeam leave 后删除数据目录重新配对"
        }
        _ => "",
    }
}

/// `direct` → 直连 etc.
pub fn conn_label(s: ConnState) -> &'static str {
    match s {
        ConnState::Direct => "直连",
        ConnState::Bluetooth => "蓝牙",
        ConnState::Relay => "中转",
        ConnState::Offline => "离线",
    }
}

/// Chinese label of a file state.
pub fn state_label(s: FileState) -> &'static str {
    match s {
        FileState::Local => "本机发送",
        FileState::Remote => "未下载",
        FileState::Queued => "排队中",
        FileState::Downloading => "下载中",
        FileState::WaitingDirect => "等待更快的线路",
        FileState::NeedRelayConfirm => "待确认走慢速线路",
        FileState::WaitingPeer => "等待对方上线",
        FileState::Done => "已下载",
        FileState::Failed => "失败",
        FileState::SourceUnavailable => "源文件不可用",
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

/// Chinese label of a delivery state (the CLI keeps the technical terms).
pub fn delivery_label(s: DeliveryState) -> &'static str {
    match s {
        DeliveryState::Waiting => "等待（对方不在线，未送出）",
        DeliveryState::Sent => "已发出（在对方信箱里，或文件还在传）",
        DeliveryState::Delivered => "已送达",
        DeliveryState::Expired => "已过期，未送达",
        DeliveryState::Cancelled => "已取消",
        DeliveryState::Refused => "被拒收",
    }
}

/// Who a message went to and, for this device's messages, how far it got
/// to each recipient: `发给所有设备：B（已送达）、C（等待…）`.
pub fn recipients_human(item: &TimelineItem) -> String {
    let parts: Vec<String> = item
        .recipients
        .iter()
        .map(|r| {
            let name = if r.is_self {
                "本机".to_string()
            } else {
                r.name.clone()
            };
            match item.deliveries.iter().find(|d| d.device == r.device) {
                Some(d) => format!("{name}（{}）", delivery_label(d.state)),
                None => name,
            }
        })
        .collect();
    let to = if item.to_all {
        "发给所有设备"
    } else {
        "发给"
    };
    format!("{to}：{}", parts.join("、"))
}

/// One timeline line for humans.
pub fn format_item(item: &TimelineItem) -> String {
    let who = if item.is_mine {
        format!("{}（本机）", item.author_name)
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
        ItemContent::Text { text } => format!("{head}：{text}\n    {to}"),
        ItemContent::File(f) => {
            let name = f.rel_path.as_deref().unwrap_or(&f.name);
            let mut s = format!(
                "{head}：文件 {name}（{}）[{}",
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
                s.push_str(&format!("，{}", conn_label(f.path)));
            }
            s.push(']');
            if let Some(p) = &f.local_path {
                if f.state == FileState::Done {
                    s.push_str(&format!(" → {}", p.display()));
                }
            }
            if let Some(dp) = f.done_path {
                s.push_str(&format!("（经{}）", conn_label(dp)));
            }
            if let Some(code) = f.error_code {
                s.push_str(&format!("（{}：{}）", code.as_str(), describe(code)));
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
        assert!(v["error"]["message"].as_str().unwrap().contains("拒绝"));
        assert_eq!(v.as_object().unwrap().len(), 1);
    }
}
