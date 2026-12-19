//! Executes a [`Command`] against a running [`Node`]. Used both by the
//! long-running `run` process (for requests from the local channel) and by
//! one-shot commands that start a temporary node.

use std::collections::HashMap;
use std::path::Path;
use std::str::FromStr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferrybeam_core::{
    ConnState, DeliveryState, DeviceId, ErrorCode, Event, FileState, ItemContent, ItemId, Node,
    RelayChoice, RelayPolicy, Scope, SendTo, SlowFiles, TicketKind, TimelineItem, UploadState,
};
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::cli::{parse_limit, parse_slow_files, Command};
use crate::output::{
    conn_label, enum_str, exit, format_item, human_size, platform_str, recipients_human,
    short_item, state_label, CliError, Output, ShortItem,
};

/// Message emitted while a command runs.
#[derive(Debug, Clone)]
pub enum Note {
    /// Line for stdout; `json` is printed in `--json` mode (if any).
    Out(String, Option<Value>),
    /// Progress line for stderr (human mode only).
    Progress(String),
}

/// Execution context.
pub struct Ctx {
    /// Running inside `ferrybeam run` (the node stays online afterwards).
    pub daemon: bool,
    /// How long one-shot commands wait for delivery.
    pub sync_timeout: Duration,
    /// Sink for intermediate output.
    pub note: Arc<dyn Fn(Note) + Send + Sync>,
    /// Signalled by `stop` in the long-running process.
    pub stop: Option<Arc<Notify>>,
    /// Data directory (for display).
    pub data_dir: std::path::PathBuf,
}

impl Ctx {
    fn out(&self, human: impl Into<String>, json: Option<Value>) {
        (self.note)(Note::Out(human.into(), json));
    }
    fn progress(&self, human: impl Into<String>) {
        (self.note)(Note::Progress(human.into()));
    }
}

type R = Result<Output, CliError>;

fn needs_daemon(what: &str) -> CliError {
    CliError::new(
        "needs_daemon",
        format!("{what}需要常驻进程：先在另一个终端运行 `ferrybeam run`"),
        exit::USAGE,
    )
}

/// Waits in one-shot mode until the other members have this device's
/// ledger (membership changes, device info). `None` = not waited
/// (long-running process, or no other member).
async fn ledger_sync(node: &Node, ctx: &Ctx) -> Result<Option<bool>, CliError> {
    if ctx.daemon {
        return Ok(None);
    }
    if node.circle()?.members.len() <= 1 {
        return Ok(None);
    }
    ctx.progress("等待在线设备同步…");
    let ok = node.wait_synced(ctx.sync_timeout).await;
    if !ok {
        ctx.progress(format!(
            "提示：{} 秒内未能确认同步（对端可能离线）；已保存，下次连上时自动同步",
            ctx.sync_timeout.as_secs()
        ));
    }
    Ok(Some(ok))
}

fn synced_note(s: Option<bool>) -> &'static str {
    match s {
        Some(true) => "，已同步到在线设备",
        Some(false) => "，尚未确认同步",
        None => "",
    }
}

/// Waits in one-shot mode until every delivery of these messages left
/// `waiting` (`Node::wait_delivered`). `None` = not waited (long-running
/// process, which keeps delivering).
async fn wait_delivery(node: &Node, ctx: &Ctx, ids: &[ItemId]) -> Option<bool> {
    if ctx.daemon || ids.is_empty() {
        return None;
    }
    ctx.progress("等待送达接收设备…");
    let ok = node.wait_delivered(ids.to_vec(), ctx.sync_timeout).await;
    if !ok {
        ctx.progress(format!(
            "提示：{} 秒内没能交给每台接收设备（对方可能离线）；消息已保存，本机下次在线时继续投递",
            ctx.sync_timeout.as_secs()
        ));
    }
    Some(ok)
}

fn delivered_note(s: Option<bool>) -> &'static str {
    match s {
        Some(true) => "，已交给每台接收设备",
        Some(false) => "，尚未交给每台接收设备",
        None => "",
    }
}

/// Resolves an item id: the full `<64 hex>:<stamp>`, or a short form
/// `<author hex prefix>:<code>` (see [`short_item`]) matched against the
/// recent timeline.
pub fn resolve_item(node: &Node, s: &str) -> Result<ItemId, CliError> {
    if let Ok(id) = ItemId::from_str(s) {
        return Ok(id);
    }
    let short = ShortItem::parse(s).ok_or_else(|| {
        CliError::usage(format!(
            "条目 ID 应为完整形式 <设备 ID>:<序号>，或短形式 <设备 ID 前缀>:<短码>（timeline 里显示的那种）：{s}"
        ))
    })?;
    let mut found: Vec<ItemId> = Vec::new();
    let mut before = None;
    for _ in 0..20 {
        let page = node.timeline(Scope::Everything, before, 500)?;
        found.extend(page.iter().map(|it| it.id).filter(|id| short.matches(id)));
        match page.last() {
            Some(last) if page.len() == 500 => before = Some(last.id),
            _ => break,
        }
    }
    found.dedup();
    match found.len() {
        1 => Ok(found[0]),
        0 => Err(CliError::new(
            ErrorCode::NotFound.as_str(),
            format!("时间线里没有条目 {s}"),
            exit::FAILED,
        )),
        n => {
            let list = found
                .iter()
                .take(10)
                .map(|id| format!("\n  {id}"))
                .collect::<String>();
            let more = if n > 10 {
                format!("\n  …共 {n} 条")
            } else {
                String::new()
            };
            Err(CliError::usage(format!(
                "条目 ID {s} 有歧义，可能是：{list}{more}\n请写完整 ID，或更长的前缀 / 短码"
            )))
        }
    }
}

