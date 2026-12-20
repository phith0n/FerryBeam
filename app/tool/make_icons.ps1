# Renders FerryBeam's app icon (two points joined by a beam) and writes
#   windows/runner/resources/app_icon.ico      16..256 px
#   windows/runner/resources/app_icon_dev.ico  the same on amber, for test-hook builds
#   android/app/src/main/res/mipmap-*/ic_launcher.png   legacy launchers
# The Android adaptive icon and the notification icon are vector drawables
# checked in under android/app/src/main/res/drawable*.
#
# Usage:  powershell -File app/tool/make_icons.ps1
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$app = Split-Path -Parent $PSScriptRoot

# Plate colours: ink for FerryBeam, amber (#B45309, as on the other platforms)
# for the test-hook build "FerryBeam Dev".
$inkPlate = [System.Drawing.Color]::FromArgb(255, 0x17, 0x20, 0x2A)
$amberPlate = [System.Drawing.Color]::FromArgb(255, 0xB4, 0x53, 0x09)

function New-IconBitmap([int]$size, [System.Drawing.Color]$plate = $inkPlate) {
  $bmp = New-Object System.Drawing.Bitmap($size, $size, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.SmoothingMode = 'AntiAlias'
  $g.PixelOffsetMode = 'HighQuality'
  $g.Clear([System.Drawing.Color]::Transparent)

  # Plate with rounded corners.
  $r = [single]($size * 0.22)
  $d = $r * 2
  $path = New-Object System.Drawing.Drawing2D.GraphicsPath
  $path.AddArc(0, 0, $d, $d, 180, 90)
  $path.AddArc($size - $d, 0, $d, $d, 270, 90)
  $path.AddArc($size - $d, $size - $d, $d, $d, 0, 90)
  $path.AddArc(0, $size - $d, $d, $d, 90, 90)
  $path.CloseFigure()
  $g.FillPath((New-Object System.Drawing.SolidBrush $plate), $path)

  # The beam: a line rising from this device to the other one.
  $ax = [single]($size * 0.27); $ay = [single]($size * 0.64)
  $bx = [single]($size * 0.73); $by = [single]($size * 0.36)
  $white = [System.Drawing.Color]::FromArgb(255, 0xF4, 0xF7, 0xFA)
  $green = [System.Drawing.Color]::FromArgb(255, 0x45, 0xD3, 0xA6)
  $pen = New-Object System.Drawing.Pen ($white, [single]([Math]::Max(1.6, $size * 0.075)))
  $pen.StartCap = 'Round'; $pen.EndCap = 'Round'
  $g.DrawLine($pen, $ax, $ay, $bx, $by)
  $dot = [single]([Math]::Max(2.2, $size * 0.105))
  $g.FillEllipse((New-Object System.Drawing.SolidBrush $white), $ax - $dot, $ay - $dot, $dot * 2, $dot * 2)
  $g.FillEllipse((New-Object System.Drawing.SolidBrush $green), $bx - $dot, $by - $dot, $dot * 2, $dot * 2)
  $g.Dispose()
  return $bmp
}

function Get-PngBytes($bmp) {
  $ms = New-Object System.IO.MemoryStream
  $bmp.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png)
  # The comma keeps PowerShell from unrolling the byte array.
  return , [byte[]]$ms.ToArray()
}

# --- Windows .ico (PNG-compressed entries) ---------------------------------
function Write-Ico([string]$name, [System.Drawing.Color]$plate) {
  $sizes = 16, 20, 24, 32, 40, 48, 64, 128, 256
  $images = New-Object 'System.Collections.Generic.List[byte[]]'
  foreach ($s in $sizes) { $images.Add([byte[]](Get-PngBytes (New-IconBitmap $s $plate))) }
  $ico = New-Object System.IO.MemoryStream
  $w = New-Object System.IO.BinaryWriter $ico
  $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
  $offset = 6 + 16 * $sizes.Count
  for ($i = 0; $i -lt $sizes.Count; $i++) {
    $s = $sizes[$i]
    $dim = if ($s -ge 256) { 0 } else { $s }
    $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
    $w.Write([uint16]1); $w.Write([uint16]32)
    $w.Write([uint32]$images[$i].Length); $w.Write([uint32]$offset)
    $offset += $images[$i].Length
  }
  foreach ($img in $images) { $w.Write([byte[]]$img, 0, $img.Length) }
  $w.Flush()
  $icoPath = Join-Path $app "windows\runner\resources\$name"
  [System.IO.File]::WriteAllBytes($icoPath, $ico.ToArray())
  Write-Host "wrote $icoPath"
}
Write-Ico 'app_icon.ico' $inkPlate
Write-Ico 'app_icon_dev.ico' $amberPlate

# --- Android legacy launcher icons ------------------------------------------
$densities = @{ 'mdpi' = 48; 'hdpi' = 72; 'xhdpi' = 96; 'xxhdpi' = 144; 'xxxhdpi' = 192 }
foreach ($d in $densities.Keys) {
  $out = Join-Path $app "android\app\src\main\res\mipmap-$d\ic_launcher.png"
  [System.IO.File]::WriteAllBytes($out, [byte[]](Get-PngBytes (New-IconBitmap $densities[$d])))
  Write-Host "wrote $out"
}
