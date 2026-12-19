//! End-to-end tests of the `ferrybeam` binary: argument parsing, JSON output
//! shapes, exit codes, the local channel of `ferrybeam run` (including
//! rejection of a wrong token), and messages between two paired instances
//! (recipients, delivery states, scopes, short ids, both kinds of delete).
//! Instances use the `offline` relay policy, so no external server is
//! contacted.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command as Proc, Stdio};
use std::time::{Duration, Instant};

use clap::Parser;
use ferrybeam_cli::cli::{parse_limit, parse_slow_files, Cli, Command};
use ferrybeam_cli::ipc;
use serde_json::Value;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_ferrybeam")
}

fn fb(dir: &Path, args: &[&str]) -> (i32, Value) {
    let out = fb_cmd(dir, args).output().expect("run ferrybeam");
    let stdout = String::from_utf8(out.stdout).expect("utf-8");
    let last = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("null");
    let v: Value = serde_json::from_str(last)
        .unwrap_or_else(|e| panic!("not JSON ({e}): {stdout:?} / {:?}", out.stderr));
    (out.status.code().unwrap_or(-1), v)
}

fn fb_cmd(dir: &Path, args: &[&str]) -> Proc {
    let mut p = Proc::new(bin());
    p.arg("--data-dir")
        .arg(dir)
        .arg("--json")
        .args(args)
        .env_remove("RUST_LOG")
        // Tests never touch FerryBeam's official relay or server.
        .env("FERRYBEAM_NO_OFFICIAL_SERVICES", "1");
    p
}

fn keys(v: &Value) -> Vec<String> {
    let mut k: Vec<String> = v.as_object().expect("object").keys().cloned().collect();
    k.sort();
    k
}

fn init(dir: &Path, name: &str) -> Value {
    let (code, v) = fb(dir, &["init", "--name", name, "--policy", "offline"]);
    assert_eq!(code, 0, "{v}");
    v
}

// ------------------------------------------------------------------ parsing

#[test]
fn parses_global_flags_anywhere() {
    let c = Cli::try_parse_from([
        "ferrybeam",
        "text",
        "hi",
        "there",
        "--json",
        "--data-dir",
        "x",
    ])
    .unwrap();
    assert!(c.json);
    assert_eq!(c.data_dir.as_deref(), Some(Path::new("x")));
    assert_eq!(c.sync_timeout, 10);
    assert_eq!(
        c.command,
        Command::Text {
            text: vec!["hi".into(), "there".into()],
            to: vec![]
        }
    );
}

