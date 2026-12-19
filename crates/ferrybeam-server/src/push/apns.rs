//! Apple Push Notification service, HTTP/2 provider API with token-based
//! authentication.
//!
//! Flow: the `.p8` key (PKCS#8, P-256) signs an ES256 JWT
//! (`{"alg":"ES256","kid":<key id>}` / `{"iss":<team id>,"iat":<now>}`),
//! reused for 50 minutes (Apple accepts one for up to an hour and refuses
//! new ones more often than every 20 minutes) → `POST
//! {base}/3/device/<token>` over HTTP/2 with `authorization: bearer <jwt>`,
//! `apns-topic: <bundle id>`, `apns-push-type`, `apns-priority`,
//! `apns-expiration`. `base` is the production or the development host,
//! chosen per device by the provider it registered (`apns` /
//! `apns-sandbox`).
//!
//! Messages:
//!
//! * `mail`: an alert with `mutable-content`, so the app's notification
//!   service extension can open the embedded envelope and show who sent what.
//!   The alert itself only names a string of the app (`loc-key`
//!   `notify.hidden`: "New item" in English), shown when the extension
//!   cannot do better. `t`, `from` and `p` sit next to `aps`, as in the FCM
//!   data map.
//! * `wake`: a background push (`content-available`), priority 5.
//!
//! Only `410 Unregistered` and `400 BadDeviceToken` clear the stored token.
//! The device token and the envelope are never logged.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use base64::Engine as _;
use ferrybeam_api::types::{PushKind, PushProvider};
use ring::{
    rand::SystemRandom,
    signature::{self, EcdsaKeyPair},
};
use serde_json::json;
use tokio::sync::Mutex;
use tracing::{debug, warn};

use super::{PushError, PushFuture, PushMessage, PushSender};
use crate::config::ApnsConfig;

/// A provider token is reused this long.
const JWT_REUSE: Duration = Duration::from_secs(50 * 60);
/// Attempts per message for retryable failures (429 / 5xx / network).
const MAX_ATTEMPTS: u32 = 3;
/// Largest payload APNs accepts for a regular push.
pub const MAX_PAYLOAD_BYTES: usize = 4096;
/// The notification category of the app (`PhoneIntegration.swift`).
const CATEGORY: &str = "app.ferrybeam.item";
/// Key of the app's localized "new item" text (`Localizable.strings`).
const ALERT_LOC_KEY: &str = "notify.hidden";
const B64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

struct CachedJwt {
    jwt: String,
    made_at: Instant,
}

/// [`PushSender`] for APNs.
pub struct ApnsPushSender {
    http: reqwest::Client,
    key: EcdsaKeyPair,
    key_id: String,
    team_id: String,
    bundle_ids: Vec<String>,
    production_base: String,
    sandbox_base: String,
    mail_ttl_secs: u64,
    wake_ttl_secs: u64,
    jwt: Mutex<Option<CachedJwt>>,
    retry_backoff: Duration,
}

impl std::fmt::Debug for ApnsPushSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApnsPushSender")
            .field("key_id", &self.key_id)
            .field("team_id", &self.team_id)
            .field("bundle_ids", &self.bundle_ids)
            .finish()
    }
}

impl ApnsPushSender {
    /// Builds a sender from configuration; reads the key file.
    pub fn from_config(config: &ApnsConfig) -> Result<Self, PushError> {
        let path = Path::new(&config.key_file);
        let pem = std::fs::read_to_string(path)
            .map_err(|e| PushError::Credentials(format!("cannot read {}: {e}", path.display())))?;
        Self::new(&pem, config)
    }

