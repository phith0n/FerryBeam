# Phone tests that need an unlocked Pixel on the same Wi-Fi as this PC.
# Runs unattended once the phone is awake and unlocked:
#
#   powershell -File tool\android_followup.ps1 [-Serial 41130DLJH001A7] [-Phases pair,flap,p2w,resume,offline,cli]
#
# Build first: tool\build_test_hooks.ps1 (all phases but 'security' need the test-hook APK).
#
# Phases (default: all, in this order):
#   security the NORMAL release APK ignores fb_args, refuses file:// and own-provider
#            shares, and its libapp.so has no hook strings. Works with the screen locked.
#   pair     fresh app data, Windows shows a ticket, the phone joins (fb_args --join),
#            text both ways
#   flap     path observation: Windows sends a 40 MiB file after 330 s idle, then twice
#            more 60 s apart; the phone downloads with iroh/core debug logs on.
#            Also the release-build speed (120 MiB right after pairing)
#   p2w      phone -> Windows: the phone generates a 110 MiB deterministic file
#            (--send-generated) and sends it; the PC regenerates it and compares
#   resume   Windows -> phone 300 MiB, `am force-stop` mid-way, restart, must finish;
#            then phone -> Windows 300 MiB with the Windows instance killed mid-way
#   offline  fresh pairing with both sides on the Offline policy (LAN only), text and
#            files both ways
#   cli      the command-line end pairs with the phone; text and files both ways
#
# Every phase writes to <Work>\<phase>\; a summary goes to <Work>\summary.txt and the
# evidence worth keeping is copied to app\docs\evidence\android-followup\.
# Only app.ferrybeam is touched on the phone (pm clear / pm grant / am start / am force-stop);
# test files are removed from Download/FerryBeam at the end.
param(
  [string]$Serial = '41130DLJH001A7',
  [string[]]$Phases = @('security', 'pair', 'flap', 'p2w', 'resume', 'offline', 'cli'),
  [string]$DefaultApk = "$PSScriptRoot\..\build\hooks\app-release-default.apk",
  [string]$Exe = "$PSScriptRoot\..\build\hooks\windows\ferrybeam.exe",
  [string]$Apk = "$PSScriptRoot\..\build\hooks\app-release-hooks.apk",
  [string]$Cli = "$PSScriptRoot\..\..\target\release\ferrybeam.exe",
  [string]$Work = "$env:TEMP\fb-android-followup",
  [switch]$SkipInstall
)
$ErrorActionPreference = 'Stop'
$Exe = (Resolve-Path $Exe).Path
$AppDir = (Resolve-Path "$PSScriptRoot\..").Path
$Evidence = "$AppDir\docs\evidence\android-followup"
$Pkg = 'app.ferrybeam'
$LogDirectives = 'iroh=debug,ferrybeam_core=debug'
$PhoneDl = '/sdcard/Download/FerryBeam'
if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
New-Item -ItemType Directory -Force "$Work\src", $Evidence | Out-Null
$summary = "$Work\summary.txt"

function Note([string]$s) { $line = "$(Get-Date -Format HH:mm:ss) $s"; Write-Host $line; Add-Content -Encoding utf8 $summary $line }
function Q([string]$s) { '"' + $s + '"' }
function Adb { & adb.exe -s $Serial @args }   # adb.exe: plain "adb" would call this function
function Wait-Until([scriptblock]$Cond, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while (-not (& $Cond)) { if ((Get-Date) -gt $end) { return $false }; Start-Sleep -Milliseconds 500 }
  $true
}
function Has([string]$File, [string]$Pattern) { (Test-Path $File) -and ((Get-Content -Raw -Encoding UTF8 $File) -match $Pattern) }
function New-RandomFile([string]$Path, [int]$Mb) {
  $rng = [Security.Cryptography.RandomNumberGenerator]::Create(); $buf = New-Object byte[] (1MB)
  $fs = [IO.File]::Create($Path); for ($i = 0; $i -lt $Mb; $i++) { $rng.GetBytes($buf); $fs.Write($buf, 0, $buf.Length) }; $fs.Close()
  Get-Item $Path
}
function Sha([string]$Path) { if (Test-Path $Path) { (Get-FileHash -Algorithm SHA256 $Path).Hash.ToLower() } else { 'missing' } }
function PhoneSha([string]$Name) { ((Adb shell sha256sum "'$PhoneDl/$Name'") -split '\s+')[0] }
function PhoneSize([string]$Name) { $o = Adb shell "stat -c %s '$PhoneDl/$Name' 2>/dev/null"; if ($o) { [long]$o } else { 0 } }
function Generated([string]$Path, [int]$Mb, [int]$Seed) {
  Push-Location $AppDir; try { & dart run tool\make_test_file.dart $Path $Mb $Seed | Out-Null } finally { Pop-Location }
  Sha $Path
}
function Compare-Hash([string]$What, [string]$A, [string]$B) {
  $ok = $A -eq $B -and $A -ne 'missing'
  Note ("hash {0}: {1} vs {2} {3}" -f $What, $A, $B, $(if ($ok) { 'OK' } else { 'MISMATCH' }))
  $ok
}

