//! Typed async client for `ferrybeam-server` (feature `client`).
//!
//! [`Client`] signs every request with the device key, maps error responses to
//! [`ClientError::Api`] with a parsed [`ErrorCode`], and corrects for a wrong
//! local clock using the server's `X-FB-Server-Time` header.
//!
//! * Cheap to clone; share one instance per device.
//! * Every call is a single HTTP request with a timeout (default 15 s). There
//!   are no hidden retries apart from one re-send after a clock correction, so
//!   callers decide their own retry policy with [`ClientError::is_retryable`].
//! * TLS is rustls with the *ring* provider and the bundled Mozilla root
//!   store (`webpki-roots`); it needs no global rustls provider and no
//!   platform integration, so it works unchanged on Android. To trust a
//!   private CA, build your own `reqwest::Client` and pass it to
//!   [`ClientBuilder::http_client`].
//! * In a browser (`wasm32-unknown-unknown`) requests are sent with `fetch`:
//!   TLS, certificates and proxies are the browser's, the connect timeout
//!   does not apply, and the server must allow the page's origin (CORS).
//!
//! # Example
//!
//! ```no_run
//! # async fn demo() -> Result<(), ferrybeam_api::client::ClientError> {
//! use ferrybeam_api::auth::DeviceKey;
//! use ferrybeam_api::client::Client;
//! use ferrybeam_api::types::{Platform, PushRegistration, RegisterDeviceRequest};
//! use ferrybeam_api::ErrorCode;
//!
//! let me = DeviceKey::generate();
//! let peer = DeviceKey::generate().device_id();
//! let client = Client::new("https://api.example.com", me)?;
//!
//! // Register (always send the complete state, it replaces the old one).
//! client
//!     .register_device(&RegisterDeviceRequest {
//!         platform: Platform::Android,
//!         push: Some(PushRegistration::fcm("fcm-registration-token")),
//!         allow: vec![peer],
//!         removed: vec![],
//!         left: false,
//!     })
//!     .await?;
//!
//! // Deliver an (already encrypted) envelope to a peer.
//! match client.post_envelope(peer, b"opaque bytes".to_vec()).await {
//!     Ok(id) => println!("stored as {id}"),
//!     Err(e) if e.code() == Some(ErrorCode::NotFound) => println!("peer not registered"),
//!     Err(e) if e.code() == Some(ErrorCode::Forbidden) => println!("peer does not allow us"),
//!     Err(e) => return Err(e),
//! }
//!
//! // Drain the mailbox.
//! loop {
//!     let page = client.fetch_mailbox(None).await?;
//!     let Some(last) = page.messages.last().map(|m| m.id) else { break };
//!     for message in &page.messages {
//!         let _envelope = message.payload().expect("server sends valid base64");
//!     }
//!     client.ack_mailbox(last).await?;
//!     if !page.more {
//!         break;
//!     }
//! }
//! # Ok(())
//! # }
//! ```

use std::{
    fmt,
    sync::{
        atomic::{AtomicI64, Ordering},
        Arc,
    },
    time::Duration,
};

use bytes::Bytes;
use reqwest::{header, Method, StatusCode};
use serde::de::DeserializeOwned;

use crate::{
    auth::{self, RequestSigner},
    error::{ErrorBody, ErrorCode},
    paths,
    types::{
        AckRequest, AckResponse, DeviceId, MailboxPage, PostEnvelopeResponse, RedeemRequest,
        RedeemResponse, RegisterDeviceRequest, RegisterDeviceResponse, WakeResponse,
    },
    HEADER_SERVER_TIME,
};

/// Default per-request timeout.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
/// Default connect timeout.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

/// A local clock that differs from the server's by less than this is left alone.
const CLOCK_SKEW_TOLERANCE_MS: i64 = 30_000;
/// Error bodies larger than this are not parsed.
const MAX_ERROR_BODY_BYTES: usize = 16 * 1024;

