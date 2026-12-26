import Foundation
import MLX
import MLXNN
import SpeechCore

/// Decodes a batch of windows together, picking the likeliest token at each step.
struct WhisperDecoder {
    let network: WhisperNetwork
    let tokens: WhisperTokens

    struct Row {
        var tokens: [Int] = []
        var language: String?
        /// The next likeliest language's token, and how far behind it is, in logits.
        var runnerUp: Int?
        var lead: Float = .infinity
        /// How sure the model is that nobody speaks.
        var noSpeech: Float = 0
        var averageLogProbability: Float = 0
        /// The model got stuck repeating itself and was cut short.
        var looped = false
    }

    struct Options {
        var languages: [String] = []
        var familiar: [String] = []
        /// Language tokens to use, one for each window, instead of detecting.
        var forced: [Int]?
        var prompt: [Int] = []
        var timestamps = false
        var temperature: Float = 0
        /// How far words in Latin letters are favoured, in logits, where the language has an alphabet of its own.
        var foreign: Float = 0
    }

    /// `audio` is the encoder's output, `[batch, positions, state]`.
    /// How far familiar languages are favoured, as a difference of logits.
    private static let favour: Float = 3

    func decode(_ audio: MLXArray, options: Options) throws -> [Row] {
        let batch = audio.dim(0)
        let audioKV = network.decoder.audioKeyValues(audio)
        var rows = [Row](repeating: Row(), count: batch)
        var languageTokens = detectLanguage(audioKV, options, rows: &rows)
        if let forced = options.forced {
            languageTokens = forced
            for row in rows.indices {
                rows[row].language = tokens.language(forToken: forced[row])
                rows[row].runnerUp = nil
            }
        }

        // [previous text] start, language, task[, no timestamps]
        var prefix: [[Int]] = languageTokens.map { options.prompt + [tokens.start, $0, tokens.transcribe] }
        if !options.timestamps { prefix = prefix.map { $0 + [tokens.noTimestamps] } }
        let prefixCount = prefix[0].count
        let limit = min(network.dimensions.textContext - prefixCount, options.timestamps ? 224 : 440)

        var past = [KeyValues?](repeating: nil, count: network.dimensions.textLayers)
        let prompt = MLXArray(prefix.flatMap { $0 }.map(Int32.init), [batch, prefixCount])
        let hidden = network.decoder(prompt, offset: 0, past: &past, audio: audioKV)

        let own = languageTokens.map { tokens.hasOwnAlphabet($0) }
        let rules = SamplingRules(tokens: tokens, vocabulary: network.dimensions.vocabulary, options: options, ownAlphabet: own)
        var state = rules.start(batch: batch)
        var next = rules.pick(network.decoder.logits(hidden[0..., -1]), &state, first: true)
        asyncEval([next.token, next.logProbability])

        var sums = [Float](repeating: 0, count: batch)
        var finished = [Bool](repeating: false, count: batch)
        for step in 0..<limit {
            try Task.checkCancellation()
            // Queue the following step before reading this one, so the GPU never waits for us.
            let current = next
            if step + 1 < limit {
                let h = network.decoder(
                    current.token.expandedDimensions(axis: 1), offset: prefixCount + step, past: &past, audio: audioKV)
                next = rules.pick(network.decoder.logits(h[0..., -1]), &state, first: false)
                asyncEval([next.token, next.logProbability])
            }
            let picked = current.token.asArray(Int32.self)
            let logs = current.logProbability.asArray(Float.self)
            for row in 0..<batch where !finished[row] {
                let token = Int(picked[row])
                sums[row] += logs[row]
                if token == tokens.endOfText {
                    finished[row] = true
                    continue
                }
                rows[row].tokens.append(token)
                if let keep = RepetitionGuard.loopCut(in: rows[row].tokens) {
                    rows[row].tokens.removeLast(rows[row].tokens.count - keep)
                    rows[row].looped = true
                    finished[row] = true
                }
            }
            if finished.allSatisfy({ $0 }) { break }
        }
        for row in 0..<batch {
            rows[row].averageLogProbability = sums[row] / Float(rows[row].tokens.count + 1)
        }
        return rows
    }

