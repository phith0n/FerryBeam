//! CORS for the public device API, so that the web client (a page served
//! from an allowed origin) can call `/v1/*` from a browser.
//!
//! Only requests to `/v1/*` whose `Origin` is in
//! `server.cors_allowed_origins` go through the CORS layer; every other
//! request, `/internal/*` included, is handled exactly as without CORS. The
//! API authenticates with request signatures, never cookies, so credentials
//! are not allowed.

use std::time::Duration;

use axum::{
    extract::{Request, State},
    http::{header, HeaderName, HeaderValue, Method},
    middleware::Next,
    response::Response,
};
use ferrybeam_api::{
    HEADER_DEVICE, HEADER_NONCE, HEADER_SERVER_TIME, HEADER_SIGNATURE, HEADER_TIMESTAMP,
};
use tower::{Layer as _, ServiceExt as _};
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::state::AppState;

/// Requests under this path prefix get CORS headers.
pub const CORS_PATH_PREFIX: &str = "/v1/";

/// How long a browser may cache a preflight answer.
pub const PREFLIGHT_MAX_AGE: Duration = Duration::from_secs(3600);

/// The allowed origins and the CORS layer built for them.
#[derive(Clone)]
pub struct CorsPolicy {
    origins: Vec<HeaderValue>,
    layer: CorsLayer,
}

impl CorsPolicy {
    /// The policy for `origins`; `None` when the list is empty.
    ///
    /// The origins are checked by [`crate::config::Config::validate`]; an
    /// entry that is not a valid header value cannot match any request and
    /// is skipped.
    pub fn new(origins: &[String]) -> Option<CorsPolicy> {
        let origins: Vec<HeaderValue> = origins
            .iter()
            .filter_map(|origin| HeaderValue::from_str(origin).ok())
            .collect();
        if origins.is_empty() {
            return None;
        }
        let name = |s: &str| HeaderName::from_bytes(s.as_bytes()).expect("valid header name");
        let layer = CorsLayer::new()
            .allow_origin(AllowOrigin::list(origins.clone()))
            .allow_methods([Method::GET, Method::PUT, Method::POST, Method::DELETE])
            .allow_headers([
                header::CONTENT_TYPE,
                name(HEADER_DEVICE),
                name(HEADER_TIMESTAMP),
                name(HEADER_NONCE),
                name(HEADER_SIGNATURE),
            ])
            .expose_headers([name(HEADER_SERVER_TIME), header::RETRY_AFTER])
            .max_age(PREFLIGHT_MAX_AGE);
        Some(CorsPolicy { origins, layer })
    }

    fn allows(&self, request: &Request) -> bool {
        request.uri().path().starts_with(CORS_PATH_PREFIX)
            && request
                .headers()
                .get(header::ORIGIN)
                .is_some_and(|origin| self.origins.contains(origin))
    }
}

/// Middleware: answers preflights and adds the CORS response headers for an
/// allowed origin on `/v1/*`; passes everything else through untouched.
///
/// It runs outside authentication, so a preflight (`OPTIONS`) is answered
/// here and never reaches the rate limits or the signature check.
pub async fn cors(State(state): State<AppState>, request: Request, next: Next) -> Response {
    match state.cors.as_ref().filter(|policy| policy.allows(&request)) {
        Some(policy) => match policy.layer.layer(next).oneshot(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        },
        None => next.run(request).await,
    }
}
