#!/bin/sh
# Checks a production build of the web version and writes its `_headers`, the
# response headers for the official hosting on Cloudflare Workers static assets
# (docs/operations/deployment.md, "The web version"). Run by the release workflow
# before deploying; the counterpart of deploy/web/entrypoint.sh for that host.
#
#   deploy/web-cloudflare/make-headers.sh <web/dist>
#
# The page's Content-Security-Policy must reach the browser as an HTTP header on
# every response: the device runs in a dedicated worker, and a worker is governed
# by the headers its own script came with, not by the page's <meta>. The policy is
# not written down here: the build puts it into index.html (web/vite.config.ts,
# from web/csp.ts) and this script copies it from there, so the header always
# equals the build's policy.
#
# It refuses a build without index.html, a worker script or exactly one policy,
# a test build (connect-src allowing whole schemes, as `npm run build:e2e` makes),
# and a build whose policy does not name the official relay and server.
# Any failure exits non-zero with a message starting "make-headers:".
set -eu

die() { echo "make-headers: $*" >&2; exit 1; }

[ $# -eq 1 ] || die "usage: $0 <web/dist>"
dist=$1
index="$dist/index.html"

[ -f "$index" ] || die "$index not found: build the page first (in web/: npm run build:core && npm run build)"
ls "$dist"/assets/worker-*.js >/dev/null 2>&1 || die "no assets/worker-*.js in $dist: not a complete build"

policy=$(sed -n 's/^.*<meta http-equiv="Content-Security-Policy" content="\([^"]*\)".*$/\1/p' "$index")
[ -n "$policy" ] || die "$index carries no Content-Security-Policy <meta>"
[ "$(printf '%s\n' "$policy" | wc -l)" -eq 1 ] || die "$index carries more than one Content-Security-Policy <meta>"

connect=$(printf '%s\n' "$policy" | tr ';' '\n' | sed -n 's/^ *connect-src //p')
[ -n "$connect" ] || die "the policy has no connect-src"
set -f # a source of `*` must not expand to file names
for source in $connect; do
    case "$source" in
        https: | wss: | http: | ws: | '*') die "connect-src allows '$source': this is a test build (npm run build:e2e), not a production build" ;;
    esac
done
for want in https://relay.ferrybeam.com https://api.ferrybeam.com; do
    case " $connect " in
        *" $want "*) ;;
        *) die "connect-src does not list $want: $connect" ;;
    esac
done

# Rules are applied in order and a path inherits every rule it matches; `!`
# drops a header an earlier rule set. Files under assets/ have content-hashed
# names and are cached for good, except the worker's script, which the browser
# caches together with its policy header and so revalidates like index.html.
cat > "$dist/_headers" <<EOF
/*
  Content-Security-Policy: $policy
  X-Content-Type-Options: nosniff
  Referrer-Policy: no-referrer
  X-Frame-Options: DENY
  Strict-Transport-Security: max-age=31536000
  Cache-Control: no-cache

/assets/*
  ! Cache-Control
  Cache-Control: public, max-age=31536000, immutable

/assets/worker-*
  ! Cache-Control
  Cache-Control: no-cache
EOF
echo "make-headers: wrote $dist/_headers; Content-Security-Policy: $policy"
