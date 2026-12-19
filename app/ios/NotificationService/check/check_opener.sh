#!/bin/sh
# Checks the notification service extension's envelope decryption and
# notification text against the fixture written by the core
# (crates/ferrybeam-core/tests/data/envelope-v4.json). macOS only (CryptoKit).
#   sh app/ios/NotificationService/check/check_opener.sh
set -e
here=$(cd "$(dirname "$0")" && pwd)
ext=$(cd "$here/.." && pwd)
root=$(cd "$here/../../../.." && pwd)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
swiftc -O -o "$out/check" \
  "$ext/EnvelopeOpener.swift" "$ext/NotificationText.swift" "$ext/NotificationKeyStore.swift" \
  "$here/main.swift"
"$out/check" "$root/crates/ferrybeam-core/tests/data/envelope-v4.json"