    /// How strongly each clip of `audio` sounds like the language in `main` rather than its likeliest
    /// one, as a difference of logits; zero when they are the same.
    func rival(of main: Int, in audio: MLXArray, options: Options) -> [(language: Int, lead: Float)] {
        let ids = candidates(options)
        let logits = languageLogits(network.decoder.audioKeyValues(audio), count: audio.dim(0))
            .take(MLXArray(ids.map(Int32.init)), axis: 1).asType(.float32)
        let own = ids.firstIndex(of: main) ?? 0
        let best = argMax(logits, axis: -1)
        let lead = logits.max(axis: -1) - logits[0..., own]
        eval(best, lead)
        return zip(best.asArray(Int32.self), lead.asArray(Float.self)).map { (ids[Int($0)], $1) }
    }

    private func candidates(_ options: Options) -> [Int] {
        let allowed = options.languages.compactMap(tokens.token(forLanguage:))
        return allowed.isEmpty ? Array((tokens.start + 1)...(tokens.start + tokens.languageCount)) : allowed
    }

    private func favours(_ candidates: [Int], _ options: Options) -> [Float] {
        let familiar = Set(options.familiar.compactMap(tokens.token(forLanguage:)))
        return candidates.map { familiar.contains($0) ? Self.favour : 0 }
    }

    /// What the model would open the transcript with.
    private func languageLogits(_ audio: [KeyValues], count: Int) -> MLXArray {
        var past = [KeyValues?](repeating: nil, count: network.dimensions.textLayers)
        let start = MLXArray([Int32](repeating: Int32(tokens.start), count: count), [count, 1])
        return network.decoder.logits(network.decoder(start, offset: 0, past: &past, audio: audio)[0..., 0])
    }

    /// Picks each window's language among the allowed ones (all of them when empty) from how the model
    /// would open the transcript, and notes how likely the window is to have no speech.
    private func detectLanguage(_ audio: [KeyValues], _ options: Options, rows: inout [Row]) -> [Int] {
        let logits = languageLogits(audio, count: rows.count)
        let noSpeech = softmax(logits, axis: -1)[0..., tokens.noSpeech]
        let candidates = candidates(options)
        let ids = MLXArray(candidates.map(Int32.init))
        let scores = (logits.take(ids, axis: 1) + MLXArray(favours(candidates, options))).asType(.float32)
        eval(scores, noSpeech)
        let all = scores.asArray(Float.self)
        let silence = noSpeech.asArray(Float.self)
        return rows.indices.map { row in
            let own = all[(row * candidates.count)..<((row + 1) * candidates.count)]
            let ranked = zip(candidates, own).sorted { $0.1 > $1.1 }
            rows[row].language = tokens.language(forToken: ranked[0].0)
            rows[row].noSpeech = silence[row]
            if ranked.count > 1 {
                rows[row].runnerUp = ranked[1].0
                rows[row].lead = ranked[0].1 - ranked[1].1
            }
            return ranked[0].0
        }
    }
}

/// What may follow what: no stray symbols, and timestamps in pairs that never go back.
/// Everything stays on the GPU, so choosing a token doesn't stall the next step.
private struct SamplingRules {
    struct State {
        var last: MLXArray
        var beforeLast: MLXArray
        var latestTimestamp: MLXArray
        var done: MLXArray
    }

    let timestamps: Bool
    let temperature: Float
    let end: MLXArray
    let firstTimestamp: MLXArray
    let ids: MLXArray
    let always: MLXArray
    let atStart: MLXArray
    let isTimestamp: MLXArray
    let blocked = MLXArray(-Float.infinity)
    /// What each token gains in each window, `[batch, vocabulary]`.
    let gain: MLXArray?