    /// Builds a sender from the PEM text of a `.p8` key.
    pub fn new(key_pem: &str, config: &ApnsConfig) -> Result<Self, PushError> {
        let bad = |what: &str| PushError::Credentials(format!("APNs key: {what}"));
        let (label, der) = super::fcm::decode_pem(key_pem).ok_or_else(|| bad("not a PEM block"))?;
        if label != "PRIVATE KEY" {
            return Err(bad("expected a PKCS#8 \"PRIVATE KEY\" (.p8 file)"));
        }
        let key = EcdsaKeyPair::from_pkcs8(
            &signature::ECDSA_P256_SHA256_FIXED_SIGNING,
            &der,
            &SystemRandom::new(),
        )
        .map_err(|e| bad(&format!("not a P-256 key ({e})")))?;
        let http = crate::http2_client(Duration::from_secs(config.timeout_secs))
            .map_err(|e| PushError::Credentials(format!("cannot build HTTP client: {e}")))?;
        Ok(ApnsPushSender {
            http,
            key,
            key_id: config.key_id.clone(),
            team_id: config.team_id.clone(),
            bundle_ids: config.bundle_ids.clone(),
            production_base: config.production_base.trim_end_matches('/').to_string(),
            sandbox_base: config.sandbox_base.trim_end_matches('/').to_string(),
            mail_ttl_secs: config.mail_ttl_secs,
            wake_ttl_secs: config.wake_ttl_secs,
            jwt: Mutex::new(None),
            retry_backoff: Duration::from_millis(500),
        })
    }

    /// Overrides the pause between retries (tests use a short one).
    pub fn with_retry_backoff(mut self, backoff: Duration) -> Self {
        self.retry_backoff = backoff;
        self
    }

    /// Signs a provider token for `now_unix_secs`.
    fn make_jwt(&self, now_unix_secs: u64) -> Result<String, PushError> {
        let header = json!({"alg": "ES256", "kid": self.key_id});
        let claims = json!({"iss": self.team_id, "iat": now_unix_secs});
        let signing_input = format!(
            "{}.{}",
            B64URL.encode(header.to_string()),
            B64URL.encode(claims.to_string())
        );
        let sig = self
            .key
            .sign(&SystemRandom::new(), signing_input.as_bytes())
            .map_err(|_| PushError::Credentials("ES256 signing failed".into()))?;
        Ok(format!("{signing_input}.{}", B64URL.encode(sig.as_ref())))
    }

    async fn provider_token(&self) -> Result<String, PushError> {
        let mut cached = self.jwt.lock().await;
        if let Some(c) = cached.as_ref() {
            if c.made_at.elapsed() < JWT_REUSE {
                return Ok(c.jwt.clone());
            }
        }
        let jwt = self.make_jwt(ferrybeam_api::auth::unix_time_ms() / 1000)?;
        debug!("made a new APNs provider token");
        *cached = Some(CachedJwt {
            jwt: jwt.clone(),
            made_at: Instant::now(),
        });
        Ok(jwt)
    }

    async fn forget_token(&self, stale: &str) {
        let mut cached = self.jwt.lock().await;
        if cached.as_ref().is_some_and(|c| c.jwt == stale) {
            *cached = None;
        }
    }

    /// The JSON body for one push. Drops the embedded envelope when the
    /// payload would exceed [`MAX_PAYLOAD_BYTES`].
    pub fn request_body(message: &PushMessage) -> serde_json::Value {
        let mut body = match message.payload.t {
            PushKind::Mail => json!({
                "aps": {
                    "alert": {"loc-key": ALERT_LOC_KEY},
                    "mutable-content": 1,
                    "category": CATEGORY,
                },
            }),
            PushKind::Wake => json!({"aps": {"content-available": 1}}),
        };
        for (key, value) in message.payload.to_data_pairs() {
            body[key] = json!(value);
        }
        if body.to_string().len() > MAX_PAYLOAD_BYTES {
            if let Some(map) = body.as_object_mut() {
                map.remove("p");
            }
        }
        body
    }

