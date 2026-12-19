# Bluetooth-only check on real hardware: the Windows test-hooks build and the
# phone's dev app (app.ferrybeam.dev) pair, exchange a text each way and a
# file each way with relays off. For it to prove anything the phone must have
# no network (Wi-Fi off, no SIM); the script reports the path the PC saw.
# Touches only app.ferrybeam.dev on the phone; changes no system setting.
#
#   powershell -File tool\ble_e2e.ps1 [-SkipInstall] [-MiB 1]
param([switch]$SkipInstall, [int]$MiB = 1, [string]$Serial = '41130DLJH001A7')
$ErrorActionPreference = 'Stop'
$Pkg = 'app.ferrybeam.dev'
if ($Pkg -ne 'app.ferrybeam.dev') { throw "refusing to touch package $Pkg" }
$Activity = "$Pkg/app.ferrybeam.MainActivity"
$App = (Resolve-Path "$PSScriptRoot\..").Path
$Exe = "$App\build\hooks\windows-release\ferrybeam.exe"
$Apk = "$App\build\hooks\app-release-hooks.apk"
$W = "$env:TEMP\fb-ble-e2e"
function Adb { & adb.exe -s $Serial @args }
function Has([string]$File, [string]$Pattern) { (Test-Path $File) -and ((Get-Content -Raw -Encoding UTF8 $File) -match $Pattern) }
function LastLine([string]$File, [string]$Pattern) {
  if (Test-Path $File) { (Select-String -Path $File -Pattern $Pattern -Encoding UTF8 | Select-Object -Last 1).Line }
}
function Wait-Until([scriptblock]$Cond, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $end) { if (& $Cond) { return $true }; Start-Sleep -Milliseconds 500 }
  $false
}
function Field([string]$Line, [string]$Key) { if ($Line -match "(?:^| )$([regex]::Escape($Key))=(\S+)") { $Matches[1] } else { '?' } }

Get-Process ferrybeam -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe } | Stop-Process -Force
Adb shell "am force-stop $Pkg" | Out-Null
Get-CimInstance Win32_Process -Filter "Name='adb.exe'" | Where-Object { $_.CommandLine -match 'logcat -v time --uid=' } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 1
if (Test-Path $W) { Remove-Item -Recurse -Force $W }
New-Item -ItemType Directory -Force "$W\src" | Out-Null

$wifi = (Adb shell ip -4 addr show wlan0) -join "`n"
$phoneNet = if ($wifi -match 'inet ') { 'Wi-Fi ON' } else { 'no Wi-Fi address' }
Write-Output "phone network: $phoneNet"

