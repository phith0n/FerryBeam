# 加载 FerryBeam 开发环境：. D:\pro\anysend\scripts\env.ps1
$env:ANDROID_HOME = "D:\program\android-sdk"
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
$env:JAVA_HOME = "C:\Program Files\Zulu\zulu-21"
$fbPaths = @(
  "$env:USERPROFILE\.cargo\bin",
  "D:\program\flutter\bin",
  "D:\program\adb\platform-tools",
  "$env:ANDROID_HOME\cmdline-tools\latest\bin",
  "D:\program\protobuf\bin",
  "$env:JAVA_HOME\bin"
)
foreach ($p in $fbPaths) { if (($env:PATH -split ';') -notcontains $p) { $env:PATH = "$p;$env:PATH" } }
$ndkRoot = Join-Path $env:ANDROID_HOME "ndk"
if (Test-Path $ndkRoot) {
  $ndk = Get-ChildItem $ndkRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1
  if ($ndk) { $env:ANDROID_NDK_HOME = $ndk.FullName; $env:ANDROID_NDK_ROOT = $ndk.FullName }
}
$env:PROTOC = "D:\program\protobuf\bin\protoc.exe"
