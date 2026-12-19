//! `update::check`, `update::check_app_store` and `update::download` against
//! a tiny HTTP/1.1 server on a loopback port.

#![cfg(all(
    feature = "client",
    not(all(target_family = "wasm", target_os = "unknown"))
))]

use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, AtomicUsize, Ordering},
        Arc,
    },
    thread,
};

use base64::Engine as _;
use ed25519_dalek::{Signer as _, SigningKey};
use ferrybeam_api::update::{self, Package, Source, MAX_MANIFEST_BYTES};
use sha2::{Digest as _, Sha256};

/// One canned response: status line + headers (without the final empty
/// line) and body. `Content-Length` is added unless the headers contain
/// `no-length`; then the connection is closed after the body.
struct Canned {
    head: String,
    body: Vec<u8>,
}

impl Canned {
    fn ok(body: Vec<u8>) -> Self {
        Canned {
            head: "HTTP/1.1 200 OK".into(),
            body,
        }
    }
}

/// Serves `responses` in order, one per connection, and returns the base
/// URL (`http://127.0.0.1:<port>`).
fn serve(responses: Vec<Canned>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for canned in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            read_request(&mut stream);
            let mut head = canned.head.clone();
            if head.contains("no-length") {
                head = head.replace("no-length", "X-Test: no-length");
            } else if !head.contains("Content-Length") {
                head.push_str(&format!("\r\nContent-Length: {}", canned.body.len()));
            }
            head.push_str("\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&canned.body);
            let _ = stream.flush();
        }
    });
    format!("http://127.0.0.1:{port}")
}

fn read_request(stream: &mut TcpStream) {
    let mut buf = Vec::new();
    let mut byte = [0u8; 1];
    while !buf.ends_with(b"\r\n\r\n") {
        match stream.read(&mut byte) {
            Ok(1) => buf.push(byte[0]),
            _ => return,
        }
    }
}

fn key() -> SigningKey {
    SigningKey::from_bytes(&[42u8; 32])
}

fn pem() -> String {
    let mut der = vec![
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    der.extend_from_slice(key().verifying_key().as_bytes());
    let b64 = base64::engine::general_purpose::STANDARD.encode(der);
    format!("-----BEGIN PUBLIC KEY-----\n{b64}\n-----END PUBLIC KEY-----\n")
}

fn source(base: &str) -> Source {
    Source::new(&format!("{base}/latest.json"), &pem()).unwrap()
}

fn envelope(base: &str, version: &str, package: &[u8]) -> Vec<u8> {
    let signed = serde_json::json!({
        "windows": {
            "version": version,
            "url": format!("{base}/releases/{version}/FerryBeam-{version}-Setup.exe"),
            "sha256": hex::encode(Sha256::digest(package)),
            "size": package.len(),
        },
        "ios": { "version": version, "build": 1 },
    })
    .to_string();
    let signature =
        base64::engine::general_purpose::STANDARD.encode(key().sign(signed.as_bytes()).to_bytes());
    serde_json::to_vec(&serde_json::json!({ "signed": signed, "signature": signature })).unwrap()
}

/// The manifest only names a port once the server is up, so reserve the
/// port first by binding, then serve.
fn serve_manifest(version: &str, package: &[u8]) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let body = envelope(&base, version, package);
    thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            read_request(&mut stream);
            let head = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    base
}

#[tokio::test]
async fn check_finds_newer_release() {
    let base = serve_manifest("1.10.0", b"installer");
    let release = update::check(&source(&base), "windows", "1.9.0")
        .await
        .unwrap()
        .expect("1.10.0 is newer than 1.9.0");
    assert_eq!(release.version, "1.10.0");
    assert_eq!(release.package.size, 9);
    assert!(release.package.url.starts_with(&base));
}