#[test]
fn parses_subcommands() {
    let p = |args: &[&str]| {
        let mut v = vec!["ferrybeam"];
        v.extend_from_slice(args);
        Cli::try_parse_from(v).map(|c| c.command)
    };
    assert_eq!(
        p(&["download", "ab:3", "--no-wait", "--timeout", "5"]).unwrap(),
        Command::Download {
            id: "ab:3".into(),
            no_wait: true,
            allow_relay: false,
            timeout: Some(5),
            to: None
        }
    );
    assert_eq!(
        p(&["confirm-relay", "ab:3", "--deny"]).unwrap(),
        Command::ConfirmRelay {
            id: "ab:3".into(),
            deny: true
        }
    );
    assert_eq!(
        p(&[
            "set",
            "--relay-policy",
            "offline",
            "--slow-files",
            "never",
            "--auto-download-limit",
            "20M"
        ])
        .unwrap(),
        Command::Set {
            relay_policy: Some("offline".into()),
            slow_files: Some("never".into()),
            auto_download_limit: Some("20M".into()),
            relay: None,
            server_url: None
        }
    );
    assert_eq!(
        p(&["export", "a:1", "b:2", "--to", "out"]).unwrap(),
        Command::Export {
            ids: vec!["a:1".into(), "b:2".into()],
            to: "out".into()
        }
    );
    assert!(p(&["export", "a:1"]).is_err(), "--to is required");
    assert!(p(&["download", "a:1", "--no-wait", "--to", "x"]).is_err());
    assert!(p(&["cleanup", "--all", "--exported"]).is_err());
    assert_eq!(
        p(&["cleanup", "--older-than-days", "30", "--dry-run"]).unwrap(),
        Command::Cleanup {
            older_than_days: Some(30),
            exported: false,
            all: false,
            dry_run: true
        }
    );
    assert_eq!(
        p(&["accept", "3"]).unwrap(),
        Command::Accept { request_id: 3 }
    );
    assert_eq!(
        p(&["send", "a", "b"]).unwrap(),
        Command::Send {
            paths: vec!["a".into(), "b".into()],
            to: vec![],
            linger: None,
            idle_timeout: 15
        }
    );
    assert_eq!(
        p(&["send", "a", "--to", "phone", "--to", "abcd"]).unwrap(),
        Command::Send {
            paths: vec!["a".into()],
            to: vec!["phone".into(), "abcd".into()],
            linger: None,
            idle_timeout: 15
        }
    );
    assert_eq!(
        p(&["text", "--to", "phone", "hi", "there"]).unwrap(),
        Command::Text {
            text: vec!["hi".into(), "there".into()],
            to: vec!["phone".into()]
        }
    );
    assert_eq!(
        p(&["timeline", "--with", "phone"]).unwrap(),
        Command::Timeline {
            limit: 20,
            before: None,
            with: Some("phone".into()),
            to_all: false
        }
    );
    assert!(matches!(
        p(&["timeline", "--to-all", "--limit", "5"]).unwrap(),
        Command::Timeline {
            limit: 5,
            with: None,
            to_all: true,
            ..
        }
    ));
    assert!(p(&["timeline", "--with", "x", "--to-all"]).is_err());
    assert_eq!(
        p(&["delete", "a:1"]).unwrap(),
        Command::Delete {
            id: "a:1".into(),
            everywhere: false
        }
    );
    assert_eq!(
        p(&["delete", "a:1", "--everywhere"]).unwrap(),
        Command::Delete {
            id: "a:1".into(),
            everywhere: true
        }
    );
    assert_eq!(
        p(&["delete-stored", "a:1", "b:2"]).unwrap(),
        Command::DeleteStored {
            ids: vec!["a:1".into(), "b:2".into()]
        }
    );
    assert!(
        p(&["delete-local", "a:1"]).is_err(),
        "renamed to delete-stored"
    );
    assert!(p(&["text", "--to"]).is_err());
    assert!(matches!(
        p(&["send", "a", "--idle-timeout", "3", "--linger", "0"]).unwrap(),
        Command::Send {
            linger: Some(0),
            idle_timeout: 3,
            ..
        }
    ));
    assert!(p(&["set", "--relay-policy", "sometimes"]).is_err());
    assert!(p(&["set", "--auto-download-limit", "lots"]).is_err());
    assert!(p(&["text"]).is_err());
    assert!(p(&["send"]).is_err());
    assert!(p(&["accept", "x"]).is_err());
    assert!(p(&["frobnicate"]).is_err());
}

#[test]
fn limits() {
    assert_eq!(parse_limit("none"), Ok(None));
    assert_eq!(parse_limit("0"), Ok(Some(0)));
    assert_eq!(parse_limit("1234"), Ok(Some(1234)));
    assert_eq!(parse_limit("20M"), Ok(Some(20 << 20)));
    assert_eq!(parse_limit("20MiB"), Ok(Some(20 << 20)));
    assert_eq!(parse_limit("1g"), Ok(Some(1 << 30)));
    assert_eq!(parse_limit("2k"), Ok(Some(2048)));
    assert!(parse_limit("-1").is_err());
    assert!(parse_limit("M").is_err());
    use ferrybeam_core::SlowFiles;
    assert_eq!(parse_slow_files("10M"), Ok(SlowFiles::AskAbove(10 << 20)));
    assert_eq!(parse_slow_files("unlimited"), Ok(SlowFiles::Unlimited));
    assert_eq!(parse_slow_files("never"), Ok(SlowFiles::Never));
    assert!(parse_slow_files("sometimes").is_err());
}

