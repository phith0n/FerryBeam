//! Quotas: envelope size, mailbox size, expiry and cleanup, rate limits, and
//! the client address used for per-IP limiting behind a reverse proxy.

mod common;

use std::time::Duration;

use common::{pair, register, TestServer};
use ferrybeam_api::{auth::DeviceKey, ErrorCode};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;

// ------------------------------------------------------------------- too_large

#[tokio::test]
async fn envelope_size_limit_is_16_kb_by_default() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;

    // Exactly 16 KB is accepted and comes back intact.
    let exact = vec![0x42u8; 16 * 1024];
    a.post_envelope(b.device_id(), exact.clone()).await.unwrap();
    assert_eq!(
        b.fetch_mailbox(None).await.unwrap().messages[0]
            .payload()
            .unwrap(),
        exact
    );

    // One byte more is rejected with 413 too_large.
    let err = a
        .post_envelope(b.device_id(), vec![0x42u8; 16 * 1024 + 1])
        .await
        .unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(413), Some(ErrorCode::TooLarge))
    );
    assert!(!err.is_retryable());

    // Much larger bodies get the same answer rather than a dropped connection.
    let err = a
        .post_envelope(b.device_id(), vec![0u8; 200 * 1024])
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::TooLarge));

    assert_eq!(server.server.state.db.counts().await.unwrap().1, 1);
}

#[tokio::test]
async fn envelope_size_limit_is_configurable() {
    let server = TestServer::start_with(|c| c.limits.max_envelope_bytes = 100).await;
    let (a, b) = pair(&server).await;
    a.post_envelope(b.device_id(), vec![1u8; 100])
        .await
        .unwrap();
    let err = a
        .post_envelope(b.device_id(), vec![1u8; 101])
        .await
        .unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::TooLarge));
}

#[tokio::test]
async fn oversize_envelope_without_content_length_is_rejected_too() {
    // A chunked upload has no Content-Length, so the limit must be enforced
    // while reading.
    let server = TestServer::start_with(|c| c.limits.max_envelope_bytes = 1000).await;
    let (a, b) = pair(&server).await;
    let _ = a;
    let key = DeviceKey::generate();
    let path = format!("/v1/mailbox/{}", b.device_id());
    let body = vec![7u8; 5000];
    let signed = ferrybeam_api::auth::sign_request_now(&key, "POST", &path, &body);

    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(server.server.public_addr)
        .await
        .unwrap();
    let mut head = format!(
        "POST {path} HTTP/1.1\r\nHost: test\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n"
    );
    for (name, value) in signed.pairs() {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await.unwrap();
    for chunk in body.chunks(500) {
        let framed = [format!("{:x}\r\n", chunk.len()).as_bytes(), chunk, b"\r\n"].concat();
        if stream.write_all(&framed).await.is_err() {
            break; // server already answered and closed
        }
    }
    let _ = stream.write_all(b"0\r\n\r\n").await;
    let mut response = Vec::new();
    let _ = tokio::time::timeout(Duration::from_secs(5), stream.read_to_end(&mut response)).await;
    let text = String::from_utf8_lossy(&response);
    assert!(text.starts_with("HTTP/1.1 413"), "{text}");
    assert!(text.contains("too_large"), "{text}");
    assert_eq!(server.server.state.db.counts().await.unwrap().1, 0);
}

// ---------------------------------------------------------------- mailbox_full

#[tokio::test]
async fn mailbox_full_at_1_mb_by_default() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;

    // 64 envelopes of 16 KB fill the 1 MB mailbox exactly.
    let envelope = vec![0x11u8; 16 * 1024];
    for _ in 0..64 {
        a.post_envelope(b.device_id(), envelope.clone())
            .await
            .unwrap();
    }
    let err = a.post_envelope(b.device_id(), vec![1]).await.unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(409), Some(ErrorCode::MailboxFull))
    );
    assert!(!err.is_retryable());

    // The quota is per recipient: the other direction is unaffected.
    b.post_envelope(a.device_id(), envelope.clone())
        .await
        .unwrap();

    // Reading returns everything; acking frees the space again.
    let page = b.fetch_mailbox(Some(500)).await.unwrap();
    assert_eq!(page.messages.len(), 64);
    assert!(!page.more);
    b.ack_mailbox(page.messages[0].id).await.unwrap();
    a.post_envelope(b.device_id(), envelope.clone())
        .await
        .unwrap();
    assert_eq!(
        a.post_envelope(b.device_id(), vec![1])
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::MailboxFull)
    );
}