#[tokio::test]
async fn check_ignores_same_or_older_and_packageless() {
    let base = serve_manifest("1.1.0", b"installer");
    assert!(update::check(&source(&base), "windows", "1.1.0")
        .await
        .unwrap()
        .is_none());
    let base = serve_manifest("1.1.0", b"installer");
    assert!(update::check(&source(&base), "windows", "1.2.0")
        .await
        .unwrap()
        .is_none());
    let base = serve_manifest("9.0.0", b"installer");
    assert!(update::check(&source(&base), "ios", "1.0.0")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn check_refuses_oversized_manifest() {
    // Announced as too large.
    let base = serve(vec![Canned::ok(vec![b' '; MAX_MANIFEST_BYTES + 1])]);
    let err = update::check(&source(&base), "windows", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_manifest", "{err}");

    // No Content-Length: the cap is enforced while reading.
    let base = serve(vec![Canned {
        head: "HTTP/1.1 200 OK\r\nno-length".into(),
        body: vec![b' '; MAX_MANIFEST_BYTES + 1],
    }]);
    let err = update::check(&source(&base), "windows", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_manifest", "{err}");
}

#[tokio::test]
async fn check_refuses_redirect_and_errors() {
    let target = serve_manifest("2.0.0", b"installer");
    let base = serve(vec![Canned {
        head: format!("HTTP/1.1 302 Found\r\nLocation: {target}/latest.json"),
        body: Vec::new(),
    }]);
    let err = update::check(&source(&base), "windows", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "network", "{err}");

    let base = serve(vec![Canned {
        head: "HTTP/1.1 404 Not Found".into(),
        body: b"nope".to_vec(),
    }]);
    let err = update::check(&source(&base), "windows", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "network", "{err}");
}

#[tokio::test]
async fn check_rejects_wrong_signature() {
    let base = serve_manifest("2.0.0", b"installer");
    let other_key = SigningKey::from_bytes(&[1u8; 32]);
    let mut der = vec![
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    der.extend_from_slice(other_key.verifying_key().as_bytes());
    let other_pem = format!(
        "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
        base64::engine::general_purpose::STANDARD.encode(der)
    );
    let source = Source::new(&format!("{base}/latest.json"), &other_pem).unwrap();
    let err = update::check(&source, "windows", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_signature");
}

// --------------------------------------------------------------- app store

fn lookup_body(version: &str) -> Vec<u8> {
    serde_json::to_vec(&serde_json::json!({
        "resultCount": 1,
        "results": [{
            "bundleId": "app.ferrybeam",
            "version": version,
            "trackId": 6838398416u64,
            "trackViewUrl": "https://evil.example/not-the-store",
        }],
    }))
    .unwrap()
}

/// Apple serves the lookup as `text/javascript` with leading blank lines.
fn lookup_response(version: &str) -> Canned {
    let mut body = b"\n\n\n".to_vec();
    body.extend_from_slice(&lookup_body(version));
    Canned {
        head: "HTTP/1.1 200 OK\r\nContent-Type: text/javascript; charset=utf-8".into(),
        body,
    }
}

#[tokio::test]
async fn app_store_finds_newer_version() {
    let base = serve(vec![lookup_response("1.2")]);
    let release = update::check_app_store(
        &format!("{base}/lookup?bundleId=app.ferrybeam"),
        "app.ferrybeam",
        "1.1.0",
    )
    .await
    .unwrap()
    .expect("1.2 is newer than 1.1.0");
    assert_eq!(release.version, "1.2");
    assert_eq!(release.url, "https://apps.apple.com/app/id6838398416");
}

#[tokio::test]
async fn app_store_same_or_older_or_absent_is_none() {
    for (store, current) in [("1.1", "1.1.0"), ("1.1.0", "1.1.0"), ("1.0", "1.0.1")] {
        let base = serve(vec![lookup_response(store)]);
        let found = update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", current)
            .await
            .unwrap();
        assert!(found.is_none(), "{store} vs {current}");
    }
    let base = serve(vec![Canned::ok(
        br#"{"resultCount": 0, "results": []}"#.to_vec(),
    )]);
    assert!(
        update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", "1.0.0")
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn app_store_refuses_redirect_and_errors() {
    let target = serve(vec![lookup_response("9.0")]);
    let base = serve(vec![Canned {
        head: format!("HTTP/1.1 302 Found\r\nLocation: {target}/lookup"),
        body: Vec::new(),
    }]);
    let err = update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "network", "{err}");

    for head in ["HTTP/1.1 404 Not Found", "HTTP/1.1 503 Service Unavailable"] {
        let base = serve(vec![Canned {
            head: head.into(),
            body: lookup_body("9.0"),
        }]);
        let err = update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", "1.0.0")
            .await
            .unwrap_err();
        assert_eq!(err.code(), "network", "{head}: {err}");
    }

    // Plain http off the loopback host is refused before any request.
    let err = update::check_app_store(
        "http://itunes.apple.com/lookup?bundleId=app.ferrybeam",
        "app.ferrybeam",
        "1.0.0",
    )
    .await
    .unwrap_err();
    assert_eq!(err.code(), "bad_source", "{err}");
}

#[tokio::test]
async fn app_store_refuses_oversized_answer() {
    // Announced as too large.
    let mut big = lookup_body("9.0");
    big.resize(MAX_MANIFEST_BYTES + 1, b' ');
    let base = serve(vec![Canned::ok(big.clone())]);
    let err = update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_manifest", "{err}");

    // No Content-Length: the cap is enforced while reading.
    let base = serve(vec![Canned {
        head: "HTTP/1.1 200 OK\r\nno-length".into(),
        body: big,
    }]);
    let err = update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_manifest", "{err}");
}

#[tokio::test]
async fn app_store_malformed_answer_is_bad_manifest() {
    let base = serve(vec![Canned::ok(b"<html>not json</html>".to_vec())]);
    let err = update::check_app_store(&format!("{base}/lookup"), "app.ferrybeam", "1.0.0")
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_manifest", "{err}");
}

// ---------------------------------------------------------------- download

/// A fresh, empty directory for one test.
fn temp_dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "ferrybeam-update-test-{}-{}-{name}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn part_of(dest: &Path) -> PathBuf {
    let mut name = dest.as_os_str().to_owned();
    name.push(".part");
    PathBuf::from(name)
}

fn package(base: &str, content: &[u8]) -> Package {
    Package {
        url: format!("{base}/releases/pkg.bin"),
        sha256: hex::encode(Sha256::digest(content)),
        size: content.len() as u64,
    }
}

/// Runs a download of `expected` while the server sends `canned`; returns
/// the result, the destination and the last progress value.
async fn run_download(
    name: &str,
    expected: &[u8],
    canned: Canned,
) -> (Result<(), update::UpdateError>, PathBuf, u64) {
    let base = serve(vec![canned]);
    let dir = temp_dir(name);
    let dest = dir.join("FerryBeam-Setup.exe");
    let last = Arc::new(AtomicU64::new(0));
    let seen = last.clone();
    let progress = move |n: u64| seen.store(n, Ordering::Relaxed);
    let result =
        update::download(&source(&base), &package(&base, expected), &dest, &progress).await;
    (result, dest, last.load(Ordering::Relaxed))
}

fn content() -> Vec<u8> {
    (0..200_000u32).map(|i| (i % 251) as u8).collect()
}

#[tokio::test]
async fn download_happy_path() {
    let content = content();
    let (result, dest, last) = run_download("ok", &content, Canned::ok(content.clone())).await;
    result.unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), content);
    assert!(!part_of(&dest).exists());
    assert_eq!(last, content.len() as u64);
}

#[tokio::test]
async fn download_replaces_existing_file() {
    let content = content();
    let base = serve(vec![Canned::ok(content.clone())]);
    let dir = temp_dir("replace");
    let dest = dir.join("FerryBeam-Setup.exe");
    std::fs::write(&dest, b"old").unwrap();
    std::fs::write(part_of(&dest), b"stale part").unwrap();
    update::download(&source(&base), &package(&base, &content), &dest, &|_| {})
        .await
        .unwrap();
    assert_eq!(std::fs::read(&dest).unwrap(), content);
    assert!(!part_of(&dest).exists());
}

fn assert_nothing_left(dest: &Path) {
    assert!(!dest.exists(), "dest left behind");
    assert!(!part_of(dest).exists(), ".part left behind");
}

#[tokio::test]
async fn download_rejects_wrong_hash() {
    let content = content();
    let mut other = content.clone();
    other[1000] ^= 1;
    let (result, dest, _) = run_download("hash", &content, Canned::ok(other)).await;
    assert_eq!(result.unwrap_err().code(), "bad_package");
    assert_nothing_left(&dest);
}

#[tokio::test]
async fn download_rejects_longer_body() {
    let content = content();
    let mut longer = content.clone();
    longer.extend_from_slice(&[0u8; 70_000]);

    // Announced.
    let (result, dest, _) = run_download("long1", &content, Canned::ok(longer.clone())).await;
    assert_eq!(result.unwrap_err().code(), "bad_package");
    assert_nothing_left(&dest);

    // Not announced: stopped while streaming.
    let (result, dest, last) = run_download(
        "long2",
        &content,
        Canned {
            head: "HTTP/1.1 200 OK\r\nno-length".into(),
            body: longer,
        },
    )
    .await;
    assert_eq!(result.unwrap_err().code(), "bad_package");
    assert!(last <= content.len() as u64);
    assert_nothing_left(&dest);
}

#[tokio::test]
async fn download_rejects_shorter_body() {
    let content = content();
    let shorter = content[..150_000].to_vec();

    // Announced.
    let (result, dest, _) = run_download("short1", &content, Canned::ok(shorter.clone())).await;
    assert_eq!(result.unwrap_err().code(), "bad_package");
    assert_nothing_left(&dest);

    // Not announced: the connection ends early.
    let (result, dest, _) = run_download(
        "short2",
        &content,
        Canned {
            head: "HTTP/1.1 200 OK\r\nno-length".into(),
            body: shorter.clone(),
        },
    )
    .await;
    assert_eq!(result.unwrap_err().code(), "bad_package");
    assert_nothing_left(&dest);

    // Announced as complete, but the connection ends early.
    let (result, dest, _) = run_download(
        "short3",
        &content,
        Canned {
            head: format!("HTTP/1.1 200 OK\r\nContent-Length: {}", content.len()),
            body: shorter,
        },
    )
    .await;
    assert_eq!(result.unwrap_err().code(), "network");
    assert_nothing_left(&dest);
}

#[tokio::test]
async fn download_refuses_other_origin_and_redirect() {
    let content = content();
    let base = serve(vec![]);
    let dir = temp_dir("origin");
    let dest = dir.join("x.exe");
    let mut pkg = package(&base, &content);
    pkg.url = "http://127.0.0.1:1/releases/pkg.bin".into();
    let err = update::download(&source(&base), &pkg, &dest, &|_| {})
        .await
        .unwrap_err();
    assert_eq!(err.code(), "bad_package");
    assert_nothing_left(&dest);

    let (result, dest, _) = run_download(
        "redirect",
        &content,
        Canned {
            head: "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/x".into(),
            body: Vec::new(),
        },
    )
    .await;
    assert_eq!(result.unwrap_err().code(), "network");
    assert_nothing_left(&dest);
}
