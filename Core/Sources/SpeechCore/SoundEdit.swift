import Accelerate
import Foundation

/// A sound being edited: an ordered list of clips pointing into sources that are never touched.
/// Edits only change the list, so they are instant and undoing means keeping the previous value.
/// Positions are frames, 48 000 a second.
public struct SoundEdit: Sendable, Equatable {
    public struct Clip: Sendable, Equatable {
        /// `nil` is silence.
        var source: SoundSource?
        var start = 0
        var count: Int
        var gain: Float = 1
        /// Straight changes of volume from one end of the clip to the other, multiplied together.
        var ramps: [Ramp] = []

        struct Ramp: Sendable, Equatable { var from: Float, to: Float }

        public static func == (a: Self, b: Self) -> Bool {
            a.source === b.source && a.start == b.start && a.count == b.count && a.gain == b.gain && a.ramps == b.ramps
        }

        func slice(_ range: Range<Int>) -> Clip {
            var part = self
            part.start += range.lowerBound
            part.count = range.count
            part.ramps = ramps.map { Ramp(from: value($0, at: range.lowerBound), to: value($0, at: range.upperBound)) }
            return part
        }

        func value(_ ramp: Ramp, at frame: Int) -> Float { ramp.from + (ramp.to - ramp.from) * Float(frame) / Float(count) }
        func volume(at frame: Int) -> Float { ramps.reduce(gain) { $0 * value($1, at: frame) } }

        /// Whether `next` goes on where this clip ends, without a jump to be heard.
        func flows(into next: Clip) -> Bool {
            guard source === next.source, source == nil || start + count == next.start else { return false }
            let (a, b) = (volume(at: count), next.volume(at: 0))
            return a == b || (min(a, b) > 0 && max(a, b) / min(a, b) < 2)
        }
    }

    public private(set) var clips: [Clip] = []
    /// Where each clip starts.
    private var starts: [Int] = []
    public private(set) var count = 0

    public init() {}
    public init(_ source: SoundSource) { self.init([Clip(source: source, count: source.count)]) }

    private init(_ clips: [Clip]) {
        self.clips = clips.filter { $0.count > 0 }
        for clip in self.clips {
            starts.append(count)
            count += clip.count
        }
    }

    public var isMono: Bool { clips.allSatisfy { $0.source?.isMono ?? true } }
    public var seconds: Double { Double(count) / Double(SoundSource.rate) }

    /// Clips and the parts of them that lie in `range`.
    private func parts(_ range: Range<Int>) -> some Sequence<(index: Int, part: Range<Int>)> {
        // The last clip starting at or before the range.
        var low = 0, high = starts.count
        while low < high {
            let middle = (low + high) / 2
            if starts[middle] <= range.lowerBound { low = middle + 1 } else { high = middle }
        }
        return (max(0, low - 1)..<max(low, starts.count)).lazy.prefix { $0 < starts.count && starts[$0] < range.upperBound }
            .compactMap { i in
                let from = max(0, range.lowerBound - starts[i]), to = min(clips[i].count, range.upperBound - starts[i])
                return from < to ? (i, from..<to) : nil
            }
    }

    // MARK: - Editing

    public func copy(_ range: Range<Int>) -> SoundEdit {
        SoundEdit(parts(range).map { $0.part == 0..<clips[$0.index].count ? clips[$0.index] : clips[$0.index].slice($0.part) })
    }

    public func replacing(_ range: Range<Int>, with other: SoundEdit = SoundEdit()) -> SoundEdit {
        SoundEdit(copy(0..<range.lowerBound).clips + other.clips + copy(range.upperBound..<count).clips)
    }

    private func changing(_ range: Range<Int>, _ change: (inout Clip, _ offset: Int) -> Void) -> SoundEdit {
        var part = copy(range)
        for i in part.clips.indices { change(&part.clips[i], part.starts[i]) }
        return replacing(range, with: part)
    }

    public func silencing(_ range: Range<Int>) -> SoundEdit { replacing(range, with: SoundEdit([Clip(source: nil, count: range.count)])) }

    public func amplifying(_ range: Range<Int>, by gain: Float) -> SoundEdit { changing(range) { clip, _ in clip.gain *= gain } }

    /// From nothing to full volume over `range`, or the other way round.
    public func fading(_ range: Range<Int>, in rises: Bool) -> SoundEdit {
        let length = Float(range.count)
        return changing(range) { clip, offset in
            let from = Float(offset) / length, to = Float(offset + clip.count) / length
            clip.ramps.append(rises ? .init(from: from, to: to) : .init(from: 1 - from, to: 1 - to))
        }
    }

    // MARK: - Listening

    /// Where two clips meet mid-wave, volume dips for 3 ms: otherwise every cut clicks.
    static let edge = 144

