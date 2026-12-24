import Foundation

/// The text shown while someone is still talking. Each new guess replaces the last one, but the
/// words two guesses in a row agree on are settled, so what has been read doesn't flicker.
public struct LiveText: Sendable, Equatable {
    /// Text of finished stretches: it won't change.
    public private(set) var committed = ""
    /// Words of the current stretch that recent guesses agree on.
    public private(set) var stable = ""
    /// The latest words, which may still change.
    public private(set) var tentative = ""

    public init() {}

    public var full: String { Self.join([committed, stable, tentative]) }
    public var isEmpty: Bool { full.isEmpty }

    /// A new guess at the stretch being spoken.
    public mutating func update(_ guess: String) {
        let new = guess.split(whereSeparator: \.isWhitespace).map(String.init)
        let old = Self.join([stable, tentative]).split(separator: " ").map(String.init)
        var agreed = 0
        while agreed < min(new.count, old.count), Self.key(new[agreed]) == Self.key(old[agreed]) { agreed += 1 }
        stable = new.prefix(agreed).joined(separator: " ")
        tentative = new.dropFirst(agreed).joined(separator: " ")
    }

    /// The stretch is over and `text` is its final text.
    public mutating func commit(_ text: String) {
        committed = Self.join([committed, text.trimmingCharacters(in: .whitespacesAndNewlines)])
        stable = ""
        tentative = ""
    }

    private static func join(_ parts: [String]) -> String { parts.filter { !$0.isEmpty }.joined(separator: " ") }
    private static func key(_ word: String) -> String {
        word.lowercased().trimmingCharacters(in: .punctuationCharacters)
    }
}
