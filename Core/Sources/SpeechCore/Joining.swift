import Foundation

/// Putting pieces of text together. Chinese, Japanese and Thai, among others, are written without spaces.
enum Joining {
    static func isUnspaced(_ letter: Character) -> Bool {
        guard let code = letter.unicodeScalars.first?.value else { return false }
        return switch code {
        case 0x0E00...0x0EFF, 0x1000...0x109F, 0x1780...0x17FF: true  // Thai, Lao, Burmese, Khmer
        case 0x3000...0x30FF, 0x3400...0x4DBF, 0x4E00...0x9FFF, 0xF900...0xFAFF, 0xFF00...0xFF65: true  // Chinese, Japanese
        default: false
        }
    }

    static func join(_ parts: [String]) -> String {
        parts.reduce(into: "") { text, part in
            guard let next = part.first else { return }
            if let last = text.last, !(isUnspaced(last) && isUnspaced(next)) { text += " " }
            text += part
        }
    }

    /// The words of `text`, each with the space before it; a letter at a time where there are no spaces.
    static func pieces(_ text: String) -> [String] {
        var result: [String] = []
        for word in text.split(whereSeparator: \.isWhitespace) {
            var starts = true
            for letter in word {
                if starts || isUnspaced(letter) || result.last?.last.map(isUnspaced) == true {
                    result.append((starts && !result.isEmpty ? " " : "") + String(letter))
                } else {
                    result[result.count - 1].append(letter)
                }
                starts = false
            }
        }
        return result
    }
}