# Phone log: everything from the app's uid (FB_TEST lines, core / iroh logs).
$script:logcat = $null
function Start-PhoneLog([string]$File) {
  Stop-PhoneLog
  $uid = ((Adb shell pm list packages -U $Pkg) -replace '.*uid:', '').Trim()
  Adb logcat -c
  $script:logcat = Start-Process adb -PassThru -WindowStyle Hidden -ArgumentList @('-s', $Serial, 'logcat', '-v', 'time', "--uid=$uid") -RedirectStandardOutput $File
}
function Stop-PhoneLog { if ($script:logcat -and -not $script:logcat.HasExited) { Stop-Process -Id $script:logcat.Id -Force }; $script:logcat = $null }
function Start-Phone([string]$FbArgs) {
  Adb shell am force-stop $Pkg | Out-Null
  Adb shell "am start -n $Pkg/.MainActivity --es fb_args '$FbArgs'" | Out-Null
}
function Reset-Phone {
  Adb shell am force-stop $Pkg | Out-Null
  Adb shell pm clear $Pkg | Out-Null
  Adb shell pm grant $Pkg android.permission.POST_NOTIFICATIONS | Out-Null
}
$script:procs = @()
function Start-Pc([string]$Name, [string[]]$Extra) {
  $a = @((Q "--data-dir=$Work\$Name"), "--device-name=PC-$Name", '--auto-download', '--log-timeline', '--locale=zh',
    '--window=1000x720', (Q "--test-log=$Work\$Name.log"), "--log=$LogDirectives", (Q "--log-file=$Work\$Name-core.log")) + $Extra
  $p = Start-Process $Exe -PassThru -ArgumentList $a
  $script:procs += $p
  $p
}
function Stop-Pc($p) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force; Start-Sleep -Seconds 1 } }

