#!/bin/bash
# Builds the iOS variants the end-to-end scripts need and puts them where
# the scripts look by default (same convention as build_test_hooks_macos.sh):
#
#   build/hooks/ios/Runner.app          release build WITH test hooks
#                                       (dev flavor, app.ferrybeam.dev)
#   build/hooks/ios-default/Runner.app  release build without hooks
#                                       (app.ferrybeam), for checking that
#                                       hooks are gone
#
# Test hooks (lib/dev/flags.dart) are the debug launch options --data-dir,
# --join, --send-file, --auto-accept, --shot ... They are compiled in only with
# --dart-define=FB_TEST_HOOKS=true; normal builds ignore all of them. On iOS
# the launch arguments reach Dart through the `app.ferrybeam/ios` channel,
# whose Swift side exists only in the dev flavor (FB_DEV_FLAVOR). Never hand a
# hooks build to users.
# A hooks build never contacts FerryBeam's official relay or server (main.dart
# starts the core with official_services off): left at its default, the relay
# is iroh's public one and no server is used.
#
# The hooks build is the `dev` flavor (scheme `dev`, configuration
# Release-dev): bundle identifier app.ferrybeam.dev, display name
# "FerryBeam Dev", its own keychain item and data container. Dart refuses to
# start an iOS hooks build that is not this flavor.
#
# Both are signed with the development certificate and the team's wildcard
# provisioning profile ("iOS Team Provisioning Profile: *", see
# ios/Runner.xcodeproj); they install only on devices in that profile.
#
# After building, the script checks the Dart AOT snapshot of each variant for
# strings only the test-hook code contains, verifies the signatures and
# prints the entitlements.
#
#   tool/build_test_hooks_ios.sh [--skip-hooks] [--skip-default]
#
# Install / launch (see docs/development/app.md, "Launch parameters and test hooks"):
#   xcrun devicectl device install app --device <id> build/hooks/ios/Runner.app
#   xcrun devicectl device process launch --device <id> app.ferrybeam.dev -- --data-dir=Documents/A ...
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
built="$app/build/ios/iphoneos/Runner.app"
mkdir -p "$out"

# Strings that exist only in the test-hook code (same list as
# build_test_hooks_macos.sh and android_followup.ps1's Test-HookStrings).
hook_strings=(FB_TEST auto-accept send-generated ticket-out test-log TestHooks FakeBackend)

# Prints the hook strings found in the app's Dart AOT snapshot.
found_hook_strings() {
  local snapshot="$1/Frameworks/App.framework/App"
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

show_signature() {
  echo "--- $1"
  codesign -dvv "$1" 2>&1 | grep -E '^(Identifier|Authority|TeamIdentifier)=' || true
  codesign -d --entitlements - --xml "$1" 2>/dev/null | plutil -p - || true
}

if [ "$skip_default" = 0 ]; then
  flutter build ios --release
  id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$built/Info.plist")"
  if [ "$id" != "app.ferrybeam" ]; then
    echo "FAIL: normal build has bundle identifier $id" >&2
    exit 1
  fi
  copy_app "$built" "$out/ios-default/Runner.app"
  found="$(found_hook_strings "$out/ios-default/Runner.app")"
  if [ -n "$found" ]; then
    echo "FAIL: hook strings in the normal build: $found" >&2
    exit 1
  fi
  # The Swift side of the test hooks (launch arguments resolved against the
  # data container, PhoneIntegration.swift under FB_DEV_FLAVOR) is the only
  # user of NSHomeDirectory; in the normal build it must be compiled out.
  if nm -u "$out/ios-default/Runner.app/Runner" | grep -q 'NSHomeDirectory'; then
    echo "FAIL: the normal build's Runner uses NSHomeDirectory (test-hook launch arguments compiled in?)" >&2
    exit 1
  fi
  show_signature "$out/ios-default/Runner.app"
  echo "iOS (no hooks): $out/ios-default/Runner.app  ($id; hook strings: none)"
fi

if [ "$skip_hooks" = 0 ]; then
  flutter build ios --release --flavor dev --dart-define=FB_TEST_HOOKS=true
  id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$built/Info.plist")"
  if [ "$id" != "app.ferrybeam.dev" ]; then
    echo "FAIL: hooks build has bundle identifier $id" >&2
    exit 1
  fi
  copy_app "$built" "$out/ios/Runner.app"
  found="$(found_hook_strings "$out/ios/Runner.app")"
  show_signature "$out/ios/Runner.app"
  echo "iOS (hooks):    $out/ios/Runner.app  ($id; hook strings: ${found:-none})"
fi