    /// Writes interleaved stereo samples of `range`, silent past the end, over `out`.
    public func render(_ range: Range<Int>, into out: UnsafeMutableBufferPointer<Float>) {
        out.update(repeating: 0)
        for (i, part) in parts(range) {
            let clip = clips[i]
            guard let source = clip.source else { continue }
            let place = out.baseAddress! + (starts[i] + part.lowerBound - range.lowerBound) * 2
            let frames = vDSP_Length(part.count)
            var gain = clip.gain
            source.read(clip.start + part.lowerBound..<clip.start + part.upperBound) {
                vDSP_vsmul($0.baseAddress!, 1, &gain, place, 1, frames * 2)
            }
            for ramp in clip.ramps {
                var value = clip.value(ramp, at: part.lowerBound), step = (ramp.to - ramp.from) / Float(clip.count)
                vDSP_vrampmul2(place, place + 1, 2, &value, &step, place, place + 1, 2, frames)
            }
            let edge = min(Self.edge, clip.count / 2)
            if i > 0 ? !clips[i - 1].flows(into: clip) : clip.start > 0 {
                for frame in part.clamped(to: 0..<edge) { scale(place, frame - part.lowerBound, Float(frame) / Float(edge)) }
            }
            if i + 1 < clips.count ? !clip.flows(into: clips[i + 1]) : clip.start + clip.count < source.count {
                for frame in part.clamped(to: clip.count - edge..<clip.count) {
                    scale(place, frame - part.lowerBound, Float(clip.count - 1 - frame) / Float(edge))
                }
            }
        }
    }

    private func scale(_ samples: UnsafeMutablePointer<Float>, _ frame: Int, _ gain: Float) {
        samples[frame * 2] *= gain
        samples[frame * 2 + 1] *= gain
    }

    // MARK: - Looking

    public func loudness(_ range: Range<Int>) -> Loudness {
        var result = Loudness()
        for (i, part) in parts(range) {
            let clip = clips[i]
            guard let source = clip.source else { continue }
            let found = source.loudness(clip.start + part.lowerBound..<clip.start + part.upperBound)
            let from = clip.volume(at: part.lowerBound), to = clip.volume(at: part.upperBound)
            result.peak = max(result.peak, found.peak * max(from, to))
            result.power += found.power * (from * from + to * to) / 2 * Float(part.count)
        }
        result.power /= Float(max(1, range.count))
        return result
    }

    static let window = SoundSource.rate / 50

    private func levels(_ range: Range<Int>) -> [Float] {
        stride(from: range.lowerBound, to: range.upperBound, by: Self.window).map {
            loudness($0..<min($0 + Self.window, range.upperBound)).level
        }
    }

    /// Silence made by editing says nothing about how quiet the room was.
    private static func threshold(_ levels: [Float]) -> Float { AudioChunker.speechThreshold(levels.filter { $0 > 0 }) }

    /// Stretches of at least `seconds` where nobody speaks. None in sound that is even all along, like music.
    public func pauses(_ seconds: Double) -> [Range<Int>] {
        let levels = levels(0..<count)
        guard let loudest = levels.max(), loudest > 0 else { return [] }
        let threshold = Self.threshold(levels)
        let need = Int(seconds * 50)
        var result: [Range<Int>] = []
        var quiet = 0
        for i in 0...levels.count {
            if i < levels.count, levels[i] <= threshold { quiet += 1; continue }
            if quiet >= need { result.append((i - quiet) * Self.window..<min(count, i * Self.window)) }
            quiet = 0
        }
        return result
    }

    /// Cuts pauses longer than `longest` seconds down to `rest`, keeping the parts next to the words.
    public func shorteningPauses(longerThan longest: Double = 0.7, to rest: Double = 0.35) -> SoundEdit {
        let side = Int(rest / 2 * Double(SoundSource.rate))
        var kept: [Clip] = []
        var from = 0
        for pause in pauses(longest) {
            kept += copy(from..<pause.lowerBound + side).clips
            from = pause.upperBound - side
        }
        return from == 0 ? self : SoundEdit(kept + copy(from..<count).clips)
    }

    /// What is said without a break around `frame`.
    public func phrase(at frame: Int, pause: Double = 0.3) -> Range<Int> {
        let pauses = pauses(pause)
        if let here = pauses.first(where: { $0.contains(frame) }) { return here }
        // A little air, so that soft first and last sounds stay in.
        let air = SoundSource.rate / 20
        let from = pauses.last { $0.upperBound <= frame }.map { $0.upperBound - air } ?? 0
        let to = pauses.first { $0.lowerBound > frame }.map { $0.lowerBound + air } ?? count
        return from..<to
    }

    /// How much to amplify `range` for its speech to be as loud as podcasts usually are, without distortion.
    public func gainToNormalise(_ range: Range<Int>) -> Float {
        let peak = loudness(range).peak
        guard peak > 0.0001 else { return 1 }
        let levels = levels(range)
        let threshold = Self.threshold(levels)
        let loud = levels.filter { $0 > threshold }
        let power = loud.reduce(0) { $0 + $1 * $1 } / Float(max(1, loud.count))
        return min(Self.gain(decibels: -18) / max(power.squareRoot(), 1e-5), Self.gain(decibels: -1) / peak)
    }

    public static func gain(decibels: Float) -> Float { pow(10, decibels / 20) }
}

/// Positions in a sound as text.
public enum SoundClock {
    /// `1:02:03.4`, or `2:03.4` within the first hour.
    public static func text(_ frame: Int, decimals: Int = 1) -> String {
        let scale = Int(pow(10, Double(decimals)))
        let ticks = frame * scale / SoundSource.rate
        let whole = SubtitleWriter.clock(Double(ticks / scale))
        return decimals == 0 ? whole : whole + "." + String(format: "%0\(decimals)d", ticks % scale)
    }

    /// Seconds between marks on a ruler, so that they are at least `room` seconds apart.
    public static func step(_ room: Double) -> Double {
        [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800].first { $0 >= room } ?? 3600
    }
}
