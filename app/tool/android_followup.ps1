# Phone tests that need an unlocked Pixel on the same Wi-Fi as this PC.
# Runs unattended once the phone is awake and unlocked:
#
#   powershell -Command "& '.\tool\android_followup.ps1' [-Serial <adb serial>] [-Phases pair,speed,flap,p2w,resume,offline,cli]"
#
# Build first: tool\build_test_hooks.ps1 [-WindowsRelease].
#
# ONLY the separate test app app.ferrybeam.dev ("FerryBeam Dev", the build with
# test hooks) is installed and touched on the phone: pm clear / pm grant /
# am start / am force-stop / logcat. The real FerryBeam (app.ferrybeam) may be
# someone's everyday app with its own signature and data; this script never
# installs, clears, stops or starts it, and refuses to run if it would.
#
# Received files live inside the app (no PC can read them on a release build),
# so the dev app's test hooks log progress and the SHA-256 of every received
# file (`FB_TEST download progress …`, `FB_TEST download done … sha256=…`);
# the phone side is checked from those lines.
#
# Phases (default: all, in this order):
#   security static checks of the NORMAL release APK (app.ferrybeam): package name,
#            no hook strings in libapp.so, the Kotlin side compiled without hooks.
#            It is NOT installed (it would replace the owner's FerryBeam), so its
#            behaviour on the phone is not tested here. On the dev app: file:// and
#            own-provider shares are refused (same code as the normal app).
#   pair     fresh dev-app data, Windows shows a ticket, the phone joins (fb_args --join),
#            text both ways
#   speed    release-build speed, both directions, -SpeedRuns times each (median),
#            core logs at the normal level; with every Windows build given in -SpeedExes
#   flap     path observation: Windows sends a 40 MiB file after 330 s idle, then twice
#            more 60 s apart; both sides with iroh/core debug logs
#   p2w      phone -> Windows: the phone generates a 110 MiB deterministic file
#            (--send-generated) and sends it; the PC regenerates it and compares
#   resume   Windows -> phone 300 MiB, `am force-stop` mid-way, restart, must finish;
#            then phone -> Windows 300 MiB with the Windows instance killed mid-way
#            (when to kill is read from the Windows hooks' `download progress` lines).
#            `resume_w2p` / `resume_p2w` run one direction only.
#   offline  fresh pairing with both sides on the Offline policy (LAN only), text and
#            files both ways
#   cli      the command-line end pairs with the phone; text and files both ways
#
# Every phase writes to <Work>; a summary goes to <Work>\summary.txt and the
# evidence worth keeping is copied to app\build\evidence\android-followup\.
# At the end the dev app's data is cleared (its test files go with it); the dev
# app itself stays installed.
param(
  [string]$Serial = '',   # adb serial; empty: ANDROID_SERIAL or the only connected device
  [string[]]$Phases = @('security', 'pair', 'speed', 'flap', 'p2w', 'resume', 'offline', 'cli'),
  [string]$DefaultApk = "$PSScriptRoot\..\build\hooks\app-release-default.apk",
  [string]$Exe = "$PSScriptRoot\..\build\hooks\windows\ferrybeam.exe",
  [string[]]$SpeedExes = @("$PSScriptRoot\..\build\hooks\windows-release\ferrybeam.exe", "$PSScriptRoot\..\build\hooks\windows\ferrybeam.exe"),
  [int]$SpeedRuns = 3,
  [int]$SpeedMiB = 120,
  [string]$Apk = "$PSScriptRoot\..\build\hooks\app-release-hooks.apk",
  [string]$Cli = "$PSScriptRoot\..\..\target\release\ferrybeam.exe",
  [string]$Work = "$env:TEMP\fb-android-followup",
  [switch]$SkipInstall
)
$ErrorActionPreference = 'Stop'

# Never touch FerryBeam's official relay or server: the test-hooks app build
# never does, and the CLI is kept away from them by this variable.
$env:FERRYBEAM_NO_OFFICIAL_SERVICES = '1'