/// Picks one device out of `known` (id, name): the full id, a unique id
/// prefix (at least 4 hex digits) or an exact name.
pub fn pick_device(known: &[(DeviceId, String)], s: &str) -> Result<DeviceId, CliError> {
    let t = s.trim();
    if let Ok(id) = DeviceId::from_str(t) {
        return Ok(id);
    }
    let lower = t.to_ascii_lowercase();
    let by_prefix: Vec<&(DeviceId, String)> =
        if lower.len() >= 4 && lower.chars().all(|c| c.is_ascii_hexdigit()) {
            known
                .iter()
                .filter(|(id, _)| id.to_string().starts_with(&lower))
                .collect()
        } else {
            Vec::new()
        };
    let mut candidates = if by_prefix.is_empty() {
        known.iter().filter(|(_, name)| name == t).collect()
    } else {
        by_prefix
    };
    candidates.dedup_by_key(|(id, _)| *id);
    let list = |devs: &[&(DeviceId, String)]| {
        devs.iter()
            .map(|(id, name)| format!("{name}（{}）", id.short()))
            .collect::<Vec<_>>()
            .join("、")
    };
    match candidates.len() {
        1 => Ok(candidates[0].0),
        0 => Err(CliError::new(
            ErrorCode::NotMember.as_str(),
            format!(
                "没有设备 {s}；已知的设备：{}",
                list(&known.iter().collect::<Vec<_>>())
            ),
            exit::FAILED,
        )),
        _ => Err(CliError::usage(format!(
            "设备 {s} 有歧义：{}；请写 ID 或更长的 ID 前缀",
            list(&candidates)
        ))),
    }
}

fn members_of(node: &Node) -> Result<Vec<(DeviceId, String)>, CliError> {
    Ok(node
        .circle()?
        .members
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect())
}

/// Resolves a member: full id, unique id prefix (≥ 4 hex) or exact name.
pub fn resolve_device(node: &Node, s: &str) -> Result<DeviceId, CliError> {
    pick_device(&members_of(node)?, s)
}

/// Resolves the device of a conversation (`timeline --with`): another
/// member, or a device this one still has messages with (removed devices
/// included).
fn resolve_peer(node: &Node, s: &str) -> Result<DeviceId, CliError> {
    let me = node.device()?.id;
    let mut known: Vec<(DeviceId, String)> = members_of(node)?
        .into_iter()
        .filter(|(id, _)| *id != me)
        .collect();
    for c in node.conversations()? {
        if let Scope::With(id) = c.scope {
            if !known.iter().any(|(k, _)| *k == id) {
                known.push((id, c.name));
            }
        }
    }
    pick_device(&known, s)
}

/// `--to` arguments: none = all devices.
fn send_to(node: &Node, to: &[String]) -> Result<SendTo, CliError> {
    if to.is_empty() {
        return Ok(SendTo::All);
    }
    let known = members_of(node)?;
    let mut devices = Vec::new();
    for t in to {
        let id = pick_device(&known, t)?;
        if !devices.contains(&id) {
            devices.push(id);
        }
    }
    Ok(SendTo::Devices(devices))
}

