//! Process level behaviour: graceful shutdown, persistence across restarts,
//! and what does (not) end up in the logs.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{pair, register, TestServer};
use ferrybeam_api::{auth::DeviceKey, types::b64_encode};

#[tokio::test]
async fn graceful_shutdown_stops_listening_and_returns_promptly() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    a.post_envelope(b.device_id(), b"before shutdown".to_vec())
        .await
        .unwrap();
    let addr = server.server.public_addr;

    let started = std::time::Instant::now();
    server.server.shutdown().await;
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "shutdown took {:?}",
        started.elapsed()
    );

    // The port no longer accepts requests.
    assert!(a.health().await.is_err());
    assert!(tokio::net::TcpStream::connect(addr).await.is_err());
}

#[tokio::test]
async fn in_flight_request_completes_during_shutdown() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let server = TestServer::start().await;
    let addr = server.server.public_addr;

    // Start a request and stall in the middle of its headers.
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: test\r\n")
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;

    let shutdown = tokio::spawn(server.server.shutdown());
    tokio::time::sleep(Duration::from_millis(200)).await;

    // The connection that was already open is still served.
    stream
        .write_all(b"Connection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = Vec::new();
    tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response))
        .await
        .unwrap()
        .unwrap();
    let text = String::from_utf8_lossy(&response);
    assert!(text.starts_with("HTTP/1.1 200"), "{text}");
    assert!(text.contains(r#"{"status":"ok"}"#), "{text}");

    tokio::time::timeout(Duration::from_secs(5), shutdown)
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn registrations_and_mailbox_survive_a_restart() {
    let server = TestServer::start().await;
    let (ka, kb) = (DeviceKey::generate(), DeviceKey::generate());
    let (a, b) = (server.client_for(ka.clone()), server.client_for(kb.clone()));
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("b-token")).await;
    let id = a
        .post_envelope(b.device_id(), b"persisted".to_vec())
        .await
        .unwrap();

    let TestServer {
        server: running,
        dir,
        ..
    } = server;
    let config = running.state.config.clone();
    running.shutdown().await;

    let server = TestServer::start_in(dir, config).await;
    let (a, b) = (server.client_for(ka), server.client_for(kb));
    let page = b.fetch_mailbox(None).await.unwrap();
    assert_eq!(page.messages.len(), 1);
    assert_eq!(page.messages[0].id, id);
    assert_eq!(page.messages[0].payload().unwrap(), b"persisted");

    // Allow list and push token are still there; new ids continue after the old ones.
    let next = a
        .post_envelope(b.device_id(), b"after restart".to_vec())
        .await
        .unwrap();
    assert!(next > id);
    assert!(a.wake(b.device_id()).await.unwrap().queued);
    assert_eq!(server.push.wait_for(2).await[1].token, "b-token");
}

/// Collects everything written by the tracing subscriber.
#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Write for Capture {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Single-threaded runtime so that the thread-local subscriber sees every
/// task of the in-process server.
#[tokio::test(flavor = "current_thread")]
async fn logs_contain_neither_envelopes_nor_full_push_tokens() {
    let capture = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_writer(capture.clone())
        .with_ansi(false)
        .finish();
    let _guard = tracing::subscriber::set_default(subscriber);

    let server = TestServer::start().await;
    let a = server.new_client();
    let b = server.new_client();
    let token = "fcm-registration-token-THAT-MUST-NOT-BE-LOGGED-0123456789";
    let envelope = b"ENVELOPE-CONTENT-THAT-MUST-NOT-BE-LOGGED".to_vec();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some(token)).await;

    a.post_envelope(b.device_id(), envelope.clone())
        .await
        .unwrap();
    a.wake(b.device_id()).await.unwrap();
    server.push.wait_for(2).await;
    b.fetch_mailbox(None).await.unwrap();
    b.ack_mailbox(u64::MAX).await.unwrap();

    // Failure paths log too: an invalid token being cleared, a bad signature,
    // a malformed registration.
    server
        .push
        .fail_with(Some(ferrybeam_server::push::PushError::InvalidToken(
            "UNREGISTERED".into(),
        )));
    a.post_envelope(b.device_id(), envelope.clone())
        .await
        .unwrap();
    server.push.wait_for(3).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let raw = server.raw();
    raw.send("GET", "/v1/mailbox", &[("X-FB-Device", "junk")], vec![])
        .await;
    raw.send_signed_now(
        &DeviceKey::generate(),
        "PUT",
        "/v1/device",
        format!(r#"{{"platform":"cli","push":{{"provider":"fcm","token":"{token} with space"}}}}"#)
            .into_bytes(),
    )
    .await;
    ferrybeam_server::run_cleanup(&server.server.state)
        .await
        .unwrap();
    server.server.shutdown().await;

    let logs = String::from_utf8_lossy(&capture.0.lock().unwrap()).into_owned();
    assert!(
        logs.contains("request"),
        "access log is being captured:\n{logs}"
    );
    assert!(logs.contains("push token invalid, cleared"), "{logs}");
    assert!(!logs.contains(token), "push token leaked into the logs");
    assert!(
        !logs.contains("THAT-MUST-NOT-BE-LOGGED"),
        "secret material leaked into the logs"
    );
    assert!(
        !logs.contains(&b64_encode(&envelope)),
        "envelope (base64) leaked into the logs"
    );
    assert!(
        !logs.contains(&hex::encode(&envelope)),
        "envelope (hex) leaked into the logs"
    );
    assert!(
        !logs.contains(common::RELAY_TOKEN),
        "relay token leaked into the logs"
    );
}
