//! CORS for the web client: an allowed origin gets preflight answers and
//! CORS headers on `/v1/*`; any other origin, an empty allow-list and
//! `/internal/*` get none.

mod common;

use common::{register, RawResponse, TestServer, RELAY_TOKEN};
use ferrybeam_api::auth::{self, DeviceKey};

const ALLOWED: &str = "https://web.example.com";
const OTHER: &str = "https://evil.example.com";

async fn with_origins(origins: &[&str]) -> TestServer {
    let origins: Vec<String> = origins.iter().map(|o| o.to_string()).collect();
    TestServer::start_with(|c| c.server.cors_allowed_origins = origins).await
}

/// A browser preflight for a signed JSON `PUT /v1/device`.
async fn preflight(server: &TestServer, path: &str, origin: &str) -> RawResponse {
    server
        .raw()
        .send(
            "OPTIONS",
            path,
            &[
                ("Origin", origin),
                ("Access-Control-Request-Method", "PUT"),
                (
                    "Access-Control-Request-Headers",
                    "content-type,x-fb-device,x-fb-nonce,x-fb-signature,x-fb-timestamp",
                ),
            ],
            vec![],
        )
        .await
}

/// A correctly signed `GET /v1/mailbox` sent from `origin`.
async fn signed_get(server: &TestServer, key: &DeviceKey, origin: &str) -> RawResponse {
    let path = "/v1/mailbox";
    let signed = auth::sign_request(
        key,
        "GET",
        path,
        &[],
        auth::unix_time_ms(),
        &auth::random_nonce(),
    );
    let mut headers = signed.pairs().to_vec();
    headers.push(("Origin", origin));
    server.raw().send("GET", path, &headers, vec![]).await
}

fn header<'a>(response: &'a RawResponse, name: &str) -> &'a str {
    response
        .headers
        .get(name)
        .unwrap_or_else(|| panic!("missing {name}: {:?}", response.headers))
        .to_str()
        .unwrap()
}

#[track_caller]
fn assert_no_cors(response: &RawResponse) {
    let cors: Vec<_> = response
        .headers
        .keys()
        .filter(|name| name.as_str().starts_with("access-control-"))
        .collect();
    assert!(cors.is_empty(), "unexpected CORS headers {cors:?}");
}

#[tokio::test]
async fn allowed_origin_gets_preflight_and_headers() {
    let server = with_origins(&[ALLOWED, "http://localhost:5173"]).await;

    let response = preflight(&server, "/v1/device", ALLOWED).await;
    assert_eq!(response.status, 200);
    assert_eq!(header(&response, "access-control-allow-origin"), ALLOWED);
    let methods = header(&response, "access-control-allow-methods");
    for method in ["GET", "PUT", "POST", "DELETE"] {
        assert!(methods.contains(method), "{methods}");
    }
    let allowed_headers = header(&response, "access-control-allow-headers");
    for name in [
        "content-type",
        "x-fb-device",
        "x-fb-timestamp",
        "x-fb-nonce",
        "x-fb-signature",
    ] {
        assert!(allowed_headers.contains(name), "{allowed_headers}");
    }
    assert_eq!(header(&response, "access-control-max-age"), "3600");
    assert!(response
        .headers
        .get("access-control-allow-credentials")
        .is_none());

    // An actual request: success and errors both carry the headers.
    let key = DeviceKey::generate();
    register(&server.client_for(key.clone()), &[], None).await;
    let response = signed_get(&server, &key, ALLOWED).await;
    assert_eq!(response.status, 200, "{}", response.text());
    assert_eq!(header(&response, "access-control-allow-origin"), ALLOWED);
    let exposed = header(&response, "access-control-expose-headers");
    assert!(exposed.contains("x-fb-server-time"), "{exposed}");
    assert!(exposed.contains("retry-after"), "{exposed}");

    let response = server
        .raw()
        .send("GET", "/v1/mailbox", &[("Origin", ALLOWED)], vec![])
        .await;
    response.assert_error(401, "unauthorized");
    assert_eq!(header(&response, "access-control-allow-origin"), ALLOWED);

    // Second origin of the list; no Origin at all = not a CORS request.
    let response = preflight(&server, "/v1/mailbox", "http://localhost:5173").await;
    assert_eq!(
        header(&response, "access-control-allow-origin"),
        "http://localhost:5173"
    );
    let response = server.raw().send("GET", "/v1/mailbox", &[], vec![]).await;
    assert_no_cors(&response);
}

#[tokio::test]
async fn preflights_bypass_rate_limit_and_auth() {
    let server = TestServer::start_with(|c| {
        c.server.cors_allowed_origins = vec![ALLOWED.to_string()];
        c.rate_limit.ip_per_minute = 1;
        c.rate_limit.ip_burst = 2;
    })
    .await;
    let key = DeviceKey::generate();
    register(&server.client_for(key.clone()), &[], None).await; // token 1 of 2

    for _ in 0..5 {
        let response = preflight(&server, "/v1/device", ALLOWED).await;
        assert_eq!(response.status, 200);
    }
    let response = signed_get(&server, &key, ALLOWED).await; // token 2 of 2
    assert_eq!(response.status, 200, "{}", response.text());

    // The limit still applies to real requests, and the page can read the 429.
    let response = signed_get(&server, &key, ALLOWED).await;
    response.assert_error(429, "rate_limited");
    assert_eq!(header(&response, "access-control-allow-origin"), ALLOWED);
    assert!(response.headers.contains_key("retry-after"));
}

#[tokio::test]
async fn unknown_origin_gets_no_cors() {
    let server = with_origins(&[ALLOWED]).await;

    let response = preflight(&server, "/v1/device", OTHER).await;
    assert_eq!(response.status, 405);
    assert_no_cors(&response);

    let key = DeviceKey::generate();
    register(&server.client_for(key.clone()), &[], None).await;
    let response = signed_get(&server, &key, OTHER).await;
    assert_eq!(response.status, 200);
    assert_no_cors(&response);
}

#[tokio::test]
async fn empty_allow_list_changes_nothing() {
    let server = TestServer::start().await;
    assert!(server.server.state.cors.is_none());

    let response = preflight(&server, "/v1/device", ALLOWED).await;
    assert_eq!(response.status, 405);
    assert_no_cors(&response);

    let key = DeviceKey::generate();
    register(&server.client_for(key.clone()), &[], None).await;
    let response = signed_get(&server, &key, ALLOWED).await;
    assert_eq!(response.status, 200);
    assert_no_cors(&response);
}

#[tokio::test]
async fn internal_routes_get_no_cors() {
    // No internal_listen: /internal/* shares the public listener.
    let server = with_origins(&[ALLOWED]).await;
    let path = "/internal/relay-auth";

    let response = preflight(&server, path, ALLOWED).await;
    assert_no_cors(&response);

    let auth = format!("Bearer {RELAY_TOKEN}");
    let id = DeviceKey::generate().device_id().to_hex();
    let response = server
        .raw()
        .send(
            "POST",
            path,
            &[
                ("Origin", ALLOWED),
                ("Authorization", &auth),
                ("X-Iroh-Endpoint-Id", &id),
            ],
            vec![],
        )
        .await;
    assert_eq!(response.status, 200);
    assert_no_cors(&response);

    // /healthz is not part of the device API either.
    let response = server
        .raw()
        .send("GET", "/healthz", &[("Origin", ALLOWED)], vec![])
        .await;
    assert_no_cors(&response);
}