/// Errors returned by [`Client`].
#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    /// The base URL is not usable.
    #[error("invalid server base url: {0}")]
    InvalidBaseUrl(String),
    /// The request did not produce an HTTP response (DNS, connect, TLS,
    /// timeout, …).
    #[error("transport error: {0}")]
    Transport(#[from] reqwest::Error),
    /// The server answered with an error status.
    #[error("server returned {status} {code}: {message}")]
    Api {
        /// HTTP status code.
        status: u16,
        /// Machine readable code; [`ErrorCode::Unknown`] when the body was not
        /// a FerryBeam error envelope (for example an error page produced by a
        /// reverse proxy).
        code: ErrorCode,
        /// Human readable message from the server.
        message: String,
        /// Value of the `Retry-After` header, sent with `rate_limited`.
        retry_after: Option<Duration>,
    },
    /// The server answered with a success status but an unusable body.
    #[error("unexpected response from server: {0}")]
    UnexpectedResponse(String),
}

impl ClientError {
    /// The API error code, if the server produced one.
    pub fn code(&self) -> Option<ErrorCode> {
        match self {
            ClientError::Api { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// The HTTP status, if there was a response.
    pub fn status(&self) -> Option<u16> {
        match self {
            ClientError::Api { status, .. } => Some(*status),
            _ => None,
        }
    }

    /// How long the server asked us to wait (only with `rate_limited`).
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            ClientError::Api { retry_after, .. } => *retry_after,
            _ => None,
        }
    }

    /// Whether trying the same call again later can succeed without changing
    /// anything: transport failures, `rate_limited`, and 5xx responses.
    ///
    /// `mailbox_full`, `forbidden`, `not_found`, `too_large`, `bad_request`
    /// and `unauthorized` are not retryable as-is.
    pub fn is_retryable(&self) -> bool {
        match self {
            ClientError::Transport(_) => true,
            ClientError::Api { status, code, .. } => {
                *code == ErrorCode::RateLimited || *status >= 500
            }
            ClientError::InvalidBaseUrl(_) | ClientError::UnexpectedResponse(_) => false,
        }
    }
}

/// Builds the default HTTP client: rustls (ring) with the bundled Mozilla
/// roots, no proxy auto-detection surprises, no redirects.
///
/// Redirects are disabled because a redirected request would carry a
/// signature for a different path.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub fn default_http_client(
    timeout: Duration,
    connect_timeout: Duration,
) -> Result<reqwest::Client, reqwest::Error> {
    base_http_builder()
        .timeout(timeout)
        .connect_timeout(connect_timeout)
        .build()
}

/// The part every native HTTP client of this crate shares: rustls (ring)
/// with the bundled Mozilla roots, no redirects, the crate's user agent.
/// Timeouts are the caller's.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub(crate) fn base_http_builder() -> reqwest::ClientBuilder {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("ring supports the default TLS protocol versions")
    .with_root_certificates(roots)
    .with_no_client_auth();

    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("ferrybeam-api/", env!("CARGO_PKG_VERSION")))
}

/// Builds the default HTTP client of a browser: `fetch`. The timeouts are
/// not properties of this client there: [`Client`] applies its request
/// timeout to every request itself, and `fetch` has no connect timeout.
///
/// `fetch` follows redirects; a redirected request carries a signature for
/// a different path and is refused by the server.
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub fn default_http_client(
    _timeout: Duration,
    _connect_timeout: Duration,
) -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder().build()
}

/// Lets a future that holds the browser's (not `Send`) request state be
/// awaited from tasks that must be `Send`. A browser runs it on the one
/// thread it was created on; elsewhere nothing is wrapped.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
fn on_thread<F: std::future::Future>(future: F) -> F {
    future
}

#[cfg(all(target_family = "wasm", target_os = "unknown"))]
fn on_thread<F: std::future::Future>(future: F) -> send_wrapper::SendWrapper<F> {
    send_wrapper::SendWrapper::new(future)
}

