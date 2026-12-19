//! The FCM HTTP v1 sender against a mock Google: OAuth2 token exchange with a
//! service account JWT, the `messages:send` request format, error handling.
//!
//! NOTE: this exercises our side of the protocol only. It has not been run
//! against the real FCM service.

mod common;

use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use base64::Engine as _;
use common::{register, test_config, TestServer};
use ferrybeam_api::{
    auth::DeviceKey,
    types::{b64_decode, DeviceId, PushPayload, PushProvider},
};
use ferrybeam_server::{
    clock::ManualClock,
    config::FcmConfig,
    push::{
        fcm::{FcmPushSender, ServiceAccount},
        PushError, PushMessage, PushSender,
    },
    Deps, StartError,
};
use ring::signature;
use serde_json::{json, Value};

/// A throw-away RSA key generated for these tests only.
const TEST_KEY_PEM: &str = include_str!("data/fake-fcm-key.pem");
const PROJECT: &str = "test-project";
const CLIENT_EMAIL: &str = "push@test-project.iam.gserviceaccount.com";
const B64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

#[derive(Clone, Debug)]
struct SendCall {
    project: String,
    authorization: String,
    body: Value,
}

#[derive(Default)]
struct MockState {
    token_requests: Mutex<Vec<String>>,
    token_failure: Mutex<Option<(u16, Value)>>,
    tokens_issued: Mutex<u32>,
    sends: Mutex<Vec<SendCall>>,
    /// Scripted answers for the next `messages:send` calls; when empty: 200.
    send_script: Mutex<VecDeque<(u16, Value)>>,
    token_uri: Mutex<String>,
}

#[derive(Clone)]
struct Mock {
    state: Arc<MockState>,
    addr: SocketAddr,
}

impl Mock {
    async fn start() -> Mock {
        let state = Arc::new(MockState::default());
        let app = Router::new()
            .route("/token", post(token_endpoint))
            .route("/v1/projects/{project}/{action}", post(send_endpoint))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        *state.token_uri.lock().unwrap() = format!("http://{addr}/token");
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Mock { state, addr }
    }

    fn base(&self) -> String {
        format!("http://{}", self.addr)
    }

    fn service_account_json(&self) -> String {
        json!({
            "type": "service_account",
            "project_id": PROJECT,
            "private_key_id": "key-id-1",
            "private_key": TEST_KEY_PEM,
            "client_email": CLIENT_EMAIL,
            "token_uri": format!("{}/token", self.base()),
        })
        .to_string()
    }

    fn fcm_config(&self) -> FcmConfig {
        FcmConfig {
            api_base: self.base(),
            timeout_secs: 5,
            ..FcmConfig::default()
        }
    }

    fn sender(&self) -> FcmPushSender {
        let account = ServiceAccount::from_json(&self.service_account_json()).unwrap();
        FcmPushSender::new(account, &self.fcm_config())
            .unwrap()
            .with_retry_backoff(Duration::from_millis(10))
    }

    fn script(&self, answers: &[(u16, Value)]) {
        self.state
            .send_script
            .lock()
            .unwrap()
            .extend(answers.iter().cloned());
    }

    fn sends(&self) -> Vec<SendCall> {
        self.state.sends.lock().unwrap().clone()
    }

    fn token_request_count(&self) -> usize {
        self.state.token_requests.lock().unwrap().len()
    }

