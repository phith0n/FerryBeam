//! Request authentication (`docs/reference/server-api.md`): signature, timestamp window,
//! nonce replay.

mod common;

use common::{pair, TestServer};
use ferrybeam_api::{
    auth::{self, DeviceKey},
    client::Client,
    ErrorCode, HEADER_DEVICE, HEADER_NONCE, HEADER_SERVER_TIME, HEADER_SIGNATURE, HEADER_TIMESTAMP,
};

const WINDOW_MS: u64 = 5 * 60 * 1000;
const REGISTER_BODY: &str = r#"{"platform":"cli","push":null,"allow":[]}"#;

#[tokio::test]
async fn correctly_signed_request_is_accepted() {
    let server = TestServer::start().await;
    let key = DeviceKey::generate();
    let response = server
        .raw()
        .send_signed_now(&key, "PUT", "/v1/device", REGISTER_BODY.into())
        .await;
    assert_eq!(response.status, 200, "{}", response.text());
    assert_eq!(response.json()["created"], true);

    // The server tells clients its time on every response.
    let server_time: u64 = response.headers[HEADER_SERVER_TIME]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(server_time, server.now_ms());
}

#[tokio::test]
async fn wrong_signature_is_rejected() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let other = DeviceKey::generate();
    let now = auth::unix_time_ms();
    let body = REGISTER_BODY.as_bytes();

    // Signed by a different key than the one claimed in X-FB-Device.
    let mut signed = auth::sign_request(&other, "PUT", "/v1/device", body, now, &[1; 16]);
    signed.device = key.device_id().to_hex();
    raw.send("PUT", "/v1/device", &signed.pairs(), body.to_vec())
        .await
        .assert_error(401, "unauthorized");

    // A flipped bit in the signature.
    let mut signed = auth::sign_request(&key, "PUT", "/v1/device", body, now, &[2; 16]);
    let flipped = if signed.signature.starts_with('0') {
        "1"
    } else {
        "0"
    };
    signed.signature.replace_range(..1, flipped);
    raw.send("PUT", "/v1/device", &signed.pairs(), body.to_vec())
        .await
        .assert_error(401, "unauthorized");

    // Signature made for another body.
    let signed = auth::sign_request(&key, "PUT", "/v1/device", b"{}", now, &[3; 16]);
    raw.send("PUT", "/v1/device", &signed.pairs(), body.to_vec())
        .await
        .assert_error(401, "unauthorized");

    // Signature made for another method.
    let signed = auth::sign_request(&key, "DELETE", "/v1/device", body, now, &[4; 16]);
    raw.send("PUT", "/v1/device", &signed.pairs(), body.to_vec())
        .await
        .assert_error(401, "unauthorized");

    // Signature made for another path / query string.
    let signed = auth::sign_request(&key, "GET", "/v1/mailbox", b"", now, &[5; 16]);
    raw.send("GET", "/v1/mailbox?limit=5", &signed.pairs(), vec![])
        .await
        .assert_error(401, "unauthorized");
    let signed = auth::sign_request(&key, "GET", "/v1/mailbox?limit=5", b"", now, &[6; 16]);
    raw.send("GET", "/v1/mailbox?limit=6", &signed.pairs(), vec![])
        .await
        .assert_error(401, "unauthorized");

    // Nothing was registered by any of the rejected requests.
    assert_eq!(server.server.state.db.counts().await.unwrap().0, 0);
}

#[tokio::test]
async fn timestamp_outside_the_window_is_rejected() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let now = server.now_ms();

    for (offset, nonce) in [
        (-(WINDOW_MS as i64) - 1000, 1u8),
        (WINDOW_MS as i64 + 1000, 2),
    ] {
        let ts = (now as i64 + offset) as u64;
        let response = raw
            .send_signed(
                &key,
                "PUT",
                "/v1/device",
                REGISTER_BODY.into(),
                ts,
                [nonce; 16],
            )
            .await;
        response.assert_error(401, "unauthorized");
        assert!(response.json()["error"]["message"]
            .as_str()
            .unwrap()
            .contains("window"));
    }

    // Just inside the window, in both directions, is fine.
    for (offset, nonce) in [
        (-(WINDOW_MS as i64) + 2000, 3u8),
        (WINDOW_MS as i64 - 2000, 4),
    ] {
        let ts = (now as i64 + offset) as u64;
        let response = raw
            .send_signed(
                &key,
                "PUT",
                "/v1/device",
                REGISTER_BODY.into(),
                ts,
                [nonce; 16],
            )
            .await;
        assert_eq!(response.status, 200, "{}", response.text());
    }

    // A request that was valid becomes invalid once the server clock moves on.
    let ts = server.now_ms();
    server.clock.advance_ms(WINDOW_MS + 1);
    raw.send_signed(&key, "PUT", "/v1/device", REGISTER_BODY.into(), ts, [5; 16])
        .await
        .assert_error(401, "unauthorized");
}

