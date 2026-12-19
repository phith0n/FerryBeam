# 加载 FerryBeam 开发环境：source /d/pro/anysend/scripts/env.sh
export ANDROID_HOME='D:\program\android-sdk'
export ANDROID_SDK_ROOT="$ANDROID_HOME"
export JAVA_HOME='C:\Program Files\Zulu\zulu-21'
export PROTOC='D:\program\protobuf\bin\protoc.exe'
export PATH="$HOME/.cargo/bin:/d/program/flutter/bin:/d/program/adb/platform-tools:/d/program/android-sdk/cmdline-tools/latest/bin:/d/program/protobuf/bin:/c/Program Files/Zulu/zulu-21/bin:$PATH"
if [ -d /d/program/android-sdk/ndk ]; then
  fb_ndk_ver=$(ls -1 /d/program/android-sdk/ndk | sort -r | head -1)
  if [ -n "$fb_ndk_ver" ]; then
    ANDROID_NDK_HOME='D:\programndroid-sdk
dk'"$fb_ndk_ver"
    export ANDROID_NDK_HOME
    export ANDROID_NDK_ROOT="$ANDROID_NDK_HOME"
  fi
fi
