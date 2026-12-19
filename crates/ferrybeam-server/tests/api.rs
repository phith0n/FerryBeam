//! Every endpoint of `docs/reference/server-api.md`: the success path and each error path.

mod common;

use common::{pair, register, TestServer};
use ferrybeam_api::{
    auth::DeviceKey,
    limits,
    types::{b64_decode, DeviceId, Platform, PushKind, PushRegistration, RegisterDeviceRequest},
    ErrorCode,
};
use ferrybeam_server::push::PushError;

fn code(result: Result<impl std::fmt::Debug, ferrybeam_api::client::ClientError>) -> ErrorCode {
    result.unwrap_err().code().expect("an API error")
}

// ---------------------------------------------------------------- PUT /v1/device

#[tokio::test]
async fn register_creates_then_updates() {
    let server = TestServer::start().await;
    let client = server.new_client();
    let peer = DeviceKey::generate().device_id();

    let first = client
        .register_device(&RegisterDeviceRequest {
            platform: Platform::Android,
            push: Some(PushRegistration::fcm("token-1")),
            allow: vec![peer],
        })
        .await
        .unwrap();
    assert!(first.created);
    assert_eq!(
        first.limits.max_envelope_bytes,
        limits::DEFAULT_MAX_ENVELOPE_BYTES
    );
    assert_eq!(
        first.limits.max_mailbox_bytes,
        limits::DEFAULT_MAX_MAILBOX_BYTES
    );
    assert_eq!(
        first.limits.mailbox_ttl_secs,
        limits::DEFAULT_MAILBOX_TTL_SECS
    );
    assert_eq!(
        first.limits.max_allow_entries,
        limits::DEFAULT_MAX_ALLOW_ENTRIES
    );

    let db = &server.server.state.db;
    assert_eq!(
        db.push_target(client.device_id())
            .await
            .unwrap()
            .unwrap()
            .token,
        "token-1"
    );

    // A second PUT replaces the whole registration: token cleared, allow replaced.
    let second = client
        .register_device(&RegisterDeviceRequest {
            platform: Platform::Android,
            push: None,
            allow: vec![],
        })
        .await
        .unwrap();
    assert!(!second.created);
    assert!(db.push_target(client.device_id()).await.unwrap().is_none());
    assert_eq!(db.counts().await.unwrap().0, 1);
}

