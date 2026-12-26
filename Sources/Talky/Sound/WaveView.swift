import AppKit
import SpeechCore
import SwiftUI

/// The sound as a picture to work on. Drag to select, click to go there, double-click for a phrase,
/// scroll to move, pinch or ⌘-scroll to zoom.
struct WaveView: NSViewRepresentable {
    let desk: SoundDesk
    // Handed over one by one, so that SwiftUI sees each change.
    let edit: SoundEdit
    let visible: Range<Int>
    let selection: Range<Int>?
    let playhead: Int
    let isPlaying: Bool

    func makeNSView(context: Context) -> Canvas { Canvas(desk: desk) }

    func updateNSView(_ view: Canvas, context: Context) {
        if view.edit != edit || view.visible != visible || view.selection != selection {
            view.edit = edit
            view.visible = visible
            view.selection = selection
            view.needsDisplay = true
        }
        view.playhead = playhead
        view.isPlaying = isPlaying
    }

    final class Canvas: NSView {
        private let desk: SoundDesk
        var edit = SoundEdit()
        var visible = 0..<1
        var selection: Range<Int>?
        var playhead = 0 { didSet { if playhead != oldValue { placeHead() } } }
        var isPlaying = false { didSet { if isPlaying != oldValue { watch() } } }

        private let head = CALayer(), knob = CALayer()
        private var link: CADisplayLink?
        private enum Drag { case selecting(from: Int), going }
        private var drag: Drag?
        private var dragStart = NSPoint.zero
        private static let ruler: CGFloat = 26
        private static let bar: CGFloat = 2, gap: CGFloat = 1.5

        init(desk: SoundDesk) {
            self.desk = desk
            super.init(frame: .zero)
            wantsLayer = true
            layerContentsRedrawPolicy = .onSetNeedsDisplay
            for part in [head, knob] {
                part.actions = ["position": NSNull(), "bounds": NSNull(), "hidden": NSNull()]
                layer?.addSublayer(part)
            }
            knob.cornerRadius = 5
            setAccessibilityElement(true)
            setAccessibilityRole(.slider)
            setAccessibilityLabel(String(localized: "Position in the sound"))
        }

        required init?(coder: NSCoder) { fatalError() }

        override var isFlipped: Bool { true }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override var mouseDownCanMoveWindow: Bool { false }

        // MARK: Places

        private func x(_ frame: Int) -> CGFloat { CGFloat(frame - visible.lowerBound) / CGFloat(visible.count) * bounds.width }
        private func frame(at x: CGFloat) -> Int {
            min(max(0, visible.lowerBound + Int(x / max(1, bounds.width) * CGFloat(visible.count))), edit.count)
        }

        private func placeHead() {
            let x = x(playhead)
            head.isHidden = x < -1 || x > bounds.width + 1
            knob.isHidden = head.isHidden
            head.frame = CGRect(x: min(max(0, x - 0.75), bounds.width - 1.5), y: Self.ruler - 6, width: 1.5, height: bounds.height - Self.ruler + 6)
            knob.frame = CGRect(x: x - 5, y: Self.ruler - 11, width: 10, height: 10)
        }

        override func layout() {
            super.layout()
            placeHead()
            needsDisplay = true
        }

        override func viewDidChangeEffectiveAppearance() {
            super.viewDidChangeEffectiveAppearance()
            needsDisplay = true
        }

        // MARK: Drawing

