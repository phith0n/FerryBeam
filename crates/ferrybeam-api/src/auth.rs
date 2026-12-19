//! The `FB1` request signature ("Authentication" in
//! `docs/reference/server-api.md`).
//!
//! # Signing input
//!
//! ```text
//! FB1\n<METHOD>\n<path with query>\n<Timestamp>\n<Nonce>\n<hex(sha256(body))>
//! ```
//!
//! * UTF-8, fields separated by a single `\n`, no trailing newline.
//! * `METHOD` is the HTTP method in ASCII upper case (`GET`, `PUT`, …).
//! * The path is the request target exactly as sent on the wire, starting with
//!   `/` and including `?query` when there is one (for example
//!   `/v1/mailbox?limit=50`). No normalisation is applied by either side, so a
//!   reverse proxy in front of the server must not rewrite paths.
//! * `Timestamp` is the value of the `X-FB-Timestamp` header verbatim: Unix
//!   time in milliseconds as a decimal number without sign or leading zeros.
//! * `Nonce` is the value of the `X-FB-Nonce` header verbatim: 16 random bytes
//!   as 32 lowercase hex characters.
//! * The last field is the SHA-256 of the raw request body as 64 lowercase hex
//!   characters. An empty body hashes to
//!   `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`.
//!
//! The signature is plain Ed25519 (RFC 8032, no prehash, no context) over those
//! bytes, sent as 128 hex characters in `X-FB-Signature`.
//!
//! # What the verifier checks
//!
//! [`verify_request`] checks header syntax, the timestamp window and the
//! signature. It does **not** track nonces: the server must reject a
//! `(device, nonce)` pair it has already seen inside the window. The
//! [`VerifiedRequest`] it returns carries everything needed for that.

use std::fmt;

use ed25519_dalek::{Signature, Signer as _, SigningKey, VerifyingKey};
use sha2::{Digest as _, Sha256};

use crate::types::{is_lower_hex, DeviceId};
use crate::{HEADER_DEVICE, HEADER_NONCE, HEADER_SIGNATURE, HEADER_TIMESTAMP};

/// The version tag that starts every signing input.
pub const SIGNATURE_VERSION: &str = "FB1";
/// Allowed difference between the request timestamp and server time (5 minutes).
pub const DEFAULT_TIMESTAMP_WINDOW_MS: u64 = 5 * 60 * 1000;
/// Nonce length in bytes.
pub const NONCE_LEN: usize = 16;
/// SHA-256 of the empty string, hex encoded.
pub const EMPTY_BODY_SHA256_HEX: &str =
    "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// Lowercase hex SHA-256 of a request body.
pub fn body_sha256_hex(body: &[u8]) -> String {
    hex::encode(Sha256::digest(body))
}

/// Builds the string that gets signed.
///
/// `method` is upper-cased for you; every other argument is used verbatim, see
/// the [module documentation](self) for what each must contain.
pub fn signing_input(
    method: &str,
    path_and_query: &str,
    timestamp: &str,
    nonce_hex: &str,
    body_sha256_hex: &str,
) -> String {
    let method = method.to_ascii_uppercase();
    format!(
        "{SIGNATURE_VERSION}\n{method}\n{path_and_query}\n{timestamp}\n{nonce_hex}\n{body_sha256_hex}"
    )
}

/// Something that can sign requests as a device.
///
/// Implement this for your own key holder (for example a wrapper around an
/// iroh `SecretKey`) when you do not want to hand the secret bytes to
/// [`DeviceKey`]:
///
/// ```ignore
/// struct IrohSigner(iroh::SecretKey);
/// impl ferrybeam_api::auth::RequestSigner for IrohSigner {
///     fn device_id(&self) -> DeviceId {
///         DeviceId::from_bytes(*self.0.public().as_bytes())
///     }
///     fn sign(&self, message: &[u8]) -> [u8; 64] {
///         self.0.sign(message).to_bytes()
///     }
/// }
/// ```
pub trait RequestSigner: Send + Sync {
    /// The public key the signatures verify against.
    fn device_id(&self) -> DeviceId;
    /// Plain Ed25519 signature over `message`.
    fn sign(&self, message: &[u8]) -> [u8; 64];
}

