#!/usr/bin/env bash
# Builds and runs the unit tests of the Linux runner's own C++ that needs no
# display and no Flutter (linux/runner/test/native_test.cc: dangerous files,
# the files-root check, the autostart entry, notifications against a
# stand-in server on a private session bus). Runs inside the build image:
#
#   app/tool/linux_docker.sh 'bash app/tool/test_linux_native.sh'
set -euo pipefail
runner=$(cd "$(dirname "$0")/../linux/runner" && pwd)
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
# shellcheck disable=SC2046
clang++ -std=c++14 -Wall -Werror -o "$out/native_test" \
  "$runner/test/native_test.cc" "$runner/file_safety.cc" \
  "$runner/autostart.cc" "$runner/notifications.cc" \
  $(pkg-config --cflags --libs gio-2.0 gio-unix-2.0)
if dbus-run-session -- "$out/native_test"; then
  echo 'RESULT: PASS'
else
  echo 'RESULT: FAIL'
  exit 1
fi
