import AVFoundation
import Foundation
import SpeechEngine
import Synchronization

/// Records a microphone in mono: at 16 kHz into memory for recognition, or wherever `sink` puts it.
nonisolated final class Recorder: Sendable {
    enum Failure: LocalizedError {
        case noMicrophone
        var errorDescription: String? { String(localized: "No microphone found.") }
    }

    private struct State {
        var samples: [Float] = []
        var decibels = Recorder.silence
    }
    private struct Input: @unchecked Sendable {
        var engine: AVAudioEngine?
        var playback: Task<Void, Never>?
    }

    private let rate: Double
    /// Takes the sound instead of memory, on the audio system's thread.
    private let sink: (@Sendable (UnsafeBufferPointer<Float>) -> Void)?

    init(rate: Int = 16_000, sink: (@Sendable (UnsafeBufferPointer<Float>) -> Void)? = nil) {
        self.rate = Double(rate)
        self.sink = sink
    }

    private let state = Mutex(State())
    private let input = Mutex(Input())

    /// Everything recorded so far.
    var samples: [Float] { state.withLock { $0.samples } }
    var count: Int { state.withLock { $0.samples.count } }
    /// What was recorded after the first `start` samples. Copying only this keeps long dictations cheap.
    func samples(from start: Int) -> [Float] { state.withLock { Array($0.samples[min(start, $0.samples.count)...]) } }
    /// Loudness right now, in decibels below the loudest possible.
    var decibels: Float { state.withLock { $0.decibels } }
    static let silence: Float = -75

    /// Records `microphone`, or the system's choice when it is `nil` or unplugged.
    func start(_ microphone: String?) throws {
        state.withLock { $0 = State() }
        #if TRIAL
            if let path = ProcessInfo.processInfo.environment["TALKY_FAKE_MIC"] { return play(URL(filePath: path)) }
        #endif
        let engine = AVAudioEngine()
        let node = engine.inputNode
        if let microphone, var number = Sound.microphones().first(where: { $0.id == microphone })?.number, let unit = node.audioUnit {
            AudioUnitSetProperty(
                unit, kAudioOutputUnitProperty_CurrentDevice, kAudioUnitScope_Global, 0, &number,
                UInt32(MemoryLayout<AudioDeviceID>.size))
        }
        let format = node.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { throw Failure.noMicrophone }
        let target = AVAudioFormat(commonFormat: .pcmFormatFloat32, sampleRate: rate, channels: 1, interleaved: false)!
        guard let converter = AVAudioConverter(from: format, to: target) else { throw Failure.noMicrophone }
        let resampler = converter
        node.installTap(onBus: 0, bufferSize: 1024, format: format) { [weak self, rate] buffer, _ in
            let capacity = AVAudioFrameCount(Double(buffer.frameLength) * rate / format.sampleRate) + 32
            guard let out = AVAudioPCMBuffer(pcmFormat: target, frameCapacity: capacity) else { return }
            nonisolated(unsafe) var pending: AVAudioPCMBuffer? = buffer
            resampler.convert(to: out, error: nil) { _, status in
                status.pointee = pending == nil ? .noDataNow : .haveData
                defer { pending = nil }
                return pending
            }
            guard let data = out.floatChannelData, out.frameLength > 0 else { return }
            self?.append(UnsafeBufferPointer(start: data[0], count: Int(out.frameLength)))
        }
        engine.prepare()
        do {
            try engine.start()
        } catch {
            node.removeTap(onBus: 0)
            throw error
        }
        let running = engine
        input.withLock { $0.engine = running }
    }

    /// Stops and returns the whole recording. Waits a moment first: sound reaches us in pieces of
    /// about 100 ms, and the last word is in one still on its way.
    func finish() async -> [Float] {
        try? await Task.sleep(for: .milliseconds(120))
        stop()
        return samples
    }

    func stop() {
        input.withLock {
            $0.engine?.inputNode.removeTap(onBus: 0)
            $0.engine?.stop()
            $0.engine = nil
            $0.playback?.cancel()
            $0.playback = nil
        }
        state.withLock { $0.decibels = Self.silence }
    }

    private func append(_ new: UnsafeBufferPointer<Float>) {
        var sum: Float = 0
        for sample in new { sum += sample * sample }
        let decibels = max(20 * log10(max((sum / Float(new.count)).squareRoot(), 1e-6)), Self.silence)
        sink?(new)
        state.withLock {
            if sink == nil { $0.samples.append(contentsOf: new) }
            $0.decibels = decibels
        }
    }

    #if TRIAL
        /// Plays a file as if it were being spoken, for trying dictation without a microphone.
        private func play(_ url: URL) {
            let task = Task.detached { [weak self, rate] in
                guard var audio = try? await MediaDecoder.samples(from: url) else { return }
                let times = Int(rate) / 16_000
                if times > 1 { audio = audio.flatMap { repeatElement($0, count: times) } }
                for start in stride(from: 0, to: audio.count, by: 1600 * times) {
                    if Task.isCancelled { return }
                    audio[start..<min(start + 1600 * times, audio.count)].withUnsafeBufferPointer { self?.append($0) }
                    try? await Task.sleep(for: .milliseconds(100))
                }
            }
            input.withLock { $0.playback = task }
        }
    #endif
}
