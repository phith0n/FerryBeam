# Real-radio check: the Windows test-hooks build and the phone's dev app pair
# and exchange a text with relays off. Touches only app.ferrybeam.dev.
param([switch]$SkipInstall, [int]$WaitSeconds = 120, [string]$Serial = '')
$ErrorActionPreference = 'Stop'
$Pkg = 'app.ferrybeam.dev'
$Activity = "$Pkg/app.ferrybeam.MainActivity"
$App = (Resolve-Path "$PSScriptRoot\..").Path
$Exe = "$App\build\hooks\windows-release\ferrybeam.exe"
$Apk = "$App\build\hooks\app-release-hooks.apk"
$W = "$env:TEMP\fb-ble-test"
$SerialArgs = @(if ($Serial) { '-s', $Serial })   # empty: adb picks ANDROID_SERIAL or the only device
function Adb { & adb.exe @SerialArgs @args }
function Has([string]$File, [string]$Pattern) { (Test-Path $File) -and ((Get-Content -Raw -Encoding UTF8 $File) -match $Pattern) }
function Wait-Until([scriptblock]$Cond, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while ((Get-Date) -lt $end) { if (& $Cond) { return $true }; Start-Sleep -Milliseconds 500 }
  $false
}

Get-Process ferrybeam -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $Exe } | Stop-Process -Force
Adb shell "am force-stop $Pkg" | Out-Null
# The log capture of an earlier run still holds phone.log.
Get-CimInstance Win32_Process -Filter "Name='adb.exe'" | Where-Object { $_.CommandLine -match 'logcat -v time --uid=' } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Seconds 1
if (Test-Path $W) { Remove-Item -Recurse -Force $W }
New-Item -ItemType Directory -Force $W | Out-Null

if (-not $SkipInstall) {
  $inst = Start-Process adb.exe -PassThru -WindowStyle Hidden -ArgumentList @($SerialArgs + @('install', '-r', "`"$Apk`"")) `
    -RedirectStandardOutput "$W\install.out" -RedirectStandardError "$W\install.err"
  if (-not $inst.WaitForExit(180000)) { Stop-Process -Id $inst.Id -Force; Write-Output 'INSTALL TIMEOUT (prompt on the phone?)'; exit 3 }
  $out = (Get-Content -Raw "$W\install.out") + (Get-Content -Raw "$W\install.err")
  Write-Output "install: $($out.Trim())"
  if ($out -notmatch 'Success') { exit 3 }
}
Adb shell "pm clear $Pkg" | Out-Null
foreach ($p in 'POST_NOTIFICATIONS', 'BLUETOOTH_SCAN', 'BLUETOOTH_ADVERTISE', 'BLUETOOTH_CONNECT') {
  Adb shell "pm grant $Pkg android.permission.$p" | Out-Null
}
$uid = (Adb shell "cmd package list packages -U $Pkg") -replace '.*uid:(\d+).*', '$1'
Adb logcat -c
$logcat = Start-Process adb.exe -PassThru -WindowStyle Hidden -ArgumentList @($SerialArgs + @('logcat', '-v', 'time', "--uid=$($uid.Trim())")) -RedirectStandardOutput "$W\phone.log"

$log = 'ferrybeam_core=debug'
$pc = Start-Process $Exe -PassThru -ArgumentList @("`"--data-dir=$W\A`"", '--device-name=PC-A', '--auto-accept', "`"--ticket-out=$W\ticket.txt`"",
  "`"--test-log=$W\A.log`"", '--auto-download', '--log-timeline', '--locale=zh', '--window=1000x720', '--policy=offline', "--log=$log", '--send-text=hello_from_pc')
if (-not (Wait-Until { Test-Path "$W\ticket.txt" } 60)) { Write-Output 'NO TICKET'; exit 4 }
$ticket = (Get-Content "$W\ticket.txt").Trim()
$t0 = Get-Date
Adb shell "am start -n $Activity --es fb_args '--join=$ticket --policy=offline --auto-download --log-timeline --log=$log --send-text=hello_from_pixel'" | Out-Null
$paired = Wait-Until { Has "$W\A.log" 'pairing accepted' } $WaitSeconds
$texts = Wait-Until { (Has "$W\A.log" 'hello_from_pixel') -and (Has "$W\phone.log" 'hello_from_pc') } 60
Write-Output "paired=$paired texts=$texts after $([int]((Get-Date) - $t0).TotalSeconds) s; pc pid $($pc.Id); logcat pid $($logcat.Id); work dir $W"
