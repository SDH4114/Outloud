import Foundation
import HuggingFace

/// A speech model that can be downloaded.
public struct SpeechModel: Identifiable, Hashable, Sendable {
    /// The Hugging Face repository.
    public let id: String
    public let name: String
    public let detail: String
    public let megabytes: Int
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

    private static func isComplete(_ directory: URL) -> Bool {
        let names = (try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? []
        return names.contains("config.json") && names.contains("tokenizer.json")
            && names.contains { $0.hasSuffix(".safetensors") }
    }
}

extension SpeechModel {
    /// Only models that earned a place in docs/benchmarks.md.
    public static let all = [
        SpeechModel(
            id: "mlx-community/whisper-large-v3-turbo-asr-4bit", name: "Turbo, light",
            detail: "The fastest, and small in memory", megabytes: 466),
        SpeechModel(
            id: "mlx-community/whisper-large-v3-turbo-asr-8bit", name: "Turbo, precise",
            detail: "Slightly slower, better with less common languages", megabytes: 867),
    ]
    public static let standard = all[0]

    public static func named(_ id: String) -> SpeechModel? { all.first { $0.id == id } }
}
