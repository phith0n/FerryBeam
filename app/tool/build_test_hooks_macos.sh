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
# A hooks build never contacts FerryBeam's official relay or server (main.dart
# starts the core with official_services off): left at its default, the relay
# is iroh's public one and no server is used.
#
# The hooks build is the `dev` flavor (scheme `dev`, configuration
# Release-dev): bundle identifier app.ferrybeam.dev, display name
# "FerryBeam Dev", folders FerryBeam-dev. It never shares a keychain item,
# data directory or single-instance identity with the real app, and Dart
# refuses to start a macOS hooks build that is not this flavor.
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
built_dev="$app/build/macos/Build/Products/Release-dev/FerryBeam.app"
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
  flutter build macos --release --flavor dev --dart-define=FB_TEST_HOOKS=true
  id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$built_dev/Contents/Info.plist")"
  if [ "$id" != "app.ferrybeam.dev" ]; then
    echo "FAIL: hooks build has bundle identifier $id" >&2
    exit 1
  fi
  copy_app "$built_dev" "$out/macos/FerryBeam.app"
  found="$(found_hook_strings "$out/macos/FerryBeam.app")"
  echo "macOS (hooks):    $out/macos/FerryBeam.app  ($id; hook strings: ${found:-none})"
fi
