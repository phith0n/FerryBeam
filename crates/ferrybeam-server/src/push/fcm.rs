//! Firebase Cloud Messaging, HTTP v1.
//!
//! Flow: service account JSON → RS256-signed JWT → OAuth2 access token
//! (cached until shortly before it expires) → `POST
//! {api_base}/v1/projects/{project_id}/messages:send` with a high priority
//! data message.
//!
//! The registration token and the envelope embedded in the payload are never
//! logged.

use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use base64::Engine as _;
use ferrybeam_api::types::PushKind;
use ring::{rand::SystemRandom, signature};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Mutex;
use tracing::{debug, warn};

use super::{PushError, PushFuture, PushMessage, PushSender};
use crate::config::FcmConfig;

const SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";
const JWT_GRANT_TYPE: &str = "urn:ietf:params:oauth:grant-type:jwt-bearer";
const JWT_LIFETIME_SECS: u64 = 3600;
/// Refresh the access token this long before it expires.
const TOKEN_REFRESH_MARGIN: Duration = Duration::from_secs(120);
/// Attempts per message for retryable failures (429 / 5xx / network).
const MAX_ATTEMPTS: u32 = 3;
const B64URL: base64::engine::GeneralPurpose = base64::engine::general_purpose::URL_SAFE_NO_PAD;

/// The fields of a Google service account key file that we need.
#[derive(Clone, Deserialize)]
pub struct ServiceAccount {
    /// Firebase project id.
    pub project_id: String,
    /// Service account e-mail; the JWT issuer.
    pub client_email: String,
    /// RSA private key, PEM (`-----BEGIN PRIVATE KEY-----`).
    pub private_key: String,
    /// Key id, put into the JWT header when present.
    #[serde(default)]
    pub private_key_id: Option<String>,
    /// OAuth2 token endpoint; also the JWT audience.
    #[serde(default = "default_token_uri")]
    pub token_uri: String,
}

fn default_token_uri() -> String {
    "https://oauth2.googleapis.com/token".to_string()
}

impl std::fmt::Debug for ServiceAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServiceAccount")
            .field("project_id", &self.project_id)
            .field("client_email", &self.client_email)
            .field("private_key", &"<redacted>")
            .field("token_uri", &self.token_uri)
            .finish()
    }
}

impl ServiceAccount {
    /// Reads a service account JSON file.
    pub fn from_file(path: &Path) -> Result<Self, PushError> {
        let text = std::fs::read_to_string(path)
            .map_err(|e| PushError::Credentials(format!("cannot read {}: {e}", path.display())))?;
        Self::from_json(&text)
    }

    /// Parses service account JSON.
    pub fn from_json(text: &str) -> Result<Self, PushError> {
        let account: ServiceAccount = serde_json::from_str(text)
            .map_err(|e| PushError::Credentials(format!("invalid service account JSON: {e}")))?;
        if account.project_id.is_empty() || account.client_email.is_empty() {
            return Err(PushError::Credentials(
                "service account JSON lacks project_id or client_email".into(),
            ));
        }
        Ok(account)
    }
}

struct CachedToken {
    access_token: String,
    refresh_at: Instant,
}

/// [`PushSender`] for FCM HTTP v1.
pub struct FcmPushSender {
    http: reqwest::Client,
    account: ServiceAccount,
    key: signature::RsaKeyPair,
    send_url: String,
    mail_ttl_secs: u64,
    wake_ttl_secs: u64,
    token: Mutex<Option<CachedToken>>,
    retry_backoff: Duration,
}

impl std::fmt::Debug for FcmPushSender {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FcmPushSender")
            .field("account", &self.account)
            .field("send_url", &self.send_url)
            .finish()
    }
}

impl FcmPushSender {
    /// Builds a sender from configuration; reads the service account file.
    pub fn from_config(config: &FcmConfig) -> Result<Self, PushError> {
        let account = ServiceAccount::from_file(Path::new(&config.service_account_file))?;
        Self::new(account, config)
    }

