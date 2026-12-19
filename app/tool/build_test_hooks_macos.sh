#!/bin/bash
# Builds the macOS variants the end-to-end scripts need and puts them where
# the scripts look by default (same convention as tool/build_test_hooks.ps1):
#
#   build/hooks/macos/FerryBeam.app          release build WITH test hooks
#   build/hooks/macos-default/FerryBeam.app  release build without hooks, for
#                                            checking that hooks are gone
#
# Test hooks (lib/dev/flags.dart) are the debug launch options --data-dir,
# --join, --send-file, --auto-accept, --shot ... They are compiled in only with
# --dart-define=FB_TEST_HOOKS=true; normal builds ignore all of them. Never
# hand a hooks build to users.
#
# The hooks build is a release (AOT) build, unlike the Windows debug one, so
# transfer speeds are representative and the string check below means
# something. Both are signed with the developer certificate configured in
# macos/Runner.xcodeproj (Hardened Runtime on).
#
# After building, the script checks the Dart AOT snapshot of each variant for
# strings only the test-hook code contains, and verifies the signatures.
#
#   tool/build_test_hooks_macos.sh [--skip-hooks] [--skip-default]
set -euo pipefail

app="$(cd "$(dirname "$0")/.." && pwd)"
repo="$(cd "$app/.." && pwd)"
if [ -f "$repo/scripts/env-macos.sh" ]; then
  # shellcheck disable=SC1091
  . "$repo/scripts/env-macos.sh"
fi
cd "$app"

skip_hooks=0
skip_default=0
for arg in "$@"; do
  case "$arg" in
    --skip-hooks) skip_hooks=1 ;;
    --skip-default) skip_default=1 ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

out="$app/build/hooks"
built="$app/build/macos/Build/Products/Release/FerryBeam.app"
mkdir -p "$out"

# Strings that exist only in the test-hook code (same list as
# android_followup.ps1's Test-HookStrings).
hook_strings=(FB_TEST auto-accept send-generated ticket-out test-log TestHooks FakeBackend)

# Prints the hook strings found in the app's Dart AOT snapshot.
found_hook_strings() {
  local snapshot="$1/Contents/Frameworks/App.framework/Versions/A/App"
  local s found=()
  for s in "${hook_strings[@]}"; do
    if LC_ALL=C grep -a -q -F -- "$s" "$snapshot"; then found+=("$s"); fi
  done
  echo "${found[*]:-}"
}

copy_app() {
  rm -rf "$2"
  mkdir -p "$(dirname "$2")"
  ditto "$1" "$2"
  codesign --verify --deep --strict "$2"
}

if [ "$skip_default" = 0 ]; then
  flutter build macos --release
  copy_app "$built" "$out/macos-default/FerryBeam.app"
  found="$(found_hook_strings "$out/macos-default/FerryBeam.app")"
  if [ -n "$found" ]; then
    echo "FAIL: hook strings in the normal build: $found" >&2
    exit 1
  fi
  echo "macOS (no hooks): $out/macos-default/FerryBeam.app  (hook strings: none)"
fi

if [ "$skip_hooks" = 0 ]; then
  flutter build macos --release --dart-define=FB_TEST_HOOKS=true
  copy_app "$built" "$out/macos/FerryBeam.app"
  found="$(found_hook_strings "$out/macos/FerryBeam.app")"
  echo "macOS (hooks):    $out/macos/FerryBeam.app  (hook strings: ${found:-none})"
  # Leave build/macos holding a normal build, so nobody picks up the hooks
  # variant from the default output path by mistake.
  if [ "$skip_default" = 0 ]; then
    rm -rf "$built"
    ditto "$out/macos-default/FerryBeam.app" "$built"
  else
    rm -rf "$built"
  fi
fi