# --------------------------------------------------------------- the one package we may touch
$Pkg = 'app.ferrybeam.dev'
if ($Pkg -ne 'app.ferrybeam.dev') { Write-Error "refusing to touch package $Pkg"; exit 2 }
# The Kotlin classes keep the package app.ferrybeam; only the application ID differs.
$Activity = "$Pkg/app.ferrybeam.MainActivity"

$Exe = (Resolve-Path $Exe).Path
$AppDir = (Resolve-Path "$PSScriptRoot\..").Path
$Evidence = "$AppDir\build\evidence\android-followup"
$LogDirectives = 'iroh=debug,ferrybeam_core=debug'
if (Test-Path $Work) { Remove-Item -Recurse -Force $Work }
New-Item -ItemType Directory -Force "$Work\src", $Evidence | Out-Null
$summary = "$Work\summary.txt"

function Note([string]$s) { $line = "$(Get-Date -Format HH:mm:ss) $s"; Write-Host $line; Add-Content -Encoding utf8 $summary $line }
function Q([string]$s) { '"' + $s + '"' }
$SerialArgs = @(if ($Serial) { '-s', $Serial })   # empty: adb picks ANDROID_SERIAL or the only device
function Adb { & adb.exe @SerialArgs @args }   # adb.exe: plain "adb" would call this function
function AdbPkg([string]$Command) {
  # Every package-level command goes through here: the package is always $Pkg.
  if ($Pkg -ne 'app.ferrybeam.dev') { throw "refusing: $Command on $Pkg" }
  Adb shell "$Command $Pkg" | Out-Null
}
function Wait-Until([scriptblock]$Cond, [int]$Seconds) {
  $end = (Get-Date).AddSeconds($Seconds)
  while (-not (& $Cond)) { if ((Get-Date) -gt $end) { return $false }; Start-Sleep -Milliseconds 500 }
  $true
}
function Has([string]$File, [string]$Pattern) { (Test-Path $File) -and ((Get-Content -Raw -Encoding UTF8 $File) -match $Pattern) }
function LastLine([string]$File, [string]$Pattern) {
  if (-not (Test-Path $File)) { return $null }
  (Select-String -Path $File -Pattern $Pattern -Encoding UTF8 | Select-Object -Last 1).Line
}
function New-RandomFile([string]$Path, [int]$Mb) {
  $rng = [Security.Cryptography.RandomNumberGenerator]::Create(); $buf = New-Object byte[] (1MB)
  $fs = [IO.File]::Create($Path); for ($i = 0; $i -lt $Mb; $i++) { $rng.GetBytes($buf); $fs.Write($buf, 0, $buf.Length) }; $fs.Close()
  Get-Item $Path
}
function Sha([string]$Path) { if ($Path -and (Test-Path $Path)) { (Get-FileHash -Algorithm SHA256 $Path).Hash.ToLower() } else { 'missing' } }
function Generated([string]$Path, [int]$Mb, [int]$Seed) {
  Push-Location $AppDir; try { & dart run tool\make_test_file.dart $Path $Mb $Seed | Out-Null } finally { Pop-Location }
  Sha $Path
}
function Compare-Hash([string]$What, [string]$A, [string]$B) {
  $ok = $A -eq $B -and $A -ne 'missing'
  Note ("hash {0}: {1} vs {2} {3}" -f $What, $A, $B, $(if ($ok) { 'OK' } else { 'MISMATCH' }))
  $ok
}
function DoneLine([string]$Log, [string]$Name) { LastLine $Log "FB_TEST download done $([regex]::Escape($Name)) " }
# SHA-256 the phone's test hooks logged for a received file.
function PhoneSha([string]$Name) {
  $l = DoneLine $script:phoneLog $Name
  if ($l -match 'sha256=([0-9a-f]{64})') { $Matches[1] } else { 'missing' }
}
# Bytes of a download in progress, from the hooks' progress lines (once a second).
function Received([string]$Log, [string]$Name) {
  $l = LastLine $Log "FB_TEST download progress $([regex]::Escape($Name)) "
  if ($l -match 'received=(\d+)') { [long]$Matches[1] } else { 0 }
}
function PhoneReceived([string]$Name) { Received $script:phoneLog $Name }
# Where a Windows instance saved a file (`saved=` in its hooks log).
function PcSaved([string]$Log, [string]$Name) {
  $l = DoneLine $Log $Name
  if ($l -match 'saved=(.+)$') { $Matches[1].Trim() } else { $null }
}
function Field([string]$Line, [string]$Key) { if ($Line -match "(?:^| )$([regex]::Escape($Key))=(\S+)") { $Matches[1] } else { '?' } }
function Median([double[]]$xs) { $s = @($xs | Sort-Object); if ($s.Count -eq 0) { return 0 }; $s[[int][math]::Floor(($s.Count - 1) / 2)] }

