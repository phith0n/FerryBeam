//! What does (not) end up in the logs: no envelope content, no full push
//! token, no relay token, no activation code.
//!
//! This test lives in its own test binary on purpose. It captures logs with a
//! thread-local `tracing` subscriber, and `tracing` caches per-callsite
//! interest process-wide; other tests running concurrently in the same binary
//! (without a subscriber) can make that cache say "nobody listens", which
//! made the capture come back empty now and then.

mod common;

use std::{
    io::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

use common::{register, TestServer};
use ferrybeam_api::{auth::DeviceKey, types::b64_encode};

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
async fn logs_contain_no_envelopes_full_push_tokens_or_activation_codes() {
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

    // Activation codes: a good one, a wrong one, and a body that does not parse.
    let good = ferrybeam_server::plan::generate_code().unwrap();
    let typed = ferrybeam_server::plan::format_code(&good).to_lowercase();
    let batch = ferrybeam_server::plan::NewCodes {
        codes: vec![good.clone()],
        days: 30,
        max_uses: 1,
        redeem_by_ms: None,
        note: None,
    };
    let db = &server.server.state.db;
    db.create_codes(batch, server.now_ms()).await.unwrap();
    a.redeem_code(&typed).await.unwrap();
    a.redeem_code("WRONG-CODE-THAT-MUST-NOT-BE-LOGGED")
        .await
        .unwrap_err();
    server
        .raw()
        .send_signed_now(
            &DeviceKey::generate(),
            "POST",
            "/v1/plan/redeem",
            format!(r#"{{"code":["{typed}"]}}"#).into_bytes(),
        )
        .await;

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
    assert!(logs.contains("code redeemed"), "{logs}");
    let lower = logs.to_lowercase();
    assert!(
        !lower.contains(&good.to_lowercase())
            && !lower.contains(&typed)
            && !lower.contains("wrongcodethat"),
        "activation code leaked into the logs"
    );
    assert!(
        !logs.contains(common::RELAY_TOKEN),
        "relay token leaked into the logs"
    );
}
