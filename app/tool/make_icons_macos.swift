// Renders FerryBeam's app icon (two points joined by a beam, as in
// tool/make_icons.ps1) for macOS and writes
//   macos/Runner/Assets.xcassets/AppIcon.appiconset/app_icon_<px>.png
// The plate follows the macOS icon grid: on a 1024 px canvas an 824 px
// rounded square, centred, leaving room for the system shadow.
//
// Usage (in app/):  swift tool/make_icons_macos.swift
import AppKit

func render(_ size: Int) -> Data {
  let s = CGFloat(size)
  let rep = NSBitmapImageRep(
    bitmapDataPlanes: nil, pixelsWide: size, pixelsHigh: size, bitsPerSample: 8,
    samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB,
    bytesPerRow: 0, bitsPerPixel: 0)!
  NSGraphicsContext.saveGraphicsState()
  NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
  let g = NSGraphicsContext.current!.cgContext
  g.setShouldAntialias(true)
  g.clear(CGRect(x: 0, y: 0, width: s, height: s))

  let inset = s * 100 / 1024
  let plate = CGRect(x: inset, y: inset, width: s - 2 * inset, height: s - 2 * inset)
  let p = plate.width
  let radius = p * 0.225
  g.addPath(CGPath(roundedRect: plate, cornerWidth: radius, cornerHeight: radius, transform: nil))
  g.setFillColor(CGColor(red: 0x17 / 255, green: 0x20 / 255, blue: 0x2A / 255, alpha: 1))
  g.fillPath()

  // Same proportions as the Windows / Android icon, inside the plate.
  // (CoreGraphics has y up, so "rising" means increasing y.)
  let a = CGPoint(x: plate.minX + p * 0.27, y: plate.minY + p * (1 - 0.64))
  let b = CGPoint(x: plate.minX + p * 0.73, y: plate.minY + p * (1 - 0.36))
  let white = CGColor(red: 0xF4 / 255, green: 0xF7 / 255, blue: 0xFA / 255, alpha: 1)
  let green = CGColor(red: 0x45 / 255, green: 0xD3 / 255, blue: 0xA6 / 255, alpha: 1)
  g.setStrokeColor(white)
  g.setLineWidth(max(1.2, p * 0.075))
  g.setLineCap(.round)
  g.move(to: a)
  g.addLine(to: b)
  g.strokePath()
  let dot = max(1.6, p * 0.105)
  g.setFillColor(white)
  g.fillEllipse(in: CGRect(x: a.x - dot, y: a.y - dot, width: dot * 2, height: dot * 2))
  g.setFillColor(green)
  g.fillEllipse(in: CGRect(x: b.x - dot, y: b.y - dot, width: dot * 2, height: dot * 2))

  NSGraphicsContext.restoreGraphicsState()
  return rep.representation(using: .png, properties: [:])!
}

let dir = URL(fileURLWithPath: "macos/Runner/Assets.xcassets/AppIcon.appiconset")
for size in [16, 32, 64, 128, 256, 512, 1024] {
  let url = dir.appendingPathComponent("app_icon_\(size).png")
  try! render(size).write(to: url)
  print("wrote \(url.path)")
}