#[tokio::test]
async fn mailbox_size_limit_is_configurable_and_counts_all_senders() {
    let server = TestServer::start_with(|c| {
        c.limits.max_envelope_bytes = 100;
        c.limits.max_mailbox_bytes = 250;
    })
    .await;
    let a = server.new_client();
    let b = server.new_client();
    let c = server.new_client();
    register(&c, &[a.device_id(), b.device_id()], None).await;

    a.post_envelope(c.device_id(), vec![0; 100]).await.unwrap();
    b.post_envelope(c.device_id(), vec![0; 100]).await.unwrap();
    assert_eq!(
        a.post_envelope(c.device_id(), vec![0; 51])
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::MailboxFull)
    );
    a.post_envelope(c.device_id(), vec![0; 50]).await.unwrap();
}

// ------------------------------------------------------------ expiry + cleanup

#[tokio::test]
async fn envelopes_expire_after_seven_days() {
    let server = TestServer::start().await;
    let (a, b) = pair(&server).await;
    let db = server.server.state.db.clone();

    let old = a
        .post_envelope(b.device_id(), b"old".to_vec())
        .await
        .unwrap();
    server.clock.advance_ms(3 * DAY_MS);
    // Devices keep working across the clock jump: the client re-syncs its
    // clock from the server time header.
    let newer = a
        .post_envelope(b.device_id(), b"newer".to_vec())
        .await
        .unwrap();

    // Just under seven days after the first envelope: both visible.
    server.clock.advance_ms(4 * DAY_MS - 1000);
    let ids: Vec<u64> = b
        .fetch_mailbox(None)
        .await
        .unwrap()
        .messages
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, vec![old, newer]);

    // Seven days: the first one is no longer returned, even before any
    // cleanup ran …
    server.clock.advance_ms(1000);
    let ids: Vec<u64> = b
        .fetch_mailbox(None)
        .await
        .unwrap()
        .messages
        .iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, vec![newer]);
    assert_eq!(db.counts().await.unwrap().1, 2);

    // … and cleanup physically removes it.
    let stats = ferrybeam_server::run_cleanup(&server.server.state)
        .await
        .unwrap();
    assert_eq!(stats.expired_messages, 1);
    assert_eq!(db.counts().await.unwrap().1, 1);

    server.clock.advance_ms(3 * DAY_MS);
    let stats = ferrybeam_server::run_cleanup(&server.server.state)
        .await
        .unwrap();
    assert_eq!(stats.expired_messages, 1);
    assert_eq!(db.counts().await.unwrap().1, 0);
    assert!(b.fetch_mailbox(None).await.unwrap().messages.is_empty());
}

#[tokio::test]
async fn expired_envelopes_do_not_count_against_the_quota() {
    let server = TestServer::start_with(|c| {
        c.limits.max_envelope_bytes = 100;
        c.limits.max_mailbox_bytes = 100;
        c.limits.mailbox_ttl_secs = 60;
    })
    .await;
    let (a, b) = pair(&server).await;
    a.post_envelope(b.device_id(), vec![0; 100]).await.unwrap();
    assert_eq!(
        a.post_envelope(b.device_id(), vec![0; 1])
            .await
            .unwrap_err()
            .code(),
        Some(ErrorCode::MailboxFull)
    );
    // No cleanup pass in between: the delivery itself discards expired mail.
    server.clock.advance_ms(60_000);
    a.post_envelope(b.device_id(), vec![0; 100]).await.unwrap();
    assert_eq!(server.server.state.db.counts().await.unwrap().1, 1);
}