fn parse_policy(s: &str) -> Result<RelayPolicy, CliError> {
    RelayPolicy::from_str(s).map_err(|_| CliError::usage(format!("未知的中转策略：{s}")))
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Human description of the settings.
fn settings_human(s: &ferrybeam_core::Settings) -> String {
    format!(
        "中转策略：{}\n文件经慢速线路：{}\n自动下载上限：{}\n中转地址：{}\n服务器地址：{}",
        enum_str(&s.relay_policy),
        match s.slow_files {
            SlowFiles::AskAbove(n) => format!("超过 {} 先询问", human_size(n)),
            SlowFiles::Unlimited => "不询问".to_string(),
            SlowFiles::Never => "不允许，只在直连时传".to_string(),
        },
        match s.auto_download_limit {
            None => "不限".to_string(),
            Some(0) => "0（全部手动下载）".to_string(),
            Some(n) => human_size(n),
        },
        match &s.relay {
            RelayChoice::Official => "官方中转",
            RelayChoice::IrohPublic => "iroh 公共中转",
            RelayChoice::Custom(url) => url,
        },
        s.server_url.as_deref().unwrap_or("官方服务端"),
    )
}

/// Human description of the storage usage.
fn storage_human(u: &ferrybeam_core::StorageUsage) -> String {
    let mut s = format!(
        "FerryBeam 占用：{}\n  收到的文件：{} 个，{}\n  保管的待发送文件：{} 个，{}\n  其中导出过的：{} 个，{}\n  下载中的临时文件：{}",
        human_size(u.total_bytes),
        u.received_files,
        human_size(u.received_bytes),
        u.sent_files,
        human_size(u.sent_bytes),
        u.exported_files,
        human_size(u.exported_bytes),
        human_size(u.partial_bytes),
    );
    if let (Some(free), Some(total)) = (u.volume_free, u.volume_total) {
        s.push_str(&format!(
            "\n磁盘剩余：{} / {}",
            human_size(free),
            human_size(total)
        ));
    }
    if u.over_limit {
        s.push_str("\n提醒：FerryBeam 占用较多空间，可用 cleanup 清理");
    }
    if u.low_space {
        s.push_str("\n提醒：磁盘剩余空间不足");
    }
    s
}

/// Human description of a cleanup result.
fn cleanup_human(verb: &str, r: &ferrybeam_core::CleanupReport) -> String {
    let mut s = format!("{verb} {} 个文件，{}", r.files, human_size(r.bytes));
    if r.busy > 0 {
        s.push_str(&format!("；{} 个正在传输，跳过", r.busy));
    }
    if r.kept_for_peers > 0 {
        s.push_str(&format!(
            "；{} 个本机发出的文件还有设备没取走，保留",
            r.kept_for_peers
        ));
    }
    s
}

/// Human description of the circle.
pub fn circle_human(c: &ferrybeam_core::Circle) -> String {
    let mut s = format!("设备圈 {}（{} 台设备）", c.id, c.members.len());
    if c.leaving {
        s.push_str("【离开中：本机已退出或被移出，等其他成员确认后换成单人圈】");
    }
    for m in &c.members {
        let state = if m.is_self {
            "本机".to_string()
        } else {
            let mut st = conn_label(m.state).to_string();
            if m.in_sync {
                st.push_str("，已同步");
            }
            st
        };
        s.push_str(&format!(
            "\n  {}  {:<16} {:<8} [{}]",
            m.id.short(),
            m.name,
            platform_str(m.platform),
            state
        ));
    }
    s
}

/// Runs one command.
pub async fn execute(node: &Node, cmd: Command, ctx: &Ctx) -> R {
    match cmd {
        Command::Init { .. } | Command::Info => {
            info(node, ctx, matches!(cmd, Command::Init { .. }))
        }
        Command::Ticket { yes, timeout } => ticket(node, ctx, yes, timeout).await,
        Command::Pair { ticket } => {
            ctx.progress("正在连接对方…（对方已有其他设备时，要等它确认）");
            node.pair(&ticket).await?;
            let synced = ledger_sync(node, ctx).await?;
            let circle = node.circle()?;
            let human = format!("已配对{}\n{}", synced_note(synced), circle_human(&circle));
            Ok(Output::new(
                json!({ "circle": to_value(&circle), "synced": synced }),
                human,
            ))
        }
        Command::Requests => {
            if !ctx.daemon {
                return Err(needs_daemon("查看加入请求"));
            }
            let reqs = node.pending_pairing_requests();
            let mut human = if reqs.is_empty() {
                "没有等待回答的加入请求".to_string()
            } else {
                "等待回答的加入请求：".to_string()
            };
            for r in &reqs {
                human.push_str(&format!(
                    "\n  #{}  {}（{}，{}）",
                    r.request_id,
                    r.name,
                    platform_str(r.platform),
                    r.device.short()
                ));
            }
            Ok(Output::new(json!({ "requests": to_value(&reqs) }), human))
        }
        Command::Accept { request_id } | Command::Reject { request_id } => {
            let accept = matches!(cmd, Command::Accept { .. });
            if !ctx.daemon {
                return Err(needs_daemon("回答加入请求"));
            }
            node.respond_pairing_wait(request_id, accept).await?;
            Ok(Output::new(
                json!({ "request_id": request_id, "accepted": accept }),
                if accept {
                    format!("已接受请求 #{request_id}")
                } else {
                    format!("已拒绝请求 #{request_id}")
                },
            ))
        }
        Command::Devices => {
            let circle = node.circle()?;
            Ok(Output::new(to_value(&circle), circle_human(&circle)))
        }
        Command::Rename { name } => {
            node.rename(&name)?;
            let synced = ledger_sync(node, ctx).await?;
            Ok(Output::new(
                json!({ "name": name, "synced": synced }),
                format!("本机已改名为 {name}{}", synced_note(synced)),
            ))
        }
        Command::Remove { device } => {
            let id = resolve_device(node, &device)?;
            node.remove_member(id).await?;
            let synced = ledger_sync(node, ctx).await?;
            Ok(Output::new(
                json!({ "removed": id, "synced": synced }),
                format!("已移除设备 {}{}", id.short(), synced_note(synced)),
            ))
        }
        Command::Leave => {
            node.leave_circle().await?;
            let circle = node.circle()?;
            let human = if circle.leaving {
                let mut h = String::from(
                    "已退出设备圈。还没有成员确认，本机暂处于“离开中”：其他设备上线并与本机连上后会得知，之后本机自动换成单人圈",
                );
                if !ctx.daemon {
                    h.push_str("。本机需要在线才能完成，请稍后运行 `ferrybeam run`（或任意命令）");
                }
                h
            } else {
                format!("已退出设备圈，本机现在独自在新圈 {}", circle.id)
            };
            Ok(Output::new(
                json!({ "circle_id": circle.id, "leaving": circle.leaving }),
                human,
            ))
        }
        Command::Text { text, to } => {
            let text = text.join(" ");
            let to = send_to(node, &to)?;
            let id = node.send_text(&text, to)?;
            let delivered = wait_delivery(node, ctx, &[id]).await;
            let mut human = format!("已发送 [{}]{}", short_item(&id), delivered_note(delivered));
            if let Some(item) = node.item(id)? {
                human.push_str(&format!("\n    {}", recipients_human(&item)));
            }
            Ok(Output::new(
                json!({ "id": id, "delivered": delivered }),
                human,
            ))
        }
        Command::Send {
            paths,
            to,
            linger,
            idle_timeout,
        } => send(node, ctx, paths, to, linger, idle_timeout).await,
        Command::Timeline {
            limit,
            before,
            with,
            to_all,
        } => {
            let scope = match (with, to_all) {
                (Some(d), _) => Scope::With(resolve_peer(node, &d)?),
                (None, true) => Scope::All,
                (None, false) => Scope::Everything,
            };
            let before = before.map(|b| resolve_item(node, &b)).transpose()?;
            let items = node.timeline(scope, before, limit)?;
            let next = if items.len() == limit.clamp(1, 500) {
                items.last().map(|i| i.id)
            } else {
                None
            };
            let mut human = if items.is_empty() {
                "时间线为空".to_string()
            } else {
                String::new()
            };
            for it in items.iter().rev() {
                if !human.is_empty() {
                    human.push('\n');
                }
                human.push_str(&format_item(it));
            }
            Ok(Output::new(
                json!({ "items": to_value(&items), "next_before": next }),
                human,
            ))
        }
        Command::Item { id } => {
            let id = resolve_item(node, &id)?;
            let item = node.item(id)?.ok_or_else(|| not_found(&id))?;
            Ok(Output::new(to_value(&item), format_item(&item)))
        }
        Command::Download {
            id,
            no_wait,
            allow_relay,
            timeout,
            to,
        } => {
            let id = resolve_item(node, &id)?;
            let mut out = download(
                node,
                ctx,
                id,
                no_wait,
                allow_relay,
                timeout.map(Duration::from_secs),
            )
            .await?;
            if let Some(dir) = to {
                let path = node.export(vec![id], dir).await?.remove(0);
                if let Some(obj) = out.data.as_object_mut() {
                    obj.insert("exported".into(), json!(path));
                }
                out.human
                    .push_str(&format!("\n已复制到 {}", path.display()));
            }
            Ok(out)
        }
        Command::Export { ids, to } => {
            let ids = ids
                .iter()
                .map(|i| resolve_item(node, i))
                .collect::<Result<Vec<_>, _>>()?;
            let paths = node.export(ids.clone(), to).await?;
            let human = ids
                .iter()
                .zip(&paths)
                .map(|(id, p)| format!("[{}] → {}", short_item(id), p.display()))
                .collect::<Vec<_>>()
                .join("\n");
            let list: Vec<Value> = ids
                .iter()
                .zip(&paths)
                .map(|(id, p)| json!({ "id": id, "path": p }))
                .collect();
            Ok(Output::new(json!({ "exported": list }), human))
        }
        Command::Storage => {
            let u = node.storage_usage()?;
            Ok(Output::new(to_value(&u), storage_human(&u)))
        }
        Command::Cleanup {
            older_than_days,
            exported,
            all,
            dry_run,
        } => {
            if older_than_days.is_none() && !exported && !all {
                return Err(CliError::usage(
                    "请给出清理条件：--older-than-days N、--exported，或 --all",
                ));
            }
            let rule = ferrybeam_core::CleanupRule {
                older_than: older_than_days.map(|d| Duration::from_secs(d * 24 * 3600)),
                exported_only: exported,
            };
            let r = node.cleanup(rule, dry_run)?;
            let verb = if dry_run { "将删除" } else { "已删除" };
            Ok(Output::new(
                json!({ "dry_run": dry_run, "report": to_value(&r) }),
                cleanup_human(verb, &r),
            ))
        }
        Command::DeleteStored { ids } => {
            let ids = ids
                .iter()
                .map(|i| resolve_item(node, i))
                .collect::<Result<Vec<_>, _>>()?;
            let r = node.delete_stored(ids)?;
            Ok(Output::new(
                json!({ "report": to_value(&r) }),
                cleanup_human("已删除", &r),
            ))
        }
        Command::Cancel { id } => {
            let id = resolve_item(node, &id)?;
            node.cancel(id)?;
            Ok(Output::new(
                json!({ "id": id }),
                format!("已取消下载 [{}]", short_item(&id)),
            ))
        }
        Command::ConfirmRelay { id, deny } => {
            let id = resolve_item(node, &id)?;
            // The answer is for the slow line the file is held on now, the
            // one `timeline` / `download` show.
            let line = node
                .item(id)?
                .as_ref()
                .and_then(file_of)
                .map(|f| f.path)
                .filter(ConnState::is_slow)
                .unwrap_or(ConnState::Relay);
            node.confirm_relay(id, !deny, line)?;
            Ok(Output::new(
                json!({ "id": id, "allow": !deny }),
                if deny {
                    format!("[{}] 将等待直连", short_item(&id))
                } else {
                    format!("[{}] 将通过中转继续", short_item(&id))
                },
            ))
        }
        Command::Delete { id, everywhere } => {
            let id = resolve_item(node, &id)?;
            if !everywhere {
                node.delete(id)?;
                return Ok(Output::new(
                    json!({ "id": id, "everywhere": false, "delivered": null }),
                    format!("已从本机删除 [{}]（其他设备上的不受影响）", short_item(&id)),
                ));
            }
            delete_everywhere(node, ctx, id).await
        }
        Command::Settings => {
            let s = node.settings();
            Ok(Output::new(to_value(&s), settings_human(&s)))
        }
        Command::Set {
            relay_policy,
            slow_files,
            auto_download_limit,
            relay,
            server_url,
        } => {
            let mut s = node.settings();
            if let Some(p) = relay_policy {
                s.relay_policy = parse_policy(&p)?;
            }
            if let Some(f) = slow_files {
                s.slow_files = parse_slow_files(&f).map_err(CliError::usage)?;
            }
            if let Some(l) = auto_download_limit {
                s.auto_download_limit = parse_limit(&l).map_err(CliError::usage)?;
            }
            if let Some(r) = relay {
                s.relay = parse_relay(&r);
            }
            if let Some(u) = server_url {
                s.server_url = optional_url(&u);
            }
            node.set_settings(s).await?;
            let s = node.settings();
            Ok(Output::new(
                to_value(&s),
                format!("设置已保存\n{}", settings_human(&s)),
            ))
        }
        Command::Run => Err(CliError::new(
            "already_running",
            "这个数据目录已经有常驻进程在运行",
            exit::CHANNEL,
        )),
        Command::Stop => match &ctx.stop {
            Some(n) => {
                n.notify_one();
                Ok(Output::new(json!({ "stopped": true }), "常驻进程正在退出"))
            }
            None => Err(CliError::new(
                "not_running",
                "这个数据目录没有常驻进程在运行",
                exit::FAILED,
            )),
        },
    }
}

/// `official` / `iroh-public` / a relay url.
fn parse_relay(r: &str) -> RelayChoice {
    let t = r.trim();
    match t.to_ascii_lowercase().replace('_', "-").as_str() {
        "official" => RelayChoice::Official,
        "iroh-public" => RelayChoice::IrohPublic,
        _ => RelayChoice::Custom(t.to_string()),
    }
}

/// `official` / empty → `None` (the official server).
fn optional_url(u: &str) -> Option<String> {
    let t = u.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("official") {
        None
    } else {
        Some(t.to_string())
    }
}

/// Human description of the server client state.
fn server_human(st: &ferrybeam_core::ServerStatus) -> String {
    if !st.configured {
        return "未配置".to_string();
    }
    format!(
        "{}，{}，待投递 {} 条",
        if st.active {
            "启用"
        } else {
            "已配置但未启用（Offline 策略）"
        },
        if st.registered {
            "已登记"
        } else {
            "未登记"
        },
        st.pending_deliveries
    )
}

fn not_found(id: &ItemId) -> CliError {
    CliError::new(
        ErrorCode::NotFound.as_str(),
        format!("找不到条目 {}", short_item(id)),
        exit::FAILED,
    )
}

/// `info` (and `init` on an initialized directory).
pub fn info(node: &Node, ctx: &Ctx, init: bool) -> R {
    let device = node.device()?;
    let circle = node.circle()?;
    let settings = node.settings();
    let server = node.server_status();
    let mut data = json!({
        "device": to_value(&device),
        "server": to_value(&server),
        "circle_id": circle.id,
        "member_count": circle.members.len(),
        "leaving": circle.leaving,
        "settings": to_value(&settings),
        "data_dir": ctx.data_dir,
        "daemon": ctx.daemon,
    });
    if init {
        data["created"] = json!(false);
    }
    let mut human = String::new();
    if init {
        human.push_str("已初始化过，以下是本机信息\n");
    }
    human.push_str(&format!(
        "设备：{}（{}）\nID：{}\n中转：{}\n直连地址：{}\n设备圈：{}（{}）\n数据目录：{}\n常驻进程：{}\n服务端：{}\n{}",
        device.name,
        platform_str(device.platform),
        device.id,
        device.relay_url.as_deref().unwrap_or("（未连接）"),
        if device.direct_addrs.is_empty() {
            "（无）".to_string()
        } else {
            device.direct_addrs.join(", ")
        },
        circle.id,
        if circle.leaving {
            format!("{} 台设备，离开中", circle.members.len())
        } else {
            format!("{} 台设备", circle.members.len())
        },
        ctx.data_dir.display(),
        if ctx.daemon { "运行中" } else { "未运行" },
        server_human(&server),
        settings_human(&settings),
    ));
    Ok(Output::new(data, human))
}

async fn ticket(node: &Node, ctx: &Ctx, yes: bool, timeout: u64) -> R {
    let mut events = node.events();
    // The command line passes its code on as text.
    let ticket = node.create_pairing_ticket(TicketKind::Text).await?;
    if ctx.daemon {
        return Ok(Output::new(
            json!({ "ticket": ticket, "expires_in_secs": 600 }),
            format!(
                "{ticket}\n票据 10 分钟内有效、只能用一次。在另一台设备上运行 `ferrybeam pair <票据>`。\n本机已有其他设备时需要确认：用 `ferrybeam requests` 查看请求，`ferrybeam accept <编号>` 接受。"
            ),
        ));
    }
    ctx.out(
        format!("{ticket}\n（在另一台设备上运行 ferrybeam pair <票据>；等待配对…）"),
        Some(json!({ "ticket": ticket, "expires_in_secs": 600 })),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
    loop {
        let ev = tokio::select! {
            ev = events.recv() => ev,
            _ = tokio::time::sleep_until(deadline) => {
                return Err(CliError::new("timeout", "等待配对超时", exit::TIMEOUT));
            }
        };
        // Paired without a question (this device has no other device yet,
        // or it was the one that moved).
        if let Some(Event::Paired { device, name }) = &ev {
            let synced = node.wait_synced(ctx.sync_timeout).await;
            let circle = node.circle()?;
            return Ok(Output::new(
                json!({
                    "ticket": ticket,
                    "request": null,
                    "accepted": true,
                    "synced": synced,
                    "paired": { "device": device, "name": name },
                }),
                format!("已与 {name} 配对\n{}", circle_human(&circle)),
            ));
        }
        let Some(Event::PairingRequest {
            request_id,
            device,
            name,
            platform,
        }) = ev
        else {
            if ev.is_none() {
                return Err(ferrybeam_core::Error::Shutdown.into());
            }
            continue;
        };
        let accept = if yes {
            true
        } else {
            let q = format!(
                "{name}（{}，{}）请求加入，是否接受？[y/N] ",
                platform_str(platform),
                device.short()
            );
            ask(q).await
        };
        // Waits until the joiner confirmed (or the pairing was interrupted).
        node.respond_pairing_wait(request_id, accept).await?;
        let req = json!({ "request_id": request_id, "device": device, "name": name, "platform": platform });
        if !accept {
            return Ok(Output::new(
                json!({
                    "ticket": ticket,
                    "request": req,
                    "accepted": false,
                    "synced": null,
                    "paired": null,
                }),
                format!("已拒绝 {name}"),
            ));
        }
        let synced = node.wait_synced(ctx.sync_timeout).await;
        let circle = node.circle()?;
        return Ok(Output::new(
            json!({
                "ticket": ticket,
                "request": req,
                "accepted": true,
                "synced": synced,
                "paired": { "device": device, "name": name },
            }),
            format!("已接受 {name}\n{}", circle_human(&circle)),
        ));
    }
}

async fn ask(question: String) -> bool {
    tokio::task::spawn_blocking(move || {
        use std::io::Write;
        eprint!("{question}");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() {
            return false;
        }
        matches!(
            line.trim().to_ascii_lowercase().as_str(),
            "y" | "yes" | "是"
        )
    })
    .await
    .unwrap_or(false)
}

async fn send(
    node: &Node,
    ctx: &Ctx,
    paths: Vec<std::path::PathBuf>,
    to: Vec<String>,
    linger: Option<u64>,
    idle_timeout: u64,
) -> R {
    let to = send_to(node, &to)?;
    // Subscribe first so no upload event is missed.
    let mut events = node.events();
    let ids = prepare_send(node, ctx, paths, to).await?;
    let delivered = wait_delivery(node, ctx, &ids).await;
    let mut all_downloaded = None;
    if !ctx.daemon {
        // The sender must stay online while the recipients download.
        match linger {
            Some(0) => {}
            Some(secs) => {
                ctx.progress(format!("保持在线以便对方下载，{secs} 秒后退出…"));
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(secs)) => {}
                    _ = tokio::signal::ctrl_c() => {}
                }
            }
            None => {
                all_downloaded = Some(
                    wait_fetched(
                        node,
                        ctx,
                        &ids,
                        &mut events,
                        Duration::from_secs(idle_timeout),
                    )
                    .await?,
                );
            }
        }
    }
    // Read the items last: their delivery states are part of the result.
    let mut items: Vec<TimelineItem> = Vec::new();
    for id in &ids {
        if let Some(it) = node.item(*id)? {
            items.push(it);
        }
    }
    let total: u64 = items.iter().filter_map(file_of).map(|f| f.size).sum();
    let mut human = format!(
        "已发送 {} 个文件，共 {}{}",
        ids.len(),
        human_size(total),
        delivered_note(delivered)
    );
    match all_downloaded {
        Some(true) => human.push_str("，接收设备均已取走文件"),
        Some(false) => human.push_str("，还有接收设备没取走文件"),
        None => {}
    }
    for it in &items {
        human.push_str(&format!("\n  {}", format_item(it).replace('\n', "\n  ")));
    }
    Ok(Output::new(
        json!({ "ids": ids, "items": to_value(&items), "total_bytes": total, "delivered": delivered,
                "all_downloaded": all_downloaded }),
        human,
    ))
}

