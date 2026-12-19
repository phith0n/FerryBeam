# Launches the built Windows app once per screenshot and lets it write a PNG
# of its own rendering (see lib/launch_options.dart). Nothing but FerryBeam's
# own pixels is captured.
#
# Needs the test-hook build (tool/build_test_hooks.ps1): --shot, --locale,
# --tab ... are ignored by normal builds.
# Usage:  powershell -File app/tool/shots.ps1
$ErrorActionPreference = 'Stop'
$app = Split-Path -Parent $PSScriptRoot
$exe = Join-Path $app "build\hooks\windows\ferrybeam.exe"
$out = Join-Path $app 'build\screenshots'
New-Item -ItemType Directory -Force $out | Out-Null

$shots = @(
  @{ name = 'windows-timeline-zh-light';  args = @('--locale=zh', '--theme=light', '--tab=0') },
  @{ name = 'windows-timeline-en-dark';   args = @('--locale=en', '--theme=dark', '--tab=0') },
  @{ name = 'windows-devices-zh-light';   args = @('--locale=zh', '--theme=light', '--tab=1') },
  @{ name = 'windows-devices-en-dark';    args = @('--locale=en', '--theme=dark', '--tab=1') },
  @{ name = 'windows-settings-zh-light';  args = @('--locale=zh', '--theme=light', '--tab=2') },
  @{ name = 'windows-settings-en-dark';   args = @('--locale=en', '--theme=dark', '--tab=2') },
  @{ name = 'windows-pairing-zh-light';   args = @('--locale=zh', '--theme=light', '--open=add') },
  @{ name = 'windows-narrow-timeline-zh'; args = @('--locale=zh', '--theme=light', '--tab=0', '--window=420x820') },
  @{ name = 'windows-narrow-devices-en-dark'; args = @('--locale=en', '--theme=dark', '--tab=1', '--window=420x820') }
)
foreach ($shot in $shots) {
  $png = Join-Path $out "$($shot.name).png"
  $all = $shot.args + @("--shot=$png", '--shot-delay-ms=2500', '--quit-after-shot', '--script=off', '--backend=fake')
  $p = Start-Process -FilePath $exe -ArgumentList $all -PassThru
  if (-not $p.WaitForExit(30000)) { $p.Kill(); Write-Warning "$($shot.name): timed out" }
  if (Test-Path $png) { Write-Host "ok  $png" } else { Write-Warning "missing $png" }
}
