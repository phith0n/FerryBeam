//! FerryBeam server HTTP API: wire types, error codes, limits, request signing
//! and verification, plus an optional typed async client; and the signed app
//! update manifest ([`update`]).
//!
//! This crate is the contract between `ferrybeam-core` (the caller) and
//! `ferrybeam-server` (the callee). It deliberately does **not** depend on
//! iroh: a device is identified by the raw 32 byte Ed25519 public key, which is
//! the same bytes as an iroh `EndpointId`.
//!
//! # Layout
//!
//! * [`types`] – JSON request / response bodies, [`DeviceId`], the push payload.
//! * [`error`] – machine readable error codes and the error envelope.
//! * [`auth`] – the `FB1` request signature ("Authentication" in
//!   `docs/reference/server-api.md`): building the
//!   signing input, signing, verifying.
//! * [`paths`] – path builders, so that the signed path and the requested path
//!   can never drift apart.
//! * [`limits`] – default quota values (all of them are configurable on the
//!   server, these are the spec defaults).
//! * `client` (feature `client`) – `client::Client`, a typed async client
//!   built on reqwest + rustls (ring).
//! * [`update`] – the signed update manifest of the apps: verification,
//!   release selection, version comparison, and the App Store lookup the
//!   iPhone app uses instead; with feature `client` (not in a browser) also
//!   fetching them and downloading a package.
//!
//! # Signing in one paragraph
//!
//! Every authenticated request carries four headers ([`HEADER_DEVICE`],
//! [`HEADER_TIMESTAMP`], [`HEADER_NONCE`], [`HEADER_SIGNATURE`]). The signature
//! is Ed25519 over the UTF-8 string
//! `FB1\n<METHOD>\n<path with query>\n<timestamp>\n<nonce>\n<sha256(body) hex>`.
//! See [`auth::signing_input`] for the exact rules and
//! `docs/reference/server-api.md` for fixed test vectors.
//!
//! # Quick start (feature `client`)
//!
//! ```no_run
//! # #[cfg(feature = "client")]
//! # async fn demo() -> Result<(), ferrybeam_api::client::ClientError> {
//! use ferrybeam_api::auth::DeviceKey;
//! use ferrybeam_api::client::Client;
//! use ferrybeam_api::types::{Platform, RegisterDeviceRequest};
//!
//! let key = DeviceKey::from_secret_bytes(&[7u8; 32]);
//! let client = Client::new("https://api.example.com", key)?;
//! client
//!     .register_device(&RegisterDeviceRequest {
//!         platform: Platform::Cli,
//!         push: None,
//!         allow: vec![],
//!         removed: vec![],
//!         left: false,
//!     })
//!     .await?;
//! let page = client.fetch_mailbox(None).await?;
//! if let Some(last) = page.messages.last() {
//!     client.ack_mailbox(last.id).await?;
//! }
//! # Ok(())
//! # }
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod auth;
pub mod error;
pub mod types;
pub mod update;

#[cfg(feature = "client")]
pub mod client;

pub use error::{ErrorBody, ErrorCode};
pub use types::DeviceId;

/// Request header carrying the device public key (64 lowercase hex characters).
pub const HEADER_DEVICE: &str = "X-FB-Device";
/// Request header carrying the Unix timestamp in milliseconds (decimal).
pub const HEADER_TIMESTAMP: &str = "X-FB-Timestamp";
/// Request header carrying the 16 byte random nonce (32 lowercase hex characters).
pub const HEADER_NONCE: &str = "X-FB-Nonce";
/// Request header carrying the Ed25519 signature (128 hex characters).
pub const HEADER_SIGNATURE: &str = "X-FB-Signature";
/// Response header carrying the server's Unix time in milliseconds.
///
/// The server adds it to every response so that
/// a client whose clock is off by more than the timestamp window can correct
/// itself (the `client` module does this automatically).
pub const HEADER_SERVER_TIME: &str = "X-FB-Server-Time";

