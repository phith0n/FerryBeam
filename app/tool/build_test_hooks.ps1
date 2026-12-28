# Builds the variants the end-to-end scripts need and puts them where the
# scripts look by default:
#
#   build\hooks\windows\ferrybeam.exe          Windows debug build WITH test hooks
#   build\hooks\windows-release\ferrybeam.exe  (-WindowsRelease) Windows release build
#                                              WITH test hooks: optimised Rust, for speed tests
#   build\hooks\app-release-hooks.apk          Android release build WITH test hooks. It is
#                                              the separate app app.ferrybeam.dev ("FerryBeam
#                                              Dev"), installable next to the real FerryBeam
#   build\hooks\app-release-default.apk        Android release build without hooks
#                                              (app.ferrybeam). Only checked statically by
#                                              android_followup.ps1; never installed by it
#
# Test hooks (lib/dev/flags.dart) are the debug launch options --data-dir,
# --join, --send-file, --auto-accept, --shot ... They are compiled in only with
# --dart-define=FB_TEST_HOOKS=true; normal builds (`flutter build ...` without
# it) ignore all of them. Never hand a hooks build to users.
# A hooks build never contacts FerryBeam's official relay or server (main.dart
# starts the core with official_services off): left at its default, the relay
# is iroh's public one and no server is used. With -DevServer and -DevRelay (both)
# the hooks builds treat that private stack as the official service instead.
#
# Note: a Flutter *debug* build also builds the Rust core in debug (cargokit
# passes --release only for release/profile), so the default Windows hooks
# build is much slower at moving bytes than a release build.
#
#   powershell -File tool\build_test_hooks.ps1 [-SkipWindows] [-SkipAndroid] [-WindowsRelease]
#              [-DevServer <url> -DevRelay <url>]
param([switch]$SkipWindows, [switch]$SkipAndroid, [switch]$WindowsRelease, [string]$DevServer, [string]$DevRelay)
$ErrorActionPreference = 'Stop'
if ([bool]$DevServer -ne [bool]$DevRelay) { throw '-DevServer and -DevRelay go together' }
$hooks = @('--dart-define=FB_TEST_HOOKS=true')
if ($DevServer) { $hooks += "--dart-define=FB_DEV_SERVER=$DevServer", "--dart-define=FB_DEV_RELAY=$DevRelay" }
$app = (Resolve-Path "$PSScriptRoot\..").Path
Set-Location $app
$out = Join-Path $app 'build\hooks'
New-Item -ItemType Directory -Force $out | Out-Null
$apk = Join-Path $app 'build\app\outputs\flutter-apk\app-release.apk'

# Package name inside an APK, read with aapt2 from the Android SDK.
function Get-ApkPackage([string]$Path) {
  $aapt2 = Get-ChildItem "$env:ANDROID_HOME\build-tools\*\aapt2.exe" | Sort-Object FullName -Descending | Select-Object -First 1
  if (-not $aapt2) { throw 'aapt2 not found under $ANDROID_HOME\build-tools' }
  $badging = & $aapt2.FullName dump badging $Path 2>$null
  if (($badging | Select-Object -First 1) -match "package: name='([^']+)'") { $Matches[1] } else { throw "no package name in $Path" }
}

if (-not $SkipWindows) {
  flutter build windows --debug @hooks
  if ($LASTEXITCODE -ne 0) { throw 'Windows build failed' }
  $dst = Join-Path $out 'windows'
  if (Test-Path $dst) { Remove-Item -Recurse -Force $dst }
  Copy-Item -Recurse (Join-Path $app 'build\windows\x64\runner\Debug') $dst
  Write-Host "Windows (hooks): $dst\ferrybeam.exe"
  if ($WindowsRelease) {
    flutter build windows --release @hooks
    if ($LASTEXITCODE -ne 0) { throw 'Windows release build failed' }
    $dst = Join-Path $out 'windows-release'
    if (Test-Path $dst) { Remove-Item -Recurse -Force $dst }
    Copy-Item -Recurse (Join-Path $app 'build\windows\x64\runner\Release') $dst
    Write-Host "Windows release (hooks): $dst\ferrybeam.exe"
  }
}
if (-not $SkipAndroid) {
  flutter build apk --release --target-platform android-arm64
  if ($LASTEXITCODE -ne 0) { throw 'Android build failed' }
  $pkg = Get-ApkPackage $apk
  if ($pkg -ne 'app.ferrybeam') { throw "the build without hooks is $pkg, expected app.ferrybeam" }
  Copy-Item -Force $apk (Join-Path $out 'app-release-default.apk')
  flutter build apk --release --target-platform android-arm64 @hooks
  if ($LASTEXITCODE -ne 0) { throw 'Android build failed' }
  $pkg = Get-ApkPackage $apk
  if ($pkg -ne 'app.ferrybeam.dev') { throw "the hooks build is $pkg, expected app.ferrybeam.dev" }
  Copy-Item -Force $apk (Join-Path $out 'app-release-hooks.apk')
  Write-Host "Android: $out\app-release-hooks.apk (app.ferrybeam.dev), $out\app-release-default.apk (app.ferrybeam)"
}
