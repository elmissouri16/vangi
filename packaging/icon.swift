// Draws the app's icon: a phone outline on a dark tile, with a prompt on its screen.
// swift icon.swift apksim-ui.icns
import AppKit

func draw(_ px: Int) -> Data {
    let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: px, pixelsHigh: px, bitsPerSample: 8, samplesPerPixel: 4,
                               hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let c = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.current = c
    c.cgContext.scaleBy(x: CGFloat(px) / 1024, y: CGFloat(px) / 1024)
    let tile = NSBezierPath(roundedRect: NSRect(x: 100, y: 100, width: 824, height: 824), xRadius: 185, yRadius: 185)
    NSGradient(starting: NSColor(srgbRed: 0.16, green: 0.20, blue: 0.29, alpha: 1), ending: NSColor(srgbRed: 0.07, green: 0.09, blue: 0.14, alpha: 1))!.draw(in: tile, angle: -90)
    let phone = NSBezierPath(roundedRect: NSRect(x: 332, y: 212, width: 360, height: 600), xRadius: 64, yRadius: 64)
    phone.lineWidth = 36
    NSColor(srgbRed: 0.93, green: 0.95, blue: 0.98, alpha: 1).setStroke()
    phone.stroke()
    let green = NSColor(srgbRed: 0.35, green: 0.84, blue: 0.62, alpha: 1)
    let prompt = NSBezierPath()
    prompt.move(to: NSPoint(x: 424, y: 604)); prompt.line(to: NSPoint(x: 516, y: 512)); prompt.line(to: NSPoint(x: 424, y: 420))
    prompt.lineWidth = 44; prompt.lineCapStyle = .round; prompt.lineJoinStyle = .round
    green.setStroke(); prompt.stroke()
    green.setFill()
    NSBezierPath(roundedRect: NSRect(x: 536, y: 398, width: 84, height: 44), xRadius: 22, yRadius: 22).fill()
    c.flushGraphics()
    return rep.representation(using: .png, properties: [:])!
}

let out = URL(fileURLWithPath: CommandLine.arguments[1])
let set = FileManager.default.temporaryDirectory.appendingPathComponent("apksim-ui-\(getpid()).iconset")
try! FileManager.default.createDirectory(at: set, withIntermediateDirectories: true)
for s in [16, 32, 128, 256, 512] {
    try! draw(s).write(to: set.appendingPathComponent("icon_\(s)x\(s).png"))
    try! draw(s * 2).write(to: set.appendingPathComponent("icon_\(s)x\(s)@2x.png"))
}
let p = try! Process.run(URL(fileURLWithPath: "/usr/bin/iconutil"), arguments: ["-c", "icns", set.path, "-o", out.path])
p.waitUntilExit()
try! FileManager.default.removeItem(at: set)
exit(p.terminationStatus)
