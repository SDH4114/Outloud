import Foundation
import MLX
import NatterCore

public struct DecodeOptions: Sendable {
    /// Languages to choose from, as ISO 639-1 codes. Empty means any.
    public var languages: [String]
    /// Names and terms likely to come up, or the text just before this audio.
    public var prompt: String
    /// Splits the text into phrases with times. Dictation doesn't need it and is quicker without.
    public var timestamps: Bool
    /// Encode only as much of the 30 s window as there is audio. Quicker, slightly less accurate.
    public var shortWindow: Bool
    /// Windows decoded side by side.
    public var batch: Int

    public init(
        languages: [String] = [], prompt: String = "", timestamps: Bool = false, shortWindow: Bool = false,
        batch: Int = 4
    ) {
        self.languages = languages
        self.prompt = prompt
        self.timestamps = timestamps
        self.shortWindow = shortWindow
        self.batch = batch
    }
}

/// Speech recognition: one Whisper model, one request at a time, all on the GPU.
public actor WhisperEngine {
    private static let thread = InferenceThread(name: "natter.inference")
    public nonisolated var unownedExecutor: UnownedSerialExecutor { Self.thread.asUnownedSerialExecutor() }

    private var decoder: WhisperDecoder?
    public private(set) var loadedModel: URL?

    public init() {}

    public var isLoaded: Bool { decoder != nil }

    /// Loads the model in `directory`, unless it is loaded already, and runs it once so that the
    /// first real request doesn't pay for compiling shaders.
    public func load(_ directory: URL) async throws {
        guard loadedModel != directory else { return }
        unload()
        Memory.cacheLimit = 512 << 20
        let network = try WhisperNetwork.load(from: directory)
        let tokens = try await WhisperTokens(directory: directory, vocabulary: network.dimensions.vocabulary)
        decoder = WhisperDecoder(network: network, tokens: tokens)
        loadedModel = directory
        _ = try decodeWindows([ArraySlice([Float](repeating: 0, count: 16_000))], DecodeOptions(shortWindow: true))
    }

    public func unload() {
        decoder = nil
        loadedModel = nil
        Memory.clearCache()
    }

    /// Transcribes 16 kHz mono audio of any length. `progress` gets the finished share and the text so far.
    public func transcribe(
        _ samples: [Float], options: DecodeOptions = DecodeOptions(),
        progress: (@Sendable (Double, Transcript) -> Void)? = nil
    ) async throws -> Transcript {
        guard decoder != nil else { throw EngineError.notLoaded }
        guard AudioChunker.hasSpeech(samples) else { return Transcript() }
        let chunks = AudioChunker().chunks(samples)
        var result = Transcript()
        var heard: [String: Int] = [:]
        for start in stride(from: 0, to: chunks.count, by: max(1, options.batch)) {
            let group = Array(chunks[start..<min(start + max(1, options.batch), chunks.count)])
            let rows = try decodeWindows(group.map { samples[$0] }, options)
            for (range, row) in zip(group, rows) {
                let offset = Double(range.lowerBound) / 16_000
                let length = Double(range.count) / 16_000
                result.segments += segments(row, offset: offset, length: length)
                if let language = row.language { heard[language, default: 0] += range.count }
            }
            result.language = heard.max { $0.value < $1.value }?.key
            progress?(Double(group.last!.upperBound) / Double(samples.count), result)
            // Let a waiting dictation in between batches of a long file.
            await Task.yield()
        }
        return result
    }

    private func decodeWindows(_ clips: [ArraySlice<Float>], _ options: DecodeOptions) throws -> [WhisperDecoder.Row] {
        guard let decoder else { throw EngineError.notLoaded }
        var window = MelSpectrogram.windowSamples
        if options.shortWindow {
            // Room after the last word, or the model runs on; whole encoder positions are 320 samples.
            let longest = clips.map(\.count).max() ?? 0
            window = min(window, (longest + 2 * 16_000 + 319) / 320 * 320)
        }
        let mel = MelSpectrogram.compute(clips, samples: window, mels: decoder.network.dimensions.mels)
        let audio = decoder.network.encoder(mel)
        var settings = WhisperDecoder.Options(
            languages: options.languages, prompt: decoder.tokens.promptTokens(options.prompt),
            timestamps: options.timestamps)
        var rows = try decoder.decode(audio, options: settings)

        // A window that went round in circles gets another go, without the prompt that may have caused it.
        for temperature: Float in [0.2, 0.6] {
            let bad = rows.indices.filter { rows[$0].looped || rows[$0].averageLogProbability < -1.2 }
            if bad.isEmpty { break }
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
