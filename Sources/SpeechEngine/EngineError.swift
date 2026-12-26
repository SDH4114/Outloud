import Foundation

public enum EngineError: LocalizedError, Equatable {
    case modelIncomplete(String)
    case unsupportedModel(String)
    case otherFormat(String)
    case notOnHub(String)
    case notLoaded
    case noAudio
    case unreadableFile(String)
    case notSaved(String)

    public var errorDescription: String? {
        switch self {
        case .modelIncomplete(let name): String(localized: "The model “\(name)” is missing files.")
        case .unsupportedModel(let name): String(localized: "“\(name)” isn’t a multilingual Whisper or a Parakeet TDT model.")
        case .otherFormat(let name): String(localized: "“\(name)” is in another format. Talky reads models as .safetensors, not .gguf or .bin.")
        case .notOnHub(let name): String(localized: "“\(name)” can’t be found on Hugging Face.")
        case .notLoaded: String(localized: "No model is loaded.")
        case .noAudio: String(localized: "This file has no sound.")
        case .notSaved(let name): String(localized: "“\(name)” couldn’t be saved.")
        case .unreadableFile(let name):
            MediaDecoder.ffmpegURL() == nil
                ? String(localized: "“\(name)” can’t be read. Installing ffmpeg adds support for more formats.")
                : String(localized: "“\(name)” isn’t video or audio that can be read.")
        }
    }
}
