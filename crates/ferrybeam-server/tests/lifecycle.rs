//! Process level behaviour: graceful shutdown and persistence across restarts.

mod common;

use std::time::Duration;

use common::{pair, register, TestServer};
use ferrybeam_api::auth::DeviceKey;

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