/// Configures and builds a [`Client`].
pub struct ClientBuilder {
    base_url: String,
    signer: Arc<dyn RequestSigner>,
    http: Option<reqwest::Client>,
    timeout: Duration,
    connect_timeout: Duration,
    auto_clock_sync: bool,
}

impl ClientBuilder {
    /// Per-request timeout (default [`DEFAULT_TIMEOUT`]). Ignored when a
    /// custom [`ClientBuilder::http_client`] is supplied.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Connect timeout (default [`DEFAULT_CONNECT_TIMEOUT`]). Ignored when a
    /// custom [`ClientBuilder::http_client`] is supplied.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Uses a caller supplied `reqwest::Client` (custom roots, proxy, …).
    ///
    /// It should not follow redirects.
    pub fn http_client(mut self, http: reqwest::Client) -> Self {
        self.http = Some(http);
        self
    }

    /// Whether to correct for local clock error using the server's
    /// `X-FB-Server-Time` header and re-send once when a request was rejected
    /// because of it (default `true`).
    pub fn auto_clock_sync(mut self, enabled: bool) -> Self {
        self.auto_clock_sync = enabled;
        self
    }

    /// Builds the client.
    pub fn build(self) -> Result<Client, ClientError> {
        let base = normalize_base_url(&self.base_url)?;
        // Where the HTTP client cannot carry the timeout (a browser), every
        // request gets it.
        let request_timeout = (self.http.is_none()
            && cfg!(all(target_family = "wasm", target_os = "unknown")))
        .then_some(self.timeout);
        let http = match self.http {
            Some(http) => http,
            None => default_http_client(self.timeout, self.connect_timeout)?,
        };
        Ok(Client {
            inner: Arc::new(Inner {
                http,
                request_timeout,
                base,
                device: self.signer.device_id(),
                signer: self.signer,
                clock_offset_ms: AtomicI64::new(0),
                auto_clock_sync: self.auto_clock_sync,
            }),
        })
    }
}

/// The server must be addressed by origin only: the signature covers the path
/// as the server sees it, so a path prefix added by a proxy would break it.
fn normalize_base_url(input: &str) -> Result<String, ClientError> {
    let url = reqwest::Url::parse(input.trim())
        .map_err(|e| ClientError::InvalidBaseUrl(format!("{input}: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ClientError::InvalidBaseUrl(format!(
            "{input}: scheme must be http or https"
        )));
    }
    if url.host_str().is_none() {
        return Err(ClientError::InvalidBaseUrl(format!(
            "{input}: missing host"
        )));
    }
    if !matches!(url.path(), "" | "/") || url.query().is_some() || url.fragment().is_some() {
        return Err(ClientError::InvalidBaseUrl(format!(
            "{input}: must be scheme://host[:port] without path, query or fragment"
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ClientError::InvalidBaseUrl(format!(
            "{input}: must not contain credentials"
        )));
    }
    let mut origin = url.as_str().to_string();
    while origin.ends_with('/') {
        origin.pop();
    }
    Ok(origin)
}

struct Inner {
    http: reqwest::Client,
    /// Set when `http` has no timeout of its own.
    request_timeout: Option<Duration>,
    base: String,
    device: DeviceId,
    signer: Arc<dyn RequestSigner>,
    /// `server_time - local_time`, learned from responses.
    clock_offset_ms: AtomicI64,
    auto_clock_sync: bool,
}

/// Typed client for one device talking to one `ferrybeam-server`.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("base", &self.inner.base)
            .field("device", &self.inner.device)
            .finish()
    }
}

impl Client {
    /// Creates a client with default settings.
    ///
    /// `base_url` is the server origin, for example `https://api.example.com`
    /// or `http://127.0.0.1:8080`; it must not contain a path.
    pub fn new(
        base_url: impl Into<String>,
        signer: impl RequestSigner + 'static,
    ) -> Result<Self, ClientError> {
        Self::builder(base_url, signer).build()
    }

