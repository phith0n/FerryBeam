#!/usr/bin/env bash
# Builds the Android variants the end-to-end scripts need (macOS / Linux
# counterpart of the Android part of build_test_hooks.ps1):
#
#   build/hooks/app-release-hooks.apk      Android release build WITH test hooks:
#                                          the separate app app.ferrybeam.dev
#                                          ("FerryBeam Dev"), installable next to
#                                          the real FerryBeam
#   build/hooks/app-release-default.apk    Android release build without hooks
#                                          (app.ferrybeam; e2e_mac_android.py only
#                                          checks it statically, never installs it)
#
# Test hooks (lib/dev/flags.dart) are the debug launch options --data-dir,
# --join, --send-file, --auto-accept, --shot ... They are compiled in only with
# --dart-define=FB_TEST_HOOKS=true; normal builds ignore all of them.
# Never hand a hooks build to users.
# A hooks build never contacts FerryBeam's official relay or server (main.dart
# starts the core with official_services off): left at its default, the relay
# is iroh's public one and no server is used.
#
#   app/tool/build_test_hooks.sh [--hooks-only|--default-only]
#
# On macOS it loads scripts/env-macos.sh itself (flutter, JDK, Android SDK /
# NDK); elsewhere put them on PATH and set ANDROID_HOME first.
#
# The macOS app with test hooks is built by build_test_hooks_macos.sh.
set -euo pipefail

app="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
repo="$(cd "$app/.." && pwd)"
if [ "$(uname)" = Darwin ] && [ -f "$repo/scripts/env-macos.sh" ]; then
  # shellcheck disable=SC1091
  . "$repo/scripts/env-macos.sh"
fi
cd "$app"
out="$app/build/hooks"
apk="$app/build/app/outputs/flutter-apk/app-release.apk"
mkdir -p "$out"

want_default=1
want_hooks=1
case "${1:-}" in
  --hooks-only) want_default=0 ;;
  --default-only) want_hooks=0 ;;
  "") ;;
  *) echo "usage: $0 [--hooks-only|--default-only]" >&2; exit 2 ;;
esac

for tool in flutter java; do
  command -v "$tool" >/dev/null || { echo "$tool not on PATH (source scripts/env-macos.sh first)" >&2; exit 1; }
done
[ -n "${ANDROID_HOME:-}${ANDROID_SDK_ROOT:-}" ] || { echo 'ANDROID_HOME is not set' >&2; exit 1; }

flutter pub get

# Cargokit (rust_builder/cargokit/run_build_tool.sh) compiles its Dart build
# tool with `dart compile kernel` (gen_kernel_aot.dart.snapshot run by
# dartaotruntime), from Gradle and again as the linker wrapper. If the Flutter
# SDK still carries macOS's com.apple.quarantine attribute (Homebrew's flutter
# cask installs it that way), macOS refuses to load that snapshot ("library
# load disallowed by system policy") and the Gradle task fails late. Check
# first and say what is wrong.
dart_bin="$(dirname "$(command -v flutter)")/cache/dart-sdk/bin/dart"
[ -x "$dart_bin" ] || dart_bin="$(command -v dart)"
probe="$(mktemp -d)"
printf 'void main() {}\n' > "$probe/p.dart"
if ! "$dart_bin" compile kernel "$probe/p.dart" -o "$probe/p.dill" >"$probe/log" 2>&1; then
  tail -3 "$probe/log" >&2
  echo "error: 'dart compile kernel' does not work ($dart_bin), so cargokit cannot build the" >&2
  echo "Rust library. On macOS this is the quarantine attribute on the Flutter SDK; whoever owns" >&2
  echo "the toolchain can clear it: xattr -dr com.apple.quarantine <flutter>/bin/cache/dart-sdk" >&2
  rm -rf "$probe"
  exit 1
fi
rm -rf "$probe"

# Both variants write the same output file, so copy each one away right after
# its build; a stale apk from an earlier run must never be copied by mistake.
# The package name each variant must have (android/app/build.gradle.kts).
aapt2="$(ls -1 "${ANDROID_HOME:-$ANDROID_SDK_ROOT}"/build-tools/*/aapt2 2>/dev/null | sort | tail -1)"
build() {  # build <dest name> <package> [extra flutter args...]
  local dest="$1" want="$2"; shift 2
  rm -f "$apk"
  flutter build apk --release --target-platform android-arm64 "$@"
  [ -f "$apk" ] || { echo "build produced no $apk" >&2; exit 1; }
  if [ -n "$aapt2" ]; then
    local got
    # sed reads all of aapt2's output: stopping early (head -1) kills aapt2
    # with SIGPIPE, which pipefail turns into a failed build.
    got="$("$aapt2" dump badging "$apk" | sed -nE "1s/^package: name='([^']*)'.*/\1/p")"
    [ "$got" = "$want" ] || { echo "$dest is package '$got', expected $want" >&2; exit 1; }
  else
    echo "warning: aapt2 not found; package name of $dest not checked" >&2
  fi
  cp -f "$apk" "$out/$dest"
  echo "Android: $out/$dest ($(du -h "$out/$dest" | cut -f1))"
}

if [ "$want_default" = 1 ]; then build app-release-default.apk app.ferrybeam; fi
if [ "$want_hooks" = 1 ]; then build app-release-hooks.apk app.ferrybeam.dev --dart-define=FB_TEST_HOOKS=true; fi
