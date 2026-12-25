import Foundation
import MLX
import MLXNN

/// Sizes of a Whisper checkpoint, read from either OpenAI/MLX or Hugging Face `config.json`.
struct WhisperDimensions: Decodable {
    struct Quantization: Decodable {
        let groupSize: Int
        let bits: Int
        enum CodingKeys: String, CodingKey { case groupSize = "group_size", bits }
    }

    let mels, audioContext, audioState, audioHeads, audioLayers: Int
    let vocabulary, textContext, textState, textHeads, textLayers: Int
    let quantization: Quantization?

    private struct Key: CodingKey {
        let stringValue: String
        var intValue: Int? { nil }
        init(stringValue: String) { self.stringValue = stringValue }
        init?(intValue: Int) { nil }
    }

    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: Key.self)
        func int(_ openAI: String, _ huggingFace: String) throws -> Int {
            if let value = try c.decodeIfPresent(Int.self, forKey: Key(stringValue: openAI)) { return value }
            return try c.decode(Int.self, forKey: Key(stringValue: huggingFace))
        }
        mels = try int("n_mels", "num_mel_bins")
        audioContext = try int("n_audio_ctx", "max_source_positions")
        audioState = try int("n_audio_state", "d_model")
        audioHeads = try int("n_audio_head", "encoder_attention_heads")
        audioLayers = try int("n_audio_layer", "encoder_layers")
        vocabulary = try int("n_vocab", "vocab_size")
        textContext = try int("n_text_ctx", "max_target_positions")
        textState = try int("n_text_state", "d_model")
        textHeads = try int("n_text_head", "decoder_attention_heads")
        textLayers = try int("n_text_layer", "decoder_layers")
        quantization = try c.decodeIfPresent(Quantization.self, forKey: Key(stringValue: "quantization"))
    }
}

typealias KeyValues = (keys: MLXArray, values: MLXArray)

final class Attention: Module {
    let heads: Int
    @ModuleInfo var query: Linear
    @ModuleInfo var key: Linear
    @ModuleInfo var value: Linear
    @ModuleInfo var out: Linear

    init(state: Int, heads: Int) {
        self.heads = heads
        _query.wrappedValue = Linear(state, state)
        _key.wrappedValue = Linear(state, state, bias: false)
        _value.wrappedValue = Linear(state, state)
        _out.wrappedValue = Linear(state, state)
    }

    private func split(_ x: MLXArray) -> MLXArray {
        x.reshaped([x.dim(0), x.dim(1), heads, -1]).transposed(0, 2, 1, 3)
    }

    func keyValues(_ x: MLXArray) -> KeyValues { (split(key(x)), split(value(x))) }

    func attend(_ x: MLXArray, to kv: KeyValues, mask: MLXArray? = nil) -> MLXArray {
        let q = split(query(x))
        let mixed = MLXFast.scaledDotProductAttention(
            queries: q, keys: kv.keys, values: kv.values, scale: pow(Float(q.dim(-1)), -0.5), mask: mask)
        return out(mixed.transposed(0, 2, 1, 3).reshaped([x.dim(0), x.dim(1), -1]))
    }
}

final class Block: Module {
    @ModuleInfo var attn: Attention
    @ModuleInfo(key: "attn_ln") var attentionNorm: LayerNorm
    @ModuleInfo(key: "cross_attn") var crossAttention: Attention?
    @ModuleInfo(key: "cross_attn_ln") var crossNorm: LayerNorm?
    @ModuleInfo var mlp1: Linear
    @ModuleInfo var mlp2: Linear
    @ModuleInfo(key: "mlp_ln") var mlpNorm: LayerNorm

    init(state: Int, heads: Int, cross: Bool) {
        _attn.wrappedValue = Attention(state: state, heads: heads)
        _attentionNorm.wrappedValue = LayerNorm(dimensions: state)
        _crossAttention.wrappedValue = cross ? Attention(state: state, heads: heads) : nil
        _crossNorm.wrappedValue = cross ? LayerNorm(dimensions: state) : nil
        _mlp1.wrappedValue = Linear(state, state * 4)
        _mlp2.wrappedValue = Linear(state * 4, state)
        _mlpNorm.wrappedValue = LayerNorm(dimensions: state)
    }