    async fn wait_for_sends(&self, n: usize) -> Vec<SendCall> {
        for _ in 0..300 {
            let sends = self.sends();
            if sends.len() >= n {
                return sends;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} FCM sends, got {}", self.sends().len());
    }
}

fn form_value(body: &str, key: &str) -> Option<String> {
    body.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=')?;
        (k == key).then(|| percent_decode(v))
    })
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap();
            out.push(u8::from_str_radix(hex, 16).unwrap());
            i += 3;
        } else {
            out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

/// Verifies the service account assertion the way Google would: RS256
/// signature with the account's public key, issuer, scope, audience, lifetime.
fn check_assertion(jwt: &str, expected_aud: &str) -> Result<(), String> {
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return Err("assertion is not a three part JWT".into());
    }
    let header: Value =
        serde_json::from_slice(&B64URL.decode(parts[0]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let claims: Value =
        serde_json::from_slice(&B64URL.decode(parts[1]).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    let sig = B64URL.decode(parts[2]).map_err(|e| e.to_string())?;

    if header["alg"] != "RS256" || header["typ"] != "JWT" || header["kid"] != "key-id-1" {
        return Err(format!("unexpected JWT header {header}"));
    }
    let pem_body: String = TEST_KEY_PEM
        .lines()
        .filter(|l| !l.starts_with("-----"))
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(pem_body)
        .unwrap();
    let key_pair = signature::RsaKeyPair::from_pkcs8(&der).unwrap();
    let public = signature::UnparsedPublicKey::new(
        &signature::RSA_PKCS1_2048_8192_SHA256,
        key_pair.public().as_ref().to_vec(),
    );
    public
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .map_err(|_| "JWT signature does not verify".to_string())?;

    if claims["iss"] != CLIENT_EMAIL {
        return Err(format!("unexpected iss {}", claims["iss"]));
    }
    if claims["scope"] != "https://www.googleapis.com/auth/firebase.messaging" {
        return Err(format!("unexpected scope {}", claims["scope"]));
    }
    if claims["aud"] != expected_aud {
        return Err(format!("unexpected aud {}", claims["aud"]));
    }
    let (iat, exp) = (
        claims["iat"].as_u64().unwrap_or(0),
        claims["exp"].as_u64().unwrap_or(0),
    );
    let now = ferrybeam_api::auth::unix_time_ms() / 1000;
    if exp != iat + 3600 || iat.abs_diff(now) > 60 {
        return Err(format!("unexpected iat/exp {iat}/{exp} at {now}"));
    }
    Ok(())
}

async fn token_endpoint(
    State(state): State<Arc<MockState>>,
    headers: HeaderMap,
    body: String,
) -> impl IntoResponse {
    state.token_requests.lock().unwrap().push(body.clone());
    if let Some((status, body)) = state.token_failure.lock().unwrap().clone() {
        return (StatusCode::from_u16(status).unwrap(), Json(body));
    }
    let bad = |why: String| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({"error": "invalid_grant", "error_description": why})),
        )
    };
    if headers.get("content-type").and_then(|v| v.to_str().ok())
        != Some("application/x-www-form-urlencoded")
    {
        return bad("wrong content type".into());
    }
    if form_value(&body, "grant_type").as_deref()
        != Some("urn:ietf:params:oauth:grant-type:jwt-bearer")
    {
        return bad("wrong grant_type".into());
    }
    let Some(assertion) = form_value(&body, "assertion") else {
        return bad("no assertion".into());
    };
    let aud = state.token_uri.lock().unwrap().clone();
    if let Err(why) = check_assertion(&assertion, &aud) {
        return bad(why);
    }
    let mut issued = state.tokens_issued.lock().unwrap();
    *issued += 1;
    (
        StatusCode::OK,
        Json(json!({
            "access_token": format!("access-token-{}", *issued),
            "expires_in": 3600,
            "token_type": "Bearer",
        })),
    )
}

async fn send_endpoint(
    State(state): State<Arc<MockState>>,
    Path((project, action)): Path<(String, String)>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> impl IntoResponse {
    if action != "messages:send" {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": {"status": "NOT_FOUND"}})),
        );
    }
    let authorization = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    state.sends.lock().unwrap().push(SendCall {
        project,
        authorization,
        body,
    });
    match state.send_script.lock().unwrap().pop_front() {
        Some((status, body)) => (StatusCode::from_u16(status).unwrap(), Json(body)),
        None => (
            StatusCode::OK,
            Json(json!({"name": "projects/test-project/messages/0:1"})),
        ),
    }
}

fn fcm_error(http: u16, status: &str, error_code: Option<&str>) -> (u16, Value) {
    let mut error = json!({"code": http, "message": "mock error", "status": status});
    if let Some(code) = error_code {
        error["details"] = json!([{
            "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
            "errorCode": code,
        }]);
    }
    (http, json!({"error": error}))
}

fn message(token: &str, payload: PushPayload) -> PushMessage {
    PushMessage {
        recipient: DeviceId::from_bytes([9; 32]),
        provider: PushProvider::Fcm,
        token: token.to_string(),
        topic: None,
        payload,
    }
}

fn sender_id() -> DeviceId {
    DeviceId::from_bytes([3; 32])
}

// ------------------------------------------------------------ sender in isolation

