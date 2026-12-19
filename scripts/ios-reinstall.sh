#!/bin/bash
# Uninstall FerryBeam from a connected iPhone and install a fresh copy (all app data is wiped).
# Usage: scripts/ios-reinstall.sh            reinstall the existing build
#        scripts/ios-reinstall.sh --build    rebuild the release app first (a few minutes)
# The iPhone must be connected (USB or same Wi-Fi), unlocked, and in Developer Mode.
set -euo pipefail
cd "$(dirname "$0")/.."

APP=app/build/ios/iphoneos/Runner.app
ID=app.ferrybeam

if [[ "${1:-}" == "--build" || ! -d "$APP" ]]; then
  (cd app && flutter build ios --release)
fi

# First connected iPhone.
DEV=$(xcrun devicectl list devices 2>/dev/null | awk '/iPhone/ && / connected /{for(i=1;i<=NF;i++) if($i ~ /^[0-9A-F-]{36}$/){print $i; exit}}')
if [[ -z "$DEV" ]]; then
  echo "No connected iPhone found. Unlock it and check the cable / Wi-Fi." >&2
  exit 1
fi

echo "Uninstalling $ID ..."
xcrun devicectl device uninstall app --device "$DEV" --timeout 60 "$ID" >/dev/null

# Once an install has been interrupted, Xcode's CoreDeviceService can hang every later install.
# If an attempt times out, restart that service (it relaunches by itself) and try once more.
for try in 1 2; do
  echo "Installing (attempt $try) ..."
  if xcrun devicectl device install app --device "$DEV" --timeout 60 "$APP" >/dev/null; then
    echo "Done: fresh FerryBeam installed. Do not open it until you are ready."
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