/// `delete --everywhere`: deletes here and sends a retraction to the other
/// devices involved. One-shot mode waits for the retraction to be handed
/// over.
async fn delete_everywhere(node: &Node, ctx: &Ctx, id: ItemId) -> R {
    let item = node.item(id)?.ok_or_else(|| not_found(&id))?;
    let members: Vec<DeviceId> = node.circle()?.members.iter().map(|m| m.id).collect();
    let me = node.device()?.id;
    let others: Vec<String> = std::iter::once((item.id.author, item.author_name.clone()))
        .chain(item.recipients.iter().map(|r| (r.device, r.name.clone())))
        .filter(|(d, _)| *d != me && members.contains(d))
        .map(|(_, n)| n)
        .collect();
    let retraction = node.delete_everywhere(id)?;
    let mut delivered = None;
    if let (false, Some(r)) = (ctx.daemon, retraction) {
        ctx.progress("等待撤回送达其他当事设备…");
        let ok = node.wait_delivered(vec![r], ctx.sync_timeout).await;
        if !ok {
            ctx.progress(format!(
                "提示：{} 秒内没能把撤回交给每台当事设备（对方可能离线）；撤回已保存，本机下次在线时继续投递",
                ctx.sync_timeout.as_secs()
            ));
        }
        delivered = Some(ok);
    }
    let human = if others.is_empty() {
        format!(
            "已删除 [{}]（没有其他在册的当事设备需要通知）",
            short_item(&id)
        )
    } else {
        format!(
            "已删除 [{}]，并向 {} 发出撤回{}",
            short_item(&id),
            others.join("、"),
            delivered_note(delivered)
        )
    };
    Ok(Output::new(
        json!({ "id": id, "everywhere": true, "delivered": delivered }),
        human,
    ))
}

