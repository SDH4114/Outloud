// Draws the app icon: swift scripts/icon.swift <out.iconset>
import AppKit

let folder = URL(filePath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

func draw(_ pixels: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    let s = CGFloat(pixels) / 1024
    // Apple's icon grid: an 824 pt tile in a 1024 pt canvas.
    let tile = NSBezierPath(roundedRect: NSRect(x: 100 * s, y: 100 * s, width: 824 * s, height: 824 * s), xRadius: 186 * s, yRadius: 186 * s)
    NSGradient(
        starting: NSColor(red: 1.0, green: 0.50, blue: 0.28, alpha: 1),
        ending: NSColor(red: 0.93, green: 0.24, blue: 0.10, alpha: 1))!.draw(in: tile, angle: -90)

    // A voice that turns into lines of text: strokes on the left, set lines on the right.
    NSColor(red: 1, green: 0.97, blue: 0.93, alpha: 1).setFill()
    func bar(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat) {
        let r = min(w, h) / 2
        NSBezierPath(roundedRect: NSRect(x: x * s, y: y * s, width: w * s, height: h * s), xRadius: r * s, yRadius: r * s).fill()
    }
    for (i, height) in [150, 330, 470, 250].enumerated() {
        bar(232 + CGFloat(i) * 78, 512 - CGFloat(height) / 2, 46, CGFloat(height))
    }
    for (i, width) in [232, 232, 140].enumerated() { bar(560, 610 - CGFloat(i) * 121, CGFloat(width), 46) }
    return rep.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try draw(size).write(to: folder.appending(path: "icon_\(size)x\(size).png"))
    try draw(size * 2).write(to: folder.appending(path: "icon_\(size)x\(size)@2x.png"))
}
