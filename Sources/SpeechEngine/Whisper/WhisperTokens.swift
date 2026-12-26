import Foundation
import Tokenizers

/// Whisper's special tokens and its text tokenizer.
struct WhisperTokens {
    /// In the order their tokens follow `<|startoftranscript|>`.
    static let languages = """
        en zh de es ru ko fr ja pt tr pl ca nl ar sv it id hi fi vi he uk el ms cs ro da hu ta no th ur hr bg lt la \
        mi ml cy sk te fa lv bn sr az sl kn et mk br eu is hy ne mn bs kk sq sw gl mr pa si km sn yo so af oc ka be \
        tg sd gu am yi lo uz fo ht ps tk nn mt sa lb my bo tl mg as tt haw ln ha ba jw su yue
        """.split(separator: " ").map(String.init)

    let text: any Tokenizer
    let endOfText = 50257
    let start = 50258
    let languageCount: Int
    let suppressed: [Int]
    /// Tokens that begin a word in Latin letters. Not the shortest: "na" and "to" are words in many alphabets.
    let latinWordStarts: [Int]

    var transcribe: Int { start + languageCount + 2 }
    var startOfPrevious: Int { start + languageCount + 4 }
    var noSpeech: Int { start + languageCount + 5 }
    var noTimestamps: Int { start + languageCount + 6 }
    var firstTimestamp: Int { start + languageCount + 7 }

    init(directory: URL, vocabulary: Int) async throws {
        guard let count = Self.languageCount(vocabulary: vocabulary) else {
            throw EngineError.unsupportedModel(directory.lastPathComponent)
        }
        languageCount = count
        guard let folder = await ModelStore.tokenizer(for: directory, vocabulary: vocabulary) else {
            throw EngineError.modelIncomplete(directory.lastPathComponent)
        }
        let text = try await AutoTokenizer.from(modelFolder: folder)
        self.text = text
        // In the vocabulary a space is written Ġ; letters of other alphabets are bytes, none of them a–z alone.
        latinWordStarts = (0..<endOfText).filter { id in
            guard let word = text.convertIdToToken(id), word.first == "Ġ", word.count > 3 else { return false }
            return word.dropFirst().allSatisfy { $0.isASCII && $0.isLetter }
        }
        struct Generation: Decodable { let suppress_tokens: [Int]? }
        let generation = (try? Data(contentsOf: directory.appending(path: "generation_config.json")))
            .flatMap { try? JSONDecoder().decode(Generation.self, from: $0) }
        suppressed = (generation?.suppress_tokens ?? []).filter { $0 >= 0 && $0 < vocabulary }
    }

    /// `nil` for models of another kind, English-only ones included.
    static func languageCount(vocabulary: Int) -> Int? {
        let count = vocabulary - 51766
        return count == 99 || count == 100 ? count : nil
    }

    func token(forLanguage code: String) -> Int? {
        Self.languages.prefix(languageCount).firstIndex(of: code).map { start + 1 + $0 }
    }

    func language(forToken token: Int) -> String? {
        let index = token - start - 1
        return (0..<languageCount).contains(index) ? Self.languages[index] : nil
    }

    /// Whether the language is written in letters other than Latin ones.
    func hasOwnAlphabet(_ token: Int) -> Bool {
        guard let code = language(forToken: token),
            let script = Locale.Language(identifier: Locale.Language(identifier: code).maximalIdentifier).script
        else { return false }
        return script != .latin
    }

    func decode(_ tokens: [Int]) -> String { text.decode(tokens: tokens.filter { $0 < endOfText }) }

    /// `text` as context the model takes for something said earlier. Whisper keeps at most 223 tokens.
    func promptTokens(_ prompt: String, limit: Int = 200) -> [Int] {
        guard !prompt.isEmpty else { return [] }
        let ids = text.encode(text: " " + prompt, addSpecialTokens: false).filter { $0 < endOfText }
        return ids.isEmpty ? [] : [startOfPrevious] + ids.prefix(limit)
    }
}

/// The languages the models know, as ISO codes, the best-known first.
public enum SpeechLanguages {
    public static let codes = WhisperTokens.languages
}