/// Runs `send_files`, reporting its hashing phase (`send_preparing`
/// events): human progress lines, or the events themselves as JSON lines.
async fn prepare_send(
    node: &Node,
    ctx: &Ctx,
    paths: Vec<std::path::PathBuf>,
    to: SendTo,
) -> Result<Vec<ItemId>, CliError> {
    let mut events = node.events();
    let fut = node.send_files(paths, to);
    tokio::pin!(fut);
    let mut mine: Option<u64> = None;
    let mut last = Instant::now() - Duration::from_secs(60);
    let mut report = |ev: Event| {
        let Event::SendPreparing {
            send_id,
            files_done,
            files_total,
            bytes_done,
            bytes_total,
        } = ev
        else {
            return;
        };
        // Concurrent sends are told apart by `send_id`; ours is the first
        // one that shows up after the call started.
        if *mine.get_or_insert(send_id) != send_id {
            return;
        }
        let finished = bytes_done == bytes_total && files_done == files_total;
        if !finished && last.elapsed() < Duration::from_millis(500) {
            return;
        }
        last = Instant::now();
        let pct = if bytes_total > 0 {
            bytes_done as f64 * 100.0 / bytes_total as f64
        } else {
            100.0
        };
        let human = format!(
            "正在准备发送（计算校验值）：{files_done}/{files_total} 个文件，{pct:.1}%（{} / {}）",
            human_size(bytes_done),
            human_size(bytes_total)
        );
        (ctx.note)(Note::Progress(human));
        (ctx.note)(Note::Out(String::new(), Some(to_value(&ev))));
    };
    loop {
        tokio::select! {
            r = &mut fut => {
                // The final event is emitted just before `send_files` returns.
                while let Some(ev) = events.try_recv() {
                    report(ev);
                }
                return Ok(r?);
            }
            ev = events.recv() => match ev {
                Some(ev) => report(ev),
                None => continue,
            },
        }
    }
}

