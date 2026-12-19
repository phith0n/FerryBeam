# Received files on Windows, unattended (docs/development/app.md, "Received
# files: preview, export and clipboard"):
# two instances on this PC; A sends a text file, a program, a file no app
# opens and a file over 100 MB. B downloads them into its own storage and,
# through the test hooks (the same calls a tap makes):
#
#   * saves every one with "Save as..." (the dialog's answer stands in as
#     <work>\saved\<name>);
#   * opens the program (our warning must appear; it must not run) and
#     answers "Show in folder"; opens the file no app handles ("no app"
#     dialog) and cancels;
#   * after saving the big file, answers "delete FerryBeam's copy".
#
# Then it checks the "from the Internet" mark (Zone.Identifier, ZoneId=3) on
# the received files and the saved copies, takes a screenshot of the storage
# settings, and finally starts B over as a new device and checks that its
# received files are gone while the saved copies stay.
#
#   powershell -File tool\e2e_windows_files.ps1 [-Exe <hooks build>] [-Keep]
#
# The "program" is a copy of the system's charmap.exe (harmless; a window
# would show if it ever ran, and a process named after the copy would exist).
param(
  [string]$Exe = "$PSScriptRoot\..\build\hooks\windows\ferrybeam.exe",
  [string]$Work = "$env:TEMP\fb-e2e-files",
  [int]$BigMb = 120,
  [int]$TimeoutSec = 240,
  [switch]$Keep
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
Get-CimInstance Win32_Process -Filter "Name='ferrybeam.exe'" |
  Where-Object { $_.CommandLine -and $_.CommandLine.Contains($Work) } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 500
if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
$src = New-Item -ItemType Directory -Force "$Work\src"
$saved = "$Work\saved"
$shots = "$Work\shots"

function Q([string]$s) { '"' + $s + '"' }
function Zone([string]$Path) {
  try { (Get-Content -LiteralPath $Path -Stream Zone.Identifier -Raw -ErrorAction Stop) } catch { $null }
}
function Wait-Log([string]$Log, [string[]]$Patterns, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $end) {
    $text = if (Test-Path $Log) { Get-Content -Raw -Encoding UTF8 $Log } else { '' }
    $missing = @($Patterns | Where-Object { $text -notmatch $_ })
    if ($missing.Count -eq 0) { return $true }
    Start-Sleep -Milliseconds 500
  }
  Write-Warning "still missing in ${Log}: $($missing -join ' | ')"
  $false
}
function Get-Received([string]$Data, [string]$Name) {
  Get-ChildItem -Path "$Data\files\received" -Filter $Name -File -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -eq $Name } | Select-Object -First 1 -ExpandProperty FullName
}

# Test files.
$txt = "$src\hello.txt"; [IO.File]::WriteAllText($txt, "hello from A`r`n")
$prog = "$src\tool.exe"; Copy-Item "$env:SystemRoot\System32\charmap.exe" $prog
$noapp = "$src\data.fbnoapp"; [IO.File]::WriteAllBytes($noapp, [byte[]](1..200))
$big = "$src\big.bin"
$rng = [Security.Cryptography.RandomNumberGenerator]::Create(); $buf = New-Object byte[] (1MB)
$fs = [IO.File]::Create($big); for ($i = 0; $i -lt $BigMb; $i++) { $rng.GetBytes($buf); $fs.Write($buf, 0, $buf.Length) }; $fs.Close()
# Opens in an Explorer window (built-in association), which is easy to find
# and close again: the ordinary "open with the default program" path.
$zip = "$src\pack.zip"; Compress-Archive -Path $txt -DestinationPath $zip
$files = @($txt, $prog, $noapp, $zip, $big)
$names = $files | ForEach-Object { Split-Path -Leaf $_ }
foreach ($f in $files) { if (Zone $f) { throw "test file already marked: $f" } }

$common = @('--locale=zh', '--theme=light', '--window=1000x720')
$a = Start-Process $Exe -PassThru -ArgumentList (@(
    (Q "--data-dir=$Work\A"), '--device-name=PC-A', '--auto-accept', (Q "--ticket-out=$Work\ticket.txt"),
    (Q "--test-log=$Work\A.log")) + ($files | ForEach-Object { Q "--send-file=$_" }) + $common)
$end = (Get-Date).AddSeconds(60)
while (-not (Test-Path "$Work\ticket.txt")) { if ((Get-Date) -gt $end) { throw 'A wrote no ticket' }; Start-Sleep -Milliseconds 300 }

$bArgs = @((Q "--data-dir=$Work\B"), '--device-name=PC-B') + $common
$b = Start-Process $Exe -PassThru -ArgumentList ($bArgs + @(
    (Q "--join=@$Work\ticket.txt"), '--auto-download', '--log-timeline',
    (Q "--test-log=$Work\B.log"), (Q "--shot-dir=$shots\B"),
    (Q "--save-received-to=$saved"),
    '--open-received=tool.exe', '--open-received=data.fbnoapp', '--open-received=pack.zip',
    '--dialog-choice=tool.exe=reveal', '--dialog-choice=data.fbnoapp=cancel', '--dialog-choice=big.bin=free'))

$patterns = @($names | ForEach-Object { "saved $([regex]::Escape($_)):" }) +
  @('open tool\.exe: finished', 'open data\.fbnoapp: finished', 'open pack\.zip: finished')
