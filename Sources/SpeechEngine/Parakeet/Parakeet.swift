import Foundation
import MLX
import MLXNN

/// What `config.json` of a converted NeMo model says about it.
struct ParakeetConfig: Decodable {
    struct Defaults: Decodable { let tdt_durations: [Int]? }
    struct Preprocessor: Decodable { let features: Int; let n_fft: Int }
    struct Encoder: Decodable {
        let n_layers, d_model, n_heads, subsampling_factor, conv_kernel_size: Int
        let xscaling, causal_downsampling: Bool?
        let subsampling, self_attention_model, conv_norm_type: String
    }
    struct Joint: Decodable { let vocabulary: [String] }
    struct Prediction: Decodable {
        struct Network: Decodable { let pred_rnn_layers: Int }
        let prednet: Network
    }

    let model_defaults: Defaults
    let preprocessor: Preprocessor
    let encoder: Encoder
    let joint: Joint
    let decoder: Prediction
    let quantization: WhisperDimensions.Quantization?

    var durations: [Int] { model_defaults.tdt_durations ?? [] }

    /// The family has other members: streaming ones, and ones that don't say how long a token lasts.
    var isSupported: Bool {
        !durations.isEmpty && !joint.vocabulary.isEmpty && encoder.subsampling == "dw_striding" && encoder.causal_downsampling != true
            && encoder.self_attention_model == "rel_pos" && encoder.conv_norm_type == "batch_norm"
    }

    static func read(_ data: Data) -> ParakeetConfig? {
        (try? JSONDecoder().decode(ParakeetConfig.self, from: data)).flatMap { $0.isSupported ? $0 : nil }
    }
}

/// NVIDIA's Parakeet TDT: a Conformer encoder, and a small network that writes tokens while moving along the audio.
/// It jumps ahead by as long as each token lasts, so it never runs on after the speech or repeats itself.
final class Parakeet {
    struct Token {
        let id: Int
        /// Seconds from the beginning.
        let start, end: Double
    }

    private let config: ParakeetConfig
    private let weights: [String: MLXArray]
    private let filters: MLXArray
    private let window: MLXArray
    private let secondsPerStep: Double

    static func load(from directory: URL) throws -> Parakeet {
        let name = directory.lastPathComponent
        guard let config = ParakeetConfig.read(try Data(contentsOf: directory.appending(path: "config.json"))) else {
            throw EngineError.unsupportedModel(name)
        }
        var weights: [String: MLXArray] = [:]
        for file in try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        where file.pathExtension == "safetensors" {
            for (key, array) in try loadArrays(url: file) where !key.hasPrefix("ctc_decoder") {
                weights[key] = array.dtype == .float32 ? array.asType(.bfloat16) : array
            }
        }
        guard weights["joint.joint_net.2.weight"] != nil, weights["encoder.layers.\(config.encoder.n_layers - 1).norm_out.weight"] != nil else {
            throw EngineError.modelIncomplete(name)
        }
        eval(Array(weights.values))
        return Parakeet(config, weights)
    }

    private init(_ config: ParakeetConfig, _ weights: [String: MLXArray]) {
        self.config = config
        self.weights = weights
        let fft = config.preprocessor.n_fft
        filters = MLXArray(MelSpectrogram.filterTable(config.preprocessor.features, fft: fft), [fft / 2 + 1, config.preprocessor.features])
        // 25 ms, in the middle of the transform.
        let length = 400, margin = (fft - length) / 2
        window = MLXArray((0..<fft).map { i in
            let i = i - margin
            return (0..<length).contains(i) ? 0.5 - 0.5 * cos(2 * Float.pi * Float(i) / Float(length - 1)) : 0
        })
        secondsPerStep = 0.01 * Double(config.encoder.subsampling_factor)
    }

    // MARK: - Layers

    private func weight(_ name: String) -> MLXArray { weights[name]! }

    private func linear(_ name: String, _ x: MLXArray) -> MLXArray {
        let product: MLXArray
        if let scales = weights[name + ".scales"], let q = config.quantization {
            product = quantizedMM(
                x, weight(name + ".weight"), scales: scales, biases: weight(name + ".biases"), transpose: true, groupSize: q.groupSize, bits: q.bits)
        } else {
            product = matmul(x, weight(name + ".weight").T)
        }
        return weights[name + ".bias"].map { product + $0 } ?? product
    }

    private func norm(_ name: String, _ x: MLXArray) -> MLXArray {
        MLXFast.layerNorm(x, weight: weight(name + ".weight"), bias: weight(name + ".bias"), eps: 1e-5)
    }