/// Where the deliveries of a one-shot `send` stand.
#[derive(Debug, PartialEq, Eq)]
struct FetchStatus {
    /// No delivery can make progress any more.
    finished: bool,
    /// Every delivery is `delivered` (for a file: the recipient has all of
    /// it).
    all_fetched: bool,
    /// Recipients with a delivery that can still progress (names, sorted,
    /// no duplicates).
    waiting_for: Vec<String>,
}

/// Judges the deliveries (recipient name, state) of the sent files.
/// `waiting` / `sent` can still become `delivered`;
/// `expired` / `cancelled` / `refused` cannot.
fn fetch_status(deliveries: impl IntoIterator<Item = (String, DeliveryState)>) -> FetchStatus {
    let mut all_fetched = true;
    let mut waiting_for = Vec::new();
    for (name, state) in deliveries {
        match state {
            DeliveryState::Delivered => {}
            DeliveryState::Waiting | DeliveryState::Sent => {
                all_fetched = false;
                waiting_for.push(name);
            }
            DeliveryState::Expired | DeliveryState::Cancelled | DeliveryState::Refused => {
                all_fetched = false;
            }
        }
    }
    waiting_for.sort();
    waiting_for.dedup();
    FetchStatus {
        finished: waiting_for.is_empty(),
        all_fetched,
        waiting_for,
    }
}

