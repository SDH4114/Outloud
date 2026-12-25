import Foundation
import HuggingFace

/// A speech model that can be downloaded.
public struct SpeechModel: Identifiable, Hashable, Sendable {
    /// The Hugging Face repository.
    public let id: String
    public let name: String
    public let detail: String
    public let megabytes: Int
    /// Share of words written wrong, in percent, by language (docs/benchmarks.md).
    public let errors: [String: Double]
    /// Seconds of speech written per second on an M3 Pro.
    public let speed: Double
}

/// Finds and downloads models, in the cache that Hugging Face tools share.
public enum ModelStore {
    private static let files = [
        "config.json", "generation_config.json", "tokenizer.json", "tokenizer_config.json",
        "model.safetensors", "model-*.safetensors", "weights.safetensors",
    ]

    /// Where the model is on disk; `nil` if it isn't, or only partly.
    public static func local(_ id: String) async -> URL? {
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

    /// Deletes the model from the shared cache.
    public static func delete(_ id: String) throws {
        let folder = HubCache.default.cacheDirectory.appending(path: "models--" + id.replacing("/", with: "--"))
        guard FileManager.default.fileExists(atPath: folder.path(percentEncoded: false)) else { return }
        try FileManager.default.removeItem(at: folder)
    }

    private static func isComplete(_ directory: URL) -> Bool {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
        return names.contains("config.json") && names.contains("tokenizer.json")
            && names.contains { $0.hasSuffix(".safetensors") }
    }
}

extension SpeechModel {
    /// Only models that earned a place in docs/benchmarks.md, where the figures come from.
    public static let all = [
        standard,
        SpeechModel(
            id: "mlx-community/whisper-large-v3-turbo-asr-8bit", name: "Turbo, precise",
            detail: "Slightly slower, better with less common languages", megabytes: 867,
            errors: ["en": 6.0, "ru": 4.2, "az": 25.2], speed: 10.9),
        SpeechModel(
            id: "mlx-community/whisper-small-asr-8bit", name: "Small",
            detail: "Quick and decent in common languages", megabytes: 261,
            errors: ["en": 7.8, "ru": 13.4, "az": 67.0], speed: 31.5),
        SpeechModel(
            id: "mlx-community/whisper-base-asr-8bit", name: "Base",
            detail: "Text at once, best kept to English", megabytes: 80,
            errors: ["en": 9.7, "ru": 25.9, "az": 87.0], speed: 75.9),
        SpeechModel(
            id: "mlx-community/whisper-tiny-asr-8bit", name: "Tiny",
            detail: "The fastest and smallest, for rough notes in English", megabytes: 43,
            errors: ["en": 13.8, "ru": 32.9, "az": 105.2], speed: 93.9),
    ]
    public static let standard = SpeechModel(
        id: "mlx-community/whisper-large-v3-turbo-asr-4bit", name: "Turbo, light",
        detail: "Accurate and fast: the best choice for most", megabytes: 466,
        errors: ["en": 5.5, "ru": 4.2, "az": 30.4], speed: 11.4)

    public static func named(_ id: String) -> SpeechModel? { all.first { $0.id == id } }
}
