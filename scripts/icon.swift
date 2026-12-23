// Draws assets/icon.icns: swift scripts/icon.swift
import AppKit
let set = "assets/icon.iconset"
try! FileManager.default.createDirectory(atPath: set, withIntermediateDirectories: true)
for (pt, scale) in [(16, 1), (16, 2), (32, 1), (32, 2), (128, 1), (128, 2), (256, 1), (256, 2), (512, 1), (512, 2)] {
    let n = pt * scale, s = CGFloat(n) / 1024
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: n, pixelsHigh: n, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let c = NSGraphicsContext.current!.cgContext
    c.scaleBy(x: s, y: s)
    let plate = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 186, yRadius: 186)
    NSGradient(starting: NSColor(srgbRed: 0.19, green: 0.19, blue: 0.21, alpha: 1), ending: NSColor(srgbRed: 0.08, green: 0.08, blue: 0.09, alpha: 1))!.draw(in: plate, angle: -90)
    c.setLineCap(.round); c.setLineJoin(.round); c.setLineWidth(76)
    c.setStrokeColor(NSColor(srgbRed: 0.94, green: 0.66, blue: 0.33, alpha: 1).cgColor)
    c.addLines(between: [CGPoint(x: 330, y: 690), CGPoint(x: 508, y: 512), CGPoint(x: 330, y: 334)]); c.strokePath()
    c.setStrokeColor(NSColor(srgbRed: 0.90, green: 0.89, blue: 0.87, alpha: 1).cgColor)
    c.move(to: CGPoint(x: 560, y: 334)); c.addLine(to: CGPoint(x: 716, y: 334)); c.strokePath()
    try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: "\(set)/icon_\(pt)x\(pt)\(scale == 2 ? "@2x" : "").png"))
}
