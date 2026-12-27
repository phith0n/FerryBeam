//! The APNs sender against a mock Apple (HTTP/2 without TLS): provider token
//! (ES256 JWT), request headers and payload, the two environments, error
//! handling, and the end-to-end path through the server.
//!
//! NOTE: this exercises our side of the protocol only. It has not been run
//! against the real APNs.

mod common;

use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, Version},
    response::IntoResponse,
    routing::post,
    Json, Router,
};
use base64::Engine as _;
use common::test_config;
use ferrybeam_api::{
    auth::DeviceKey,
    client::Client,
    types::{
        b64_decode, DeviceId, Platform, PushPayload, PushProvider, PushRegistration,
        RegisterDeviceRequest,
    },
};
use ferrybeam_server::{
    clock::ManualClock,
    config::ApnsConfig,
    push::{apns::ApnsPushSender, PushError, PushMessage, PushSender},
    Deps,
};
use ring::{
    rand::SystemRandom,
    signature::{self, EcdsaKeyPair, KeyPair},
};
use serde_json::{json, Value};

const KEY_ID: &str = "ABCDE12345";
const TEAM_ID: &str = "365SB2575S";
const TOKEN: &str = "a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d7e8f90";
const B64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

#[derive(Clone, Debug)]
struct Call {
    env: String,
    token: String,
    headers: HeaderMap,
    body: Value,
}

struct MockState {
    public_key: Vec<u8>,
    calls: Mutex<Vec<Call>>,
    /// Scripted answers for the next calls; when empty: 200.
    script: Mutex<VecDeque<(u16, Option<&'static str>)>>,
}

#[derive(Clone)]
struct Mock {
    state: Arc<MockState>,
    addr: SocketAddr,
    key_pem: String,
}

impl Mock {
    async fn start() -> Mock {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&signature::ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .unwrap();
        let pair = EcdsaKeyPair::from_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8.as_ref(),
            &rng,
        )
        .unwrap();
        let body = base64::engine::general_purpose::STANDARD.encode(pkcs8.as_ref());
        let key_pem = format!("-----BEGIN PRIVATE KEY-----\n{body}\n-----END PRIVATE KEY-----\n");
        let state = Arc::new(MockState {
            public_key: pair.public_key().as_ref().to_vec(),
            calls: Mutex::new(Vec::new()),
            script: Mutex::new(VecDeque::new()),
        });
        let app = Router::new()
            .route("/{env}/3/device/{token}", post(endpoint))
            .with_state(state.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Mock {
            state,
            addr,
            key_pem,
        }
    }

    fn config(&self) -> ApnsConfig {
        ApnsConfig {
            key_id: KEY_ID.into(),
            team_id: TEAM_ID.into(),
            production_base: format!("http://{}/prod", self.addr),
            sandbox_base: format!("http://{}/sandbox", self.addr),
            timeout_secs: 5,
            ..ApnsConfig::default()
        }
    }

    fn sender(&self) -> ApnsPushSender {
        ApnsPushSender::new(&self.key_pem, &self.config())
            .unwrap()
            .with_retry_backoff(Duration::from_millis(10))
    }

