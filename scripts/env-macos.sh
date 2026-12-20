# Loads the FerryBeam development environment (macOS dev machine): source scripts/env-macos.sh
# How to install the tools: docs/development/getting-started.md (Prerequisites, Loading the environment).
# Each tool is optional: one that is not installed is skipped (macOS and iOS builds need neither the JDK nor the
# Android SDK). Sourcing never fails, also from a script running under `set -euo pipefail`.
if [ -f "$HOME/.cargo/env" ]; then
  . "$HOME/.cargo/env"
fi
if fb_java_home="$(/usr/libexec/java_home -v 21 2>/dev/null)" && [ -n "$fb_java_home" ]; then
  export JAVA_HOME="$fb_java_home"
  export PATH="$JAVA_HOME/bin:$PATH"
fi
if [ -d /opt/homebrew/share/android-commandlinetools ]; then
  export ANDROID_HOME=/opt/homebrew/share/android-commandlinetools
  export ANDROID_SDK_ROOT="$ANDROID_HOME"
  # Newest NDK: the last name in sort order. `tail` reads all its input, so the pipeline cannot fail on SIGPIPE.
  if [ -d "$ANDROID_HOME/ndk" ] &&
    fb_ndk_ver="$(command ls -1 "$ANDROID_HOME/ndk" | sort | tail -n 1)" && [ -n "$fb_ndk_ver" ]; then
    export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$fb_ndk_ver"
    export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
  fi
  export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/cmdline-tools/latest/bin:$PATH"
fi
unset fb_java_home fb_ndk_ver