# --------------------------------------------------------------- security (screen may be locked)
function Test-HookStrings([string]$ApkPath) {
  # Strings only the test-hook code contains; the AOT compiler drops them
  # when FB_TEST_HOOKS is off.
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $ApkPath).Path)
  try {
    $entry = $zip.GetEntry('lib/arm64-v8a/libapp.so')
    $ms = New-Object IO.MemoryStream; $st = $entry.Open(); $st.CopyTo($ms); $st.Close()
    $text = [Text.Encoding]::GetEncoding(28591).GetString($ms.ToArray())
  } finally { $zip.Dispose() }
  , @(@('FB_TEST', 'auto-accept', 'send-generated', 'ticket-out', 'test-log', 'TestHooks', 'FakeBackend') |
      Where-Object { $text.Contains($_) })
}
$results = [ordered]@{}
if ($Phases -contains 'security') {
  $inDefault = Test-HookStrings $DefaultApk
  $inHooks = Test-HookStrings $Apk
  Note "security: hook strings in the normal APK: [$($inDefault -join ', ')]; in the hooks APK: [$($inHooks -join ', ')]"
  Adb install -r (Resolve-Path $DefaultApk).Path | Out-Null
  Reset-Phone
  # Stream the app's log from the start: on a busy phone the ring buffer can
  # drop the start-up lines before a later `logcat -d`.
  Start-PhoneLog "$Work\phone-security.log"
  Start-Sleep -Seconds 1
  Adb shell "am start -n $Pkg/.MainActivity --es fb_args '--data-dir=/data/user/0/$Pkg/files/evil --auto-accept --log-timeline --ticket-out=/sdcard/Download/fb-evil-ticket.txt'" | Out-Null
  Start-Sleep -Seconds 12
  Adb shell "am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM 'file:///data/user/0/$Pkg/files/kek.bin' -n $Pkg/.MainActivity" | Out-Null
  Start-Sleep -Seconds 3
  Adb shell "am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM 'content://$Pkg.androidx-startup/x' -n $Pkg/.MainActivity" | Out-Null
  Start-Sleep -Seconds 3
  Start-Sleep -Seconds 2
  Stop-PhoneLog
  $log = Get-Content -Raw -Encoding UTF8 "$Work\phone-security.log"
  $ignored = ($log -match 'ignoring launch options') -and ($log -notmatch 'FB_TEST')
  $noTicket = -not ((Adb shell "ls /sdcard/Download/fb-evil-ticket.txt 2>/dev/null") -match 'fb-evil')
  $refused = ([regex]::Matches($log, 'refused 1 shared item')).Count
  Note "security: fb_args ignored=$ignored, no ticket file=$noTicket, shares refused=$refused of 2"
  $results.security = ($inDefault.Count -eq 0) -and ($inHooks.Count -gt 0) -and $ignored -and $noTicket -and ($refused -eq 2)
  Adb shell am force-stop $Pkg | Out-Null
}
if (-not ($Phases | Where-Object { $_ -ne 'security' })) {
  foreach ($k in $results.Keys) { Note ("RESULT {0}: {1}" -f $k, $(if ($results[$k]) { 'PASS' } else { 'FAIL' })) }
  Copy-Item $summary $Evidence
  return
}