        override func draw(_ dirty: NSRect) {
            guard let context = NSGraphicsContext.current?.cgContext, edit.count > 0 else { return }
            let voice = NSColor(Color.voice)
            head.backgroundColor = NSColor.labelColor.cgColor
            knob.backgroundColor = NSColor.labelColor.cgColor
            placeHead()
            drawRuler()
            let area = CGRect(x: 0, y: Self.ruler, width: bounds.width, height: bounds.height - Self.ruler)
            if let selection {
                let from = max(0, x(selection.lowerBound)), to = min(bounds.width, x(selection.upperBound))
                if to > from {
                    voice.withAlphaComponent(0.14).setFill()
                    CGRect(x: from, y: area.minY, width: to - from, height: area.height).fill()
                }
            }
            let wave = area.insetBy(dx: 0, dy: 10)
            if Double(visible.count) / Double(max(1, bounds.width)) < 12 {
                drawLine(context, wave, voice)
            } else {
                Self.drawBars(context, wave, edit, visible, selection, bar: Self.bar, gap: Self.gap, colour: .secondaryLabelColor, voice: voice)
            }
            guard let selection else { return }
            for edge in [x(selection.lowerBound), x(selection.upperBound)] where edge >= -1 && edge <= bounds.width + 1 {
                voice.setFill()
                CGRect(x: edge - 0.75, y: area.minY, width: 1.5, height: area.height).fill()
                let handle = NSBezierPath(roundedRect: CGRect(x: edge - 3.5, y: area.midY - 15, width: 7, height: 30), xRadius: 3.5, yRadius: 3.5)
                handle.fill()
                NSColor.windowBackgroundColor.setStroke()
                handle.stroke()
            }
        }

        /// Bars that keep their place in the sound while it scrolls, so that nothing shimmers.
        static func drawBars(
            _ context: CGContext, _ area: CGRect, _ edit: SoundEdit, _ visible: Range<Int>, _ selection: Range<Int>?,
            bar: CGFloat, gap: CGFloat, colour: NSColor, voice: NSColor
        ) {
            let step = max(1, Int(CGFloat(visible.count) / area.width * (bar + gap)))
            let scale = area.width / CGFloat(visible.count)
            let normal = CGMutablePath(), chosen = CGMutablePath(), tooLoud = CGMutablePath()
            for index in visible.lowerBound / step...visible.upperBound / step {
                let from = index * step
                guard from < edit.count else { break }
                let found = edit.loudness(from..<min(from + step, edit.count))
                // Between the peak and the average, as peaks alone make all speech look equally loud;
                // and bent, so that quiet sound can be seen too.
                let level = pow(min(1, 0.55 * found.peak + 0.9 * found.level), 0.6)
                let height = max(bar, CGFloat(level) * area.height)
                let rect = CGRect(x: CGFloat(from - visible.lowerBound) * scale, y: area.midY - height / 2, width: bar, height: height)
                let isChosen = selection.map { $0.overlaps(from..<from + step) } ?? false
                let path = found.peak > 1 ? tooLoud : isChosen ? chosen : normal
                path.addRoundedRect(in: rect, cornerWidth: bar / 2, cornerHeight: bar / 2)
            }
            for (path, colour) in [(normal, colour), (chosen, voice), (tooLoud, NSColor.systemRed)] {
                context.addPath(path)
                context.setFillColor(colour.cgColor)
                context.fillPath()
            }
        }

        /// Close up, the wave itself: to cut exactly where it's quiet.
        private func drawLine(_ context: CGContext, _ area: CGRect, _ voice: NSColor) {
            let range = visible.clamped(to: 0..<edit.count)
            var samples = [Float](repeating: 0, count: range.count * 2)
            samples.withUnsafeMutableBufferPointer { edit.render(range, into: $0) }
            let path = CGMutablePath()
            for i in 0..<range.count {
                let value = CGFloat(max(-1, min(1, (samples[i * 2] + samples[i * 2 + 1]) / 2)))
                let point = CGPoint(x: x(range.lowerBound + i), y: area.midY - value * area.height / 2)
                if i == 0 { path.move(to: point) } else { path.addLine(to: point) }
            }
            context.addPath(path)
            context.setStrokeColor((selection == nil ? NSColor.secondaryLabelColor : voice).cgColor)
            context.setLineWidth(1.25)
            context.setLineJoin(.round)
            context.strokePath()
        }