    func encode(_ x: MLXArray) -> MLXArray {
        let normed = attentionNorm(x)
        let h = x + attn.attend(normed, to: attn.keyValues(normed))
        return h + mlp2(gelu(mlp1(mlpNorm(h))))
    }

    func decode(_ x: MLXArray, past: inout KeyValues?, audio: KeyValues, mask: MLXArray?) -> MLXArray {
        let normed = attentionNorm(x)
        var kv = attn.keyValues(normed)
        if let past {
            kv = (concatenated([past.keys, kv.keys], axis: 2), concatenated([past.values, kv.values], axis: 2))
        }
        past = kv
        var h = x + attn.attend(normed, to: kv, mask: mask)
        if let crossAttention, let crossNorm {
            h = h + crossAttention.attend(crossNorm(h), to: audio)
        }
        return h + mlp2(gelu(mlp1(mlpNorm(h))))
    }
}

final class AudioEncoder: Module {
    @ModuleInfo var conv1: Conv1d
    @ModuleInfo var conv2: Conv1d
    @ParameterInfo(key: "positional_embedding") var positions: MLXArray
    @ModuleInfo var blocks: [Block]
    @ModuleInfo(key: "ln_post") var norm: LayerNorm

    init(_ d: WhisperDimensions) {
        let n = d.audioState
        _conv1.wrappedValue = Conv1d(inputChannels: d.mels, outputChannels: n, kernelSize: 3, padding: 1)
        _conv2.wrappedValue = Conv1d(inputChannels: n, outputChannels: n, kernelSize: 3, stride: 2, padding: 1)
        _positions.wrappedValue = MLXArray.zeros([d.audioContext, n])
        _blocks.wrappedValue = (0..<d.audioLayers).map { _ in Block(state: n, heads: d.audioHeads, cross: false) }
        _norm.wrappedValue = LayerNorm(dimensions: n)
    }

    /// `mel` is `[batch, frames, mels]`. Fewer than 3000 frames encode a shorter window.
    func callAsFunction(_ mel: MLXArray) -> MLXArray {
        var h = gelu(conv2(gelu(conv1(mel.asType(conv1.weight.dtype)))))
        h = h + positions[0..<h.dim(1)].asType(h.dtype)
        for block in blocks { h = block.encode(h) }
        return norm(h)
    }

    static func sinusoids(length: Int, channels: Int) -> MLXArray {
        let half = channels / 2
        let scale = log(10_000.0) / Double(half - 1)
        var table = [Float](repeating: 0, count: length * channels)
        for t in 0..<length {
            for i in 0..<half {
                let angle = Double(t) * exp(-scale * Double(i))
                table[t * channels + i] = Float(sin(angle))
                table[t * channels + half + i] = Float(cos(angle))
            }
        }
        return MLXArray(table, [length, channels])
    }
}

final class TextDecoder: Module {
    @ModuleInfo(key: "token_embedding") var embedding: Embedding
    @ParameterInfo(key: "positional_embedding") var positions: MLXArray
    @ModuleInfo var blocks: [Block]
    @ModuleInfo(key: "ln") var norm: LayerNorm

    init(_ d: WhisperDimensions) {
        let n = d.textState
        _embedding.wrappedValue = Embedding(embeddingCount: d.vocabulary, dimensions: n)
        _positions.wrappedValue = MLXArray.zeros([d.textContext, n])
        _blocks.wrappedValue = (0..<d.textLayers).map { _ in Block(state: n, heads: d.textHeads, cross: true) }
        _norm.wrappedValue = LayerNorm(dimensions: n)
    }

    /// Keys and values of the encoded audio, computed once per window.
    func audioKeyValues(_ audio: MLXArray) -> [KeyValues] {
        blocks.map { $0.crossAttention!.keyValues(audio) }
    }

