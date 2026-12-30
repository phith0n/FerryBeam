//! The operator commands of the `ferrybeam-server` binary, run as a process
//! on the database of a running server.

mod common;

use std::{path::Path, process::Output};

use common::{pair, register, TestServer};

/// Runs the binary on a database, as an operator (or the container) would.
fn run(database: &Path, args: &[&str]) -> Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_ferrybeam-server"))
        .args(args)
        .env_remove("FERRYBEAM_CONFIG")
        .env("FERRYBEAM__SERVER__DATABASE", database)
        .output()
        .unwrap()
}

#[track_caller]
fn ok(database: &Path, args: &[&str]) -> String {
    let out = run(database, args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{args:?}: {stderr}");
    assert_eq!(stderr, "", "{args:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[track_caller]
fn fails(database: &Path, args: &[&str], status: i32, message: &str) {
    let out = run(database, args);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(status), "{args:?}: {stderr}");
    assert!(stderr.contains(message), "{args:?}: {stderr}");
    assert!(out.stdout.is_empty(), "{args:?}");
}

#[tokio::test]
async fn codes_made_while_the_server_runs_can_be_redeemed_at_once() {
    let server = TestServer::start().await;
    let db = server.dir.path().join("ferrybeam.sqlite");
    let (a, _b) = pair(&server).await;

    let printed = ok(
        &db,
        &[
            "code",
            "new",
            "--days",
            "30",
            "--count",
            "3",
            "--uses",
            "2",
            "--redeem-by",
            "2999-12-31",
            "--note",
            "launch",
        ],
    );
    let codes: Vec<&str> = printed.lines().collect();
    assert_eq!(codes.len(), 3, "{printed}");
    a.redeem_code(codes[0]).await.unwrap();

    let list = ok(&db, &["code", "list"]);
    let used = list.lines().find(|l| l.starts_with(codes[0])).unwrap();
    for part in ["30 days", "used 1/2", "redeem by 2999-12-31", "launch"] {
        assert!(used.contains(part), "{used}");
    }
    let json: serde_json::Value =
        serde_json::from_str(&ok(&db, &["code", "list", "--json"])).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 3);
    assert_eq!(json[0]["redeem_by"], "2999-12-31");

    let json: serde_json::Value =
        serde_json::from_str(&ok(&db, &["code", "new", "--days", "7", "--json"])).unwrap();
    a.redeem_code(json[0]["code"].as_str().unwrap())
        .await
        .unwrap();
    assert_eq!(json[0]["max_uses"], 1);
    assert_eq!(json[0]["redeem_by"], serde_json::Value::Null);
}

#[tokio::test]
async fn plans_are_granted_listed_and_revoked() {
    let server = TestServer::start().await;
    let db = server.dir.path().join("ferrybeam.sqlite");
    let (a, b) = pair(&server).await;
    let (a_id, b_id) = (a.device_id().to_hex(), b.device_id().to_hex());
    assert_eq!(ok(&db, &["plan", "list"]), "");

    let granted = ok(
        &db,
        &["plan", "grant", &a_id, "--days", "30", "--note", "tester"],
    );
    assert_eq!(ok(&db, &["plan", "list"]), granted);
    assert!(
        granted.starts_with("ends ") && granted.contains("grant  tester"),
        "{granted}"
    );
    assert!(granted.contains(&a_id) && granted.contains(&b_id));
    assert!(granted.contains("cli  last seen"), "{granted}");

    // The running server sees it.
    register(&b, &[a.device_id()], None).await;
    let state = &server.server.state;
    let expiry = state.db.plan_expiry(b.device_id(), server.now_ms()).await;
    assert!(expiry.unwrap().is_some());

    b.delete_device().await.unwrap();
    assert!(ok(&db, &["plan", "list"]).contains(&format!("{b_id}  not registered")));
    let json: serde_json::Value =
        serde_json::from_str(&ok(&db, &["plan", "list", "--json"])).unwrap();
    assert_eq!(json[0]["ended"], false);
    assert_eq!(json[0]["note"], "tester");
    assert_eq!(json[0]["devices"].as_array().unwrap().len(), 2);

    assert_eq!(ok(&db, &["plan", "revoke", &b_id]), "plan revoked\n");
    assert_eq!(ok(&db, &["plan", "list"]), "");
    fails(&db, &["plan", "revoke", &b_id], 1, "no plan covers");
}

#[tokio::test]
async fn ended_plans_are_shown_as_ended() {
    let server = TestServer::start().await;
    let path = server.dir.path().join("ferrybeam.sqlite");
    let id = server.new_client().device_id();
    let db = &server.server.state.db;
    db.grant_plan(id, 1, None, 1_767_225_600_000).await.unwrap();
    let list = ok(&path, &["plan", "list"]);
    assert!(
        list.starts_with("ended 2026-01-02 00:00:00 UTC  grant\n"),
        "{list}"
    );
    let json = ok(&path, &["plan", "list", "--json"]);
    assert!(json.contains(r#""ended": true"#), "{json}");
}

#[tokio::test]
async fn bad_arguments_are_refused_and_create_nothing() {
    let server = TestServer::start().await;
    let db = server.dir.path().join("ferrybeam.sqlite");
    for args in [
        &["code", "new"][..],
        &["code", "new", "--days", "0"],
        &["code", "new", "--days", "30", "--uses", "0"],
        &["code", "new", "--days", "30", "--count", "0"],
        &["code", "new", "--days", "30", "--redeem-by", "2027-02-30"],
        &["plan", "grant", "abc", "--days", "30"],
        &["plan"],
    ] {
        fails(&db, args, 2, "");
    }
    let past = ["code", "new", "--days", "30", "--redeem-by", "2020-01-01"];
    fails(&db, &past, 1, "in the past");
    let state = &server.server.state;
    assert!(state.db.list_codes().await.unwrap().is_empty());
}

#[test]
fn a_missing_database_is_an_error_and_is_not_created() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("typo.sqlite");
    fails(&db, &["code", "new", "--days", "30"], 1, "no database at");
    assert!(!db.exists());
}

// Two threads: the process asks the server in this one while the test waits.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn invocations_without_a_command_work_as_before() {
    let server = TestServer::start().await;
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("server.toml");
    std::fs::write(&config, "[server]\nlisten = \"127.0.0.1:4321\"\n").unwrap();
    let config = config.to_str().unwrap();
    let db = dir.path().join("unused.sqlite");
    for args in [["--config", config, "--check"], ["-c", config, "--check"]] {
        assert!(ok(&db, &args).contains("127.0.0.1:4321"));
    }
    let url = format!("{}/healthz", server.url());
    assert_eq!(ok(&db, &["--healthcheck", &url]), "healthy\n");
    // Without a URL the configured address is probed; nobody listens there.
    fails(
        &db,
        &["--config", config, "--healthcheck"],
        1,
        "http://127.0.0.1:4321/healthz",
    );
    fails(
        &db,
        &["--config", "no-such-file.toml"],
        2,
        "ferrybeam-server: ",
    );
    assert!(!db.exists());
}