#[test]
fn command_wire_shape_is_stable() {
    // The command travels over the local channel as JSON.
    let v = serde_json::to_value(Command::Download {
        id: "a:1".into(),
        no_wait: false,
        allow_relay: true,
        timeout: None,
        to: Some("/tmp/out".into()),
    })
    .unwrap();
    assert_eq!(v["cmd"], "download");
    assert_eq!(v["allow_relay"], true);
    let back: Command = serde_json::from_value(v).unwrap();
    assert!(matches!(
        back,
        Command::Download {
            allow_relay: true,
            ..
        }
    ));
    let v = serde_json::to_value(Command::ConfirmRelay {
        id: "a:1".into(),
        deny: false,
    })
    .unwrap();
    assert_eq!(v["cmd"], "confirm-relay");
    let v = serde_json::to_value(Command::Delete {
        id: "a:1".into(),
        everywhere: true,
    })
    .unwrap();
    assert_eq!(
        v,
        serde_json::json!({"cmd": "delete", "id": "a:1", "everywhere": true})
    );
    let v = serde_json::to_value(Command::DeleteStored { ids: vec![] }).unwrap();
    assert_eq!(v["cmd"], "delete-stored");
    let v = serde_json::to_value(Command::Text {
        text: vec!["hi".into()],
        to: vec!["phone".into()],
    })
    .unwrap();
    assert_eq!(v["to"], serde_json::json!(["phone"]));
    // Fields added later default when missing.
    let back: Command =
        serde_json::from_value(serde_json::json!({"cmd": "text", "text": ["hi"]})).unwrap();
    assert_eq!(
        back,
        Command::Text {
            text: vec!["hi".into()],
            to: vec![]
        }
    );
}

#[test]
fn usage_error_exit_code() {
    let out = Proc::new(bin()).arg("bogus").output().unwrap();
    assert_eq!(out.status.code(), Some(2));
}

// ----------------------------------------------------- JSON shapes (one-shot)