# Phone log: everything from the dev app's uid (FB_TEST lines, core / iroh logs).
$script:logcat = $null
$script:phoneLog = $null
function Start-PhoneLog([string]$File) {
  Stop-PhoneLog
  $uid = ((Adb shell pm list packages -U $Pkg) | Where-Object { $_ -match "^package:$([regex]::Escape($Pkg)) " }) -replace '.*uid:', ''
  if (-not $uid) { throw "$Pkg is not installed" }
  Adb logcat -c
  $script:logcat = Start-Process adb.exe -PassThru -WindowStyle Hidden -ArgumentList @($SerialArgs + @('logcat', '-v', 'time', "--uid=$($uid.Trim())")) -RedirectStandardOutput $File
  $script:phoneLog = $File
}
function Stop-PhoneLog { if ($script:logcat -and -not $script:logcat.HasExited) { Stop-Process -Id $script:logcat.Id -Force }; $script:logcat = $null }
function Start-Phone([string]$FbArgs) {
  AdbPkg 'am force-stop'
  Adb shell "am start -n $Activity --es fb_args '$FbArgs'" | Out-Null
}
function Reset-Phone {
  AdbPkg 'am force-stop'
  AdbPkg 'pm clear'
  # Since Bluetooth was merged the app asks for the nearby-devices permissions at
  # start; an unanswered dialog stays on top of the task and swallows `am start`.
  foreach ($p in 'POST_NOTIFICATIONS', 'BLUETOOTH_SCAN', 'BLUETOOTH_ADVERTISE', 'BLUETOOTH_CONNECT') {
    Adb shell "pm grant $Pkg android.permission.$p" | Out-Null
  }
}
$script:procs = @()
function Start-Pc([string]$Name, [string[]]$Extra, [string]$Program = $Exe, [string]$Log = $LogDirectives) {
  $a = @((Q "--data-dir=$Work\$Name"), "--device-name=PC-$Name", '--auto-download', '--log-timeline', '--locale=zh',
    '--window=1000x720', (Q "--test-log=$Work\$Name.log")) + $Extra
  # Core log: $Work\$Name\logs\ferrybeam.log
  if ($Log) { $a += "--log=$Log" }
  $p = Start-Process $Program -PassThru -ArgumentList $a
  $script:procs += $p
  $p
}
function Stop-Pc($p) { if ($p -and -not $p.HasExited) { Stop-Process -Id $p.Id -Force; Start-Sleep -Seconds 1 } }

# --------------------------------------------------------------- APK checks
$Aapt2 = (Get-ChildItem "$env:ANDROID_HOME\build-tools\*\aapt2.exe" | Sort-Object FullName -Descending | Select-Object -First 1).FullName
function Get-ApkPackage([string]$Path) {
  $first = (& $Aapt2 dump badging (Resolve-Path $Path).Path 2>$null | Select-Object -First 1)
  if ($first -match "package: name='([^']+)'") { $Matches[1] } else { '?' }
}
function Read-ApkEntries([string]$ApkPath, [string]$Pattern) {
  # Concatenated bytes (Latin-1, so every byte survives) of the entries whose names match.
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $zip = [IO.Compression.ZipFile]::OpenRead((Resolve-Path $ApkPath).Path)
  try {
    $sb = New-Object Text.StringBuilder
    foreach ($entry in @($zip.Entries | Where-Object { $_.FullName -match $Pattern })) {
      $ms = New-Object IO.MemoryStream; $st = $entry.Open(); $st.CopyTo($ms); $st.Close()
      [void]$sb.Append([Text.Encoding]::GetEncoding(28591).GetString($ms.ToArray()))
    }
    $sb.ToString()
  } finally { $zip.Dispose() }
}
function Test-HookStrings([string]$ApkPath) {
  # Strings only the test-hook code contains; the AOT compiler drops them
  # when FB_TEST_HOOKS is off.
  $text = Read-ApkEntries $ApkPath '^lib/arm64-v8a/libapp\.so$'
  , @(@('FB_TEST', 'auto-accept', 'send-generated', 'ticket-out', 'test-log', 'TestHooks', 'FakeBackend') |
      Where-Object { $text.Contains($_) })
}

