# Builds and runs the unit tests of the Windows runner's own C++ that does
# not need Flutter (windows/runner/file_safety.cpp: dangerous-type check and
# the "from the Internet" mark). Uses the Visual Studio C++ build tools that
# `flutter build windows` uses; nothing is installed or left behind.
#
#   powershell -File tool\test_windows_native.ps1
$ErrorActionPreference = 'Stop'
$runner = (Resolve-Path "$PSScriptRoot\..\windows\runner").Path
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (-not (Test-Path $vswhere)) { throw "vswhere not found: $vswhere" }
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (-not $vs) { throw 'no Visual Studio with the C++ x64 tools' }
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$out = Join-Path $env:TEMP "fb-native-test-$PID"
New-Item -ItemType Directory -Force $out | Out-Null
try {
  $sources = "`"$runner\test\file_safety_test.cpp`" `"$runner\file_safety.cpp`""
  $cl = "cl /nologo /std:c++17 /EHsc /W4 /WX /DUNICODE /D_UNICODE /DNOMINMAX $sources /Fo`"$out\\`" /Fe`"$out\file_safety_test.exe`" /link shlwapi.lib"
  cmd /c "call `"$vcvars`" >nul 2>nul && $cl"
  if ($LASTEXITCODE -ne 0) { throw 'compile failed' }
  & "$out\file_safety_test.exe"
  $code = $LASTEXITCODE
} finally {
  Remove-Item -Recurse -Force $out -ErrorAction SilentlyContinue
}
if ($code -ne 0) { Write-Host 'RESULT: FAIL'; exit 1 }
Write-Host 'RESULT: PASS'
