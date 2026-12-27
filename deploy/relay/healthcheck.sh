#!/bin/sh
# Health check of the `relay` service. Healthy only if
#   * the entry point verified the configuration (relay/entrypoint.sh),
#   * the verified rate limit and connection lifetime are the ones currently
#     asked for in .env,
#   * the rendered file was not changed since it was verified,
#   * PID 1 is the relay started with --config-path on that file, and
#   * the relay answers its captive-portal probe on port 80.
RUN_DIR=${RELAY_RUN_DIR:-/run/iroh-relay}
CONFIG="$RUN_DIR/iroh-relay.toml"
fail() { echo "unhealthy: $*"; exit 1; }

[ -f "$RUN_DIR/verified" ] || fail "configuration was never verified"
grep -qx "bytes_per_second=${RELAY_RATE_BYTES_PER_SECOND:-unset}" "$RUN_DIR/verified" ||
    fail "verified rate limit differs from RELAY_RATE_BYTES_PER_SECOND"
grep -qx "max_connection_secs=${FB_RELAY_MAX_CONNECTION_SECS:-0}" "$RUN_DIR/verified" ||
    fail "verified connection lifetime differs from RELAY_MAX_CONNECTION_SECS"
grep -qx "access=http" "$RUN_DIR/verified" || fail "HTTP access control not verified"
sha256sum -c "$RUN_DIR/config.sha256" >/dev/null 2>&1 || fail "$CONFIG changed after verification"
if [ -r /proc/1/cmdline ]; then
    tr '\0' ' ' </proc/1/cmdline | grep -q -- "--config-path $CONFIG" ||
        fail "PID 1 is not the relay running with --config-path $CONFIG"
fi
wget -q -T 3 -O /dev/null --header "X-Iroh-Challenge: healthcheck" "http://127.0.0.1:80/generate_204" ||
    fail "no answer on http://127.0.0.1:80/generate_204"
echo healthy
