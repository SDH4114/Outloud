import Foundation

/// How much someone speaks a language, going by what they dictated.
public struct LanguageUse: Sendable, Equatable, Identifiable {
    /// ISO 639-1 code.
    public let code: String
    public let recordings: Int
    public let words: Int
    /// Share of all dictated words.
    public let share: Double
    public var id: String { code }

    /// How much was dictated in one language. Kept apart from the history, which forgets.
    public struct Count: Codable, Sendable, Equatable {
        public var recordings = 0
        public var words = 0
        public init() {}
    }

    /// Adds `entry` to `counts`, which go by language. Files don't count: they are other people's voices.
    public static func count(_ entry: HistoryEntry, in counts: inout [String: Count]) {
        guard entry.kind != .file, let code = entry.transcript.language else { return }
        counts[code, default: Count()].recordings += 1
        counts[code, default: Count()].words += entry.transcript.text.split(whereSeparator: \.isWhitespace).count
    }

    public static func of(_ entries: [HistoryEntry]) -> [LanguageUse] {
        of(entries.reduce(into: [:]) { count($1, in: &$0) })
    }

    /// The languages counted, the most spoken first. One heard once, or hardly ever, is left out:
    /// it's as likely a mistake of recognition.
    public static func of(_ found: [String: Count]) -> [LanguageUse] {
        let total = Double(max(1, found.values.reduce(0) { $0 + $1.words }))
        return found
            .map { LanguageUse(code: $0, recordings: $1.recordings, words: $1.words, share: Double($1.words) / total) }
            .filter { $0.recordings >= 2 && $0.share >= 0.03 }
            .sorted { ($0.words, $1.code) > ($1.words, $0.code) }
    }
}
