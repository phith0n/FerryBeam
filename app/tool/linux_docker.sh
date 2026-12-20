#!/usr/bin/env bash
# Builds and tests the Linux app from a Windows or Mac checkout, in Docker.
#
#   app/tool/linux_docker.sh [-w NAME] [-o DIR] COMMAND...
#
# Copies the checkout (what git tracks plus new files it does not ignore)
# into the Docker volume fb-linux-NAME (default: work) and runs COMMAND with
# bash at the repository root inside the image of app/tool/linux/Dockerfile.
# Build output stays in the volume, so the next run is incremental. Two runs
# at the same time need two names.
#
#   -o DIR   afterwards, write the release bundle
#            (app/build/linux/x64/release/bundle, or arm64 on an ARM computer)
#            to DIR/ferrybeam-linux.tar.gz on this computer. An archive,
#            because unpacking on Windows would lose the program's executable
#            bit.
#
# Examples:
#   app/tool/linux_docker.sh 'cd app && flutter build linux --release'
#   app/tool/linux_docker.sh 'cargo test -p ferrybeam-core'
set -euo pipefail
export MSYS_NO_PATHCONV=1

name=work
out=
while getopts "w:o:" opt; do
  case "$opt" in
    w) name=$OPTARG ;;
    o) out=$OPTARG ;;
    *) exit 2 ;;
  esac
done
shift $((OPTIND - 1))
[ $# -gt 0 ] || { sed -n '2,20p' "$0"; exit 2; }

root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
image=fb-linux-build
if ! docker image inspect "$image" >/dev/null 2>&1; then
  docker build -t "$image" "$root/app/tool/linux"
fi
volumes=(-v "fb-linux-$name:/work" -v fb-linux-cargo:/opt/cargo/registry
  -v fb-linux-pub:/root/.pub-cache)

# The checkout goes in as a tar stream: no folder of this computer is
# mounted. A Windows checkout has CRLF line ends, which a shell script run
# on Linux does not survive, so text files are converted back (keeping
# their times, or every run would rebuild everything). Files that are gone
# from the checkout are removed from the copy; build output is left alone.
sync='
set -e
rm -rf /stage && mkdir /stage && tar -xf - -C /stage
cd /stage
cr=$(printf "\r")
grep -rIlZ "$cr\$" . | while IFS= read -r -d "" f; do
  t=$(stat -c %Y "$f"); sed -i "s/\r$//" "$f"; touch -d "@$t" "$f"
done
rsync -a --delete \
  --exclude=/target --exclude="/target-*" --exclude=/app/build \
  --exclude=.dart_tool --exclude=/app/linux/flutter/ephemeral \
  --exclude=/app/.flutter-plugins-dependencies \
  --exclude=/web/node_modules --exclude=/web/core-pkg \
  /stage/ /work/
'
(cd "$root" && git ls-files -z -c -o --exclude-standard |
  tar --null -T - --ignore-failed-read -cf - 2>/dev/null) |
  docker run --rm -i "${volumes[@]}" "$image" bash -c "$sync"

status=0
docker run --rm "${volumes[@]}" -w /work "$image" bash -c "$*" || status=$?

if [ -n "$out" ] && [ "$status" -eq 0 ]; then
  mkdir -p "$out"
  # The image, and so the bundle, has this computer's architecture.
  docker run --rm "${volumes[@]}" "$image" bash -c '
    case "$(uname -m)" in aarch64) arch=arm64 ;; *) arch=x64 ;; esac
    tar -czf - -C "/work/app/build/linux/$arch/release" bundle' \
    > "$out/ferrybeam-linux.tar.gz"
fi
exit "$status"
