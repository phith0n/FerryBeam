# Two FerryBeam instances on this PC pair, exchange text and send files both
# ways (one file over 100 MB), unattended. Each instance runs from its own
# --data-dir (which also lifts the single-instance rule) and is driven by the
# test hooks in lib/dev/test_hooks.dart. Afterwards the script compares
# SHA-256 hashes of sent and received files and prints both logs.
#
#   powershell -File tool\e2e_windows.ps1 [-BigMb 120] [-ResumeMb 1024] [-SkipResume] [-Exe <path>] [-Keep]
#
# Milestone screenshots (the app's own rendering) go to <work>\shots\A|B.
param(
  [int]$BigMb = 120,
  [string]$Exe = "$PSScriptRoot\..\build\hooks\windows\ferrybeam.exe",
  [string]$Work = "$env:TEMP\fb-e2e-windows",
  [int]$TimeoutSec = 600,
  # Phase 2: the receiver is offline when the file is sent, is killed in the
  # middle of the transfer and restarted; the download must resume.
  [int]$ResumeMb = 1024,
  [switch]$SkipResume,
  # Relay policy for both instances, set before pairing (`offline` = LAN
  # only: no relay, no server; the ticket then carries direct addresses only).
  [string]$Policy,
  [switch]$Keep
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path

# A leftover instance from an earlier run that still uses this work dir would
# receive the new launch's arguments (or keep recreating its database), so
# stop those first.
Get-CimInstance Win32_Process -Filter "Name='ferrybeam.exe'" |
  Where-Object { $_.CommandLine -and $_.CommandLine.Contains($Work) } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 500

if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
$src = New-Item -ItemType Directory -Force "$Work\src"
$shots = "$Work\shots"

function New-RandomFile([string]$Path, [long]$Bytes) {
  $rng = [System.Security.Cryptography.RandomNumberGenerator]::Create()
  $buf = New-Object byte[] (1MB)
  $fs = [System.IO.File]::Create($Path)
  try {
    $left = $Bytes
    while ($left -gt 0) {
      $n = [Math]::Min($buf.Length, $left)
      $rng.GetBytes($buf)
      $fs.Write($buf, 0, $n)
      $left -= $n
    }
  } finally { $fs.Close() }
  Get-Item $Path
}

$small = New-RandomFile "$src\small-A.bin" (3MB)
$big = New-RandomFile "$src\big-A.bin" ([long]$BigMb * 1MB)
$back = New-RandomFile "$src\from-B.bin" (2MB + 12345)
Write-Host "test files: $($small.Length) / $($big.Length) / $($back.Length) bytes"

# Start-Process joins the list with spaces without quoting, so every
# argument that may contain a space is quoted here.
function Q([string]$s) { '"' + $s + '"' }
# Where a received file (or its .fbpart) lives: <data>\files\received\
# <author>-<seq>\<name> (docs/design.md 14.2); an older build's
# <data>\downloads\<name> as a fallback. Returns a path even when nothing is
# there yet (Test-Path tells).
function Get-Received([string]$Data, [string]$Name) {
  $hit = Get-ChildItem -Path "$Data\files\received" -Filter $Name -File -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -eq $Name } | Sort-Object FullName | Select-Object -First 1
  if ($hit) { return $hit.FullName }
  "$Data\downloads\$Name"
}
$common = @('--locale=zh', '--theme=light', '--window=1000x720', '--auto-download')
if ($Policy) { $common += "--policy=$Policy" }
$a = Start-Process $Exe -PassThru -ArgumentList (@(
    (Q "--data-dir=$Work\A"), '--device-name=PC-A', '--auto-accept', (Q "--ticket-out=$Work\ticket.txt"),
    (Q "--test-log=$Work\A.log"), (Q "--shot-dir=$shots\A"),
    (Q '--send-text=hello from A'), (Q "--send-file=$($small.FullName)"), (Q "--send-file=$($big.FullName)")
  ) + $common)

$deadline = (Get-Date).AddSeconds(60)
while (-not (Test-Path "$Work\ticket.txt")) {
  if ((Get-Date) -gt $deadline) { throw 'instance A wrote no ticket' }
  Start-Sleep -Milliseconds 300
}
$b = Start-Process $Exe -PassThru -ArgumentList (@(
    (Q "--data-dir=$Work\B"), '--device-name=PC-B', (Q "--join=@$Work\ticket.txt"),
    (Q "--test-log=$Work\B.log"), (Q "--shot-dir=$shots\B"),
    (Q '--send-text=hello from B'), (Q "--send-file=$($back.FullName)")
  ) + $common)

function Test-Done {
  $la = if (Test-Path "$Work\A.log") { Get-Content -Raw -Encoding UTF8 "$Work\A.log" } else { '' }
  $lb = if (Test-Path "$Work\B.log") { Get-Content -Raw -Encoding UTF8 "$Work\B.log" } else { '' }
  ($la -match 'download done from-B.bin') -and ($lb -match 'download done big-A.bin') -and ($lb -match 'download done small-A.bin')
}
$started = Get-Date
$deadline = $started.AddSeconds($TimeoutSec)
while (-not (Test-Done)) {
  if ((Get-Date) -gt $deadline) { Write-Warning 'timed out'; break }
  if ($a.HasExited -or $b.HasExited) { Write-Warning 'an instance exited'; break }
  Start-Sleep -Seconds 1
}
Start-Sleep -Seconds 3   # let the last milestone screenshots land
Write-Host "elapsed: $([int]((Get-Date) - $started).TotalSeconds) s"

