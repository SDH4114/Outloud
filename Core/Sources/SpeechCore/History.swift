import Foundation

public struct HistoryEntry: Codable, Sendable, Hashable, Identifiable {
    public enum Kind: String, Codable, Sendable { case dictation, inbox, edit, file }

    public var id: UUID
    public var date: Date
    public var kind: Kind
    public var transcript: Transcript
    /// The text as it was typed, when that differs from what was heard.
    public var output: String?
    /// The app it was typed into, or the file it came from.
    public var source: String?
    /// The user's own name for it.
    public var title: String?
    /// Finds the original file again, even renamed or moved.
    public var bookmark: Data?
    /// Length of the audio, in seconds.
    public var duration: Double

    public init(
        id: UUID = UUID(), date: Date = .now, kind: Kind, transcript: Transcript, output: String? = nil,
        source: String? = nil, bookmark: Data? = nil, duration: Double
    ) {
        self.id = id
        self.date = date
        self.kind = kind
        self.transcript = transcript
        self.output = output
        self.source = source
        self.bookmark = bookmark
        self.duration = duration
    }

    public var text: String { output ?? transcript.text }

    /// Where the original file is now; `nil` if it's gone.
    public var file: URL? {
        guard let bookmark else { return nil }
        var isStale = false
        guard let url = try? URL(resolvingBookmarkData: bookmark, options: [.withoutUI, .withoutMounting], bookmarkDataIsStale: &isStale),
            FileManager.default.fileExists(atPath: url.path(percentEncoded: false))
        else { return nil }
        return url
    }
}

/// Everything transcribed, newest first, kept in one JSON file.
public struct History: Sendable {
    public private(set) var entries: [HistoryEntry] = []
    private let url: URL

    /// Opens the history at `url`. A file that can't be read is set aside, never overwritten.
    public init(url: URL) {
        self.url = url
        guard let data = try? Data(contentsOf: url) else { return }
        do {
            entries = try Self.decoder.decode([HistoryEntry].self, from: data)
        } catch {
            let stamp = Int(Date.now.timeIntervalSince1970)
            try? FileManager.default.moveItem(at: url, to: url.appendingPathExtension("unreadable-\(stamp)"))
        }
    }

    /// Adds `entry` and forgets the oldest ones beyond `limit`; `nil` keeps everything.
    public mutating func add(_ entry: HistoryEntry, limit: Int? = nil) throws {
        entries.insert(entry, at: 0)
        entries.removeAll { [old = excess(limit)] in old.contains($0.id) }
        try save()
    }

    /// Puts deleted entries back where they were.
    public mutating func restore(_ deleted: [HistoryEntry]) throws {
        entries = (entries + deleted.filter { entry in !entries.contains { $0.id == entry.id } }).sorted { $0.date > $1.date }
        try save()
    }

    /// The entries beyond the newest `limit`. What was said and transcripts of files are counted apart,
    /// so that ten short dictations don't push out a lecture.
    public func excess(_ limit: Int?) -> Set<UUID> {
        guard let limit else { return [] }
        let files = entries.filter { $0.kind == .file }, said = entries.filter { $0.kind != .file }
        return Set((files.dropFirst(limit) + said.dropFirst(limit)).map(\.id))
    }

    /// Gives an entry a name; `nil` takes it away.
    public mutating func rename(_ id: UUID, to title: String?) throws {
        guard let i = entries.firstIndex(where: { $0.id == id }) else { return }
        entries[i].title = title
        try save()
    }

    public mutating func remove(_ ids: Set<UUID>) throws {
        entries.removeAll { ids.contains($0.id) }
        try save()
    }

    /// Entries with every word of `query` somewhere in their text, name or source.
    public func search(_ query: String) -> [HistoryEntry] {
        let words = query.split(whereSeparator: \.isWhitespace)
        guard !words.isEmpty else { return entries }
        return entries.filter { entry in
            words.allSatisfy {
                entry.text.localizedStandardContains($0) || entry.source?.localizedStandardContains($0) == true
                    || entry.title?.localizedStandardContains($0) == true
            }
        }
    }

    private func save() throws {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Self.encoder.encode(entries).write(to: url, options: .atomic)
    }

    private static let encoder = {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        return encoder
    }()
    private static let decoder = {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return decoder
    }()
}
