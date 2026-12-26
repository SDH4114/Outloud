import Foundation
import MLX
import SpeechCore
import NaturalLanguage

public struct DecodeOptions: Sendable {
    /// Languages to choose from, as ISO 639-1 codes. Empty means any.
    public var languages: [String]
    /// The languages this person is known to speak. All are favoured alike over the rest of the world's,
    /// never one over another: what was spoken last says little about what is spoken now.
    public var familiar: [String]
    /// Names and terms likely to come up, or the text just before this audio.
    public var prompt: String
    /// Splits the text into phrases with times. Dictation doesn't need it and is quicker without.
    public var timestamps: Bool
    /// Encode only as much of the 30 s window as there is audio. Quicker, slightly less accurate.
    public var shortWindow: Bool
    /// Seconds of silence after the audio in a short window. With 2 the model often said everything twice.
    public var room = 6.0
    /// Leaves words from languages in Latin letters as they are, instead of spelling them in the alphabet of the rest.
    public var foreign: Float = 3
    /// Windows decoded side by side.
    public var batch: Int

    public init(
        languages: [String] = [], familiar: [String] = [], prompt: String = "", timestamps: Bool = false, shortWindow: Bool = false,
        batch: Int = 4
    ) {
        self.languages = languages
        self.familiar = familiar
        self.prompt = prompt
        self.timestamps = timestamps
        self.shortWindow = shortWindow
        self.batch = batch
    }
}

