//! `ferrybeam run`: keeps the node online, prints events, and serves
//! one-shot commands from other terminals over the local channel.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ferrybeam_core::{DeliveryState, DeviceId, Event, FileState, ItemId, Node, UploadState};
use serde_json::json;
use tokio::sync::{mpsc, Notify};

use crate::exec::{self, circle_human, Ctx, Note};
use crate::ipc::{self, DaemonInfo, Handler, Reply, Request};
use crate::output::{
    conn_label, delivery_label, describe, exit, format_item, human_size, platform_str, short_item,
    state_label, CliError,
};

/// Runs until Ctrl-C or `ferrybeam stop`.
pub async fn run(data_dir: &Path, json: bool) -> Result<(), CliError> {
    if !Node::is_initialized(data_dir) {
        return Err(crate::not_initialized(data_dir));
    }
    if let Some(info) = ipc::read_daemon_file(data_dir) {
        match ipc::probe(info.port, &info.token).await {
            Ok(()) => {
                return Err(CliError::new(
                    "already_running",
                    format!(
                        "a daemon is already running for this data directory (pid {})",
                        info.pid
                    ),
                    exit::CHANNEL,
                ));
            }
            // Left behind by a process that is gone (whatever listens on
            // the port now is not it): remove it.
            Err(ipc::CallError::Unreachable(_) | ipc::CallError::NotTheDaemon(_)) => {
                ipc::remove_daemon_file(data_dir, &info.token);
            }
            Err(ipc::CallError::Broken(_)) => {}
        }
    }
    // A one-shot command may hold the directory for a moment: retry briefly.
    let deadline = Instant::now() + Duration::from_secs(10);
    let node = loop {
        match Node::start(crate::node_config(data_dir, None)).await {
            Ok(n) => break Arc::new(n),
            Err(e)
                if e.code() == ferrybeam_core::ErrorCode::DataDirLocked
                    && Instant::now() < deadline =>
            {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            Err(e) => return Err(crate::start_error(e, data_dir)),
        }
    };
    let mut events = node.events();
    let channel_err = |e: std::io::Error| {
        CliError::new(
            "channel",
            format!("cannot set up the local channel: {e}"),
            exit::CHANNEL,
        )
    };
    let listener = ipc::bind().await.map_err(channel_err)?;
    let port = listener.local_addr().map_err(channel_err)?.port();
    let token = ipc::new_token().map_err(channel_err)?;
    let info = DaemonInfo {
        port,
        token: token.clone(),
        pid: std::process::id(),
    };
    if let Err(e) = ipc::write_daemon_file(data_dir, &info) {
        node.shutdown().await;
        return Err(channel_err(e));
    }
    let stop = Arc::new(Notify::new());
    let handler: Handler = {
        let node = node.clone();
        let stop = stop.clone();
        let data_dir = data_dir.to_path_buf();
        Arc::new(move |req: Request, tx: mpsc::UnboundedSender<Reply>| {
            let node = node.clone();
            let stop = stop.clone();
            let data_dir = data_dir.clone();
            Box::pin(async move {
                let note_tx = tx.clone();
                let ctx = Ctx {
                    daemon: true,
                    sync_timeout: Duration::from_secs(req.sync_timeout),
                    note: Arc::new(move |n| {
                        let _ = note_tx.send(match n {
                            Note::Out(human, json) => Reply::Out { human, json },
                            Note::Progress(human) => Reply::Progress { human },
                        });
                    }),
                    stop: Some(stop),
                    data_dir,
                };
                let reply = match exec::execute(&node, req.command, &ctx).await {
                    Ok(output) => Reply::Ok { output },
                    Err(error) => Reply::Err { error },
                };
                let _ = tx.send(reply);
            })
        })
    };
    let server = tokio::spawn(ipc::serve(listener, token.clone(), handler));

    let device = node.device()?;
    if json {
        println!(
            "{}",
            json!({ "event": "started", "device": device, "port": port, "pid": info.pid })
        );
    } else {
        println!(
            "FerryBeam daemon: {} ({}) is online, local channel 127.0.0.1:{port}. Press Ctrl-C or run `ferrybeam stop` to exit.",
            device.name,
            device.id.short()
        );
        for r in node.pending_pairing_requests() {
            println!(
                "Join request #{} waiting for an answer: {} ({})",
                r.request_id,
                r.name,
                platform_str(r.platform)
            );
        }
    }

    let mut printer = Printer::default();
    loop {
        tokio::select! {
            ev = events.recv() => match ev {
                Some(ev) => printer.print(&node, &ev, json),
                None => break,
            },
            _ = tokio::signal::ctrl_c() => break,
            _ = stop.notified() => {
                // Let the reply to `stop` reach its client.
                tokio::time::sleep(Duration::from_millis(200)).await;
                break;
            }
        }
    }
    server.abort();
    ipc::remove_daemon_file(data_dir, &token);
    node.shutdown().await;
    if json {
        println!("{}", json!({ "event": "stopped" }));
    } else {
        println!("Exited");
    }
    Ok(())
}

#[derive(Default)]
struct Printer {
    seen: HashSet<ItemId>,
    /// Last printed delivery states of this device's messages.
    deliveries: HashMap<ItemId, Vec<(DeviceId, DeliveryState)>>,
    deleted: HashSet<ItemId>,
    progress: HashMap<ItemId, (FileState, Instant, u64)>,
    uploads: HashMap<u64, Instant>,
    preparing: HashMap<u64, Instant>,
}

impl Printer {
    fn print(&mut self, node: &Node, ev: &Event, json: bool) {
        if json {
            if let Ok(s) = serde_json::to_string(ev) {
                println!("{s}");
            }
            return;
        }
        let name_of = |id: &ferrybeam_core::DeviceId| {
            node.circle()
                .ok()
                .and_then(|c| c.members.into_iter().find(|m| m.id == *id))
                .map(|m| m.name)
                .unwrap_or_else(|| id.short())
        };
        let now = chrono::Local::now().format("%H:%M:%S");
        match ev {
            Event::TimelineChanged { item: Some(id) } => match node.item(*id) {
                Ok(Some(it)) => {
                    let states: Vec<(DeviceId, DeliveryState)> =
                        it.deliveries.iter().map(|d| (d.device, d.state)).collect();
                    let before = self.deliveries.insert(*id, states.clone());
                    if self.seen.insert(*id) {
                        println!("{now} new item {}", format_item(&it));
                    } else if it.is_mine {
                        // Delivery states of this device's message moved.
                        for (device, state) in &states {
                            let old = before
                                .as_ref()
                                .and_then(|b| b.iter().find(|(d, _)| d == device))
                                .map(|(_, s)| *s);
                            if old != Some(*state) {
                                let name = it
                                    .recipients
                                    .iter()
                                    .find(|r| r.device == *device)
                                    .map(|r| r.name.clone())
                                    .unwrap_or_else(|| device.short());
                                println!(
                                    "{now} delivery [{}] → {name}: {}",
                                    short_item(id),
                                    delivery_label(*state)
                                );
                            }
                        }
                    }
                }
                Ok(None) => {
                    if self.deleted.insert(*id) {
                        println!("{now} item [{}] deleted", short_item(id));
                    }
                }
                Err(_) => {}
            },
            Event::TimelineChanged { item: None } => {
                println!("{now} timeline updated in bulk (see ferrybeam timeline)")
            }
            Event::CircleChanged => {
                if let Ok(c) = node.circle() {
                    println!("{now} circle changed: {}", circle_human(&c));
                }
            }
            Event::PlanChanged => {
                println!("{now} {}", exec::plan_human(node.plan().as_ref()));
            }
            Event::PeerState { device, state } => {
                println!("{now} device {}: {}", name_of(device), conn_label(*state));
            }
            Event::Paired { device, name } => {
                println!("{now} paired with {name} ({})", device.short());
            }
            Event::TicketSpent { .. } => {
                println!("{now} a pairing ticket was used or revoked (create another with `ferrybeam ticket` if needed)");
            }
            Event::PairingRequest {
                request_id,
                device,
                name,
                platform,
            } => println!(
                "{now} {name} ({}, {}) asks to join. Accept with `ferrybeam accept {request_id}`, reject with `ferrybeam reject {request_id}`",
                platform_str(*platform),
                device.short()
            ),
            Event::TransferProgress {
                item,
                state,
                bytes_done,
                total,
                path,
            } => {
                let t = Instant::now();
                let prev = self.progress.get(item).copied();
                let changed = prev.map(|p| p.0) != Some(*state);
                let due = prev.is_none_or(|p| t.duration_since(p.1) >= Duration::from_secs(2));
                if !changed && !due {
                    return;
                }
                let rate = match prev {
                    Some((FileState::Downloading, at, b)) if *bytes_done > b => {
                        let secs = t.duration_since(at).as_secs_f64();
                        if secs > 0.0 {
                            format!(", {}/s", human_size(((*bytes_done - b) as f64 / secs) as u64))
                        } else {
                            String::new()
                        }
                    }
                    _ => String::new(),
                };
                self.progress.insert(*item, (*state, t, *bytes_done));
                let pct = if *total > 0 {
                    *bytes_done as f64 * 100.0 / *total as f64
                } else {
                    100.0
                };
                println!(
                    "{now} download [{}] {}: {pct:.1}% ({} / {}, {}{rate})",
                    short_item(item),
                    state_label(*state),
                    human_size(*bytes_done),
                    human_size(*total),
                    conn_label(*path)
                );
                if *state == FileState::Done {
                    self.progress.remove(item);
                }
            }
            Event::RelayConfirmNeeded { item, size, path } => println!(
                "{now} file [{}] ({}) needs to transfer over {}: agree with `ferrybeam confirm-relay {}`, add --deny to wait for a direct connection",
                short_item(item),
                human_size(*size),
                conn_label(*path),
                short_item(item)
            ),
            Event::Error {
                code,
                message,
                item,
                device,
            } => {
                let at = item
                    .map(|i| format!(" [{}]", short_item(&i)))
                    .unwrap_or_default();
                println!(
                    "{now} error{at} {}: {} ({message})",
                    code.as_str(),
                    describe(*code)
                );
                if let Some(d) = device {
                    println!("{now} device involved: {}", d.short());
                }
            }
            Event::SendPreparing {
                send_id,
                files_done,
                files_total,
                bytes_done,
                bytes_total,
            } => {
                let finished = bytes_done == bytes_total && files_done == files_total;
                let due = self
                    .preparing
                    .get(send_id)
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
                if !finished && !due {
                    return;
                }
                if finished {
                    self.preparing.remove(send_id);
                } else {
                    self.preparing.insert(*send_id, Instant::now());
                }
                println!(
                    "{now} preparing to send (computing checksums): {files_done}/{files_total} files, {} / {}",
                    human_size(*bytes_done),
                    human_size(*bytes_total)
                );
            }
            Event::Lagged { missed } => {
                println!("{now} too many events, skipped {missed}; see ferrybeam timeline / devices for the latest state")
            }
            Event::UploadProgress {
                upload_id,
                item,
                peer,
                state,
                bytes_sent,
                total,
                path,
            } => {
                let due = self
                    .uploads
                    .get(upload_id)
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(2));
                if !due && *state == UploadState::Sending {
                    return;
                }
                if *state == UploadState::Sending {
                    self.uploads.insert(*upload_id, Instant::now());
                } else {
                    self.uploads.remove(upload_id);
                }
                let name = match node.item(*item) {
                    Ok(Some(it)) => match it.content {
                        ferrybeam_core::ItemContent::File(f) => f.rel_path.unwrap_or(f.name),
                        _ => short_item(item),
                    },
                    _ => short_item(item),
                };
                println!(
                    "{now} {}",
                    exec::upload_line(&name, &name_of(peer), *state, *bytes_sent, *total, *path)
                );
            }
            #[allow(unreachable_patterns)]
            other => println!("{now} {other:?}"),
        }
    }
}