    fn script(&self, answers: &[(u16, Option<&'static str>)]) {
        self.state
            .script
            .lock()
            .unwrap()
            .extend(answers.iter().copied());
    }

    fn calls(&self) -> Vec<Call> {
        self.state.calls.lock().unwrap().clone()
    }

    async fn wait_for_calls(&self, n: usize) -> Vec<Call> {
        for _ in 0..300 {
            let calls = self.calls();
            if calls.len() >= n {
                return calls;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} APNs calls, got {}", self.calls().len());
    }
}

/// Checks the provider token like APNs would: ES256 over header.claims,
/// `kid` = key id, `iss` = team id, `iat` close to now.
fn check_jwt(authorization: &str, public_key: &[u8]) -> Result<(), String> {
    let jwt = authorization
        .strip_prefix("bearer ")
        .ok_or("authorization is not 'bearer <jwt>'")?;
    let parts: Vec<&str> = jwt.split('.').collect();
    if parts.len() != 3 {
        return Err("JWT does not have three parts".into());
    }
    let header: Value = serde_json::from_slice(&B64URL.decode(parts[0]).unwrap()).unwrap();
    let claims: Value = serde_json::from_slice(&B64URL.decode(parts[1]).unwrap()).unwrap();
    if header != json!({"alg": "ES256", "kid": KEY_ID}) {
        return Err(format!("bad header {header}"));
    }
    let now = ferrybeam_api::auth::unix_time_ms() / 1000;
    let iat = claims["iat"].as_u64().ok_or("no iat")?;
    if claims["iss"] != TEAM_ID || iat.abs_diff(now) > 60 || claims.as_object().unwrap().len() != 2
    {
        return Err(format!("bad claims {claims}"));
    }
    let sig = B64URL.decode(parts[2]).unwrap();
    signature::UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_FIXED, public_key)
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
        .map_err(|_| "signature does not verify".to_string())
}

async fn endpoint(
    State(state): State<Arc<MockState>>,
    Path((env, token)): Path<(String, String)>,
    version: Version,
    headers: HeaderMap,
    body: String,
) -> impl IntoResponse {
    assert_eq!(version, Version::HTTP_2, "APNs only speaks HTTP/2");
    let auth = headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    if let Err(e) = check_jwt(auth, &state.public_key) {
        panic!("invalid provider token: {e}");
    }
    state.calls.lock().unwrap().push(Call {
        env,
        token,
        headers,
        body: serde_json::from_str(&body).unwrap(),
    });
    match state.script.lock().unwrap().pop_front() {
        None | Some((200, _)) => StatusCode::OK.into_response(),
        Some((status, reason)) => (
            StatusCode::from_u16(status).unwrap(),
            Json(json!({"reason": reason})),
        )
            .into_response(),
    }
}

fn message(provider: PushProvider, topic: &str, payload: PushPayload) -> PushMessage {
    PushMessage {
        recipient: DeviceId::from_bytes([9; 32]),
        provider,
        token: TOKEN.into(),
        topic: Some(topic.into()),
        payload,
    }
}

fn header<'a>(call: &'a Call, name: &str) -> &'a str {
    call.headers.get(name).unwrap().to_str().unwrap()
}

#[tokio::test]
async fn alert_and_background_pushes_go_to_the_right_environment() {
    let mock = Mock::start().await;
    let sender = mock.sender();
    assert!(sender.delivers(PushProvider::ApnsSandbox));
    assert!(!sender.delivers(PushProvider::Fcm));
    let from = DeviceId::from_bytes([3; 32]);

    let envelope = b"\x03opaque envelope";
    let mail = PushPayload::mail(from, envelope);
    sender
        .send(&message(PushProvider::Apns, "app.ferrybeam", mail))
        .await
        .unwrap();
    sender
        .send(&message(
            PushProvider::ApnsSandbox,
            "app.ferrybeam.dev",
            PushPayload::wake(from),
        ))
        .await
        .unwrap();

    let calls = mock.calls();
    let (alert, wake) = (&calls[0], &calls[1]);
    assert_eq!((alert.env.as_str(), alert.token.as_str()), ("prod", TOKEN));
    assert_eq!(header(alert, "apns-topic"), "app.ferrybeam");
    assert_eq!(header(alert, "apns-push-type"), "alert");
    assert_eq!(header(alert, "apns-priority"), "10");
    let expiration: u64 = header(alert, "apns-expiration").parse().unwrap();
    let now = ferrybeam_api::auth::unix_time_ms() / 1000;
    assert!(expiration.abs_diff(now + 86_400) < 60);
    assert_eq!(alert.body["aps"]["mutable-content"], 1);
    assert_eq!(alert.body["aps"]["alert"]["loc-key"], "notify.hidden");
    assert_eq!(alert.body["aps"]["category"], "app.ferrybeam.item");
    assert_eq!(alert.body["t"], "mail");
    assert_eq!(alert.body["from"], from.to_hex());
    assert_eq!(
        b64_decode(alert.body["p"].as_str().unwrap()).unwrap(),
        envelope
    );

    assert_eq!(wake.env, "sandbox");
    assert_eq!(header(wake, "apns-topic"), "app.ferrybeam.dev");
    assert_eq!(header(wake, "apns-push-type"), "background");
    assert_eq!(header(wake, "apns-priority"), "5");
    assert_eq!(
        wake.body,
        json!({"aps": {"content-available": 1}, "t": "wake", "from": from.to_hex()})
    );
    // One provider token for both.
    assert_eq!(
        header(alert, "authorization"),
        header(wake, "authorization")
    );
}

#[tokio::test]
async fn apns_errors_are_mapped() {
    let mock = Mock::start().await;
    let sender = mock.sender();
    let send = |provider| {
        let msg = message(
            provider,
            "app.ferrybeam",
            PushPayload::wake(DeviceId::from_bytes([3; 32])),
        );
        let sender = &sender;
        async move { sender.send(&msg).await }
    };

    // Dead tokens.
    mock.script(&[(410, Some("Unregistered")), (400, Some("BadDeviceToken"))]);
    assert!(matches!(
        send(PushProvider::Apns).await,
        Err(PushError::InvalidToken(_))
    ));
    assert!(matches!(
        send(PushProvider::Apns).await,
        Err(PushError::InvalidToken(_))
    ));

    // Possibly our own mistake: the token stays.
    mock.script(&[(400, Some("DeviceTokenNotForTopic"))]);
    assert!(matches!(
        send(PushProvider::Apns).await,
        Err(PushError::Rejected(_))
    ));
    mock.script(&[(403, Some("InvalidProviderToken"))]);
    assert!(matches!(
        send(PushProvider::Apns).await,
        Err(PushError::Credentials(_))
    ));

    // Expired provider token: a new one is made and the push retried.
    let before = mock.calls().len();
    mock.script(&[(403, Some("ExpiredProviderToken"))]);
    send(PushProvider::Apns).await.unwrap();
    let calls = mock.calls();
    assert_eq!(calls.len(), before + 2);
    assert_ne!(
        header(&calls[before], "authorization"),
        header(&calls[before + 1], "authorization")
    );

    // Transient failures are retried, up to three attempts.
    mock.script(&[
        (503, Some("ServiceUnavailable")),
        (429, Some("TooManyRequests")),
    ]);
    send(PushProvider::Apns).await.unwrap();
    mock.script(&[(500, None), (500, None), (500, None)]);
    assert!(matches!(
        send(PushProvider::Apns).await,
        Err(PushError::Unavailable(_))
    ));

    // A topic the server is not configured for never reaches Apple.
    let before = mock.calls().len();
    let other = message(
        PushProvider::Apns,
        "com.example.other",
        PushPayload::wake(DeviceId::from_bytes([3; 32])),
    );
    assert!(matches!(
        sender.send(&other).await,
        Err(PushError::Rejected(_))
    ));
    assert_eq!(mock.calls().len(), before);

    // A key that is not P-256 PKCS#8 is refused up front.
    assert!(matches!(
        ApnsPushSender::new(
            "-----BEGIN PRIVATE KEY-----\nAQID\n-----END PRIVATE KEY-----\n",
            &mock.config()
        ),
        Err(PushError::Credentials(_))
    ));
}

#[tokio::test]
async fn server_pushes_to_ios_devices_and_clears_dead_tokens() {
    let mock = Mock::start().await;
    let dir = tempfile::tempdir().unwrap();
    let key_path = dir.path().join("AuthKey_ABCDE12345.p8");
    std::fs::write(&key_path, &mock.key_pem).unwrap();
    let mut config = test_config(&dir);
    config.push.apns = mock.config();
    config.push.apns.key_file = key_path.to_string_lossy().into_owned();
    let server = ferrybeam_server::start(
        config,
        Deps {
            clock: Arc::new(ManualClock::at_system_time()),
            push_sender: None, // build the real APNs sender from configuration
        },
    )
    .await
    .unwrap();
    let url = server.public_url();
    let a = Client::new(&url, DeviceKey::generate()).unwrap();
    let b = Client::new(&url, DeviceKey::generate()).unwrap();
    let register = |client: &Client, allow: DeviceId, push: Option<PushRegistration>| {
        let request = RegisterDeviceRequest {
            platform: Platform::Ios,
            push,
            allow: vec![allow],
            removed: Vec::new(),
            left: false,
        };
        let client = client.clone();
        async move { client.register_device(&request).await }
    };
    register(&a, b.device_id(), None).await.unwrap();
    // Registration checks the APNs fields.
    for bad in [
        PushRegistration::apns("not-hex!", "app.ferrybeam", true),
        PushRegistration {
            topic: None,
            ..PushRegistration::apns(TOKEN, "x", true)
        },
    ] {
        assert!(register(&b, a.device_id(), Some(bad)).await.is_err());
    }
    register(
        &b,
        a.device_id(),
        Some(PushRegistration::apns(TOKEN, "app.ferrybeam.dev", true)),
    )
    .await
    .unwrap();

    a.post_envelope(b.device_id(), vec![0xc3u8; 300])
        .await
        .unwrap();
    let calls = mock.wait_for_calls(1).await;
    assert_eq!(calls[0].env, "sandbox");
    assert_eq!(header(&calls[0], "apns-topic"), "app.ferrybeam.dev");
    assert_eq!(calls[0].body["t"], "mail");
    assert!(a.wake(b.device_id()).await.unwrap().queued);
    mock.wait_for_calls(2).await;

    // Apple says the app is gone: the token is cleared.
    mock.script(&[(410, Some("Unregistered"))]);
    a.post_envelope(b.device_id(), vec![1u8; 10]).await.unwrap();
    mock.wait_for_calls(3).await;
    for _ in 0..200 {
        if server
            .state
            .db
            .push_target(b.device_id())
            .await
            .unwrap()
            .is_none()
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(server
        .state
        .db
        .push_target(b.device_id())
        .await
        .unwrap()
        .is_none());
    assert!(!a.wake(b.device_id()).await.unwrap().queued);
    server.shutdown().await;
}
