#!/bin/sh
# Entry point of the `relay` service (image built from relay/Dockerfile, Alpine).
#
# Why this exists: iroh-relay 1.7.0 fails *open* in two ways —
#   * if the file given to --config-path does not exist it starts with built-in
#     defaults: no access control, no rate limit;
#   * it silently ignores keys and sections it does not know.
# So before starting the relay this script
#   1. renders the template from environment variables (unset/empty = abort),
#   2. rejects every section/key that is not a known iroh-relay 1.7.0 key,
#   3. test-loads the rendered file with the real binary (TLS stripped, no
#      token in the environment, loopback port) and checks in its debug dump
#      that the rate limit and the HTTP access callback were really parsed,
#   4. records what was verified for the container health check
#      (relay/healthcheck.sh), and
#   5. execs the relay with `--config-path` (NOT `--config`) on that file.
# Any failure stops the container with a message starting "relay-entrypoint:".
#
# Paths can be overridden for testing outside the container.
set -eu

RELAY_BIN=${RELAY_BIN:-/iroh-relay}
TEMPLATE=${RELAY_TEMPLATE:-/relay/iroh-relay.toml.template}
RUN_DIR=${RELAY_RUN_DIR:-/run/iroh-relay}
CONFIG="$RUN_DIR/iroh-relay.toml"
PROBE_PORT=${RELAY_PROBE_PORT:-3399}

log() { echo "relay-entrypoint: $*" >&2; }
die() { log "FATAL: $*"; exit 1; }

# ---- 0. environment ---------------------------------------------------------
need() {
    eval "v=\${$1:-}"
    [ -n "$v" ] || die "environment variable $1 is not set (see deploy/.env.example)"
}
for name in RELAY_HOSTNAME ACME_CONTACT RELAY_PROD_TLS \
    RELAY_RATE_BYTES_PER_SECOND RELAY_RATE_BURST_BYTES IROH_RELAY_HTTP_BEARER_TOKEN; do
    need "$name"
done
echo "$RELAY_HOSTNAME" | grep -Eq '^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$' ||
    die "RELAY_HOSTNAME must be a lower-case DNS name, got '$RELAY_HOSTNAME'"
echo "$ACME_CONTACT" | grep -Eq '^[^"\\ @]+@[^"\\ @]+$' ||
    die "ACME_CONTACT must be a plain e-mail address"
case "$RELAY_PROD_TLS" in true | false) ;; *) die "RELAY_PROD_TLS must be true or false" ;; esac
for name in RELAY_RATE_BYTES_PER_SECOND RELAY_RATE_BURST_BYTES; do
    eval "v=\$$name"
    echo "$v" | grep -Eq '^[1-9][0-9]{0,9}$' && [ "$v" -le 4294967295 ] ||
        die "$name must be an integer between 1 and 4294967295 (u32), got '$v'"
done
MAX_CONNECTION=${FB_RELAY_MAX_CONNECTION_SECS:-0}
echo "$MAX_CONNECTION" | grep -Eq '^(0|[1-9][0-9]{0,9})$' ||
    die "RELAY_MAX_CONNECTION_SECS must be a number of seconds or empty, got '$MAX_CONNECTION'"
[ -f "$TEMPLATE" ] || die "template $TEMPLATE not found (is deploy/relay mounted at /relay?)"
[ -x "$RELAY_BIN" ] || die "relay binary $RELAY_BIN not found"

mkdir -p "$RUN_DIR"
rm -f "$RUN_DIR/verified" "$RUN_DIR/config.sha256"

# ---- 1. render -----------------------------------------------------------------
awk '
/^[ \t]*#/ { print; next }
{
    line = $0; out = ""
    while (match(line, /\$\{[A-Za-z0-9_]+\}/)) {
        name = substr(line, RSTART + 2, RLENGTH - 3)
        if (!(name in ENVIRON) || ENVIRON[name] == "") {
            printf "relay-entrypoint: FATAL: template line %d uses ${%s}, which is not set\n", NR, name > "/dev/stderr"
            exit 3
        }
        out = out substr(line, 1, RSTART - 1) ENVIRON[name]
        line = substr(line, RSTART + RLENGTH)
    }
    print out line
}' "$TEMPLATE" >"$CONFIG.tmp" || die "rendering $TEMPLATE failed"
mv "$CONFIG.tmp" "$CONFIG"

