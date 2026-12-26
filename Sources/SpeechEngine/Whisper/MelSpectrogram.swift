import Foundation
import MLX

/// The log-mel picture of the sound that Whisper reads.
enum MelSpectrogram {
    static let sampleRate = 16_000
    static let hop = 160
    static let fft = 400
    static let windowSamples = 30 * sampleRate

    /// `[clips, frames, mels]`: every clip padded with silence to `samples`.
    static func compute(_ clips: [ArraySlice<Float>], samples: Int, mels: Int) -> MLXArray {
        let pad = fft / 2
        let length = samples + 2 * pad
        var padded = [Float](repeating: 0, count: length * clips.count)
        for (row, clip) in clips.enumerated() {
            let base = row * length
            let count = min(clip.count, samples)
            padded.withUnsafeMutableBufferPointer { out in
                clip.withUnsafeBufferPointer { source in
                    for i in 0..<count { out[base + pad + i] = source[i] }
                }
            }
            // Mirror the edges, as the model's training features did.
            for i in 1...pad {
                padded[base + pad - i] = padded[base + pad + i]
                padded[base + pad + samples - 1 + i] = padded[base + pad + samples - 1 - i]
            }
        }
        let frames = samples / hop
        let signal = MLXArray(padded, [clips.count, length])
        let windows = asStrided(signal, [clips.count, frames, fft], strides: [length, hop, 1])
        let spectrum = MLXFFT.rfft(windows * hann, axis: -1)
        let power = abs(spectrum).square()
        let mel = matmul(power, filters(mels))
        let logMel = log10(maximum(mel, MLXArray(Float(1e-10))))
        let peak = logMel.max(axes: [1, 2], keepDims: true)
        return (maximum(logMel, peak - 8) + 4) / 4
    }

    private static var hann: MLXArray {
        MLXArray((0..<fft).map { 0.5 - 0.5 * cos(2 * Float.pi * Float($0) / Float(fft)) })
    }

    /// Slaney-style triangular filters, `[fft / 2 + 1, mels]`.
    static func filterTable(_ mels: Int, fft: Int = fft) -> [Float] {
        let logStep = log(6.4) / 27.0
        func toMel(_ hz: Double) -> Double { hz < 1000 ? hz * 3 / 200 : 15 + log(hz / 1000) / logStep }
        func toHz(_ mel: Double) -> Double { mel < 15 ? mel * 200 / 3 : 1000 * exp(logStep * (mel - 15)) }
        let top = toMel(Double(sampleRate) / 2)
        let edges = (0..<(mels + 2)).map { toHz(top * Double($0) / Double(mels + 1)) }
        let bins = fft / 2 + 1
        var table = [Float](repeating: 0, count: bins * mels)
        for bin in 0..<bins {
            let hz = Double(bin) * Double(sampleRate) / Double(fft)
            for m in 0..<mels {
                let rise = (hz - edges[m]) / (edges[m + 1] - edges[m])
                let fall = (edges[m + 2] - hz) / (edges[m + 2] - edges[m + 1])
                let area = 2 / (edges[m + 2] - edges[m])
                table[bin * mels + m] = Float(max(0, min(rise, fall)) * area)
            }
        }
        return table
    }

    private static func filters(_ mels: Int) -> MLXArray {
        MLXArray(filterTable(mels), [fft / 2 + 1, mels])
    }
}
