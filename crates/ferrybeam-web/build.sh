#!/bin/sh
# Builds FerryBeam for the browser: the WebAssembly module and its JavaScript
# glue, into crates/ferrybeam-web/www/pkg/ (not checked in).
#
#   crates/ferrybeam-web/build.sh              the module as it would ship
#   crates/ferrybeam-web/build.sh --test-page  with the test page's calls
#
# Needs: the Rust target wasm32-unknown-unknown, the wasm-bindgen CLI in the
# version of the `wasm-bindgen` crate in Cargo.lock, and a clang that can
# target WebAssembly for the C code (SQLite, ring). Apple's clang cannot;
# Homebrew's LLVM is picked up by itself. Elsewhere set
# CC_wasm32_unknown_unknown and AR_wasm32_unknown_unknown.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
features=""
[ "${1:-}" = "--test-page" ] && features="--features test-page"

if [ -z "${CC_wasm32_unknown_unknown:-}" ]; then
  for llvm in /opt/homebrew/opt/llvm/bin /usr/local/opt/llvm/bin; do
    if [ -x "$llvm/clang" ]; then
      export CC_wasm32_unknown_unknown="$llvm/clang"
      export AR_wasm32_unknown_unknown="$llvm/llvm-ar"
      break
    fi
  done
fi

cd "$root"
# shellcheck disable=SC2086
cargo build -p ferrybeam-web --target wasm32-unknown-unknown --profile web-release $features
target=${CARGO_TARGET_DIR:-$root/target}
wasm="$target/wasm32-unknown-unknown/web-release/ferrybeam_web.wasm"
rm -rf "$here/www/pkg"
wasm-bindgen --target web --remove-name-section --remove-producers-section \
  --out-dir "$here/www/pkg" "$wasm"
out="$here/www/pkg/ferrybeam_web_bg.wasm"
echo "built $out"
echo "  $(wc -c < "$out" | tr -d ' ') bytes, $(gzip -9 -c "$out" | wc -c | tr -d ' ') gzipped"