    /// Builds a sender from an already loaded service account.
    pub fn new(account: ServiceAccount, config: &FcmConfig) -> Result<Self, PushError> {
        let key = parse_rsa_private_key(&account.private_key)?;
        let http = crate::http_client(Duration::from_secs(config.timeout_secs))
            .map_err(|e| PushError::Credentials(format!("cannot build HTTP client: {e}")))?;
        let send_url = format!(
            "{}/v1/projects/{}/messages:send",
            config.api_base.trim_end_matches('/'),
            account.project_id
        );
        Ok(FcmPushSender {
            http,
            account,
            key,
            send_url,
            mail_ttl_secs: config.mail_ttl_secs,
            wake_ttl_secs: config.wake_ttl_secs,
            token: Mutex::new(None),
            retry_backoff: Duration::from_millis(500),
        })
    }

    /// Overrides the pause between retries (tests use a short one).
    pub fn with_retry_backoff(mut self, backoff: Duration) -> Self {
        self.retry_backoff = backoff;
        self
    }

    /// Builds the signed JWT assertion for the token endpoint.
    fn assertion(&self, now_unix_secs: u64) -> Result<String, PushError> {
        let mut header = json!({"alg": "RS256", "typ": "JWT"});
        if let Some(kid) = &self.account.private_key_id {
            header["kid"] = json!(kid);
        }
        let claims = json!({
            "iss": self.account.client_email,
            "scope": SCOPE,
            "aud": self.account.token_uri,
            "iat": now_unix_secs,
            "exp": now_unix_secs + JWT_LIFETIME_SECS,
        });
        let signing_input = format!(
            "{}.{}",
            B64URL.encode(header.to_string()),
            B64URL.encode(claims.to_string())
        );
        let mut sig = vec![0u8; self.key.public().modulus_len()];
        self.key
            .sign(
                &signature::RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signing_input.as_bytes(),
                &mut sig,
            )
            .map_err(|_| PushError::Credentials("RSA signing failed".into()))?;
        Ok(format!("{signing_input}.{}", B64URL.encode(sig)))
    }

    /// Returns a valid access token, fetching a new one when needed.
    async fn access_token(&self) -> Result<String, PushError> {
        // Holding the lock across the fetch makes concurrent senders wait for
        // one refresh instead of each starting their own.
        let mut cached = self.token.lock().await;
        if let Some(token) = cached.as_ref() {
            if Instant::now() < token.refresh_at {
                return Ok(token.access_token.clone());
            }
        }

        #[derive(Deserialize)]
        struct TokenResponse {
            access_token: String,
            #[serde(default)]
            expires_in: Option<u64>,
        }

        let now = ferrybeam_api::auth::unix_time_ms() / 1000;
        let assertion = self.assertion(now)?;
        let body = format!(
            "grant_type={}&assertion={}",
            form_encode(JWT_GRANT_TYPE),
            form_encode(&assertion)
        );
        let response = self
            .http
            .post(&self.account.token_uri)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(body)
            .send()
            .await
            .map_err(|e| PushError::Unavailable(format!("token endpoint: {}", e.without_url())))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|e| PushError::Unavailable(format!("token endpoint: {}", e.without_url())))?;
        if status.is_server_error() || status.as_u16() == 429 {
            return Err(PushError::Unavailable(format!(
                "token endpoint returned {status}"
            )));
        }
        if !status.is_success() {
            return Err(PushError::Credentials(format!(
                "token endpoint returned {status}: {}",
                google_error_summary(&bytes)
            )));
        }
        let parsed: TokenResponse = serde_json::from_slice(&bytes).map_err(|e| {
            PushError::Credentials(format!("token endpoint returned an unreadable body: {e}"))
        })?;
        let lifetime = Duration::from_secs(parsed.expires_in.unwrap_or(JWT_LIFETIME_SECS));
        let refresh_in = lifetime
            .checked_sub(TOKEN_REFRESH_MARGIN)
            .unwrap_or(lifetime / 2);
        debug!(
            expires_in_secs = lifetime.as_secs(),
            "obtained FCM access token"
        );
        *cached = Some(CachedToken {
            access_token: parsed.access_token.clone(),
            refresh_at: Instant::now() + refresh_in,
        });
        Ok(parsed.access_token)
    }

    async fn forget_token(&self, stale: &str) {
        let mut cached = self.token.lock().await;
        if cached.as_ref().is_some_and(|t| t.access_token == stale) {
            *cached = None;
        }
    }

    /// The JSON body of `messages:send` for one push.
    pub fn request_body(&self, message: &PushMessage) -> serde_json::Value {
        let data: serde_json::Map<String, serde_json::Value> = message
            .payload
            .to_data_pairs()
            .into_iter()
            .map(|(k, v)| (k.to_string(), serde_json::Value::String(v)))
            .collect();
        let ttl = match message.payload.t {
            PushKind::Mail => self.mail_ttl_secs,
            PushKind::Wake => self.wake_ttl_secs,
        };
        json!({
            "message": {
                "token": message.token,
                "data": data,
                "android": {
                    "priority": "HIGH",
                    "ttl": format!("{ttl}s"),
                },
            }
        })
    }

    async fn send_once(&self, message: &PushMessage) -> Result<(), Attempt> {
        let access_token = self.access_token().await.map_err(|e| match e {
            PushError::Unavailable(_) => Attempt::Retry(e),
            other => Attempt::Fail(other),
        })?;
        let response = self
            .http
            .post(&self.send_url)
            .bearer_auth(&access_token)
            .header("content-type", "application/json")
            .body(self.request_body(message).to_string())
            .send()
            .await
            .map_err(|e| Attempt::Retry(PushError::Unavailable(e.without_url().to_string())))?;
        let status = response.status();
        if status.is_success() {
            return Ok(());
        }
        let bytes = response.bytes().await.unwrap_or_default();
        let error = parse_google_error(&bytes);
        let summary = format!("{status} {}", google_error_summary(&bytes));

        // https://firebase.google.com/docs/reference/fcm/rest/v1/ErrorCode
        match (status.as_u16(), error.fcm_code.as_deref()) {
            // Only an explicit FCM error code clears a token. A bare 404 can
            // also mean "wrong project id", and wiping every user's token
            // because of our own misconfiguration would be much worse than
            // keeping a dead one.
            (_, Some("UNREGISTERED")) => Err(Attempt::Fail(PushError::InvalidToken(
                "UNREGISTERED".into(),
            ))),
            (_, Some("SENDER_ID_MISMATCH")) => Err(Attempt::Fail(PushError::InvalidToken(
                "SENDER_ID_MISMATCH".into(),
            ))),
            (401, _) => {
                // Access token expired or revoked early: fetch a new one.
                self.forget_token(&access_token).await;
                Err(Attempt::Retry(PushError::Credentials(summary)))
            }
            (429, _) | (500..=599, _) => Err(Attempt::Retry(PushError::Unavailable(summary))),
            (403, _) => Err(Attempt::Fail(PushError::Credentials(summary))),
            _ => Err(Attempt::Fail(PushError::Rejected(summary))),
        }
    }
}

