# Loads the FerryBeam development environment (macOS dev machine): source scripts/env-macos.sh
# How to install the tools: docs/development/getting-started.md (Prerequisites, Loading the environment).
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
export JAVA_HOME="$(/usr/libexec/java_home -v 21)"
export ANDROID_HOME=/opt/homebrew/share/android-commandlinetools
export ANDROID_SDK_ROOT="$ANDROID_HOME"
fb_ndk_ver=$(ls -1 "$ANDROID_HOME/ndk" 2>/dev/null | sort -r | head -1)
if [ -n "$fb_ndk_ver" ]; then
  export ANDROID_NDK_HOME="$ANDROID_HOME/ndk/$fb_ndk_ver"
  export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
fi
unset fb_ndk_ver
export PATH="$ANDROID_HOME/platform-tools:$ANDROID_HOME/cmdline-tools/latest/bin:$JAVA_HOME/bin:$PATH"
