// Draws the app icon: swift scripts/icon.swift <out.iconset>
import AppKit

let folder = URL(filePath: CommandLine.arguments[1])
try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)

func color(_ hex: Int, _ alpha: CGFloat = 1) -> NSColor {
    NSColor(srgbRed: CGFloat(hex >> 16 & 255) / 255, green: CGFloat(hex >> 8 & 255) / 255, blue: CGFloat(hex & 255) / 255, alpha: alpha)
}

/// A corner that eases into its sides, as Apple's tiles have, rather than a plain arc.
func squircle(_ r: NSRect) -> NSBezierPath {
    let path = NSBezierPath()
    let n: CGFloat = 5
    for step in 0..<720 {
        let t = CGFloat(step) / 720 * 2 * .pi
        let x = pow(abs(cos(t)), 2 / n) * (cos(t) < 0 ? -1 : 1), y = pow(abs(sin(t)), 2 / n) * (sin(t) < 0 ? -1 : 1)
        let p = NSPoint(x: r.midX + x * r.width / 2, y: r.midY + y * r.height / 2)
        if step == 0 { path.move(to: p) } else { path.line(to: p) }
    }
    path.close()
    return path
}

/// A speech bubble with its tail at the lower left.
func bubble() -> NSBezierPath {
    let body = NSBezierPath(roundedRect: NSRect(x: 242, y: 330, width: 540, height: 430), xRadius: 180, yRadius: 180)
    let tail = NSBezierPath()
    tail.move(to: NSPoint(x: 318, y: 470))
    tail.curve(to: NSPoint(x: 268, y: 262), controlPoint1: NSPoint(x: 330, y: 380), controlPoint2: NSPoint(x: 318, y: 306))
    tail.curve(to: NSPoint(x: 520, y: 340), controlPoint1: NSPoint(x: 372, y: 262), controlPoint2: NSPoint(x: 452, y: 288))
    tail.close()
    body.append(tail)
    body.windingRule = .nonZero
    return body
}

func shadow(_ color: NSColor, _ blur: CGFloat, _ drop: CGFloat, _ scale: CGFloat) {
    let shadow = NSShadow()
    shadow.shadowColor = color
    shadow.shadowBlurRadius = blur * scale
    shadow.shadowOffset = NSSize(width: 0, height: -drop * scale)
    shadow.set()
}

func draw(_ pixels: Int) -> Data {
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    let context = NSGraphicsContext(bitmapImageRep: rep)!
    NSGraphicsContext.current = context
    let scale = CGFloat(pixels) / 1024
    context.cgContext.scaleBy(x: scale, y: scale)

    // Apple's icon grid: an 824 pt tile in a 1024 pt canvas.
    let tile = squircle(NSRect(x: 100, y: 100, width: 824, height: 824))
    NSGraphicsContext.saveGraphicsState()
    shadow(color(0x000000, 0.3), 24, 10, scale)
    color(0xE8431F).setFill()
    tile.fill()
    NSGraphicsContext.restoreGraphicsState()
    NSGraphicsContext.saveGraphicsState()
    tile.addClip()
    NSGradient(colors: [color(0xFF9A5A), color(0xFF5E33), color(0xE2304A)], atLocations: [0, 0.5, 1], colorSpace: .sRGB)!
        .draw(in: tile, angle: -60)
    // Light from above.
    NSGradient(starting: color(0xFFFFFF, 0.28), ending: color(0xFFFFFF, 0))!
        .draw(fromCenter: NSPoint(x: 400, y: 960), radius: 0, toCenter: NSPoint(x: 400, y: 960), radius: 620, options: [])
    NSGraphicsContext.restoreGraphicsState()

    let shape = bubble()
    NSGraphicsContext.saveGraphicsState()
    shadow(color(0x7A0F1E, 0.38), 46, 20, scale)
    color(0xFFFFFF).setFill()
    shape.fill()
    NSGraphicsContext.restoreGraphicsState()

    // Too small to tell five strokes apart: three wider ones.
    let small = pixels <= 32
    let heights: [CGFloat] = small ? [130, 250, 130] : [96, 190, 270, 150, 84]
    let width: CGFloat = small ? 74 : 46, step: CGFloat = small ? 134 : 84
    let voice = NSBezierPath()
    for (i, height) in heights.enumerated() {
        let x = 512 + (CGFloat(i) - CGFloat(heights.count - 1) / 2) * step - width / 2
        voice.append(NSBezierPath(roundedRect: NSRect(x: x, y: 545 - height / 2, width: width, height: height), xRadius: width / 2, yRadius: width / 2))
    }
    NSGradient(starting: color(0xFF7A3D), ending: color(0xE2304A))!.draw(in: voice, angle: -90)
    return rep.representation(using: .png, properties: [:])!
}

for size in [16, 32, 128, 256, 512] {
    try draw(size).write(to: folder.appending(path: "icon_\(size)x\(size).png"))
    try draw(size * 2).write(to: folder.appending(path: "icon_\(size)x\(size)@2x.png"))
}