#[tokio::test]
async fn register_rejects_invalid_input() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let put = |body: String| {
        let raw = &raw;
        let key = &key;
        async move {
            raw.send_signed_now(key, "PUT", "/v1/device", body.into_bytes())
                .await
        }
    };

    put("not json".into())
        .await
        .assert_error(400, "bad_request");
    put("{}".into()).await.assert_error(400, "bad_request"); // platform missing
    put(r#"{"platform":"Has Spaces"}"#.into())
        .await
        .assert_error(400, "bad_request");
    put(r#"{"platform":""}"#.into())
        .await
        .assert_error(400, "bad_request");
    put(r#"{"platform":"cli","allow":["abc"]}"#.into())
        .await
        .assert_error(400, "bad_request");
    put(r#"{"platform":"cli","push":{"provider":"apns","token":"x"}}"#.into())
        .await
        .assert_error(400, "bad_request");
    put(r#"{"platform":"cli","push":{"provider":"fcm","token":""}}"#.into())
        .await
        .assert_error(400, "bad_request");
    put(r#"{"platform":"cli","push":{"provider":"fcm","token":"has space"}}"#.into())
        .await
        .assert_error(400, "bad_request");
    let long_token = "t".repeat(limits::MAX_PUSH_TOKEN_BYTES + 1);
    put(format!(
        r#"{{"platform":"cli","push":{{"provider":"fcm","token":"{long_token}"}}}}"#
    ))
    .await
    .assert_error(400, "bad_request");

    // One more allow entry than permitted.
    let too_many: Vec<String> = (0..=limits::DEFAULT_MAX_ALLOW_ENTRIES)
        .map(|_| format!("\"{}\"", DeviceKey::generate().device_id()))
        .collect();
    put(format!(
        r#"{{"platform":"cli","allow":[{}]}}"#,
        too_many.join(",")
    ))
    .await
    .assert_error(400, "bad_request");

    // A JSON body larger than the server accepts at all.
    let huge = format!(
        r#"{{"platform":"cli","x":"{}"}}"#,
        "a".repeat(limits::MAX_JSON_BODY_BYTES)
    );
    put(huge).await.assert_error(413, "too_large");

    // None of this registered the device.
    assert_eq!(server.server.state.db.counts().await.unwrap().0, 0);

    // Unknown platforms and unknown fields are accepted (forward compatibility),
    // duplicates and the device itself in `allow` do not count.
    let me = key.device_id();
    let response = put(format!(
        r#"{{"platform":"harmonyos","push":null,"allow":["{me}","{me}"],"future_field":true}}"#
    ))
    .await;
    assert_eq!(response.status, 200, "{}", response.text());
}

#[tokio::test]
async fn register_respects_the_device_cap() {
    let server = TestServer::start_with(|c| c.limits.max_devices = 2).await;
    let a = server.new_client();
    let b = server.new_client();
    let c = server.new_client();
    register(&a, &[], None).await;
    register(&b, &[], None).await;

    let err = c
        .register_device(&RegisterDeviceRequest {
            platform: Platform::Cli,
            push: None,
            allow: vec![],
        })
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::Forbidden));
    assert_eq!(err.status(), Some(403));

    // Existing devices can still update, and a freed slot can be reused.
    register(&a, &[b.device_id()], None).await;
    b.delete_device().await.unwrap();
    register(&c, &[], None).await;
}

// ------------------------------------------------------------- DELETE /v1/device

#[tokio::test]
async fn delete_device_removes_registration_and_mailbox() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    b.post_envelope(a.device_id(), b"pending".to_vec())
        .await
        .unwrap();
    assert_eq!(server.server.state.db.counts().await.unwrap().1, 1);

    a.delete_device().await.unwrap();
    let (devices, envelopes, _) = server.server.state.db.counts().await.unwrap();
    assert_eq!((devices, envelopes), (1, 0));

    // Deleting again is not an error.
    a.delete_device().await.unwrap();

    // The device is gone for senders and for itself.
    assert_eq!(
        code(b.post_envelope(a.device_id(), b"x".to_vec()).await),
        ErrorCode::NotFound
    );
    assert_eq!(code(b.wake(a.device_id()).await), ErrorCode::NotFound);
    assert_eq!(code(a.fetch_mailbox(None).await), ErrorCode::NotFound);
    assert_eq!(code(a.ack_mailbox(1).await), ErrorCode::NotFound);

    // After registering again the old mailbox content does not come back.
    register(&a, &[b.device_id()], None).await;
    assert!(a.fetch_mailbox(None).await.unwrap().messages.is_empty());
}

// ------------------------------------------------- POST /v1/mailbox/{recipient}

#[tokio::test]
async fn deliver_read_ack_round_trip() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;

    // Arbitrary binary, including bytes that are not valid UTF-8.
    let envelopes: Vec<Vec<u8>> = vec![
        vec![0x00, 0xff, 0xfe, 0x80, 0x0a, 0x0d],
        b"second".to_vec(),
        vec![0xaa; 1000],
    ];
    let mut ids = Vec::new();
    for envelope in &envelopes {
        ids.push(
            a.post_envelope(b.device_id(), envelope.clone())
                .await
                .unwrap(),
        );
    }
    assert!(ids.windows(2).all(|w| w[0] < w[1]), "ids ascend: {ids:?}");

    let page = b.fetch_mailbox(None).await.unwrap();
    assert!(!page.more);
    assert_eq!(page.messages.iter().map(|m| m.id).collect::<Vec<_>>(), ids);
    for (message, envelope) in page.messages.iter().zip(&envelopes) {
        assert_eq!(message.sender, a.device_id());
        assert_eq!(message.received_at_ms, server.now_ms());
        assert_eq!(
            &message.payload().unwrap(),
            envelope,
            "payload is returned unchanged"
        );
    }

    // Reading does not delete.
    assert_eq!(b.fetch_mailbox(None).await.unwrap().messages.len(), 3);

    // Ack up to the second id deletes exactly two.
    assert_eq!(b.ack_mailbox(ids[1]).await.unwrap().deleted, 2);
    let page = b.fetch_mailbox(None).await.unwrap();
    assert_eq!(
        page.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        ids[2..]
    );

    // Ack is idempotent, and acking beyond the end is fine.
    assert_eq!(b.ack_mailbox(ids[1]).await.unwrap().deleted, 0);
    assert_eq!(b.ack_mailbox(u64::MAX).await.unwrap().deleted, 1);
    assert!(b.fetch_mailbox(None).await.unwrap().messages.is_empty());

    // The sender's own mailbox was never involved.
    assert!(a.fetch_mailbox(None).await.unwrap().messages.is_empty());
}

#[tokio::test]
async fn deliver_error_paths() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    let stranger = server.new_client(); // valid key, not in anybody's allow list
    let unregistered = DeviceKey::generate().device_id();

    // not_found: recipient not registered.
    let err = a
        .post_envelope(unregistered, b"x".to_vec())
        .await
        .unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(404), Some(ErrorCode::NotFound))
    );

    // forbidden: sender not in the recipient's allow list. The sender does not
    // even have to be registered itself.
    let err = stranger
        .post_envelope(b.device_id(), b"x".to_vec())
        .await
        .unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(403), Some(ErrorCode::Forbidden))
    );
    register(&stranger, &[b.device_id()], None).await;
    assert_eq!(
        code(stranger.post_envelope(b.device_id(), b"x".to_vec()).await),
        ErrorCode::Forbidden,
        "allowing b on the stranger's side does not grant the stranger anything"
    );

    // A device is not implicitly allowed to deliver to itself.
    assert_eq!(
        code(a.post_envelope(a.device_id(), b"x".to_vec()).await),
        ErrorCode::Forbidden
    );

    // bad_request: empty envelope, malformed recipient.
    assert_eq!(
        code(a.post_envelope(b.device_id(), Vec::new()).await),
        ErrorCode::BadRequest
    );
    let raw = server.raw();
    let key = DeviceKey::generate();
    raw.send_signed_now(&key, "POST", "/v1/mailbox/abc", b"x".to_vec())
        .await
        .assert_error(400, "bad_request");
    raw.send_signed_now(&key, "POST", "/v1/mailbox/", b"x".to_vec())
        .await
        .assert_error(404, "not_found");
    let upper = format!("/v1/mailbox/{}", b.device_id().to_hex().to_uppercase());
    raw.send_signed_now(&key, "POST", &upper, b"x".to_vec())
        .await
        .assert_error(400, "bad_request");

    // Nothing was stored by any failed attempt.
    assert_eq!(server.server.state.db.counts().await.unwrap().1, 0);
}

