// Draws the app's icon: a phone with a face whose winking eye is a prompt, and two more behind it.
// swift icon.swift vangi.icns
import AppKit

func rgb(_ h: Int, _ a: CGFloat = 1) -> NSColor { NSColor(srgbRed: CGFloat(h >> 16 & 255) / 255, green: CGFloat(h >> 8 & 255) / 255, blue: CGFloat(h & 255) / 255, alpha: a) }
func box(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) -> NSBezierPath { NSBezierPath(roundedRect: NSRect(x: x, y: y, width: w, height: h), xRadius: r, yRadius: r) }
func dot(_ x: CGFloat, _ y: CGFloat, _ r: CGFloat) -> NSBezierPath { NSBezierPath(ovalIn: NSRect(x: x - r, y: y - r, width: 2 * r, height: 2 * r)) }
func line(_ w: CGFloat, _ c: NSColor, _ make: (NSBezierPath) -> Void) { let p = NSBezierPath(); make(p); p.lineWidth = w; p.lineCapStyle = .round; p.lineJoinStyle = .round; c.setStroke(); p.stroke() }
func at(_ x: CGFloat, _ y: CGFloat, _ deg: CGFloat, _ k: CGFloat, _ f: () -> Void) {
    let c = NSGraphicsContext.current!.cgContext; c.saveGState(); c.translateBy(x: x, y: y); c.rotate(by: deg * .pi / 180); c.scaleBy(x: k, y: k); f(); c.restoreGState()
}
func shadow(_ blur: CGFloat, _ dy: CGFloat, _ a: CGFloat, _ f: () -> Void) {
    let c = NSGraphicsContext.current!.cgContext; c.saveGState(); c.setShadow(offset: CGSize(width: 0, height: dy), blur: blur, color: rgb(0x0A0530, a).cgColor); c.beginTransparencyLayer(auxiliaryInfo: nil); f(); c.endTransparencyLayer(); c.restoreGState()
}
/// A phone around the origin, 380 by 600.
func phone(_ body: Int, _ side: Int, face: () -> Void) {
    rgb(side).setFill(); box(-190, -312, 380, 612, 92).fill()
    rgb(body).setFill(); box(-190, -300, 380, 600, 92).fill()
    NSGradient(starting: rgb(0x2B2358), ending: rgb(0x17122F))!.draw(in: box(-154, -264, 308, 528, 60), angle: -90)
    rgb(body).setFill(); box(-44, 214, 88, 24, 12).fill()
    face()
}
let mint = rgb(0x5CF2B0)
func wink(_ y: CGFloat = 40) {
    line(42, mint) { $0.move(to: NSPoint(x: -100, y: y + 58)); $0.line(to: NSPoint(x: -38, y: y)); $0.line(to: NSPoint(x: -100, y: y - 58)) }
    mint.setFill(); dot(72, y, 50).fill()
    rgb(0x17122F).setFill(); dot(66, y, 25).fill(); NSColor.white.setFill(); dot(56, y + 13, 10).fill()
    rgb(0xFF7A9E, 0.9).setFill(); box(-122, y - 118, 48, 26, 13).fill(); box(76, y - 118, 48, 26, 13).fill()
    let m = NSBezierPath(); m.move(to: NSPoint(x: -52, y: y - 104)); m.line(to: NSPoint(x: 52, y: y - 104))
    m.curve(to: NSPoint(x: -52, y: y - 104), controlPoint1: NSPoint(x: 52, y: y - 190), controlPoint2: NSPoint(x: -52, y: y - 190)); m.close()
    m.lineWidth = 16; m.lineJoinStyle = .round; NSColor.white.setFill(); NSColor.white.setStroke(); m.fill(); m.stroke()
    NSGraphicsContext.saveGraphicsState(); m.addClip(); rgb(0xFF5C86).setFill(); dot(0, y - 178, 40).fill(); NSGraphicsContext.restoreGraphicsState()
}
func eyes(_ c: Int, _ dx: CGFloat) { rgb(c).setFill(); for x in [-58, 58] as [CGFloat] { dot(x, 110, 44).fill() }; rgb(0x17122F).setFill(); for x in [-58, 58] as [CGFloat] { dot(x + dx, 110, 21).fill() } }
func tile(_ a: Int, _ b: Int) { NSGradient(starting: rgb(a), ending: rgb(b))!.draw(in: box(100, 100, 824, 824, 185), angle: -70) }
/// Several at once: one in front, which winks with a prompt, and two that look at it.
func icon() {
    tile(0x7C5CFF, 0x3A1FB8)
    shadow(34, -14, 0.35) { at(318, 500, 13, 0.74) { phone(0xFFC94D, 0xE09A1F) { eyes(0xFFC94D, 14) } } }
    shadow(34, -14, 0.35) { at(706, 500, -13, 0.74) { phone(0xFF7A9E, 0xD94B74) { eyes(0xFF7A9E, -14) } } }
    shadow(44, -18, 0.45) { at(512, 500, 0, 0.98) { phone(0xFFFFFF, 0xCFC4F5) { wink() } } }
}

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let c = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.current = c
    c.cgContext.scaleBy(x: CGFloat(px) / 1024, y: CGFloat(px) / 1024)
    icon()
    c.flushGraphics()
    return rep.representation(using: .png, properties: [:])!
}

let out = URL(fileURLWithPath: CommandLine.arguments[1])
let set = FileManager.default.temporaryDirectory.appendingPathComponent("vangi-\(getpid()).iconset")
try! FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
for s in [16, 32, 128, 256, 512] {
    try! draw(s).write(to: set.appendingPathComponent("icon_\(s)x\(s).png"))
    try! draw(s * 2).write(to: set.appendingPathComponent("icon_\(s)x\(s)@2x.png"))
}
let p = try! Process.run(URL(fileURLWithPath: "/usr/bin/iconutil"), arguments: ["-c", "icns", set.path, "-o", out.path])
p.waitUntilExit()
try! FileManager.default.removeItem(at: set)
exit(p.terminationStatus)
