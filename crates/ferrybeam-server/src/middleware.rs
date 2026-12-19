//! Request middleware: client address, access log, server time header, and
//! request authentication (rate limits → signature → nonce).

use std::{net::IpAddr, net::SocketAddr, time::Instant};

use axum::{
    body::Body,
    extract::{ConnectInfo, Request, State},
    http::{header, HeaderMap, HeaderValue, Method},
    middleware::Next,
    response::{IntoResponse, Response},
};
use ferrybeam_api::{
    auth::{self, AuthError, RequestAuth},
    limits::MAX_JSON_BODY_BYTES,
    types::DeviceId,
    HEADER_DEVICE, HEADER_NONCE, HEADER_SERVER_TIME, HEADER_SIGNATURE, HEADER_TIMESTAMP,
};
use tracing::{debug, info};

use crate::{error::ApiError, ratelimit::ip_key, state::AppState};

/// The client address as resolved by [`common`] (request extension).
#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub IpAddr);

/// The authenticated device (request extension; also copied to the response
/// so that the access log can show it).
#[derive(Debug, Clone, Copy)]
pub struct AuthedDevice(pub DeviceId);

/// Outermost middleware for every route: resolves the client address, adds
/// the `X-FB-Server-Time` header and writes the access log.
///
/// The log line contains method, path, status, duration, client address and
/// (when authenticated) the short device id. It never contains headers or
/// bodies, so neither signatures, push tokens nor envelopes can leak into it.
pub async fn common(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    mut request: Request,
    next: Next,
) -> Response {
    let started = Instant::now();
    let ip = state.ip_resolver.resolve(peer.ip(), request.headers());
    request.extensions_mut().insert(ClientIp(ip));
    let method = request.method().clone();
    let path = request.uri().path().to_string();

    let mut response = next.run(request).await;

    response
        .headers_mut()
        .insert(HEADER_SERVER_TIME, HeaderValue::from(state.clock.now_ms()));
    let status = response.status().as_u16();
    let device = response
        .extensions()
        .get::<AuthedDevice>()
        .map(|d| d.0.fmt_short())
        .unwrap_or_default();
    let elapsed_ms = started.elapsed().as_millis() as u64;
    // Health checks and relay callbacks are frequent and uninteresting.
    if path == "/healthz" || path.starts_with("/internal/") {
        debug!(%method, %path, status, elapsed_ms, %ip, "request");
    } else {
        info!(%method, %path, status, elapsed_ms, %ip, %device, "request");
    }
    response
}

/// Upper bound for handling one request, including reading its body.
pub const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// Aborts requests that take longer than [`REQUEST_TIMEOUT`] (for example a
/// client trickling its body) with `408`.
pub async fn request_timeout(request: Request, next: Next) -> Response {
    match tokio::time::timeout(REQUEST_TIMEOUT, next.run(request)).await {
        Ok(response) => response,
        Err(_) => ApiError::bad_request("request timed out")
            .with_status(axum::http::StatusCode::REQUEST_TIMEOUT)
            .into_response(),
    }
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name).and_then(|v| v.to_str().ok())
}

/// The body size limit for a request: the envelope limit for mailbox
/// deliveries, a fixed JSON limit for everything else.
fn body_limit(state: &AppState, method: &Method, path: &str) -> usize {
    let is_delivery = method == Method::POST
        && path.starts_with("/v1/mailbox/")
        && path != ferrybeam_api::paths::MAILBOX_ACK;
    if is_delivery {
        state.config.limits.max_envelope_bytes as usize
    } else {
        MAX_JSON_BODY_BYTES
    }
}

fn auth_error(e: AuthError) -> ApiError {
    // The message names the failing check so that a client developer can fix
    // it; nothing in it is secret.
    ApiError::unauthorized(e.to_string())
}

/// Upper bound on how much of a rejected request's body is read and thrown
/// away before the error response is sent.
const DISCARD_LIMIT: usize = 256 * 1024;

/// Reads and discards (a bounded amount of) the request body.
///
/// Answering while the client is still sending, and then closing the socket
/// with unread data, makes many HTTP/1.1 clients see a connection reset
/// instead of the error response. Draining first lets them read the status.
async fn discard_body(body: Body) {
    use http_body_util::BodyExt as _;
    let mut limited = http_body_util::Limited::new(body, DISCARD_LIMIT);
    while let Some(frame) = limited.frame().await {
        if frame.is_err() {
            break;
        }
    }
}

enum BodyRead {
    Complete(axum::body::Bytes),
    TooLarge,
    Failed,
}