$finished = Wait-Log "$Work\B.log" $patterns $TimeoutSec
Start-Sleep -Seconds 2
$ok = $finished
$log = Get-Content -Raw -Encoding UTF8 "$Work\B.log"
Write-Host "`n--- B.log"; Write-Host $log

function Check([bool]$Cond, [string]$What) {
  Write-Host ("{0}  {1}" -f $(if ($Cond) { 'ok  ' } else { 'FAIL' }), $What)
  if (-not $Cond) { $script:ok = $false }
}
$mark = "[ZoneTransfer]`r`nZoneId=3`r`n"
Write-Host "`n--- checks"
foreach ($f in $files) {
  $name = Split-Path -Leaf $f
  $copy = Join-Path $saved $name
  Check (Test-Path $copy) "$name saved to $copy"
  if (Test-Path $copy) {
    Check ((Get-FileHash $copy).Hash -eq (Get-FileHash $f).Hash) "$name saved copy is identical"
    Check ((Zone $copy) -eq $mark) "$name saved copy carries ZoneId=3"
  }
  Check ($null -eq (Zone $f)) "$name sender's original has no mark"
  $inside = Get-Received "$Work\B" $name
  if ($name -eq 'big.bin') {
    Check ($null -eq $inside) 'big.bin: FerryBeam''s copy deleted after "delete from FerryBeam"'
    Check ($log -match 'save big\.bin: waiting, dialog open=true') 'big.bin: asked whether to delete FerryBeam''s copy'
  } else {
    Check ($null -ne $inside) "$name kept inside B's storage"
    if ($inside) { Check ((Zone $inside) -eq $mark) "$name inside B's storage carries ZoneId=3 ($inside)" }
  }
}
Check ($log -match 'open tool\.exe: waiting, dialog open=true') 'tool.exe: our warning was shown'
Check ($log -match 'open tool\.exe: answered reveal') 'tool.exe: answered "Show in folder"'
Check ($null -eq (Get-Process -Name tool -ErrorAction SilentlyContinue)) 'tool.exe never ran (no process named "tool")'
Check ($log -match 'open data\.fbnoapp: waiting, dialog open=true') 'data.fbnoapp: "no app" dialog shown'
Check ($log -match 'open pack\.zip: finished without a dialog') 'pack.zip: opened with its default program, no dialog'
Check ($log -notmatch 'open hello\.txt') 'hello.txt not opened (would start the default editor)'

# "Show in folder" opened an Explorer window on B's received folder; report
# and close it (only windows showing the test's work directory).
$shell = New-Object -ComObject Shell.Application
$revealed = @($shell.Windows() | Where-Object {
    try { $_.Document.Folder.Self.Path -like "$Work\B\files\received*" } catch { $false } })
Check ($revealed.Count -ge 1) "Explorer shows B's received folder ($($revealed | ForEach-Object { $_.Document.Folder.Self.Path }))"
$zipWindows = @($shell.Windows() | Where-Object {
    try { $_.Document.Folder.Self.Path -like "$Work\B\files\received\*pack.zip" } catch { $false } })
Check ($zipWindows.Count -ge 1) "Explorer opened the received pack.zip ($($zipWindows | ForEach-Object { $_.Document.Folder.Self.Path }))"
foreach ($w in $revealed + $zipWindows) { $w.Quit() }

# Storage settings (zh), B's own rendering.
Stop-Process -Id $b.Id -Force; Start-Sleep -Seconds 2
$shot = "$shots\storage-settings.png"
$b = Start-Process $Exe -PassThru -ArgumentList ($bArgs[0..1] + @('--locale=zh', '--theme=light', '--window=1000x1300',
    '--tab=2', (Q "--shot=$shot"), '--shot-delay-ms=5000', '--quit-after-shot'))
$null = $b.WaitForExit(60000)
Check (Test-Path $shot) "storage settings screenshot $shot"

# Start over as a new device: received files go, saved copies stay.
$before = @(Get-ChildItem "$Work\B\files\received" -File -Recurse -ErrorAction SilentlyContinue).Count
$b = Start-Process $Exe -PassThru -ArgumentList ($bArgs + @('--reset-after-downloads=0',
    (Q "--test-log=$Work\B-reset.log"), (Q "--shot-dir=$shots\B-reset")))
$reset = Wait-Log "$Work\B-reset.log" @('reset (done|failed)') 60
$null = Wait-Log "$Work\B-reset.log" @('shot .*after-reset') 15
$resetLog = if (Test-Path "$Work\B-reset.log") { Get-Content -Raw -Encoding UTF8 "$Work\B-reset.log" } else { '' }
Write-Host "`n--- B-reset.log"; Write-Host $resetLog
$after = @(Get-ChildItem "$Work\B\files\received" -File -Recurse -ErrorAction SilentlyContinue).Count
Check ($reset -and $resetLog -match 'reset done: 0 received') "start over: received files $before -> $after"
Check (@($names | Where-Object { Test-Path (Join-Path $saved $_) }).Count -eq $names.Count) 'saved copies untouched by starting over'

foreach ($p in @($a, $b)) { if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force } }
Write-Host "`nscreenshots: $shots"
if (-not $Keep) { Remove-Item -Recurse -Force "$Work\src", "$Work\A", "$Work\B", $saved -ErrorAction SilentlyContinue }
if ($ok) { Write-Host 'RESULT: PASS' } else { Write-Host 'RESULT: FAIL'; exit 1 }