/// Speech recognition: one model, Whisper or Parakeet, one request at a time, all on the GPU.
public actor WhisperEngine {
    private static let thread = InferenceThread(name: "talky.inference")
    public nonisolated var unownedExecutor: UnownedSerialExecutor { Self.thread.asUnownedSerialExecutor() }

    private var decoder: WhisperDecoder?
    private var parakeet: Parakeet?
    public private(set) var loadedModel: URL?
    private var loading: (directory: URL, task: Task<Void, any Error>)?

    public init() {}

    public var isLoaded: Bool { decoder != nil || parakeet != nil }

    /// Loads the model in `directory`, unless it is loaded already, and runs it once so that the
    /// first real request doesn't pay for compiling shaders.
    public func load(_ directory: URL) async throws {
        guard loadedModel != directory else { return }
        // Several callers may ask while the model is still loading: they share the one load.
        if let loading, loading.directory == directory { return try await loading.task.value }
        let task = Task { try await read(directory) }
        loading = (directory, task)
        defer { if loading?.task == task { loading = nil } }
        try await task.value
    }

    private func read(_ directory: URL) async throws {
        unload()
        Memory.cacheLimit = 512 << 20
        if ParakeetConfig.read(try Data(contentsOf: directory.appending(path: "config.json"))) != nil {
            parakeet = try Parakeet.load(from: directory)
            loadedModel = directory
            _ = try parakeet?.transcribe([Float](repeating: 0, count: 32_000))
            return
        }
        let network = try WhisperNetwork.load(from: directory)
        let tokens = try await WhisperTokens(directory: directory, vocabulary: network.dimensions.vocabulary)
        decoder = WhisperDecoder(network: network, tokens: tokens)
        loadedModel = directory
        _ = try decodeWindows([ArraySlice([Float](repeating: 0, count: 16_000))], DecodeOptions(shortWindow: true))
    }

    public func unload() {
        decoder = nil
        parakeet = nil
        loadedModel = nil
        Memory.clearCache()
    }

    /// Transcribes 16 kHz mono audio of any length. `progress` gets the finished share and the text so far.
    /// `beforeBatch` runs ahead of each batch of windows; a long file waits there while someone dictates.
    public func transcribe(
        _ samples: [Float], options: DecodeOptions = DecodeOptions(),
        beforeBatch: (@Sendable () async -> Void)? = nil,
        progress: (@Sendable (Double, Transcript) -> Void)? = nil
    ) async throws -> Transcript {
        guard isLoaded else { throw EngineError.notLoaded }
        guard AudioChunker.hasSpeech(samples) else { return Transcript() }
        let chunks = AudioChunker().chunks(samples)
        var result = Transcript()
        var heard: [String: Int] = [:]
        for start in stride(from: 0, to: chunks.count, by: parakeet == nil ? max(1, options.batch) : 1) {
            await beforeBatch?()
            try Task.checkCancellation()
            if let parakeet {
                let range = chunks[start]
                let tokens = try parakeet.transcribe(Array(samples[range]))
                result.segments += phrases(tokens, of: parakeet, offset: Double(range.lowerBound) / 16_000, splits: options.timestamps)
                result.language = Self.mainLanguage(of: result.text, among: options.languages)
                progress?(Double(range.upperBound) / Double(samples.count), result)
                continue
            }
            let group = Array(chunks[start..<min(start + max(1, options.batch), chunks.count)])
            for (range, parts) in zip(group, try decodeWindows(group.map { samples[$0] }, options)) {
                for part in parts {
                    let offset = Double(range.lowerBound + part.samples.lowerBound) / 16_000
                    result.segments += segments(part.row, offset: offset, length: Double(part.samples.count) / 16_000)
                    if let language = part.row.language { heard[language, default: 0] += part.samples.count }
                }
            }
            result.language = heard.max { $0.value < $1.value }?.key
            progress?(Double(group.last!.upperBound) / Double(samples.count), result)
        }
        return result
    }

    /// What was heard in a part of a window. Most windows are one part; one in several languages is more.
    private struct Part {
        let samples: Range<Int>
        let row: WhisperDecoder.Row
    }

    private func decodeWindows(_ clips: [ArraySlice<Float>], _ options: DecodeOptions) throws -> [[Part]] {
        guard let decoder else { throw EngineError.notLoaded }
        var window = MelSpectrogram.windowSamples
        if options.shortWindow {
            // Room after the last word, or the model runs on; whole encoder positions are 320 samples.
            let longest = clips.map(\.count).max() ?? 0
            window = min(window, (longest + Int(options.room * 16_000) + 319) / 320 * 320)
        }
        let mel = MelSpectrogram.compute(clips, samples: window, mels: decoder.network.dimensions.mels)
        let audio = decoder.network.encoder(mel)
        let settings = WhisperDecoder.Options(
            languages: options.languages, familiar: options.familiar, prompt: decoder.tokens.promptTokens(options.prompt),
            timestamps: options.timestamps, foreign: options.foreign)

        let rows = try decode(audio, settings, with: decoder)
        return try zip(clips, rows).map { clip, row in
            let whole = [Part(samples: 0..<clip.count, row: row)]
            guard let main = row.language else { return whole }
            let runs = languageRuns(Array(clip), main: main, settings, decoder)
            guard runs.count > 1 else { return whole }

            func read(_ run: Range<Int>, in language: String) throws -> WhisperDecoder.Row {
                var single = options
                single.languages = [language]
                let start = clip.startIndex + run.lowerBound
                return try decodeWindows([clip[start..<(start + run.count)]], single)[0][0].row
            }
            var switched = false
            let parts = try runs.map { run in
                var row = try read(run.samples, in: main)
                if run.language != main {
                    // Close languages are easily confused: keep the one the model reads with more ease.
                    let other = try read(run.samples, in: run.language)
                    if other.averageLogProbability > row.averageLogProbability {
                        row = other
                        switched = true
                    }
                }
                return Part(samples: run.samples, row: row)
            }
            // With foreign names in the prompt a phrase can be read well in the wrong language, yet still
            // be missing from the whole: clearly more text in the parts gives that away.
            func letters(_ row: WhisperDecoder.Row) -> Int { decoder.tokens.decode(row.tokens).count(where: \.isLetter) }
            let found = parts.reduce(0) { $0 + letters($1.row) }
            return switched || Double(found) > 1.15 * Double(letters(row)) ? parts : whole
        }
    }

    /// How far ahead of the next language, in logits, one has to be to be taken at its word.
    private static let sureLead: Float = 6

    /// How much likelier another language must be before a phrase is taken out of the window's own, in logits.
    private static let switchLead: Float = 5

    /// The parts of a window that may each be in a language of their own.
    ///
    /// Whisper writes a window in a single language and silently leaves out what it hears in another.
    /// So the beginning of each phrase is encoded by itself and asked for its language. (The encoded
    /// window won't do: every part of it already sounds like the window's main language.)
    private func languageRuns(
        _ clip: [Float], main: String, _ options: WhisperDecoder.Options, _ decoder: WhisperDecoder
    ) -> [(samples: Range<Int>, language: String)] {
        guard options.languages.count != 1, let mainToken = decoder.tokens.token(forLanguage: main) else { return [] }
        let phrases = AudioChunker.phrases(clip, minSeconds: 3)
        guard phrases.count > 1 else { return [] }

        let beginnings = phrases.map { clip[$0].prefix(6 * 16_000) }
        let window = (beginnings.map(\.count).max()! + 16_000) / 320 * 320
        let alone = decoder.network.encoder(
            MelSpectrogram.compute(beginnings, samples: window, mels: decoder.network.dimensions.mels))
        var runs: [(samples: Range<Int>, language: String)] = []
        for (phrase, rival) in zip(phrases, decoder.rival(of: mainToken, in: alone, options: options)) {
            let language = rival.lead > Self.switchLead ? decoder.tokens.language(forToken: rival.language) ?? main : main
            if let last = runs.last, last.language == language {
                runs[runs.count - 1].samples = last.samples.lowerBound..<phrase.upperBound
            } else {
                runs.append((phrase, language))
            }
        }
        return runs
    }

    private func decode(
        _ audio: MLXArray, _ options: WhisperDecoder.Options, with decoder: WhisperDecoder
    ) throws -> [WhisperDecoder.Row] {
        var settings = options
        var rows = try decoder.decode(audio, options: settings)

        // Given the wrong language, Whisper doesn't stumble: it translates, or spells the words in the other
        // alphabet. So when two languages are close, read in both and keep the one that comes easier.
        let unsure = rows.indices.filter { rows[$0].runnerUp != nil && rows[$0].lead < Self.sureLead }
        if !unsure.isEmpty {
            settings.forced = unsure.map { rows[$0].runnerUp! }
            let others = try decoder.decode(audio.take(MLXArray(unsure.map(Int32.init)), axis: 0), options: settings)
            for (row, other) in zip(unsure, others) {
                let pair = [rows[row].language, other.language].compactMap(\.self)
                if !other.looped, rows[row].looped || other.averageLogProbability > rows[row].averageLogProbability {
                    rows[row] = other
                }
                rows[row].language = Self.language(of: decoder.tokens.decode(rows[row].tokens), among: pair) ?? rows[row].language
            }
        }

        // A window that went round in circles gets another go, without the prompt that may have caused it.
        for temperature: Float in [0.2, 0.6] {
            let bad = rows.indices.filter { rows[$0].looped || rows[$0].averageLogProbability < -1.2 }
            if bad.isEmpty { break }
            // The language is settled by now.
            settings.forced = bad.map { rows[$0].language.flatMap(decoder.tokens.token(forLanguage:)) ?? decoder.tokens.start + 1 }
            settings.prompt = []
            settings.temperature = temperature
            let again = try decoder.decode(audio.take(MLXArray(bad.map(Int32.init)), axis: 0), options: settings)
            for (row, new) in zip(bad, again)
            where !new.looped && new.averageLogProbability > rows[row].averageLogProbability || rows[row].looped {
                rows[row] = new
            }
        }
        return rows
    }

    /// Parakeet doesn't say which language it heard.
    private static func mainLanguage(of text: String, among codes: [String]) -> String? {
        let recognizer = NLLanguageRecognizer()
        recognizer.languageConstraints = codes.map(NLLanguage.init(rawValue:))
        recognizer.processString(text)
        return recognizer.dominantLanguage?.rawValue
    }

    /// Text with times: a new phrase after each sentence and each pause, and at a comma when it gets long.
    private func phrases(_ tokens: [Parakeet.Token], of model: Parakeet, offset: Double, splits: Bool) -> [Segment] {
        var result: [Segment] = []
        var text = ""
        var start = 0.0, end = 0.0
        func close() {
            let words = text.trimmingCharacters(in: .whitespaces)
            if !words.isEmpty { result.append(Segment(start: offset + start, end: offset + end, text: words)) }
            text = ""
        }
        for token in tokens {
            let piece = model.text(token)
            if splits, piece.hasPrefix(" "), let last = text.last {
                let isOver = ".?!…".contains(last) || token.start - end > 0.8 || end - start > 6 && ",;:".contains(last) || end - start > 12
                if isOver { close() }
            }
            if text.isEmpty { start = token.start }
            text += piece
            end = max(token.end, token.start)
        }
        close()
        return result
    }

    private static let recognisable: Set<String> = [
        "ar", "bg", "ca", "cs", "da", "de", "el", "en", "es", "fa", "fi", "fr", "he", "hi", "hr", "hu", "id", "it", "ja",
        "ko", "nl", "pl", "pt", "ro", "ru", "sk", "sv", "th", "tr", "uk", "vi",
    ]

    /// With an accent both readings may come out as the same words: then the words tell the language.
    private static func language(of text: String, among codes: [String]) -> String? {
        // Apple's recogniser doesn't know Azerbaijani, among others, and would call it Turkish.
        guard codes.allSatisfy(recognisable.contains) else { return nil }
        let recognizer = NLLanguageRecognizer()
        recognizer.languageConstraints = codes.map(NLLanguage.init(rawValue:))
        recognizer.processString(text)
        guard let (best, share) = recognizer.languageHypotheses(withMaximum: 1).first, share > 0.8 else { return nil }
        return codes.contains(best.rawValue) ? best.rawValue : nil
    }

    private func segments(_ row: WhisperDecoder.Row, offset: Double, length: Double) -> [Segment] {
        guard let tokens = decoder?.tokens else { return [] }
        // Sure there's no speech and unsure of the words: they're made up.
        if row.noSpeech > 0.6, row.averageLogProbability < -0.8 { return [] }

        var result: [Segment] = []
        var words: [Int] = []
        var start = 0.0
        func close(at end: Double) {
            let text = tokens.decode(words).trimmingCharacters(in: .whitespacesAndNewlines)
            if !text.isEmpty {
                result.append(
                    Segment(start: offset + min(start, length), end: offset + min(max(end, start), length), text: text))
            }
            words = []
        }
        for token in row.tokens {
            if token >= tokens.firstTimestamp {
                let time = Double(token - tokens.firstTimestamp) * 0.02
                close(at: time)
                start = time
            } else {
                words.append(token)
            }
        }
        close(at: length)
        return result
    }
}