    init(tokens: WhisperTokens, vocabulary: Int, options: WhisperDecoder.Options, ownAlphabet: [Bool]) {
        if options.foreign > 0, ownAlphabet.contains(true) {
            var words = [Float](repeating: 0, count: vocabulary)
            for id in tokens.latinWordStarts { words[id] = options.foreign }
            gain = MLXArray(ownAlphabet.map { $0 ? Float(1) : 0 }, [ownAlphabet.count, 1]) * MLXArray(words)
        } else {
            gain = nil
        }
        timestamps = options.timestamps
        temperature = options.temperature
        end = MLXArray(Int32(tokens.endOfText))
        firstTimestamp = MLXArray(Int32(tokens.firstTimestamp))
        ids = MLXArray((0..<vocabulary).map(Int32.init))
        isTimestamp = ids .>= firstTimestamp

        var mask = [Float](repeating: 0, count: vocabulary)
        for id in tokens.suppressed { mask[id] = -.infinity }
        for id in tokens.start...tokens.noTimestamps { mask[id] = -.infinity }
        if !timestamps { for id in tokens.firstTimestamp..<vocabulary { mask[id] = -.infinity } }
        always = MLXArray(mask)

        // Not a lone space, and not an empty transcript.
        mask[220] = -.infinity
        mask[tokens.endOfText] = -.infinity
        if timestamps {
            // Open with a time in the first second.
            for id in 0..<vocabulary where !(tokens.firstTimestamp...(tokens.firstTimestamp + 50)).contains(id) {
                mask[id] = -.infinity
            }
        }
        atStart = MLXArray(mask)
    }

    func start(batch: Int) -> State {
        let zeros = MLXArray.zeros([batch], type: Int32.self)
        return State(
            last: zeros, beforeLast: zeros, latestTimestamp: zeros, done: MLXArray.zeros([batch], type: Bool.self))
    }

    func pick(_ raw: MLXArray, _ state: inout State, first: Bool) -> (token: MLXArray, logProbability: MLXArray) {
        var logits = raw + (first ? atStart : always)
        if timestamps, !first {
            let afterTimestamp = state.last .>= firstTimestamp
            let paired = afterTimestamp .&& ((state.beforeLast .>= firstTimestamp) .|| (state.beforeLast .== 0))
            let mustPair = afterTimestamp .&& .!paired
            // A closing time may be repeated to open the next phrase; otherwise time moves on.
            let floor = which(mustPair, state.latestTimestamp, state.latestTimestamp + 1).expandedDimensions(axis: 1)
            let stamp = isTimestamp .&& (paired.expandedDimensions(axis: 1) .|| (ids .< floor))
            let words = (ids .< end) .&& mustPair.expandedDimensions(axis: 1)
            logits = which(stamp .|| words, blocked, logits)

            // When a time is likelier than any one word, it is time for a time.
            let logs = logSoftmax(logits, axis: -1)
            let time = logSumExp(which(isTimestamp, logs, blocked), axis: -1)
            let word = which(isTimestamp, blocked, logs).max(axis: -1)
            logits = which((time .> word).expandedDimensions(axis: 1) .&& .!isTimestamp, blocked, logits)
        }
        // The likelihood stays the model's own.
        let logs = logSoftmax(logits, axis: -1)
        if let gain { logits = logits + gain }
        var token = (temperature > 0 ? categorical(logits / temperature) : argMax(logits, axis: -1)).asType(.int32)
        token = which(state.done, end, token)
        let probability = which(
            state.done, MLXArray(Float(0)), takeAlong(logs, token.expandedDimensions(axis: 1), axis: 1).squeezed(axis: 1))

        state.beforeLast = state.last
        state.last = token
        state.latestTimestamp = which(token .>= firstTimestamp, token, maximum(state.latestTimestamp, firstTimestamp - 1))
        state.done = state.done .|| (token .== end)
        return (token, probability)
    }
}