    /// Starts building a client with non-default settings.
    pub fn builder(
        base_url: impl Into<String>,
        signer: impl RequestSigner + 'static,
    ) -> ClientBuilder {
        ClientBuilder {
            base_url: base_url.into(),
            signer: Arc::new(signer),
            http: None,
            timeout: DEFAULT_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            auto_clock_sync: true,
        }
    }

    /// The device this client signs as.
    pub fn device_id(&self) -> DeviceId {
        self.inner.device
    }

    /// The server origin this client talks to (no trailing slash).
    pub fn base_url(&self) -> &str {
        &self.inner.base
    }

    /// The currently applied clock correction (`server - local`) in milliseconds.
    pub fn clock_offset_ms(&self) -> i64 {
        self.inner.clock_offset_ms.load(Ordering::Relaxed)
    }

    /// `GET /healthz` – unauthenticated liveness check.
    pub async fn health(&self) -> Result<(), ClientError> {
        on_thread(async {
            let url = format!("{}{}", self.inner.base, paths::HEALTHZ);
            let mut request = self.inner.http.get(url);
            if let Some(timeout) = self.inner.request_timeout {
                request = request.timeout(timeout);
            }
            let response = request.send().await?;
            self.learn_server_time(&response);
            if response.status().is_success() {
                Ok(())
            } else {
                Err(api_error(response).await)
            }
        })
        .await
    }

    /// `PUT /v1/device` – registers this device or replaces its registration.
    ///
    /// Call it at start-up, whenever the push token changes and whenever circle
    /// membership changes. The request replaces the stored state as a whole.
    /// A device must be registered before the relay will accept it and before
    /// anybody can deliver to it.
    ///
    /// Errors: `bad_request` (invalid platform, token or too many `allow`
    /// entries), `rate_limited`.
    pub async fn register_device(
        &self,
        request: &RegisterDeviceRequest,
    ) -> Result<RegisterDeviceResponse, ClientError> {
        let body = serde_json::to_vec(request).expect("request serialises");
        let response = self
            .send(Method::PUT, paths::DEVICE, body.into(), Some(JSON))
            .await?;
        read_json(response)
    }

    /// `DELETE /v1/device` – removes this device's registration and empties
    /// its mailbox. Succeeds even when the device was not registered.
    pub async fn delete_device(&self) -> Result<(), ClientError> {
        self.send(Method::DELETE, paths::DEVICE, Bytes::new(), None)
            .await?;
        Ok(())
    }

    /// `POST /v1/mailbox/{recipient}` – delivers one opaque envelope and
    /// returns its id. If the recipient has a push token it is notified.
    ///
    /// Errors: `not_found` (recipient not registered), `forbidden` (we are not
    /// in the recipient's `allow` list), `too_large` (envelope over the
    /// limit, 16 KB by default), `mailbox_full` (recipient's mailbox would
    /// exceed its limit, 1 MB by default), `bad_request` (empty envelope),
    /// `rate_limited`.
    pub async fn post_envelope(
        &self,
        recipient: DeviceId,
        envelope: impl Into<Bytes>,
    ) -> Result<u64, ClientError> {
        let response = self
            .send(
                Method::POST,
                &paths::mailbox_post(&recipient),
                envelope.into(),
                Some(OCTET_STREAM),
            )
            .await?;
        let parsed: PostEnvelopeResponse = read_json(response)?;
        Ok(parsed.id)
    }

    /// `GET /v1/mailbox?limit=N` – reads this device's mailbox in ascending
    /// id order. `None` uses the server default (100); values above the
    /// server maximum (500) are clamped.
    ///
    /// Reading does not delete anything; call [`Client::ack_mailbox`] with the
    /// largest id you have durably processed.
    ///
    /// Errors: `not_found` (this device is not registered – register again),
    /// `rate_limited`.
    pub async fn fetch_mailbox(&self, limit: Option<u32>) -> Result<MailboxPage, ClientError> {
        let response = self
            .send(Method::GET, &paths::mailbox_get(limit), Bytes::new(), None)
            .await?;
        read_json(response)
    }

