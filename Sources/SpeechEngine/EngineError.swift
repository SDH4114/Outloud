import Foundation

public enum EngineError: LocalizedError, Equatable {
    case modelIncomplete(String)
    case unsupportedModel(String)
    case notLoaded
    case noAudio
    case unreadableFile(String)

    public var errorDescription: String? {
        switch self {
        case .modelIncomplete(let name): "The model “\(name)” is missing files. Download it again."
        case .unsupportedModel(let name): "“\(name)” isn’t a multilingual Whisper model."
        case .notLoaded: "No model is loaded."
        case .noAudio: "This file has no sound."
        case .unreadableFile(let name):
            MediaDecoder.ffmpegURL() == nil
                ? "“\(name)” can’t be read. Installing ffmpeg adds support for more formats."
                : "“\(name)” isn’t video or audio that can be read."
        }
    }
}