/// Header set by `iroh-relay` on its access-control callback, containing the
/// connecting endpoint's id as 64 lowercase hex characters.
pub const HEADER_RELAY_ENDPOINT_ID: &str = "X-Iroh-Endpoint-Id";
/// Deprecated spelling of [`HEADER_RELAY_ENDPOINT_ID`] that `iroh-relay` 1.x
/// still sends alongside the new one.
pub const HEADER_RELAY_ENDPOINT_ID_DEPRECATED: &str = "X-Iroh-NodeId";
/// Response header of the relay callback: the rate, in bytes per second, at
/// which the relay reads from this client instead of its configured default.
/// Sent for devices covered by a plan; a relay that does not know it ignores it.
pub const HEADER_RELAY_RX_RATE: &str = "X-FB-Relay-Rx-Rate";
/// Response header of the relay callback: the burst size, in bytes, that
/// goes with [`HEADER_RELAY_RX_RATE`].
pub const HEADER_RELAY_RX_BURST: &str = "X-FB-Relay-Rx-Burst";

/// Default quota values ("Quotas and rate limits" in
/// `docs/reference/server-api.md`).
///
/// The server can be configured with different values; a client learns the
/// effective ones from [`types::RegisterDeviceResponse::limits`].
pub mod limits {
    /// Maximum size of one mailbox envelope in bytes (16 KB).
    pub const DEFAULT_MAX_ENVELOPE_BYTES: u64 = 16 * 1024;
    /// Maximum total size of one device's mailbox in bytes (1 MB).
    pub const DEFAULT_MAX_MAILBOX_BYTES: u64 = 1024 * 1024;
    /// Envelope time-to-live in seconds (7 days).
    pub const DEFAULT_MAILBOX_TTL_SECS: u64 = 7 * 24 * 60 * 60;
    /// Maximum number of entries in a device's `allow` list.
    pub const DEFAULT_MAX_ALLOW_ENTRIES: u64 = 64;
    /// Number of messages returned by `GET /v1/mailbox` when `limit` is absent.
    pub const DEFAULT_MAILBOX_PAGE: u32 = 100;
    /// Largest accepted `limit` for `GET /v1/mailbox`; larger values are clamped.
    pub const MAX_MAILBOX_PAGE: u32 = 500;
    /// An envelope is embedded in the push payload (`p`) only when its base64
    /// text is at most this many characters.
    pub const PUSH_INLINE_MAX_B64_CHARS: usize = 3000;
    /// Maximum length of a push token in bytes.
    pub const MAX_PUSH_TOKEN_BYTES: usize = 4096;
    /// Maximum size of a JSON request body in bytes.
    pub const MAX_JSON_BODY_BYTES: usize = 64 * 1024;
}

/// Path builders for every endpoint.
///
/// The returned strings are exactly what must be put on the request line *and*
/// into the signing input.
pub mod paths {
    use crate::types::DeviceId;

    /// `GET /healthz`
    pub const HEALTHZ: &str = "/healthz";
    /// `PUT /v1/device`, `DELETE /v1/device`
    pub const DEVICE: &str = "/v1/device";
    /// `GET /v1/mailbox`
    pub const MAILBOX: &str = "/v1/mailbox";
    /// `POST /v1/mailbox/ack`
    pub const MAILBOX_ACK: &str = "/v1/mailbox/ack";
    /// `POST /v1/plan/redeem`
    pub const PLAN_REDEEM: &str = "/v1/plan/redeem";
    /// `POST /internal/relay-auth`
    pub const RELAY_AUTH: &str = "/internal/relay-auth";

    /// `POST /v1/mailbox/{recipient}`
    pub fn mailbox_post(recipient: &DeviceId) -> String {
        format!("/v1/mailbox/{recipient}")
    }

    /// `GET /v1/mailbox` with an optional `limit` query parameter.
    pub fn mailbox_get(limit: Option<u32>) -> String {
        match limit {
            Some(n) => format!("/v1/mailbox?limit={n}"),
            None => MAILBOX.to_string(),
        }
    }

    /// `POST /v1/wake/{recipient}`
    pub fn wake(recipient: &DeviceId) -> String {
        format!("/v1/wake/{recipient}")
    }
}
