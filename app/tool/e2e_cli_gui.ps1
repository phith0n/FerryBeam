# Command-line end <-> Windows GUI: pair, text both ways, files both ways,
# compare SHA-256. Unattended (acceptance item 7, PC part).
#
#   powershell -File tool\e2e_cli_gui.ps1 [-Cli <ferrybeam.exe>] [-Exe <app exe>] [-Policy offline]
#
# The CLI runs as a daemon (`ferrybeam run`) from its own data directory; the
# GUI joins with the CLI's ticket (`--join=`), the CLI accepts through
# `requests` / `accept`.
param(
  [string]$Cli = "$PSScriptRoot\..\..\target\release\ferrybeam.exe",
  [string]$Exe = "$PSScriptRoot\..\build\hooks\windows\ferrybeam.exe",
  [string]$Work = "$env:TEMP\fb-e2e-cli-gui",
  [string]$Policy,
  [int]$TimeoutSec = 300
)
$ErrorActionPreference = 'Stop'

# Never touch FerryBeam's official relay or server: the test-hooks app build
# never does, and the CLI is kept away from them by this variable.
$env:FERRYBEAM_NO_OFFICIAL_SERVICES = '1'
$Cli = (Resolve-Path $Cli).Path
$Exe = (Resolve-Path $Exe).Path
if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
New-Item -ItemType Directory -Force "$Work\src" | Out-Null
function Q([string]$s) { '"' + $s + '"' }
# Where a received file (or its .fbpart) lives: <data>\files\received\
# <author>-<seq>\<name> (docs/architecture/file-transfer.md, "Layout"). Returns a path even when
# nothing is there yet (Test-Path tells).
function Get-Received([string]$Data, [string]$Name) {
  $hit = Get-ChildItem -Path "$Data\files\received" -Filter $Name -File -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -eq $Name } | Sort-Object FullName | Select-Object -First 1
  if ($hit) { return $hit.FullName }
  "$Data\files\received\$Name"
}
function CliJson { param([Parameter(ValueFromRemainingArguments)] $rest)
  $out = & $Cli --data-dir "$Work\C" --json @rest
  ($out | Select-Object -Last 1) | ConvertFrom-Json
}
function Wait-Until([scriptblock]$Cond, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while (-not (& $Cond)) { if ((Get-Date) -gt $end) { return $false }; Start-Sleep -Milliseconds 300 }
  $true
}
function New-RandomFile([string]$Path, [int]$Mb) {
  $rng = [Security.Cryptography.RandomNumberGenerator]::Create(); $buf = New-Object byte[] (1MB)
  $fs = [IO.File]::Create($Path); for ($i = 0; $i -lt $Mb; $i++) { $rng.GetBytes($buf); $fs.Write($buf, 0, $buf.Length) }; $fs.Close()
  Get-Item $Path
}
$cliFile = New-RandomFile "$Work\src\from-cli-25M.bin" 25
$guiFile = New-RandomFile "$Work\src\from-gui-30M.bin" 30

