import Foundation
import HuggingFace

/// A speech model on offer.
public struct SpeechModel: Identifiable, Hashable, Sendable {
    /// The Hugging Face repository, or the path of a folder on this Mac.
    public let id: String
    public let name: String
    public let detail: String
    public let megabytes: Int
    /// Share of words written wrong, in percent, over the languages measured that it knows (docs/benchmarks.md). `nil` when never measured.
    public let errors: Double?
    /// Seconds of speech written per second on an M3 Pro; zero when never measured.
    public let speed: Double

    public init(id: String, name: String, detail: String, megabytes: Int, errors: Double? = nil, speed: Double = 0) {
        self.id = id
        self.name = name
        self.detail = detail
        self.megabytes = megabytes
        self.errors = errors
        self.speed = speed
    }

    public var isFolder: Bool { id.hasPrefix("/") }
    /// Parakeet can't be told what to expect: neither the user's words nor their languages.
    public var takesHints: Bool { !name.localizedCaseInsensitiveContains("parakeet") }
}

/// Finds, downloads and deletes models, in the cache that Hugging Face tools share.
public enum ModelStore {
    public static var folder: URL { HubCache.default.cacheDirectory }

    private static let files = [
        "config.json", "generation_config.json", "tokenizer.json", "tokenizer_config.json",
        "model.safetensors", "model-*.safetensors", "weights.safetensors",
    ]

    /// Where the model is on disk; `nil` if it isn't, or only partly.
    public static func local(_ id: String) async -> URL? {
        if id.hasPrefix("/") {
            let folder = URL(filePath: id, directoryHint: .isDirectory)
            return isComplete(folder) ? folder : nil
        }
        guard let repo = Repo.ID(rawValue: id),
            let directory = try? await HubClient(cache: .default).downloadSnapshot(
                of: repo, matching: files, localFilesOnly: true)
        else { return nil }
        return isComplete(directory) ? directory : nil
    }

    public static func download(
        _ id: String, progress: @escaping @MainActor @Sendable (Double) -> Void = { _ in }
    ) async throws -> URL {
        guard let repo = Repo.ID(rawValue: id) else { throw EngineError.unsupportedModel(id) }
        let directory = try await HubClient(cache: .default).downloadSnapshot(of: repo, matching: files) {
            progress($0.fractionCompleted)
        }
        guard isComplete(directory) else { throw EngineError.modelIncomplete(id) }
        return directory
    }

    /// Deletes a downloaded model from the shared cache. A folder the user brought along is theirs to delete.
    public static func delete(_ id: String) throws {
        guard !id.hasPrefix("/") else { return }
        let folder = HubCache.default.cacheDirectory.appending(path: "models--" + id.replacing("/", with: "--"))
        guard FileManager.default.fileExists(atPath: folder.path(percentEncoded: false)) else { return }
        try FileManager.default.removeItem(at: folder)
    }

    /// Multilingual Whisper, or Parakeet TDT.
    private static func canRun(_ config: Data) -> Bool {
        if ParakeetConfig.read(config) != nil { return true }
        guard let dimensions = try? JSONDecoder().decode(WhisperDimensions.self, from: config) else { return false }
        return WhisperTokens.languageCount(vocabulary: dimensions.vocabulary) != nil
    }

    /// Checks that `folder` holds a model this engine can run, and returns its size in megabytes.
    public static func inspect(_ folder: URL) throws -> Int {
        let names = contents(of: folder)
        guard names.contains("config.json") else {
            throw names.contains { $0.hasSuffix(".gguf") || $0.hasSuffix(".bin") }
                ? EngineError.otherFormat(folder.lastPathComponent) : EngineError.modelIncomplete(folder.lastPathComponent)
        }
        let config = try Data(contentsOf: folder.appending(path: "config.json"))
        guard canRun(config) else { throw EngineError.unsupportedModel(folder.lastPathComponent) }
        guard isComplete(folder) else { throw EngineError.otherFormat(folder.lastPathComponent) }
        return size(of: folder, names)
    }

    /// Asks Hugging Face whether `id` is a model this engine can run, before downloading gigabytes. Returns its size
    /// in megabytes.
    public static func inspect(repository id: String) async throws -> Int {
        guard Repo.ID(rawValue: id) != nil else { throw EngineError.notOnHub(id) }
        func fetch(_ path: String) async throws -> Data {
            let (data, response) = try await URLSession.shared.data(from: URL(string: "https://huggingface.co/" + path)!)
            guard (response as? HTTPURLResponse)?.statusCode == 200 else { throw EngineError.notOnHub(id) }
            return data
        }
        struct File: Decodable { let path: String; let size: Int? }
        let listed = try JSONDecoder().decode([File].self, from: await fetch("api/models/\(id)/tree/main"))
        guard listed.contains(where: { $0.path == "config.json" }) else { throw EngineError.otherFormat(id) }
        guard canRun(try await fetch("\(id)/resolve/main/config.json")) else { throw EngineError.unsupportedModel(id) }
        let wanted = listed.filter { file in
            file.path == "model.safetensors" || file.path == "weights.safetensors"
                || file.path.hasPrefix("model-") && file.path.hasSuffix(".safetensors")
        }
        guard !wanted.isEmpty else { throw EngineError.otherFormat(id) }
        return wanted.reduce(0) { $0 + ($1.size ?? 0) } / 1_000_000
    }