/// Buffers the request body up to `limit` bytes.
///
/// A longer body (possible without a `Content-Length`, e.g. chunked) is not
/// buffered; the remainder is drained like in [`discard_body`] so that the
/// client can read the `413`.
async fn read_body(mut body: Body, limit: usize) -> BodyRead {
    use http_body_util::BodyExt as _;
    let mut buffer = Vec::new();
    let mut discarded: Option<usize> = None;
    while let Some(frame) = body.frame().await {
        let Ok(frame) = frame else {
            return BodyRead::Failed;
        };
        let Ok(data) = frame.into_data() else {
            continue; // trailers
        };
        match &mut discarded {
            Some(count) => {
                *count += data.len();
                if *count > DISCARD_LIMIT {
                    break;
                }
            }
            None if buffer.len() + data.len() > limit => {
                buffer = Vec::new();
                discarded = Some(data.len());
            }
            None => buffer.extend_from_slice(&data),
        }
    }
    match discarded {
        Some(_) => BodyRead::TooLarge,
        None => BodyRead::Complete(buffer.into()),
    }
}

/// Authentication for `/v1/*` (`docs/reference/server-api.md`), cheapest checks first:
///
/// 1. per-IP rate limit (429)
/// 2. header syntax and timestamp window (401)
/// 3. body size (413) – before buffering more than the limit
/// 4. Ed25519 signature over method, path+query, timestamp, nonce, body hash (401)
/// 5. per-device rate limit (429)
/// 6. nonce not seen before for this device (401); recorded durably
///
/// On success the request continues with [`AuthedDevice`] attached and the
/// buffered body restored.
pub async fn authenticate(
    State(state): State<AppState>,
    request: Request,
    next: Next,
) -> Result<Response, ApiError> {
    let now_ms = state.clock.now_ms();
    let (parts, body) = request.into_parts();

    // Steps 1–3 happen before the body is read.
    let early = (|| {
        let ip = parts
            .extensions
            .get::<ClientIp>()
            .map(|c| c.0)
            .ok_or_else(|| ApiError::internal("client address missing"))?;
        if let Err(retry) = state.ip_limiter.check(ip_key(ip), now_ms) {
            return Err(ApiError::rate_limited(
                retry,
                "too many requests from this address",
            ));
        }

        let request_auth = RequestAuth {
            device: header_str(&parts.headers, HEADER_DEVICE),
            timestamp: header_str(&parts.headers, HEADER_TIMESTAMP),
            nonce: header_str(&parts.headers, HEADER_NONCE),
            signature: header_str(&parts.headers, HEADER_SIGNATURE),
        };
        let verified =
            auth::precheck_request(&request_auth, now_ms, state.config.timestamp_window_ms())
                .map_err(auth_error)?;

        let limit = body_limit(&state, &parts.method, parts.uri.path());
        let declared_len = parts
            .headers
            .get(header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.parse::<u64>().ok());
        if declared_len.is_some_and(|len| len > limit as u64) {
            return Err(too_large(limit));
        }
        Ok((request_auth, verified, limit))
    })();
    let (request_auth, verified, limit) = match early {
        Ok(ok) => ok,
        Err(e) => {
            discard_body(body).await;
            return Err(e);
        }
    };

    let body = match read_body(body, limit).await {
        BodyRead::Complete(bytes) => bytes,
        BodyRead::TooLarge => return Err(too_large(limit)),
        BodyRead::Failed => return Err(ApiError::bad_request("could not read request body")),
    };

    let path_and_query = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| parts.uri.path());
    auth::verify_signature(
        &request_auth,
        parts.method.as_str(),
        path_and_query,
        &auth::body_sha256_hex(&body),
    )
    .map_err(auth_error)?;
    let device = verified.device;

    if let Err(retry) = state.device_limiter.check(device, now_ms) {
        return Err(ApiError::rate_limited(
            retry,
            "too many requests from this device",
        ));
    }

    // Remember the nonce until the timestamp can no longer pass the window
    // check (timestamp + window), plus a second of slack.
    let expires_at_ms = verified
        .timestamp_ms
        .saturating_add(state.config.timestamp_window_ms())
        .saturating_add(1000);
    let fresh = state
        .db
        .record_nonce(device, verified.nonce, expires_at_ms, now_ms)
        .await?;
    if !fresh {
        return Err(ApiError::unauthorized("nonce was already used"));
    }

    let mut request = Request::from_parts(parts, Body::from(body));
    request.extensions_mut().insert(AuthedDevice(device));
    let mut response = next.run(request).await;
    response.extensions_mut().insert(AuthedDevice(device));
    Ok(response)
}

fn too_large(limit: usize) -> ApiError {
    ApiError::too_large(format!("request body exceeds the limit of {limit} bytes"))
}

/// Wrapper so that `authenticate`'s `Result` can be used with `from_fn`.
pub async fn authenticate_layer(state: State<AppState>, request: Request, next: Next) -> Response {
    match authenticate(state, request, next).await {
        Ok(response) => response,
        Err(e) => e.into_response(),
    }
}