    private func convolve(_ name: String, _ x: MLXArray, padding: Int = 0, groups: Int = 1) -> MLXArray {
        let result = conv1d(x, weight(name + ".weight"), padding: padding, groups: groups)
        return weights[name + ".bias"].map { result + $0 } ?? result
    }

    // MARK: - Hearing

    /// Log-mel features, each band evened out over the clip: `[1, frames, bands]`.
    private func features(_ samples: [Float]) -> MLXArray {
        let fft = config.preprocessor.n_fft, hop = MelSpectrogram.hop
        var signal = [Float](repeating: 0, count: samples.count + fft)
        // Lifts the high sounds, as in training.
        for i in samples.indices { signal[fft / 2 + i] = samples[i] - (i > 0 ? 0.97 * samples[i - 1] : 0) }
        let frames = samples.count / hop + 1
        let windows = asStrided(MLXArray(signal), [frames, fft], strides: [hop, 1])
        let power = abs(MLXFFT.rfft(windows * window, axis: -1)).square()
        let mel = log(matmul(power, filters) + Float(0x1p-24))
        let mean = mel.mean(axis: 0, keepDims: true)
        let deviation = sqrt((mel - mean).square().sum(axis: 0, keepDims: true) / Float(max(1, frames - 1)))
        return ((mel - mean) / (deviation + 1e-5)).expandedDimensions(axis: 0).asType(.bfloat16)
    }

    /// Eight frames become one.
    private func subsample(_ mel: MLXArray) -> MLXArray {
        func conv(_ i: Int, _ x: MLXArray, stride: Int, padding: Int, groups: Int) -> MLXArray {
            conv2d(x, weight("encoder.pre_encode.conv.\(i).weight"), stride: .init(stride), padding: .init(padding), groups: groups)
                + weight("encoder.pre_encode.conv.\(i).bias")
        }
        var h = relu(conv(0, mel.expandedDimensions(axis: 3), stride: 2, padding: 1, groups: 1))
        for i in stride(from: 2, to: 3 * config.encoder.subsampling_factor.trailingZeroBitCount - 1, by: 3) {
            h = conv(i, h, stride: 2, padding: 1, groups: h.dim(3))
            h = relu(conv(i + 1, h, stride: 1, padding: 0, groups: 1))
        }
        // [1, time, band, channel] to [1, time, channel · band]
        return linear("encoder.pre_encode.out", h.transposed(0, 1, 3, 2).reshaped([1, h.dim(1), -1]))
    }

    /// Sines for every distance between two moments, from the farthest ahead to the farthest behind.
    private func positions(_ count: Int) -> MLXArray {
        let size = config.encoder.d_model
        let distances = MLXArray((0..<(2 * count - 1)).map { Float(count - 1 - $0) }, [2 * count - 1, 1])
        let rates = MLXArray((0..<(size / 2)).map { exp(-log(Float(10_000)) * Float(2 * $0) / Float(size)) })
        let angles = distances * rates
        return stacked([sin(angles), cos(angles)], axis: -1).reshaped([1, 2 * count - 1, size]).asType(.bfloat16)
    }

    private func attend(_ name: String, _ x: MLXArray, _ positions: MLXArray) -> MLXArray {
        let count = x.dim(1), heads = config.encoder.n_heads, size = config.encoder.d_model / heads
        func split(_ x: MLXArray) -> MLXArray { x.reshaped([1, -1, heads, size]) }
        let q = split(linear(name + ".linear_q", x))
        let k = split(linear(name + ".linear_k", x)).transposed(0, 2, 1, 3)
        let v = split(linear(name + ".linear_v", x)).transposed(0, 2, 1, 3)
        let p = split(linear(name + ".linear_pos", positions)).transposed(0, 2, 3, 1)
        let scale = pow(Float(size), -0.5)

        // Scores by distance, shifted so that each row lines up with the moments attended to.
        var byDistance = matmul((q + weight(name + ".pos_bias_v")).transposed(0, 2, 1, 3), p)
        byDistance = padded(byDistance, widths: [0, 0, 0, .init((1, 0))]).reshaped([1, heads, 2 * count, count])
        byDistance = byDistance[0..., 0..., 1..., 0...].reshaped([1, heads, count, 2 * count - 1])[.ellipsis, 0..<count] * scale

        let mixed = MLXFast.scaledDotProductAttention(
            queries: (q + weight(name + ".pos_bias_u")).transposed(0, 2, 1, 3), keys: k, values: v, scale: scale, mask: byDistance)
        return linear(name + ".linear_out", mixed.transposed(0, 2, 1, 3).reshaped([1, count, -1]))
    }