impl<T: RequestSigner + ?Sized> RequestSigner for &T {
    fn device_id(&self) -> DeviceId {
        (**self).device_id()
    }
    fn sign(&self, message: &[u8]) -> [u8; 64] {
        (**self).sign(message)
    }
}

impl<T: RequestSigner + ?Sized> RequestSigner for std::sync::Arc<T> {
    fn device_id(&self) -> DeviceId {
        (**self).device_id()
    }
    fn sign(&self, message: &[u8]) -> [u8; 64] {
        (**self).sign(message)
    }
}

impl<T: RequestSigner + ?Sized> RequestSigner for Box<T> {
    fn device_id(&self) -> DeviceId {
        (**self).device_id()
    }
    fn sign(&self, message: &[u8]) -> [u8; 64] {
        (**self).sign(message)
    }
}

/// An Ed25519 device key held in memory. The default [`RequestSigner`].
///
/// The 32 secret bytes are the same as `iroh::SecretKey::to_bytes()`.
#[derive(Clone)]
pub struct DeviceKey(SigningKey);

impl DeviceKey {
    /// Creates a key from the 32 byte Ed25519 secret seed.
    pub fn from_secret_bytes(secret: &[u8; 32]) -> Self {
        DeviceKey(SigningKey::from_bytes(secret))
    }

    /// Generates a fresh random key from the operating system's RNG.
    pub fn generate() -> Self {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed).expect("operating system RNG unavailable");
        DeviceKey(SigningKey::from_bytes(&seed))
    }

    /// The 32 byte secret seed.
    pub fn to_secret_bytes(&self) -> [u8; 32] {
        self.0.to_bytes()
    }

    /// The matching public key.
    pub fn device_id(&self) -> DeviceId {
        DeviceId::from_bytes(self.0.verifying_key().to_bytes())
    }
}

impl fmt::Debug for DeviceKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DeviceKey({}, secret: ..)", self.device_id())
    }
}

impl RequestSigner for DeviceKey {
    fn device_id(&self) -> DeviceId {
        DeviceKey::device_id(self)
    }

    fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.0.sign(message).to_bytes()
    }
}

/// The four auth header values of a signed request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedHeaders {
    /// Value for [`HEADER_DEVICE`].
    pub device: String,
    /// Value for [`HEADER_TIMESTAMP`].
    pub timestamp: String,
    /// Value for [`HEADER_NONCE`].
    pub nonce: String,
    /// Value for [`HEADER_SIGNATURE`].
    pub signature: String,
}

impl SignedHeaders {
    /// `(header name, header value)` pairs, ready to be added to a request.
    pub fn pairs(&self) -> [(&'static str, &str); 4] {
        [
            (HEADER_DEVICE, &self.device),
            (HEADER_TIMESTAMP, &self.timestamp),
            (HEADER_NONCE, &self.nonce),
            (HEADER_SIGNATURE, &self.signature),
        ]
    }
}

/// Signs a request with an explicit timestamp and nonce.
///
/// Deterministic: the same inputs always give the same headers. Use
/// [`sign_request_now`] unless you need to control time and nonce.
pub fn sign_request(
    signer: &dyn RequestSigner,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    timestamp_ms: u64,
    nonce: &[u8; NONCE_LEN],
) -> SignedHeaders {
    let timestamp = timestamp_ms.to_string();
    let nonce_hex = hex::encode(nonce);
    let input = signing_input(
        method,
        path_and_query,
        &timestamp,
        &nonce_hex,
        &body_sha256_hex(body),
    );
    let signature = signer.sign(input.as_bytes());
    SignedHeaders {
        device: signer.device_id().to_hex(),
        timestamp,
        nonce: nonce_hex,
        signature: hex::encode(signature),
    }
}

/// Signs a request with the current system time and a fresh random nonce.
pub fn sign_request_now(
    signer: &dyn RequestSigner,
    method: &str,
    path_and_query: &str,
    body: &[u8],
) -> SignedHeaders {
    sign_request(
        signer,
        method,
        path_and_query,
        body,
        unix_time_ms(),
        &random_nonce(),
    )
}

/// 16 random bytes from the operating system's RNG.
pub fn random_nonce() -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).expect("operating system RNG unavailable");
    nonce
}

