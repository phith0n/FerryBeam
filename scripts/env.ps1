# Loads the FerryBeam development environment into this PowerShell session (Windows). From the repo root:
#   . scripts\env.ps1
# Tool locations come from scripts\env.local.ps1 when it exists (git-ignored; see
# docs/development/getting-started.md), then from variables already set, then from the tools' default locations.
$fbLocal = Join-Path $PSScriptRoot 'env.local.ps1'
$FbExtraPaths = @()
if (Test-Path $fbLocal) { . $fbLocal }
if (-not $env:ANDROID_HOME) { $env:ANDROID_HOME = "$env:LOCALAPPDATA\Android\Sdk" }   # Android Studio's default
$env:ANDROID_SDK_ROOT = $env:ANDROID_HOME
# Highest priority first.
$fbPaths = @($FbExtraPaths) + @("$env:USERPROFILE\.cargo\bin")
if ($env:FLUTTER_ROOT) { $fbPaths += "$env:FLUTTER_ROOT\bin" }
$fbPaths += "$env:ANDROID_HOME\platform-tools", "$env:ANDROID_HOME\cmdline-tools\latest\bin"
if ($env:PROTOC) { $fbPaths += Split-Path $env:PROTOC }
if ($env:JAVA_HOME) { $fbPaths += "$env:JAVA_HOME\bin" }
[array]::Reverse($fbPaths)
foreach ($p in $fbPaths) {   # each one moves to the front, so the first in the list ends up first
  if (Test-Path $p) { $env:PATH = (@($p) + (($env:PATH -split ';') | Where-Object { $_ -ne $p })) -join ';' }
}
$ndkRoot = Join-Path $env:ANDROID_HOME "ndk"
if (Test-Path $ndkRoot) {
  $ndk = Get-ChildItem $ndkRoot -Directory | Sort-Object Name -Descending | Select-Object -First 1
  if ($ndk) { $env:ANDROID_NDK_HOME = $ndk.FullName; $env:ANDROID_NDK_ROOT = $ndk.FullName }
}
