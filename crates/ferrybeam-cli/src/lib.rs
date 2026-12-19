//! FerryBeam command line client (library part, so the pieces can be tested).
//!
//! See `docs/reference/cli.md` for the command reference and JSON shapes.

pub mod cli;
pub mod daemon;
pub mod exec;
pub mod ipc;
pub mod output;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ferrybeam_core::{ErrorCode, Node, NodeConfig, PlainKeyProtector, Platform};

use cli::{Cli, Command};
use exec::{Ctx, Note};
use ipc::{CallError, DaemonInfo, Reply, Request};
use output::{exit, CliError, Output};

/// Default data directory.
pub fn default_data_dir() -> PathBuf {
    if cfg!(windows) {
        if let Some(a) = std::env::var_os("APPDATA") {
            return PathBuf::from(a).join("FerryBeam").join("cli");
        }
    }
    if let Some(x) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(x).join("ferrybeam");
    }
    if let Some(h) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        return PathBuf::from(h)
            .join(".local")
            .join("share")
            .join("ferrybeam");
    }
    PathBuf::from("ferrybeam-data")
}

/// Environment variable that keeps the CLI away from FerryBeam's official
/// relay and server (tests, development): with it set to anything but empty
/// or `0`, an unset relay setting means iroh's public relays and an unset
/// server setting means no server.
pub const NO_OFFICIAL_SERVICES_ENV: &str = "FERRYBEAM_NO_OFFICIAL_SERVICES";

/// Node configuration used by the CLI.
pub fn node_config(data_dir: &Path, name: Option<String>) -> NodeConfig {
    let name = name
        .or_else(|| std::env::var("COMPUTERNAME").ok())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .unwrap_or_default();
    let mut c = NodeConfig::new(data_dir.to_path_buf(), name, Platform::Cli);
    c.key_protector = Arc::new(PlainKeyProtector);
    c.official_services =
        !std::env::var(NO_OFFICIAL_SERVICES_ENV).is_ok_and(|v| !v.is_empty() && v != "0");
    c
}

pub(crate) fn not_initialized(data_dir: &Path) -> CliError {
    CliError::new(
        "not_initialized",
        format!(
            "data directory {} is not initialized: run `ferrybeam init` first",
            data_dir.display()
        ),
        exit::NOT_INITIALIZED,
    )
}

pub(crate) fn start_error(e: ferrybeam_core::Error, data_dir: &Path) -> CliError {
    if e.code() == ErrorCode::Storage && e.to_string().contains("incompatible layout") {
        return CliError::new(
            ErrorCode::Storage.as_str(),
            format!(
                "the database in data directory {} has a layout this version cannot open. Delete the whole directory, run `ferrybeam init` again and pair with your other devices again. ({e})",
                data_dir.display()
            ),
            exit::FAILED,
        );
    }
    let mut err: CliError = e.into();
    if err.code == ErrorCode::DataDirLocked.as_str() {
        err.message
            .push_str("; if `ferrybeam run` is running, try again shortly, or use --data-dir for another directory");
    }
    err
}

fn print_note(json: bool, n: &Note) {
    match n {
        Note::Out(h, j) => {
            if json {
                if let Some(j) = j {
                    println!("{j}");
                }
            } else if !h.is_empty() {
                println!("{h}");
            }
        }
        Note::Progress(h) => {
            if !json {
                eprintln!("{h}");
            }
        }
    }
}

/// Parses nothing, runs everything: returns the process exit code.
pub async fn run_cli(cli: Cli) -> i32 {
    let json = cli.json;
    let data_dir = cli.data_dir.clone().unwrap_or_else(default_data_dir);
    let data_dir = std::path::absolute(&data_dir).unwrap_or(data_dir);
    let mut cmd = cli.command;
    let res = match cmd.resolve_local() {
        Err(e) => Err(CliError::usage(format!("cannot read arguments: {e}"))),
        Ok(()) => {
            if cmd == Command::Run {
                daemon::run(&data_dir, json).await.map(|()| None)
            } else {
                dispatch(&data_dir, cmd, json, cli.sync_timeout)
                    .await
                    .map(Some)
            }
        }
    };
    match res {
        Ok(None) => exit::OK,
        Ok(Some(out)) => {
            if json {
                println!("{}", out.data);
            } else if !out.human.is_empty() {
                println!("{}", out.human);
            }
            exit::OK
        }
        Err(e) => {
            if json {
                println!("{}", e.to_json());
            } else {
                eprintln!("error: {}", e.message);
            }
            e.exit
        }
    }
}

