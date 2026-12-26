import Foundation

/// Words borrowed from another language in the middle of a sentence.
public enum ForeignWords {
    /// `text`, with the words that `seen` had in Latin letters and `text` spells in another alphabet put back.
    ///
    /// Two readings of the same speech often differ in just that: "deploy" on screen, then "деплой" typed.
    /// What was on screen is what the speaker expects. Only words that sound alike are taken over.
    public static func keep(from seen: [String], in text: String) -> String {
        let words = text.split(separator: " ", omittingEmptySubsequences: false).map(String.init)
        guard seen.contains(where: isLatin), words.contains(where: { !isLatin($0) }), words.count * seen.count < 250_000 else { return text }
        // The usual alignment of two texts, where changing the alphabet costs less than changing the word.
        let sounds = words.map(sound), heard = seen.map(sound)
        func price(_ i: Int, _ j: Int) -> Double {
            if bare(words[i]) == bare(seen[j]) { return 0 }
            return alike(sounds[i], heard[j]) ? 0.3 : 1.5
        }
        var costs = [[Double]](repeating: [Double](repeating: 0, count: seen.count + 1), count: words.count + 1)
        for i in 0...words.count {
            for j in 0...seen.count {
                if i == 0 || j == 0 { costs[i][j] = Double(i + j); continue }
                costs[i][j] = min(costs[i - 1][j - 1] + price(i - 1, j - 1), costs[i - 1][j] + 1, costs[i][j - 1] + 1)
            }
        }
        var result = words
        var i = words.count, j = seen.count
        while i > 0, j > 0 {
            if costs[i][j] == costs[i - 1][j - 1] + price(i - 1, j - 1) {
                i -= 1
                j -= 1
                if isLatin(seen[j]), !isLatin(words[i]), alike(sounds[i], heard[j]) { result[i] = dress(seen[j], like: words[i]) }
            } else if costs[i][j] == costs[i - 1][j] + 1 { i -= 1 } else { j -= 1 }
        }
        return result.joined(separator: " ")
    }

    /// Whether a rewrite left the alphabet of `text`: a sure sign of a translation, even where words of two languages mix.
    public static func leavesAlphabet(of text: String, in new: String) -> Bool {
        func share(_ text: String) -> Double {
            let letters = text.unicodeScalars.filter(CharacterSet.letters.contains)
            return letters.isEmpty ? 0 : Double(letters.count { $0.value > 0x24F }) / Double(letters.count)
        }
        let (before, after) = (share(text), share(new))
        return before > 0.2 && after < 0.05 || before < 0.05 && after > 0.2
    }

    private static func bare(_ word: String) -> String { word.lowercased().trimmingCharacters(in: .punctuationCharacters) }

    private static func isLatin(_ word: String) -> Bool {
        let letters = word.unicodeScalars.filter(CharacterSet.letters.contains)
        return !letters.isEmpty && letters.allSatisfy(\.isASCII)
    }

    /// The consonants, roughly as they sound: vowels are what alphabets disagree on most.
    private static func sound(_ word: String) -> [Character] {
        let latin = (bare(word).applyingTransform(.toLatin, reverse: false) ?? word)
            .applyingTransform(.stripDiacritics, reverse: false) ?? word
        var result: [Character] = []
        for letter in latin.lowercased() where letter.isASCII && letter.isLetter && !"aeiouyjhw".contains(letter) {
            let letter: Character = switch letter { case "c", "q": "k"; case "z": "s"; default: letter }
            if result.last != letter { result.append(letter) }
        }
        return result
    }

    /// Short words sound like too many others.
    private static func alike(_ a: [Character], _ b: [Character]) -> Bool {
        guard a.count >= 2, b.count >= 2 else { return false }
        return a == b || a.count >= 3 && b.count >= 3 && abs(a.count - b.count) <= 1 && distance(a, b) <= max(a.count, b.count) / 3
    }

    private static func distance(_ a: [Character], _ b: [Character]) -> Int {
        var row = Array(0...b.count)
        for i in 1...a.count {
            var diagonal = row[0]
            row[0] = i
            for j in 1...b.count {
                let up = row[j]
                row[j] = min(diagonal + (a[i - 1] == b[j - 1] ? 0 : 1), up + 1, row[j - 1] + 1)
                diagonal = up
            }
        }
        return row[b.count]
    }

    /// `word` with the punctuation that `other` had around it.
    private static func dress(_ word: String, like other: String) -> String {
        let marks = CharacterSet.punctuationCharacters
        let head = other.unicodeScalars.prefix { marks.contains($0) }, tail = other.unicodeScalars.reversed().prefix { marks.contains($0) }.reversed()
        return String(String.UnicodeScalarView(head)) + word.trimmingCharacters(in: marks) + String(String.UnicodeScalarView(tail))
    }
}