#[tokio::test]
async fn sends_a_high_priority_data_message_with_the_spec_payload() {
    let mock = Mock::start().await;
    let sender = mock.sender();
    assert_eq!(sender.name(), "fcm");
    assert!(sender.delivers(PushProvider::Fcm));

    let envelope = b"\x00\x01opaque envelope bytes\xff";
    sender
        .send(&message(
            "device-token-1",
            PushPayload::mail(sender_id(), envelope),
        ))
        .await
        .unwrap();
    sender
        .send(&message("device-token-1", PushPayload::wake(sender_id())))
        .await
        .unwrap();

    let sends = mock.sends();
    assert_eq!(sends.len(), 2);
    assert_eq!(sends[0].project, PROJECT);
    assert_eq!(sends[0].authorization, "Bearer access-token-1");
    assert_eq!(
        sends[0].body,
        json!({
            "message": {
                "token": "device-token-1",
                "data": {
                    "t": "mail",
                    "from": sender_id().to_hex(),
                    "p": ferrybeam_api::types::b64_encode(envelope),
                },
                "android": {"priority": "HIGH", "ttl": "86400s"},
            }
        })
    );
    assert_eq!(
        sends[1].body,
        json!({
            "message": {
                "token": "device-token-1",
                "data": {"t": "wake", "from": sender_id().to_hex()},
                "android": {"priority": "HIGH", "ttl": "300s"},
            }
        })
    );
    // Every data value is a string, as FCM requires.
    for send in &sends {
        for (_, value) in send.body["message"]["data"].as_object().unwrap() {
            assert!(value.is_string());
        }
    }
}

#[tokio::test]
async fn access_token_is_fetched_once_and_reused() {
    let mock = Mock::start().await;
    let sender = Arc::new(mock.sender());

    // Concurrent first use must not start several token exchanges.
    let mut tasks = Vec::new();
    for n in 0..8 {
        let sender = sender.clone();
        tasks.push(tokio::spawn(async move {
            sender
                .send(&message(
                    &format!("token-{n}"),
                    PushPayload::wake(sender_id()),
                ))
                .await
        }));
    }
    for task in tasks {
        task.await.unwrap().unwrap();
    }
    assert_eq!(mock.token_request_count(), 1);
    assert_eq!(mock.sends().len(), 8);
    assert!(mock
        .sends()
        .iter()
        .all(|s| s.authorization == "Bearer access-token-1"));
}

#[tokio::test]
async fn unregistered_and_sender_mismatch_mean_invalid_token() {
    let mock = Mock::start().await;
    let sender = mock.sender();

    mock.script(&[fcm_error(404, "NOT_FOUND", Some("UNREGISTERED"))]);
    let err = sender
        .send(&message("gone", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::InvalidToken(_)), "{err:?}");

    mock.script(&[fcm_error(
        403,
        "PERMISSION_DENIED",
        Some("SENDER_ID_MISMATCH"),
    )]);
    let err = sender
        .send(&message("other-project", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::InvalidToken(_)), "{err:?}");

    // No retries for definitive answers.
    assert_eq!(mock.sends().len(), 2);
}

#[tokio::test]
async fn other_rejections_do_not_invalidate_the_token() {
    let mock = Mock::start().await;
    let sender = mock.sender();

    // A bare 404 (e.g. wrong project id) must not be read as "token dead".
    mock.script(&[fcm_error(404, "NOT_FOUND", None)]);
    let err = sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Rejected(_)), "{err:?}");

    mock.script(&[fcm_error(400, "INVALID_ARGUMENT", Some("INVALID_ARGUMENT"))]);
    let err = sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Rejected(_)), "{err:?}");

    mock.script(&[fcm_error(403, "PERMISSION_DENIED", None)]);
    let err = sender
        .send(&message(
            "secret-registration-token",
            PushPayload::wake(sender_id()),
        ))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Credentials(_)), "{err:?}");

    assert_eq!(mock.sends().len(), 3);
    // Error text never contains the registration token.
    assert!(!format!("{err} {err:?}").contains("secret-registration-token"));
}

#[tokio::test]
async fn transient_failures_are_retried() {
    let mock = Mock::start().await;
    let sender = mock.sender();

    mock.script(&[
        fcm_error(503, "UNAVAILABLE", Some("UNAVAILABLE")),
        fcm_error(429, "RESOURCE_EXHAUSTED", Some("QUOTA_EXCEEDED")),
    ]);
    sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap();
    assert_eq!(mock.sends().len(), 3, "two failures, then success");

    // Gives up after three attempts.
    mock.script(&[
        fcm_error(500, "INTERNAL", Some("INTERNAL")),
        fcm_error(500, "INTERNAL", Some("INTERNAL")),
        fcm_error(500, "INTERNAL", Some("INTERNAL")),
    ]);
    let err = sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Unavailable(_)), "{err:?}");
    assert_eq!(mock.sends().len(), 6);
}

#[tokio::test]
async fn rejected_access_token_is_refreshed() {
    let mock = Mock::start().await;
    let sender = mock.sender();
    sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap();
    assert_eq!(mock.token_request_count(), 1);

    // Google says the access token is no longer valid: get a new one, retry.
    mock.script(&[fcm_error(401, "UNAUTHENTICATED", None)]);
    sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap();
    assert_eq!(mock.token_request_count(), 2);
    let sends = mock.sends();
    assert_eq!(sends[1].authorization, "Bearer access-token-1");
    assert_eq!(sends[2].authorization, "Bearer access-token-2");
}