    /// `POST /v1/mailbox/ack` – deletes every envelope in this device's
    /// mailbox with `id <= up_to_id`. Idempotent.
    ///
    /// Errors: `not_found` (this device is not registered), `rate_limited`.
    pub async fn ack_mailbox(&self, up_to_id: u64) -> Result<AckResponse, ClientError> {
        let body = serde_json::to_vec(&AckRequest { up_to_id }).expect("request serialises");
        let response = self
            .send(Method::POST, paths::MAILBOX_ACK, body.into(), Some(JSON))
            .await?;
        read_json(response)
    }

    /// `POST /v1/wake/{recipient}` – asks the server to send a wake push to
    /// the recipient. Nothing is stored.
    ///
    /// Returns [`WakeResponse::queued`]` == false` when the recipient has no
    /// push token (the call still succeeds with 202).
    ///
    /// Errors: `not_found`, `forbidden`, `rate_limited` (wake has its own,
    /// stricter limit).
    pub async fn wake(&self, recipient: DeviceId) -> Result<WakeResponse, ClientError> {
        let response = self
            .send(Method::POST, &paths::wake(&recipient), Bytes::new(), None)
            .await?;
        read_json(response)
    }

    /// `POST /v1/plan/redeem` – applies an activation code to this device's
    /// group and returns the resulting plan. The device must be registered.
    ///
    /// Errors: `invalid_code` (unknown, expired or used up), `not_found`
    /// (this device is not registered), `rate_limited`.
    pub async fn redeem_code(&self, code: &str) -> Result<RedeemResponse, ClientError> {
        let request = RedeemRequest {
            code: code.to_string(),
        };
        let body = serde_json::to_vec(&request).expect("request serialises");
        let response = self
            .send(Method::POST, paths::PLAN_REDEEM, body.into(), Some(JSON))
            .await?;
        read_json(response)
    }

    fn now_ms(&self) -> u64 {
        let local = auth::unix_time_ms() as i64;
        local
            .saturating_add(self.inner.clock_offset_ms.load(Ordering::Relaxed))
            .max(0) as u64
    }

    /// Updates the clock offset from a response. Returns `true` when the
    /// offset changed.
    fn learn_server_time(&self, response: &reqwest::Response) -> bool {
        if !self.inner.auto_clock_sync {
            return false;
        }
        let Some(server_ms) = response
            .headers()
            .get(HEADER_SERVER_TIME)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<i64>().ok())
        else {
            return false;
        };
        let offset = server_ms - auth::unix_time_ms() as i64;
        let current = self.inner.clock_offset_ms.load(Ordering::Relaxed);
        if (offset - current).abs() <= CLOCK_SKEW_TOLERANCE_MS {
            return false;
        }
        let new = if offset.abs() <= CLOCK_SKEW_TOLERANCE_MS {
            0
        } else {
            offset
        };
        self.inner.clock_offset_ms.store(new, Ordering::Relaxed);
        new != current
    }

    /// Signs and sends one request; returns the status and the body when the
    /// status is a success, otherwise the mapped error.
    async fn send(
        &self,
        method: Method,
        path_and_query: &str,
        body: Bytes,
        content_type: Option<&'static str>,
    ) -> Result<(StatusCode, Bytes), ClientError> {
        on_thread(self.exchange(method, path_and_query, body, content_type)).await
    }

    async fn exchange(
        &self,
        method: Method,
        path_and_query: &str,
        body: Bytes,
        content_type: Option<&'static str>,
    ) -> Result<(StatusCode, Bytes), ClientError> {
        let url = format!("{}{}", self.inner.base, path_and_query);
        let mut attempt = 0;
        loop {
            attempt += 1;
            let signed = auth::sign_request(
                &self.inner.signer,
                method.as_str(),
                path_and_query,
                &body,
                self.now_ms(),
                &auth::random_nonce(),
            );
            let mut request = self.inner.http.request(method.clone(), &url);
            for (name, value) in signed.pairs() {
                request = request.header(name, value);
            }
            if let Some(content_type) = content_type {
                request = request.header(header::CONTENT_TYPE, content_type);
            }
            if let Some(timeout) = self.inner.request_timeout {
                request = request.timeout(timeout);
            }
            let response = request.body(body.clone()).send().await?;

            let clock_changed = self.learn_server_time(&response);
            if response.status().is_success() {
                let status = response.status();
                return Ok((status, response.bytes().await?));
            }
            // A request rejected only because our clock is wrong is worth
            // exactly one more try with the corrected clock.
            if response.status() == StatusCode::UNAUTHORIZED && clock_changed && attempt == 1 {
                continue;
            }
            return Err(api_error(response).await);
        }
    }
}