# The hooks APK must be the dev app before anything is installed.
$apkPkg = Get-ApkPackage $Apk
if ($apkPkg -ne $Pkg) { Write-Error "the test APK is '$apkPkg', expected $Pkg. Nothing was installed."; exit 2 }

$results = [ordered]@{}
if ($Phases -contains 'security') {
  # Static: the normal APK (never installed by this script).
  $defPkg = Get-ApkPackage $DefaultApk
  $inDefault = Test-HookStrings $DefaultApk
  $inHooks = Test-HookStrings $Apk
  # Kotlin: with FB_TEST_HOOKS=false R8 keeps only the "ignoring launch
  # options" branch of MainActivity; with hooks that branch is dead code and
  # dropped. So the string shows which value BuildConfig.FB_TEST_HOOKS had.
  $marker = 'ignoring launch options'
  $kotlinDefault = (Read-ApkEntries $DefaultApk '^classes\d*\.dex$').Contains($marker)
  $kotlinHooks = (Read-ApkEntries $Apk '^classes\d*\.dex$').Contains($marker)
  Note "security (static): normal APK package=$defPkg; hook strings in libapp.so: [$($inDefault -join ', ')]; hooks APK ($apkPkg): [$($inHooks -join ', ')]"
  Note "security (static): Kotlin compiled without hooks (dex has '$marker'): normal=$kotlinDefault hooks=$kotlinHooks"
  Note 'security: the normal APK is not installed on the phone (it would replace the owner''s app.ferrybeam); its behaviour on the phone is NOT verified here'
  $static = ($defPkg -eq 'app.ferrybeam') -and ($inDefault.Count -eq 0) -and ($inHooks.Count -gt 0) -and $kotlinDefault -and (-not $kotlinHooks)
}

# --------------------------------------------------------------- preflight
$power = (Adb shell dumpsys power) -join "`n"
$window = (Adb shell dumpsys window) -join "`n"
$wifi = (Adb shell ip -4 addr show wlan0) -join "`n"
if ($power -notmatch 'mWakefulness=Awake' -or $window -match 'isKeyguardShowing=true' -or $wifi -notmatch 'inet ') {
  Write-Error 'The phone must be awake, unlocked and on Wi-Fi. Nothing was changed.'
}
Note "phone ready: $((($wifi -split "`n") | Select-String 'inet ').Line.Trim())"
if (-not $SkipInstall) {
  # adb install blocks while Google Play Protect asks the phone's owner a
  # question; that answer is theirs to give. Time out and stop instead.
  $inst = Start-Process adb.exe -PassThru -WindowStyle Hidden -ArgumentList @($SerialArgs + @('install', '-r', (Q (Resolve-Path $Apk).Path))) `
    -RedirectStandardOutput "$Work\install.out" -RedirectStandardError "$Work\install.err"
  if (-not $inst.WaitForExit(180000)) {
    Stop-Process -Id $inst.Id -Force
    Note 'install did not finish in 180 s (a Google Play Protect prompt on the phone?). Stopping; nothing else was done.'
    exit 3
  }
  $out = (Get-Content -Raw "$Work\install.out") + (Get-Content -Raw "$Work\install.err")
  if ($out -notmatch 'Success') { Note "install failed: $out"; exit 3 }
  Note "test-hook release APK ($Pkg) installed"
}
Note ("packages on the phone: " + ((Adb shell pm list packages ferrybeam) -join ' '))

