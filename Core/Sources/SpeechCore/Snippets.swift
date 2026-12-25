import Foundation

/// A phrase that types something longer.
public struct Snippet: Codable, Sendable, Hashable, Identifiable {
    public var id: UUID
    public var trigger: String
    public var text: String

    public init(id: UUID = UUID(), trigger: String, text: String) {
        self.id = id
        self.trigger = trigger
        self.text = text
    }
}

public enum Snippets {
    /// Replaces every spoken trigger with its text, whatever its case and the punctuation around it.
    public static func expand(_ text: String, with snippets: [Snippet]) -> String {
        // The longest trigger first, so "my work address" wins over "my work". One pass over the
        // text: a snippet's own text is never searched for triggers.
        let usable = snippets.filter { !$0.trigger.trimmingCharacters(in: .whitespaces).isEmpty }
            .sorted { $0.trigger.count > $1.trigger.count }
        guard !usable.isEmpty else { return text }
        let pattern = usable.map { snippet in
            "(" + snippet.trigger.split(whereSeparator: \.isWhitespace)
                .map { NSRegularExpression.escapedPattern(for: String($0)) }.joined(separator: "[\\s,]+") + ")"
        }.joined(separator: "|")
        guard let regex = try? NSRegularExpression(
            pattern: "(?<![\\p{L}\\p{N}])(?:\(pattern))(?![\\p{L}\\p{N}])", options: .caseInsensitive)
        else { return text }

        var result = text
        for match in regex.matches(in: text, range: NSRange(text.startIndex..., in: text)).reversed() {
            guard let index = usable.indices.first(where: { match.range(at: $0 + 1).location != NSNotFound }),
                var range = Range(match.range, in: result)
            else { continue }
            // The recogniser ends a lone trigger with a full stop the snippet didn't ask for.
            if range.lowerBound == result.startIndex, result[range.upperBound...] == "." {
                range = range.lowerBound..<result.endIndex
            }
            result.replaceSubrange(range, with: usable[index].text)
        }
        return result
    }
}
