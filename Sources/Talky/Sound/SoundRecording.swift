import AVFoundation
import SpeechCore
import Synchronization

/// A recording kept as sound, without a word being recognised. It goes to a file as it's made:
/// nothing is lost if the app ends, and length doesn't matter.
final class SoundRecording {
    let url: URL
    private let recorder: Recorder
    private let file: File

    init(in folder: URL, microphone: String?) throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let stamp = Date.now.formatted(.verbatim(
            "\(year: .defaultDigits)-\(month: .twoDigits)-\(day: .twoDigits) \(hour: .twoDigits(clock: .twentyFourHour, hourCycle: .zeroBased)).\(minute: .twoDigits).\(second: .twoDigits)",
            timeZone: .current, calendar: .current))
        url = folder.appending(path: String(localized: "Recording \(stamp)") + ".wav")
        let file = try File(url)
        self.file = file
        recorder = Recorder(rate: SoundSource.rate) { file.write($0) }
        do {
            try recorder.start(microphone)
        } catch {
            file.close()
            try? FileManager.default.removeItem(at: url)
            throw error
        }
    }

    var seconds: Double { Double(file.count) / Double(SoundSource.rate) }
    var decibels: Float { recorder.decibels }

    func finish() async throws {
        _ = await recorder.finish()
        file.close()
        if let error = file.error { throw error }
    }

    /// For when the app is about to end.
    func stop() {
        recorder.stop()
        file.close()
    }

    private nonisolated final class File: Sendable {
        private struct State: @unchecked Sendable {
            var file: AVAudioFile?
            var count = 0
            var error: (any Error)?
        }
        private let state: Mutex<State>

        init(_ url: URL) throws {
            let file = try AVAudioFile(forWriting: url, settings: [
                AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: SoundSource.rate, AVNumberOfChannelsKey: 1,
                AVLinearPCMBitDepthKey: 24, AVLinearPCMIsFloatKey: false,
            ])
            state = Mutex(State(file: file))
        }

        var count: Int { state.withLock { $0.count } }
        var error: (any Error)? { state.withLock { $0.error } }

        func write(_ samples: UnsafeBufferPointer<Float>) {
            state.withLock { state in
                guard state.error == nil, let file = state.file, let base = samples.baseAddress,
                    let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(samples.count))
                else { return }
                buffer.frameLength = AVAudioFrameCount(samples.count)
                buffer.floatChannelData?[0].update(from: base, count: samples.count)
                do {
                    try file.write(from: buffer)
                    state.count += samples.count
                } catch {
                    state.error = error
                }
            }
        }

        func close() {
            state.withLock {
                $0.file?.close()
                $0.file = nil
            }
        }
    }
}
