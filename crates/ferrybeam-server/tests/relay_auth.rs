//! The access-control callback for `iroh-relay` (`access.http` mode).
//!
//! iroh-relay 1.7.0 sends, for every connecting client, a body-less
//! `POST <access.http.url>` with `X-Iroh-Endpoint-Id: <64 lowercase hex>` (and
//! the same value in the deprecated `X-Iroh-NodeId`), plus
//! `Authorization: Bearer <token>` when a token is configured. It admits the
//! client only for status 200 with the exact body `true`.

mod common;

use common::{register, TestServer, RELAY_TOKEN};
use ferrybeam_api::auth::DeviceKey;

const PATH: &str = "/internal/relay-auth";

fn bearer() -> String {
    format!("Bearer {RELAY_TOKEN}")
}

#[tokio::test]
async fn registered_device_is_admitted_and_unknown_one_is_not() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let client = server.new_client();
    let id = client.device_id().to_hex();
    let auth = bearer();

    // Not registered yet.
    let response = raw
        .send(
            "POST",
            PATH,
            &[("Authorization", &auth), ("X-Iroh-Endpoint-Id", &id)],
            vec![],
        )
        .await;
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"false");

    register(&client, &[], None).await;
    let response = raw
        .send(
            "POST",
            PATH,
            &[("Authorization", &auth), ("X-Iroh-Endpoint-Id", &id)],
            vec![],
        )
        .await;
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"true", "body must be exactly `true`");
    assert!(response.headers["content-type"]
        .to_str()
        .unwrap()
        .starts_with("text/plain"));

    // Exactly what iroh-relay 1.x sends: both header spellings.
    let response = raw
        .send(
            "POST",
            PATH,
            &[
                ("authorization", &auth),
                ("x-iroh-endpoint-id", &id),
                ("x-iroh-nodeid", &id),
            ],
            vec![],
        )
        .await;
    assert_eq!(response.body, b"true");

    // Only the deprecated header (an older relay).
    let response = raw
        .send(
            "POST",
            PATH,
            &[("Authorization", &auth), ("X-Iroh-NodeId", &id)],
            vec![],
        )
        .await;
    assert_eq!(response.body, b"true");

    // After the device unregisters, it is refused again.
    client.delete_device().await.unwrap();
    let response = raw
        .send(
            "POST",
            PATH,
            &[("Authorization", &auth), ("X-Iroh-Endpoint-Id", &id)],
            vec![],
        )
        .await;
    assert_eq!(response.body, b"false");
}

#[tokio::test]
async fn missing_or_malformed_endpoint_id_is_denied() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let client = server.new_client();
    register(&client, &[], None).await;
    let id = client.device_id().to_hex();
    let auth = bearer();

    let response = raw
        .send("POST", PATH, &[("Authorization", &auth)], vec![])
        .await;
    assert_eq!((response.status, response.text().as_str()), (200, "false"));

    let upper = id.to_uppercase();
    for bad in ["", "abc", &id[..62], upper.as_str(), "not hex at all"] {
        let response = raw
            .send(
                "POST",
                PATH,
                &[("Authorization", &auth), ("X-Iroh-Endpoint-Id", bad)],
                vec![],
            )
            .await;
        assert_eq!(
            (response.status, response.text().as_str()),
            (200, "false"),
            "{bad:?}"
        );
    }
}

#[tokio::test]
async fn wrong_or_missing_bearer_token_is_unauthorized() {
    let server = TestServer::start().await;
    let raw = server.raw();
    let client = server.new_client();
    register(&client, &[], None).await;
    let id = client.device_id().to_hex();

    raw.send("POST", PATH, &[("X-Iroh-Endpoint-Id", &id)], vec![])
        .await
        .assert_error(401, "unauthorized");
    for bad in [
        "Bearer wrong-token".to_string(),
        "Bearer ".to_string(),
        format!("Bearer {RELAY_TOKEN}x"),
        format!("Basic {RELAY_TOKEN}"),
        RELAY_TOKEN.to_string(),
    ] {
        let response = raw
            .send(
                "POST",
                PATH,
                &[("Authorization", &bad), ("X-Iroh-Endpoint-Id", &id)],
                vec![],
            )
            .await;
        response.assert_error(401, "unauthorized");
        assert_ne!(response.body, b"true");
    }

    // A device's own request signature is not a substitute for the token.
    let key = DeviceKey::generate();
    server
        .raw()
        .send_signed_now(&key, "POST", PATH, vec![])
        .await
        .assert_error(401, "unauthorized");

    // Only POST.
    raw.send("GET", PATH, &[("Authorization", &bearer())], vec![])
        .await
        .assert_error(405, "bad_request");
}

#[tokio::test]
async fn unset_token_rejects_everything() {
    let server = TestServer::start_with(|c| c.relay.auth_token.clear()).await;
    let raw = server.raw();
    let client = server.new_client();
    register(&client, &[], None).await;
    let id = client.device_id().to_hex();
    for auth in ["Bearer ", "Bearer", "Bearer anything"] {
        raw.send(
            "POST",
            PATH,
            &[("Authorization", auth), ("X-Iroh-Endpoint-Id", &id)],
            vec![],
        )
        .await
        .assert_error(401, "unauthorized");
    }
    raw.send("POST", PATH, &[("X-Iroh-Endpoint-Id", &id)], vec![])
        .await
        .assert_error(401, "unauthorized");
}

#[tokio::test]
async fn separate_internal_listener_hides_the_callback_from_the_public_port() {
    let server = TestServer::start_with(|c| {
        c.server.internal_listen = Some("127.0.0.1:0".parse().unwrap());
    })
    .await;
    let client = server.new_client();
    register(&client, &[], None).await;
    let id = client.device_id().to_hex();
    let auth = bearer();
    let headers = [
        ("Authorization", auth.as_str()),
        ("X-Iroh-Endpoint-Id", id.as_str()),
    ];

    // Public port: the route does not exist, even with the right token.
    server
        .raw()
        .send("POST", PATH, &headers, vec![])
        .await
        .assert_error(404, "not_found");

    // Internal port: works, and offers a health check but none of the device API.
    let internal = common::Raw::new(server.server.internal_url());
    assert_ne!(server.server.internal_url(), server.server.public_url());
    let response = internal.send("POST", PATH, &headers, vec![]).await;
    assert_eq!((response.status, response.text().as_str()), (200, "true"));
    assert_eq!(
        internal.send("GET", "/healthz", &[], vec![]).await.status,
        200
    );
    internal
        .send("GET", "/v1/mailbox", &[], vec![])
        .await
        .assert_error(404, "not_found");
}

#[tokio::test]
async fn relay_connections_count_as_device_activity() {
    let server = TestServer::start_with(|c| c.limits.device_inactive_days = 30).await;
    let raw = server.raw();
    let client = server.new_client();
    register(&client, &[], None).await;
    let id = client.device_id().to_hex();
    let auth = bearer();
    const DAY_MS: u64 = 24 * 60 * 60 * 1000;

    // The device only ever talks to the relay, never to the API again.
    for _ in 0..3 {
        server.clock.advance_ms(20 * DAY_MS);
        let response = raw
            .send(
                "POST",
                PATH,
                &[("Authorization", &auth), ("X-Iroh-Endpoint-Id", &id)],
                vec![],
            )
            .await;
        assert_eq!(response.body, b"true");
        ferrybeam_server::run_cleanup(&server.server.state)
            .await
            .unwrap();
    }
    assert_eq!(server.server.state.db.counts().await.unwrap().0, 1);
}
