//! Request handlers ("Endpoints" in `docs/reference/server-api.md`).
//!
//! Envelopes are handled as opaque bytes: stored, counted, base64 encoded for
//! transport, never parsed and never logged.

use axum::{
    body::Bytes,
    extract::{Path, RawQuery, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Extension, Json,
};
use ferrybeam_api::{
    limits::MAX_PUSH_TOKEN_BYTES,
    types::{
        b64_encode, AckRequest, AckResponse, DeviceId, MailboxMessage, MailboxPage, Plan,
        PostEnvelopeResponse, PushPayload, RedeemRequest, RedeemResponse, RegisterDeviceRequest,
        RegisterDeviceResponse, ServerLimits, WakeResponse,
    },
    ErrorCode, HEADER_RELAY_ENDPOINT_ID, HEADER_RELAY_ENDPOINT_ID_DEPRECATED,
    HEADER_RELAY_RX_BURST, HEADER_RELAY_RX_RATE,
};
use serde::de::DeserializeOwned;
use serde_json::json;
use tracing::{debug, info, warn};

use crate::{
    db::{DeliverOutcome, DeviceRecord, PushTarget, UpsertOutcome, WakeOutcome},
    error::ApiError,
    middleware::AuthedDevice,
    plan::{normalize_code, RedeemOutcome},
    push::PushMessage,
    state::AppState,
};

/// Most devices one registration may report as removed.
const MAX_REMOVED_ENTRIES: usize = 512;

fn parse_json<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body)
        .map_err(|e| ApiError::bad_request(format!("invalid JSON body: {e}")))
}

fn parse_recipient(raw: &str) -> Result<DeviceId, ApiError> {
    DeviceId::from_hex(raw)
        .map_err(|_| ApiError::bad_request("recipient must be 64 lowercase hex characters"))
}

fn server_limits(state: &AppState) -> ServerLimits {
    let limits = &state.config.limits;
    ServerLimits {
        max_envelope_bytes: limits.max_envelope_bytes,
        max_mailbox_bytes: limits.max_mailbox_bytes,
        mailbox_ttl_secs: limits.mailbox_ttl_secs,
        max_allow_entries: limits.max_allow_entries,
    }
}

/// A plan as devices are told about it.
fn plan_body(state: &AppState, expires_at_ms: u64) -> Plan {
    let cap = state.config.plan.relay_file_cap_bytes;
    Plan {
        expires_at_ms,
        relay_file_cap_bytes: (cap > 0).then_some(cap),
    }
}

/// `GET /healthz`
pub async fn healthz(State(state): State<AppState>) -> Response {
    match state.db.ping().await {
        Ok(()) => Json(json!({"status": "ok"})).into_response(),
        Err(e) => {
            warn!(error = %e, "health check failed");
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(json!({"status": "unavailable"})),
            )
                .into_response()
        }
    }
}