#[tokio::test]
async fn allow_list_changes_take_effect_immediately() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    a.post_envelope(b.device_id(), b"1".to_vec()).await.unwrap();

    // b removes a (e.g. a was removed from the circle).
    register(&b, &[], None).await;
    assert_eq!(
        code(a.post_envelope(b.device_id(), b"2".to_vec()).await),
        ErrorCode::Forbidden
    );
    assert_eq!(code(a.wake(b.device_id()).await), ErrorCode::Forbidden);
    // What was delivered before stays readable.
    assert_eq!(b.fetch_mailbox(None).await.unwrap().messages.len(), 1);

    register(&b, &[a.device_id()], None).await;
    a.post_envelope(b.device_id(), b"3".to_vec()).await.unwrap();
}

// ------------------------------------------------------------- GET /v1/mailbox

#[tokio::test]
async fn mailbox_pagination() {
    let server = TestServer::start_with(|c| {
        c.limits.mailbox_page_default = 4;
        c.limits.mailbox_page_max = 6;
    })
    .await;
    let (a, b) = pair(&server).await;
    let mut ids = Vec::new();
    for n in 0..10u8 {
        ids.push(a.post_envelope(b.device_id(), vec![n]).await.unwrap());
    }

    // Default page size.
    let page = b.fetch_mailbox(None).await.unwrap();
    assert_eq!(
        page.messages.iter().map(|m| m.id).collect::<Vec<_>>(),
        ids[..4]
    );
    assert!(page.more);

    // Explicit limit.
    let page = b.fetch_mailbox(Some(1)).await.unwrap();
    assert_eq!(page.messages.len(), 1);
    assert!(page.more);

    // A limit above the maximum is clamped, not rejected.
    let page = b.fetch_mailbox(Some(1000)).await.unwrap();
    assert_eq!(page.messages.len(), 6);
    assert!(page.more);

    // Drain: read a page, ack it, repeat.
    let mut seen = Vec::new();
    loop {
        let page = b.fetch_mailbox(Some(3)).await.unwrap();
        let Some(last) = page.messages.last().map(|m| m.id) else {
            break;
        };
        seen.extend(page.messages.iter().map(|m| m.id));
        b.ack_mailbox(last).await.unwrap();
        if !page.more {
            break;
        }
    }
    assert_eq!(seen, ids);

    // Exactly `limit` messages left: `more` is false.
    for n in 0..3u8 {
        a.post_envelope(b.device_id(), vec![n]).await.unwrap();
    }
    let page = b.fetch_mailbox(Some(3)).await.unwrap();
    assert_eq!(page.messages.len(), 3);
    assert!(!page.more);
}

