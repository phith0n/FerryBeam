//! Walks through the whole server API with two freshly generated devices.
//!
//! ```text
//! cargo run -p ferrybeam-api --features client --example walkthrough -- http://127.0.0.1:8080
//! ```
//!
//! It registers two devices, lets them allow each other, delivers, reads and
//! acknowledges envelopes, sends a wake request and then provokes every
//! documented error. Exit code 0 means every step behaved as documented.

use ferrybeam_api::{
    auth::{self, DeviceKey, SignedHeaders},
    client::{default_http_client, Client, ClientError, DEFAULT_CONNECT_TIMEOUT, DEFAULT_TIMEOUT},
    types::{Platform, PushRegistration, RegisterDeviceRequest},
    ErrorCode,
};

fn expect_error(step: &str, result: Result<impl std::fmt::Debug, ClientError>, code: ErrorCode) {
    match result {
        Err(e) if e.code() == Some(code) => {
            println!("  ok   {step}: {} {}", e.status().unwrap_or(0), code)
        }
        other => {
            println!("  FAIL {step}: expected {code}, got {other:?}");
            std::process::exit(1);
        }
    }
}

/// Repeats a call for as long as the server answers `rate_limited`, waiting
/// the `Retry-After` it asks for. This is the pattern a real caller needs.
async fn patient<T, F, Fut>(mut call: F) -> Result<T, ClientError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ClientError>>,
{
    loop {
        match call().await {
            Err(e) if e.code() == Some(ErrorCode::RateLimited) => {
                let wait = e.retry_after().unwrap_or(std::time::Duration::from_secs(1));
                println!("       (rate limited, waiting {}s)", wait.as_secs());
                tokio::time::sleep(wait).await;
            }
            other => return other,
        }
    }
}

/// Sends a hand-signed GET. A `429` is waited out and the identical request
/// is sent again (a rate limited request does not consume its nonce).
async fn raw_get(
    http: &reqwest::Client,
    base: &str,
    path: &str,
    signed: &SignedHeaders,
) -> Result<(u16, String), ClientError> {
    loop {
        let mut request = http.get(format!("{base}{path}"));
        for (name, value) in signed.pairs() {
            request = request.header(name, value);
        }
        let response = request.send().await?;
        if response.status().as_u16() == 429 {
            let secs = response
                .headers()
                .get("retry-after")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse().ok())
                .unwrap_or(1);
            println!("       (rate limited, waiting {secs}s)");
            tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
            continue;
        }
        return Ok((response.status().as_u16(), response.text().await?));
    }
}

fn expect_raw(step: &str, (status, body): (u16, String), expected: u16) {
    if status == expected {
        let body: String = body.chars().take(100).collect();
        println!("  ok   {step}: {status} {body}");
    } else {
        println!("  FAIL {step}: expected {expected}, got {status} {body}");
        std::process::exit(1);
    }
}