#[tokio::test]
async fn replayed_nonce_is_rejected() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let other = DeviceKey::generate();
    let now = server.now_ms();
    let nonce = [9u8; 16];

    let first = raw
        .send_signed(&key, "PUT", "/v1/device", REGISTER_BODY.into(), now, nonce)
        .await;
    assert_eq!(first.status, 200);

    // Byte-for-byte replay.
    let replay = raw
        .send_signed(&key, "PUT", "/v1/device", REGISTER_BODY.into(), now, nonce)
        .await;
    replay.assert_error(401, "unauthorized");
    assert!(replay.json()["error"]["message"]
        .as_str()
        .unwrap()
        .contains("nonce"));

    // Same nonce on a different (validly signed) request of the same device.
    raw.send_signed(&key, "GET", "/v1/mailbox", vec![], now + 1, nonce)
        .await
        .assert_error(401, "unauthorized");

    // The same nonce from another device is unrelated.
    let response = raw
        .send_signed(
            &other,
            "PUT",
            "/v1/device",
            REGISTER_BODY.into(),
            now,
            nonce,
        )
        .await;
    assert_eq!(response.status, 200);

    // A fresh nonce works again.
    let response = raw
        .send_signed(&key, "GET", "/v1/mailbox", vec![], now, [10; 16])
        .await;
    assert_eq!(response.status, 200);
}

#[tokio::test]
async fn replay_is_still_rejected_after_a_restart() {
    let server = TestServer::start().await;
    let key = DeviceKey::generate();
    let now = server.now_ms();
    let nonce = [7u8; 16];
    let response = server
        .raw()
        .send_signed(&key, "PUT", "/v1/device", REGISTER_BODY.into(), now, nonce)
        .await;
    assert_eq!(response.status, 200);

    let TestServer {
        server: running,
        dir,
        ..
    } = server;
    let config = running.state.config.clone();
    running.shutdown().await;

    let server = TestServer::start_in(dir, config).await;
    server
        .raw()
        .send_signed(&key, "PUT", "/v1/device", REGISTER_BODY.into(), now, nonce)
        .await
        .assert_error(401, "unauthorized");
}

#[tokio::test]
async fn nonce_can_be_forgotten_only_after_the_window() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let now = server.now_ms();
    raw.send_signed(
        &key,
        "PUT",
        "/v1/device",
        REGISTER_BODY.into(),
        now,
        [1; 16],
    )
    .await;
    assert_eq!(server.server.state.db.counts().await.unwrap().2, 1);

    // Cleanup inside the window keeps the nonce …
    server.clock.advance_ms(WINDOW_MS - 1000);
    ferrybeam_server::run_cleanup(&server.server.state)
        .await
        .unwrap();
    assert_eq!(server.server.state.db.counts().await.unwrap().2, 1);
    raw.send_signed(
        &key,
        "PUT",
        "/v1/device",
        REGISTER_BODY.into(),
        now,
        [1; 16],
    )
    .await
    .assert_error(401, "unauthorized");

    // … and drops it once the timestamp itself can no longer be accepted.
    server.clock.advance_ms(3000);
    let stats = ferrybeam_server::run_cleanup(&server.server.state)
        .await
        .unwrap();
    assert_eq!(stats.expired_nonces, 1);
    raw.send_signed(
        &key,
        "PUT",
        "/v1/device",
        REGISTER_BODY.into(),
        now,
        [1; 16],
    )
    .await
    .assert_error(401, "unauthorized"); // now rejected by the timestamp check
}

