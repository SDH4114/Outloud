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

    /// The languages in `entries`, the most spoken first. Files don't count: they are other people's voices.
    /// Neither does a language heard once, or hardly ever, which is as likely a mistake of recognition.
    public static func of(_ entries: [HistoryEntry]) -> [LanguageUse] {
        var found: [String: (recordings: Int, words: Int)] = [:]
        for entry in entries where entry.kind != .file {
            guard let code = entry.transcript.language else { continue }
            let words = entry.transcript.text.split(whereSeparator: \.isWhitespace).count
            found[code, default: (0, 0)].recordings += 1
            found[code, default: (0, 0)].words += words
        }
        let total = Double(max(1, found.values.reduce(0) { $0 + $1.words }))
        return found
            .map { LanguageUse(code: $0, recordings: $1.recordings, words: $1.words, share: Double($1.words) / total) }
            .filter { $0.recordings >= 2 && $0.share >= 0.03 }
            .sorted { ($0.words, $1.code) > ($1.words, $0.code) }
    }
}

/// A school mark for how well a model writes a language.
public enum Grade {
    /// `errors` is the share of words written wrong, in percent.
    public static func letter(errors: Double) -> String {
        let steps: [(Double, String)] = [
            (2.5, "A+"), (5, "A"), (7.5, "A−"), (10, "B+"), (14, "B"), (18, "B−"), (22, "C+"), (27, "C"), (35, "D"),
        ]
        return steps.first { errors <= $0.0 }?.1 ?? "F"
    }
}
