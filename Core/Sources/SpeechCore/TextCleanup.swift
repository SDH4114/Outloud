import Foundation

/// Fixes that need no language model.
public enum TextCleanup {
    /// Sounds, not words, in the languages Whisper writes them down in. Real words stay, even
    /// overused ones: "ну" and "like" can carry meaning.
    static let hesitations: Set<String> = [
        "um", "umm", "uh", "uhh", "uhm", "erm", "hmm", "mhm",
        "э", "ээ", "эээ", "эм", "эмм", "ммм", "хм", "гм",
        "äh", "ähm", "ehm", "euh", "ıı", "ııı", "əə", "əəə", "eee",
    ]

    /// Phrases Whisper is known to make up over silence and music, from subtitles it learned on.
    static let inventions: Set<String> = [
        "субтитры сделал dimatorzok", "субтитры создавал dimatorzok", "продолжение следует",
        "редактор субтитров асемкин корректор аегорова", "спасибо за просмотр",
        "thanks for watching", "thank you for watching", "please subscribe", "you",
        "izlədiyiniz üçün təşəkkürlər", "izlediğiniz için teşekkürler", "altyazı mk",
    ]

    /// Those that also turn up behind real words, in the silence at the end. The others may well have been said.
    static let endings: Set<String> = [
        "субтитры сделал dimatorzok", "субтитры создавал dimatorzok", "продолжение следует",
        "редактор субтитров асемкин корректор аегорова", "altyazı mk",
    ]

    public static func removeHesitations(_ text: String) -> String {
        let words = text.split(separator: " ", omittingEmptySubsequences: true)
        var kept: [String] = []
        var capitalizeNext = false
        for word in words {
            let bare = word.lowercased().trimmingCharacters(in: .punctuationCharacters)
            if hesitations.contains(bare) {
                if word.first?.isUppercase == true { capitalizeNext = true }
                // "Um... so" keeps no dots; "that's it, um." keeps the full stop.
                if let end = word.last, ".?!".contains(end), !word.hasSuffix(".."), let last = kept.last,
                    last.last.map({ $0.isLetter || $0.isNumber || $0 == "," }) == true
                {
                    kept[kept.count - 1] = last.trimmingCharacters(in: [","]) + String(end)
                }
                continue
            }
            var word = String(word)
            if capitalizeNext { word = word.prefix(1).uppercased() + word.dropFirst() }
            capitalizeNext = false
            kept.append(word)
        }
        return kept.joined(separator: " ")
    }

    /// Whether the whole text is one of the phrases the model makes up when nobody speaks.
    public static func isInvention(_ text: String) -> Bool {
        inventions.contains(bare(text))
    }

    /// Drops a made-up sentence from the end of what was really said.
    public static func removeInventedEnding(_ text: String) -> String {
        let end = text.lastIndex { !$0.isWhitespace && !$0.isPunctuation } ?? text.startIndex
        guard let stop = text[..<end].lastIndex(where: { ".?!…\n".contains($0) }) else { return text }
        let start = text.index(after: stop)
        return endings.contains(bare(String(text[start...]))) ? String(text[..<start]).trimmingCharacters(in: .whitespacesAndNewlines) : text
    }

    private static func bare(_ text: String) -> String {
        String(text.lowercased().unicodeScalars.filter { CharacterSet.alphanumerics.contains($0) || $0 == " " })
            .split(separator: " ").joined(separator: " ")
    }
}