$init = CliJson init --name CLI-PC
if ($Policy) { $null = CliJson set --relay-policy $Policy }
$daemon = Start-Process $Cli -PassThru -WindowStyle Hidden -ArgumentList @('--data-dir', (Q "$Work\C"), '--json', 'run') `
  -RedirectStandardOutput "$Work\cli-run.jsonl" -RedirectStandardError "$Work\cli-run.err"
if (-not (Wait-Until { Test-Path "$Work\C\cli-daemon.json" } 30)) { throw 'CLI daemon did not start' }
$ticket = (CliJson ticket).ticket
Write-Host "CLI $($init.device.id.Substring(0,10)) ready; ticket issued"

$guiArgs = @((Q "--data-dir=$Work\G"), '--device-name=GUI-PC', '--auto-download', '--log-timeline', '--locale=zh',
  '--window=1000x720', (Q "--test-log=$Work\G.log"), (Q "--shot-dir=$Work\shots"), "--join=$ticket",
  (Q '--send-text=hello CLI, this is the GUI'), (Q "--send-file=$($guiFile.FullName)"))
if ($Policy) { $guiArgs += "--policy=$Policy" }
$gui = Start-Process $Exe -PassThru -ArgumentList $guiArgs

# The command line end is asked only when it has other devices already; here it has none,
# so the pairing normally completes without a request (the GUI then logs 'joined in').
$accepted = Wait-Until {
  $r = CliJson requests
  if ($r.requests.Count -gt 0) { $null = CliJson accept $r.requests[0].request_id; $true }
  else { (Test-Path "$Work\G.log") -and ((Get-Content -Raw -Encoding UTF8 "$Work\G.log") -match 'joined in') }
} 60
Write-Host "CLI paired with the GUI (accepted where asked): $accepted"
$joined = Wait-Until { (Test-Path "$Work\G.log") -and ((Get-Content -Raw -Encoding UTF8 "$Work\G.log") -match 'joined in') } 60
Write-Host "GUI joined: $joined"

$null = CliJson text 'hello GUI, this is the CLI'
$null = CliJson send $cliFile.FullName
$t0 = Get-Date
$guiGot = Wait-Until { (Get-Content -Raw -Encoding UTF8 "$Work\G.log") -match 'download done from-cli-25M.bin' } $TimeoutSec
$cliGot = Wait-Until {
  $items = (CliJson timeline --limit 20).items
  @($items | Where-Object { $_.kind -eq 'file' -and $_.name -eq 'from-gui-30M.bin' -and $_.state -eq 'done' }).Count -gt 0
} $TimeoutSec
Write-Host "transfers finished after $([int]((Get-Date) - $t0).TotalSeconds) s (GUI got file: $guiGot, CLI got file: $cliGot)"

$items = (CliJson timeline --limit 20).items
$cliTexts = @($items | Where-Object { $_.kind -eq 'text' } | ForEach-Object { $_.text })
Write-Host "CLI timeline texts: $($cliTexts -join ' | ')"
foreach ($i in @($items | Where-Object { $_.kind -eq 'file' })) { Write-Host "CLI timeline file: $($i.name) state=$($i.state) done_path=$($i.done_path)" }
$devices = CliJson devices
foreach ($m in $devices.members) { Write-Host "CLI devices: $($m.name) state=$($m.state) self=$($m.is_self)" }
Write-Host "`n--- G.log"; Get-Content -Encoding UTF8 "$Work\G.log"

$ok = $guiGot -and $cliGot -and ($cliTexts -contains 'hello CLI, this is the GUI') -and
  ((Get-Content -Raw -Encoding UTF8 "$Work\G.log") -match 'hello GUI, this is the CLI')
foreach ($p in @(@($cliFile.FullName, (Get-Received "$Work\G" 'from-cli-25M.bin')), @($guiFile.FullName, (Get-Received "$Work\C" 'from-gui-30M.bin')))) {
  $h1 = (Get-FileHash -Algorithm SHA256 $p[0]).Hash
  $h2 = if (Test-Path $p[1]) { (Get-FileHash -Algorithm SHA256 $p[1]).Hash } else { 'MISSING' }
  if ($h1 -ne $h2) { $ok = $false }
  Write-Host ("{0,-18} {1} {2} {3}" -f (Split-Path -Leaf $p[0]), $h1, $h2, $(if ($h1 -eq $h2) { 'OK' } else { 'MISMATCH' }))
}

$null = & $Cli --data-dir "$Work\C" --json stop
Start-Sleep -Seconds 2
foreach ($p in @($gui, $daemon)) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force } }
Remove-Item -Recurse -Force "$Work\src", "$Work\C", "$Work\G" -ErrorAction SilentlyContinue
if ($ok) { Write-Host 'RESULT: PASS' } else { Write-Host 'RESULT: FAIL'; exit 1 }