    private func convolution(_ name: String, _ x: MLXArray) -> MLXArray {
        var h = glu(convolve(name + ".pointwise_conv1", x), axis: 2)
        h = convolve(name + ".depthwise_conv", h, padding: (config.encoder.conv_kernel_size - 1) / 2, groups: h.dim(2))
        let norm = name + ".batch_norm"
        h = (h - weight(norm + ".running_mean")) * rsqrt(weight(norm + ".running_var") + 1e-5) * weight(norm + ".weight") + weight(norm + ".bias")
        return convolve(name + ".pointwise_conv2", silu(h))
    }

    private func encode(_ mel: MLXArray) -> MLXArray {
        var x = subsample(mel)
        if config.encoder.xscaling == true { x = x * sqrt(Float(config.encoder.d_model)) }
        let positions = positions(x.dim(1))
        for i in 0..<config.encoder.n_layers {
            let layer = "encoder.layers.\(i)"
            func feedForward(_ n: Int) -> MLXArray {
                let h = silu(linear("\(layer).feed_forward\(n).linear1", norm("\(layer).norm_feed_forward\(n)", x)))
                return 0.5 * linear("\(layer).feed_forward\(n).linear2", h)
            }
            x = x + feedForward(1)
            x = x + attend(layer + ".self_attn", norm(layer + ".norm_self_att", x), positions)
            x = x + convolution(layer + ".conv", norm(layer + ".norm_conv", x))
            x = x + feedForward(2)
            x = norm(layer + ".norm_out", x)
        }
        return x
    }

    // MARK: - Writing

    private typealias Memory = [(hidden: MLXArray, cell: MLXArray)]

    /// Takes in the last token, `nil` at the beginning.
    private func remember(_ token: Int?, _ memory: Memory) -> (MLXArray, Memory) {
        let embedding = "decoder.prediction.embed"
        let size = memory[0].hidden.dim(1)
        var x = MLXArray.zeros([1, size], dtype: .bfloat16)
        if let token {
            x = weight(embedding + ".weight")[token..<(token + 1)]
            if let scales = weights[embedding + ".scales"], let q = config.quantization {
                x = dequantized(
                    x, scales: scales[token..<(token + 1)], biases: weight(embedding + ".biases")[token..<(token + 1)],
                    groupSize: q.groupSize, bits: q.bits)
            }
        }
        var next: Memory = []
        for (i, last) in memory.enumerated() {
            let name = "decoder.prediction.dec_rnn.lstm.\(i)"
            let gates = matmul(x, weight(name + ".Wx").T) + matmul(last.hidden, weight(name + ".Wh").T) + weight(name + ".bias")
            let parts = split(gates, parts: 4, axis: -1)
            let cell = sigmoid(parts[1]) * last.cell + sigmoid(parts[0]) * tanh(parts[2])
            x = sigmoid(parts[3]) * tanh(cell)
            next.append((x, cell))
        }
        return (x, next)
    }

    /// `samples` are 16 kHz, at most half a minute or so.
    func transcribe(_ samples: [Float]) throws -> [Token] {
        // Shorter than a frame of the encoder there's nothing to hear.
        guard samples.count > 1_600 else { return [] }
        let heard = linear("joint.enc", encode(features(samples)))[0]
        eval(heard)

        let blank = config.joint.vocabulary.count
        let size = weight("decoder.prediction.dec_rnn.lstm.0.Wh").dim(1)
        let zeros = MLXArray.zeros([1, size], dtype: .bfloat16)
        var (output, memory) = remember(nil, Memory(repeating: (zeros, zeros), count: config.decoder.prednet.pred_rnn_layers))
        var written = linear("joint.pred", output)
        var tokens: [Token] = []
        var step = 0, stuck = 0
        while step < heard.dim(0) {
            if step % 32 == 0 { try Task.checkCancellation() }
            let scores = linear("joint.joint_net.2", relu(heard[step..<(step + 1)] + written))[0]
            let best = stacked([argMax(scores[0...blank]), argMax(scores[(blank + 1)...])]).asArray(Int32.self)
            let token = Int(best[0])
            var ahead = config.durations[Int(best[1])]
            if token == blank {
                ahead = max(1, ahead)
            } else {
                tokens.append(Token(id: token, start: Double(step) * secondsPerStep, end: Double(step + ahead) * secondsPerStep))
                (output, memory) = remember(token, memory)
                written = linear("joint.pred", output)
            }
            // Several tokens may share a moment, but not without end.
            stuck = ahead == 0 ? stuck + 1 : 0
            if stuck == 10 { (ahead, stuck) = (1, 0) }
            step += ahead
        }
        return tokens
    }

    /// What a token adds to the text, with the space before it.
    func text(_ token: Token) -> String {
        let piece = config.joint.vocabulary[token.id]
        return piece.hasPrefix("<") && piece.hasSuffix(">") ? "" : piece.replacing("▁", with: " ")
    }
}