#[tokio::test]
async fn token_endpoint_failures_are_reported_as_credential_or_transient_errors() {
    let mock = Mock::start().await;
    let sender = mock.sender();

    *mock.state.token_failure.lock().unwrap() = Some((
        400,
        json!({"error": "invalid_grant", "error_description": "bad key"}),
    ));
    let err = sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Credentials(_)), "{err:?}");
    assert_eq!(
        mock.token_request_count(),
        1,
        "credential errors are not retried"
    );

    *mock.state.token_failure.lock().unwrap() = Some((503, json!({})));
    let err = sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Unavailable(_)), "{err:?}");
    assert_eq!(
        mock.token_request_count(),
        4,
        "transient errors are retried"
    );
    assert!(mock.sends().is_empty());

    // Recovery once the endpoint works again.
    *mock.state.token_failure.lock().unwrap() = None;
    sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap();
}

#[tokio::test]
async fn unreachable_fcm_is_a_transient_error() {
    // Nothing listens on this port.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let dead = listener.local_addr().unwrap();
    drop(listener);

    let account = ServiceAccount::from_json(
        &json!({
            "project_id": PROJECT,
            "private_key": TEST_KEY_PEM,
            "client_email": CLIENT_EMAIL,
            "token_uri": format!("http://{dead}/token"),
        })
        .to_string(),
    )
    .unwrap();
    let config = FcmConfig {
        api_base: format!("http://{dead}"),
        timeout_secs: 2,
        ..FcmConfig::default()
    };
    let sender = FcmPushSender::new(account, &config)
        .unwrap()
        .with_retry_backoff(Duration::from_millis(5));
    let err = sender
        .send(&message("t", PushPayload::wake(sender_id())))
        .await
        .unwrap_err();
    assert!(matches!(err, PushError::Unavailable(_)), "{err:?}");
}

#[test]
fn bad_service_account_material_is_rejected_at_construction() {
    let config = FcmConfig::default();
    let account = |key: &str| {
        ServiceAccount::from_json(
            &json!({"project_id": "p", "client_email": "e", "private_key": key}).to_string(),
        )
        .unwrap()
    };
    for key in [
        "",
        "not a pem",
        "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----\n",
    ] {
        assert!(matches!(
            FcmPushSender::new(account(key), &config),
            Err(PushError::Credentials(_))
        ));
    }
    assert!(FcmPushSender::new(account(TEST_KEY_PEM), &config).is_ok());
}

// ------------------------------------------------------ through the whole server

struct FcmServer {
    server: ferrybeam_server::RunningServer,
    mock: Mock,
    _dir: tempfile::TempDir,
}

async fn start_server_with_fcm() -> FcmServer {
    let mock = Mock::start().await;
    let dir = tempfile::tempdir().unwrap();
    let account_path = dir.path().join("fcm-account.json");
    std::fs::write(&account_path, mock.service_account_json()).unwrap();

    let mut config = test_config(&dir);
    config.push.fcm = mock.fcm_config();
    config.push.fcm.service_account_file = account_path.to_string_lossy().into_owned();
    let server = ferrybeam_server::start(
        config,
        Deps {
            clock: Arc::new(ManualClock::at_system_time()),
            push_sender: None, // build the real FCM sender from configuration
        },
    )
    .await
    .unwrap();
    FcmServer {
        server,
        mock,
        _dir: dir,
    }
}

#[tokio::test]
async fn delivery_and_wake_reach_fcm_end_to_end() {
    let fx = start_server_with_fcm().await;
    let url = fx.server.public_url();
    let a = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    let b = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("b-fcm-registration-token")).await;

    let envelope = vec![0xc3u8; 300];
    a.post_envelope(b.device_id(), envelope.clone())
        .await
        .unwrap();
    let sends = fx.mock.wait_for_sends(1).await;
    let msg = &sends[0].body["message"];
    assert_eq!(msg["token"], "b-fcm-registration-token");
    assert_eq!(msg["data"]["t"], "mail");
    assert_eq!(msg["data"]["from"], a.device_id().to_hex());
    assert_eq!(
        b64_decode(msg["data"]["p"].as_str().unwrap()).unwrap(),
        envelope
    );
    assert_eq!(msg["android"]["priority"], "HIGH");

    // An envelope whose base64 exceeds 3000 characters is announced without content.
    a.post_envelope(b.device_id(), vec![1u8; 4000])
        .await
        .unwrap();
    let sends = fx.mock.wait_for_sends(2).await;
    assert_eq!(
        sends[1].body["message"]["data"],
        json!({"t": "mail", "from": a.device_id().to_hex()})
    );

    assert!(a.wake(b.device_id()).await.unwrap().queued);
    let sends = fx.mock.wait_for_sends(3).await;
    assert_eq!(
        sends[2].body["message"]["data"],
        json!({"t": "wake", "from": a.device_id().to_hex()})
    );

    assert_eq!(fx.mock.token_request_count(), 1);
    fx.server.shutdown().await;
}

