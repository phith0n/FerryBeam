// Renders FerryBeam's app icon (two points joined by a beam, as in
// tool/make_icons.ps1 and tool/make_icons_macos.swift) for iOS and writes
//   ios/Runner/Assets.xcassets/AppIcon.appiconset/AppIcon-1024.png
// plus a single-size Contents.json (Xcode makes the smaller sizes).
// iOS masks the corners itself, so the plate fills the whole square, and the
// image has no alpha channel (App Store requirement).
//
// Usage (in app/):  swift tool/make_icons_ios.swift
import AppKit

func render(_ size: Int) -> Data {
  let s = CGFloat(size)
  // 32 bits per pixel without alpha ("none skip last"), so the PNG has none.
  let g = CGContext(
    data: nil, width: size, height: size, bitsPerComponent: 8, bytesPerRow: 0,
    space: CGColorSpace(name: CGColorSpace.sRGB)!,
    bitmapInfo: CGImageAlphaInfo.noneSkipLast.rawValue)!
  g.setShouldAntialias(true)
  g.setFillColor(CGColor(red: 0x17 / 255, green: 0x20 / 255, blue: 0x2A / 255, alpha: 1))
  g.fill(CGRect(x: 0, y: 0, width: s, height: s))

  // Same proportions as the other platforms, drawn in a centred square of
  // 84% (the background itself runs to the edges, where iOS rounds it off).
  // (CoreGraphics has y up, so "rising" means increasing y.)
  let p = s * 0.84
  let o = (s - p) / 2
  let a = CGPoint(x: o + p * 0.27, y: o + p * (1 - 0.64))
  let b = CGPoint(x: o + p * 0.73, y: o + p * (1 - 0.36))
  let white = CGColor(red: 0xF4 / 255, green: 0xF7 / 255, blue: 0xFA / 255, alpha: 1)
  let green = CGColor(red: 0x45 / 255, green: 0xD3 / 255, blue: 0xA6 / 255, alpha: 1)
  g.setStrokeColor(white)
  g.setLineWidth(p * 0.075)
  g.setLineCap(.round)
  g.move(to: a)
  g.addLine(to: b)
  g.strokePath()
  let dot = p * 0.105
  g.setFillColor(white)
  g.fillEllipse(in: CGRect(x: a.x - dot, y: a.y - dot, width: dot * 2, height: dot * 2))
  g.setFillColor(green)
  g.fillEllipse(in: CGRect(x: b.x - dot, y: b.y - dot, width: dot * 2, height: dot * 2))

  let rep = NSBitmapImageRep(cgImage: g.makeImage()!)
  return rep.representation(using: .png, properties: [:])!
}

let dir = URL(fileURLWithPath: "ios/Runner/Assets.xcassets/AppIcon.appiconset")
let fm = FileManager.default
for name in try! fm.contentsOfDirectory(atPath: dir.path) where name.hasSuffix(".png") {
  try! fm.removeItem(at: dir.appendingPathComponent(name))
}
try! render(1024).write(to: dir.appendingPathComponent("AppIcon-1024.png"))
let contents = """
  {
    "images" : [
      {
        "filename" : "AppIcon-1024.png",
        "idiom" : "universal",
        "platform" : "ios",
        "size" : "1024x1024"
      }
    ],
    "info" : {
      "author" : "xcode",
      "version" : 1
    }
  }

  """
try! contents.write(
  to: dir.appendingPathComponent("Contents.json"), atomically: true, encoding: .utf8)
print("wrote \(dir.path)/AppIcon-1024.png")
