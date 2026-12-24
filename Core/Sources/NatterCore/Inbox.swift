import Foundation

/// Adds spoken thoughts to a daily Markdown note.
public enum Inbox {
    /// The note for `date`: `2026-12-24.md`, the name Obsidian's daily notes use by default.
    public static func note(for date: Date, in folder: URL, calendar: Calendar = .current) -> URL {
        let d = calendar.dateComponents([.year, .month, .day], from: date)
        return folder.appending(path: String(format: "%04d-%02d-%02d.md", d.year!, d.month!, d.day!))
    }

    /// Adds `- 14:05 text` to the end of the day's note, creating it if need be. Nothing already
    /// in the note is rewritten.
    @discardableResult
    public static func append(_ text: String, to folder: URL, at date: Date = .now, calendar: Calendar = .current) throws -> URL {
        let t = calendar.dateComponents([.hour, .minute], from: date)
        let line = text.split(whereSeparator: \.isNewline).joined(separator: "\n  ")
        let entry = String(format: "- %02d:%02d ", t.hour!, t.minute!) + line + "\n"
        let url = note(for: date, in: folder, calendar: calendar)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        guard FileManager.default.fileExists(atPath: url.path) else {
            try Data(entry.utf8).write(to: url, options: .withoutOverwriting)
            return url
        }
        let file = try FileHandle(forUpdating: url)
        defer { try? file.close() }
        let end = try file.seekToEnd()
        var needsNewline = false
        if end > 0 {
            try file.seek(toOffset: end - 1)
            needsNewline = try file.read(upToCount: 1) != Data("\n".utf8)
        }
        try file.write(contentsOf: Data(((needsNewline ? "\n" : "") + entry).utf8))
        return url
    }
}