async fn try_remote(
    data_dir: &Path,
    info: &DaemonInfo,
    cmd: &Command,
    sync_timeout: u64,
    json: bool,
) -> Option<Result<Output, CliError>> {
    let req = Request {
        token: info.token.clone(),
        command: cmd.clone(),
        sync_timeout,
    };
    let r = ipc::call(info.port, &req, |r| match r {
        Reply::Out { human, json: j } => print_note(json, &Note::Out(human.clone(), j.clone())),
        Reply::Progress { human } => print_note(json, &Note::Progress(human.clone())),
        _ => {}
    })
    .await;
    match r {
        Ok(Reply::Ok { output }) => Some(Ok(output)),
        Ok(Reply::Err { error }) => Some(Err(error)),
        Ok(_) => Some(Err(CliError::new(
            "channel",
            "incomplete reply from the daemon",
            exit::CHANNEL,
        ))),
        Err(CallError::Unreachable(_)) => None,
        Err(CallError::NotTheDaemon(_)) => {
            // The process that wrote the discovery file is gone and
            // something else answers on its port: forget the file (nothing
            // was sent to it) and go on without a running process.
            ipc::remove_daemon_file(data_dir, &info.token);
            None
        }
        Err(CallError::Broken(m)) => Some(Err(CliError::new(
            "channel",
            format!("communication with the daemon failed: {m}"),
            exit::CHANNEL,
        ))),
    }
}

/// Runs a one-shot command: through the running process if there is one,
/// otherwise on a temporary node.
pub async fn dispatch(
    data_dir: &Path,
    cmd: Command,
    json: bool,
    sync_timeout: u64,
) -> Result<Output, CliError> {
    if let Some(info) = ipc::read_daemon_file(data_dir) {
        if let Some(r) = try_remote(data_dir, &info, &cmd, sync_timeout, json).await {
            return r;
        }
    }
    if cmd == Command::Stop {
        return Err(CliError::new(
            "not_running",
            "no daemon is running for this data directory",
            exit::FAILED,
        ));
    }
    let initialized = Node::is_initialized(data_dir);
    let (name, policy) = match &cmd {
        Command::Init { name, policy } => (name.clone(), policy.clone()),
        _ if !initialized => return Err(not_initialized(data_dir)),
        _ => (None, None),
    };
    let node = match Node::start(node_config(data_dir, name)).await {
        Ok(n) => n,
        Err(e) if e.code() == ErrorCode::DataDirLocked => {
            // A `run` may be starting up: wait briefly for its channel.
            for _ in 0..50 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                if let Some(info) = ipc::read_daemon_file(data_dir) {
                    if let Some(r) = try_remote(data_dir, &info, &cmd, sync_timeout, json).await {
                        return r;
                    }
                }
            }
            return Err(start_error(e, data_dir));
        }
        Err(e) => return Err(start_error(e, data_dir)),
    };
    // We hold the data directory lock, so any discovery file is stale.
    let _ = std::fs::remove_file(ipc::daemon_file(data_dir));
    let ctx = Ctx {
        daemon: false,
        sync_timeout: Duration::from_secs(sync_timeout),
        note: Arc::new(move |n| print_note(json, &n)),
        stop: None,
        data_dir: data_dir.to_path_buf(),
    };
    let res = if initialized {
        exec::execute(&node, cmd, &ctx).await
    } else {
        init_new(&node, &ctx, policy).await
    };
    node.shutdown().await;
    res
}

async fn init_new(node: &Node, ctx: &Ctx, policy: Option<String>) -> Result<Output, CliError> {
    if let Some(p) = policy {
        let mut s = node.settings();
        s.relay_policy = p
            .parse()
            .map_err(|_| CliError::usage(format!("unknown relay policy: {p}")))?;
        node.set_settings(s).await?;
    }
    let mut out = exec::info(node, ctx, false)?;
    out.data["created"] = serde_json::json!(true);
    out.human = format!("Initialized\n{}", out.human);
    Ok(out)
}