#[test]
fn json_shapes_one_shot() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("a");

    let (code, v) = fb(&dir, &["info"]);
    assert_eq!(code, 4);
    assert_eq!(v["error"]["code"], "not_initialized");
    assert_eq!(keys(&v["error"]), ["code", "message"]);

    let v = init(&dir, "测试机");
    assert_eq!(
        keys(&v),
        [
            "circle_id",
            "created",
            "daemon",
            "data_dir",
            "device",
            "leaving",
            "member_count",
            "server",
            "settings"
        ]
    );
    assert_eq!(v["created"], true);
    assert_eq!(v["daemon"], false);
    assert_eq!(v["device"]["name"], "测试机");
    assert_eq!(v["device"]["platform"], "cli");
    assert_eq!(
        keys(&v["device"]),
        ["direct_addrs", "id", "name", "platform", "relay_url"]
    );
    assert_eq!(v["settings"]["relay_policy"], "offline");
    assert_eq!(
        keys(&v["server"]),
        [
            "active",
            "configured",
            "pending_deliveries",
            "registered",
            "url"
        ]
    );
    assert_eq!(
        v["server"]["configured"], false,
        "no official server in tests"
    );
    assert!(v["server"]["url"].is_null());
    let me = v["device"]["id"].as_str().unwrap().to_string();

    let (code, v) = fb(&dir, &["init", "--name", "other"]);
    assert_eq!(code, 0);
    assert_eq!(v["created"], false);
    assert_eq!(v["device"]["name"], "测试机");

    let (_, v) = fb(&dir, &["settings"]);
    assert_eq!(
        keys(&v),
        [
            "auto_download_limit",
            "relay",
            "relay_policy",
            "server_url",
            "slow_files"
        ]
    );
    assert_eq!(v["relay"], serde_json::json!({"mode": "official"}));
    assert!(v["server_url"].is_null(), "unset = the official server");

    // Storage: nothing kept yet; cleanup needs a condition.
    let (code, v) = fb(&dir, &["storage"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["received_files"], 0);
    assert!(
        v["total_bytes"].as_u64().unwrap() > 0,
        "the database counts"
    );
    let (code, _) = fb(&dir, &["cleanup"]);
    assert_eq!(code, 2);
    let (code, v) = fb(&dir, &["cleanup", "--exported", "--dry-run"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["report"]["files"], 0);

    let (code, v) = fb(
        &dir,
        &[
            "set",
            "--auto-download-limit",
            "20M",
            "--relay",
            "iroh-public",
        ],
    );
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["auto_download_limit"], 20u64 << 20);
    assert_eq!(v["relay"], serde_json::json!({"mode": "iroh_public"}));
    let (code, v) = fb(&dir, &["set", "--relay", "https://relay.example.invalid"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        v["relay"],
        serde_json::json!({"mode": "custom", "url": "https://relay.example.invalid"})
    );
    let (code, v) = fb(&dir, &["set", "--relay", "official"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["relay"], serde_json::json!({"mode": "official"}));
    // Server address: stored; with the Offline policy the client stays inactive.
    let (code, v) = fb(&dir, &["set", "--server-url", "https://fb.example.invalid"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["server_url"], "https://fb.example.invalid");
    let (_, v) = fb(&dir, &["info"]);
    assert_eq!(v["server"]["configured"], true);
    assert_eq!(v["server"]["url"], "https://fb.example.invalid");
    assert_eq!(v["server"]["active"], false);
    let (_, v) = fb(&dir, &["set", "--server-url", "official"]);
    assert!(v["server_url"].is_null());

    let (_, v) = fb(&dir, &["devices"]);
    assert_eq!(keys(&v), ["id", "leaving", "members"]);
    assert_eq!(v["leaving"], false);
    assert_eq!(
        keys(&v["members"][0]),
        [
            "id",
            "in_sync",
            "is_self",
            "name",
            "platform",
            "relay_url",
            "rtt_ms",
            "state"
        ]
    );
    assert_eq!(v["members"][0]["is_self"], true);

    // Alone: nothing can be sent (no other device to send it to).
    let (code, v) = fb(&dir, &["text", "你好", "世界"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("no_recipients"))
    );
    let f = tmp.path().join("f.txt");
    std::fs::write(&f, b"hello").unwrap();
    let (code, v) = fb(&dir, &["send", f.to_str().unwrap(), "--linger", "0"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("no_recipients"))
    );
    let (code, v) = fb(&dir, &["text", "--to", &me, "self"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("no_recipients")),
        "only this device in the list"
    );
    let (code, v) = fb(&dir, &["text", "--to", "nobody", "x"]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_member")));

    let (_, v) = fb(&dir, &["timeline", "--limit", "1"]);
    assert_eq!(keys(&v), ["items", "next_before"]);
    assert_eq!(v["items"], serde_json::json!([]));
    assert!(v["next_before"].is_null());
    let (code, v) = fb(&dir, &["timeline", "--to-all"]);
    assert_eq!((code, v["items"].as_array().map(Vec::len)), (0, Some(0)));
    let (code, v) = fb(&dir, &["timeline", "--with", "nobody"]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_member")));

    // Item ids: short forms that match nothing, and full ids of unknown items.
    let missing = format!("{me}:117632523434721280");
    let (code, v) = fb(&dir, &["item", &missing]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_found")));
    let (code, v) = fb(&dir, &["item", &format!("{}:0797073", &me[..8])]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_found")));
    let (code, v) = fb(&dir, &["delete", &missing]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_found")));
    let (code, v) = fb(&dir, &["delete", &missing, "--everywhere"]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_found")));

    // Errors: JSON with a stable code and a meaningful exit code.
    let (code, v) = fb(&dir, &["item", "nonsense"]);
    assert_eq!((code, v["error"]["code"].as_str()), (2, Some("usage")));
    let (code, v) = fb(&dir, &["item", "ab:1x"]);
    assert_eq!((code, v["error"]["code"].as_str()), (2, Some("usage")));
    let (code, v) = fb(&dir, &["download", &missing]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_found")));
    let (code, v) = fb(&dir, &["pair", "ferrybeam:pair:garbage"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("invalid_ticket"))
    );
    let (code, v) = fb(&dir, &["requests"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (2, Some("needs_daemon"))
    );
    let (code, v) = fb(&dir, &["stop"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("not_running"))
    );
    let (code, v) = fb(&dir, &["remove", "nobody"]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_member")));

    // Alone in the circle: leaving is a no-op and completes at once.
    let (code, v) = fb(&dir, &["leave"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(keys(&v), ["circle_id", "leaving"]);
    assert_eq!(v["leaving"], false);
}

// ------------------------------------------------- long-running process + channel

struct Daemon(Child);

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wait_for<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let end = Instant::now() + Duration::from_secs(30);
    while Instant::now() < end {
        if let Some(v) = f() {
            return v;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    panic!("timed out waiting for {what}");
}

/// Sends one request line after the handshake (the proof is not checked)
/// and returns the first line of the answer.
fn raw_request(port: u16, line: &str) -> Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.write_all(br#"{"hello":"00"}"#).unwrap();
    s.write_all(b"\n").unwrap();
    let mut r = BufReader::new(s.try_clone().unwrap());
    let mut proof = String::new();
    r.read_line(&mut proof).unwrap();
    let proof: Value = serde_json::from_str(&proof).unwrap();
    assert!(proof["proof"].is_string(), "{proof}");
    s.write_all(line.as_bytes()).unwrap();
    s.write_all(b"\n").unwrap();
    let mut reply = String::new();
    r.read_line(&mut reply).unwrap();
    serde_json::from_str(&reply).unwrap()
}

type Lines = std::io::Lines<BufReader<std::process::ChildStdout>>;

/// Starts `ferrybeam --json run` on `dir`; returns it with its stdout lines
/// (the `started` line already read).
fn start_daemon(dir: &Path) -> (Daemon, Lines, Value) {
    let mut child = fb_cmd(dir, &["run"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let guard = Daemon(child);
    let mut lines = BufReader::new(stdout).lines();
    let started: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(started["event"], "started");
    wait_for("discovery file", || ipc::read_daemon_file(dir));
    (guard, lines, started)
}

#[test]
fn run_serves_one_shot_commands_and_rejects_bad_tokens() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("d");
    init(&dir, "daemon");
    let (_guard, mut lines, started) = start_daemon(&dir);
    let info = wait_for("discovery file", || ipc::read_daemon_file(&dir));
    assert_eq!(info.port, started["port"].as_u64().unwrap() as u16);
    assert_eq!(info.token.len(), 64);

    // Wrong, missing and malformed tokens are refused without running anything.
    let stop_bad = r#"{"token":"0000000000000000000000000000000000000000000000000000000000000000","command":{"cmd":"stop"},"sync_timeout":1}"#;
    let v = raw_request(info.port, stop_bad);
    assert_eq!(v["type"], "err");
    assert_eq!(v["error"]["code"], "unauthorized");
    let v = raw_request(info.port, r#"{"command":{"cmd":"stop"},"sync_timeout":1}"#);
    assert_eq!(v["error"]["code"], "unauthorized");
    let v = raw_request(info.port, "not json");
    assert_eq!(v["error"]["code"], "unauthorized");

    // The right token works.
    let good = format!(
        r#"{{"token":"{}","command":{{"cmd":"info"}},"sync_timeout":1}}"#,
        info.token
    );
    let v = raw_request(info.port, &good);
    assert_eq!(v["type"], "ok");
    assert_eq!(v["output"]["data"]["daemon"], true);

    // One-shot commands go through the channel while `run` holds the node.
    let (code, v) = fb(&dir, &["info"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["daemon"], true);
    let (code, v) = fb(&dir, &["requests"]);
    assert_eq!(code, 0);
    assert_eq!(v["requests"], serde_json::json!([]));
    let (code, v) = fb(&dir, &["ticket"]);
    assert_eq!(code, 0);
    assert_eq!(keys(&v), ["expires_in_secs", "ticket"]);
    assert!(v["ticket"].as_str().unwrap().starts_with("ferrybeam:pair:"));
    // Core errors travel through the channel unchanged.
    let (code, v) = fb(&dir, &["text", "via daemon"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (1, Some("no_recipients"))
    );
    // A second `run` on the same directory is refused.
    let (code, v) = fb(&dir, &["run"]);
    assert_eq!(
        (code, v["error"]["code"].as_str()),
        (5, Some("already_running"))
    );

    let (code, v) = fb(&dir, &["stop"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["stopped"], true);
    let stopped = wait_for("stopped event", || {
        let l = lines.next()?.ok()?;
        let v: Value = serde_json::from_str(&l).ok()?;
        (v["event"] == "stopped").then_some(v)
    });
    assert_eq!(stopped["event"], "stopped");
    wait_for("discovery file removed", || {
        ipc::read_daemon_file(&dir).is_none().then_some(())
    });
    // Without the process, commands start a temporary node again.
    let (code, v) = fb(&dir, &["info"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["daemon"], false);
}

#[test]
fn other_database_layout_gets_a_clear_message() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("other");
    init(&dir, "other");
    // SQLite keeps `user_version` at offset 60 of the database header; make
    // it look like another layout.
    let db = dir.join("ferrybeam.db");
    let mut bytes = std::fs::read(&db).unwrap();
    assert!(
        bytes.len() > 64
            && std::fs::metadata(dir.join("ferrybeam.db-wal")).map_or(true, |m| m.len() == 0)
    );
    bytes[60..64].copy_from_slice(&99u32.to_be_bytes());
    std::fs::write(&db, bytes).unwrap();
    let (code, v) = fb(&dir, &["info"]);
    assert_eq!(code, 1, "{v}");
    assert_eq!(v["error"]["code"], "storage");
    let msg = v["error"]["message"].as_str().unwrap();
    assert!(msg.contains("删除整个目录"), "{msg}");
    assert!(msg.contains(dir.to_str().unwrap()), "{msg}");
}

// ------------------------------------------------------ two paired devices

/// Pairs `joiner` (one-shot `pair`, on its own) with the running `host`.
/// The host is asked only when it has other devices already; then the
/// request is accepted here.
fn pair(host: &Path, joiner: &Path) {
    let (code, v) = fb(host, &["ticket"]);
    assert_eq!(code, 0, "{v}");
    let ticket = v["ticket"].as_str().unwrap().to_string();
    let mut pairing = fb_cmd(joiner, &["--sync-timeout", "20", "pair", &ticket])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    wait_for("the pairing to end", || {
        let (_, v) = fb(host, &["requests"]);
        if let Some(id) = v["requests"][0]["request_id"].as_u64() {
            let (code, v) = fb(host, &["accept", &id.to_string()]);
            assert_eq!(code, 0, "{v}");
        }
        pairing.try_wait().unwrap()
    });
    let out = pairing.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "{:?}",
        String::from_utf8_lossy(&out.stdout)
    );
}

/// The short form the CLI prints for a full item id.
fn short_of(full: &str) -> String {
    let (author, stamp) = full.split_once(':').unwrap();
    let stamp: u64 = stamp.parse().unwrap();
    let ms = (stamp >> 16).to_string();
    let mut s = format!("{}:{}", &author[..8], &ms[ms.len() - 7..]);
    if stamp & 0xffff != 0 {
        s.push_str(&format!(".{}", stamp & 0xffff));
    }
    s
}

fn ids_of(v: &Value) -> Vec<String> {
    v["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn messages_between_two_devices() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    let a_id = init(&a, "devA")["device"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b_id = init(&b, "devB")["device"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (_guard, mut lines, _) = start_daemon(&a);
    pair(&a, &b);
    // B works one-shot: every command starts a node, waits for delivery
    // to A (online through its `run`) and exits.
    let bt = |args: &[&str]| {
        let mut v = vec!["--sync-timeout", "30"];
        v.extend_from_slice(args);
        fb(&b, &v)
    };

    // To all devices (the default): delivered, to_all, A is the recipient.
    let (code, v) = bt(&["text", "hello all"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(keys(&v), ["delivered", "id"]);
    assert_eq!(v["delivered"], true);
    let all_id = v["id"].as_str().unwrap().to_string();
    assert!(all_id.starts_with(&b_id));
    let ev = wait_for("timeline event on A", || {
        let l = lines.next()?.ok()?;
        let v: Value = serde_json::from_str(&l).ok()?;
        (v["event"] == "timeline_changed" && v["item"] == all_id.as_str()).then_some(v)
    });
    assert_eq!(ev["item"], all_id.as_str());
    let (code, it) = fb(&a, &["item", &all_id]);
    assert_eq!(code, 0, "{it}");
    assert_eq!(it["is_mine"], false);
    assert_eq!(it["to_all"], true);
    assert_eq!(it["text"], "hello all");
    assert_eq!(it["deliveries"], serde_json::json!([]));
    assert_eq!(it["recipients"].as_array().unwrap().len(), 1);
    assert_eq!(it["recipients"][0]["device"], a_id.as_str());
    assert_eq!(it["recipients"][0]["is_self"], true);
    assert_eq!(it["recipients"][0]["name"], "devA");
    assert_eq!(
        keys(&it["recipients"][0]),
        ["device", "is_self", "name", "platform"]
    );
    let (_, it) = bt(&["item", &all_id]);
    assert_eq!(it["is_mine"], true);
    assert_eq!(it["deliveries"][0]["device"], a_id.as_str());
    assert_eq!(it["deliveries"][0]["state"], "delivered");
    assert_eq!(
        keys(&it["deliveries"][0]),
        ["device", "state", "updated_ms"]
    );

    // To one device by name: not to_all.
    let (code, v) = bt(&["text", "--to", "devA", "just A"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["delivered"], true);
    let direct_id = v["id"].as_str().unwrap().to_string();
    let (code, v) = bt(&["text", "--to", "nobody", "x"]);
    assert_eq!((code, v["error"]["code"].as_str()), (1, Some("not_member")));

    // Scopes on A.
    wait_for("A has the direct text", || {
        (fb(&a, &["item", &direct_id]).0 == 0).then_some(())
    });
    let (_, v) = fb(&a, &["timeline"]);
    assert_eq!(ids_of(&v), [direct_id.as_str(), all_id.as_str()]);
    let (_, v) = fb(&a, &["timeline", "--to-all"]);
    assert_eq!(ids_of(&v), [all_id.as_str()]);
    let (_, v) = fb(&a, &["timeline", "--with", &b_id[..6]]);
    assert_eq!(ids_of(&v), [direct_id.as_str()]);
    assert_eq!(v["items"][0]["to_all"], false);
    let (_, v) = fb(&a, &["timeline", "--with", "devB", "--limit", "1"]);
    assert_eq!(ids_of(&v), [direct_id.as_str()]);

    // Short ids work on both devices (the id is the same everywhere).
    let short = short_of(&direct_id);
    for dir in [&a, &b] {
        let (code, v) = fb(dir, &["item", &short]);
        assert_eq!(code, 0, "{short}: {v}");
        assert_eq!(v["id"], direct_id.as_str());
    }
    let (_, v) = fb(
        &a,
        &[
            "item",
            &format!("{}:{}", &b_id[..4], direct_id.rsplit(':').next().unwrap()),
        ],
    );
    assert_eq!(v["id"], direct_id.as_str(), "prefix with the full stamp");

    // One-shot send waits until A has the whole file.
    let f = tmp.path().join("f.bin");
    std::fs::write(&f, vec![7u8; 100_000]).unwrap();
    let (code, v) = bt(&[
        "send",
        f.to_str().unwrap(),
        "--to",
        &a_id[..8],
        "--idle-timeout",
        "30",
    ]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(
        keys(&v),
        ["all_downloaded", "delivered", "ids", "items", "total_bytes"]
    );
    assert_eq!(v["delivered"], true);
    assert_eq!(v["all_downloaded"], true, "{v}");
    assert_eq!(v["items"][0]["deliveries"][0]["state"], "delivered");
    assert!(v["items"][0].get("recipients").is_some());
    let file_id = v["ids"][0].as_str().unwrap().to_string();
    let it = wait_for("A downloaded the file", || {
        let (_, it) = fb(&a, &["item", &file_id]);
        (it["state"] == "done").then_some(it)
    });
    assert_eq!(it["internal"], true);
    let (code, v) = fb(&a, &["delete-stored", &file_id]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(keys(&v), ["report"]);
    assert_eq!(v["report"]["files"], 1);
    let (_, it) = fb(&a, &["item", &file_id]);
    assert_eq!(it["state"], "remote", "the message stays");

    // `delete` deletes here only.
    let (code, v) = fb(&a, &["delete", &all_id]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(keys(&v), ["delivered", "everywhere", "id"]);
    assert_eq!(v["everywhere"], false);
    assert!(v["delivered"].is_null());
    assert_eq!(fb(&a, &["item", &all_id]).1["error"]["code"], "not_found");
    let (code, _) = bt(&["item", &all_id]);
    assert_eq!(code, 0, "B keeps its copy");

    // `delete --everywhere` from B: gone on both; the one-shot B waits for
    // the retraction to reach A.
    let (code, v) = bt(&["delete", &direct_id, "--everywhere"]);
    assert_eq!(code, 0, "{v}");
    assert_eq!(v["everywhere"], true);
    assert_eq!(v["delivered"], true, "{v}");
    assert_eq!(bt(&["item", &direct_id]).1["error"]["code"], "not_found");
    wait_for("A drops the retracted text", || {
        (fb(&a, &["item", &direct_id]).1["error"]["code"] == "not_found").then_some(())
    });
    let (_, v) = fb(&a, &["timeline"]);
    assert_eq!(ids_of(&v), [file_id.as_str()]);
}
