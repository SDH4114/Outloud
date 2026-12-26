import Accelerate
import Foundation

/// How loud a stretch of sound is: its highest point, and its power (mean square).
public struct Loudness: Sendable, Equatable {
    public var peak: Float = 0
    public var power: Float = 0

    public init(peak: Float = 0, power: Float = 0) {
        self.peak = peak
        self.power = power
    }

    public var level: Float { power.squareRoot() }
}

/// Decoded sound that never changes: 48 kHz stereo, interleaved. It lies in a file rather than in memory,
/// since an hour takes 1.4 GB; macOS reads in what is needed.
public final class SoundSource: Sendable {
    public static let rate = 48_000
    static let bytesPerFrame = 8

    /// Length in frames.
    public let count: Int
    /// Whether both channels are the same.
    public let isMono: Bool
    private let data: Data
    /// Loudness of every 256 frames, then of every 2048, and so on: a whole hour is drawn from few numbers.
    private let levels: [[Loudness]]
    static let bin = 256, step = 8

    /// Takes over a file of raw samples. The file loses its name at once, so nothing is left behind
    /// however the app ends.
    public convenience init(takingOver file: URL) throws {
        let data = try Data(contentsOf: file, options: .alwaysMapped)
        try FileManager.default.removeItem(at: file)
        self.init(data)
    }

    public convenience init(samples: [Float]) { self.init(samples.withUnsafeBytes { Data($0) }) }

    private init(_ data: Data) {
        self.data = data
        let count = data.count / Self.bytesPerFrame
        self.count = count
        var isMono = true
        var bins: [Loudness] = []
        bins.reserveCapacity(count / Self.bin + 1)
        data.withUnsafeBytes { raw in
            let samples = raw.bindMemory(to: Float.self)
            for start in stride(from: 0, to: count, by: Self.bin) {
                let piece = UnsafeBufferPointer(rebasing: samples[start * 2..<min(start + Self.bin, count) * 2])
                bins.append(Self.measure(piece))
                if isMono { isMono = !stride(from: 0, to: piece.count, by: 2).contains { piece[$0] != piece[$0 + 1] } }
            }
        }
        self.isMono = isMono
        var levels = [bins]
        while let last = levels.last, last.count > Self.step {
            levels.append(stride(from: 0, to: last.count, by: Self.step).map { start in
                Self.combine(last[start..<min(start + Self.step, last.count)])
            })
        }
        self.levels = levels
    }

    /// Reads interleaved samples of `range`, which must lie within the sound.
    func read<Result>(_ range: Range<Int>, _ body: (UnsafeBufferPointer<Float>) -> Result) -> Result {
        data.withUnsafeBytes { raw in
            body(UnsafeBufferPointer(rebasing: raw.bindMemory(to: Float.self)[range.lowerBound * 2..<range.upperBound * 2]))
        }
    }

    func loudness(_ range: Range<Int>) -> Loudness {
        guard !range.isEmpty else { return Loudness() }
        // Exact when close up. Farther out, bins that stick out at the ends don't show.
        if range.count < Self.bin * 2 { return read(range, Self.measure) }
        var size = Self.bin, level = 0
        while level + 1 < levels.count, size * Self.step * 2 <= range.count {
            size *= Self.step
            level += 1
        }
        let bins = levels[level]
        let first = range.lowerBound / size
        return Self.combine(bins[first..<min(bins.count, max(first + 1, range.upperBound / size))])
    }

    private static func measure(_ samples: UnsafeBufferPointer<Float>) -> Loudness {
        var result = Loudness()
        guard let base = samples.baseAddress, !samples.isEmpty else { return result }
        vDSP_maxmgv(base, 1, &result.peak, vDSP_Length(samples.count))
        vDSP_measqv(base, 1, &result.power, vDSP_Length(samples.count))
        return result
    }

    private static func combine(_ bins: ArraySlice<Loudness>) -> Loudness {
        var result = Loudness()
        for bin in bins {
            result.peak = max(result.peak, bin.peak)
            result.power += bin.power
        }
        result.power /= Float(max(1, bins.count))
        return result
    }
}
