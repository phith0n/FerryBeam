# Server HTTP API

This is the reference for the HTTP API of `ferrybeam-server`, the official FerryBeam server. It is written for
anyone implementing a client or checking the server's behaviour: request signing, every endpoint with its body,
responses and errors, plans, push delivery, the relay admission callback, quotas and rate limits, and the Rust client
in the `ferrybeam-api` crate. How to run the server is in [deployment.md](../operations/deployment.md); how the
core library uses the server (when it registers, what it puts in envelopes) is in
[messaging.md](../architecture/messaging.md) and [core-api.md](core-api.md).

## Overview

The server is a lightweight intermediary. It never carries files. It does five things:

- keeps a **registration** per device: its platform, an optional push token, and the devices allowed to deliver
  to it (the other members of its circle);
- stores small **envelopes** for devices that are offline, in a per-device **mailbox**. An envelope is opaque,
  end-to-end encrypted bytes; the server stores, counts and returns it but never parses or logs it. The envelope
  format is described in [protocol.md](../architecture/protocol.md);
- sends **push** messages (FCM for Android, APNs for iOS) when an envelope arrives or when another device asks to
  **wake** a device;
- answers the admission callback of the official relay (`iroh-relay`), so that only registered devices can use it;
- keeps **plans**: which devices have FerryBeam Plus, and until when (see [Plans](#plans)).

Terms used below:

| Term | Meaning |
|---|---|
| device | One installation of FerryBeam (app or CLI). |
| device ID | The device's Ed25519 public key, 32 bytes; the same bytes as its iroh `EndpointId`. Its text form is always exactly 64 lowercase hex characters; uppercase or other lengths are rejected. |
| circle | The set of one person's devices. |
| allow list | The devices a registration lets deliver envelopes to it and wake it. |

The contract (types, error codes, default limits, signing) lives in `crates/ferrybeam-api`, which has no iroh
dependency. All base64 in the API is the standard alphabet with `=` padding (RFC 4648 §4). Unknown JSON fields in
requests are ignored.

## Authentication

Every `/v1/*` request carries four headers. `GET /healthz` and `POST /internal/relay-auth` do not.

| Header | Content | Accepted form |
|---|---|---|
| `X-FB-Device` | The device ID | exactly 64 lowercase hex characters |
| `X-FB-Timestamp` | Unix time in milliseconds | decimal, no sign, no leading zeros (`0` itself is allowed), at most 20 digits |
| `X-FB-Nonce` | 16 random bytes | exactly 32 lowercase hex characters |
| `X-FB-Signature` | Ed25519 signature | 128 hex characters, either case |

### Signing input

```text
FB1\n<METHOD>\n<path with query>\n<timestamp>\n<nonce>\n<hex(sha256(body))>
```

- UTF-8, fields separated by a single `\n`, no trailing newline.
- `METHOD` is the HTTP method in ASCII upper case.
- The path is the request target exactly as sent on the request line, starting with `/` and including `?query`
  when there is one (for example `/v1/mailbox?limit=50`). Neither side normalises it. A reverse proxy in front of
  the server must therefore not rewrite paths, and a client's server address must be an origin
  (`https://host[:port]`) without a path.
- The timestamp and nonce are the header values verbatim.
- The last field is the SHA-256 of the raw request body as 64 lowercase hex characters. An empty body hashes to
  `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855`.
- The signature is plain Ed25519 (RFC 8032, no prehash, no context) over those bytes. The server verifies with
  `verify_strict`, which also rejects small-order keys and non-canonical signatures.

The signature does not cover the host name.

### Server checks

The server runs the cheapest checks first:

| Step | Check | Failure |
|---|---|---|
| 1 | Per-IP rate limit | `429 rate_limited` |
| 2 | Header syntax; timestamp within ±5 minutes of server time (boundary inclusive) | `401 unauthorized` |
| 3 | Body size (declared `Content-Length`, then actual bytes) | `413 too_large` |
| 4 | Signature | `401 unauthorized` |
| 5 | Per-device rate limit | `429 rate_limited` |
| 6 | Nonce not used before by this device | `401 unauthorized` (`nonce was already used`) |

Nonces are stored in the database until the request timestamp plus the window plus one second, so a replay is
rejected across server restarts too. A request rejected at steps 1–5 does not consume its nonce: the same signed
request can be re-sent unchanged after a `429`. The `401` message names the failing check; it contains nothing
secret.

Every response, success or error, carries `X-FB-Server-Time: <Unix ms>`. A client whose clock is off by more than
the window gets `401` and can correct itself from this header; the `ferrybeam-api` client does so automatically.

### Browser clients (CORS)

The web client calls the API from a page, so the browser enforces CORS. The server answers CORS only for the
origins listed in `server.cors_allowed_origins` (the official stack allows `https://web.ferrybeam.com`); with an
empty list it sends no CORS headers at all. For a request to `/v1/*` whose `Origin` header is in the list:

- A preflight (`OPTIONS`) is answered directly with `200` and no body. It is not rate limited, not authenticated
  and not counted against any limit. The answer carries:

  | Header | Value |
  |---|---|
  | `Access-Control-Allow-Origin` | the request's origin |
  | `Access-Control-Allow-Methods` | `GET,PUT,POST,DELETE` |
  | `Access-Control-Allow-Headers` | `content-type,x-fb-device,x-fb-timestamp,x-fb-nonce,x-fb-signature` |
  | `Access-Control-Max-Age` | `3600` |

- Every other response, success or error (including `401`, `429` and `408`), carries
  `Access-Control-Allow-Origin: <origin>` and `Access-Control-Expose-Headers: x-fb-server-time,retry-after`, so
  that the page can read the server time and the rate-limit back-off.
- Both carry `Vary: origin,access-control-request-method,access-control-request-headers`.

Credentials are never allowed (`Access-Control-Allow-Credentials` is not sent): authentication is the request
signature, not cookies. Requests from any other origin, requests without `Origin`, `/healthz` and `/internal/*`
get no CORS headers; a preflight from another origin is handled like any `OPTIONS` request (`405`). CORS only
controls what a browser lets a page read; every request is still authenticated by its signature.

### Test vectors

These are fixed in the tests of `crates/ferrybeam-api/src/auth.rs`. The key is RFC 8032 §7.1 TEST 1.

```text
secret seed      9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60
X-FB-Device      d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a
other device     3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c   (RFC 8032 TEST 2 public key)
```

**Vector 1: GET with a query, empty body**

```text
method       GET
path         /v1/mailbox?limit=50
timestamp    1767225600000            (2026-01-01T00:00:00Z)
nonce        000102030405060708090a0b0c0d0e0f
body         (empty)
input        FB1\nGET\n/v1/mailbox?limit=50\n1767225600000\n000102030405060708090a0b0c0d0e0f\ne3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855
signature    5185920828832b69f51d74b39dbe2bdf742bb5c66dcf1bcf2b2aefb3f5bf4a254f2a42ef045b9d03829c5722f78e558d9f0c3a349520a624132d2ceb50843703
```

**Vector 2: POST with a binary body**

```text
method       POST
path         /v1/mailbox/3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c
timestamp    1767225600001
nonce        ffffffffffffffffffffffffffffffff
body         the 15 ASCII bytes "hello ferrybeam"
body sha256  a661de90916e0e6f3ea67bd3a6e5e0aaa1e3f4d00dbb254802216430d75752ba
signature    349a08ce637b63ed21256acd6de7e0212c41971db392bf8fa2b0b127b88268c295bde68f785446daed846a4ab11217962f22b4f3c3d075f2310656b9add9bb07
```

**Vector 3: PUT with a JSON body**

```text
method       PUT
path         /v1/device
timestamp    1767225600002
nonce        a0a1a2a3a4a5a6a7a8a9aaabacadaeaf
body         {"platform":"cli","push":null,"allow":["3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"]}
body sha256  bbfc5f2f8421b0a374af11160f6f78f73e013dab7ceb5cb9eb7acb67b9b207a0
signature    b189e0f5ea0ae5a2cf2affb9b569e14280d787abcffb589b3144c3c1e078fc8ff62959b99400e1780ab99a2aa4eee431e5ac86720775c14e6cc6d3f9e0735402
```

## Errors

Every error is a JSON envelope:

```json
{"error": {"code": "mailbox_full", "message": "recipient's mailbox is full"}}
```

Match on `code`; `message` is for humans and may change.

| `code` | Status | When |
|---|---|---|
| `unauthorized` | 401 | Authentication failed (see above); wrong or missing bearer token on the relay callback |
| `forbidden` | 403 | Sender not in the recipient's allow list; registration refused because the server has reached `limits.max_devices` |
| `not_found` | 404 | Recipient not registered; caller not registered (mailbox read and ack, redeeming a code); unknown path |
| `invalid_code` | 404 | The activation code is unknown, past its redeem-by date, used up, or was used for the caller's plan, which has ended; the answer does not say which |
| `too_large` | 413 | Envelope above the envelope limit; any other body above 64 KiB |
| `mailbox_full` | 409 | Storing the envelope would push the recipient's mailbox above its size limit |
| `rate_limited` | 429 | Per-IP, per-device, wake or redeem rate limit; carries `Retry-After: <seconds>` |
| `bad_request` | 400 | Malformed JSON, malformed recipient ID, invalid field value, empty envelope. Also used with status 405 (method not allowed) and 408 (request took longer than 30 seconds) |
| `internal` | 500 | Server fault; the cause is logged, the client sees a generic message |

A client that receives a code it does not know should treat it as an unknown error (the Rust crate maps it to
`ErrorCode::Unknown`).

## Endpoints

| Method and path | Auth | Success |
|---|---|---|
| `GET /healthz` | none | `200 {"status":"ok"}` |
| `PUT /v1/device` | signed | `200 {"created": bool, "limits": {...}, "plan": {...}}` |
| `DELETE /v1/device` | signed | `204`, no body |
| `POST /v1/mailbox/{recipient}` | signed | `201 {"id": n}` |
| `GET /v1/mailbox?limit=N` | signed | `200 {"messages": [...], "more": bool, "plan_expires_at_ms": n}` |
| `POST /v1/mailbox/ack` | signed | `200 {"deleted": n}` |
| `POST /v1/wake/{recipient}` | signed | `202 {"queued": bool}` |
| `POST /v1/plan/redeem` | signed | `200 {"plan": {...}}` |
| `POST /internal/relay-auth` | bearer token | `200`, body `true` or `false` |

### `GET /healthz`

No authentication, no rate limit. Returns `200 {"status":"ok"}` when the database answers, otherwise
`503 {"status":"unavailable"}`.

### `PUT /v1/device`

Creates or replaces the caller's registration.

```json
{
  "platform": "android",
  "push": {"provider": "fcm", "token": "<FCM registration token>"},
  "allow": ["<device ID>", "..."],
  "removed": ["<device ID>", "..."],
  "left": false
}
```

- **The request replaces the whole registration.** Send the complete state every time. `push: null` (or an absent
  `push`) clears a stored token; `allow` replaces the previous list.
- `platform`: the server only stores it. Any 1–32 characters of `a-z 0-9 _ -` are accepted; the clients send
  `windows`, `android`, `linux`, `macos`, `ios`, `web` or `cli`.
- `push.provider`: `fcm`, `apns` (APNs production: App Store and TestFlight builds) or `apns-sandbox` (APNs
  development: builds signed with a development profile). Any other value is a JSON error (`400`).
- `push.token`: 1–4096 bytes, no whitespace or control characters. For APNs it must be hex (the device token).
- `push.topic`: required for APNs and ignored for FCM. It is the app's bundle identifier, 1–255 characters of
  letters, digits, `.` and `-`. The server only pushes to topics in its `push.apns.bundle_ids` list.
- `allow`: device IDs allowed to deliver to and wake this device, normally the other members of the circle.
  Duplicates are removed and the caller's own ID is dropped; after that the list may hold at most
  `max_allow_entries` (default 64) IDs, otherwise `400`.
- `removed` (optional): devices the caller knows were removed from its circle. They stop being covered by the caller's
  [plan](#plans); it has no other effect. At most 512 IDs, otherwise `400`.
- `left` (optional): `true` when the caller itself left its circle or was removed from it. It gives up its place in the
  plan it has, and `removed` is ignored. A client sends it once: sent again later, it would end a plan the device got
  in the meantime.

Response `200`:

```json
{
  "created": true,
  "limits": {
    "max_envelope_bytes": 16384,
    "max_mailbox_bytes": 1048576,
    "mailbox_ttl_secs": 604800,
    "max_allow_entries": 64
  },
  "plan": {
    "expires_at_ms": 1798761600000,
    "relay_file_cap_bytes": 1073741824
  }
}
```

`created` is `true` when the device was not registered before. `limits` are the server's effective quotas.

`plan` is absent when no running [plan](#plans) covers the device. `expires_at_ms` is when the plan ends.
`relay_file_cap_bytes` is the largest file the device sends or receives over the official relay; it is absent when the
server sets none, and the app's built-in cap applies.

Errors: `400` (field values), `403` when the server holds `limits.max_devices` registrations and this is a new
device (existing devices can always update).

### `DELETE /v1/device`

Removes the caller's registration together with its allow list and mailbox. Returns `204` whether or not the
device was registered.

### `POST /v1/mailbox/{recipient}`

Stores one envelope for `recipient`. The body is the raw envelope bytes (the Rust client sends
`Content-Type: application/octet-stream`; the server does not look at the content type).

- `recipient` must be 64 lowercase hex characters, otherwise `400`.
- Checks, in order: envelope not empty (`400`), envelope at most `max_envelope_bytes` (`413`), recipient
  registered (`404`), caller in the recipient's allow list (`403`), mailbox total after storing at most
  `max_mailbox_bytes` (`409`). Exactly the limit is accepted. Only envelope bytes count, and expired envelopes do
  not count.
- The sender does not have to be registered itself; being in the recipient's allow list is enough.
- Response `201 {"id": 42}`. IDs are assigned by the server, grow monotonically across the whole server and are
  never reused.
- If the recipient has a push token, a `mail` push is queued (see [Push](#push-and-wake)). A push failure never
  affects the response.

### `GET /v1/mailbox?limit=N`

Returns the caller's unexpired envelopes in ascending `id` order. Reading does not delete.

```json
{
  "messages": [
    {"id": 42, "sender": "<device ID>", "received_at_ms": 1767225600000, "payload_b64": "<envelope, base64>"}
  ],
  "more": false,
  "plan_expires_at_ms": 1798761600000
}
```

- `limit` defaults to 100; larger values are clamped to 500. `0`, negative or non-numeric values give `400`.
  Other query parameters are ignored.
- `more` is `true` when envelopes remain after this page.
- `plan_expires_at_ms` is when the caller's [plan](#plans) ends, `0` without a running plan. A device that knows
  something else registers again to get the `plan` object.
- `404` when the caller is not registered. A client should then register again (this happens, for example, when
  the server's database was lost or the device was removed for inactivity).

### `POST /v1/mailbox/ack`

```json
{"up_to_id": 42}
```

Deletes every envelope in the caller's mailbox with `id <= up_to_id`. Idempotent; `up_to_id` may be larger than any
existing ID. Response `200 {"deleted": 3}`. `404` when the caller is not registered.

The intended read loop is: fetch a page, process and persist it, ack the last ID, repeat while `more` is `true`.

### `POST /v1/wake/{recipient}`

Asks the server to send `recipient` a `wake` push so that it comes online and connects. Nothing is stored.

- Same `400` / `404` / `403` checks as a delivery.
- Has its own, stricter rate limit per sending device (default 6 per minute, burst 6).
- Response `202 {"queued": true|false}`. `true` means the recipient has a push token, the server has credentials for
  that token's push service, and the push was queued. `false` means there is nothing to wake it with. Delivery is
  never guaranteed either way.

### `POST /v1/plan/redeem`

```json
{"code": "ABCDE-FGHJK-MNPQR"}
```

Applies an activation code to the caller's [plan](#plans), or starts one. Case, spaces and dashes in the code do not
matter, `I` and `L` count as `1`, and `O` counts as `0`.

- Response `200 {"plan": {...}}`: the caller's plan afterwards, in the same form as in the registration response.
- A code that was already used for the caller's plan gets the same `200` again while the plan runs, and adds nothing: a
  client whose answer got lost can simply repeat the request.
- `404 invalid_code` when the code cannot be used; nothing changes then. `404 not_found` when the caller is not
  registered.
- Has its own rate limit per device (default 1 per minute, burst 5). Every attempt counts.

### `POST /internal/relay-auth`

The admission callback of `iroh-relay` (its `access.http` mode). Not for clients. The relay calls it for
every connecting client, and again for each connected one at an interval set at deployment, as a POST without body,
with:

- `Authorization: Bearer <token>`: the shared secret, the server's `relay.auth_token`;
- `X-Iroh-Endpoint-Id: <64 lowercase hex>`: the connecting endpoint, which is the device ID. The relay also sends
  the same value in the deprecated header `X-Iroh-NodeId`; the server reads it when the new header is absent.

Server behaviour:

- Missing or wrong bearer token: `401` with the error envelope. When `relay.auth_token` is empty every call gets
  `401`, so the relay admits nobody.
- Valid token: `200`, `Content-Type: text/plain`, body `true` if the device is registered, `false` if it is not or
  the endpoint header is missing or malformed. A database error gives `500` (still a refusal, but visible as a
  fault).
- For a registered device covered by a [plan](#plans), the answer also carries the speed at which the relay should read
  from this client: `X-FB-Relay-Rx-Rate` (bytes per second) and `X-FB-Relay-Rx-Burst` (bytes). Each is left out when
  its value in the server's `[plan]` configuration is 0; without a rate there is no burst either. A relay that does
  not know the headers ignores them.
- A successful check counts as activity for the device (see `device_inactive_days` below).
- The token comparison is constant-time. The callback is not rate limited.
- When `server.internal_listen` is set, `/internal/*` is served only on that listener and the public listener
  answers `404` for it.

The relay admits a client only on status 200 with the exact body `true`; anything else, including a failed
request, is a refusal. It does not cache the answer. When it asks again about a connected client, status 200 with
another body ends the connection, and without a usable answer (a failed request or another status) the connection stays
as it is. Consequences for clients:

- A device must register (`PUT /v1/device`) before it connects to the official relay.
- While the server is unreachable, the relay refuses all new connections; established ones stay.
- An established relay connection ends when its device is no longer admitted: the relay disconnects it the next time it
  asks.
- A plan that starts or ends changes the speed of an established connection the next time the relay asks.

## Plans

A plan (FerryBeam Plus) gives the devices it covers a higher speed on the official relay and a higher file size limit
there. There are no accounts: a plan covers a group of devices. Two devices **belong together** when each has the other
in its `allow` list.

- A plan starts on the device that redeems an activation code, or that the operator grants one.
- **Joining.** When a device registers, redeems a code or is granted days, it and the devices that belong with it join
  the running plan of that device, or of a device that belongs with it. A device already covered by a running plan
  stays in its own.
- **Limit.** A plan covers at most 65 devices. A device beyond that is not covered; it joins at a later registration
  once there is room.
- **Leaving.** A device stops being covered only when it is reported: a device of the same plan names it in `removed`,
  or it registers with `left`. The `allow` lists alone never take coverage away. A reported device joins again when it
  and a covered device list each other, so one that a member still lists comes back until that member reports it too.
- Unregistering a device, or its removal for inactivity, does not by itself end its coverage.
- A code or a grant adds its days to the plan. A plan that has ended starts again from now with that device alone, and
  the devices that belong with it join again. A code can be used for a set number of
  different plans, once for each, and may have a last date for redeeming it.

A device learns about a change from its next registration or mailbox read. The operator creates codes and grants
or revokes plans with the commands of the `ferrybeam-server` binary.

## Push and wake

The server queues pushes and sends them in the background (queue 1024, 16 at a time by default). Request handling
never waits for FCM or APNs. When the queue is full the push is dropped and a warning is logged; the envelope stays
in the mailbox and the device will see it on its next read.

Two kinds of push exist, with the same data in both services:

```json
{"t": "mail" | "wake", "from": "<sender device ID>", "p": "<envelope, base64>"}
```

- `mail` is sent when an envelope is stored. `p` is present only when the base64 text is at most 3000 characters,
  i.e. the envelope is at most 2250 bytes; otherwise the receiver must read its mailbox.
- `wake` is sent for `POST /v1/wake/{recipient}`; it never has `p`.

The Rust type `ferrybeam_api::types::PushPayload` parses this shape; the receiving app can JSON-encode the FCM data
map, or the top-level fields of the APNs payload, and deserialize it.

### FCM (Android)

- Credentials: a Google service account JSON. The server signs an RS256 JWT (scope
  `https://www.googleapis.com/auth/firebase.messaging`, audience = the file's `token_uri`, lifetime 3600 s),
  exchanges it for an OAuth2 access token (cached until two minutes before it expires) and calls
  `POST https://fcm.googleapis.com/v1/projects/{project_id}/messages:send`.
- Message: a data message (all values are strings) with high priority:

  ```json
  {"message": {"token": "<token>",
               "data": {"t": "mail", "from": "<device ID>", "p": "<base64>"},
               "android": {"priority": "HIGH", "ttl": "86400s"}}}
  ```

  TTL: `mail` 86400 s, `wake` 300 s (configurable).

### APNs (iOS)

- Credentials: an APNs authentication key (`AuthKey_<Key ID>.p8`, P-256). The server signs an ES256 JWT
  (`{"alg":"ES256","kid":<Key ID>}` / `{"iss":<Team ID>,"iat":<now>}`) and reuses it for 50 minutes.
- Request: HTTP/2 only, `POST {host}/3/device/<device token>` with `authorization: bearer <jwt>`,
  `apns-topic: <bundle id>`, `apns-push-type`, `apns-priority` and `apns-expiration` (now + TTL). The host follows
  the registered provider: `apns` goes to `https://api.push.apple.com`, `apns-sandbox` to
  `https://api.sandbox.push.apple.com`. One key works for both.
- Payloads:

  ```json
  mail  (apns-push-type alert, priority 10, TTL 86400 s):
  {"aps": {"alert": {"loc-key": "notify.hidden"}, "mutable-content": 1, "category": "app.ferrybeam.item"},
   "t": "mail", "from": "<device ID>", "p": "<base64>"}

  wake  (apns-push-type background, priority 5, TTL 300 s):
  {"aps": {"content-available": 1}, "t": "wake", "from": "<device ID>"}
  ```

  `mutable-content` lets the app's notification service extension decrypt the embedded envelope and show the
  sender and text. The alert itself only names a localized string of the app ("New item"), shown when the
  extension cannot do better. If a payload would exceed 4096 bytes, `p` is dropped.

### Failures and token cleanup

| Service | Clears the stored token | Retried (up to 3 attempts) | Dropped without retry |
|---|---|---|---|
| FCM | error code `UNREGISTERED` or `SENDER_ID_MISMATCH` | network errors, 429, 5xx; 401 after fetching a new access token | everything else, including a bare 404 |
| APNs | `410`, `400 BadDeviceToken` | network errors, 429, 5xx; `403 ExpiredProviderToken` after making a new JWT | everything else, including other 403s and `DeviceTokenNotForTopic` |

A token is cleared only if the database still holds that same token (the device may have registered a new one in
the meantime). Errors that could be caused by the server's own misconfiguration never clear tokens.

Without credentials for a service, pushes for it are only logged; everything else works.

## Quotas and rate limits

All values are server defaults and configurable (see [deployment.md](../operations/deployment.md#server-configuration)).
Clients learn the first four from the registration response.

| Item | Default |
|---|---|
| Envelope size | 16384 bytes |
| Mailbox size per device | 1048576 bytes |
| Envelope lifetime | 7 days (expired envelopes are no longer returned; physically deleted every 10 minutes) |
| Allow list | 64 devices |
| Registered devices | unlimited (the official deployment sets a limit) |
| Inactive devices | unregistered after 180 days without an authenticated request or relay admission |
| Mailbox page | 100 by default, 500 at most |
| JSON request body | 64 KiB |
| Request duration | 30 s including reading the body (`408`) |
| Timestamp window | ±300 s |
| Per IP (IPv6 per /64), `/v1/*` only | 600 per minute, burst 300 |
| Per device | 300 per minute, burst 150 |
| Wake, per sending device | 6 per minute, burst 6 |
| Attempts to redeem a code, per device | 1 per minute, burst 5 |

Rate limits are in-memory token buckets and reset when the server restarts. The relay itself limits each
connection to 128 KiB/s, or to the speed of the device's plan; see
[deployment.md](../operations/deployment.md#relay-configuration).

## The `ferrybeam-api` Rust client

`ferrybeam-api` with the `client` feature provides `client::Client`, a typed async client built on reqwest and
rustls (ring provider, bundled Mozilla roots, so it needs no platform certificate integration and works unchanged on
Android). The core library uses it; a crate depending on it adds:

```toml
ferrybeam-api = { path = "../ferrybeam-api", features = ["client"] }
```

A signer is either `auth::DeviceKey` (the 32-byte Ed25519 seed, the same bytes as an iroh `SecretKey`) or any type
implementing `auth::RequestSigner` (`device_id()` and `sign(message) -> [u8; 64]`), so the secret key need not be
handed over.

| Method | Endpoint | Returns |
|---|---|---|
| `Client::new(base_url, signer)`, `Client::builder(base_url, signer)` | | builder options: `timeout` (15 s), `connect_timeout` (8 s), `http_client(reqwest::Client)`, `auto_clock_sync(bool)` (on) |
| `health()` | `GET /healthz` | `()` |
| `register_device(&RegisterDeviceRequest)` | `PUT /v1/device` | `RegisterDeviceResponse { created, limits, plan }` |
| `delete_device()` | `DELETE /v1/device` | `()` |
| `post_envelope(recipient, bytes)` | `POST /v1/mailbox/{recipient}` | envelope ID (`u64`) |
| `fetch_mailbox(Option<u32>)` | `GET /v1/mailbox` | `MailboxPage { messages, more, plan_expires_at_ms }`; `MailboxMessage::payload()` decodes |
| `ack_mailbox(up_to_id)` | `POST /v1/mailbox/ack` | `AckResponse { deleted }` |
| `wake(recipient)` | `POST /v1/wake/{recipient}` | `WakeResponse { queued }` |
| `redeem_code(code)` | `POST /v1/plan/redeem` | `RedeemResponse { plan }` |
| `device_id()`, `base_url()`, `clock_offset_ms()` | | |

- `base_url` must be an origin without a path. Redirects are not followed, because a redirected request would
  carry a signature for another path.
- `Client` is cheap to clone. Each call is one HTTP request with a timeout. The only automatic retry is one re-send
  after a `401` that coincided with a clock correction (the client applies the offset from `X-FB-Server-Time` when
  it differs from local time by more than 30 seconds).
- `ClientError` is `Api { status, code, message, retry_after }`, `Transport`, `InvalidBaseUrl` or
  `UnexpectedResponse`. `code()` gives the `ErrorCode` (`Unknown` when the body was not a FerryBeam error envelope,
  such as a proxy's error page), `retry_after()` the `Retry-After` value, and `is_retryable()` is `true` for
  transport errors, `rate_limited` and 5xx. `mailbox_full`, `forbidden`, `not_found`, `invalid_code`, `too_large`,
  `bad_request` and `unauthorized` are not worth retrying unchanged.
- The crate also exports `paths` (path builders, so the signed path and the requested path cannot differ),
  `limits` (the default quotas) and the `auth` functions (`signing_input`, `sign_request`, `verify_request`) for
  other implementations and tests.
- Runnable examples: `crates/ferrybeam-api/examples/walkthrough.rs` (every endpoint and error against a running
  server) and `examples/register.rs` (register and unregister one device).
