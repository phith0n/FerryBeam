# Loads the FerryBeam development environment into this shell (Git Bash on Windows). From the repo root:
#   source scripts/env.sh
# Tool locations come from scripts/env.local.sh when it exists (git-ignored; see
# docs/development/getting-started.md), then from variables already set, then from the tools' default locations.
fb_scripts="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FB_EXTRA_PATHS=
[ -f "$fb_scripts/env.local.sh" ] && . "$fb_scripts/env.local.sh"
export ANDROID_HOME="${ANDROID_HOME:-${LOCALAPPDATA:-}/Android/Sdk}"   # Android Studio's default
export ANDROID_SDK_ROOT="$ANDROID_HOME"
fb_add() {   # moves $1 to the front of PATH
  [ -d "$1" ] || return 0
  local rest=":$PATH:"
  rest="${rest//:$1:/:}"; rest="${rest#:}"; rest="${rest%:}"
  PATH="$1${rest:+:$rest}"
}
# Lowest priority first: each one goes in front of the last.
[ -n "${JAVA_HOME:-}" ] && fb_add "$(cygpath -u "$JAVA_HOME")/bin"
[ -n "${PROTOC:-}" ] && fb_add "$(dirname "$(cygpath -u "$PROTOC")")"
fb_add "$(cygpath -u "$ANDROID_HOME")/cmdline-tools/latest/bin"
fb_add "$(cygpath -u "$ANDROID_HOME")/platform-tools"
[ -n "${FLUTTER_ROOT:-}" ] && fb_add "$(cygpath -u "$FLUTTER_ROOT")/bin"
fb_add "$HOME/.cargo/bin"
IFS=: read -r -a fb_extra <<<"$FB_EXTRA_PATHS"
for ((fb_i = ${#fb_extra[@]} - 1; fb_i >= 0; fb_i--)); do [ -n "${fb_extra[fb_i]}" ] && fb_add "${fb_extra[fb_i]}"; done
export PATH
fb_ndk_dir="$(cygpath -u "$ANDROID_HOME")/ndk"
if [ -d "$fb_ndk_dir" ]; then
  fb_ndk_ver=$(ls -1 "$fb_ndk_dir" | sort -r | head -1)
  if [ -n "$fb_ndk_ver" ]; then
    export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$fb_ndk_ver"
    export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
  fi
fi
unset fb_scripts fb_extra fb_i fb_ndk_dir fb_ndk_ver
unset -f fb_add