# --------------------------------------------------------------- security on the dev app
if ($Phases -contains 'security') {
  Reset-Phone
  Start-PhoneLog "$Work\phone-security.log"
  Start-Sleep -Seconds 1
  # The share filter is the same code in both apps; refused must be: file://,
  # the app's own androidx-startup provider and its own FileProvider.
  foreach ($uri in @("file:///data/user/0/$Pkg/files/kek.bin", "content://$Pkg.androidx-startup/x", "content://$Pkg.files/received/x")) {
    Adb shell "am start -a android.intent.action.SEND -t application/octet-stream --eu android.intent.extra.STREAM '$uri' -n $Activity" | Out-Null
    Start-Sleep -Seconds 3
  }
  Start-Sleep -Seconds 2
  Stop-PhoneLog
  $log = Get-Content -Raw -Encoding UTF8 "$Work\phone-security.log"
  $refused = ([regex]::Matches($log, 'refused 1 shared item')).Count
  Note "security (dev app): shares refused=$refused of 3"
  $results.security = $static -and ($refused -eq 3)
  AdbPkg 'am force-stop'
}
if (-not ($Phases | Where-Object { $_ -ne 'security' })) {
  foreach ($k in $results.Keys) { Note ("RESULT {0}: {1}" -f $k, $(if ($results[$k]) { 'PASS' } else { 'FAIL' })) }
  Copy-Item $summary $Evidence
  return
}

# --------------------------------------------------------------- pair
$w = $null
if ($Phases | Where-Object { $_ -in @('pair', 'speed', 'flap', 'p2w', 'resume', 'resume_w2p', 'resume_p2w') }) {
  Reset-Phone
  Start-PhoneLog "$Work\phone-main.log"
  $w = Start-Pc 'W' @('--auto-accept', (Q "--ticket-out=$Work\ticket.txt"), (Q '--send-text=你好，来自 Windows'))
  if (-not (Wait-Until { Test-Path "$Work\ticket.txt" } 60)) { throw 'no ticket' }
  $ticket = (Get-Content "$Work\ticket.txt").Trim()
  $t0 = Get-Date
  Start-Phone "--join=$ticket --auto-download --log-timeline --log=$LogDirectives --send-text=hello_Windows_from_Pixel"
  $paired = Wait-Until { Has "$Work\W.log" 'pairing accepted' } 90
  $texts = Wait-Until { (Has "$Work\W.log" 'hello_Windows_from_Pixel') -and (Has $script:phoneLog '你好，来自 Windows') } 90
  Note "pair: paired=$paired texts both ways=$texts ($([int]((Get-Date) - $t0).TotalSeconds) s)"
  $results.pair = $paired -and $texts
}