enum Attempt {
    Retry(PushError),
    Fail(PushError),
}

impl PushSender for FcmPushSender {
    fn name(&self) -> &'static str {
        "fcm"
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
                        warn!(attempt, error = %e, "FCM send failed, retrying");
                        tokio::time::sleep(self.retry_backoff * attempt).await;
                    }
                }
            }
        })
    }
}

#[derive(Default)]
struct GoogleError {
    status: Option<String>,
    message: Option<String>,
    fcm_code: Option<String>,
}

/// Parses Google's error envelope:
/// `{"error": {"code": 404, "message": "...", "status": "NOT_FOUND",
///   "details": [{"@type": "...FcmError", "errorCode": "UNREGISTERED"}]}}`.
fn parse_google_error(body: &[u8]) -> GoogleError {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(body) else {
        return GoogleError::default();
    };
    let error = &value["error"];
    let fcm_code = error["details"].as_array().and_then(|details| {
        details
            .iter()
            .find_map(|d| d["errorCode"].as_str().map(str::to_string))
    });
    GoogleError {
        status: error["status"].as_str().map(str::to_string),
        message: error["message"].as_str().map(str::to_string),
        fcm_code,
    }
}

/// A short, log-safe description of a Google error body.
fn google_error_summary(body: &[u8]) -> String {
    let error = parse_google_error(body);
    let mut parts = Vec::new();
    if let Some(code) = error.fcm_code {
        parts.push(code);
    }
    if let Some(status) = error.status {
        parts.push(status);
    }
    if let Some(message) = error.message {
        // Google's messages do not echo the registration token, but cap the
        // length anyway.
        parts.push(message.chars().take(200).collect());
    }
    if parts.is_empty() {
        "(no error details)".to_string()
    } else {
        parts.join(": ")
    }
}