        private func drawRuler() {
            let second = Double(SoundSource.rate)
            let step = SoundClock.step(Double(visible.count) / second / max(1, Double(bounds.width / 90)))
            let decimals = step < 0.1 ? 2 : step < 1 ? 1 : 0
            let attributes: [NSAttributedString.Key: Any] = [
                .font: NSFont.monospacedDigitSystemFont(ofSize: 10, weight: .regular), .foregroundColor: NSColor.tertiaryLabelColor,
            ]
            NSColor.separatorColor.setFill()
            // Marks are counted, not added up, so that they don't drift.
            for mark in Int(Double(visible.lowerBound) / second / step)...Int(Double(visible.upperBound) / second / step) + 1 {
                let frame = Int((Double(mark) * step * second).rounded())
                let place = x(frame)
                CGRect(x: place, y: Self.ruler - 6, width: 1, height: 6).fill()
                let text = SoundClock.text(frame, decimals: decimals) as NSString
                if place > -60, place < bounds.width - 30 { text.draw(at: CGPoint(x: place + 4, y: 5), withAttributes: attributes) }
            }
        }

        // MARK: Playing

        private func watch() {
            link?.invalidate()
            link = nil
            guard isPlaying, window != nil else { return }
            link = displayLink(target: self, selector: #selector(tick))
            link?.add(to: .main, forMode: .common)
        }

        @objc private func tick() { desk.tick(follows: drag == nil) }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            watch()
        }

        // MARK: Mouse

        private func edge(near point: NSPoint) -> (moving: Int, fixed: Int)? {
            guard let selection, point.y > Self.ruler else { return nil }
            let from = abs(x(selection.lowerBound) - point.x), to = abs(x(selection.upperBound) - point.x)
            guard min(from, to) < 6 else { return nil }
            return from < to ? (selection.lowerBound, selection.upperBound) : (selection.upperBound, selection.lowerBound)
        }

        override func mouseDown(with event: NSEvent) {
            window?.makeFirstResponder(nil)
            let point = convert(event.locationInWindow, from: nil)
            dragStart = point
            if event.clickCount == 2 { return desk.selectPhrase(at: frame(at: point.x)) }
            if event.clickCount > 2 { return desk.select(0..<edit.count) }
            if point.y < Self.ruler {
                drag = .going
                desk.seek(frame(at: point.x))
            } else if let edge = edge(near: point) {
                drag = .selecting(from: edge.fixed)
            } else if event.modifierFlags.contains(.shift) {
                let place = frame(at: point.x)
                // From the farther end of the selection, or from the playhead.
                let fixed = selection.map { place < ($0.lowerBound + $0.upperBound) / 2 ? $0.upperBound : $0.lowerBound } ?? playhead
                drag = .selecting(from: fixed)
                desk.select(fixed, place)
            } else {
                drag = .selecting(from: frame(at: point.x))
            }
        }

        override func mouseDragged(with event: NSEvent) {
            let point = convert(event.locationInWindow, from: nil)
            // Past the side, the sound moves along.
            if point.x < 0 || point.x > bounds.width {
                let beyond = point.x < 0 ? point.x : point.x - bounds.width
                desk.scroll(by: Int(beyond / bounds.width * CGFloat(visible.count) * 0.3))
            }
            switch drag {
            case .going: desk.seek(frame(at: point.x))
            case .selecting(let from):
                guard abs(point.x - dragStart.x) > 3 || selection != nil else { return }
                desk.select(from, frame(at: point.x))
            case nil: break
            }
        }

        override func mouseUp(with event: NSEvent) {
            let point = convert(event.locationInWindow, from: nil)
            defer { drag = nil }
            guard case .selecting = drag else { return }
            let isClick = abs(point.x - dragStart.x) <= 3 && !event.modifierFlags.contains(.shift)
            if isClick, edge(near: point) == nil { desk.seek(frame(at: point.x), keepsSelection: false) }
            // A repeat keeps to the new selection from now on.
            if desk.loops { desk.goOn() }
        }