    /// Hidden states for `tokens` (`[batch, count]`), which follow the `offset` tokens in `past`.
    func callAsFunction(_ tokens: MLXArray, offset: Int, past: inout [KeyValues?], audio: [KeyValues]) -> MLXArray {
        let count = tokens.dim(1)
        var h = embedding(tokens)
        h = h + positions[offset..<(offset + count)].asType(h.dtype)
        var mask: MLXArray?
        if count > 1 {
            precondition(offset == 0, "only the prompt is decoded in one go")
            mask = triu(MLXArray.full([count, count], values: MLXArray(-Float.infinity)), k: 1).asType(h.dtype)
        }
        for (i, block) in blocks.enumerated() {
            h = block.decode(h, past: &past[i], audio: audio[i], mask: mask)
        }
        return norm(h)
    }

    func logits(_ hidden: MLXArray) -> MLXArray { embedding.asLinear(hidden).asType(.float32) }
}

final class WhisperNetwork: Module {
    let dimensions: WhisperDimensions
    @ModuleInfo var encoder: AudioEncoder
    @ModuleInfo var decoder: TextDecoder

    init(_ d: WhisperDimensions) {
        dimensions = d
        _encoder.wrappedValue = AudioEncoder(d)
        _decoder.wrappedValue = TextDecoder(d)
    }

    static func load(from directory: URL) throws -> WhisperNetwork {
        let config = try Data(contentsOf: directory.appending(path: "config.json"))
        let d = try JSONDecoder().decode(WhisperDimensions.self, from: config)
        let network = WhisperNetwork(d)

        var weights: [String: MLXArray] = [:]
        let files = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
        for file in files where file.pathExtension == "safetensors" {
            for (name, array) in try loadArrays(url: file) {
                if let (name, array) = canonical(name, array) { weights[name] = array }
            }
        }
        guard !weights.isEmpty else { throw EngineError.modelIncomplete(directory.lastPathComponent) }
        let positions = "encoder.positional_embedding"
        if weights[positions] == nil {
            weights[positions] = AudioEncoder.sinusoids(length: d.audioContext, channels: d.audioState)
        }
        if let q = d.quantization {
            quantize(model: network, groupSize: q.groupSize, bits: q.bits) { path, _ in
                weights["\(path).scales"] != nil
            }
        }
        // Half precision throughout: full-precision checkpoints gain nothing from the rest.
        for (name, array) in weights where array.dtype == .float32 { weights[name] = array.asType(.float16) }
        try network.update(parameters: ModuleParameters.unflattened(weights), verify: .all)
        eval(network.parameters())
        return network
    }

    /// The OpenAI name for a weight, whichever layout the checkpoint uses. `nil` for weights we don't need.
    static func canonical(_ name: String, _ array: MLXArray) -> (String, MLXArray)? {
        if name == "alignment_heads" || name.hasSuffix("proj_out.weight") { return nil }
        guard name.contains(".layers.") || name.contains("embed_") || name.contains(".layer_norm.")
            || name.hasPrefix("model.")
        else { return (name, array) }

        var n = name.hasPrefix("model.") ? String(name.dropFirst(6)) : name
        // Order matters: the encoder-attention and layer-norm names contain the shorter ones.
        for (from, to) in [
            (".layers.", ".blocks."),
            ("self_attn_layer_norm", "attn_ln"), ("encoder_attn_layer_norm", "cross_attn_ln"),
            ("final_layer_norm", "mlp_ln"), ("encoder_attn", "cross_attn"), ("self_attn", "attn"),
            ("q_proj", "query"), ("k_proj", "key"), ("v_proj", "value"), ("out_proj", "out"),
            (".fc1.", ".mlp1."), (".fc2.", ".mlp2."),
            ("encoder.layer_norm", "encoder.ln_post"), ("decoder.layer_norm", "decoder.ln"),
            ("embed_positions.weight", "positional_embedding"), ("embed_tokens", "token_embedding"),
        ] { n = n.replacingOccurrences(of: from, with: to) }
        // PyTorch keeps convolution weights as [out, in, width].
        let isConvolution = n.hasPrefix("encoder.conv") && n.hasSuffix("weight")
        return (n, isConvolution ? array.transposed(0, 2, 1) : array)
    }
}