#[tokio::test]
async fn unregistered_token_is_cleared_from_the_database() {
    let fx = start_server_with_fcm().await;
    let url = fx.server.public_url();
    let a = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    let b = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("stale-token")).await;
    let db = fx.server.state.db.clone();
    assert!(db.push_target(b.device_id()).await.unwrap().is_some());

    fx.mock
        .script(&[fcm_error(404, "NOT_FOUND", Some("UNREGISTERED"))]);
    // The delivery itself succeeds; the push failure is handled in the background.
    a.post_envelope(b.device_id(), b"hi".to_vec())
        .await
        .unwrap();
    fx.mock.wait_for_sends(1).await;
    for _ in 0..200 {
        if db.push_target(b.device_id()).await.unwrap().is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        db.push_target(b.device_id()).await.unwrap().is_none(),
        "token cleared"
    );
    assert_eq!(b.fetch_mailbox(None).await.unwrap().messages.len(), 1);

    // No further pushes are attempted for this device.
    assert!(!a.wake(b.device_id()).await.unwrap().queued);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(fx.mock.sends().len(), 1);
}

#[tokio::test]
async fn fcm_outage_does_not_affect_the_mailbox() {
    let fx = start_server_with_fcm().await;
    let url = fx.server.public_url();
    let a = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    let b = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("token")).await;

    *fx.mock.state.token_failure.lock().unwrap() = Some((400, json!({"error": "invalid_grant"})));
    let started = std::time::Instant::now();
    a.post_envelope(b.device_id(), b"still stored".to_vec())
        .await
        .unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "request must not wait for FCM"
    );
    assert_eq!(b.fetch_mailbox(None).await.unwrap().messages.len(), 1);
    // A credential problem on our side must not wipe the device's token.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(fx
        .server
        .state
        .db
        .push_target(b.device_id())
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn server_refuses_to_start_with_a_broken_service_account() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = test_config(&dir);

    config.push.fcm.service_account_file = dir.path().join("missing.json").to_string_lossy().into();
    let err = ferrybeam_server::start(config.clone(), Deps::default())
        .await
        .err()
        .unwrap();
    assert!(
        matches!(err, StartError::Push(PushError::Credentials(_))),
        "{err}"
    );

    let bad = dir.path().join("bad.json");
    std::fs::write(
        &bad,
        r#"{"project_id":"p","client_email":"e","private_key":"garbage"}"#,
    )
    .unwrap();
    config.push.fcm.service_account_file = bad.to_string_lossy().into();
    let err = ferrybeam_server::start(config, Deps::default())
        .await
        .err()
        .unwrap();
    assert!(
        matches!(err, StartError::Push(PushError::Credentials(_))),
        "{err}"
    );
}

#[tokio::test]
async fn without_credentials_the_noop_sender_is_used_and_everything_else_works() {
    let dir = tempfile::tempdir().unwrap();
    let config = test_config(&dir);
    assert!(config.push.fcm.service_account_file.is_empty());
    let server = ferrybeam_server::start(config, Deps::default())
        .await
        .unwrap();
    let url = server.public_url();
    let a = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    let b = ferrybeam_api::client::Client::new(&url, DeviceKey::generate()).unwrap();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], Some("some-token")).await;

    let target = server.state.db.push_target(b.device_id()).await.unwrap();
    assert!(!server.state.push.delivers(&target.unwrap()));
    a.post_envelope(b.device_id(), b"x".to_vec()).await.unwrap();
    assert_eq!(b.fetch_mailbox(None).await.unwrap().messages.len(), 1);
    // Wake is accepted (202) but honestly reports that nothing was sent.
    assert!(!a.wake(b.device_id()).await.unwrap().queued);
    // The token is kept for when credentials get configured.
    assert!(server
        .state
        .db
        .push_target(b.device_id())
        .await
        .unwrap()
        .is_some());
    server.shutdown().await;
}

// keep the shared helper type referenced so that the common module stays warning free
#[allow(dead_code)]
fn _uses(_: TestServer) {}