const JSON: &str = "application/json";
const OCTET_STREAM: &str = "application/octet-stream";

fn read_json<T: DeserializeOwned>((status, bytes): (StatusCode, Bytes)) -> Result<T, ClientError> {
    serde_json::from_slice(&bytes).map_err(|e| {
        ClientError::UnexpectedResponse(format!("status {status}, undecodable body: {e}"))
    })
}

async fn api_error(response: reqwest::Response) -> ClientError {
    let status = response.status();
    let retry_after = response
        .headers()
        .get(header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let body = response.bytes().await.unwrap_or_default();
    let parsed = (body.len() <= MAX_ERROR_BODY_BYTES)
        .then(|| serde_json::from_slice::<ErrorBody>(&body).ok())
        .flatten();
    match parsed {
        Some(envelope) => ClientError::Api {
            status: status.as_u16(),
            code: envelope.code(),
            message: envelope.error.message,
            retry_after,
        },
        None => ClientError::Api {
            status: status.as_u16(),
            code: ErrorCode::Unknown,
            message: status
                .canonical_reason()
                .unwrap_or("unrecognised error response")
                .to_string(),
            retry_after,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_url_must_be_an_origin() {
        assert_eq!(
            normalize_base_url("https://api.example.com").unwrap(),
            "https://api.example.com"
        );
        assert_eq!(
            normalize_base_url(" http://127.0.0.1:8080/ ").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            normalize_base_url("http://[::1]:8080").unwrap(),
            "http://[::1]:8080"
        );
        for bad in [
            "api.example.com",
            "ftp://api.example.com",
            "https://api.example.com/prefix",
            "https://api.example.com/?x=1",
            "https://user:pw@api.example.com",
            "",
        ] {
            assert!(
                matches!(normalize_base_url(bad), Err(ClientError::InvalidBaseUrl(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn default_client_builds_without_a_global_rustls_provider() {
        default_http_client(DEFAULT_TIMEOUT, DEFAULT_CONNECT_TIMEOUT).unwrap();
        let client = Client::new(
            "https://api.example.com",
            crate::auth::DeviceKey::generate(),
        )
        .unwrap();
        assert_eq!(client.base_url(), "https://api.example.com");
        assert_eq!(client.clock_offset_ms(), 0);
    }

    #[test]
    fn retryable_classification() {
        let api = |status: u16, code| ClientError::Api {
            status,
            code,
            message: String::new(),
            retry_after: None,
        };
        assert!(api(429, ErrorCode::RateLimited).is_retryable());
        assert!(api(500, ErrorCode::Internal).is_retryable());
        assert!(api(502, ErrorCode::Unknown).is_retryable());
        assert!(!api(409, ErrorCode::MailboxFull).is_retryable());
        assert!(!api(403, ErrorCode::Forbidden).is_retryable());
        assert!(!api(401, ErrorCode::Unauthorized).is_retryable());
    }
}
