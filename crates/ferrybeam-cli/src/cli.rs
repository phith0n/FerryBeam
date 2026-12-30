//! Command line definition (clap). The parsed [`Command`] is also the message
//! sent to a running `ferrybeam run` process over the local channel, so it
//! derives serde.

use std::path::PathBuf;

use clap::{Parser, Subcommand};
use serde::{Deserialize, Serialize};

const AFTER_HELP: &str = "\
Daemon mode: run `ferrybeam run` in one terminal and commands from other terminals are handed to
it over the local channel. Without a daemon, a command starts a temporary node, runs, waits until
the peers acknowledge (or a timeout), then exits.

--json: on success stdout carries one JSON object; on failure it carries
{\"error\":{\"code\":…,\"message\":…}}. `run` and one-shot `ticket` print one JSON object per
line. Each command's shape is in docs/reference/cli.md.

Exit codes: 0 success; 1 operation failed; 2 usage or argument error; 3 timed out;
4 not initialized; 5 local channel or data directory in use; 6 needs user action (for example,
confirming a relay transfer).";

/// The version `ferrybeam --version` shows: the release version the release
/// workflow builds with (`FERRYBEAM_VERSION`), else the crate's own.
pub const VERSION: &str = match option_env!("FERRYBEAM_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// FerryBeam command line: share text and files between your own devices.
#[derive(Parser, Debug)]
#[command(name = "ferrybeam", version = VERSION, after_help = AFTER_HELP)]
pub struct Cli {
    /// Data directory (default: %APPDATA%\FerryBeam\cli on Windows, ~/.local/share/ferrybeam elsewhere)
    #[arg(long, global = true, env = "FERRYBEAM_DATA_DIR", value_name = "DIR")]
    pub data_dir: Option<PathBuf>,

    /// Machine-readable output (JSON)
    #[arg(long, global = true)]
    pub json: bool,

    /// With a temporary node: maximum seconds to wait for an operation to reach online devices
    #[arg(long, global = true, default_value_t = 10, value_name = "SECS")]
    pub sync_timeout: u64,

    #[command(subcommand)]
    pub command: Command,
}

/// All subcommands.
#[derive(Subcommand, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Command {
    /// Initialize this device's identity (if already initialized, only show its info)
    Init {
        /// Device name (default: the computer name)
        #[arg(long)]
        name: Option<String>,
        /// Initial relay policy: default / offline
        #[arg(long, value_parser = POLICY_VALUES)]
        policy: Option<String>,
    },
    /// Show this device's info, circle size, server status and settings
    Info,
    /// Create a pairing ticket (in one-shot mode, waits until pairing completes)
    Ticket {
        /// One-shot mode: accept without asking when confirmation is needed (this device already has other devices)
        #[arg(long)]
        yes: bool,
        /// One-shot mode: maximum seconds to wait
        #[arg(long, default_value_t = 600, value_name = "SECS")]
        timeout: u64,
    },
    /// Pair with another device using its ticket (the devices on both sides merge into one circle)
    Pair {
        /// Ticket (ferrybeam:pair:…)
        ticket: String,
    },
    /// List join requests waiting for an answer (needs the daemon)
    Requests,
    /// Accept a join request (needs the daemon)
    Accept {
        /// Request number (see `requests`)
        request_id: u64,
    },
    /// Reject a join request (needs the daemon)
    Reject {
        /// Request number (see `requests`)
        request_id: u64,
    },
    /// List the circle's devices and their connection state (direct / relay / offline)
    Devices,
    /// Rename this device
    Rename {
        /// New name
        name: String,
    },
    /// Remove a device from the circle (device ID, ID prefix or name)
    Remove {
        /// Device
        device: String,
    },
    /// Leave the current circle; afterwards this device connects to no other device
    Leave,
    /// Send text (a single `-` reads it from standard input)
    Text {
        /// Text content; multiple arguments are joined with spaces
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// Send only to this device (device ID, ID prefix or name; repeatable). Omitted = all devices
        #[arg(long = "to", value_name = "DEVICE")]
        #[serde(default)]
        to: Vec<String>,
    },
    /// Send files or directories (directories are sent recursively, keeping their structure)
    Send {
        /// Files or directories
        #[arg(required = true, num_args = 1..)]
        paths: Vec<PathBuf>,
        /// Send only to this device (device ID, ID prefix or name; repeatable). Omitted = all devices
        #[arg(long = "to", value_name = "DEVICE")]
        #[serde(default)]
        to: Vec<String>,
        /// One-shot mode: stay online this many seconds after delivery (0 = exit on delivery). Omitted: wait until the receiving devices have fetched the files
        #[arg(long, value_name = "SECS")]
        linger: Option<u64>,
        /// One-shot mode (without --linger): exit once no device has downloaded these files for this many seconds
        #[arg(long, default_value_t = 15, value_name = "SECS")]
        idle_timeout: u64,
    },
    /// Show the timeline (newest first). No filter = every message this device holds
    Timeline {
        /// Number of items (1–500)
        #[arg(long, default_value_t = 20)]
        limit: usize,
        /// Start before this item (paging)
        #[arg(long, value_name = "ITEM")]
        before: Option<String>,
        /// Only the conversation with this device (not messages to all devices): device ID, ID prefix or name
        #[arg(long, value_name = "DEVICE", conflicts_with = "to_all")]
        #[serde(default)]
        with: Option<String>,
        /// Only messages sent to "all devices"
        #[arg(long)]
        #[serde(default)]
        to_all: bool,
    },
    /// Show one item
    Item {
        /// Item ID (full form, or the short form author-prefix:short-code)
        id: String,
    },
    /// Download a file item; waits until it finishes by default
    Download {
        /// Item ID
        id: String,
        /// Don't wait; return immediately
        #[arg(long)]
        no_wait: bool,
        /// Agree automatically if the transfer needs the relay
        #[arg(long)]
        allow_relay: bool,
        /// Maximum seconds to wait (default: no limit)
        #[arg(long, value_name = "SECS")]
        timeout: Option<u64>,
        /// After the download, copy it to this directory (like `export`; cannot be combined with --no-wait)
        #[arg(long, value_name = "DIR", conflicts_with = "no_wait")]
        to: Option<PathBuf>,
    },
    /// Copy received files out (folder items recreate their relative paths; existing files are not overwritten)
    Export {
        /// Item IDs (one or more)
        #[arg(required = true, num_args = 1..)]
        ids: Vec<String>,
        /// Target directory
        #[arg(long, value_name = "DIR")]
        to: PathBuf,
    },
    /// Show the disk space FerryBeam uses
    Storage,
    /// Clean up files FerryBeam keeps (timeline items stay and can be downloaded again)
    Cleanup {
        /// Only files stored more than this many days ago
        #[arg(long, value_name = "DAYS")]
        older_than_days: Option<u64>,
        /// Only files that were exported (saved)
        #[arg(long)]
        exported: bool,
        /// Required when no filter is given: clean up everything (still keeps files in transfer and files this device sent that a device has not fetched yet)
        #[arg(long, conflicts_with_all = ["older_than_days", "exported"])]
        all: bool,
        /// Only count; delete nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Delete the files FerryBeam keeps for these items (the items stay; received ones can be downloaded again)
    DeleteStored {
        /// Item IDs (one or more)
        #[arg(required = true, num_args = 1..)]
        ids: Vec<String>,
    },
    /// Cancel a download
    Cancel {
        /// Item ID
        id: String,
    },
    /// Answer "use the relay?": agrees by default; --deny waits for a direct connection
    ConfirmRelay {
        /// Item ID
        id: String,
        /// Don't use the relay; wait for a direct connection
        #[arg(long)]
        deny: bool,
    },
    /// Delete an item: on this device only by default; --everywhere deletes it from every device the message involves
    Delete {
        /// Item ID
        id: String,
        /// Also delete it from the message's author and other recipients (sends a retraction)
        #[arg(long)]
        #[serde(default)]
        everywhere: bool,
    },
    /// Show the FerryBeam Plus plan that covers this device, if any
    Plan,
    /// Redeem a FerryBeam Plus activation code; the plan covers every device of the circle
    Redeem {
        /// Activation code
        code: String,
    },
    /// Show settings
    Settings,
    /// Change settings
    Set {
        /// Relay policy: default / offline
        #[arg(long, value_parser = POLICY_VALUES)]
        relay_policy: Option<String>,
        /// Files over slow links (relay, Bluetooth): ask first above this size (bytes, optional K/M/G
        /// suffix); unlimited = never ask; never = not allowed, transfer only over a direct connection
        #[arg(long, value_parser = check_slow_files, value_name = "SIZE|unlimited|never")]
        slow_files: Option<String>,
        /// Auto download limit: bytes, optional K/M/G suffix; none = no limit; 0 = everything manual
        #[arg(long, value_parser = check_limit, value_name = "SIZE")]
        auto_download_limit: Option<String>,
        /// Relay: official (the official relay, default) / iroh-public (iroh's public relays) / a self-hosted relay URL https://…
        #[arg(long, value_name = "official|iroh-public|URL")]
        relay: Option<String>,
        /// Server URL (scheme://host[:port]); official = the official server (default)
        #[arg(long, value_name = "official|URL")]
        server_url: Option<String>,
    },
    /// Daemon mode: stay online and print events as they happen
    Run,
    /// Stop the daemon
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
        .map_err(|_| format!("unrecognized size: {s} (examples: 0, 20M, 1G, none)"))?;
    n.checked_mul(mul)
        .map(Some)
        .ok_or_else(|| format!("size out of range: {s}"))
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