    /// Speech models that other tools left in the shared cache.
    public static func others(besides known: Set<String>) -> [(id: String, megabytes: Int)] {
        contents(of: HubCache.default.cacheDirectory).compactMap { name in
            guard name.hasPrefix("models--") else { return nil }
            let id = String(name.dropFirst("models--".count)).replacing("--", with: "/")
            let snapshots = HubCache.default.cacheDirectory.appending(path: "\(name)/snapshots")
            guard !known.contains(id), let snapshot = contents(of: snapshots).first(where: { !$0.hasPrefix(".") }),
                let megabytes = try? inspect(snapshots.appending(path: snapshot))
            else { return nil }
            return (id, megabytes)
        }
    }

    /// Many converted models come without their tokenizer. It is the same for all models of a vocabulary size.
    static func tokenizer(for folder: URL, vocabulary: Int) async -> URL? {
        if contents(of: folder).contains("tokenizer.json") { return folder }
        for model in SpeechModel.all {
            guard let other = await local(model.id),
                let config = try? Data(contentsOf: other.appending(path: "config.json")),
                let dimensions = try? JSONDecoder().decode(WhisperDimensions.self, from: config),
                dimensions.vocabulary == vocabulary
            else { continue }
            return other
        }
        return nil
    }

    private static func contents(of folder: URL) -> [String] {
        (try? FileManager.default.contentsOfDirectory(atPath: folder.path(percentEncoded: false))) ?? []
    }

    private static func size(of folder: URL, _ names: [String]) -> Int {
        names.reduce(0) { total, name in
            // The cache holds links to the real files.
            let file = folder.appending(path: name).resolvingSymlinksInPath()
            return total + ((try? file.resourceValues(forKeys: [.fileSizeKey]))?.fileSize ?? 0)
        } / 1_000_000
    }

    private static func isComplete(_ directory: URL) -> Bool {
        let names = contents(of: directory)
        return names.contains("config.json") && names.contains { $0.hasSuffix(".safetensors") }
    }
}

extension SpeechModel {
    /// The figures come from docs/benchmarks.md.
    public static let all = [
        standard,
        SpeechModel(
            id: "transcriber-app/parakeet-tdt-0.6b-v3-mlx-4bit", name: "Parakeet v3",
            detail: "By NVIDIA. Several times faster than Whisper, for 25 European languages only", megabytes: 472,
            errors: 6.5, speed: 105.4),
        SpeechModel(
            id: "selcukkubur/parakeet-ultra-mlx", name: "Parakeet Ultra",
            detail: "v3 trained further by Moondream. Better at mixed languages, just as fast", megabytes: 1254,
            errors: 5.8, speed: 80.8),
        SpeechModel(
            id: "transcriber-app/parakeet-tdt-0.6b-v2-mlx-4bit", name: "Parakeet v2",
            detail: "By NVIDIA. English only, as fast as v3", megabytes: 466,
            errors: 5.1, speed: 105.4),
        SpeechModel(
            id: "mlx-community/parakeet-tdt_ctc-110m", name: "Parakeet 110M",
            detail: "By NVIDIA. English only, the fastest of all", megabytes: 459,
            errors: 6.5, speed: 133.7),
        SpeechModel(
            id: "mlx-community/whisper-large-v3-turbo-asr-8bit", name: "Whisper Turbo, precise",
            detail: "Slightly slower, better with less common languages", megabytes: 867,
            errors: 11.8, speed: 11.3),
        SpeechModel(
            id: "mlx-community/whisper-large-v3-asr-8bit", name: "Whisper Large v3",
            detail: "The biggest. About as accurate as Turbo, and much slower", megabytes: 1264,
            errors: 11.6, speed: 6.6),
        SpeechModel(
            id: "mlx-community/whisper-medium-asr-4bit", name: "Whisper Medium",
            detail: "An older model. Turbo is more accurate at about the same speed", megabytes: 438,
            errors: 19.6, speed: 10.4),
        SpeechModel(
            id: "mlx-community/whisper-small-asr-8bit", name: "Whisper Small",
            detail: "Quick and decent in common languages", megabytes: 261,
            errors: 29.5, speed: 22.0),
        SpeechModel(
            id: "mlx-community/whisper-base-asr-8bit", name: "Whisper Base",
            detail: "Text at once, for simple phrases in common languages", megabytes: 80,
            errors: 41.3, speed: 50.3),
        SpeechModel(
            id: "mlx-community/whisper-tiny-asr-8bit", name: "Whisper Tiny",
            detail: "The fastest and smallest, for rough notes", megabytes: 43,
            errors: 50.1, speed: 65.9),
    ]
    public static let standard = SpeechModel(
        id: "mlx-community/whisper-large-v3-turbo-asr-4bit", name: "Whisper Turbo",
        detail: "Accurate and fast: the best choice for most", megabytes: 466,
        errors: 13.4, speed: 11.9)

    public static func named(_ id: String) -> SpeechModel? { all.first { $0.id == id } }
}