# --------------------------------------------------------------- preflight
$power = (Adb shell dumpsys power) -join "`n"
$window = (Adb shell dumpsys window) -join "`n"
$wifi = (Adb shell ip -4 addr show wlan0) -join "`n"
if ($power -notmatch 'mWakefulness=Awake' -or $window -match 'isKeyguardShowing=true' -or $wifi -notmatch 'inet ') {
  Write-Error 'The phone must be awake, unlocked and on Wi-Fi. Nothing was changed.'
}
Note "phone ready: $((($wifi -split "`n") | Select-String 'inet ').Line.Trim())"
if (-not $SkipInstall) { Adb install -r (Resolve-Path $Apk).Path | Out-Null; Note 'test-hook release APK installed' }

# --------------------------------------------------------------- pair
if ($Phases -contains 'pair' -or $Phases -contains 'flap' -or $Phases -contains 'p2w' -or $Phases -contains 'resume') {
  Reset-Phone
  Start-PhoneLog "$Work\phone-main.log"
  $w = Start-Pc 'W' @('--auto-accept', (Q "--ticket-out=$Work\ticket.txt"), (Q '--send-text=你好，来自 Windows'))
  if (-not (Wait-Until { Test-Path "$Work\ticket.txt" } 60)) { throw 'no ticket' }
  $ticket = (Get-Content "$Work\ticket.txt").Trim()
  $t0 = Get-Date
  Start-Phone "--join=$ticket --auto-download --log-timeline --log=$LogDirectives --send-text=hello_Windows_from_Pixel"
  $paired = Wait-Until { Has "$Work\W.log" 'pairing accepted' } 90
  $texts = Wait-Until { (Has "$Work\W.log" 'hello_Windows_from_Pixel') -and (Has "$Work\phone-main.log" '你好，来自 Windows') } 90
  Note "pair: paired=$paired texts both ways=$texts ($([int]((Get-Date) - $t0).TotalSeconds) s)"
  $results.pair = $paired -and $texts
}

# --------------------------------------------------------------- flap (+ release speed)
if ($Phases -contains 'flap') {
  Stop-Pc $w
  $big = New-RandomFile "$Work\src\speed-120M.bin" 120
  $idle = New-RandomFile "$Work\src\idle-40M.bin" 40
  $w = Start-Pc 'W' @((Q "--send-file=$($big.FullName)"))
  $ok = Wait-Until { Has "$Work\phone-main.log" 'download done speed-120M.bin' } 300
  $line = (Select-String -Path "$Work\phone-main.log" -Pattern 'download done speed-120M.bin' | Select-Object -Last 1).Line
  Note "release speed W->P 120 MiB: $line"
  $ok = $ok -and (Compare-Hash 'speed-120M' (Sha $big.FullName) (PhoneSha 'speed-120M.bin'))
  Stop-Pc $w
  $w = Start-Pc 'W' @((Q "--send-file=$($idle.FullName)"), '--send-delay=330', '--send-rounds=3', '--send-interval=60')
  $flapOk = Wait-Until { @(Select-String -Path "$Work\phone-main.log" -Pattern 'download done idle-40M').Count -ge 3 } 900
  $asked = @(Select-String -Path "$Work\phone-main.log" -Pattern 'relay confirmation asked').Count
  Note "flap: 3 idle rounds done=$flapOk; relay confirmations asked on the phone: $asked"
  Select-String -Path "$Work\phone-main.log", "$Work\W.log" -Pattern 'FB_TEST (peer|before send|download done|upload|relay)' |
    ForEach-Object { $_.Line } | Set-Content -Encoding utf8 "$Work\flap-states.txt"
  $results.flap = $flapOk -and $asked -eq 0
  $results.speed = $ok
}

# --------------------------------------------------------------- phone -> PC
if ($Phases -contains 'p2w') {
  Start-Phone '--auto-download --log-timeline --send-generated=phone-110M.bin:110:11'
  # The phone only uploads here: its foreground service must still be up.
  # Look only after the entry exists (hashing done, upload starting), so a
  # service left over from earlier downloads cannot count.
  $null = Wait-Until { Has "$Work\phone-main.log" 'sent files .*phone-110M' } 120
  $fgs = Wait-Until { -not (Has "$Work\W.log" 'download done phone-110M.bin') -and
    ((Adb shell dumpsys activity services $Pkg) -match 'isForeground=true') } 30
  Note "p2w: foreground service seen while the phone was only uploading: $fgs"
  $results.upload_service = $fgs
  $ok = Wait-Until { Has "$Work\W.log" 'download done phone-110M.bin' } 300
  Note "p2w: $((Select-String -Path "$Work\W.log" -Pattern 'download done phone-110M.bin' | Select-Object -Last 1).Line)"
  $results.p2w = $ok -and (Compare-Hash 'phone-110M' (Generated "$Work\src\phone-110M.bin" 110 11) (Sha "$Work\W\downloads\phone-110M.bin"))
}

# --------------------------------------------------------------- resume both ways
if ($Phases -contains 'resume') {
  Stop-Pc $w
  $huge = New-RandomFile "$Work\src\resume-300M.bin" 300
  $w = Start-Pc 'W' @((Q "--send-file=$($huge.FullName)"))
  $part = 'resume-300M.bin.fbpart'
  if (Wait-Until { (PhoneSize $part) -gt 90MB } 300) {
    Adb shell am force-stop $Pkg | Out-Null
    Start-Sleep -Seconds 3
    Note "resume W->P: force-stopped the app with $(PhoneSize $part) bytes in $part"
    $t0 = Get-Date
    Start-Phone '--auto-download --log-timeline'
    $ok = Wait-Until { (PhoneSize 'resume-300M.bin') -eq $huge.Length } 300
    Note "resume W->P: finished=$ok $([int]((Get-Date) - $t0).TotalSeconds) s after restart"
    $results.resume_w2p = $ok -and (Compare-Hash 'resume-300M' (Sha $huge.FullName) (PhoneSha 'resume-300M.bin'))
  } else { Note 'resume W->P: no partial file appeared'; $results.resume_w2p = $false }

  Start-Phone '--auto-download --log-timeline --send-generated=phone-300M.bin:300:12'
  $wpart = "$Work\W\downloads\phone-300M.bin.fbpart"
  if (Wait-Until { (Test-Path $wpart) -and ((Get-Item $wpart).Length -gt 90MB) } 300) {
    Stop-Pc $w
    Note "resume P->W: killed the Windows instance with $((Get-Item $wpart).Length) bytes"
    $t0 = Get-Date
    $w = Start-Pc 'W' @()
    $ok = Wait-Until { Test-Path "$Work\W\downloads\phone-300M.bin" } 300
    Note "resume P->W: finished=$ok $([int]((Get-Date) - $t0).TotalSeconds) s after restart"
    $results.resume_p2w = $ok -and (Compare-Hash 'phone-300M' (Generated "$Work\src\phone-300M.bin" 300 12) (Sha "$Work\W\downloads\phone-300M.bin"))
  } else { Note 'resume P->W: no partial file appeared'; $results.resume_p2w = $false }
  Stop-Pc $w
}

# --------------------------------------------------------------- offline policy, fresh pairing
if ($Phases -contains 'offline') {
  Stop-Pc $w
  Reset-Phone
  Start-PhoneLog "$Work\phone-offline.log"
  $f = New-RandomFile "$Work\src\offline-W-30M.bin" 30
  $o = Start-Pc 'O' @('--policy=offline', '--auto-accept', (Q "--ticket-out=$Work\ticket-offline.txt"),
    (Q '--send-text=offline 你好'), (Q "--send-file=$($f.FullName)"))
  if (-not (Wait-Until { Test-Path "$Work\ticket-offline.txt" } 60)) { throw 'no offline ticket' }
  $ticket = (Get-Content "$Work\ticket-offline.txt").Trim()
  Start-Phone "--policy=offline --join=$ticket --auto-download --log-timeline --send-text=offline_hello_from_Pixel --send-generated=offline-P-30M.bin:30:13"
  $ok = Wait-Until { (Has "$Work\phone-offline.log" 'download done offline-W-30M.bin') -and (Has "$Work\O.log" 'download done offline-P-30M.bin') } 300
  $texts = (Has "$Work\phone-offline.log" 'offline 你好') -and (Has "$Work\O.log" 'offline_hello_from_Pixel')
  $relayNone = (Has "$Work\phone-offline.log" 'relay in use: none') -and (Has "$Work\O.log" 'relay in use: none')
  Note "offline: files=$ok texts=$texts no relay on either side=$relayNone"
  $h1 = Compare-Hash 'offline-W' (Sha $f.FullName) (PhoneSha 'offline-W-30M.bin')
  $h2 = Compare-Hash 'offline-P' (Generated "$Work\src\offline-P-30M.bin" 30 13) (Sha "$Work\O\downloads\offline-P-30M.bin")
  $results.offline = $ok -and $texts -and $relayNone -and $h1 -and $h2
  Stop-Pc $o
}

# --------------------------------------------------------------- command line <-> phone
if ($Phases -contains 'cli') {
  $CliExe = (Resolve-Path $Cli).Path
  function CliJson { param([Parameter(ValueFromRemainingArguments)] $rest)
    (& $CliExe --data-dir "$Work\C" --json @rest | Select-Object -Last 1) | ConvertFrom-Json }
  Reset-Phone
  Start-PhoneLog "$Work\phone-cli.log"
  $f = New-RandomFile "$Work\src\from-cli-25M.bin" 25
  $null = CliJson init --name CLI-PC
  $daemon = Start-Process $CliExe -PassThru -WindowStyle Hidden -ArgumentList @('--data-dir', (Q "$Work\C"), '--json', 'run') `
    -RedirectStandardOutput "$Work\cli-run.jsonl" -RedirectStandardError "$Work\cli-run.err"
  $null = Wait-Until { Test-Path "$Work\C\cli-daemon.json" } 30
  $ticket = (CliJson ticket).ticket
  Start-Phone "--join=$ticket --auto-download --log-timeline --send-text=hello_CLI_from_Pixel --send-generated=to-cli-25M.bin:25:14"
  $acc = Wait-Until { $r = CliJson requests; if ($r.requests.Count -gt 0) { $null = CliJson accept $r.requests[0].request_id; $true } else { $false } } 90
  $null = Wait-Until { Has "$Work\phone-cli.log" 'joined in' } 60
  $null = CliJson text 'hello Pixel, this is the CLI'
  $null = CliJson send $f.FullName
  $ok = Wait-Until { Has "$Work\phone-cli.log" 'download done from-cli-25M.bin' } 300
  $ok2 = Wait-Until { @((CliJson timeline --limit 30).items | Where-Object { $_.name -eq 'to-cli-25M.bin' -and $_.state -eq 'done' }).Count -gt 0 } 300
  $texts = (Has "$Work\phone-cli.log" 'hello Pixel, this is the CLI') -and
    (@((CliJson timeline --limit 30).items | Where-Object { $_.text -eq 'hello_CLI_from_Pixel' }).Count -gt 0)
  Note "cli: accepted=$acc phone got file=$ok cli got file=$ok2 texts=$texts"
  $h1 = Compare-Hash 'cli->phone' (Sha $f.FullName) (PhoneSha 'from-cli-25M.bin')
  $h2 = Compare-Hash 'phone->cli' (Generated "$Work\src\to-cli-25M.bin" 25 14) (Sha "$Work\C\downloads\to-cli-25M.bin")
  $results.cli = $acc -and $ok -and $ok2 -and $texts -and $h1 -and $h2
  $null = & $CliExe --data-dir "$Work\C" --json stop
  Start-Sleep -Seconds 2
  if (-not $daemon.HasExited) { Stop-Process -Id $daemon.Id -Force }
}