/// The (recipient name, state) of every delivery of these items; a
/// message deleted meanwhile counts as one delivery that cannot progress.
fn deliveries_of(node: &Node, ids: &[ItemId]) -> Result<Vec<(String, DeliveryState)>, CliError> {
    let mut out = Vec::new();
    for id in ids {
        match node.item(*id)? {
            Some(item) => {
                for d in &item.deliveries {
                    let name = item
                        .recipients
                        .iter()
                        .find(|r| r.device == d.device)
                        .map(|r| r.name.clone())
                        .unwrap_or_else(|| d.device.short());
                    out.push((name, d.state));
                }
            }
            None => out.push((String::new(), DeliveryState::Cancelled)),
        }
    }
    Ok(out)
}

/// One-shot `send`: stays online until every recipient has fetched every
/// file (each delivery `delivered`: `true`), until no delivery can progress
/// any more (`false`), or until nothing happened to these files for
/// `idle` (no upload running, no delivery state change) / Ctrl-C
/// (`false`). A recipient that fetches a file from another recipient
/// reports it to this device (`file_done`), which also makes it `delivered`.
async fn wait_fetched(
    node: &Node,
    ctx: &Ctx,
    ids: &[ItemId],
    events: &mut ferrybeam_core::EventStream,
    idle: Duration,
) -> Result<bool, CliError> {
    let mut names: HashMap<ItemId, String> = HashMap::new();
    let mut peers: HashMap<DeviceId, String> = HashMap::new();
    for id in ids {
        if let Some(it) = node.item(*id)? {
            for r in &it.recipients {
                peers.insert(r.device, r.name.clone());
            }
            if let Some(f) = file_of(&it) {
                names.insert(*id, f.rel_path.clone().unwrap_or_else(|| f.name.clone()));
            }
        }
    }
    let mut last = deliveries_of(node, ids)?;
    let status = fetch_status(last.clone());
    if status.finished {
        return Ok(status.all_fetched);
    }
    ctx.progress(format!(
        "保持在线，等接收设备取走文件：{}（Ctrl-C 退出）…",
        status.waiting_for.join("、")
    ));
    let mut last_activity = Instant::now();
    let mut last_print: HashMap<u64, Instant> = HashMap::new();
    loop {
        let now = deliveries_of(node, ids)?;
        if now != last {
            last_activity = Instant::now();
            last = now;
        }
        let status = fetch_status(last.clone());
        if status.finished {
            return Ok(status.all_fetched);
        }
        if node.uploads().iter().any(|u| names.contains_key(&u.item)) {
            last_activity = Instant::now();
        } else if last_activity.elapsed() >= idle {
            ctx.progress(format!(
                "{} 秒内没有设备在下载，退出（尚未取走：{}）",
                idle.as_secs(),
                status.waiting_for.join("、")
            ));
            return Ok(false);
        }
        tokio::select! {
            ev = events.recv() => match ev {
                Some(Event::UploadProgress { upload_id, item, peer, state, bytes_sent, total, path }) => {
                    if let Some(name) = names.get(&item) {
                        last_activity = Instant::now();
                        let due = last_print
                            .get(&upload_id)
                            .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
                        if due || state != UploadState::Sending {
                            last_print.insert(upload_id, Instant::now());
                            let to = peers.get(&peer).cloned().unwrap_or_else(|| peer.short());
                            ctx.progress(upload_line(name, &to, state, bytes_sent, total, path));
                        }
                    }
                }
                Some(_) => {}
                None => return Ok(false),
            },
            _ = tokio::time::sleep(Duration::from_millis(500)) => {}
            _ = tokio::signal::ctrl_c() => return Ok(false),
        }
    }
}

/// Human line for an upload progress event.
pub fn upload_line(
    name: &str,
    to: &str,
    state: UploadState,
    sent: u64,
    total: u64,
    path: ConnState,
) -> String {
    let pct = if total > 0 {
        sent as f64 * 100.0 / total as f64
    } else {
        100.0
    };
    let st = match state {
        UploadState::Sending => "上传中",
        UploadState::Done => "上传完成",
        UploadState::Aborted => "上传中断",
    };
    format!(
        "{st} {name} → {to}：{pct:.1}%（{} / {}，{}）",
        human_size(sent),
        human_size(total),
        conn_label(path)
    )
}

fn file_of(item: &TimelineItem) -> Option<&ferrybeam_core::FileItem> {
    match &item.content {
        ItemContent::File(f) => Some(f),
        _ => None,
    }
}