/// Current system time as Unix milliseconds.
#[cfg(not(all(target_family = "wasm", target_os = "unknown")))]
pub fn unix_time_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Current system time as Unix milliseconds (the browser's `Date.now()`).
#[cfg(all(target_family = "wasm", target_os = "unknown"))]
pub fn unix_time_ms() -> u64 {
    js_sys::Date::now().max(0.0) as u64
}

/// Raw auth header values as received by the server (`None` = header absent).
#[derive(Debug, Clone, Copy, Default)]
pub struct RequestAuth<'a> {
    /// Value of [`HEADER_DEVICE`].
    pub device: Option<&'a str>,
    /// Value of [`HEADER_TIMESTAMP`].
    pub timestamp: Option<&'a str>,
    /// Value of [`HEADER_NONCE`].
    pub nonce: Option<&'a str>,
    /// Value of [`HEADER_SIGNATURE`].
    pub signature: Option<&'a str>,
}

/// Result of a successful [`verify_request`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerifiedRequest {
    /// The device that signed the request.
    pub device: DeviceId,
    /// The request timestamp, Unix milliseconds.
    pub timestamp_ms: u64,
    /// The request nonce. The caller must reject it if `(device, nonce)` was
    /// already seen; remember it until `timestamp_ms + window_ms`.
    pub nonce: [u8; NONCE_LEN],
}

/// Why a request failed verification. Every variant maps to `401 unauthorized`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    /// One of the four headers is absent.
    #[error("missing header {0}")]
    MissingHeader(&'static str),
    /// `X-FB-Device` is not 64 lowercase hex characters.
    #[error("X-FB-Device must be 64 lowercase hex characters")]
    MalformedDevice,
    /// `X-FB-Timestamp` is not a canonical decimal number.
    #[error("X-FB-Timestamp must be a decimal Unix time in milliseconds")]
    MalformedTimestamp,
    /// `X-FB-Nonce` is not 32 lowercase hex characters.
    #[error("X-FB-Nonce must be 32 lowercase hex characters")]
    MalformedNonce,
    /// `X-FB-Signature` is not 128 hex characters.
    #[error("X-FB-Signature must be 128 hex characters")]
    MalformedSignature,
    /// The timestamp differs from server time by more than the window.
    #[error("timestamp is outside the allowed window (request {request_ms}, server {server_ms})")]
    TimestampOutOfWindow {
        /// Timestamp claimed by the request.
        request_ms: u64,
        /// Server time used for the comparison.
        server_ms: u64,
    },
    /// `X-FB-Device` is not a valid Ed25519 public key.
    #[error("X-FB-Device is not a valid Ed25519 public key")]
    InvalidPublicKey,
    /// The signature does not verify.
    #[error("signature verification failed")]
    BadSignature,
}

/// Header syntax check and timestamp window check, without touching the body.
///
/// The server runs this before it reads the request body so that obviously
/// bad requests are rejected cheaply. [`verify_request`] calls it for you.
pub fn precheck_request(
    auth: &RequestAuth<'_>,
    now_ms: u64,
    window_ms: u64,
) -> Result<VerifiedRequest, AuthError> {
    let device = auth.device.ok_or(AuthError::MissingHeader(HEADER_DEVICE))?;
    let timestamp = auth
        .timestamp
        .ok_or(AuthError::MissingHeader(HEADER_TIMESTAMP))?;
    let nonce = auth.nonce.ok_or(AuthError::MissingHeader(HEADER_NONCE))?;
    let signature = auth
        .signature
        .ok_or(AuthError::MissingHeader(HEADER_SIGNATURE))?;

    let device = DeviceId::from_hex(device).map_err(|_| AuthError::MalformedDevice)?;
    let timestamp_ms = parse_timestamp(timestamp)?;
    let nonce = parse_nonce(nonce)?;
    if signature.len() != 128 || !signature.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(AuthError::MalformedSignature);
    }

    if timestamp_ms.abs_diff(now_ms) > window_ms {
        return Err(AuthError::TimestampOutOfWindow {
            request_ms: timestamp_ms,
            server_ms: now_ms,
        });
    }

    Ok(VerifiedRequest {
        device,
        timestamp_ms,
        nonce,
    })
}