    async fn send_once(&self, message: &PushMessage) -> Result<(), Attempt> {
        let base = match message.provider {
            PushProvider::Apns => &self.production_base,
            PushProvider::ApnsSandbox => &self.sandbox_base,
            PushProvider::Fcm => {
                return Err(Attempt::Fail(PushError::Rejected(
                    "not an APNs registration".into(),
                )))
            }
        };
        let topic = message.topic.as_deref().unwrap_or_default();
        if !self.bundle_ids.iter().any(|b| b == topic) {
            return Err(Attempt::Fail(PushError::Rejected(format!(
                "topic {topic:?} is not in push.apns.bundle_ids"
            ))));
        }
        if message.token.is_empty() || !message.token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Attempt::Fail(PushError::InvalidToken(
                "not a hex device token".into(),
            )));
        }
        let (push_type, priority, ttl) = match message.payload.t {
            PushKind::Mail => ("alert", "10", self.mail_ttl_secs),
            PushKind::Wake => ("background", "5", self.wake_ttl_secs),
        };
        let expiration = ferrybeam_api::auth::unix_time_ms() / 1000 + ttl;
        let jwt = self.provider_token().await.map_err(Attempt::Fail)?;
        let response = self
            .http
            .post(format!("{base}/3/device/{}", message.token))
            .header("authorization", format!("bearer {jwt}"))
            .header("apns-topic", topic)
            .header("apns-push-type", push_type)
            .header("apns-priority", priority)
            .header("apns-expiration", expiration.to_string())
            .header("content-type", "application/json")
            .body(Self::request_body(message).to_string())
            .send()
            .await
            .map_err(|e| Attempt::Retry(PushError::Unavailable(e.without_url().to_string())))?;
        let status = response.status().as_u16();
        if status == 200 {
            return Ok(());
        }
        let bytes = response.bytes().await.unwrap_or_default();
        let reason = serde_json::from_slice::<serde_json::Value>(&bytes)
            .ok()
            .and_then(|v| v["reason"].as_str().map(|r| r.chars().take(64).collect()))
            .unwrap_or_else(|| "(no reason)".to_string());
        let summary = format!("{status} {reason}");

        // https://developer.apple.com/documentation/usernotifications/handling-notification-responses-from-apns
        match (status, reason.as_str()) {
            (410, _) | (400, "BadDeviceToken") => {
                Err(Attempt::Fail(PushError::InvalidToken(reason)))
            }
            (403, "ExpiredProviderToken") => {
                self.forget_token(&jwt).await;
                Err(Attempt::Retry(PushError::Credentials(summary)))
            }
            (403, _) => Err(Attempt::Fail(PushError::Credentials(summary))),
            (429, _) | (500..=599, _) => Err(Attempt::Retry(PushError::Unavailable(summary))),
            _ => Err(Attempt::Fail(PushError::Rejected(summary))),
        }
    }
}

enum Attempt {
    Retry(PushError),
    Fail(PushError),
}

impl PushSender for ApnsPushSender {
    fn name(&self) -> &'static str {
        "apns"
    }

    fn delivers(&self, provider: PushProvider) -> bool {
        provider.is_apns()
    }

    fn send<'a>(&'a self, message: &'a PushMessage) -> PushFuture<'a> {
        Box::pin(async move {
            let mut attempt = 0;
            loop {
                attempt += 1;
                match self.send_once(message).await {
                    Ok(()) => return Ok(()),
                    Err(Attempt::Fail(e)) => return Err(e),
                    Err(Attempt::Retry(e)) if attempt >= MAX_ATTEMPTS => return Err(e),
                    Err(Attempt::Retry(e)) => {
                        warn!(attempt, error = %e, "APNs send failed, retrying");
                        tokio::time::sleep(self.retry_backoff * attempt).await;
                    }
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferrybeam_api::types::{DeviceId, PushPayload};

    fn message(payload: PushPayload) -> PushMessage {
        PushMessage {
            recipient: DeviceId::from_bytes([9; 32]),
            provider: PushProvider::Apns,
            token: "ab".into(),
            topic: Some("app.ferrybeam".into()),
            payload,
        }
    }

    #[test]
    fn payload_shapes() {
        let from = DeviceId::from_bytes([3; 32]);
        let mail = ApnsPushSender::request_body(&message(PushPayload::mail(from, b"env")));
        assert_eq!(mail["aps"]["mutable-content"], 1);
        assert_eq!(mail["aps"]["alert"]["loc-key"], ALERT_LOC_KEY);
        assert_eq!(mail["t"], "mail");
        assert_eq!(mail["from"], from.to_hex());
        assert_eq!(mail["p"], "ZW52");

        let wake = ApnsPushSender::request_body(&message(PushPayload::wake(from)));
        assert_eq!(
            wake,
            json!({"aps": {"content-available": 1}, "t": "wake", "from": from.to_hex()})
        );

        // The largest envelope that is embedded still fits APNs' limit.
        let big = vec![7u8; 2250];
        let body = ApnsPushSender::request_body(&message(PushPayload::mail(from, &big)));
        assert!(body["p"].is_string());
        assert!(body.to_string().len() <= MAX_PAYLOAD_BYTES);
    }
}