#[tokio::test]
async fn mailbox_read_error_paths() {
    let server = TestServer::start().await;
    let raw = server.raw();

    // not_found: the caller is not registered.
    let stranger = server.new_client();
    let err = stranger.fetch_mailbox(None).await.unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(404), Some(ErrorCode::NotFound))
    );

    // bad_request: unusable limit.
    let key = DeviceKey::generate();
    raw.send_signed_now(&key, "PUT", "/v1/device", br#"{"platform":"cli"}"#.to_vec())
        .await;
    for query in ["limit=0", "limit=-1", "limit=abc", "limit="] {
        raw.send_signed_now(&key, "GET", &format!("/v1/mailbox?{query}"), vec![])
            .await
            .assert_error(400, "bad_request");
    }
    // Unknown query parameters are ignored.
    let response = raw
        .send_signed_now(&key, "GET", "/v1/mailbox?limit=5&future=1", vec![])
        .await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.json(),
        serde_json::json!({"messages": [], "more": false})
    );
}

#[tokio::test]
async fn mailbox_response_has_the_documented_json_shape() {
    let server = TestServer::start().await;
    let a = DeviceKey::generate();
    let (ca, cb) = (server.client_for(a.clone()), server.new_client());
    register(&ca, &[cb.device_id()], None).await;
    let id = cb
        .post_envelope(ca.device_id(), b"\x01\x02\x03".to_vec())
        .await
        .unwrap();

    let response = server
        .raw()
        .send_signed_now(&a, "GET", "/v1/mailbox?limit=10", vec![])
        .await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.json(),
        serde_json::json!({
            "messages": [{
                "id": id,
                "sender": cb.device_id().to_hex(),
                "received_at_ms": server.now_ms(),
                "payload_b64": "AQID",
            }],
            "more": false,
        })
    );
}

// ---------------------------------------------------------- POST /v1/mailbox/ack

#[tokio::test]
async fn ack_error_paths() {
    let server = TestServer::start().await;
    let raw = server.raw();

    let stranger = server.new_client();
    assert_eq!(code(stranger.ack_mailbox(5).await), ErrorCode::NotFound);

    let key = DeviceKey::generate();
    raw.send_signed_now(&key, "PUT", "/v1/device", br#"{"platform":"cli"}"#.to_vec())
        .await;
    for body in [
        "",
        "{}",
        r#"{"up_to_id":"7"}"#,
        r#"{"up_to_id":-1}"#,
        "null",
        "7",
    ] {
        raw.send_signed_now(&key, "POST", "/v1/mailbox/ack", body.as_bytes().to_vec())
            .await
            .assert_error(400, "bad_request");
    }
    let ok = raw
        .send_signed_now(
            &key,
            "POST",
            "/v1/mailbox/ack",
            br#"{"up_to_id":7}"#.to_vec(),
        )
        .await;
    assert_eq!(ok.status, 200);
    assert_eq!(ok.json(), serde_json::json!({"deleted": 0}));
}

// ------------------------------------------------------ POST /v1/wake/{recipient}

#[tokio::test]
async fn wake_sends_a_push_and_stores_nothing() {
    let server = TestServer::start().await;
    let a = server.new_client();
    let b = server.new_client();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("b-push-token")).await;

    // Raw request to check the status code and body shape.
    let response = a.wake(b.device_id()).await.unwrap();
    assert!(response.queued);

    let sent = server.push.wait_for(1).await;
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].recipient, b.device_id());
    assert_eq!(sent[0].token, "b-push-token");
    assert_eq!(sent[0].payload.t, PushKind::Wake);
    assert_eq!(sent[0].payload.from, a.device_id());
    assert!(sent[0].payload.p.is_none());

    // Nothing was stored.
    assert_eq!(server.server.state.db.counts().await.unwrap().1, 0);
    assert!(b.fetch_mailbox(None).await.unwrap().messages.is_empty());

    // A recipient without a push token: still 202, but nothing queued.
    let response = b.wake(a.device_id()).await.unwrap();
    assert!(!response.queued);
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(server.push.sent().len(), 1);
}

#[tokio::test]
async fn wake_status_code_and_error_paths() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    let raw = server.raw();
    let key = DeviceKey::generate();
    let keyed = server.client_for(key.clone());
    register(&b, &[a.device_id(), keyed.device_id()], None).await;

    let response = raw
        .send_signed_now(&key, "POST", &format!("/v1/wake/{}", b.device_id()), vec![])
        .await;
    assert_eq!(response.status, 202);
    assert_eq!(response.json(), serde_json::json!({"queued": false}));

    let unregistered = DeviceKey::generate().device_id();
    let err = a.wake(unregistered).await.unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(404), Some(ErrorCode::NotFound))
    );

    let stranger = server.new_client();
    let err = stranger.wake(b.device_id()).await.unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(403), Some(ErrorCode::Forbidden))
    );

    raw.send_signed_now(&key, "POST", "/v1/wake/not-a-device-id", vec![])
        .await
        .assert_error(400, "bad_request");
}

