//! Shared helpers for the integration tests: an in-process server on a
//! temporary SQLite file, a controllable clock, a recording push sender and a
//! raw HTTP helper for requests the typed client would never produce.

#![allow(dead_code)]

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use ferrybeam_api::{
    auth::{self, DeviceKey},
    client::Client,
    types::{DeviceId, Platform, PushRegistration, RegisterDeviceRequest},
};
use ferrybeam_server::{
    clock::{Clock, ManualClock},
    config::Config,
    push::{PushError, PushFuture, PushMessage, PushSender},
    Deps, RunningServer,
};

pub const RELAY_TOKEN: &str = "relay-callback-secret";

/// A push sender that records what it was asked to send.
#[derive(Default)]
pub struct RecordingPush {
    sent: Mutex<Vec<PushMessage>>,
    fail_with: Mutex<Option<PushError>>,
}

impl RecordingPush {
    pub fn sent(&self) -> Vec<PushMessage> {
        self.sent.lock().unwrap().clone()
    }

    /// Makes every following send fail with `error` (`None` = succeed again).
    pub fn fail_with(&self, error: Option<PushError>) {
        *self.fail_with.lock().unwrap() = error;
    }

    /// Waits until at least `n` pushes were attempted.
    pub async fn wait_for(&self, n: usize) -> Vec<PushMessage> {
        for _ in 0..200 {
            let sent = self.sent();
            if sent.len() >= n {
                return sent;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("expected {n} pushes, got {}", self.sent().len());
    }
}

impl PushSender for RecordingPush {
    fn name(&self) -> &'static str {
        "recording"
    }

    fn send<'a>(&'a self, message: &'a PushMessage) -> PushFuture<'a> {
        Box::pin(async move {
            self.sent.lock().unwrap().push(message.clone());
            match self.fail_with.lock().unwrap().clone() {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
    }
}

pub struct TestServer {
    pub server: RunningServer,
    pub clock: Arc<ManualClock>,
    pub push: Arc<RecordingPush>,
    pub dir: tempfile::TempDir,
}

/// A configuration suitable for tests: random port, rate limits off unless a
/// test turns them on, relay token set.
pub fn test_config(dir: &tempfile::TempDir) -> Config {
    let mut config = Config::default();
    config.server.listen = "127.0.0.1:0".parse().unwrap();
    config.server.database = dir.path().join("ferrybeam.sqlite");
    config.server.shutdown_grace_secs = 2;
    config.rate_limit.ip_per_minute = 0;
    config.rate_limit.device_per_minute = 0;
    config.rate_limit.wake_per_minute = 0;
    config.relay.auth_token = RELAY_TOKEN.to_string();
    // Tests drive cleanup explicitly; keep the background task quiet.
    config.limits.cleanup_interval_secs = 3600;
    config
}

impl TestServer {
    /// Starts a server with the default test configuration.
    pub async fn start() -> TestServer {
        Self::start_with(|_| {}).await
    }

    /// Starts a server after letting the test adjust the configuration.
    pub async fn start_with(adjust: impl FnOnce(&mut Config)) -> TestServer {
        let dir = tempfile::tempdir().unwrap();
        let mut config = test_config(&dir);
        adjust(&mut config);
        Self::start_in(dir, config).await
    }

    /// Starts a server on an existing directory (to test restarts).
    pub async fn start_in(dir: tempfile::TempDir, config: Config) -> TestServer {
        config.validate().expect("test config is valid");
        let clock = Arc::new(ManualClock::at_system_time());
        let push = Arc::new(RecordingPush::default());
        let server = ferrybeam_server::start(
            config,
            Deps {
                clock: clock.clone(),
                push_sender: Some(push.clone()),
            },
        )
        .await
        .expect("server starts");
        TestServer {
            server,
            clock,
            push,
            dir,
        }
    }

    pub fn url(&self) -> String {
        self.server.public_url()
    }

    pub fn now_ms(&self) -> u64 {
        self.clock.now_ms()
    }

    /// A typed client for a fresh random device.
    pub fn new_client(&self) -> Client {
        self.client_for(DeviceKey::generate())
    }

    pub fn client_for(&self, key: DeviceKey) -> Client {
        Client::new(self.url(), key).unwrap()
    }

    pub fn raw(&self) -> Raw {
        Raw::new(self.url())
    }
}

/// Registers `client` with the given allow list and optional FCM token.
pub async fn register(client: &Client, allow: &[DeviceId], token: Option<&str>) {
    client
        .register_device(&RegisterDeviceRequest {
            platform: Platform::Cli,
            push: token.map(PushRegistration::fcm),
            allow: allow.to_vec(),
            removed: Vec::new(),
            left: false,
        })
        .await
        .expect("register");
}

/// Two registered devices that allow each other.
pub async fn pair(server: &TestServer) -> (Client, Client) {
    let a = server.new_client();
    let b = server.new_client();
    register(&a, &[b.device_id()], None).await;
    register(&b, &[a.device_id()], None).await;
    (a, b)
}

/// A raw HTTP response.
#[derive(Debug)]
pub struct RawResponse {
    pub status: u16,
    pub headers: reqwest::header::HeaderMap,
    pub body: Vec<u8>,
}

impl RawResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("not JSON ({e}): {}", self.text()))
    }

    /// The `error.code` of a FerryBeam error envelope.
    pub fn error_code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_else(|| panic!("no error code in {}", self.text()))
            .to_string()
    }

    /// Asserts status and error code, and that the envelope has a message.
    #[track_caller]
    pub fn assert_error(&self, status: u16, code: &str) {
        assert_eq!(self.status, status, "body: {}", self.text());
        assert_eq!(self.error_code(), code);
        assert!(self.json()["error"]["message"].as_str().is_some());
    }
}

/// Sends hand-built requests.
pub struct Raw {
    pub http: reqwest::Client,
    pub base: String,
}

impl Raw {
    pub fn new(base: String) -> Raw {
        Raw {
            http: ferrybeam_server::http_client(Duration::from_secs(10)).unwrap(),
            base,
        }
    }

    /// Sends a request with exactly the given headers.
    pub async fn send(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> RawResponse {
        let method = reqwest::Method::from_bytes(method.as_bytes()).unwrap();
        let mut request = self.http.request(method, format!("{}{}", self.base, path));
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let response = request.body(body).send().await.expect("request sent");
        RawResponse {
            status: response.status().as_u16(),
            headers: response.headers().clone(),
            body: response.bytes().await.unwrap().to_vec(),
        }
    }

    /// Sends a request signed with an explicit timestamp and nonce.
    pub async fn send_signed(
        &self,
        key: &DeviceKey,
        method: &str,
        path: &str,
        body: Vec<u8>,
        timestamp_ms: u64,
        nonce: [u8; 16],
    ) -> RawResponse {
        let signed = auth::sign_request(key, method, path, &body, timestamp_ms, &nonce);
        self.send(method, path, &signed.pairs(), body).await
    }

    /// Sends a correctly signed request with the current time and a fresh nonce.
    pub async fn send_signed_now(
        &self,
        key: &DeviceKey,
        method: &str,
        path: &str,
        body: Vec<u8>,
    ) -> RawResponse {
        self.send_signed(
            key,
            method,
            path,
            body,
            auth::unix_time_ms(),
            auth::random_nonce(),
        )
        .await
    }
}