# --------------------------------------------------------------- evidence and cleanup
function Mask([string]$s) {
  # Public addresses of this network stay out of the repository.
  $s = [regex]::Replace($s, '\b(\d{1,3})\.(\d{1,3})\.\d{1,3}\.\d{1,3}\b', { param($m)
      $a = [int]$m.Groups[1].Value; $b = [int]$m.Groups[2].Value
      if ($a -eq 10 -or $a -eq 127 -or ($a -eq 192 -and $b -eq 168) -or ($a -eq 172 -and $b -ge 16 -and $b -le 31) -or ($a -eq 169 -and $b -eq 254)) { $m.Value } else { "$a.$b.x.x" } })
  [regex]::Replace($s, '\b(2[0-9a-f]{3}:[0-9a-f]{1,4}):[0-9a-f:]{3,}', '$1:x:x')
}
Stop-PhoneLog
foreach ($p in $script:procs) { Stop-Pc $p }
Get-ChildItem $Work -Filter *.log | ForEach-Object {
  # Keep the readable lines: test steps, path decisions, warnings.
  Select-String -Path $_.FullName -Pattern 'FB_TEST|_events::(path|conn)|holepunch|WARN|ERROR|network changed' |
    ForEach-Object { Mask $_.Line } | Set-Content -Encoding utf8 "$Evidence\$($_.BaseName).txt"
}
if (Test-Path "$Work\flap-states.txt") { Copy-Item "$Work\flap-states.txt" $Evidence }
foreach ($k in $results.Keys) { Note ("RESULT {0}: {1}" -f $k, $(if ($results[$k]) { 'PASS' } else { 'FAIL' })) }
Copy-Item $summary $Evidence
foreach ($n in @('speed-120M.bin', 'idle-40M*.bin', 'resume-300M.bin*', 'offline-W-30M.bin', 'from-cli-25M.bin')) {
  Adb shell "rm -f $PhoneDl/$n" | Out-Null
}
# Leave the normal build (no test hooks) on the phone, with fresh data.
Adb install -r (Resolve-Path $DefaultApk).Path | Out-Null
Reset-Phone
Adb shell am force-stop $Pkg | Out-Null
Remove-Item -Recurse -Force "$Work\src", "$Work\W", "$Work\O", "$Work\C" -ErrorAction SilentlyContinue
Note "evidence in $Evidence; raw logs in $Work"