/// Minimal `application/x-www-form-urlencoded` value encoding.
fn form_encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// Parses a PEM RSA private key: PKCS#8 (`BEGIN PRIVATE KEY`, what Google
/// issues) or PKCS#1 (`BEGIN RSA PRIVATE KEY`).
fn parse_rsa_private_key(pem: &str) -> Result<signature::RsaKeyPair, PushError> {
    let bad = |what: &str| PushError::Credentials(format!("service account private_key: {what}"));
    let (label, der) = decode_pem(pem).ok_or_else(|| bad("not a PEM block"))?;
    match label.as_str() {
        "PRIVATE KEY" => signature::RsaKeyPair::from_pkcs8(&der),
        "RSA PRIVATE KEY" => signature::RsaKeyPair::from_der(&der),
        _ => return Err(bad("unsupported PEM label")),
    }
    .map_err(|e| bad(&format!("rejected ({e})")))
}

/// Decodes the first PEM block: returns its label and DER bytes.
fn decode_pem(pem: &str) -> Option<(String, Vec<u8>)> {
    let begin = pem.find("-----BEGIN ")?;
    let rest = &pem[begin + "-----BEGIN ".len()..];
    let label_end = rest.find("-----")?;
    let label = rest[..label_end].to_string();
    let body_start = label_end + "-----".len();
    let end_marker = format!("-----END {label}-----");
    let body_end = rest.find(&end_marker)?;
    let body: String = rest[body_start..body_end]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let der = base64::engine::general_purpose::STANDARD
        .decode(body)
        .ok()?;
    Some((label, der))
}

/// Builds the push sender described by the configuration: FCM when a service
/// account file is configured, otherwise the no-op sender.
pub fn sender_from_config(config: &FcmConfig) -> Result<Arc<dyn PushSender>, PushError> {
    if config.service_account_file.trim().is_empty() {
        Ok(Arc::new(super::NoopPushSender))
    } else {
        Ok(Arc::new(FcmPushSender::from_config(config)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_encoding() {
        assert_eq!(
            form_encode(JWT_GRANT_TYPE),
            "urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer"
        );
        assert_eq!(form_encode("a.b-c_d~e"), "a.b-c_d~e");
        assert_eq!(form_encode("a+b/c="), "a%2Bb%2Fc%3D");
    }

    #[test]
    fn pem_decoding() {
        let pem = "junk\n-----BEGIN PRIVATE KEY-----\nAQID\nBAU=\n-----END PRIVATE KEY-----\n";
        let (label, der) = decode_pem(pem).unwrap();
        assert_eq!(label, "PRIVATE KEY");
        assert_eq!(der, vec![1, 2, 3, 4, 5]);
        assert!(decode_pem("no pem here").is_none());
        assert!(decode_pem("-----BEGIN X-----\nAQID\n").is_none());
        assert!(matches!(
            parse_rsa_private_key(pem),
            Err(PushError::Credentials(_))
        ));
    }

    #[test]
    fn google_error_parsing() {
        let body = br#"{"error":{"code":404,"message":"Requested entity was not found.","status":"NOT_FOUND","details":[{"@type":"type.googleapis.com/google.firebase.fcm.v1.FcmError","errorCode":"UNREGISTERED"}]}}"#;
        let parsed = parse_google_error(body);
        assert_eq!(parsed.fcm_code.as_deref(), Some("UNREGISTERED"));
        assert_eq!(parsed.status.as_deref(), Some("NOT_FOUND"));
        assert_eq!(
            google_error_summary(body),
            "UNREGISTERED: NOT_FOUND: Requested entity was not found."
        );
        assert_eq!(google_error_summary(b"<html>"), "(no error details)");
    }

    #[test]
    fn service_account_debug_hides_the_key() {
        let account = ServiceAccount::from_json(
            r#"{"project_id":"p","client_email":"a@b","private_key":"SECRETKEY"}"#,
        )
        .unwrap();
        assert_eq!(account.token_uri, "https://oauth2.googleapis.com/token");
        assert!(!format!("{account:?}").contains("SECRETKEY"));
        assert!(ServiceAccount::from_json(
            r#"{"project_id":"","client_email":"a","private_key":"k"}"#
        )
        .is_err());
        assert!(ServiceAccount::from_json("not json").is_err());
    }
}
