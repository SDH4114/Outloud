import Foundation

/// Cuts long audio at its quietest moments and skips the stretches with no speech.
public struct AudioChunker: Sendable {
    public static let sampleRate = 16_000
    static let frame = 320  // 20 ms

    /// The longest piece, in seconds. Whisper reads 30 s at a time.
    public var maxSeconds: Double
    /// How far back from the limit a pause is looked for, in seconds.
    public var searchSeconds: Double

    public init(maxSeconds: Double = 28, searchSeconds: Double = 12) {
        self.maxSeconds = maxSeconds
        self.searchSeconds = searchSeconds
    }

    /// Sample ranges that together cover all the speech, in order, never overlapping. Only long
    /// silences are left out: a word cut off is worse than a second of quiet decoded.
    public func chunks(_ samples: [Float]) -> [Range<Int>] {
        let levels = Self.levels(samples)
        guard Self.hasSpeech(levels: levels) else { return [] }
        let limit = Int(maxSeconds * 50)
        if levels.count <= limit { return [0..<samples.count] }

        let floor = Self.speechThreshold(levels)
        var result: [Range<Int>] = []
        var start = 0
        while start < levels.count {
            guard let speech = levels[start...].firstIndex(where: { $0 > floor }) else { break }
            if speech - start > 100 { start = speech - 25 }
            var end = levels.count
            if end - start > limit {
                end = Self.quietest(levels, in: (start + limit - Int(searchSeconds * 50))..<(start + limit))
            }
            result.append((start * Self.frame)..<min(samples.count, end * Self.frame))
            start = end
        }
        return result
    }

    /// Whether `samples` may hold speech. Leans towards yes: the model has its own say later.
    public static func hasSpeech(_ samples: [Float]) -> Bool { hasSpeech(levels: levels(samples)) }

    private static func hasSpeech(levels: [Float]) -> Bool {
        let (noise, loud) = range(levels)
        // Speech rises and falls; a fan or an empty room stays level.
        guard loud > 0.0003, loud > noise * 3 || loud > 0.03 else { return false }
        // A click or a key press is shorter than any word: ask for 100 ms.
        let floor = speechThreshold(levels)
        return levels.lazy.filter { $0 > floor }.count >= 5
    }

    /// The end of the last pause of at least `seconds`, as the sample in the middle of it,
    /// looking only at samples after `from`.
    public static func lastPause(in samples: [Float], from: Int, seconds: Double = 0.45) -> Int? {
        let levels = levels(samples)
        let floor = speechThreshold(levels)
        let need = Int(seconds * 50)
        var run = 0
        for i in stride(from: levels.count - 1, through: max(0, from / frame), by: -1) {
            run = levels[i] <= floor ? run + 1 : 0
            if run >= need { return (i + need / 2) * frame }
        }
        return nil
    }

    /// Splits `samples` at its pauses into phrases of at least `minSeconds`, which together cover all of it.
    public static func phrases(_ samples: [Float], minSeconds: Double = 2, pause: Double = 0.24) -> [Range<Int>] {
        let levels = levels(samples)
        let floor = speechThreshold(levels)
        let need = Int(pause * 50), least = Int(minSeconds * 50)
        var cuts = [0]
        var quiet = 0
        for (i, level) in levels.enumerated() {
            if level <= floor { quiet += 1; continue }
            // A pause has just ended: cut in the middle of it.
            let middle = i - quiet / 2
            if quiet >= need, middle - cuts.last! >= least, levels.count - middle >= least { cuts.append(middle) }
            quiet = 0
        }
        let ends = cuts.dropFirst().map { $0 * frame } + [samples.count]
        return zip(cuts, ends).map { $0 * frame..<$1 }
    }

    /// Loudness (RMS) of each 20 ms.
    static func levels(_ samples: [Float]) -> [Float] {
        samples.withUnsafeBufferPointer { p in
            stride(from: 0, to: p.count, by: frame).map { start in
                let end = min(start + frame, p.count)
                var sum: Float = 0
                for i in start..<end { sum += p[i] * p[i] }
                return (sum / Float(end - start)).squareRoot()
            }
        }
    }

    /// The level above which a frame counts as speech. Relative to the recording itself:
    /// microphones differ a hundredfold in how loud they make the same voice.
    static func speechThreshold(_ levels: [Float]) -> Float {
        let (noise, loud) = range(levels)
        return max(0.0001, min(noise * 2.5, loud * 0.1))
    }

    /// The recording's quiet and loud ends. The loud end is near the top, so that one short
    /// word in a long silence still counts.
    private static func range(_ levels: [Float]) -> (noise: Float, loud: Float) {
        guard !levels.isEmpty else { return (0, 0) }
        let sorted = levels.sorted()
        return (sorted[sorted.count / 10], sorted[max(0, sorted.count - 1 - max(4, sorted.count / 50))])
    }

    /// The middle of the quietest 200 ms in `range`.
    static func quietest(_ levels: [Float], in range: Range<Int>) -> Int {
        let width = 10
        let lower = max(0, range.lowerBound)
        let upper = min(range.upperBound, levels.count)
        guard upper - lower > width else { return upper }
        var sum = levels[lower..<(lower + width)].reduce(0, +)
        var best = (sum, lower)
        for i in (lower + 1)...(upper - width) {
            sum += levels[i + width - 1] - levels[i - 1]
            if sum <= best.0 { best = (sum, i) }
        }
        return best.1 + width / 2
    }
}
