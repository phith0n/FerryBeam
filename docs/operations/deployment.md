# Deploying the official services

This guide is for operators who run the FerryBeam services: the official deployment, or a private one. It covers the
architecture of the Docker Compose stack in `deploy/`, a step-by-step deployment on a fresh cloud host, every
configuration key of `ferrybeam-server` and the `iroh-relay` keys the stack uses, the secrets an operator supplies,
day-to-day operations, troubleshooting, a local development stack, and the abuse surface. The HTTP API itself is
documented in [server-api.md](../reference/server-api.md).

## What runs

FerryBeam works without any server on a local network. Across networks it relies on two services:

- **relay** (`iroh-relay` with a small patch): forwards end-to-end encrypted QUIC traffic between devices that
  cannot reach each other directly, at a limited speed per connection, and helps devices learn their public address
  for hole punching (QUIC address discovery). Only devices registered with the server are admitted.
- **server** (`ferrybeam-server`): device registrations, the text mailbox for offline devices (encrypted envelopes of
  at most 16 KiB, never files), push and wake through FCM and APNs, and the relay's admission callback.

The server is a lightweight intermediary by design: no file ever passes through it or is stored on it, and the relay
only ever sees ciphertext.

The web version, a FerryBeam device that runs in the browser and reaches other devices only through the relay
([web.md](../development/web.md)), is static files and is not part of this stack: it is hosted on Cloudflare
([The web version](#the-web-version)).

Released apps use the official deployment unless the user sets another server and relay in the app's connection
settings. The defaults are the constants `OFFICIAL_SERVER = "https://api.ferrybeam.com"` and
`OFFICIAL_RELAY = "https://relay.ferrybeam.com"` in `crates/ferrybeam-core/src/config.rs`. A private deployment
needs both URLs set on each device (see [core-api.md](../reference/core-api.md) and [cli.md](../reference/cli.md)).

## Architecture of the stack

`deploy/docker-compose.yml` runs four containers on one host with one public IPv4 address. Two host names share
TCP 443: the relay and the API.

```mermaid
flowchart LR
    I((Internet))
    subgraph host["compose network ferrybeam, 172.30.0.0/24"]
        E["edge<br/>nginx, layer 4<br/>172.30.0.10"]
        H["127.0.0.1:7443<br/>(strips PROXY header)"]
        C["api-tls<br/>Caddy<br/>172.30.0.11"]
        R["relay<br/>iroh-relay"]
        S["server<br/>ferrybeam-server<br/>:8080 public, :8081 internal"]
    end
    I -- "TCP 443" --> E
    E -- "SNI = API host:<br/>PROXY + raw TLS" --> C
    E -- "SNI = relay host:<br/>PROXY + raw TLS" --> H
    H -- "raw TLS" --> R
    C -- "HTTP, X-Forwarded-For" --> S
    I -- "TCP 80 /generate_204" --> R
    I -- "UDP 7842 QUIC address discovery" --> R
    R -- "POST /internal/relay-auth" --> S
```

| Service | Image | Role |
|---|---|---|
| `edge` | `nginx:1.30.6-alpine` | Owns TCP 443. Reads only the TLS ClientHello's SNI and passes the still-encrypted stream on. Adds a PROXY protocol header so the next hop learns the client address. Unknown SNI (or none) goes to `127.0.0.1:7445`, where nothing listens by default, so the connection is closed. Logs one line per TCP connection with the real client address. |
| `api-tls` | `caddy:2.11.9-alpine` | Terminates TLS for the API host name, gets its certificate from Let's Encrypt with TLS-ALPN-01 (HTTP-01 is disabled because port 80 belongs to the relay), and proxies to `server:8080`. Accepts PROXY headers only from the edge's address and sets `X-Forwarded-For` to the real client address, replacing anything the client sent. Paths are passed through unchanged, as request signing requires. |
| `relay` | `ferrybeam-relay:local`, built from `deploy/relay/Dockerfile` (iroh-relay 1.7.0, pinned) | Terminates its own TLS on 443 (certificate via Let's Encrypt TLS-ALPN-01, through the edge). Serves the captive-portal probe `http://<relay host>/generate_204` on TCP 80 and QUIC address discovery on UDP 7842. Asks the server about every connecting client. Metrics on 9090, not published. |
| `server` | `ferrybeam-server:local`, built from `deploy/Dockerfile` | Public listener 8080 (reached only through Caddy), internal listener 8081 for the relay callback (never published). SQLite database in the `server-data` volume. |

The relay does not understand the PROXY protocol, so relay traffic makes one extra hop inside the edge that strips
the header. As a result the relay logs show the edge as every client's address; the edge log is the place to find
the real source of a relay connection.

Published ports:

| Port | Service | Purpose |
|---|---|---|
| TCP 443 | edge | Relay and API, split by SNI |
| TCP 80 | relay | Captive-portal probe used by iroh clients |
| UDP 7842 | relay | QUIC address discovery; without it more traffic stays on the rate-limited relay |

Only one direction of internal traffic exists: relay to server, over plain HTTP inside the compose network. The
server's only outbound connections are to the push services on TCP 443: `oauth2.googleapis.com`,
`fcm.googleapis.com`, `api.push.apple.com`, `api.sandbox.push.apple.com`.

Files in `deploy/`:

| File | Purpose |
|---|---|
| `docker-compose.yml` | The production stack described above |
| `.env.example` | Template of the only file the operator fills in (copied to `.env`, git-ignored) |
| `Dockerfile` | Multi-stage build of `ferrybeam-server`; runtime image `gcr.io/distroless/cc-debian13:nonroot` (uid 65532, no shell) with a built-in health check |
| `edge/nginx.conf`, `edge/edge.conf.stream-template` | SNI routing; the template is filled from `.env` by the nginx image's entrypoint |
| `edge/custom.conf` | Empty extension point for sharing port 443 with other services |
| `caddy/Caddyfile` | TLS and reverse proxy for the API host name |
| `web-cloudflare/` | Not part of the stack: the release workflow's files for hosting the web version on Cloudflare |
| `relay/iroh-relay.toml.template` | Relay configuration; `${NAME}` placeholders are filled from `.env` |
| `relay/Dockerfile`, `relay/iroh-relay-1.7.0-client-rate.patch` | Relay image: the crates.io release of `iroh-relay` plus the patch for per-client limits |
| `relay/entrypoint.sh`, `relay/healthcheck.sh` | Render, validate and start the relay; its health check |
| `dev/` | Plain-HTTP stack for a developer machine |
| `secrets/` | Created by the operator, git-ignored: push credentials, mounted read-only at `/secrets` |

## Prerequisites

- A Linux host with a public IPv4 address. 2 cores and 2 GB of RAM are enough.
- Docker 24 or later with the compose plugin.
- The clock synchronised by NTP. Requests whose timestamp differs from server time by more than 5 minutes are
  rejected, so a drifting server clock rejects every client.
- Two DNS names pointing at the host (A records only), for example `relay.example.com` and `api.example.com`.
- An e-mail address for Let's Encrypt.

## Deploy on a fresh host

1. **DNS.** Create A records for the two host names pointing at the host. Do not create AAAA records: Docker does not
   route IPv6 by default, so IPv6 clients would appear with the bridge address, share one rate-limit bucket, and
   break the relay's address discovery. With Cloudflare, set the records to "DNS only" (no proxying).
2. **Firewall.** Allow inbound TCP 80, TCP 443 and UDP 7842, plus SSH. Use the cloud provider's security group:
   ports published by Docker bypass host firewalls such as `ufw`.
3. **Copy the files.** The build needs the workspace manifests and all crates. From an up-to-date checkout of `main`
   (`git pull` first: an archive of an older checkout silently puts older deploy files on the host):

   ```sh
   git archive --format=tar HEAD Cargo.toml Cargo.lock .dockerignore crates deploy \
     | ssh <host> 'mkdir -p /opt/ferrybeam && cd /opt/ferrybeam && tar -xf -'
   ```

   A `git clone` on the host works as well.
4. **Fill in `.env`.**

   ```sh
   cd /opt/ferrybeam/deploy
   cp .env.example .env && chmod 600 .env
   openssl rand -hex 32        # paste as RELAY_AUTH_TOKEN
   vi .env                     # RELAY_HOSTNAME, API_HOSTNAME, ACME_CONTACT, MAX_DEVICES
   ```

   For the first start, set `RELAY_PROD_TLS=false` so the relay gets an untrusted staging certificate while you
   check the setup; switch to production afterwards (see [Operations](#operations)). Do not upload a `.env` edited
   on Windows with CRLF line endings: the relay refuses a host name ending in `\r`.
5. **Start.**

   ```sh
   docker compose up -d --build
   docker compose ps            # server and relay should become "healthy"
   ```

   Compose starts `server` first, then `edge`, then `relay` and `api-tls` (the certificates are validated through the
   edge, so it must be up first).
6. **Verify.**

   ```sh
   docker compose logs relay | grep relay-entrypoint          # "configuration verified: ..."
   curl -sS https://api.example.com/healthz                   # {"status":"ok"}
   curl -sS -o /dev/null -w '%{http_code}\n' http://relay.example.com/generate_204    # 204
   echo | openssl s_client -connect relay.example.com:443 -servername relay.example.com 2>/dev/null \
     | openssl x509 -noout -issuer
   curl -sS https://api.example.com/v1/mailbox                # 401, unsigned
   docker compose logs server | grep /v1/mailbox | tail -1    # ip= should be your own public address
   ```

   Whether UDP 7842 works can only be seen from clients: devices on different networks should reach a direct
   connection.
7. **Push (optional).** Add FCM and APNs credentials as described below.

## `.env` reference

| Variable | Default in compose | Used by | Meaning |
|---|---|---|---|
| `RELAY_HOSTNAME` | required | edge, relay | Relay host name, lower case. Also the relay URL clients use (`https://<RELAY_HOSTNAME>`). |
| `API_HOSTNAME` | required | edge, api-tls | API host name (`https://<API_HOSTNAME>`). |
| `ACME_CONTACT` | required | relay, api-tls | Let's Encrypt account e-mail for the certificates. |
| `RELAY_PROD_TLS` | `true` | relay | `true` = Let's Encrypt production, `false` = staging (untrusted test certificates). |
| `RELAY_AUTH_TOKEN` | required | server, relay | Shared secret of the admission callback; `openssl rand -hex 32`. |
| `RELAY_RATE_BYTES_PER_SECOND` | `131072` | relay | Sustained rate per relay connection, client to relay, 1–4294967295. |
| `RELAY_RATE_BURST_BYTES` | `262144` | relay | Token bucket size of that limit, 1–4294967295. |
| `RELAY_RECHECK_SECS` | `300` | relay | How often, in seconds, the relay asks the server again about each connected device; empty or `0` = never. |
| `MAX_DEVICES` | `500` | server | `limits.max_devices`; `0` = unlimited. |
| `PLAN_RELAY_RATE_BYTES_PER_SECOND` | `0` | server | `plan.relay_rx_bytes_per_second`. |
| `PLAN_RELAY_BURST_BYTES` | `0` | server | `plan.relay_rx_burst_bytes`. |
| `PLAN_RELAY_FILE_CAP_BYTES` | `0` | server | `plan.relay_file_cap_bytes`. |
| `CORS_ALLOWED_ORIGINS` | `["https://web.ferrybeam.com"]` | server | `server.cors_allowed_origins`, a TOML array of web origins that may call the API from a browser; `[]` = none. Must contain `https://web.ferrybeam.com`, the official web version, on the official server. |
| `FCM_SERVICE_ACCOUNT_FILE` | empty | server | Path inside the container, e.g. `/secrets/fcm.json`. Empty = no FCM. |
| `APNS_KEY_FILE` | empty | server | Path inside the container, e.g. `/secrets/AuthKey_ABCDE12345.p8`. Empty = no APNs. |
| `APNS_KEY_ID` | empty | server | The key's 10-character Key ID. |
| `SERVER_LOG_LEVEL` | `info` | server | `log.level`. |
| `SERVER_LOG_FORMAT` | `text` | server | `log.format`, `text` or `json`. |
| `RELAY_LOG` | `info` | relay | `RUST_LOG` of the relay. Never enable debug for the `iroh_relay` target in production: its start-up dump prints the callback token. |
| `EDGE_CUSTOM_CONF` | `./edge/custom.conf` | edge | Path of a host-specific nginx stream config (see [Sharing port 443](#sharing-port-443-with-other-services)). |
| `FERRYBEAM_IMAGE_TAG` | `local` | server | Tag of the locally built server image; set to `prev` to roll back. |

The compose file also sets, for the server, `FERRYBEAM__SERVER__TRUSTED_PROXY_HEADER=X-Forwarded-For` and
`FERRYBEAM__SERVER__TRUSTED_PROXIES=["172.30.0.11/32"]` (Caddy's fixed address), and the image sets
`listen = 0.0.0.0:8080`, `internal_listen = 0.0.0.0:8081` and `database = /data/ferrybeam.sqlite`.

## Secrets the operator supplies

| Secret | Where | Without it |
|---|---|---|
| Relay callback token | `RELAY_AUTH_TOKEN` in `.env`; reaches the server as `relay.auth_token` and the relay as `IROH_RELAY_HTTP_BEARER_TOKEN` | Compose refuses to start |
| Two host names and DNS records | `.env` | Compose refuses to start |
| TLS certificates | Obtained automatically from Let's Encrypt (relay certificates in the `relay-certs` volume, Caddy's in `caddy-data`) | No HTTPS |
| Firebase service account JSON | `deploy/secrets/`, path in `FCM_SERVICE_ACCOUNT_FILE` | Android devices are not woken by push; everything else works |
| APNs key `AuthKey_<Key ID>.p8` and its Key ID | `deploy/secrets/`, path and ID in `.env` | iPhones get no notifications or background wake-ups; everything else works |

The relay token must never go into `relay/iroh-relay.toml.template`; the relay's entrypoint refuses
`access.http.bearer_token` in the file.

### FCM

1. In the Firebase project of the Android app, create a service account key (Project settings > Service accounts >
   Generate new private key).
2. Copy the JSON to `deploy/secrets/fcm.json` on the host and `chmod 644` it (the container runs as uid 65532).
3. Set `FCM_SERVICE_ACCOUNT_FILE=/secrets/fcm.json` in `.env` and run `docker compose up -d server`.

The start-up log line `push sender ready push="fcm"` (or `"fcm+apns"`) confirms it.

### APNs

1. At developer.apple.com > Certificates, Identifiers & Profiles > Keys, create a key with **Apple Push
   Notifications service (APNs)** enabled for **Sandbox & Production**. Note the 10-character Key ID and download
   `AuthKey_<Key ID>.p8`. Apple allows only one download; keep an offline backup and never commit it.
2. Copy it to `deploy/secrets/` on the host and `chmod 644` it.
3. Set `APNS_KEY_FILE=/secrets/AuthKey_<Key ID>.p8` and `APNS_KEY_ID=<Key ID>` in `.env` and run
   `docker compose up -d server`.

One key serves both APNs environments; each device's registration says which one it needs. The Team ID and the
accepted bundle identifiers have built-in defaults (`push.apns.team_id`, `push.apns.bundle_ids`); a deployment
serving an app signed by another Apple team must override them. The log line `push sender ready push="apns"`
confirms the key loaded.

## Server configuration

```text
ferrybeam-server [--config <file>] [--check] [--healthcheck [URL]]
```

- Configuration is built from the defaults, then the TOML file (`--config` or the `FERRYBEAM_CONFIG` environment
  variable), then environment overrides. Unknown keys are an error and stop the start (exit code 2).
- Every key can be overridden by `FERRYBEAM__<SECTION>__<KEY>` in upper case, with nested sections also separated
  by `__`: `FERRYBEAM__SERVER__LISTEN=0.0.0.0:8080`, `FERRYBEAM__PUSH__FCM__SERVICE_ACCOUNT_FILE=/secrets/fcm.json`,
  `FERRYBEAM__SERVER__TRUSTED_PROXIES=["10.0.0.0/8"]`. The value is read as TOML when that fits the key's type,
  otherwise as a string. In the compose stack, add overrides to the `server.environment` section of
  `docker-compose.yml`.
- `--check` loads and validates the configuration, prints it with secrets redacted, and exits. In the stack:
  `docker compose run --rm --no-deps server --check`.
- `--healthcheck [URL]` probes `/healthz` and exits 0 when healthy, 1 otherwise. Without a URL it probes the
  configured listen address (`0.0.0.0` becomes `127.0.0.1`). The image uses it as its health check.
- Logs go to standard error. `RUST_LOG` takes precedence over `log.level`.
- SIGINT or SIGTERM stops accepting connections and waits up to `shutdown_grace_secs` for in-flight requests and
  pushes. The compose stop timeout is 20 seconds.

### Keys

**`[server]`**

| Key | Default | Meaning |
|---|---|---|
| `listen` | `127.0.0.1:8080` | Public listener: `/healthz` and `/v1/*`. Plain HTTP; put a TLS proxy in front. |
| `internal_listen` | unset | Separate listener for `/internal/*` (and `/healthz`). When set, `/internal/*` is served only there. When unset, it is served on the public listener and the proxy must block `/internal/`. Must differ from `listen`. |
| `database` | `ferrybeam.sqlite` | SQLite file; parent directories are created. `:memory:` gives a throw-away database. |
| `trusted_proxy_header` | empty | Header carrying the real client address behind a proxy, e.g. `X-Forwarded-For` or `X-Real-IP`. Empty = use the TCP peer address. |
| `trusted_proxies` | `[]` | Addresses or CIDR networks of the proxies whose header is believed. Required when the header is set. |
| `shutdown_grace_secs` | `10` | How long to wait for in-flight work on shutdown. |
| `cors_allowed_origins` | `[]` | Web origins whose pages may call `/v1/*` from a browser (CORS), e.g. `["https://web.ferrybeam.com"]`. Each is `http(s)://host[:port]` in lower case, without path or trailing slash, exactly as browsers send it in `Origin`. Empty = no CORS headers. |

The header is believed only when the TCP peer is a trusted proxy. A comma-separated chain is read from the right; the
first address that is not itself a trusted proxy is the client, so anything a client puts on the left is ignored.

For an allowed origin the server answers CORS preflights on `/v1/*` and adds the CORS headers to its responses;
`/healthz` and `/internal/*` never get them. The headers involved are listed in
[server-api.md](../reference/server-api.md#browser-clients-cors). Env override:
`FERRYBEAM__SERVER__CORS_ALLOWED_ORIGINS='["https://web.ferrybeam.com","http://localhost:5173"]'`.

**`[auth]`**

| Key | Default | Meaning |
|---|---|---|
| `timestamp_window_secs` | `300` | Allowed difference between request timestamp and server time. |

**`[limits]`**

| Key | Default | Meaning |
|---|---|---|
| `max_envelope_bytes` | `16384` | Largest envelope (at most 16 MiB). |
| `max_mailbox_bytes` | `1048576` | Largest total mailbox per device; at least `max_envelope_bytes`. |
| `mailbox_ttl_secs` | `604800` (7 days) | Envelope lifetime. |
| `cleanup_interval_secs` | `600` | How often expired envelopes and nonces and inactive devices are removed. |
| `max_allow_entries` | `64` | Largest allow list (at most 1024). |
| `max_devices` | `0` (unlimited) | Registered devices; new registrations beyond it get `403`. The compose stack defaults to 500. |
| `device_inactive_days` | `180` | Devices without an authenticated request or relay admission for this long are unregistered; `0` = never. |
| `mailbox_page_default` | `100` | `GET /v1/mailbox` page size without `limit`. |
| `mailbox_page_max` | `500` | Largest page; larger `limit`s are clamped. |

**`[rate_limit]`** (token buckets; `*_per_minute = 0` disables that limit, otherwise the burst must be at least 1)

| Key | Default | Meaning |
|---|---|---|
| `ip_per_minute`, `ip_burst` | `600`, `300` | Per client IP (IPv6 per /64), applied to `/v1/*` before signature checks. Several devices of one household share an address, hence the higher budget. |
| `device_per_minute`, `device_burst` | `300`, `150` | Per authenticated device. |
| `wake_per_minute`, `wake_burst` | `6`, `6` | Wake requests per sending device. |
| `redeem_per_minute`, `redeem_burst` | `1`, `5` | Attempts to redeem an activation code, per device. |

**`[relay]`**

| Key | Default | Meaning |
|---|---|---|
| `auth_token` | empty | Bearer token the relay presents on `/internal/relay-auth`. Empty = every callback gets `401` and the relay admits nobody (a warning is logged at start). |

**`[plan]`** (what a plan gives the devices it covers; `0` = nothing special)

| Key | Default | Meaning |
|---|---|---|
| `relay_rx_bytes_per_second` | `0` | Rate at which the relay reads from a covered device, instead of the relay's own limit; `0` or at least 10. |
| `relay_rx_burst_bytes` | `0` | Bucket size of that rate; `0` = a tenth of the rate. |
| `relay_file_cap_bytes` | `0` | Largest file a covered device may send over the official relay, told to the device; `0` = the app's built-in cap. |

**`[push]`**

| Key | Default | Meaning |
|---|---|---|
| `queue_size` | `1024` | Pushes waiting to be sent; further ones are dropped. |
| `concurrency` | `16` | Pushes being sent at the same time. |

**`[push.fcm]`**

| Key | Default | Meaning |
|---|---|---|
| `service_account_file` | empty | Firebase service account JSON. Empty = FCM pushes are only logged. |
| `api_base` | `https://fcm.googleapis.com` | FCM origin; changed only in tests. |
| `timeout_secs` | `10` | Timeout of one request to Google. |
| `mail_ttl_secs` | `86400` | `android.ttl` of `mail` pushes. |
| `wake_ttl_secs` | `300` | `android.ttl` of `wake` pushes. |

**`[push.apns]`**

| Key | Default | Meaning |
|---|---|---|
| `key_file` | empty | APNs `.p8` key. Empty = APNs pushes are only logged. |
| `key_id` | empty | 10-character Key ID; required with `key_file`. |
| `team_id` | `365SB2575S` | 10-character Team ID of the Apple developer account that signs the app. |
| `bundle_ids` | `["app.ferrybeam", "app.ferrybeam.dev"]` | Topics pushes may be sent to; a device registers its own bundle identifier. |
| `production_base` | `https://api.push.apple.com` | Changed only in tests. |
| `sandbox_base` | `https://api.sandbox.push.apple.com` | Changed only in tests. |
| `timeout_secs` | `10` | Timeout of one request to Apple. |
| `mail_ttl_secs` | `86400` | `apns-expiration` of `mail` pushes. |
| `wake_ttl_secs` | `300` | `apns-expiration` of `wake` pushes. |

**`[log]`**

| Key | Default | Meaning |
|---|---|---|
| `level` | `info` | `trace` … `error`, or a filter such as `info,ferrybeam_server=debug`. |
| `format` | `text` | `text` or `json` (one object per line). |

### Storage and logs

The database is one SQLite file in WAL mode (with `-wal` and `-shm` companion files). Its tables are
`devices`, `allow`, `mailbox` and `nonces`, and for plans and activation codes `plans`, `plan_members`, `codes` and
`code_uses`. The schema version is kept in `PRAGMA user_version`; a server refuses to open a database written by a
newer version.

The access log has one line per request: method, path, status, duration, client address, and the first 10 hex
characters of the device ID. Headers and bodies are never logged, so signatures, push tokens and envelopes cannot
leak into it; push tokens appear only as their first 6 characters plus the length. At `info` level the server also
logs each stored envelope (`envelope stored`, with sizes and whether a push was queued), each wake request, and one
line per push (`push accepted by the push service`, `push not sent: no credentials ...`,
`push token invalid, cleared`, or a `push failed` warning). Health checks and relay callbacks are logged at
`debug` only.

## Relay configuration

The relay is configured by `relay/iroh-relay.toml.template`, rendered at container start. Keys in use:

| Key | Value | Meaning |
|---|---|---|
| `http_bind_addr` | `[::]:80` | Captive-portal probe |
| `enable_quic_addr_discovery` | `true` | QUIC address discovery |
| `enable_metrics`, `metrics_bind_addr` | `true`, `[::]:9090` | Prometheus metrics, not published |
| `[tls] https_bind_addr` | `[::]:443` | Relay protocol, reached through the edge |
| `[tls] quic_bind_addr` | `[::]:7842` | QUIC address discovery |
| `[tls] cert_mode` | `LetsEncrypt` | Certificate via TLS-ALPN-01 on 443, the only challenge the relay supports |
| `[tls] hostname`, `contact`, `prod_tls` | from `.env` | Certificate name, ACME account, production or staging |
| `[tls] cert_dir` | `/certs` | Certificate cache (`relay-certs` volume) |
| `[limits.client.rx] bytes_per_second` | `RELAY_RATE_BYTES_PER_SECOND` | Per-connection limit on data a client sends into the relay |
| `[limits.client.rx] max_burst_bytes` | `RELAY_RATE_BURST_BYTES` | Bucket size of that limit |
| `[access.http] url` | `http://ferrybeam-server:8081/internal/relay-auth` | Admission callback (`ferrybeam-server` is a network alias of `server`) |

The bearer token comes from the environment variable `IROH_RELAY_HTTP_BEARER_TOKEN`, which takes precedence over
the file.

`iroh-relay` 1.7.0 fails open in several ways: when the file given to `--config-path` does not exist it starts with
built-in defaults (no access control, no rate limit); it silently ignores unknown keys and sections; and the flag is
`--config-path`, not `--config`. The stack therefore starts the relay through `relay/entrypoint.sh`, which:

1. checks the environment and renders the template (an unset placeholder aborts);
2. rejects every section or key that `iroh-relay` 1.7.0 does not know, and `access.http.bearer_token`;
3. test-loads the rendered file with the real binary (without TLS, public ports or the token) and checks that the
   rate limit and the HTTP access callback were parsed;
4. records what it verified, and execs the relay with `--config-path` on the rendered file.

Any failure stops the container with a line starting `relay-entrypoint: FATAL`. The health check
(`relay/healthcheck.sh`) fails unless the verified rate limit and re-check interval equal those in `.env`,
the rendered file is unchanged, PID 1 runs with `--config-path` on it, and the relay answers `/generate_204`.

Other relay facts that matter when operating it:

- It reacts only to SIGINT, not SIGTERM; compose sets `stop_signal: SIGINT`.
- The rate limit applies to the client-to-relay direction of each connection; there is no send-direction limit and
  no per-device or per-IP limit. The bucket can be overdrawn, so a frame larger than the bucket still passes,
  followed by a longer wait.
- `--dev` serves plain HTTP on port 3340 and ignores TLS settings; it is for local development only.

The admission callback can give one client its own limit. An admitting answer may carry the headers
`X-FB-Relay-Rx-Rate` (bytes per second, at least 10) and `X-FB-Relay-Rx-Burst` (bucket size, optional); they
replace the configured limit for that connection. Without the rate header, or with an unusable value (logged as a
warning), the configured limit applies.

The callback is asked when a client connects and then again every `RELAY_RECHECK_SECS`, so that a plan that starts,
ends or is revoked reaches a connected device within that time: its speed changes without a new connection. A device
the server no longer admits is disconnected. When the server does not answer, connected devices stay connected as they
are, but the relay refuses new connections until it answers again.

To upgrade `iroh-relay`:

1. Set the new version and the crate's SHA-256 in `relay/Dockerfile`, and re-apply the patch to the new source. The
   build fails if the patch does not apply.
2. Update the key list in `relay/entrypoint.sh` against the new version's configuration struct.
3. Check that a client whose callback answer carries the rate header gets that rate, that one without it gets the
   configured rate, and that a changed answer reaches a connected client within `RELAY_RECHECK_SECS`.

## Operations

```sh
docker compose ps                 # state and health
docker compose logs -f server     # API access log with real client addresses; same for relay, edge, api-tls, web
docker compose run --rm --no-deps server --check   # effective server configuration, secrets redacted
```

Container logs use the json-file driver, 5 files of 10 MB per container.

### Plans and activation codes

These commands work on the database directly, also while the server runs. `--help` shows the options of each.

```sh
fb="docker compose exec server /usr/local/bin/ferrybeam-server"
$fb code new --days 365 --count 10 --note "launch"    # prints the codes, one per line
$fb code list                                         # every code and how often it was used
$fb plan list                                         # every plan and the devices it covers
$fb plan grant <device ID> --days 30                  # adds days for the device's group
$fb plan revoke <device ID>                           # ends the plan for every device it covers
```

### Upgrades

Copy the new files to the host as in step 3 of the deployment (`.env`, `secrets/` and the file named by
`EDGE_CUSTOM_CONF` are not touched). Then apply the change with the smallest step that covers it:

| What changed | How to apply |
|---|---|
| `relay/Dockerfile` or the relay patch | `docker compose build relay && docker compose up -d` |
| Server code (`crates/`, `Cargo.lock`) or `Dockerfile` | `docker tag ferrybeam-server:local ferrybeam-server:prev && docker compose build server && docker compose up -d`. To roll back, set `FERRYBEAM_IMAGE_TAG=prev` in `.env` and `docker compose up -d`. |
| `.env` or `docker-compose.yml` | `docker compose up -d` |
| Mounted config files (`edge/`, `caddy/`, `relay/`, `EDGE_CUSTOM_CONF`) | `docker compose restart <service>` |

A server binary refuses to start with configuration keys it does not know. Before rolling back to one without plans,
remove the `FERRYBEAM__PLAN__*` lines from `docker-compose.yml` and any `redeem_*` keys; the database stays usable.

After changing `RELAY_AUTH_TOKEN`, run `docker compose up -d` so that both server and relay are recreated with the
new value.

### Changing the relay rate limit

Edit `RELAY_RATE_BYTES_PER_SECOND` and `RELAY_RATE_BURST_BYTES` in `.env`, then `docker compose up -d relay`. This
drops all relay connections; clients reconnect automatically.

### Switching the relay from staging to production certificates

Set `RELAY_PROD_TLS=true` in `.env`, then:

```sh
docker compose stop relay && docker volume rm ferrybeam_relay-certs && docker compose up -d relay
```

Let's Encrypt limits issuance to 5 certificates per week for the same set of names, so do not delete the
certificate volumes needlessly, and never run `docker compose down -v` (it deletes the database and certificate
volumes).

### Backup and restore

The database can be backed up while the server runs:

```sh
docker run --rm -v ferrybeam_server-data:/data -v "$PWD/backup:/backup" alpine:3.24 \
  sh -c 'apk add -q sqlite && sqlite3 /data/ferrybeam.sqlite ".backup /backup/ferrybeam-$(date +%F-%H%M).sqlite"'
```

Restore:

```sh
docker compose stop relay server
docker run --rm -v ferrybeam_server-data:/data -v "$PWD/backup:/backup" alpine:3.24 \
  sh -c 'rm -f /data/ferrybeam.sqlite-wal /data/ferrybeam.sqlite-shm \
         && cp /backup/<file> /data/ferrybeam.sqlite && chown 65532:65532 /data/ferrybeam.sqlite'
docker compose up -d
```

Back the database up regularly: plans and unused activation codes exist nowhere else and are lost with it. The rest
is recoverable: devices get `404` on their next mailbox read and register again; until a device has re-registered the
relay refuses it, and undelivered envelopes (at most 7 days old) are lost. Devices that are connected to the relay
and unknown to the restored database are disconnected at the relay's next re-check and come back once they have
registered. Also keep copies of `.env` and `secrets/`.

### The web version

The official web version (`https://web.ferrybeam.com`) is static files on Cloudflare: a Worker with static assets,
`ferrybeam-web`, on the same Cloudflare account as the website and the download site. The release workflow builds the
page and deploys it, never to a lower version than the one live ([releasing.md](../development/releasing.md#automated-release)).
The host name is the Worker's custom domain, set in the dashboard (Workers & Pages > `ferrybeam-web` > Domains),
which also creates its DNS record and certificate. `deploy/web-cloudflare/` holds what the workflow uses:

- `make-headers.sh` checks the build and writes `dist/_headers`, the response headers Cloudflare sends. It refuses a
  build without `index.html`, a worker script or exactly one policy, a test build (`connect-src` allowing a whole
  scheme such as `https:`, as `npm run build:e2e` makes) and a policy that does not name the official relay and
  server.
- `wrangler.jsonc` names the Worker and serves `dist/` only on the custom domain (no `workers.dev` address, no
  preview URLs).

What the hosting adds to the files:

- **Content-Security-Policy on every response.** The device runs in a dedicated worker, and a worker is governed by
  the headers of its own script's response, not by the page's `<meta>`. The policy is not written into the hosting
  files: `web/csp.ts` defines it, the build writes it into `index.html`, and `make-headers.sh` copies it from there.
- **Caching.** `/` (and `index.html`, which redirects to it), `assets/worker-*.js` and `favicon.svg`:
  `Cache-Control: no-cache`, so a release (or a changed policy) is picked up on the next load. Other files under
  `assets/` have content-hashed names: `public, max-age=31536000, immutable`.
- **Other headers.** `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`,
  `Strict-Transport-Security: max-age=31536000`. No `Cross-Origin-Opener-Policy` or `Cross-Origin-Embedder-Policy`:
  the page needs no cross-origin isolation.
- **From Cloudflare itself.** `.wasm` as `application/wasm` (the browser compiles it while it downloads); text,
  JavaScript, SVG and WebAssembly compressed with zstd or brotli; HTTP redirected to HTTPS ("Always Use HTTPS" on the
  zone); its own `Server: cloudflare` header.

A deploy replaces the site at once; an earlier version can be restored from the dashboard (Deployments) or by
republishing the current version. The page itself must be a production build; its servers are fixed when it is
built ([web.md](../development/web.md)), and the official server must list its origin in `CORS_ALLOWED_ORIGINS`.

### Sharing port 443 with other services

The edge hands every connection whose SNI is neither of the two host names to `127.0.0.1:7445`, with a PROXY header in front of
the untouched TLS stream. To route other host names to another service, write an nginx stream config with a server
on that address (an example is in `edge/custom.conf`), keep it outside the checkout so upgrades do not overwrite it,
set `EDGE_CUSTOM_CONF=<path>` in `.env` and run `docker compose up -d`; after later edits,
`docker compose restart edge`. Note that if a network blocks another service on the same IP address, the relay
becomes unreachable from that network too.

### Running without Docker

The server is a single binary (`cargo build --release --locked -p ferrybeam-server`; needs a C compiler for the
bundled SQLite and ring, no OpenSSL). Root certificates are compiled in. Run it with a config file or `FERRYBEAM__*`
variables, put a TLS-terminating reverse proxy in front that passes paths unchanged and sets the client address
header, configure `trusted_proxy_header` and `trusted_proxies`, set `internal_listen` to an address only the relay
can reach, and start the relay with `--config-path` on a file equivalent to the template above.

## Troubleshooting

| Symptom | Check |
|---|---|
| `relay` keeps restarting | `docker compose logs relay \| grep FATAL` |
| `relay` is `unhealthy` | `docker inspect --format '{{json .State.Health}}' ferrybeam-relay-1` |
| The relay refuses every device | Is `server` healthy? After changing `RELAY_AUTH_TOKEN`, did you run `docker compose up -d`? Is the device registered (it must register before connecting)? |
| Certificates are not issued | DNS points at this host; TCP 443 is open; no CAA record forbids Let's Encrypt; rate limits (`docker compose logs relay api-tls`) |
| The web page says it cannot reach the server | `CORS_ALLOWED_ORIGINS` contains the page's origin (`https://web.ferrybeam.com`); the browser console names the blocked request |
| Every API request gets `401` | Server or client clock is wrong; the `401` message says which check failed |
| All users are rate limited together (`429`) | Do server log lines show `ip=172.30.0.x`? Check the Caddyfile's `allow` address and the `api-tls` address against `FERRYBEAM__SERVER__TRUSTED_PROXIES` |
| Address pool conflict at start | `172.30.0.0/24` is taken on the host; change the compose `subnet`, both `ipv4_address` values, `FERRYBEAM__SERVER__TRUSTED_PROXIES` and the `allow` address in `caddy/Caddyfile` together |
| No pushes arrive | Start-up log line `push sender ready push=...` names the configured services; per-push log lines show the outcome |
| Server exits with code 2 | Configuration error; the message names the key |

## Local development

`deploy/dev/` holds a plain-HTTP stack: no TLS, no QUIC, no edge, no Caddy, no `.env`. Its relay token is public;
never use it in production.

```sh
docker compose -f deploy/dev/docker-compose.yml up -d --build
curl http://127.0.0.1:8080/healthz              # ferrybeam-server
curl -i http://127.0.0.1:3340/generate_204      # iroh-relay --dev
docker compose -f deploy/dev/docker-compose.yml down -v
```

The relay shares the server container's network namespace so that `deploy/dev/iroh-relay.toml` (callback
`http://127.0.0.1:8081/internal/relay-auth`) works unchanged.

Without Docker:

```sh
cargo run -p ferrybeam-server -- --config deploy/dev/ferrybeam-server.toml
cargo run -p ferrybeam-api --features client --example walkthrough -- http://127.0.0.1:8080
IROH_RELAY_HTTP_BEARER_TOKEN=dev-relay-token iroh-relay --dev --config-path deploy/dev/iroh-relay.toml
```

The relay binary comes from `cargo install iroh-relay --version 1.7.0 --features server --locked`; without the patch
it gives every client the configured limit. On Windows, `[::]` listens on IPv6 only, so connect to `[::1]` or set
`http_bind_addr` to `127.0.0.1:3340`.

## Security notes and abuse surface

What the services protect: message and file content is end-to-end encrypted between devices and never readable by
the server or relay; only registered devices can use the relay; only devices in a recipient's allow list can deliver
to or wake it; requests are signed and cannot be replayed against the same server. Beyond that, the following are
properties of the current design:

1. **Anyone can register a device.** There are no accounts. Anyone who implements the public signing scheme can
   generate a key, register, and thereby use the relay. Mitigations: the per-IP rate limit, `limits.max_devices`
   (set it on every public deployment), removal after 180 days of inactivity, and the relay's per-connection rate
   limit.
2. **The relay rate limit is per connection**, not per device or per IP, so many keys and connections add up. There
   is no traffic quota.
3. **Push flooding.** A device in a recipient's allow list can trigger one push per stored envelope and wakes, which
   costs the recipient battery and the operator push quota. Bounded by the per-device rate limit, the mailbox size,
   and the wake limit. A device removed from a circle keeps this ability until the recipient registers again with a
   new allow list, which the core library does after every membership change.
4. **Metadata visible to the server:** who delivered to whom, when and how much; each device's allow list (and so the
   membership of each circle); client IP addresses; push tokens. Envelope IDs are global and monotonic, which reveals
   the server's overall delivery volume.
5. **Registration probing.** The distinction between `404` and `403` on delivery tells whether a known device ID is
   registered. Device IDs are random and cannot be enumerated.
6. **Envelopes embedded in pushes pass through Google or Apple**, still end-to-end encrypted.
7. **The per-IP limit depends on proxy configuration.** Without `trusted_proxy_header` / `trusted_proxies` all
   clients behind a proxy share one bucket; trusting too wide a network lets clients forge their address.
8. **`/internal/relay-auth`** requires the bearer token (compared in constant time) but is not rate limited. With
   `internal_listen` on a private address it is not reachable from outside at all, as in the compose stack.
9. **Slow clients.** Each request has a 30-second total limit including the body; slow header attacks and connection
   counts are left to the front proxy.
10. **Single process.** One SQLite connection serialises all database work and rate-limit state lives in memory, so
    the server does not scale horizontally. This is ample for its workload.
11. **Clock jumps.** If the server clock jumps back by more than the 5-minute window, a request whose nonce was
    already cleaned up could be replayed once.
12. **The signature does not cover the host name.** A signed request captured by someone (for example the operator
    of another FerryBeam server the same device uses, or a TLS man-in-the-middle) can be replayed to a different
    FerryBeam server within the 5-minute window, since nonces are tracked per server. Envelope content stays
    encrypted.
13. **Relay debug logging** of the `iroh_relay` target prints the callback token at start-up.
