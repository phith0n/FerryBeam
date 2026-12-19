//! Command line definition (clap). The parsed [`Command`] is also the message
//! sent to a running `ferrybeam run` process over the local channel, so it
//! derives serde.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};

const AFTER_HELP: &str = "\
常驻模式：在一个终端运行 `ferrybeam run`，其他终端里的命令会自动通过本机通道交给它执行；
没有常驻进程时，命令会临时启动节点，执行完并等对端确认收到（或超时）后退出。

--json：成功时 stdout 输出一个 JSON 对象；失败时 stdout 输出 {\"error\":{\"code\":…,\"message\":…}}。
`run` 与临时模式的 `ticket` 每行一个 JSON。各命令的形状见 docs/reference/cli.md。

退出码：0 成功；1 操作失败；2 用法或参数错误；3 等待超时；4 尚未初始化；
5 本机通道或数据目录占用问题；6 需要用户处理（例如需确认走中转）。";

/// The version `ferrybeam --version` shows: the release version the release
/// workflow builds with (`FERRYBEAM_VERSION`), else the crate's own.
pub const VERSION: &str = match option_env!("FERRYBEAM_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// FerryBeam 命令行端：在自己的多台设备之间共享文字和文件。
#[derive(Parser, Debug)]
#[command(name = "ferrybeam", version = VERSION, after_help = AFTER_HELP)]
pub struct Cli {
    /// 数据目录（默认：Windows 为 %APPDATA%\FerryBeam\cli，其他系统为 ~/.local/share/ferrybeam）
    #[arg(long, global = true, env = "FERRYBEAM_DATA_DIR", value_name = "DIR")]
    pub data_dir: Option<PathBuf>,

    /// 机器可读输出（JSON）
    #[arg(long, global = true)]
    pub json: bool,

    /// 临时启动节点时，等待操作送达在线设备的最长秒数
    #[arg(long, global = true, default_value_t = 10, value_name = "SECS")]
    pub sync_timeout: u64,

    #[command(subcommand)]
    pub command: Command,
}

/// All subcommands.
#[derive(Subcommand, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    /// 初始化本机身份（已初始化时只显示信息）
    Init {
        /// 设备名（默认取计算机名）
        #[arg(long)]
        name: Option<String>,
        /// 初始中转策略：default / offline
        #[arg(long, value_parser = POLICY_VALUES)]
        policy: Option<String>,
    },
    /// 显示本机信息、设备圈人数、服务端状态与设置
    Info,
    /// 生成配对票据（临时模式下会一直等到配对完成）
    Ticket {
        /// 临时模式：需要确认时（本机已有其他设备）自动接受，不询问
        #[arg(long)]
        yes: bool,
        /// 临时模式：最多等待多少秒
        #[arg(long, default_value_t = 600, value_name = "SECS")]
        timeout: u64,
    },
    /// 用另一台设备的票据与它配对（两边原有的设备会合为一组）
    Pair {
        /// 票据（ferrybeam:pair:…）
        ticket: String,
    },
    /// 列出等待回答的加入请求（需要常驻进程）
    Requests,
    /// 接受加入请求（需要常驻进程）
    Accept {
        /// 请求编号（见 requests）
        request_id: u64,
    },
    /// 拒绝加入请求（需要常驻进程）
    Reject {
        /// 请求编号（见 requests）
        request_id: u64,
    },
    /// 列出设备圈成员及连接状态（直连 / 中转 / 离线）
    Devices,
    /// 修改本机名字
    Rename {
        /// 新名字
        name: String,
    },
    /// 把设备移出设备圈（设备 ID、ID 前缀或名字）
    Remove {
        /// 设备
        device: String,
    },
    /// 退出当前设备圈，本机此后不和任何设备相连
    Leave,
    /// 发送文字（单独一个 `-` 表示从标准输入读取）
    Text {
        /// 文字内容，多个参数以空格连接
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// 只发给这台设备（设备 ID、ID 前缀或名字；可重复）。不给 = 所有设备
        #[arg(long = "to", value_name = "DEVICE")]
        #[serde(default)]
        to: Vec<String>,
    },
    /// 发送文件或目录（目录递归发送并保留结构）
    Send {
        /// 文件或目录
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
        /// 只发给这台设备（设备 ID、ID 前缀或名字；可重复）。不给 = 所有设备
        #[arg(long = "to", value_name = "DEVICE")]
        #[serde(default)]
        to: Vec<String>,
        /// 临时模式：送达后固定在线多少秒（0 = 送达即退出）。不给时等到接收设备都取走文件
        #[arg(long, value_name = "SECS")]
        linger: Option<u64>,
        /// 临时模式（未给 --linger 时）：没有任何设备在下载这些文件持续多少秒后退出
        #[arg(long, default_value_t = 15, value_name = "SECS")]
        idle_timeout: u64,
    },
    /// 查看时间线（新的在前）。不给范围 = 本机持有的全部消息
    Timeline {
        /// 条数（1–500）
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// 从这条之前开始（翻页）
        #[arg(long, value_name = "ITEM")]
        before: Option<String>,
        /// 只看与这台设备的对话（不含发给所有设备的）：设备 ID、ID 前缀或名字
        #[arg(long, value_name = "DEVICE", conflicts_with = "to_all")]
        #[serde(default)]
        with: Option<String>,
        /// 只看发给"所有设备"的消息
        #[arg(long)]
        #[serde(default)]
        to_all: bool,
    },
    /// 查看单个条目
    Item {
        /// 条目 ID（完整形式或短形式 作者前缀:短码）
        id: String,
    },
    /// 下载文件条目，默认等到完成
    Download {
        /// 条目 ID
        id: String,
        /// 不等待，立即返回
        #[arg(long)]
        no_wait: bool,
        /// 需要走中转时自动同意
        #[arg(long)]
        allow_relay: bool,
        /// 最长等待秒数（默认不限）
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
        /// 下载完成后复制一份到这个目录（同 export；不能与 --no-wait 同用）
        #[arg(long, value_name = "DIR", conflicts_with = "no_wait")]
        to: Option<PathBuf>,
    },
    /// 把收到的文件复制出来（文件夹条目按相对路径重建目录；不覆盖已有文件）
    Export {
        /// 条目 ID（可多个）
        #[arg(required = true, num_args = 1..)]
        ids: Vec<String>,
        /// 目标目录
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
    /// 查看 FerryBeam 占用的空间
    Storage,
    /// 清理 FerryBeam 保管的文件（时间线条目保留，可再下载）
    Cleanup {
        /// 只清理多少天以前存入的
        #[arg(long, value_name = "DAYS")]
        older_than_days: Option<u64>,
        /// 只清理导出（保存）过的
        #[arg(long)]
        exported: bool,
        /// 不加条件时必须给出：清理全部（仍不删正在传输、本机发出且还有设备没取走的）
        #[arg(long, conflicts_with_all = ["older_than_days", "exported"])]
        all: bool,
        /// 只统计，不删除
        #[arg(long)]
        dry_run: bool,
    },
    /// 从 FerryBeam 删除这些条目保管的文件（条目保留，收到的可以再下载）
    DeleteStored {
        /// 条目 ID（可多个）
        #[arg(required = true, num_args = 1..)]
        ids: Vec<String>,
    },
    /// 取消下载
    Cancel {
        /// 条目 ID
        id: String,
    },
    /// 回答"是否走中转"：默认同意，--deny 表示等直连
    ConfirmRelay {
        /// 条目 ID
        id: String,
        /// 不走中转，等直连
        #[arg(long)]
        deny: bool,
    },
    /// 删除一个条目：默认只删本机；--everywhere 从这条消息的所有当事设备上删除
    Delete {
        /// 条目 ID
        id: String,
        /// 同时从这条消息的作者和其他接收设备上删除（发送撤回）
        #[arg(long)]
        #[serde(default)]
        everywhere: bool,
    },
    /// 查看设置
    Settings,
    /// 修改设置
    Set {
        /// 中转策略：default / offline
        #[arg(long, value_parser = POLICY_VALUES)]
        relay_policy: Option<String>,
        /// 文件经慢速线路（中转、蓝牙）：超过这个大小先询问（字节数，可带 K/M/G 后缀）；
        /// unlimited = 不询问；never = 不允许，只在直连时传
        #[arg(long, value_parser = check_slow_files, value_name = "SIZE|unlimited|never")]
        slow_files: Option<String>,
        /// 自动下载上限：字节数，可带 K/M/G 后缀；none = 不限；0 = 全部手动
        #[arg(long, value_parser = check_limit, value_name = "SIZE")]
        auto_download_limit: Option<String>,
        /// 中转：official（官方中转，默认）/ iroh-public（iroh 公共中转）/ 自建中转地址 https://…
        #[arg(long, value_name = "official|iroh-public|URL")]
        relay: Option<String>,
        /// 服务端地址（scheme://host[:port]）；official = 官方服务端（默认）
        #[arg(long, value_name = "official|URL")]
        server_url: Option<String>,
    },
    /// 常驻模式：保持在线并实时打印事件
    Run,
    /// 停止常驻进程
    Stop,
}

/// Accepted relay policy spellings.
pub const POLICY_VALUES: [&str; 2] = ["default", "offline"];

fn check_slow_files(s: &str) -> Result<String, String> {
    parse_slow_files(s).map(|_| s.to_string())
}

/// Parses the slow-line file rule: `never`, `unlimited` (or `none`), or the
/// size above which files ask first (as [`parse_limit`]).
pub fn parse_slow_files(s: &str) -> Result<ferrybeam_core::SlowFiles, String> {
    use ferrybeam_core::SlowFiles;
    if s.trim().eq_ignore_ascii_case("never") {
        return Ok(SlowFiles::Never);
    }
    Ok(match parse_limit(s)? {
        None => SlowFiles::Unlimited,
        Some(n) => SlowFiles::AskAbove(n),
    })
}

fn check_limit(s: &str) -> Result<String, String> {
    parse_limit(s).map(|_| s.to_string())
}

/// Parses an auto download limit: `none` / `unlimited` → `None`; otherwise a
/// byte count with an optional K, M or G suffix (powers of 1024).
pub fn parse_limit(s: &str) -> Result<Option<u64>, String> {
    let t = s.trim().to_ascii_lowercase();
    if t == "none" || t == "unlimited" {
        return Ok(None);
    }
    let t = t
        .strip_suffix("ib")
        .or_else(|| t.strip_suffix('b'))
        .unwrap_or(&t);
    let (num, mul) = match t.chars().last() {
        Some('k') => (&t[..t.len() - 1], 1u64 << 10),
        Some('m') => (&t[..t.len() - 1], 1 << 20),
        Some('g') => (&t[..t.len() - 1], 1 << 30),
        _ => (t, 1),
    };
    let n: u64 = num
        .trim()
        .parse()
        .map_err(|_| format!("无法识别的大小：{s}（例：0、20M、1G、none）"))?;
    n.checked_mul(mul)
        .map(Some)
        .ok_or_else(|| format!("大小超出范围：{s}"))
}

impl Command {
    /// Turns relative paths into absolute ones and reads `text -` from
    /// stdin, so the command can be executed by another process.
    pub fn resolve_local(&mut self) -> std::io::Result<()> {
        match self {
            Command::Send { paths, .. } => {
                for p in paths.iter_mut() {
                    *p = std::path::absolute(&*p)?;
                }
            }
            Command::Export { to, .. } => *to = std::path::absolute(&*to)?,
            Command::Download { to: Some(d), .. } => *d = std::path::absolute(&*d)?,
            Command::Text { text, .. } if text.len() == 1 && text[0] == "-" => {
                let mut s = String::new();
                std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)?;
                let trimmed = s.strip_suffix('\n').unwrap_or(&s);
                let trimmed = trimmed.strip_suffix('\r').unwrap_or(trimmed);
                *text = vec![trimmed.to_string()];
            }
            _ => {}
        }
        Ok(())
    }
}