#[tokio::main]
async fn main() -> Result<(), ClientError> {
    let base = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "http://127.0.0.1:8080".to_string());
    println!("server: {base}");

    let key_a = DeviceKey::generate();
    let key_b = DeviceKey::generate();
    let a = Client::new(&base, key_a.clone())?;
    let b = Client::new(&base, key_b)?;
    println!("device A: {}", a.device_id());
    println!("device B: {}", b.device_id());

    a.health().await?;
    println!("  ok   GET /healthz");

    // --- registration, mutual allow -------------------------------------
    let reg = a
        .register_device(&RegisterDeviceRequest {
            platform: Platform::Windows,
            push: None,
            allow: vec![b.device_id()],
            removed: Vec::new(),
            left: false,
        })
        .await?;
    println!(
        "  ok   PUT /v1/device (A): created={} limits={:?}",
        reg.created, reg.limits
    );
    let reg = b
        .register_device(&RegisterDeviceRequest {
            platform: Platform::Android,
            push: Some(PushRegistration::fcm("example-fcm-registration-token")),
            allow: vec![a.device_id()],
            removed: Vec::new(),
            left: false,
        })
        .await?;
    println!("  ok   PUT /v1/device (B): created={}", reg.created);

    // --- deliver, read, ack ----------------------------------------------
    let first = a
        .post_envelope(b.device_id(), b"envelope one".to_vec())
        .await?;
    let second = a
        .post_envelope(b.device_id(), vec![0u8, 159, 146, 150])
        .await?;
    println!("  ok   POST /v1/mailbox/{{B}} x2: ids {first}, {second}");

    let page = b.fetch_mailbox(Some(10)).await?;
    println!(
        "  ok   GET /v1/mailbox?limit=10 (B): {} messages, more={}",
        page.messages.len(),
        page.more
    );
    for m in &page.messages {
        println!(
            "         id={} sender={} received_at_ms={} payload={} bytes",
            m.id,
            m.sender.fmt_short(),
            m.received_at_ms,
            m.payload().expect("valid base64").len()
        );
    }
    assert_eq!(page.messages.len(), 2);
    assert_eq!(page.messages[0].payload().unwrap(), b"envelope one");
    assert_eq!(page.messages[0].sender, a.device_id());

    let ack = b.ack_mailbox(second).await?;
    println!(
        "  ok   POST /v1/mailbox/ack up_to_id={second}: deleted={}",
        ack.deleted
    );
    assert_eq!(ack.deleted, 2);
    assert!(b.fetch_mailbox(None).await?.messages.is_empty());
    println!("  ok   GET /v1/mailbox (B): empty after ack");

    // --- wake ---------------------------------------------------------------
    let wake = a.wake(b.device_id()).await?;
    println!(
        "  ok   POST /v1/wake/{{B}}: 202, queued={} (false unless FCM is configured)",
        wake.queued
    );
    let wake = b.wake(a.device_id()).await?;
    println!(
        "  ok   POST /v1/wake/{{A}}: 202, queued={} (A has no push token)",
        wake.queued
    );

    // --- errors ---------------------------------------------------------------
    println!("errors:");
    let stranger = Client::new(&base, DeviceKey::generate())?;
    let nobody = DeviceKey::generate().device_id();

    expect_error(
        "deliver to unregistered device",
        a.post_envelope(nobody, b"x".to_vec()).await,
        ErrorCode::NotFound,
    );
    expect_error(
        "deliver without being allowed",
        stranger.post_envelope(a.device_id(), b"x".to_vec()).await,
        ErrorCode::Forbidden,
    );
    expect_error(
        "wake without being allowed",
        stranger.wake(a.device_id()).await,
        ErrorCode::Forbidden,
    );
    expect_error(
        "wake unregistered device",
        a.wake(nobody).await,
        ErrorCode::NotFound,
    );
    expect_error(
        "read mailbox while unregistered",
        stranger.fetch_mailbox(None).await,
        ErrorCode::NotFound,
    );
    expect_error(
        "empty envelope",
        a.post_envelope(b.device_id(), Vec::new()).await,
        ErrorCode::BadRequest,
    );
    expect_error(
        "envelope of 16 KB + 1 byte",
        a.post_envelope(b.device_id(), vec![0u8; 16 * 1024 + 1])
            .await,
        ErrorCode::TooLarge,
    );

    expect_error(
        "redeem a code that does not exist",
        a.redeem_code("ABCDE-FGHJK-MNPQR").await,
        ErrorCode::InvalidCode,
    );
    expect_error(
        "redeem while unregistered",
        stranger.redeem_code("ABCDE-FGHJK-MNPQR").await,
        ErrorCode::NotFound,
    );

    // Fill B's mailbox (1 MB) with 16 KB envelopes until the server refuses.
    let mut stored = 0u32;
    let full = loop {
        match patient(|| a.post_envelope(b.device_id(), vec![7u8; 16 * 1024])).await {
            Ok(_) => stored += 1,
            Err(e) => break e,
        }
    };
    expect_error(
        &format!("mailbox full after {stored} x 16 KB"),
        Err::<(), _>(full),
        ErrorCode::MailboxFull,
    );
    patient(|| b.ack_mailbox(u64::MAX)).await?;

    // --- authentication failures, with hand-built requests ----------------------
    println!("authentication:");
    let http = default_http_client(DEFAULT_TIMEOUT, DEFAULT_CONNECT_TIMEOUT)?;
    let path = "/v1/mailbox?limit=1";
    let now = auth::unix_time_ms();

    let stale = auth::sign_request(
        &key_a,
        "GET",
        path,
        b"",
        now - 10 * 60 * 1000,
        &auth::random_nonce(),
    );
    expect_raw(
        "timestamp 10 minutes old",
        raw_get(&http, &base, path, &stale).await?,
        401,
    );

    let mut tampered = auth::sign_request(&key_a, "GET", path, b"", now, &auth::random_nonce());
    let flipped = if tampered.signature.starts_with('0') {
        "1"
    } else {
        "0"
    };
    tampered.signature.replace_range(..1, flipped);
    expect_raw(
        "tampered signature",
        raw_get(&http, &base, path, &tampered).await?,
        401,
    );

    let once = auth::sign_request(&key_a, "GET", path, b"", now, &auth::random_nonce());
    expect_raw(
        "fresh nonce",
        raw_get(&http, &base, path, &once).await?,
        200,
    );
    expect_raw(
        "same request replayed",
        raw_get(&http, &base, path, &once).await?,
        401,
    );

    // --- unregister ------------------------------------------------------------
    patient(|| b.delete_device()).await?;
    println!("  ok   DELETE /v1/device (B)");
    expect_error(
        "deliver to B after it unregistered",
        patient(|| a.post_envelope(b.device_id(), b"x".to_vec())).await,
        ErrorCode::NotFound,
    );
    patient(|| a.delete_device()).await?;
    println!("  ok   DELETE /v1/device (A)");

    println!("all steps behaved as documented");
    Ok(())
}
