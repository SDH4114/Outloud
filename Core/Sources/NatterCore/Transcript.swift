import Foundation

/// A stretch of speech with its place in the audio, in seconds.
public struct Segment: Codable, Sendable, Hashable {
    public var start: Double
    public var end: Double
    public var text: String

    public init(start: Double, end: Double, text: String) {
        self.start = start
        self.end = end
        self.text = text
    }
}

public struct Transcript: Codable, Sendable, Hashable {
    public var segments: [Segment]
    /// ISO 639-1 code of the language heard for most of the audio.
    public var language: String?

    public init(segments: [Segment] = [], language: String? = nil) {
        self.segments = segments
        self.language = language
    }

    public var text: String {
        segments.map { $0.text.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            .joined(separator: " ")
    }
}
