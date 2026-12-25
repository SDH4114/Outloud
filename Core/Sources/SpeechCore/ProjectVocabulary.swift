import Foundation

/// The names in a code project, for the recogniser to expect.
public enum ProjectVocabulary {
    static let sourceExtensions: Set<String> = [
        "swift", "rs", "py", "ts", "tsx", "js", "jsx", "go", "c", "h", "cc", "cpp", "hpp", "java", "kt", "rb", "lua", "zig",
    ]
    static let skipped: Set<String> = [
        "node_modules", "target", "build", "dist", "vendor", "venv", "__pycache__", "Pods", "DerivedData",
    ]
    private static let declaration = try! NSRegularExpression(
        pattern: #"\b(?:class|struct|enum|protocol|trait|interface|type|actor|func|fn|def|function)\s+([A-Za-z_]\w{3,40})"#)

    /// The project's folder: the closest one above `url` that is a git repository.
    public static func root(containing url: URL) -> URL? {
        var folder = url.standardizedFileURL
        while folder.path != "/" {
            if FileManager.default.fileExists(atPath: folder.appending(path: ".git").path) { return folder }
            folder.deleteLastPathComponent()
        }
        return nil
    }

    /// Up to `limit` names, the most telling first: names of files and of what is declared in several
    /// places, and only those a recogniser would get wrong (`snake_case`, `CamelCase`).
    public static func terms(in root: URL, limit: Int = 40, maxFiles: Int = 1500) -> [String] {
        var scores: [String: Int] = [:]
        var files = 0
        let walker = FileManager.default.enumerator(
            at: root, includingPropertiesForKeys: [.isDirectoryKey, .fileSizeKey], options: [.skipsHiddenFiles])
        while let url = walker?.nextObject() as? URL, files < maxFiles {
            let info = try? url.resourceValues(forKeys: [.isDirectoryKey, .fileSizeKey])
            if info?.isDirectory == true {
                if skipped.contains(url.lastPathComponent) { walker?.skipDescendants() }
                continue
            }
            guard sourceExtensions.contains(url.pathExtension), (info?.fileSize ?? .max) < 400_000 else { continue }
            files += 1
            let name = url.deletingPathExtension().lastPathComponent
            if isDistinctive(name) { scores[name, default: 0] += 3 }
            guard let source = try? String(contentsOf: url, encoding: .utf8) else { continue }
            var seen: Set<String> = []
            declaration.enumerateMatches(in: source, range: NSRange(source.startIndex..., in: source)) { match, _, _ in
                guard let match, let range = Range(match.range(at: 1), in: source) else { return }
                let term = String(source[range])
                if isDistinctive(term), seen.insert(term).inserted { scores[term, default: 0] += 1 }
            }
        }
        return scores.filter { !$0.key.lowercased().contains("test") }
            .sorted { ($0.value, $1.key) > ($1.value, $0.key) }
            .prefix(limit).map(\.key)
    }

    static func isDistinctive(_ name: String) -> Bool {
        guard name.count >= 5, name.count <= 32 else { return false }
        let trimmed = name.trimmingCharacters(in: ["_"])
        return trimmed.contains("_") || trimmed.dropFirst().contains(where: \.isUppercase)
    }
}
