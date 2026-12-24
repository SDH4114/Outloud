import Foundation

public enum ExportFormat: String, CaseIterable, Sendable, Identifiable {
    case text = "txt"
    case timestamped = "timestamps.txt"
    case srt
    case vtt

    public var id: String { rawValue }
}

public enum SubtitleWriter {
    public static func render(_ transcript: Transcript, as format: ExportFormat) -> String {
        switch format {
        case .text: paragraphs(transcript)
        case .timestamped:
            transcript.segments.map { "[\(clock($0.start))] \($0.text)" }.joined(separator: "\n") + "\n"
        case .srt:
            transcript.segments.enumerated().map { index, s in
                "\(index + 1)\n\(time(s.start, ",")) --> \(time(s.end, ","))\n\(s.text)\n"
            }.joined(separator: "\n")
        case .vtt:
            "WEBVTT\n\n" + transcript.segments.map {
                "\(time($0.start, ".")) --> \(time($0.end, "."))\n\($0.text)\n"
            }.joined(separator: "\n")
        }
    }

    /// Running text, with a new paragraph after a long pause or, at the end of a sentence, a long stretch.
    public static func paragraphs(_ transcript: Transcript) -> String {
        var result: [String] = []
        var current: [String] = []
        var length = 0
        var previousEnd: Double?
        for segment in transcript.segments {
            let pause = segment.start - (previousEnd ?? segment.start)
            let sentenceOver = current.last?.last.map { ".?!…".contains($0) } ?? false
            if !current.isEmpty, pause > 2 || (sentenceOver && length > 500) {
                result.append(current.joined(separator: " "))
                current = []
                length = 0
            }
            current.append(segment.text)
            length += segment.text.count
            previousEnd = segment.end
        }
        if !current.isEmpty { result.append(current.joined(separator: " ")) }
        return result.joined(separator: "\n\n")
    }

    /// `1:02:03`, or `2:03` within the first hour.
    public static func clock(_ seconds: Double) -> String {
        let s = Int(seconds)
        return s >= 3600
            ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
    }

    private static func time(_ seconds: Double, _ separator: String) -> String {
        let ms = Int((max(0, seconds) * 1000).rounded())
        return String(
            format: "%02d:%02d:%02d%@%03d", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, separator, ms % 1000)
    }
}
