import Foundation

/// How to type a text with key events, which carry only a little text each.
public enum Keystroke: Equatable, Sendable {
    case text(String)
    /// A line break, typed as ⇧↩: a bare Return would send the message in a chat.
    case lineBreak

    public static func typing(_ text: String, limit: Int = 20) -> [Keystroke] {
        var result: [Keystroke] = []
        var piece = ""
        func flush() {
            if !piece.isEmpty { result.append(.text(piece)) }
            piece = ""
        }
        for character in text {
            if character.isNewline {
                flush()
                result.append(.lineBreak)
                continue
            }
            // Whole characters only: half an emoji is garbage.
            if piece.utf16.count + character.utf16.count > limit { flush() }
            piece.append(character)
        }
        flush()
        return result
    }
}
