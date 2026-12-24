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
    /// Length of the audio, in seconds.
    public var duration: Double

    public init(
        id: UUID = UUID(), date: Date = .now, kind: Kind, transcript: Transcript, output: String? = nil,
        source: String? = nil, duration: Double
    ) {
        self.id = id
        self.date = date
        self.kind = kind
        self.transcript = transcript
        self.output = output
        self.source = source
        self.duration = duration
    }

    public var text: String { output ?? transcript.text }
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

    public mutating func add(_ entry: HistoryEntry) throws {
        entries.insert(entry, at: 0)
        try save()
    }

    public mutating func remove(_ ids: Set<UUID>) throws {
        entries.removeAll { ids.contains($0.id) }
        try save()
    }

    /// Entries with every word of `query` somewhere in their text or source.
    public func search(_ query: String) -> [HistoryEntry] {
        let words = query.split(whereSeparator: \.isWhitespace)
        guard !words.isEmpty else { return entries }
        return entries.filter { entry in
            words.allSatisfy {
                entry.text.localizedStandardContains($0) || entry.source?.localizedStandardContains($0) == true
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
