import Foundation

/// The text shown while someone is still talking. A word shows once two guesses in a row agree on it, and
/// changes only when two in a row agree on something else: the first guess at a word is often wrong, and
/// text that keeps rewriting itself can't be read.
public struct LiveText: Sendable, Equatable {
    /// Text of finished stretches: it won't change.
    public private(set) var committed = ""
    private var current: [String] = []
    private var last: [String] = []

    /// Seconds of speech before the first guess. A shorter beginning is often taken for another language.
    public static let firstGuess = 1.0

    public init() {}

    public var full: String { Joining.join([committed, current.joined()]) }
    /// Words of the current stretch.
    public var words: [String] { current.joined().split(separator: " ").map(String.init) }
    public var isEmpty: Bool { full.isEmpty }

    /// A new guess at the stretch being spoken.
    public mutating func update(_ guess: String) {
        let new = Joining.pieces(guess)
        let agreed = Self.common(new, last)
        let kept = Self.common(new, current)
        last = new
        // Either everything on screen still holds, or two guesses agree past the point where it doesn't.
        if kept == current.count || agreed > kept { current = Array(new.prefix(max(agreed, kept))) }
    }

    /// The stretch is over and `text` is its final text.
    public mutating func commit(_ text: String) {
        committed = Joining.join([committed, text.trimmingCharacters(in: .whitespacesAndNewlines)])
        current = []
        last = []
    }

    /// How many words from the start are the same, whatever their case and punctuation.
    private static func common(_ a: [String], _ b: [String]) -> Int { zip(a, b).prefix { key($0) == key($1) }.count }
    private static func key(_ word: String) -> String { word.lowercased().trimmingCharacters(in: marks) }
    private static let marks = CharacterSet.punctuationCharacters.union(.whitespaces)
}