/// `PUT /v1/device`
pub async fn put_device(
    State(state): State<AppState>,
    Extension(AuthedDevice(device)): Extension<AuthedDevice>,
    body: Bytes,
) -> Result<Json<RegisterDeviceResponse>, ApiError> {
    let request: RegisterDeviceRequest = parse_json(&body)?;

    if !request.platform.is_well_formed() {
        return Err(ApiError::bad_request(
            "platform must be 1-32 characters of a-z, 0-9, '_' or '-'",
        ));
    }
    if let Some(push) = &request.push {
        let token = &push.token;
        if token.is_empty()
            || token.len() > MAX_PUSH_TOKEN_BYTES
            || token.chars().any(|c| c.is_control() || c.is_whitespace())
        {
            return Err(ApiError::bad_request(format!(
                "push.token must be 1-{MAX_PUSH_TOKEN_BYTES} bytes without whitespace"
            )));
        }
        if push.provider.is_apns() {
            // The token goes into the request path to Apple: hex only.
            if !token.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(ApiError::bad_request("an APNs push.token must be hex"));
            }
            let topic_ok = push.topic.as_deref().is_some_and(|t| {
                !t.is_empty()
                    && t.len() <= 255
                    && t.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
            });
            if !topic_ok {
                return Err(ApiError::bad_request(
                    "an APNs push needs a topic: the app's bundle identifier",
                ));
            }
        }
    }
    let mut allow = request.allow;
    allow.sort_unstable();
    allow.dedup();
    // Listing oneself is harmless but pointless; do not let it use a slot.
    allow.retain(|id| *id != device);
    let max_allow = state.config.limits.max_allow_entries;
    if allow.len() as u64 > max_allow {
        return Err(ApiError::bad_request(format!(
            "allow may contain at most {max_allow} devices"
        )));
    }

    if request.removed.len() > MAX_REMOVED_ENTRIES {
        return Err(ApiError::bad_request(format!(
            "removed may contain at most {MAX_REMOVED_ENTRIES} devices"
        )));
    }
    let record = DeviceRecord {
        id: device,
        platform: request.platform.as_str().to_string(),
        push: request.push.map(|p| PushTarget {
            provider: p.provider,
            token: p.token,
            topic: p.topic.filter(|_| p.provider.is_apns()),
        }),
        allow,
        removed: request.removed,
        left: request.left,
    };
    let outcome = state
        .db
        .upsert_device(
            record,
            state.clock.now_ms(),
            state.config.limits.max_devices,
        )
        .await?;
    let created = match outcome {
        UpsertOutcome::Created => true,
        UpsertOutcome::Updated => false,
        UpsertOutcome::DeviceLimitReached => {
            warn!("registration refused: limits.max_devices reached");
            return Err(ApiError::forbidden(
                "this server is not accepting new devices",
            ));
        }
    };
    let plan = state.db.plan_expiry(device, state.clock.now_ms()).await?;
    Ok(Json(RegisterDeviceResponse {
        created,
        limits: server_limits(&state),
        plan: plan.map(|expires| plan_body(&state, expires)),
    }))
}

/// `POST /v1/plan/redeem`
pub async fn redeem(
    State(state): State<AppState>,
    Extension(AuthedDevice(device)): Extension<AuthedDevice>,
    body: Bytes,
) -> Result<Json<RedeemResponse>, ApiError> {
    let request: RedeemRequest = parse_json(&body)?;
    let now_ms = state.clock.now_ms();
    if let Err(retry) = state.redeem_limiter.check(device, now_ms) {
        return Err(ApiError::rate_limited(retry, "too many attempts"));
    }
    let invalid = || ApiError::new(ErrorCode::InvalidCode, "the code is not valid");
    // The code itself is never logged.
    let code = normalize_code(&request.code).ok_or_else(invalid)?;
    match state.db.redeem_code(device, code, now_ms).await? {
        RedeemOutcome::Redeemed { expires_at_ms } => {
            info!(device = %device.fmt_short(), expires_at_ms, "code redeemed");
            Ok(Json(RedeemResponse {
                plan: plan_body(&state, expires_at_ms),
            }))
        }
        RedeemOutcome::InvalidCode => Err(invalid()),
        RedeemOutcome::NotRegistered => Err(ApiError::not_found("this device is not registered")),
    }
}

