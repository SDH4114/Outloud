import Foundation
import FoundationModels
import NaturalLanguage
import SpeechCore
import SpeechEngine
import Translation

/// Puts text into another language on this Mac: with Apple's translator where it knows both languages,
/// otherwise with the assistant.
enum Translator {
    enum Failure: LocalizedError {
        case notDownloaded(String), unknownPair(String)

        var errorDescription: String? {
            switch self {
            case .notDownloaded(let pair): String(localized: "Download \(pair) in Settings to translate")
            case .unknownPair(let pair): String(localized: "Can’t translate \(pair). It needs an assistant that knows both")
            }
        }
    }

    static func translate(_ text: String, from heard: String?, to target: String, with assistant: Assistant) async throws -> String {
        // A dictation may hold several languages; the words say best which one this is mostly.
        let source = heard ?? NLLanguageRecognizer.dominantLanguage(for: text)?.rawValue
        guard let source, source != target else { return text }
        let status = await status(from: source, to: target)
        if status == .installed {
            let session = TranslationSession(installedSource: .init(identifier: source), target: .init(identifier: target))
            return try await session.translate(text).targetText
        }
        if knows(target, assistant), knows(source, assistant) { return try await assistant.answer(Instructions.translate(text, to: languageName(target, in: "en"))) }
        let pair = "\(languageName(source)) → \(languageName(target))"
        throw status == .supported ? Failure.notDownloaded(pair) : Failure.unknownPair(pair)
    }

    /// Asked for a language it doesn't know, Apple's model hands the text back as it was.
    static func knows(_ code: String, _ assistant: Assistant) -> Bool {
        switch assistant.kind {
        case .off: false
        case .apple: SystemLanguageModel.default.supportsLocale(Locale(identifier: code))
        case .server: true
        }
    }

    @concurrent static func status(from source: String, to target: String) async -> LanguageAvailability.Status {
        await LanguageAvailability().status(from: .init(identifier: source), to: .init(identifier: target))
    }

    @concurrent private static func apples() async -> [String] {
        await LanguageAvailability().supportedLanguages.compactMap { $0.languageCode?.identifier }
    }

    /// Languages that Apple's translator or the assistant writes, as ISO codes in the order of their names.
    static func targets(with assistant: Assistant) async -> [String] {
        Set(await apples() + SpeechLanguages.codes.filter { knows($0, assistant) }).sorted { languageName($0) < languageName($1) }
    }
}
