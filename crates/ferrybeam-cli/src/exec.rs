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
    Plan, RelayChoice, RelayPolicy, Scope, SendTo, SlowFiles, TicketKind, TimelineItem,
    UploadState,
};
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::cli::{parse_limit, parse_slow_files, Command};
use crate::output::{
    conn_label, enum_str, exit, format_item, human_size, human_time, platform_str,
    recipients_human, short_item, state_label, CliError, Output, ShortItem,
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

/// `1 file`, `2 files`.
fn count(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("{n} {one}")
    } else {
        format!("{n} {many}")
    }
}

fn needs_daemon(what: &str) -> CliError {
    CliError::new(
        "needs_daemon",
        format!("{what} needs the daemon: run `ferrybeam run` in another terminal first"),
        exit::USAGE,
    )
}

/// Waits in one-shot mode until the other members have this device's
/// roster (membership changes, device info). `None` = not waited
/// (long-running process, or no other member).
async fn ledger_sync(node: &Node, ctx: &Ctx) -> Result<Option<bool>, CliError> {
    if ctx.daemon {
        return Ok(None);
    }
    if node.circle()?.members.len() <= 1 {
        return Ok(None);
    }
    ctx.progress("Waiting for online devices to sync…");
    let ok = node.wait_synced(ctx.sync_timeout).await;
    if !ok {
        ctx.progress(format!(
            "Note: could not confirm the sync within {} seconds (peers may be offline); saved, it syncs automatically on the next connection",
            ctx.sync_timeout.as_secs()
        ));
    }
    Ok(Some(ok))
}

fn synced_note(s: Option<bool>) -> &'static str {
    match s {
        Some(true) => ", synced to online devices",
        Some(false) => ", sync not confirmed yet",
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
    ctx.progress("Waiting for delivery to the receiving devices…");
    let ok = node.wait_delivered(ids.to_vec(), ctx.sync_timeout).await;
    if !ok {
        ctx.progress(format!(
            "Note: could not hand it to every receiving device within {} seconds (they may be offline); the message is saved and delivery continues the next time this device is online",
            ctx.sync_timeout.as_secs()
        ));
    }
    Some(ok)
}