# --------------------------------------------------------------- speed (release builds, normal log level)
if ($Phases -contains 'speed') {
  Stop-Pc $w; $w = $null
  # Phone without debug logs from here on.
  Start-PhoneLog "$Work\phone-speed.log"
  Start-Phone '--auto-download --log-timeline'
  $src = New-RandomFile "$Work\src\speed-src.bin" $SpeedMiB
  $srcSha = Sha $src.FullName
  $speedOk = $true
  $run = 0
  foreach ($prog in @($SpeedExes | Where-Object { Test-Path $_ } | ForEach-Object { (Resolve-Path $_).Path })) {
    # Release (optimised Rust) or debug (Rust built without optimisation).
    $kind = if ($prog -match '\\(windows-release|Release)\\') { 'pc-release' } else { 'pc-debug' }
    $w2p = @(); $p2w = @()
    for ($i = 1; $i -le $SpeedRuns; $i++) {
      $run++
      # Windows -> phone: a fresh name each run (same bytes).
      $name = "speed-W-$run.bin"
      Copy-Item $src.FullName "$Work\src\$name"
      $w = Start-Pc 'W' @((Q "--send-file=$Work\src\$name")) $prog ''
      $ok = Wait-Until { DoneLine $script:phoneLog $name } 300
      $line = DoneLine $script:phoneLog $name
      $sent = LastLine "$Work\W.log" 'prepared in'
      $h = Compare-Hash $name $srcSha (PhoneSha $name)
      $rate = Field $line 'transfer_MiB/s'
      Note ("speed W->P [$kind] run ${i}: transfer_MiB/s=$rate verify_ms=$(Field $line 'verify_ms') via=$(Field $line 'via') " +
        "since-entry MiB/s=$(Field $line 'MiB/s'); PC hashing before send: $(if ($sent -match 'prepared in (\d+) ms') { $Matches[1] } else { '?' }) ms")
      if ($ok -and $h -and $rate -ne '?') { $w2p += [double]$rate } else { $speedOk = $false }
      Stop-Pc $w; $w = $null
      Remove-Item "$Work\src\$name"
    }
    # Phone -> Windows: the PC instance runs, the phone app restarts per run.
    $w = Start-Pc 'W' @() $prog ''
    for ($i = 1; $i -le $SpeedRuns; $i++) {
      $run++
      $name = "speed-P-$run.bin"; $seed = 100 + $run
      Start-Phone "--auto-download --log-timeline --send-generated=${name}:${SpeedMiB}:$seed"
      $ok = Wait-Until { DoneLine "$Work\W.log" $name } 300
      $line = DoneLine "$Work\W.log" $name
      $prep = LastLine $script:phoneLog "sent files .*$([regex]::Escape($name))"
      $saved = PcSaved "$Work\W.log" $name
      $h = Compare-Hash $name (Generated "$Work\src\$name" $SpeedMiB $seed) (Sha $saved)
      Remove-Item "$Work\src\$name" -ErrorAction SilentlyContinue
      $rate = Field $line 'transfer_MiB/s'
      Note ("speed P->W [$kind] run ${i}: transfer_MiB/s=$rate verify_ms=$(Field $line 'verify_ms') via=$(Field $line 'via') " +
        "since-entry MiB/s=$(Field $line 'MiB/s'); phone hashing before send: $(if ($prep -match 'prepared in (\d+) ms') { $Matches[1] } else { '?' }) ms")
      if ($ok -and $h -and $rate -ne '?') { $p2w += [double]$rate } else { $speedOk = $false }
    }
    Stop-Pc $w; $w = $null
    Note ("speed [$kind] median of $SpeedRuns ($SpeedMiB MiB): W->P {0} MiB/s [{1}], P->W {2} MiB/s [{3}]" -f
      (Median $w2p), ($w2p -join ', '), (Median $p2w), ($p2w -join ', '))
  }
  $results.speed = $speedOk -and $run -gt 0
  Start-PhoneLog "$Work\phone-main2.log"
  Start-Phone "--auto-download --log-timeline --log=$LogDirectives"
}

# --------------------------------------------------------------- flap
if ($Phases -contains 'flap') {
  Stop-Pc $w
  $idle = New-RandomFile "$Work\src\idle-40M.bin" 40
  $w = Start-Pc 'W' @((Q "--send-file=$($idle.FullName)"), '--send-delay=330', '--send-rounds=3', '--send-interval=60')
  $flapOk = Wait-Until { @(Select-String -Path $script:phoneLog -Pattern 'download done idle-40M').Count -ge 3 } 900
  $asked = @(Select-String -Path $script:phoneLog -Pattern 'relay confirmation asked').Count
  Note "flap: 3 idle rounds done=$flapOk; relay confirmations asked on the phone: $asked"
  Select-String -Path $script:phoneLog, "$Work\W.log" -Pattern 'FB_TEST (peer|before send|download done|upload|relay)' |
    ForEach-Object { $_.Line } | Set-Content -Encoding utf8 "$Work\flap-states.txt"
  $hashes = @(Select-String -Path $script:phoneLog -Pattern 'download done idle-40M.* sha256=([0-9a-f]{64})' |
      ForEach-Object { $_.Matches[0].Groups[1].Value })
  $want = Sha $idle.FullName
  $hashOk = $hashes.Count -ge 3 -and -not ($hashes | Where-Object { $_ -ne $want })
  Note "flap: $($hashes.Count) phone hashes, all equal to the source: $hashOk"
  $results.flap = $flapOk -and $asked -eq 0 -and $hashOk
}

