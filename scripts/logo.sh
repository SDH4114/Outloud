#!/bin/bash
# Makes the app's icons, crates/app/assets/Outloud.{icns,ico}, from the drawings in crates/app/assets/logo.
set -euo pipefail
cd "$(dirname "$0")/.."
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir "$work/Outloud.iconset"
cat > "$work/draw.swift" <<'SWIFT'
import AppKit
// draw.swift <drawings> <iconset> <ico>
let drawings = URL(filePath: CommandLine.arguments[1]), set = URL(filePath: CommandLine.arguments[2])
func png(_ pixels: Int) -> Data {
    let name = pixels <= 32 ? "icon-small.svg" : "icon.svg"
    guard let image = NSImage(contentsOf: drawings.appending(path: name)) else { fatalError("can't read \(name)") }
    let rep = NSBitmapImageRep(
        bitmapDataPlanes: nil, pixelsWide: pixels, pixelsHigh: pixels, bitsPerSample: 8, samplesPerPixel: 4,
        hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSGraphicsContext.current?.imageInterpolation = .high
    image.draw(in: NSRect(x: 0, y: 0, width: pixels, height: pixels))
    return rep.representation(using: .png, properties: [:])!
}
for size in [16, 32, 128, 256, 512] {
    try png(size).write(to: set.appending(path: "icon_\(size)x\(size).png"))
    try png(size * 2).write(to: set.appending(path: "icon_\(size)x\(size)@2x.png"))
}
// An .ico is a table of pictures and then the pictures, which may be PNG.
let sizes = [16, 24, 32, 48, 64, 128, 256], pictures = sizes.map(png)
func bytes(_ value: Int, _ count: Int) -> [UInt8] { (0..<count).map { UInt8(value >> ($0 * 8) & 255) } }
var ico = Data(bytes(0, 2) + bytes(1, 2) + bytes(sizes.count, 2)), place = 6 + 16 * sizes.count
for (size, picture) in zip(sizes, pictures) {
    ico += bytes(size & 255, 1) + bytes(size & 255, 1) + bytes(0, 2) + bytes(1, 2) + bytes(32, 2) + bytes(picture.count, 4) + bytes(place, 4)
    place += picture.count
}
pictures.forEach { ico += $0 }
try ico.write(to: URL(filePath: CommandLine.arguments[3]))
SWIFT
assets=crates/app/assets
swift "$work/draw.swift" "$assets/logo" "$work/Outloud.iconset" "$assets/Outloud.ico"
iconutil -c icns "$work/Outloud.iconset" -o "$assets/Outloud.icns"