fn delivered_note(s: Option<bool>) -> &'static str {
    match s {
        Some(true) => ", handed to every receiving device",
        Some(false) => ", not yet handed to every receiving device",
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
            "an item ID is either the full form <device ID>:<sequence> or the short form <device ID prefix>:<short code> (as shown by timeline): {s}"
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
            format!("no item {s} in the timeline"),
            exit::FAILED,
        )),
        n => {
            let list = found
                .iter()
                .take(10)
                .map(|id| format!("\n  {id}"))
                .collect::<String>();
            let more = if n > 10 {
                format!("\n  …{n} in total")
            } else {
                String::new()
            };
            Err(CliError::usage(format!(
                "item ID {s} is ambiguous, it could be:{list}{more}\nuse the full ID, or a longer prefix / short code"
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
            .map(|(id, name)| format!("{name} ({})", id.short()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match candidates.len() {
        1 => Ok(candidates[0].0),
        0 => Err(CliError::new(
            ErrorCode::NotMember.as_str(),
            format!(
                "no device {s}; known devices: {}",
                list(&known.iter().collect::<Vec<_>>())
            ),
            exit::FAILED,
        )),
        _ => Err(CliError::usage(format!(
            "device {s} is ambiguous: {}; use the ID or a longer ID prefix",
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
    RelayPolicy::from_str(s).map_err(|_| CliError::usage(format!("unknown relay policy: {s}")))
}

fn to_value<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// Human description of the settings.
fn settings_human(s: &ferrybeam_core::Settings) -> String {
    format!(
        "Relay policy: {}\nFiles over slow links: {}\nAuto download limit: {}\nRelay: {}\nServer: {}",
        enum_str(&s.relay_policy),
        match s.slow_files {
            SlowFiles::AskAbove(n) => format!("ask above {}", human_size(n)),
            SlowFiles::Unlimited => "never ask".to_string(),
            SlowFiles::Never => "not allowed, direct connection only".to_string(),
        },
        match s.auto_download_limit {
            None => "no limit".to_string(),
            Some(0) => "0 (all downloads manual)".to_string(),
            Some(n) => human_size(n),
        },
        match &s.relay {
            RelayChoice::Official => "official relay",
            RelayChoice::IrohPublic => "iroh public relays",
            RelayChoice::Custom(url) => url,
        },
        s.server_url.as_deref().unwrap_or("official server"),
    )
}

/// Human description of the plan.
pub fn plan_human(plan: Option<&Plan>) -> String {
    let Some(plan) = plan else {
        return "FerryBeam Plus: not active".to_string();
    };
    let mut s = format!(
        "FerryBeam Plus: active until {}",
        human_time(plan.expires_at_ms)
    );
    if let Some(cap) = plan.relay_file_cap {
        s.push_str(&format!(
            "\nFiles over the official relay: up to {}",
            human_size(cap)
        ));
    }
    s
}

/// In one-shot mode, waits until the server answered the registration,
/// which is what brings the current plan.
async fn server_answer(node: &Node, ctx: &Ctx) {
    if ctx.daemon || !node.server_status().active {
        return;
    }
    let deadline = Instant::now() + ctx.sync_timeout;
    while !node.server_status().registered {
        if Instant::now() >= deadline {
            ctx.progress("Note: the server did not answer; showing what this device last knew");
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// `redeem` failures in terms of the code (the general wording of
/// `unsupported` and `network` says too little here).
fn redeem_error(e: ferrybeam_core::Error) -> CliError {
    let summary = match e.code() {
        ErrorCode::Unsupported => {
            "no server is in use, so codes cannot be redeemed; check the server and the relay policy with `ferrybeam settings`"
        }
        ErrorCode::Network => {
            "the code could not be checked: the server cannot be reached or refused the request; try again later"
        }
        _ => return e.into(),
    };
    CliError::new(e.code().as_str(), format!("{summary} ({e})"), exit::FAILED)
}

/// Human description of the storage usage.
fn storage_human(u: &ferrybeam_core::StorageUsage) -> String {
    let mut s = format!(
        "FerryBeam uses: {}\n  Received files: {}, {}\n  Files kept for sending: {}, {}\n  Of these, exported: {}, {}\n  Partial downloads: {}",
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
            "\nDisk free: {} / {}",
            human_size(free),
            human_size(total)
        ));
    }
    if u.over_limit {
        s.push_str("\nNote: FerryBeam uses a lot of space; free some with cleanup");
    }
    if u.low_space {
        s.push_str("\nNote: the disk is low on free space");
    }
    s
}

/// Human description of a cleanup result.
fn cleanup_human(verb: &str, r: &ferrybeam_core::CleanupReport) -> String {
    let mut s = format!(
        "{verb} {}, {}",
        count(r.files, "file", "files"),
        human_size(r.bytes)
    );
    if r.busy > 0 {
        s.push_str(&format!("; skipped {} in transfer", r.busy));
    }
    if r.kept_for_peers > 0 {
        s.push_str(&format!(
            "; kept {} sent from this device that a device has not fetched yet",
            r.kept_for_peers
        ));
    }
    s
}

/// Human description of the circle.
pub fn circle_human(c: &ferrybeam_core::Circle) -> String {
    let mut s = format!(
        "Circle ({})",
        count(c.members.len() as u64, "device", "devices")
    );
    for m in &c.members {
        let state = if m.is_self {
            "this device".to_string()
        } else {
            let mut st = conn_label(m.state).to_string();
            if m.in_sync {
                st.push_str(", synced");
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
            ctx.progress("Connecting to the other device… (if it already has other devices, waiting for its confirmation)");
            node.pair(&ticket).await?;
            let synced = ledger_sync(node, ctx).await?;
            let circle = node.circle()?;
            let human = format!("Paired{}\n{}", synced_note(synced), circle_human(&circle));
            Ok(Output::new(
                json!({ "circle": to_value(&circle), "synced": synced }),
                human,
            ))
        }
        Command::Requests => {
            if !ctx.daemon {
                return Err(needs_daemon("Listing join requests"));
            }
            let reqs = node.pending_pairing_requests();
            let mut human = if reqs.is_empty() {
                "No join requests waiting for an answer".to_string()
            } else {
                "Join requests waiting for an answer:".to_string()
            };
            for r in &reqs {
                human.push_str(&format!(
                    "\n  #{}  {} ({}, {})",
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
                return Err(needs_daemon("Answering join requests"));
            }
            node.respond_pairing_wait(request_id, accept).await?;
            Ok(Output::new(
                json!({ "request_id": request_id, "accepted": accept }),
                if accept {
                    format!("Accepted request #{request_id}")
                } else {
                    format!("Rejected request #{request_id}")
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
                format!("This device is now named {name}{}", synced_note(synced)),
            ))
        }
        Command::Remove { device } => {
            let id = resolve_device(node, &device)?;
            node.remove_member(id).await?;
            let synced = ledger_sync(node, ctx).await?;
            Ok(Output::new(
                json!({ "removed": id, "synced": synced }),
                format!("Removed device {}{}", id.short(), synced_note(synced)),
            ))
        }
        Command::Leave => {
            node.leave_circle().await?;
            let circle = node.circle()?;
            Ok(Output::new(
                json!({ "member_count": circle.members.len() }),
                "Left the circle; this device is now connected to no other device".to_string(),
            ))
        }
        Command::Text { text, to } => {
            let text = text.join(" ");
            let to = send_to(node, &to)?;
            let id = node.send_text(&text, to)?;
            let delivered = wait_delivery(node, ctx, &[id]).await;
            let mut human = format!("Sent [{}]{}", short_item(&id), delivered_note(delivered));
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
                "The timeline is empty".to_string()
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
                    .push_str(&format!("\nCopied to {}", path.display()));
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
                    "give a cleanup condition: --older-than-days N, --exported, or --all",
                ));
            }
            let rule = ferrybeam_core::CleanupRule {
                older_than: older_than_days.map(|d| Duration::from_secs(d * 24 * 3600)),
                exported_only: exported,
            };
            let r = node.cleanup(rule, dry_run)?;
            let verb = if dry_run { "Would delete" } else { "Deleted" };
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
                cleanup_human("Deleted", &r),
            ))
        }
        Command::Cancel { id } => {
            let id = resolve_item(node, &id)?;
            node.cancel(id)?;
            Ok(Output::new(
                json!({ "id": id }),
                format!("Cancelled download [{}]", short_item(&id)),
            ))
        }
        Command::ConfirmRelay { id, deny } => {
            let id = resolve_item(node, &id)?;
            // One answer per file, for every slow line.
            node.confirm_relay(id, !deny)?;
            Ok(Output::new(
                json!({ "id": id, "allow": !deny }),
                if deny {
                    format!("[{}] will wait for a direct connection", short_item(&id))
                } else {
                    format!(
                        "[{}] will continue over a slow link (relay or Bluetooth)",
                        short_item(&id)
                    )
                },
            ))
        }
        Command::Delete { id, everywhere } => {
            let id = resolve_item(node, &id)?;
            if !everywhere {
                node.delete(id)?;
                return Ok(Output::new(
                    json!({ "id": id, "everywhere": false, "delivered": null }),
                    format!(
                        "Deleted [{}] from this device (other devices are not affected)",
                        short_item(&id)
                    ),
                ));
            }
            delete_everywhere(node, ctx, id).await
        }
        Command::Plan => {
            server_answer(node, ctx).await;
            let plan = node.plan();
            Ok(Output::new(
                json!({ "plan": to_value(&plan) }),
                plan_human(plan.as_ref()),
            ))
        }
        Command::Redeem { code } => {
            let plan = node.redeem_code(&code).await.map_err(redeem_error)?;
            Ok(Output::new(
                json!({ "plan": to_value(&plan) }),
                format!(
                    "Code redeemed; the other devices of the circle learn it from the server\n{}",
                    plan_human(Some(&plan))
                ),
            ))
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
                format!("Settings saved\n{}", settings_human(&s)),
            ))
        }
        Command::Run => Err(CliError::new(
            "already_running",
            "a daemon is already running for this data directory",
            exit::CHANNEL,
        )),
        Command::Stop => match &ctx.stop {
            Some(n) => {
                n.notify_one();
                Ok(Output::new(
                    json!({ "stopped": true }),
                    "The daemon is exiting",
                ))
            }
            None => Err(CliError::new(
                "not_running",
                "no daemon is running for this data directory",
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
        return "not configured".to_string();
    }
    format!(
        "{}, {}, {} pending deliveries",
        if st.active {
            "enabled"
        } else {
            "configured but not enabled (offline policy)"
        },
        if st.registered {
            "registered"
        } else {
            "not registered"
        },
        st.pending_deliveries
    )
}

fn not_found(id: &ItemId) -> CliError {
    CliError::new(
        ErrorCode::NotFound.as_str(),
        format!("item {} not found", short_item(id)),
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
        "member_count": circle.members.len(),
        "settings": to_value(&settings),
        "data_dir": ctx.data_dir,
        "daemon": ctx.daemon,
    });
    if init {
        data["created"] = json!(false);
    }
    let mut human = String::new();
    if init {
        human.push_str("Already initialized; this device's info follows\n");
    }
    human.push_str(&format!(
        "Device: {} ({})\nID: {}\nConnected relay: {}\nDirect addresses: {}\nCircle: {}\nData directory: {}\nDaemon: {}\nServer status: {}\n{}",
        device.name,
        platform_str(device.platform),
        device.id,
        device.relay_url.as_deref().unwrap_or("(not connected)"),
        if device.direct_addrs.is_empty() {
            "(none)".to_string()
        } else {
            device.direct_addrs.join(", ")
        },
        count(circle.members.len() as u64, "device", "devices"),
        ctx.data_dir.display(),
        if ctx.daemon { "running" } else { "not running" },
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
                "{ticket}\nThe ticket is valid for 10 minutes and works once. Run `ferrybeam pair <ticket>` on the other device.\nIf this device already has other devices, confirmation is needed: list requests with `ferrybeam requests`, accept with `ferrybeam accept <number>`."
            ),
        ));
    }
    ctx.out(
        format!(
            "{ticket}\n(run ferrybeam pair <ticket> on the other device; waiting for pairing…)"
        ),
        Some(json!({ "ticket": ticket, "expires_in_secs": 600 })),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout);
    loop {
        let ev = tokio::select! {
            ev = events.recv() => ev,
            _ = tokio::time::sleep_until(deadline) => {
                return Err(CliError::new("timeout", "timed out waiting for pairing", exit::TIMEOUT));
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
                format!("Paired with {name}\n{}", circle_human(&circle)),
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
                "{name} ({}, {}) asks to join. Accept? [y/N] ",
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
                format!("Rejected {name}"),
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
            format!("Accepted {name}\n{}", circle_human(&circle)),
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
                ctx.progress(format!(
                    "Staying online so the recipients can download; exiting in {secs} seconds…"
                ));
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
        "Sent {}, {} in total{}",
        count(ids.len() as u64, "file", "files"),
        human_size(total),
        delivered_note(delivered)
    );
    match all_downloaded {
        Some(true) => human.push_str(", every receiving device has fetched the files"),
        Some(false) => human.push_str(", some receiving devices have not fetched the files"),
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
        ctx.progress("Waiting for the retraction to reach the other devices involved…");
        let ok = node.wait_delivered(vec![r], ctx.sync_timeout).await;
        if !ok {
            ctx.progress(format!(
                "Note: could not hand the retraction to every device involved within {} seconds (they may be offline); the retraction is saved and delivery continues the next time this device is online",
                ctx.sync_timeout.as_secs()
            ));
        }
        delivered = Some(ok);
    }
    let human = if others.is_empty() {
        format!(
            "Deleted [{}] (no other device involved is still a member, so there is nobody to tell)",
            short_item(&id)
        )
    } else {
        format!(
            "Deleted [{}] and sent a retraction to {}{}",
            short_item(&id),
            others.join(", "),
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
            "Preparing to send (computing checksums): {files_done}/{files_total} files, {pct:.1}% ({} / {})",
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
        "Staying online until the receiving devices fetch the files: {} (Ctrl-C to exit)…",
        status.waiting_for.join(", ")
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
                "No device downloaded for {} seconds, exiting (not fetched yet: {})",
                idle.as_secs(),
                status.waiting_for.join(", ")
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
        UploadState::Sending => "Uploading",
        UploadState::Done => "Upload done",
        UploadState::Aborted => "Upload aborted",
    };
    format!(
        "{st} {name} → {to}: {pct:.1}% ({} / {}, {})",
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
            "this item is not a file",
            exit::FAILED,
        )
    })?;
    if f.state == FileState::Local {
        return Err(CliError::new(
            ErrorCode::InvalidState.as_str(),
            "this device is the sender of this file",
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
                        "download failed: {} ({})",
                        state_label(f.state),
                        f.error.unwrap_or_default()
                    ),
                    exit::FAILED,
                ));
            }
            FileState::Remote if was_active => {
                return Err(CliError::new(
                    "canceled",
                    "the download was cancelled",
                    exit::FAILED,
                ));
            }
            FileState::NeedRelayConfirm => {
                if allow_relay {
                    node.confirm_relay(id, true)?;
                } else if !ctx.daemon {
                    return Err(CliError::new(
                        "relay_confirm_needed",
                        format!(
                            "file {} ({}) needs to transfer over the relay. Agree with --allow-relay, or wait for a direct connection instead",
                            f.name,
                            human_size(f.size)
                        ),
                        exit::NEEDS_ACTION,
                    ));
                } else if !asked_relay {
                    asked_relay = true;
                    ctx.progress(format!(
                        "Relay confirmation needed: run `ferrybeam confirm-relay {}` (or add --deny to wait for a direct connection)",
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
                format!(", {}", conn_label(f.path))
            };
            ctx.progress(format!(
                "{} {}: {:.1}% ({} / {}){}",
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
                    format!("timed out waiting for the download (now: {}, {})", state_label(f.state), human_size(f.bytes_done)),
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
    fn send_waits_until_every_recipient_fetched_or_nothing_can_progress() {
        use DeliveryState::*;
        // Deliveries, then: finished, all fetched, still waiting for.
        type Case<'a> = (&'a [(&'a str, DeliveryState)], bool, bool, &'a [&'a str]);
        let cases: &[Case] = &[
            // Sent: B knows of the file but lacks some of it.
            (&[("B", Sent), ("C", Delivered)], false, false, &["B"]),
            // Two files, B has one of them: B once in the list.
            (
                &[("B", Delivered), ("B", Waiting), ("C", Sent)],
                false,
                false,
                &["B", "C"],
            ),
            (&[("B", Delivered), ("C", Delivered)], true, true, &[]),
            // Deliveries that cannot progress end the wait unsuccessfully ...
            (&[("B", Delivered), ("C", Expired)], true, false, &[]),
            (&[("B", Delivered), ("C", Cancelled)], true, false, &[]),
            (&[("B", Delivered), ("C", Refused)], true, false, &[]),
            // ... but only once nothing else can progress.
            (&[("B", Sent), ("C", Cancelled)], false, false, &["B"]),
        ];
        for (deliveries, finished, all_fetched, waiting_for) in cases {
            let expected = FetchStatus {
                finished: *finished,
                all_fetched: *all_fetched,
                waiting_for: waiting_for.iter().map(|n| n.to_string()).collect(),
            };
            assert_eq!(st(deliveries), expected, "{deliveries:?}");
        }
    }

    fn dev(b: u8) -> DeviceId {
        DeviceId::from_bytes([b; 32])
    }

    #[test]
    fn plan_and_redeem_wording() {
        assert_eq!(plan_human(None), "FerryBeam Plus: not active");
        let mut plan = Plan {
            expires_at_ms: 1_800_000_000_000,
            relay_file_cap: None,
        };
        let until = format!(
            "FerryBeam Plus: active until {}",
            human_time(plan.expires_at_ms)
        );
        assert_eq!(plan_human(Some(&plan)), until);
        plan.relay_file_cap = Some(1 << 30);
        assert_eq!(
            plan_human(Some(&plan)),
            format!("{until}\nFiles over the official relay: up to 1.0 GiB")
        );

        use ferrybeam_core::Error;
        for (error, code, says) in [
            (Error::InvalidCode, "invalid_code", "already used"),
            (
                Error::Unsupported("x".into()),
                "unsupported",
                "no server is in use",
            ),
            (
                Error::Network("x".into()),
                "network",
                "server cannot be reached",
            ),
        ] {
            let e = redeem_error(error);
            assert_eq!((e.code.as_str(), e.exit), (code, exit::FAILED));
            assert!(e.message.contains(says), "{}", e.message);
        }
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
