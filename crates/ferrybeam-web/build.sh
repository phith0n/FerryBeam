#!/bin/sh
# Builds FerryBeam's core for the browser: the WebAssembly module and its
# JavaScript glue, where the page's build (web/) picks them up.
#
#   crates/ferrybeam-web/build.sh [--dev-tools] [--out DIR]
#
#   --dev-tools   adds the core's log in the worker's console and the file
#                 system self-test: for development builds of the page,
#                 never for a shipped one
#   --out DIR     where the package goes (default: web/core-pkg, which is
#                 not checked in)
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
out="$root/web/core-pkg"
while [ $# -gt 0 ]; do
  case "$1" in
    --dev-tools) features="--features dev-tools" ;;
    --out) shift; out=$1 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
  shift
done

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
rm -rf "$out"
wasm-bindgen --target web --remove-name-section --remove-producers-section \
  --out-dir "$out" "$wasm"
built="$out/ferrybeam_web_bg.wasm"
echo "built $built"
echo "  $(wc -c < "$built" | tr -d ' ') bytes, $(gzip -9 -c "$built" | wc -c | tr -d ' ') gzipped"
