import AVFoundation
import SpeechCore

/// Plays an edited sound straight from its edits, without preparing a file first.
final class SoundPlayer {
    /// The end was reached.
    var onEnd: () -> Void = {}
    /// Headphones were plugged in or out, say: playing has stopped and has to be started again.
    var onInterruption: () -> Void = {}
    private(set) var isPlaying = false

    private let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    private let pitch = AVAudioUnitTimePitch()
    private let format = AVAudioFormat(standardFormatWithSampleRate: Double(SoundSource.rate), channels: 2)!
    private var edit = SoundEdit()
    private var range = 0..<0
    private var loops = false
    private var start = 0
    /// The frame to prepare next.
    private var next = 0
    /// Pieces handed over and not yet heard.
    private var waiting = 0
    /// Tells the pieces of this start from those of an earlier one, which report back too.
    private var run = 0
    private var last = 0
    private static let piece = SoundSource.rate / 2

    init() {
        engine.attach(node)
        engine.attach(pitch)
        engine.connect(node, to: pitch, format: format)
        engine.connect(pitch, to: engine.mainMixerNode, format: format)
        #if TRIAL
            if Trial.name != nil { engine.mainMixerNode.outputVolume = 0 }
        #endif
        NotificationCenter.default.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, self.isPlaying else { return }
                self.stop()
                self.onInterruption()
            }
        }
    }

    var speed: Double {
        get { Double(pitch.rate) }
        set { pitch.rate = Float(newValue) }
    }

    /// Plays from `start` to the end of `range`, or round and round in it.
    func play(_ edit: SoundEdit, from start: Int, in range: Range<Int>, loops: Bool) throws {
        stop()
        guard !range.isEmpty else { return }
        self.edit = edit
        self.range = range
        self.loops = loops && range.count > SoundSource.rate / 100
        self.start = start
        next = start
        last = start
        waiting = 0
        if !engine.isRunning { try engine.start() }
        isPlaying = true
        for _ in 0..<4 { prepare() }
        node.play()
    }

    func stop() {
        guard isPlaying else { return }
        last = position
        isPlaying = false
        run += 1
        node.stop()
        engine.stop()
    }

    /// The frame being heard.
    var position: Int {
        guard isPlaying, let now = node.lastRenderTime, let time = node.playerTime(forNodeTime: now) else { return last }
        var place = start + max(0, Int(time.sampleTime))
        if loops, place >= range.upperBound { place = range.lowerBound + (place - range.lowerBound) % range.count }
        last = min(place, range.upperBound)
        return last
    }

    private func prepare() {
        var frames = 0
        var samples = [Float](repeating: 0, count: Self.piece * 2)
        samples.withUnsafeMutableBufferPointer { out in
            while frames < Self.piece {
                if next >= range.upperBound {
                    guard loops else { break }
                    next = range.lowerBound
                }
                let count = min(Self.piece - frames, range.upperBound - next)
                edit.render(next..<next + count, into: .init(rebasing: out[frames * 2..<(frames + count) * 2]))
                frames += count
                next += count
            }
        }
        guard frames > 0, let buffer = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames)),
            let channels = buffer.floatChannelData
        else { return }
        buffer.frameLength = AVAudioFrameCount(frames)
        for i in 0..<frames {
            channels[0][i] = samples[i * 2]
            channels[1][i] = samples[i * 2 + 1]
        }
        waiting += 1
        let run = run
        node.scheduleBuffer(buffer, completionCallbackType: .dataPlayedBack) { @Sendable [weak self] _ in
            Task { @MainActor in self?.played(run) }
        }
    }

    private func played(_ run: Int) {
        guard isPlaying, run == self.run else { return }
        waiting -= 1
        prepare()
        if waiting == 0 {
            stop()
            onEnd()
        }
    }
}
