//! Results, errors, exit codes and human readable formatting.

use std::fmt;

use ferrybeam_core::{ConnState, ErrorCode, FileState, ItemContent, Platform, TimelineItem};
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
        ErrorCode::AlreadyInCircle => "本机已在一个多设备的圈里，请先 ferrybeam leave",
        ErrorCode::NotMember => "该设备不是设备圈成员",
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
        ErrorCode::SyncStalled => {
            "与某个成员的同步卡住：它的内容引用了本机还没有的移除凭证，已请求补发，稍后自动重试"
        }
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
        FileState::WaitingDirect => "等待直连",
        FileState::NeedRelayConfirm => "待确认走中转",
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

/// Short display form of an item id: `<author 10 hex>:<seq>`; accepted back
/// by every command that takes an item id.
pub fn short_item(id: &ferrybeam_core::ItemId) -> String {
    format!("{}:{}", id.author.short(), id.seq)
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
    match &item.content {
        ItemContent::Text { text } => format!("{head}：{text}"),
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