#[tokio::test]
async fn background_task_cleans_up_periodically() {
    let server = TestServer::start_with(|c| {
        c.limits.mailbox_ttl_secs = 60;
        c.limits.cleanup_interval_secs = 1;
    })
    .await;
    let (a, b) = pair(&server).await;
    let db = server.server.state.db.clone();
    a.post_envelope(b.device_id(), b"x".to_vec()).await.unwrap();
    assert_eq!(db.counts().await.unwrap().1, 1);

    // Nothing is removed while the envelope is fresh.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(db.counts().await.unwrap().1, 1);

    // Once it is expired the periodic task removes it on its own.
    server.clock.advance_ms(61_000);
    let mut remaining = 1;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        remaining = db.counts().await.unwrap().1;
        if remaining == 0 {
            break;
        }
    }
    assert_eq!(remaining, 0, "background cleanup did not run");
}

#[tokio::test]
async fn inactive_devices_are_unregistered_when_configured() {
    let server = TestServer::start_with(|c| c.limits.device_inactive_days = 30).await;
    let (a, b) = pair(&server).await;
    let db = server.server.state.db.clone();

    server.clock.advance_ms(20 * DAY_MS);
    a.fetch_mailbox(None).await.unwrap(); // a is active on day 20
    server.clock.advance_ms(15 * DAY_MS); // day 35: b was last seen on day 0
    let stats = ferrybeam_server::run_cleanup(&server.server.state)
        .await
        .unwrap();
    assert_eq!(stats.inactive_devices, 1);
    assert_eq!(db.counts().await.unwrap().0, 1);
    a.fetch_mailbox(None).await.unwrap();
    assert_eq!(
        b.fetch_mailbox(None).await.unwrap_err().code(),
        Some(ErrorCode::NotFound)
    );
}

// ------------------------------------------------------------------ rate limits

#[tokio::test]
async fn per_device_rate_limit() {
    let server = TestServer::start_with(|c| {
        c.rate_limit.device_per_minute = 60;
        c.rate_limit.device_burst = 5;
    })
    .await;
    let a = server.new_client();
    let b = server.new_client();
    register(&a, &[], None).await; // 1 of 5
    for _ in 0..4 {
        a.fetch_mailbox(None).await.unwrap();
    }
    let err = a.fetch_mailbox(None).await.unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(429), Some(ErrorCode::RateLimited))
    );
    assert_eq!(err.retry_after(), Some(Duration::from_secs(1)));
    assert!(err.is_retryable());

    // Another device from the same address has its own bucket.
    register(&b, &[], None).await;

    // Tokens come back with time: one per second at 60 per minute.
    server.clock.advance_ms(2_000);
    a.fetch_mailbox(None).await.unwrap();
    a.fetch_mailbox(None).await.unwrap();
    assert_eq!(
        a.fetch_mailbox(None).await.unwrap_err().code(),
        Some(ErrorCode::RateLimited)
    );
}

#[tokio::test]
async fn per_ip_rate_limit_applies_before_authentication() {
    let server = TestServer::start_with(|c| {
        c.rate_limit.ip_per_minute = 60;
        c.rate_limit.ip_burst = 3;
    })
    .await;
    let raw = server.raw();

    // Unsigned garbage consumes the per-IP budget …
    for _ in 0..3 {
        raw.send("GET", "/v1/mailbox", &[], vec![])
            .await
            .assert_error(401, "unauthorized");
    }
    // … after which everything from this address is throttled, valid or not.
    let response = raw.send("GET", "/v1/mailbox", &[], vec![]).await;
    response.assert_error(429, "rate_limited");
    assert_eq!(response.headers["retry-after"], "1");
    let err = server.new_client().fetch_mailbox(None).await.unwrap_err();
    assert_eq!(err.code(), Some(ErrorCode::RateLimited));

    // Health checks and the relay callback are not rate limited.
    for _ in 0..10 {
        assert_eq!(raw.send("GET", "/healthz", &[], vec![]).await.status, 200);
        let response = raw
            .send(
                "POST",
                "/internal/relay-auth",
                &[("Authorization", &format!("Bearer {}", common::RELAY_TOKEN))],
                vec![],
            )
            .await;
        assert_eq!(response.status, 200);
    }

    server.clock.advance_ms(60_000);
    raw.send("GET", "/v1/mailbox", &[], vec![])
        .await
        .assert_error(401, "unauthorized");
}

