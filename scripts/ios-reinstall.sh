#!/bin/bash
# Install the FerryBeam release build on a connected iPhone, over the copy already there.
# Usage: scripts/ios-reinstall.sh [--build] [--uninstall]
#   --build      rebuild the release app first (a few minutes)
#   --uninstall  uninstall the old copy first: ALL app data is wiped and the phone must be paired again
# Without --uninstall the install replaces the app in place and keeps its data.
# The iPhone must be connected (USB or same Wi-Fi), unlocked, and in Developer Mode.
set -euo pipefail
cd "$(dirname "$0")/.."

APP=app/build/ios/iphoneos/Runner.app
ID=app.ferrybeam

build=0
uninstall=0
for arg in "$@"; do
  case "$arg" in
    --build) build=1 ;;
    --uninstall) uninstall=1 ;;
    *) echo "Unknown option: $arg (use --build and/or --uninstall)" >&2; exit 2 ;;
  esac
done

# Rebuild when asked, when there is no build, or when the last build was another flavour (e.g. the dev app).
if [[ $build == 1 || ! -d "$APP" ]] ||
   [[ "$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$APP/Info.plist" 2>/dev/null)" != "$ID" ]]; then
  (cd app && flutter build ios --release)
fi

# First connected iPhone.
DEV=$(xcrun devicectl list devices 2>/dev/null | awk '/iPhone/ && / connected /{for(i=1;i<=NF;i++) if($i ~ /^[0-9A-F-]{36}$/){print $i; exit}}')
if [[ -z "$DEV" ]]; then
  echo "No connected iPhone found. Unlock it and check the cable / Wi-Fi." >&2
  exit 1
fi

if [[ $uninstall == 1 ]]; then
  echo "Uninstalling $ID (all its data is wiped) ..."
  xcrun devicectl device uninstall app --device "$DEV" --timeout 60 "$ID" >/dev/null
fi

# Once an install has been interrupted, Xcode's CoreDeviceService can hang every later install.
# If an attempt times out, restart that service (it relaunches by itself) and try once more.
for try in 1 2; do
  echo "Installing (attempt $try) ..."
  if xcrun devicectl device install app --device "$DEV" --timeout 60 "$APP" >/dev/null; then
    if [[ $uninstall == 1 ]]; then
      echo "Done: fresh FerryBeam installed. Do not open it until you are ready."
    else
      echo "Done: FerryBeam updated; its data was kept."
    fi
    exit 0
  fi
  if [[ $try == 1 ]]; then
    echo "Install hung; restarting CoreDeviceService ..."
    killall CoreDeviceService 2>/dev/null || true
    sleep 2
  fi
done
echo "Install failed twice. Restart the iPhone, then run this again." >&2
exit 1
