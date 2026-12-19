# Builds the variants the end-to-end scripts need and puts them where the
# scripts look by default:
#
#   build\hooks\windows\ferrybeam.exe      Windows debug build WITH test hooks
#   build\hooks\app-release-hooks.apk      Android release build WITH test hooks
#   build\hooks\app-release-default.apk    Android release build without hooks
#                                          (android_followup.ps1 checks that it
#                                          ignores fb_args and file:// shares)
#
# Test hooks (lib/dev/flags.dart) are the debug launch options --data-dir,
# --join, --send-file, --auto-accept, --shot ... They are compiled in only with
# --dart-define=FB_TEST_HOOKS=true; normal builds (`flutter build ...` without
# it) ignore all of them. Never hand a hooks build to users.
#
#   powershell -File tool\build_test_hooks.ps1 [-SkipWindows] [-SkipAndroid]
param([switch]$SkipWindows, [switch]$SkipAndroid)
$ErrorActionPreference = 'Stop'
$app = (Resolve-Path "$PSScriptRoot\..").Path
Set-Location $app
$out = Join-Path $app 'build\hooks'
New-Item -ItemType Directory -Force $out | Out-Null
$apk = Join-Path $app 'build\app\outputs\flutter-apk\app-release.apk'
if (-not $SkipWindows) {
  flutter build windows --debug --dart-define=FB_TEST_HOOKS=true
  if ($LASTEXITCODE -ne 0) { throw 'Windows build failed' }
  $dst = Join-Path $out 'windows'
  if (Test-Path $dst) { Remove-Item -Recurse -Force $dst }
  Copy-Item -Recurse (Join-Path $app 'build\windows\x64\runner\Debug') $dst
  Write-Host "Windows (hooks): $dst\ferrybeam.exe"
}
if (-not $SkipAndroid) {
  flutter build apk --release --target-platform android-arm64
  if ($LASTEXITCODE -ne 0) { throw 'Android build failed' }
  Copy-Item -Force $apk (Join-Path $out 'app-release-default.apk')
  flutter build apk --release --target-platform android-arm64 --dart-define=FB_TEST_HOOKS=true
  if ($LASTEXITCODE -ne 0) { throw 'Android build failed' }
  Copy-Item -Force $apk (Join-Path $out 'app-release-hooks.apk')
  Write-Host "Android: $out\app-release-hooks.apk, $out\app-release-default.apk"
}