# --------------------------------------------------------------- phone -> PC
if ($Phases -contains 'p2w') {
  if (-not $w -or $w.HasExited) { $w = Start-Pc 'W' @() }
  Start-Phone '--auto-download --log-timeline --send-generated=phone-110M.bin:110:11'
  # The phone only uploads here: its foreground service must still be up.
  # Look only after the entry exists (hashing done, upload starting), so a
  # service left over from earlier downloads cannot count.
  $null = Wait-Until { Has $script:phoneLog 'sent files .*phone-110M' } 120
  $fgs = Wait-Until { -not (Has "$Work\W.log" 'download done phone-110M.bin') -and
    ((Adb shell dumpsys activity services $Pkg) -match 'isForeground=true') } 30
  Note "p2w: foreground service seen while the phone was only uploading: $fgs"
  $results.upload_service = $fgs
  $ok = Wait-Until { DoneLine "$Work\W.log" 'phone-110M.bin' } 300
  Note "p2w: $(DoneLine "$Work\W.log" 'phone-110M.bin')"
  $results.p2w = $ok -and (Compare-Hash 'phone-110M' (Generated "$Work\src\phone-110M.bin" 110 11) (Sha (PcSaved "$Work\W.log" 'phone-110M.bin')))
}

# --------------------------------------------------------------- resume both ways
$doW2P = ($Phases -contains 'resume') -or ($Phases -contains 'resume_w2p')
$doP2W = ($Phases -contains 'resume') -or ($Phases -contains 'resume_p2w')
if ($doW2P) {
  Stop-Pc $w
  $huge = New-RandomFile "$Work\src\resume-300M.bin" 300
  $w = Start-Pc 'W' @((Q "--send-file=$($huge.FullName)"))
  $name = 'resume-300M.bin'
  if (Wait-Until { (PhoneReceived $name) -gt 90MB } 300) {
    AdbPkg 'am force-stop'
    $at = PhoneReceived $name
    Start-Sleep -Seconds 3
    Note "resume W->P: force-stopped the app with $at bytes received (last progress line)"
    $t0 = Get-Date
    Start-Phone '--auto-download --log-timeline'
    $ok = Wait-Until { DoneLine $script:phoneLog $name } 300
    $secs = [math]::Round(((Get-Date) - $t0).TotalSeconds, 1)
    $first = LastLine $script:phoneLog "download progress $([regex]::Escape($name)) .* first"
    Note "resume W->P: finished=$ok $secs s after restart (script polling, 0.5 s); first progress after restart: received=$(Field $first 'received') via=$(Field $first 'via')"
    Note "resume W->P: $(DoneLine $script:phoneLog $name)"
    $results.resume_w2p = $ok -and (Compare-Hash $name (Sha $huge.FullName) (PhoneSha $name))
  } else { Note 'resume W->P: no progress past 90 MB'; $results.resume_w2p = $false }
  Stop-Pc $w; $w = $null
}
if ($doP2W) {
  if (-not $w -or $w.HasExited) { $w = Start-Pc 'W' @() }
  $name = 'phone-300M.bin'
  Start-Phone "--auto-download --log-timeline --send-generated=${name}:300:12"
  # When to kill: the Windows hooks' progress lines (once a second). The size
  # of the .fbpart is no good here: Windows reports the old size of a file
  # that is still being written, and the transfer was over before it moved.
  if (Wait-Until { (Received "$Work\W.log" $name) -gt 90MB } 300) {
    Stop-Pc $w
    $at = Received "$Work\W.log" $name
    $total = Field (LastLine "$Work\W.log" "FB_TEST download progress $([regex]::Escape($name)) ") 'total'
    $doneBefore = [bool](DoneLine "$Work\W.log" $name)
    Note "resume P->W: killed the Windows instance with $at of $total bytes received (last progress line); done before kill: $doneBefore"
    $part = Get-ChildItem "$Work\W\files" -Recurse -Filter "$name.fbpart" -ErrorAction SilentlyContinue | Select-Object -First 1
    Note "resume P->W: .fbpart after the kill: $(if ($part) { $part.Length } else { 'none' }) bytes"
    $logLinesBefore = @(Get-Content -Encoding UTF8 "$Work\W.log").Count
    $t0 = Get-Date
    $w = Start-Pc 'W' @()
    $ok = Wait-Until { DoneLine "$Work\W.log" $name } 300
    $secs = [math]::Round(((Get-Date) - $t0).TotalSeconds, 1)
    # First progress line this new process wrote for the file.
    $first = @(Get-Content -Encoding UTF8 "$Work\W.log" | Select-Object -Skip $logLinesBefore |
        Where-Object { $_ -match "download progress $([regex]::Escape($name)) .* first" }) | Select-Object -First 1
    if (-not $first) { $first = LastLine "$Work\W.log" "download progress $([regex]::Escape($name)) .* first" }
    $resumedAt = Field $first 'received'
    Note "resume P->W: finished=$ok $secs s after restart (incl. app start); first progress after restart: received=$resumedAt"
    Note "resume P->W: $(DoneLine "$Work\W.log" $name)"
    $midway = (-not $doneBefore) -and $total -ne '?' -and $at -lt [long]$total
    $resumed = $resumedAt -ne '?' -and [long]$resumedAt -gt 0
    Note "resume P->W: killed mid-way=$midway resumed (not from zero)=$resumed"
    $results.resume_p2w = $ok -and $midway -and $resumed -and
      (Compare-Hash 'phone-300M' (Generated "$Work\src\$name" 300 12) (Sha (PcSaved "$Work\W.log" $name)))
  } else { Note 'resume P->W: no progress past 90 MB on Windows'; $results.resume_p2w = $false }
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
  $ok = Wait-Until { (DoneLine $script:phoneLog 'offline-W-30M.bin') -and (DoneLine "$Work\O.log" 'offline-P-30M.bin') } 300
  $texts = (Has $script:phoneLog 'offline 你好') -and (Has "$Work\O.log" 'offline_hello_from_Pixel')
  $relayNone = (Has $script:phoneLog 'relay in use: none') -and (Has "$Work\O.log" 'relay in use: none')
  Note "offline: files=$ok texts=$texts no relay on either side=$relayNone"
  $h1 = Compare-Hash 'offline-W' (Sha $f.FullName) (PhoneSha 'offline-W-30M.bin')
  $h2 = Compare-Hash 'offline-P' (Generated "$Work\src\offline-P-30M.bin" 30 13) (Sha (PcSaved "$Work\O.log" 'offline-P-30M.bin'))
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
  # The command line end is asked only when it has other devices already; here it has none,
  # so the pairing normally completes without a request (the phone then logs 'joined in').
  $acc = Wait-Until { $r = CliJson requests; if ($r.requests.Count -gt 0) { $null = CliJson accept $r.requests[0].request_id; $true } else { Has $script:phoneLog 'joined in' } } 90
  $null = Wait-Until { Has $script:phoneLog 'joined in' } 60
  $null = CliJson text 'hello Pixel, this is the CLI'
  $null = CliJson send $f.FullName
  $ok = Wait-Until { DoneLine $script:phoneLog 'from-cli-25M.bin' } 300
  $cliItem = { @((CliJson timeline --limit 30).items | Where-Object { $_.name -eq 'to-cli-25M.bin' -and $_.state -eq 'done' }) | Select-Object -First 1 }
  $ok2 = Wait-Until { & $cliItem } 300
  $texts = (Has $script:phoneLog 'hello Pixel, this is the CLI') -and
    (@((CliJson timeline --limit 30).items | Where-Object { $_.text -eq 'hello_CLI_from_Pixel' }).Count -gt 0)
  Note "cli: accepted=$acc phone got file=$ok cli got file=$ok2 texts=$texts"
  $h1 = Compare-Hash 'cli->phone' (Sha $f.FullName) (PhoneSha 'from-cli-25M.bin')
  # The command-line end also keeps received files in its data directory.
  $cliFile = Get-ChildItem "$Work\C\files" -Recurse -Filter 'to-cli-25M.bin' -ErrorAction SilentlyContinue | Select-Object -First 1
  $h2 = Compare-Hash 'phone->cli' (Generated "$Work\src\to-cli-25M.bin" 25 14) (Sha $cliFile.FullName)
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
# The dev app stays installed with empty data (its received test files go
# with it); the real FerryBeam was never touched.
Reset-Phone
AdbPkg 'am force-stop'
Remove-Item -Recurse -Force "$Work\src", "$Work\W", "$Work\O", "$Work\C" -ErrorAction SilentlyContinue
Note "evidence in $Evidence; raw logs in $Work"