async fn download(
    node: &Node,
    ctx: &Ctx,
    id: ItemId,
    no_wait: bool,
    allow_relay: bool,
    timeout: Option<Duration>,
) -> R {
    let mut events = node.events();
    let item = node.item(id)?.ok_or_else(|| not_found(&id))?;
    let f = file_of(&item).ok_or_else(|| {
        CliError::new(
            ErrorCode::NotFound.as_str(),
            "这个条目不是文件",
            exit::FAILED,
        )
    })?;
    if f.state == FileState::Local {
        return Err(CliError::new(
            ErrorCode::InvalidState.as_str(),
            "本机就是这个文件的发送方",
            exit::FAILED,
        ));
    }
    let start_bytes = f.bytes_done;
    if f.state != FileState::Done || !f.local_path.as_deref().is_some_and(Path::exists) {
        match node.download(id) {
            Ok(()) => {}
            Err(e) if e.code() == ErrorCode::InvalidState => {}
            Err(e) => return Err(e.into()),
        }
    }
    let started = Instant::now();
    let deadline = timeout.map(|t| tokio::time::Instant::now() + t);
    let mut was_active = false;
    let mut last_print = Instant::now() - Duration::from_secs(60);
    let mut last_state = None;
    let mut first_bytes: Option<u64> = None;
    let mut asked_relay = false;
    loop {
        let item = node.item(id)?.ok_or_else(|| not_found(&id))?;
        let f = file_of(&item).ok_or_else(|| not_found(&id))?.clone();
        if f.state.is_active() {
            was_active = true;
        }
        let finished = |extra: &str| {
            let secs = started.elapsed().as_secs_f64();
            let human = format!("{}{extra}", format_item(&item));
            Output::new(
                json!({ "item": to_value(&item), "elapsed_secs": secs, "resumed_from": first_bytes.unwrap_or(start_bytes) }),
                human,
            )
        };
        match f.state {
            FileState::Done => return Ok(finished("")),
            FileState::Failed | FileState::SourceUnavailable => {
                let code = f
                    .error_code
                    .map(|c| c.as_str().to_string())
                    .unwrap_or_else(|| "failed".into());
                return Err(CliError::new(
                    &code,
                    format!(
                        "下载失败：{}（{}）",
                        state_label(f.state),
                        f.error.unwrap_or_default()
                    ),
                    exit::FAILED,
                ));
            }
            FileState::Remote if was_active => {
                return Err(CliError::new("canceled", "下载已被取消", exit::FAILED));
            }
            FileState::NeedRelayConfirm => {
                if allow_relay {
                    // The line may change between the look and the answer;
                    // the next round of this loop answers again.
                    let line = if f.path.is_slow() {
                        f.path
                    } else {
                        ConnState::Relay
                    };
                    match node.confirm_relay(id, true, line) {
                        Err(e) if e.code() == ErrorCode::InvalidState => {}
                        other => other?,
                    }
                } else if !ctx.daemon {
                    return Err(CliError::new(
                        "relay_confirm_needed",
                        format!(
                            "文件 {}（{}）需要通过中转传输。用 --allow-relay 同意，或改为等待直连",
                            f.name,
                            human_size(f.size)
                        ),
                        exit::NEEDS_ACTION,
                    ));
                } else if !asked_relay {
                    asked_relay = true;
                    ctx.progress(format!(
                        "需要确认走中转：运行 `ferrybeam confirm-relay {}`（或加 --deny 等直连）",
                        short_item(&id)
                    ));
                }
            }
            _ => {}
        }
        if no_wait {
            return Ok(finished(""));
        }
        if last_state != Some(f.state) || last_print.elapsed() >= Duration::from_secs(2) {
            last_state = Some(f.state);
            last_print = Instant::now();
            let pct = if f.size > 0 {
                f.bytes_done as f64 * 100.0 / f.size as f64
            } else {
                100.0
            };
            let path = if f.path == ConnState::Offline {
                String::new()
            } else {
                format!("，{}", conn_label(f.path))
            };
            ctx.progress(format!(
                "{} {}：{:.1}%（{} / {}）{}",
                state_label(f.state),
                f.name,
                pct,
                human_size(f.bytes_done),
                human_size(f.size),
                path
            ));
        }
        let wait = tokio::time::sleep(Duration::from_millis(1000));
        tokio::select! {
            ev = events.recv() => {
                if let Some(Event::TransferProgress { item, bytes_done, state, .. }) = ev {
                    if item == id && state == FileState::Downloading && first_bytes.is_none() {
                        first_bytes = Some(bytes_done);
                    }
                }
            }
            _ = wait => {}
            _ = async { match deadline { Some(d) => tokio::time::sleep_until(d).await, None => std::future::pending().await } } => {
                return Err(CliError::new(
                    "timeout",
                    format!("等待下载超时（当前：{}，{}）", state_label(f.state), human_size(f.bytes_done)),
                    exit::TIMEOUT,
                ));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st(v: &[(&str, DeliveryState)]) -> FetchStatus {
        fetch_status(v.iter().map(|(n, s)| (n.to_string(), *s)))
    }

    #[test]
    fn send_waits_until_every_recipient_fetched() {
        use DeliveryState::*;
        // Sent (B knows of the file but lacks some of it): still waiting
        // for B.
        let s = st(&[("B", Sent), ("C", Delivered)]);
        assert!(!s.finished && !s.all_fetched);
        assert_eq!(s.waiting_for, vec!["B".to_string()]);
        // Two files, B has one of them: B once in the list.
        let s = st(&[("B", Delivered), ("B", Waiting), ("C", Sent)]);
        assert_eq!(s.waiting_for, vec!["B".to_string(), "C".to_string()]);
        let s = st(&[("B", Delivered), ("C", Delivered)]);
        assert_eq!(
            s,
            FetchStatus {
                finished: true,
                all_fetched: true,
                waiting_for: vec![]
            }
        );
    }

    #[test]
    fn deliveries_that_cannot_progress_end_the_wait_unsuccessfully() {
        use DeliveryState::*;
        for dead in [Expired, Cancelled, Refused] {
            let s = st(&[("B", Delivered), ("C", dead)]);
            assert!(s.finished && !s.all_fetched, "{dead:?}");
        }
        // ... but only once nothing else can progress.
        let s = st(&[("B", Sent), ("C", Cancelled)]);
        assert!(!s.finished);
    }

    fn dev(b: u8) -> DeviceId {
        DeviceId::from_bytes([b; 32])
    }

    #[test]
    fn devices_by_id_prefix_or_name() {
        let known = vec![
            (dev(0xab), "laptop".to_string()),
            (dev(0xac), "phone".to_string()),
            (dev(0x12), "phone".to_string()),
        ];
        assert_eq!(pick_device(&known, "laptop").unwrap(), dev(0xab));
        assert_eq!(pick_device(&known, "abab").unwrap(), dev(0xab));
        assert_eq!(pick_device(&known, "ACAC").unwrap(), dev(0xac));
        assert_eq!(
            pick_device(&known, &dev(0x12).to_string()).unwrap(),
            dev(0x12)
        );
        // The same name twice: ambiguous, both listed.
        let e = pick_device(&known, "phone").unwrap_err();
        assert_eq!(e.code, "usage");
        assert!(
            e.message.contains("acacacac") && e.message.contains("12121212"),
            "{}",
            e.message
        );
        // Too short a prefix is taken as a name.
        let e = pick_device(&known, "ab").unwrap_err();
        assert_eq!(e.code, "not_member");
        assert!(e.message.contains("laptop"), "{}", e.message);
        let e = pick_device(&known, "tablet").unwrap_err();
        assert_eq!((e.code.as_str(), e.exit), ("not_member", exit::FAILED));
    }
}