if (-not $SkipInstall) {
  $inst = Start-Process adb.exe -PassThru -WindowStyle Hidden -ArgumentList @('-s', $Serial, 'install', '-r', "`"$Apk`"") `
    -RedirectStandardOutput "$W\install.out" -RedirectStandardError "$W\install.err"
  if (-not $inst.WaitForExit(180000)) { Stop-Process -Id $inst.Id -Force; Write-Output 'INSTALL TIMEOUT (a prompt on the phone?)'; exit 3 }
  $out = (Get-Content -Raw "$W\install.out") + (Get-Content -Raw "$W\install.err")
  if ($out -notmatch 'Success') { Write-Output "install failed: $out"; exit 3 }
}
Adb shell "pm clear $Pkg" | Out-Null
foreach ($p in 'POST_NOTIFICATIONS', 'BLUETOOTH_SCAN', 'BLUETOOTH_ADVERTISE', 'BLUETOOTH_CONNECT') {
  Adb shell "pm grant $Pkg android.permission.$p" | Out-Null
}
$uid = ((Adb shell "cmd package list packages -U $Pkg") -replace '.*uid:(\d+).*', '$1').Trim()
Adb logcat -c
$logcat = Start-Process adb.exe -PassThru -WindowStyle Hidden -ArgumentList @('-s', $Serial, 'logcat', '-v', 'time', "--uid=$uid") -RedirectStandardOutput "$W\phone.log"

# PC -> phone: random bytes. Phone -> PC: the app's generated file, whose
# hash the PC can recompute.
$w2p = "$W\src\w2p.bin"
$bytes = New-Object byte[] ($MiB * 1MB); (New-Object Random 42).NextBytes($bytes); [IO.File]::WriteAllBytes($w2p, $bytes)
$w2pSha = (Get-FileHash -Algorithm SHA256 $w2p).Hash.ToLower()
Push-Location $App
& dart run tool/make_test_file.dart "$W\src\p2w-expected.bin" $MiB 9 | Out-Null
Pop-Location
$p2wSha = (Get-FileHash -Algorithm SHA256 "$W\src\p2w-expected.bin").Hash.ToLower()

$log = 'ferrybeam_core=debug'
$pc = Start-Process $Exe -PassThru -ArgumentList @("`"--data-dir=$W\A`"", '--device-name=PC-A', '--auto-accept', "`"--ticket-out=$W\ticket.txt`"",
  "`"--test-log=$W\A.log`"", '--auto-download', '--log-timeline', '--locale=zh', '--window=1000x720', '--policy=offline', "--log=$log",
  '--send-text=hello_from_pc', "`"--send-file=$w2p`"")
if (-not (Wait-Until { Test-Path "$W\ticket.txt" } 60)) { Write-Output 'NO TICKET'; exit 4 }
$ticket = (Get-Content "$W\ticket.txt").Trim()
$t0 = Get-Date
Adb shell "am start -n $Activity --es fb_args '--join=$ticket --policy=offline --auto-download --log-timeline --log=$log --send-text=hello_from_pixel --send-generated=p2w.bin:${MiB}:9'" | Out-Null

$paired = Wait-Until { (Has "$W\A.log" 'pairing accepted') -or (Has "$W\A.log" 'pairing_interrupted') } 90
$pairOk = (Has "$W\A.log" 'pairing accepted') -and -not (Has "$W\A.log" 'pairing_interrupted')
Write-Output "pair: host accepted=$pairOk ($([int]((Get-Date) - $t0).TotalSeconds) s)"
$texts = Wait-Until { (Has "$W\A.log" 'hello_from_pixel') -and (Has "$W\phone.log" 'hello_from_pc') } 90
Write-Output "texts both ways: $texts ($([int]((Get-Date) - $t0).TotalSeconds) s)"
$budget = 120 + $MiB * 60
$files = Wait-Until { (LastLine "$W\A.log" 'FB_TEST download done p2w\.bin ') -and (LastLine "$W\phone.log" 'FB_TEST download done w2p\.bin ') } $budget
$a = LastLine "$W\A.log" 'FB_TEST download done p2w\.bin '
$b = LastLine "$W\phone.log" 'FB_TEST download done w2p\.bin '
Write-Output "files both ways: $files ($([int]((Get-Date) - $t0).TotalSeconds) s)"
if ($a) { Write-Output ("phone -> PC: MiB/s=$(Field $a 'MiB/s') elapsed_ms=$(Field $a 'elapsed_ms') hash ok=" + ($a -match $p2wSha)) }
if ($b) { Write-Output ("PC -> phone: MiB/s=$(Field $b 'MiB/s') elapsed_ms=$(Field $b 'elapsed_ms') hash ok=" + ($b -match $w2pSha)) }
$core = "$W\A\logs\ferrybeam.log"
Write-Output '--- paths the PC saw'
Select-String -Path $core -Pattern 'peer path' -Encoding UTF8 | ForEach-Object { ($_.Line -replace '^\S+ (\S+) .*?(peer path.*)$', '$1 $2') } | Select-Object -Last 6
Write-Output "pc pid $($pc.Id); logcat pid $($logcat.Id); work dir $W (both apps left running)"