/// Verifies a signed request: header syntax, timestamp window, signature.
///
/// * `method`, `path_and_query` – as received on the request line.
/// * `body` – the raw request body.
/// * `now_ms` – the verifier's clock, Unix milliseconds.
/// * `window_ms` – allowed clock difference, normally
///   [`DEFAULT_TIMESTAMP_WINDOW_MS`].
///
/// Nonce replay tracking is the caller's job, see [`VerifiedRequest::nonce`].
pub fn verify_request(
    auth: &RequestAuth<'_>,
    method: &str,
    path_and_query: &str,
    body: &[u8],
    now_ms: u64,
    window_ms: u64,
) -> Result<VerifiedRequest, AuthError> {
    let verified = precheck_request(auth, now_ms, window_ms)?;
    verify_signature(auth, method, path_and_query, &body_sha256_hex(body))?;
    Ok(verified)
}

/// Verifies only the signature, given the already computed body hash.
///
/// Use together with [`precheck_request`] when the two steps are separated.
pub fn verify_signature(
    auth: &RequestAuth<'_>,
    method: &str,
    path_and_query: &str,
    body_sha256_hex: &str,
) -> Result<(), AuthError> {
    let device = auth.device.ok_or(AuthError::MissingHeader(HEADER_DEVICE))?;
    let timestamp = auth
        .timestamp
        .ok_or(AuthError::MissingHeader(HEADER_TIMESTAMP))?;
    let nonce = auth.nonce.ok_or(AuthError::MissingHeader(HEADER_NONCE))?;
    let signature = auth
        .signature
        .ok_or(AuthError::MissingHeader(HEADER_SIGNATURE))?;

    let device = DeviceId::from_hex(device).map_err(|_| AuthError::MalformedDevice)?;
    let mut sig_bytes = [0u8; 64];
    hex::decode_to_slice(signature, &mut sig_bytes).map_err(|_| AuthError::MalformedSignature)?;

    let key =
        VerifyingKey::from_bytes(device.as_bytes()).map_err(|_| AuthError::InvalidPublicKey)?;
    let input = signing_input(method, path_and_query, timestamp, nonce, body_sha256_hex);
    // `verify_strict` additionally rejects small-order keys and non-canonical
    // signatures, so a signature cannot be valid for more than one key.
    key.verify_strict(input.as_bytes(), &Signature::from_bytes(&sig_bytes))
        .map_err(|_| AuthError::BadSignature)
}