        override func scrollWheel(with event: NSEvent) {
            let point = convert(event.locationInWindow, from: nil)
            if event.modifierFlags.contains(.command) || event.modifierFlags.contains(.option) {
                desk.zoom(by: exp(-Double(event.scrollingDeltaY) * (event.hasPreciseScrollingDeltas ? 0.01 : 0.1)), around: frame(at: point.x))
            } else {
                let points = abs(event.scrollingDeltaX) > abs(event.scrollingDeltaY) ? event.scrollingDeltaX : event.scrollingDeltaY
                let distance = points * (event.hasPreciseScrollingDeltas ? 1 : 12)
                desk.scroll(by: -Int(distance / max(1, bounds.width) * CGFloat(visible.count)))
            }
        }

        override func magnify(with event: NSEvent) {
            desk.zoom(by: 1 / max(0.2, 1 + Double(event.magnification)), around: frame(at: convert(event.locationInWindow, from: nil).x))
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .cursorUpdate, .activeInKeyWindow, .inVisibleRect], owner: self))
        }

        override func mouseMoved(with event: NSEvent) { cursorUpdate(with: event) }

        override func cursorUpdate(with event: NSEvent) {
            let point = convert(event.locationInWindow, from: nil)
            (point.y < Self.ruler ? NSCursor.pointingHand : edge(near: point) != nil ? .resizeLeftRight : .iBeam).set()
        }

        // MARK: Accessibility

        override func accessibilityValue() -> Any? {
            String(localized: "\(SoundClock.text(playhead)) of \(SoundClock.text(edit.count))")
        }
        override func accessibilityPerformIncrement() -> Bool { desk.perform(.forward) }
        override func accessibilityPerformDecrement() -> Bool { desk.perform(.back) }
    }
}

/// The whole sound, small, with a frame around what the big picture shows. Drag the frame to move.
struct WaveOverview: View {
    let desk: SoundDesk
    @State private var grabbed: CGFloat?

    var body: some View {
        GeometryReader { space in
            let width = max(1, space.size.width), all = CGFloat(max(1, desk.edit.count))
            let from = CGFloat(desk.visible.lowerBound) / all * width
            let length = max(8, CGFloat(desk.visible.count) / all * width)
            ZStack(alignment: .topLeading) {
                WholeWave(edit: desk.edit, selection: desk.selection)
                RoundedRectangle(cornerRadius: 6).fill(.primary.opacity(0.06))
                    .strokeBorder(.primary.opacity(0.35), lineWidth: 1.5)
                    .frame(width: length).offset(x: min(from, width - length))
                Rectangle().fill(.primary).frame(width: 1).offset(x: CGFloat(desk.playhead) / all * width)
            }
            .contentShape(.rect)
            .gesture(DragGesture(minimumDistance: 0).onChanged { drag in
                // Held by where it was grabbed; a click elsewhere centres it there.
                if grabbed == nil {
                    let start = drag.startLocation.x
                    grabbed = (from...from + length).contains(start) ? start - from : length / 2
                }
                let frame = Int((drag.location.x - grabbed!) / width * all)
                desk.show(frame..<frame + desk.visible.count)
            }.onEnded { _ in grabbed = nil })
        }
        .accessibilityHidden(true)
    }
}

/// Apart from the frame and the playhead, which move all the time, so that it's drawn only when the sound changes.
private struct WholeWave: View, Equatable {
    let edit: SoundEdit
    let selection: Range<Int>?
    @Environment(\.colorScheme) private var scheme

    nonisolated static func == (a: Self, b: Self) -> Bool { a.edit == b.edit && a.selection == b.selection }

    var body: some View {
        // A canvas doesn't tell AppKit's colours which theme they are drawn in.
        let grey = scheme == .dark ? NSColor(white: 1, alpha: 0.3) : NSColor(white: 0, alpha: 0.3)
        Canvas { context, size in
            context.withCGContext {
                WaveView.Canvas.drawBars(
                    $0, CGRect(origin: .zero, size: size).insetBy(dx: 0, dy: 4), edit, 0..<max(1, edit.count), selection,
                    bar: 1, gap: 1, colour: grey, voice: NSColor(Color.voice))
            }
        }
    }
}