#[tokio::test]
async fn wake_has_its_own_stricter_limit() {
    let server = TestServer::start_with(|c| {
        c.rate_limit.wake_per_minute = 6;
        c.rate_limit.wake_burst = 2;
    })
    .await;
    let (a, b) = pair(&server).await;
    a.wake(b.device_id()).await.unwrap();
    a.wake(b.device_id()).await.unwrap();
    let err = a.wake(b.device_id()).await.unwrap_err();
    assert_eq!(
        (err.status(), err.code()),
        (Some(429), Some(ErrorCode::RateLimited))
    );
    assert_eq!(err.retry_after(), Some(Duration::from_secs(10)));

    // Other request types of the same device are unaffected, as are other senders.
    a.fetch_mailbox(None).await.unwrap();
    b.wake(a.device_id()).await.unwrap();

    server.clock.advance_ms(10_000);
    a.wake(b.device_id()).await.unwrap();
}

// ------------------------------------------------------- real IP behind a proxy

#[tokio::test]
async fn forwarded_header_is_used_only_from_trusted_proxies() {
    // The test client connects from 127.0.0.1, which is configured as the
    // trusted reverse proxy.
    let server = TestServer::start_with(|c| {
        c.server.trusted_proxy_header = "X-Forwarded-For".into();
        c.server.trusted_proxies = vec!["127.0.0.1/32".parse().unwrap()];
        c.rate_limit.ip_per_minute = 60;
        c.rate_limit.ip_burst = 2;
    })
    .await;
    let raw = server.raw();
    let from = |ip: &'static str| {
        let raw = &raw;
        async move {
            raw.send("GET", "/v1/mailbox", &[("X-Forwarded-For", ip)], vec![])
                .await
                .status
        }
    };

    // Each forwarded client address has its own bucket.
    assert_eq!(from("203.0.113.1").await, 401);
    assert_eq!(from("203.0.113.1").await, 401);
    assert_eq!(from("203.0.113.1").await, 429);
    assert_eq!(from("203.0.113.2").await, 401);

    // A forged left-most entry does not help: the right-most untrusted
    // address (what the proxy itself appended) is what counts.
    assert_eq!(from("9.9.9.9, 203.0.113.1").await, 429);

    // IPv6 clients are limited per /64.
    assert_eq!(from("2001:db8:0:1::1").await, 401);
    assert_eq!(from("2001:db8:0:1::2").await, 401);
    assert_eq!(from("2001:db8:0:1:ffff::3").await, 429);
    assert_eq!(from("2001:db8:0:2::1").await, 401);
}

#[tokio::test]
async fn forwarded_header_is_ignored_without_trusted_proxy_configuration() {
    let server = TestServer::start_with(|c| {
        c.rate_limit.ip_per_minute = 60;
        c.rate_limit.ip_burst = 2;
    })
    .await;
    let raw = server.raw();
    // Rotating the header does not create new buckets: all requests count
    // against the real peer address.
    let mut statuses = Vec::new();
    for n in 0..4 {
        let ip = format!("198.51.100.{n}");
        statuses.push(
            raw.send("GET", "/v1/mailbox", &[("X-Forwarded-For", &ip)], vec![])
                .await
                .status,
        );
    }
    assert_eq!(statuses, vec![401, 401, 429, 429]);
}

#[tokio::test]
async fn forwarded_header_from_an_untrusted_peer_is_ignored() {
    // Header handling is on, but 127.0.0.1 (the test client) is not a trusted proxy.
    let server = TestServer::start_with(|c| {
        c.server.trusted_proxy_header = "X-Forwarded-For".into();
        c.server.trusted_proxies = vec!["10.0.0.0/8".parse().unwrap()];
        c.rate_limit.ip_per_minute = 60;
        c.rate_limit.ip_burst = 2;
    })
    .await;
    let raw = server.raw();
    let mut statuses = Vec::new();
    for n in 0..4 {
        let ip = format!("198.51.100.{n}");
        statuses.push(
            raw.send("GET", "/v1/mailbox", &[("X-Forwarded-For", &ip)], vec![])
                .await
                .status,
        );
    }
    assert_eq!(statuses, vec![401, 401, 429, 429]);
}