# ---- 2. strict key check -------------------------------------------------------
awk '
BEGIN {
    split("tls limits limits.client limits.client.rx access.http", s, " ")
    for (i in s) sections[s[i]] = 1
    k = "enable_relay http_bind_addr enable_quic_addr_discovery enable_metrics metrics_bind_addr key_cache_capacity"
    k = k " tls.https_bind_addr tls.quic_bind_addr tls.hostname tls.cert_mode tls.cert_dir tls.manual_cert_path"
    k = k " tls.manual_key_path tls.prod_tls tls.contact tls.dangerous_http_only"
    k = k " limits.accept_conn_limit limits.accept_conn_burst"
    k = k " limits.client.rx.bytes_per_second limits.client.rx.max_burst_bytes"
    k = k " access.http.url"
    split(k, a, " ")
    for (i in a) keys[a[i]] = 1
    section = ""; bad = 0
}
function fail(msg) {
    printf "relay-entrypoint: FATAL: %s line %d: %s\n    %s\n", FILENAME, FNR, msg, $0 > "/dev/stderr"
    bad = 1
}
/^[ \t]*(#.*)?$/ { next }
/^[ \t]*\[/ {
    if (!match($0, /^[ \t]*\[[a-z_.]+\][ \t]*(#.*)?$/)) { fail("unsupported table header"); next }
    section = $0; sub(/^[ \t]*\[/, "", section); sub(/\].*$/, "", section)
    if (!(section in sections)) fail("unknown section [" section "] (iroh-relay would silently ignore it)")
    next
}
/^[ \t]*[a-z_]+[ \t]*=/ {
    key = $0; sub(/^[ \t]*/, "", key); sub(/[ \t]*=.*$/, "", key)
    full = (section == "") ? key : section "." key
    if (full == "access.http.bearer_token") fail("the callback token must come from IROH_RELAY_HTTP_BEARER_TOKEN, not the file")
    else if (!(full in keys)) fail("unknown key " full " (iroh-relay would silently ignore it)")
    seen[full] = 1
    next
}
{ fail("unsupported syntax for the checker (use one `key = value` per line)") }
END {
    split("tls.hostname tls.cert_mode limits.client.rx.bytes_per_second access.http.url", r, " ")
    for (i in r) if (!(r[i] in seen)) { printf "relay-entrypoint: FATAL: required key %s missing\n", r[i] > "/dev/stderr"; bad = 1 }
    exit bad
}' "$CONFIG" || die "configuration check failed: $CONFIG"

# ---- 3. test-load with the real binary ------------------------------------------
# Same file minus everything that would bind public ports, start ACME or need
# TLS; no token in the environment, so the debug dump (which would print it)
# contains no secret.
PROBE="$RUN_DIR/probe.toml"
{
    echo "http_bind_addr = \"127.0.0.1:$PROBE_PORT\""
    echo "enable_quic_addr_discovery = false"
    echo "enable_metrics = false"
    awk '
        /^[ \t]*\[/ { s = $0; sub(/^[ \t]*\[/, "", s); sub(/\].*$/, "", s); skip = (s == "tls") }
        skip { next }
        /^[ \t]*(http_bind_addr|enable_quic_addr_discovery|enable_metrics|metrics_bind_addr)[ \t]*=/ { next }
        { print }' "$CONFIG"
} >"$PROBE"
PROBE_OUT="$RUN_DIR/probe.log"
env -u IROH_RELAY_HTTP_BEARER_TOKEN -u IROH_RELAY_ACCESS_TOKEN NO_COLOR=1 RUST_LOG=iroh_relay=debug \
    timeout 3 "$RELAY_BIN" --config-path "$PROBE" >"$PROBE_OUT" 2>&1 || true
flat=$(tr -d ' \t\r\n' <"$PROBE_OUT")
expect() {
    case "$flat" in
        *"$1"*) ;;
        *)
            log "test-load output:"
            grep -v -i 'token' "$PROBE_OUT" | head -60 >&2
            die "the relay did not load the configuration as expected ($2)"
            ;;
    esac
}
expect "bytes_per_second:$RELAY_RATE_BYTES_PER_SECOND,max_burst_bytes:Some($RELAY_RATE_BURST_BYTES,)" \
    "rate limit $RELAY_RATE_BYTES_PER_SECOND B/s, burst $RELAY_RATE_BURST_BYTES"
expect "access:HttpAccess{" "access control = HTTP callback"
expect 'path:"/internal/relay-auth"' "callback path"
expect "bearer_token:None" "no token in the file"
rm -f "$PROBE" "$PROBE_OUT"

# ---- 4. record what was verified ---------------------------------------------------
{
    echo "config=$CONFIG"
    echo "bytes_per_second=$RELAY_RATE_BYTES_PER_SECOND"
    echo "max_burst_bytes=$RELAY_RATE_BURST_BYTES"
    echo "max_connection_secs=$MAX_CONNECTION"
    echo "access=http"
} >"$RUN_DIR/verified"
sha256sum "$CONFIG" >"$RUN_DIR/config.sha256"
if [ "$MAX_CONNECTION" = 0 ]; then lifetime=unlimited; else lifetime="$MAX_CONNECTION s"; fi
log "configuration verified: rate limit $RELAY_RATE_BYTES_PER_SECOND B/s (burst $RELAY_RATE_BURST_BYTES), connection lifetime $lifetime, access = HTTP callback, hostname $RELAY_HOSTNAME"

# ---- 5. start ---------------------------------------------------------------------------
exec "$RELAY_BIN" --config-path "$CONFIG"
