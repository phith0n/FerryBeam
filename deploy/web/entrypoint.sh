#!/bin/sh
# Entry point of the `web` service (image caddy, Alpine): serves the built web
# page (web/dist, mounted at /srv/web) for WEB_HOSTNAME.
#
# The page's Content-Security-Policy must reach the browser as an HTTP header
# on every response: the device runs in a dedicated worker, and a worker is
# governed by the headers its own script came with, not by the page's <meta>.
# The policy is not written down here. The build puts it into index.html
# (web/vite.config.ts, from web/csp.ts); this script reads it from there and
# hands it to Caddy as WEB_CSP. So the header always equals the build's policy.
#
# It refuses to start when index.html or its policy is missing, or when the
# build is not a production build (its connect-src allows whole schemes such
# as `https:`, as `npm run build:e2e` does). The policy is read once at start:
# after publishing a new build, restart the service.
# Any failure stops the container with a message starting "web-entrypoint:".
#
# WEB_ROOT is overridable for testing outside the container.
set -eu

WEB_ROOT=${WEB_ROOT:-/srv/web}
INDEX="$WEB_ROOT/index.html"

log() { echo "web-entrypoint: $*" >&2; }
die() { log "FATAL: $*"; exit 1; }

for name in WEB_HOSTNAME ACME_CONTACT; do
    eval "v=\${$name:-}"
    [ -n "$v" ] || die "environment variable $name is not set (see deploy/.env.example)"
done
echo "$WEB_HOSTNAME" | grep -Eq '^[a-z0-9]([a-z0-9.-]*[a-z0-9])?$' ||
    die "WEB_HOSTNAME must be a lower-case DNS name, got '$WEB_HOSTNAME'"

[ -f "$INDEX" ] || die "$INDEX not found: build the page (in web/: npm run build:core && npm run build) and point WEB_ROOT at web/dist"
ls "$WEB_ROOT"/assets/worker-*.js >/dev/null 2>&1 || die "no assets/worker-*.js in $WEB_ROOT: not a complete build"

policy=$(sed -n 's/^.*<meta http-equiv="Content-Security-Policy" content="\([^"]*\)".*$/\1/p' "$INDEX")
[ -n "$policy" ] || die "$INDEX carries no Content-Security-Policy <meta>"
[ "$(printf '%s\n' "$policy" | wc -l)" -eq 1 ] || die "$INDEX carries more than one Content-Security-Policy <meta>"

connect=$(printf '%s\n' "$policy" | tr ';' '\n' | sed -n 's/^ *connect-src //p')
[ -n "$connect" ] || die "the policy has no connect-src"
set -f # a source of `*` must not expand to file names
for source in $connect; do
    case "$source" in
        https: | wss: | http: | ws: | '*') die "connect-src allows '$source': this is a test build (npm run build:e2e), not a production build" ;;
    esac
done
for name in RELAY_HOSTNAME API_HOSTNAME; do
    eval "v=\${$name:-}"
    case " $connect " in
        *"https://$v "*) ;;
        *) log "warning: the page's connect-src does not list https://$v ($name); the page talks to: $connect" ;;
    esac
done

log "serving $WEB_ROOT for $WEB_HOSTNAME; Content-Security-Policy: $policy"
export WEB_CSP="$policy"
exec caddy run --config /etc/ferrybeam-web/Caddyfile --adapter caddyfile