// --------------------------------------------------------------- push on deliver

#[tokio::test]
async fn delivery_pushes_and_embeds_only_small_envelopes() {
    let server = TestServer::start().await;
    let a = server.new_client();
    let b = server.new_client();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("b-token")).await;

    // 2250 bytes -> exactly 3000 base64 characters: embedded.
    let small = vec![0x5a; 2250];
    a.post_envelope(b.device_id(), small.clone()).await.unwrap();
    // 2251 bytes -> 3004 characters: not embedded.
    let big = vec![0x5a; 2251];
    a.post_envelope(b.device_id(), big).await.unwrap();

    let sent = server.push.wait_for(2).await;
    assert_eq!(sent[0].payload.t, PushKind::Mail);
    assert_eq!(sent[0].payload.from, a.device_id());
    let embedded = sent[0]
        .payload
        .p
        .as_ref()
        .expect("small envelope is embedded");
    assert_eq!(embedded.len(), 3000);
    assert_eq!(b64_decode(embedded).unwrap(), small);

    assert_eq!(sent[1].payload.t, PushKind::Mail);
    assert!(
        sent[1].payload.p.is_none(),
        "large envelope is not embedded"
    );

    // Delivering to a device without a token pushes nothing.
    b.post_envelope(a.device_id(), b"x".to_vec()).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert_eq!(server.push.sent().len(), 2);
}

#[tokio::test]
async fn invalid_push_token_is_cleared_but_only_if_unchanged() {
    let server = TestServer::start().await;
    let a = server.new_client();
    let b = server.new_client();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("dead-token")).await;
    let db = &server.server.state.db;

    // A transient failure keeps the token.
    server
        .push
        .fail_with(Some(PushError::Unavailable("503".into())));
    a.wake(b.device_id()).await.unwrap();
    server.push.wait_for(1).await;
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    assert!(db.push_target(b.device_id()).await.unwrap().is_some());

    // The push service says the token is dead: it is removed …
    server
        .push
        .fail_with(Some(PushError::InvalidToken("UNREGISTERED".into())));
    a.post_envelope(b.device_id(), b"hello".to_vec())
        .await
        .unwrap();
    server.push.wait_for(2).await;
    for _ in 0..100 {
        if db.push_target(b.device_id()).await.unwrap().is_none() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(db.push_target(b.device_id()).await.unwrap().is_none());

    // … the envelope itself was stored regardless, and later wakes queue nothing.
    assert_eq!(b.fetch_mailbox(None).await.unwrap().messages.len(), 1);
    assert!(!a.wake(b.device_id()).await.unwrap().queued);

    // The device registers a fresh token and is reachable again.
    server.push.fail_with(None);
    register(&b, &[a.device_id()], Some("fresh-token")).await;
    assert!(a.wake(b.device_id()).await.unwrap().queued);
    let sent = server.push.wait_for(3).await;
    assert_eq!(sent[2].token, "fresh-token");
    assert!(db.push_target(b.device_id()).await.unwrap().is_some());
}

// --------------------------------------------------------------------- routing

#[tokio::test]
async fn unknown_routes_and_methods_use_the_error_envelope() {
    let server = TestServer::start().await;
    let raw = server.raw();
    raw.send("GET", "/nope", &[], vec![])
        .await
        .assert_error(404, "not_found");
    raw.send("GET", "/v1/nope", &[], vec![])
        .await
        .assert_error(404, "not_found");
    raw.send("POST", "/healthz", &[], vec![])
        .await
        .assert_error(405, "bad_request");

    // A wrong method on a signed route.
    let key = DeviceKey::generate();
    let response = raw
        .send_signed_now(&key, "PATCH", "/v1/device", vec![])
        .await;
    response.assert_error(405, "bad_request");
}

#[tokio::test]
async fn device_ids_in_responses_are_lowercase_hex() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    a.post_envelope(b.device_id(), b"x".to_vec()).await.unwrap();
    let message = &b.fetch_mailbox(None).await.unwrap().messages[0];
    let hex = message.sender.to_hex();
    assert_eq!(hex.len(), 64);
    assert_eq!(hex, hex.to_lowercase());
    assert_eq!(DeviceId::from_hex(&hex).unwrap(), a.device_id());
}