Write-Host "`n--- A.log"; Get-Content -Encoding UTF8 "$Work\A.log"
Write-Host "`n--- B.log"; Get-Content -Encoding UTF8 "$Work\B.log"

Write-Host "`n--- SHA-256"
$pairs = @(
  @($small.FullName, (Get-Received "$Work\B" 'small-A.bin')),
  @($big.FullName, (Get-Received "$Work\B" 'big-A.bin')),
  @($back.FullName, (Get-Received "$Work\A" 'from-B.bin'))
)
$ok = $true
foreach ($p in $pairs) {
  $h1 = (Get-FileHash -Algorithm SHA256 $p[0]).Hash
  $h2 = if (Test-Path $p[1]) { (Get-FileHash -Algorithm SHA256 $p[1]).Hash } else { 'MISSING' }
  $same = $h1 -eq $h2
  if (-not $same) { $ok = $false }
  Write-Host ("{0,-14} {1} {2} {3}" -f (Split-Path -Leaf $p[0]), $h1, $h2, $(if ($same) { 'OK' } else { 'MISMATCH' }))
}

function Wait-Until([scriptblock]$Cond, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while (-not (& $Cond)) {
    if ((Get-Date) -gt $end) { return $false }
    Start-Sleep -Milliseconds 100
  }
  $true
}

if (-not $SkipResume) {
  Write-Host "`n=== phase 2: B offline at send time, killed mid-transfer, restarted"
  foreach ($p in @($a, $b)) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force } }
  Start-Sleep -Seconds 2
  $huge = New-RandomFile "$src\huge-A.bin" ([long]$ResumeMb * 1MB)
  $a = Start-Process $Exe -PassThru -ArgumentList (@(
      (Q "--data-dir=$Work\A"), (Q "--test-log=$Work\A2.log"), (Q "--shot-dir=$shots\A2"),
      (Q "--send-file=$($huge.FullName)")
    ) + $common)
  Start-Sleep -Seconds 5
  $bArgs = @((Q "--data-dir=$Work\B"), '--log-timeline') + $common
  $b = Start-Process $Exe -PassThru -ArgumentList ($bArgs + @((Q "--test-log=$Work\B2.log")))
  $third = [long]($huge.Length * 0.3)
  if (Wait-Until { $part = Get-Received "$Work\B" 'huge-A.bin.fbpart'; (Test-Path $part) -and ((Get-Item $part).Length -gt $third) } 180) {
    Stop-Process -Id $b.Id -Force
    Start-Sleep -Seconds 2
    # (Set inside the condition's own scope above; look it up again here.)
    $part = Get-Received "$Work\B" 'huge-A.bin.fbpart'
    $kept = (Get-Item $part).Length
    Write-Host "killed B with $kept of $($huge.Length) bytes in $part"
    $t0 = Get-Date
    $b = Start-Process $Exe -PassThru -ArgumentList ($bArgs + @((Q "--test-log=$Work\B3.log"), (Q "--shot-dir=$shots\B3")))
    $done = Wait-Until { (Test-Path "$Work\B3.log") -and ((Get-Content -Raw -Encoding UTF8 "$Work\B3.log") -match 'download done huge-A.bin') } $TimeoutSec
    Write-Host "resumed download finished: $done after $([int]((Get-Date) - $t0).TotalSeconds) s"
    Start-Sleep -Seconds 2
  } else {
    Write-Warning 'no partial file appeared on B'
    $ok = $false
  }
  Write-Host "`n--- A2.log"; if (Test-Path "$Work\A2.log") { Get-Content -Encoding UTF8 "$Work\A2.log" }
  Write-Host "`n--- B2.log"; if (Test-Path "$Work\B2.log") { Get-Content -Encoding UTF8 "$Work\B2.log" }
  Write-Host "`n--- B3.log"; if (Test-Path "$Work\B3.log") { Get-Content -Encoding UTF8 "$Work\B3.log" }
  $h1 = (Get-FileHash -Algorithm SHA256 $huge.FullName).Hash
  $target = Get-Received "$Work\B" 'huge-A.bin'
  $h2 = if (Test-Path $target) { (Get-FileHash -Algorithm SHA256 $target).Hash } else { 'MISSING' }
  if ($h1 -ne $h2) { $ok = $false }
  Write-Host ("{0,-14} {1} {2} {3}" -f 'huge-A.bin', $h1, $h2, $(if ($h1 -eq $h2) { 'OK' } else { 'MISMATCH' }))
}

foreach ($p in @($a, $b)) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force } }
Write-Host "`nscreenshots: $shots"
if (-not $Keep) {
  # Keep logs and screenshots, drop the bulky test data.
  Remove-Item -Recurse -Force "$Work\src", "$Work\A", "$Work\B" -ErrorAction SilentlyContinue
}
if ($ok) { Write-Host 'RESULT: PASS' } else { Write-Host 'RESULT: FAIL'; exit 1 }