fn parse_timestamp(s: &str) -> Result<u64, AuthError> {
    let canonical = !s.is_empty()
        && s.len() <= 20
        && s.bytes().all(|b| b.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'));
    if !canonical {
        return Err(AuthError::MalformedTimestamp);
    }
    s.parse::<u64>().map_err(|_| AuthError::MalformedTimestamp)
}

fn parse_nonce(s: &str) -> Result<[u8; NONCE_LEN], AuthError> {
    if s.len() != NONCE_LEN * 2 || !is_lower_hex(s) {
        return Err(AuthError::MalformedNonce);
    }
    let mut out = [0u8; NONCE_LEN];
    hex::decode_to_slice(s, &mut out).map_err(|_| AuthError::MalformedNonce)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 8032 §7.1 TEST 1 secret key.
    const SECRET_HEX: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
    const PUBLIC_HEX: &str = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
    /// RFC 8032 §7.1 TEST 2 public key, used as "the other device".
    const OTHER_HEX: &str = "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c";
    /// 2026-01-01T00:00:00Z
    const TS: u64 = 1_767_225_600_000;
    const NONCE: [u8; 16] = [
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e,
        0x0f,
    ];

    fn key() -> DeviceKey {
        let mut secret = [0u8; 32];
        hex::decode_to_slice(SECRET_HEX, &mut secret).unwrap();
        DeviceKey::from_secret_bytes(&secret)
    }

    fn auth(h: &SignedHeaders) -> RequestAuth<'_> {
        RequestAuth {
            device: Some(&h.device),
            timestamp: Some(&h.timestamp),
            nonce: Some(&h.nonce),
            signature: Some(&h.signature),
        }
    }

    #[test]
    fn public_key_matches_rfc8032() {
        assert_eq!(key().device_id().to_hex(), PUBLIC_HEX);
    }

    // ---- fixed test vectors (also documented in docs/reference/server-api.md) ----

    #[test]
    fn vector_1_get_with_query_and_empty_body() {
        let path = "/v1/mailbox?limit=50";
        assert_eq!(body_sha256_hex(b""), EMPTY_BODY_SHA256_HEX);
        let input = signing_input(
            "GET",
            path,
            "1767225600000",
            "000102030405060708090a0b0c0d0e0f",
            EMPTY_BODY_SHA256_HEX,
        );
        assert_eq!(
            input,
            "FB1\nGET\n/v1/mailbox?limit=50\n1767225600000\n000102030405060708090a0b0c0d0e0f\n\
             e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );

        let h = sign_request(&key(), "GET", path, b"", TS, &NONCE);
        assert_eq!(h.device, PUBLIC_HEX);
        assert_eq!(h.timestamp, "1767225600000");
        assert_eq!(h.nonce, "000102030405060708090a0b0c0d0e0f");
        assert_eq!(h.signature, VECTOR_1_SIGNATURE);
        verify_request(&auth(&h), "GET", path, b"", TS, DEFAULT_TIMESTAMP_WINDOW_MS).unwrap();
    }

    #[test]
    fn vector_2_post_binary_body() {
        let path = format!("/v1/mailbox/{OTHER_HEX}");
        let body = b"hello ferrybeam";
        let nonce = [0xffu8; 16];
        assert_eq!(body_sha256_hex(body), VECTOR_2_BODY_SHA256);

        let h = sign_request(&key(), "POST", &path, body, TS + 1, &nonce);
        assert_eq!(h.timestamp, "1767225600001");
        assert_eq!(h.nonce, "ffffffffffffffffffffffffffffffff");
        assert_eq!(h.signature, VECTOR_2_SIGNATURE);
        verify_request(
            &auth(&h),
            "POST",
            &path,
            body,
            TS,
            DEFAULT_TIMESTAMP_WINDOW_MS,
        )
        .unwrap();
    }

    #[test]
    fn vector_3_put_json_body() {
        let body = format!(r#"{{"platform":"cli","push":null,"allow":["{OTHER_HEX}"]}}"#);
        let nonce = *b"\xa0\xa1\xa2\xa3\xa4\xa5\xa6\xa7\xa8\xa9\xaa\xab\xac\xad\xae\xaf";
        assert_eq!(body_sha256_hex(body.as_bytes()), VECTOR_3_BODY_SHA256);

        let h = sign_request(&key(), "PUT", "/v1/device", body.as_bytes(), TS + 2, &nonce);
        assert_eq!(h.nonce, "a0a1a2a3a4a5a6a7a8a9aaabacadaeaf");
        assert_eq!(h.signature, VECTOR_3_SIGNATURE);
        verify_request(
            &auth(&h),
            "PUT",
            "/v1/device",
            body.as_bytes(),
            TS,
            DEFAULT_TIMESTAMP_WINDOW_MS,
        )
        .unwrap();
    }

    const VECTOR_1_SIGNATURE: &str = "5185920828832b69f51d74b39dbe2bdf742bb5c66dcf1bcf2b2aefb3f5bf4a254f2a42ef045b9d03829c5722f78e558d9f0c3a349520a624132d2ceb50843703";
    const VECTOR_2_BODY_SHA256: &str =
        "a661de90916e0e6f3ea67bd3a6e5e0aaa1e3f4d00dbb254802216430d75752ba";
    const VECTOR_2_SIGNATURE: &str = "349a08ce637b63ed21256acd6de7e0212c41971db392bf8fa2b0b127b88268c295bde68f785446daed846a4ab11217962f22b4f3c3d075f2310656b9add9bb07";
    const VECTOR_3_BODY_SHA256: &str =
        "bbfc5f2f8421b0a374af11160f6f78f73e013dab7ceb5cb9eb7acb67b9b207a0";
    const VECTOR_3_SIGNATURE: &str = "b189e0f5ea0ae5a2cf2affb9b569e14280d787abcffb589b3144c3c1e078fc8ff62959b99400e1780ab99a2aa4eee431e5ac86720775c14e6cc6d3f9e0735402";

    // ---- behaviour ----

    #[test]
    fn method_is_upper_cased() {
        assert_eq!(
            signing_input("get", "/x", "1", "00", "ab"),
            signing_input("GET", "/x", "1", "00", "ab")
        );
    }

    #[test]
    fn any_changed_field_breaks_the_signature() {
        let body = b"payload";
        let h = sign_request(&key(), "POST", "/v1/mailbox/ack", body, TS, &NONCE);
        let w = DEFAULT_TIMESTAMP_WINDOW_MS;
        verify_request(&auth(&h), "POST", "/v1/mailbox/ack", body, TS, w).unwrap();

        let bad = |r: Result<VerifiedRequest, AuthError>| {
            assert_eq!(r.unwrap_err(), AuthError::BadSignature);
        };
        bad(verify_request(
            &auth(&h),
            "PUT",
            "/v1/mailbox/ack",
            body,
            TS,
            w,
        ));
        bad(verify_request(
            &auth(&h),
            "POST",
            "/v1/mailbox/ack?x=1",
            body,
            TS,
            w,
        ));
        bad(verify_request(
            &auth(&h),
            "POST",
            "/v1/mailbox/ack",
            b"payloae",
            TS,
            w,
        ));

        let mut other_ts = h.clone();
        other_ts.timestamp = (TS + 1).to_string();
        bad(verify_request(
            &auth(&other_ts),
            "POST",
            "/v1/mailbox/ack",
            body,
            TS,
            w,
        ));

        let mut other_nonce = h.clone();
        other_nonce.nonce = "100102030405060708090a0b0c0d0e0f".into();
        bad(verify_request(
            &auth(&other_nonce),
            "POST",
            "/v1/mailbox/ack",
            body,
            TS,
            w,
        ));

        let mut other_device = h.clone();
        other_device.device = OTHER_HEX.into();
        bad(verify_request(
            &auth(&other_device),
            "POST",
            "/v1/mailbox/ack",
            body,
            TS,
            w,
        ));

        let mut flipped = h.clone();
        let last = if flipped.signature.ends_with('0') {
            "1"
        } else {
            "0"
        };
        flipped.signature.replace_range(127.., last);
        bad(verify_request(
            &auth(&flipped),
            "POST",
            "/v1/mailbox/ack",
            body,
            TS,
            w,
        ));
    }

    #[test]
    fn timestamp_window_is_inclusive() {
        let h = sign_request(&key(), "GET", "/v1/mailbox", b"", TS, &NONCE);
        let w = DEFAULT_TIMESTAMP_WINDOW_MS;
        for now in [TS - w, TS, TS + w] {
            verify_request(&auth(&h), "GET", "/v1/mailbox", b"", now, w).unwrap();
        }
        for now in [TS - w - 1, TS + w + 1] {
            assert_eq!(
                verify_request(&auth(&h), "GET", "/v1/mailbox", b"", now, w).unwrap_err(),
                AuthError::TimestampOutOfWindow {
                    request_ms: TS,
                    server_ms: now
                }
            );
        }
    }

    #[test]
    fn missing_and_malformed_headers() {
        let h = sign_request(&key(), "GET", "/v1/mailbox", b"", TS, &NONCE);
        let w = DEFAULT_TIMESTAMP_WINDOW_MS;
        let check =
            |a: RequestAuth<'_>| verify_request(&a, "GET", "/v1/mailbox", b"", TS, w).unwrap_err();

        let mut a = auth(&h);
        a.device = None;
        assert_eq!(check(a), AuthError::MissingHeader(HEADER_DEVICE));
        let mut a = auth(&h);
        a.timestamp = None;
        assert_eq!(check(a), AuthError::MissingHeader(HEADER_TIMESTAMP));
        let mut a = auth(&h);
        a.nonce = None;
        assert_eq!(check(a), AuthError::MissingHeader(HEADER_NONCE));
        let mut a = auth(&h);
        a.signature = None;
        assert_eq!(check(a), AuthError::MissingHeader(HEADER_SIGNATURE));

        let upper = PUBLIC_HEX.to_uppercase();
        let mut a = auth(&h);
        a.device = Some(&upper);
        assert_eq!(check(a), AuthError::MalformedDevice);

        for ts in [
            "",
            "+1767225600000",
            "01767225600000",
            "1767225600000.0",
            "abc",
            " 1",
        ] {
            let mut a = auth(&h);
            a.timestamp = Some(ts);
            assert_eq!(check(a), AuthError::MalformedTimestamp, "{ts:?}");
        }

        for nonce in [
            "",
            "00",
            "000102030405060708090A0B0C0D0E0F",
            "zz0102030405060708090a0b0c0d0e0f",
        ] {
            let mut a = auth(&h);
            a.nonce = Some(nonce);
            assert_eq!(check(a), AuthError::MalformedNonce, "{nonce:?}");
        }

        let short = &h.signature[..126];
        let mut a = auth(&h);
        a.signature = Some(short);
        assert_eq!(check(a), AuthError::MalformedSignature);
    }

    #[test]
    fn uppercase_signature_hex_is_accepted() {
        let mut h = sign_request(&key(), "GET", "/v1/mailbox", b"", TS, &NONCE);
        h.signature = h.signature.to_uppercase();
        verify_request(
            &auth(&h),
            "GET",
            "/v1/mailbox",
            b"",
            TS,
            DEFAULT_TIMESTAMP_WINDOW_MS,
        )
        .unwrap();
    }

    #[test]
    fn invalid_public_key_is_rejected() {
        // y = 2 is not on the curve... use a value that fails decompression.
        let mut h = sign_request(&key(), "GET", "/v1/mailbox", b"", TS, &NONCE);
        h.device = "0200000000000000000000000000000000000000000000000000000000000000".into();
        let err = verify_request(
            &auth(&h),
            "GET",
            "/v1/mailbox",
            b"",
            TS,
            DEFAULT_TIMESTAMP_WINDOW_MS,
        )
        .unwrap_err();
        assert!(
            matches!(err, AuthError::InvalidPublicKey | AuthError::BadSignature),
            "{err:?}"
        );
    }

    #[test]
    fn sign_request_now_produces_verifiable_fresh_requests() {
        let k = DeviceKey::generate();
        let a = sign_request_now(&k, "DELETE", "/v1/device", b"");
        let b = sign_request_now(&k, "DELETE", "/v1/device", b"");
        assert_ne!(a.nonce, b.nonce);
        let v = verify_request(
            &auth(&a),
            "DELETE",
            "/v1/device",
            b"",
            unix_time_ms(),
            DEFAULT_TIMESTAMP_WINDOW_MS,
        )
        .unwrap();
        assert_eq!(v.device, k.device_id());
        assert_eq!(hex::encode(v.nonce), a.nonce);
        assert!(!format!("{k:?}").contains(&hex::encode(k.to_secret_bytes())));
    }
}