#[tokio::test]
async fn missing_or_malformed_headers_are_rejected() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let signed = auth::sign_request(
        &key,
        "GET",
        "/v1/mailbox",
        b"",
        auth::unix_time_ms(),
        &[1; 16],
    );
    let all = signed.pairs();

    // No auth headers at all.
    raw.send("GET", "/v1/mailbox", &[], vec![])
        .await
        .assert_error(401, "unauthorized");

    // Each header missing in turn.
    for skip in [
        HEADER_DEVICE,
        HEADER_TIMESTAMP,
        HEADER_NONCE,
        HEADER_SIGNATURE,
    ] {
        let headers: Vec<_> = all.iter().copied().filter(|(n, _)| *n != skip).collect();
        let response = raw.send("GET", "/v1/mailbox", &headers, vec![]).await;
        response.assert_error(401, "unauthorized");
        assert!(
            response.json()["error"]["message"]
                .as_str()
                .unwrap()
                .contains(skip),
            "{}",
            response.text()
        );
    }

    // Each header malformed in turn.
    let upper_device = signed.device.to_uppercase();
    let cases: [(&str, &str); 6] = [
        (HEADER_DEVICE, "abcd"),
        (HEADER_DEVICE, &upper_device),
        (HEADER_TIMESTAMP, "yesterday"),
        (HEADER_TIMESTAMP, "-5"),
        (HEADER_NONCE, "00"),
        (HEADER_SIGNATURE, "zz"),
    ];
    for (name, bad) in cases {
        let headers: Vec<_> = all
            .iter()
            .map(|(n, v)| if *n == name { (*n, bad) } else { (*n, *v) })
            .collect();
        raw.send("GET", "/v1/mailbox", &headers, vec![])
            .await
            .assert_error(401, "unauthorized");
    }

    // A device header that is hex but not a valid Ed25519 public key.
    let bogus = "02".to_string() + &"00".repeat(31);
    let headers: Vec<_> = all
        .iter()
        .map(|(n, v)| {
            if *n == HEADER_DEVICE {
                (*n, bogus.as_str())
            } else {
                (*n, *v)
            }
        })
        .collect();
    raw.send("GET", "/v1/mailbox", &headers, vec![])
        .await
        .assert_error(401, "unauthorized");
}

#[tokio::test]
async fn health_check_needs_no_auth() {
    let server = TestServer::start().await;
    let response = server.raw().send("GET", "/healthz", &[], vec![]).await;
    assert_eq!(response.status, 200);
    assert_eq!(response.json()["status"], "ok");
    assert!(response.headers.contains_key(HEADER_SERVER_TIME));
    server.new_client().health().await.unwrap();
}

#[tokio::test]
async fn one_device_cannot_act_as_another() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    b.post_envelope(a.device_id(), b"for a".to_vec())
        .await
        .unwrap();

    // b reads its own (empty) mailbox, never a's.
    assert!(b.fetch_mailbox(None).await.unwrap().messages.is_empty());
    // b acking "everything" does not touch a's mailbox.
    assert_eq!(b.ack_mailbox(u64::MAX).await.unwrap().deleted, 0);
    assert_eq!(a.fetch_mailbox(None).await.unwrap().messages.len(), 1);
}

#[tokio::test]
async fn client_corrects_its_clock_from_the_server_time_header() {
    let server = TestServer::start().await;
    // The server lives two hours in the future relative to this machine.
    server.clock.advance_ms(2 * 60 * 60 * 1000);

    let client = server.new_client();
    assert_eq!(client.clock_offset_ms(), 0);
    // First attempt is rejected (timestamp out of window); the client learns
    // the offset from X-FB-Server-Time and its single retry succeeds.
    common::register(&client, &[], None).await;
    let offset = client.clock_offset_ms();
    assert!(
        (offset - 2 * 60 * 60 * 1000).abs() < 30_000,
        "offset {offset}"
    );
    client.fetch_mailbox(None).await.unwrap();

    // With correction disabled the same situation is a plain 401.
    let strict = Client::builder(server.url(), DeviceKey::generate())
        .auto_clock_sync(false)
        .build()
        .unwrap();
    let err = strict.fetch_mailbox(None).await.unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::Unauthorized));
    assert_eq!(err.status(), Some(401));
    assert!(!err.is_retryable());
}
