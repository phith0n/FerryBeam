# Creates directory junctions for Windows plugins under
# windows/flutter/ephemeral/.plugin_symlinks.
#
# Why: the Flutter tool creates real symbolic links there, which on Windows
# needs Developer Mode (or an elevated shell). Junctions need neither, and the
# tool accepts an existing link whose target matches, so running this once
# after the plugin list changes lets `flutter pub get` / `flutter build
# windows` succeed on a machine without Developer Mode.
#
# Usage (from anywhere):  powershell -File app/tool/link_windows_plugins.ps1
# See docs/development/platform-notes.md, Windows, "Plugin symlinks".
$ErrorActionPreference = 'Stop'
$app = Split-Path -Parent $PSScriptRoot
$depsFile = Join-Path $app '.flutter-plugins-dependencies'
if (-not (Test-Path $depsFile)) { throw "Run 'flutter pub get' first: $depsFile not found." }
$deps = Get-Content $depsFile -Raw -Encoding UTF8 | ConvertFrom-Json
$linkDir = Join-Path $app 'windows\flutter\ephemeral\.plugin_symlinks'
New-Item -ItemType Directory -Force $linkDir | Out-Null

$wanted = @{}
foreach ($p in $deps.plugins.windows) { $wanted[$p.name] = ($p.path -replace '[\\/]+$', '') }

# Drop stale links (plugins that were removed or moved to another version).
foreach ($existing in Get-ChildItem $linkDir -Force) {
  $target = if ($existing.Target) { ($existing.Target | Select-Object -First 1) -replace '[\\/]+$', '' } else { $null }
  $want = $wanted[$existing.Name]
  if (-not $want -or -not $target -or ((Resolve-Path $want).Path -ne (Resolve-Path $target -ErrorAction SilentlyContinue).Path)) {
    # Remove the link itself, never its target's contents.
    [System.IO.Directory]::Delete($existing.FullName, $false)
    Write-Host "removed stale $($existing.Name)"
  }
}

foreach ($name in $wanted.Keys) {
  $link = Join-Path $linkDir $name
  if (Test-Path $link) { continue }
  New-Item -ItemType Junction -Path $link -Target $wanted[$name] | Out-Null
  Write-Host "linked $name -> $($wanted[$name])"
}
Write-Host "ok: $($wanted.Count) Windows plugin link(s) in place."