/// `DELETE /v1/device`
pub async fn delete_device(
    State(state): State<AppState>,
    Extension(AuthedDevice(device)): Extension<AuthedDevice>,
) -> Result<StatusCode, ApiError> {
    state.db.delete_device(device).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /v1/mailbox/{recipient}`
pub async fn post_mailbox(
    State(state): State<AppState>,
    Extension(AuthedDevice(sender)): Extension<AuthedDevice>,
    Path(recipient): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<PostEnvelopeResponse>), ApiError> {
    let recipient = parse_recipient(&recipient)?;
    if body.is_empty() {
        return Err(ApiError::bad_request("envelope must not be empty"));
    }
    // The middleware already capped the body at the envelope limit; this is
    // the authoritative check should the two ever drift apart.
    let max = state.config.limits.max_envelope_bytes;
    if body.len() as u64 > max {
        return Err(ApiError::too_large(format!(
            "envelope exceeds the limit of {max} bytes"
        )));
    }

    let outcome = state
        .db
        .deliver(
            recipient,
            sender,
            body.to_vec(),
            state.clock.now_ms(),
            state.config.limits.max_mailbox_bytes,
            state.config.mailbox_ttl_ms(),
        )
        .await?;
    match outcome {
        DeliverOutcome::Stored { id, push } => {
            let push = match push {
                Some(target) => {
                    let queued = state.push.enqueue(PushMessage::new(
                        recipient,
                        target,
                        PushPayload::mail(sender, &body),
                    ));
                    if queued {
                        "queued"
                    } else {
                        "dropped"
                    }
                }
                None => "no_token",
            };
            info!(
                recipient = %recipient.fmt_short(),
                sender = %sender.fmt_short(),
                id,
                bytes = body.len(),
                push,
                "envelope stored"
            );
            Ok((StatusCode::CREATED, Json(PostEnvelopeResponse { id })))
        }
        DeliverOutcome::RecipientNotFound => {
            Err(ApiError::not_found("recipient is not registered"))
        }
        DeliverOutcome::NotAllowed => Err(ApiError::forbidden(
            "sender is not in the recipient's allow list",
        )),
        DeliverOutcome::MailboxFull => Err(ApiError::mailbox_full("recipient's mailbox is full")),
    }
}

fn parse_limit(state: &AppState, query: Option<&str>) -> Result<u32, ApiError> {
    let limits = &state.config.limits;
    let mut limit = limits.mailbox_page_default;
    for pair in query.unwrap_or("").split('&').filter(|p| !p.is_empty()) {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        if key == "limit" {
            limit = value
                .parse::<u32>()
                .ok()
                .filter(|n| *n >= 1)
                .ok_or_else(|| ApiError::bad_request("limit must be a positive integer"))?;
        }
        // Unknown parameters are ignored for forward compatibility.
    }
    Ok(limit.min(limits.mailbox_page_max))
}

/// `GET /v1/mailbox?limit=N`
pub async fn get_mailbox(
    State(state): State<AppState>,
    Extension(AuthedDevice(device)): Extension<AuthedDevice>,
    RawQuery(query): RawQuery,
) -> Result<Json<MailboxPage>, ApiError> {
    let limit = parse_limit(&state, query.as_deref())?;
    let now_ms = state.clock.now_ms();
    let (messages, more) = state
        .db
        .read_mailbox(device, limit, now_ms, state.config.mailbox_ttl_ms())
        .await?
        .ok_or_else(|| ApiError::not_found("device is not registered"))?;
    let plan = state.db.plan_expiry(device, now_ms).await?;
    Ok(Json(MailboxPage {
        messages: messages
            .into_iter()
            .map(|m| MailboxMessage {
                id: m.id,
                sender: m.sender,
                received_at_ms: m.received_at_ms,
                payload_b64: b64_encode(&m.payload),
            })
            .collect(),
        more,
        plan_expires_at_ms: Some(plan.unwrap_or(0)),
    }))
}

/// `POST /v1/mailbox/ack`
pub async fn ack_mailbox(
    State(state): State<AppState>,
    Extension(AuthedDevice(device)): Extension<AuthedDevice>,
    body: Bytes,
) -> Result<Json<AckResponse>, ApiError> {
    let request: AckRequest = parse_json(&body)?;
    let deleted = state
        .db
        .ack(device, request.up_to_id)
        .await?
        .ok_or_else(|| ApiError::not_found("device is not registered"))?;
    Ok(Json(AckResponse { deleted }))
}

/// `POST /v1/wake/{recipient}`
pub async fn wake(
    State(state): State<AppState>,
    Extension(AuthedDevice(sender)): Extension<AuthedDevice>,
    Path(recipient): Path<String>,
) -> Result<(StatusCode, Json<WakeResponse>), ApiError> {
    let recipient = parse_recipient(&recipient)?;
    if let Err(retry) = state.wake_limiter.check(sender, state.clock.now_ms()) {
        return Err(ApiError::rate_limited(retry, "too many wake requests"));
    }
    match state.db.wake_target(recipient, sender).await? {
        WakeOutcome::Allowed(target) => {
            let has_token = target.is_some();
            let queued = match target {
                Some(target) => {
                    let delivers = state.push.delivers(&target);
                    let accepted = state.push.enqueue(PushMessage::new(
                        recipient,
                        target,
                        PushPayload::wake(sender),
                    ));
                    accepted && delivers
                }
                None => false,
            };
            info!(
                recipient = %recipient.fmt_short(),
                sender = %sender.fmt_short(),
                has_token,
                queued,
                "wake requested"
            );
            Ok((StatusCode::ACCEPTED, Json(WakeResponse { queued })))
        }
        WakeOutcome::RecipientNotFound => Err(ApiError::not_found("recipient is not registered")),
        WakeOutcome::NotAllowed => Err(ApiError::forbidden(
            "sender is not in the recipient's allow list",
        )),
    }
}

/// Compares two byte strings without an early exit on the first difference.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// `POST /internal/relay-auth`
///
/// Called by `iroh-relay` for every connecting client (its `access.http`
/// mode): a body-less `POST` with `Authorization: Bearer <token>` and the
/// connecting endpoint's id in `X-Iroh-Endpoint-Id` (64 lowercase hex). The
/// relay admits the client only when the answer is status 200 with the exact
/// body `true`.
pub async fn relay_auth(State(state): State<AppState>, headers: HeaderMap) -> Response {
    let expected = state.config.relay.auth_token.as_bytes();
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "));
    let authorized = match presented {
        // An unset token must never match, not even an empty bearer.
        Some(token) => !expected.is_empty() && constant_time_eq(token.as_bytes(), expected),
        None => false,
    };
    if !authorized {
        return ApiError::unauthorized("invalid relay callback token").into_response();
    }

    let endpoint = headers
        .get(HEADER_RELAY_ENDPOINT_ID)
        .or_else(|| headers.get(HEADER_RELAY_ENDPOINT_ID_DEPRECATED))
        .and_then(|v| v.to_str().ok())
        .and_then(|v| DeviceId::from_hex(v.trim()).ok());
    let now_ms = state.clock.now_ms();
    // Fail closed on a database error, but with a 5xx so that it is visible
    // as a fault rather than as a denial.
    let (allowed, covered) = match endpoint {
        Some(device) => {
            let registered = match state.db.is_registered(device, now_ms).await {
                Ok(registered) => registered,
                Err(e) => return ApiError::from(e).into_response(),
            };
            let covered = registered
                && match state.db.plan_expiry(device, now_ms).await {
                    Ok(plan) => plan.is_some(),
                    Err(e) => return ApiError::from(e).into_response(),
                };
            debug!(endpoint = %device.fmt_short(), registered, covered, "relay access check");
            (registered, covered)
        }
        None => {
            debug!("relay access check without a valid endpoint id");
            (false, false)
        }
    };
    let mut response = (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        if allowed { "true" } else { "false" },
    )
        .into_response();
    // A covered device is read from at the plan's rate.
    let plan = &state.config.plan;
    if covered && plan.relay_rx_bytes_per_second > 0 {
        let headers = response.headers_mut();
        headers.insert(HEADER_RELAY_RX_RATE, plan.relay_rx_bytes_per_second.into());
        if plan.relay_rx_burst_bytes > 0 {
            headers.insert(HEADER_RELAY_RX_BURST, plan.relay_rx_burst_bytes.into());
        }
    }
    response
}

/// Fallback for unknown paths.
pub async fn not_found() -> ApiError {
    ApiError::not_found("no such endpoint")
}

/// Fallback for known paths with an unsupported method.
pub async fn method_not_allowed() -> ApiError {
    ApiError::bad_request("method not allowed").with_status(StatusCode::METHOD_NOT_ALLOWED)
}
