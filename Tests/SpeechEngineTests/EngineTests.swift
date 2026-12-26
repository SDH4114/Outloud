import Foundation
import Testing
import SpeechCore
@testable import SpeechEngine

/// Media files are made with ffmpeg, so these need it installed.
@Suite(.enabled(if: MediaDecoder.ffmpegURL() != nil)) struct MediaTests {
    private func make(_ name: String, _ arguments: String) throws -> URL {
        let folder = FileManager.default.temporaryDirectory.appending(path: "talky-media-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appending(path: name)
        let process = Process()
        process.executableURL = MediaDecoder.ffmpegURL()
        process.arguments = ["-nostdin", "-v", "error"] + arguments.split(separator: " ").map(String.init) + [url.path]
        try process.run()
        process.waitUntilExit()
        try #require(process.terminationStatus == 0)
        return url
    }

    @Test(arguments: [
        ("a.mp4", "-c:v h264_videotoolbox -c:a aac"), ("a.mov", "-c:v h264_videotoolbox -c:a pcm_s16le"),
        ("a b.mkv", "-c:v h264_videotoolbox -c:a libopus"), ("a.webm", "-vn -c:a libopus"),
        ("a.mp3", "-vn"), ("a.wav", "-vn"), ("a.flac", "-vn"), ("a.m4a", "-vn -c:a aac"),
    ]) func readsSound(_ name: String, _ codecs: String) async throws {
        let url = try make(name, "-f lavfi -i testsrc=d=2:s=320x240 -f lavfi -i sine=440:d=2:r=44100 \(codecs)")
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        let samples = try await MediaDecoder.samples(from: url)
        #expect(abs(samples.count - 32_000) < 2_000)
        let middle = samples[8_000..<24_000]
        let crossings = zip(middle, middle.dropFirst()).filter { ($0 < 0) != ($1 < 0) }.count
        #expect((870...890).contains(crossings), "440 Hz crosses zero 880 times a second")
    }

    /// The editor's way in and out: a second cut from the middle, in every format.
    @Test(arguments: [("a.wav", "-ac 1"), ("a.mp3", "-ac 2"), ("a.mkv", "-c:a libopus -ac 2")], SoundFormat.allCases)
    func editedSoundIsSaved(_ from: (String, String), _ format: SoundFormat) async throws {
        let url = try make(from.0, "-f lavfi -i sine=440:d=3:r=44100 \(from.1)")
        let folder = url.deletingLastPathComponent()
        defer { try? FileManager.default.removeItem(at: folder) }
        let sound = SoundEdit(try await MediaDecoder.sound(from: url))
        #expect(abs(sound.seconds - 3) < 0.1)
        #expect(sound.isMono, "both channels are the same")
        let edit = sound.replacing(48_000..<96_000)
        // Over the original, as someone may well choose to.
        let target = format == .wav && from.0 == "a.wav" ? url : folder.appending(path: "out." + format.rawValue)
        try await SoundWriter.write(edit, to: target, as: format)
        let samples = try await MediaDecoder.samples(from: target)
        #expect(abs(Double(samples.count) / 16_000 - edit.seconds) < 0.1)
        let middle = samples[2_000..<14_000]
        let crossings = zip(middle, middle.dropFirst()).filter { ($0 < 0) != ($1 < 0) }.count
        #expect((655...665).contains(crossings), "still 440 Hz: \(crossings)")
        #expect(try FileManager.default.contentsOfDirectory(atPath: folder.path).count == (target == url ? 1 : 2), "nothing left behind")
    }

    @Test(arguments: ["silent.mp4", "silent.mkv"]) func aVideoWithoutSoundSaysSo(_ name: String) async throws {
        let url = try make(name, "-f lavfi -i testsrc=d=1:s=320x240 -c:v h264_videotoolbox")
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        await #expect(throws: EngineError.noAudio) { try await MediaDecoder.samples(from: url) }
    }

    /// ffmpeg's exit used to be missed now and then, which hung the file queue for good.
    @Test(.timeLimit(.minutes(1))) func ffmpegNeverHangs() async throws {
        let url = try make("silent.mkv", "-f lavfi -i testsrc=d=1:s=320x240 -c:v h264_videotoolbox")
        defer { try? FileManager.default.removeItem(at: url.deletingLastPathComponent()) }
        await withTaskGroup(of: Void.self) { group in
            for i in 0..<150 {
                // Eight at a time.
                if i >= 8 { await group.next() }
                group.addTask { await #expect(throws: EngineError.noAudio) { try await MediaDecoder.samples(from: url) } }
            }
        }
    }

    @Test func aTextFileIsRefused() async throws {
        let url = FileManager.default.temporaryDirectory.appending(path: "talky-\(UUID().uuidString).txt")
        try "not a video".write(to: url, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: url) }
        await #expect(throws: EngineError.unreadableFile(url.lastPathComponent)) {
            try await MediaDecoder.samples(from: url)
        }
    }
}

@Suite struct MelTests {
    @Test(arguments: [80, 128]) func filtersMatchTheReference(_ mels: Int) {
        let table = MelSpectrogram.filterTable(mels)
        #expect(table.count == 201 * mels)
        #expect(table.allSatisfy { $0 >= 0 })
        // Slaney scaling gives every filter the same area: bins are 40 Hz apart.
        for m in (mels / 2)..<mels {
            let area = (0..<201).reduce(Float(0)) { $0 + table[$1 * mels + m] } * 40
            #expect(abs(area - 1) < 0.1)
        }
    }
}

@Suite struct ParakeetTests {
    private func config(durations: String = "[0,1,2,3,4]", causal: Bool = false, norm: String = "batch_norm") -> Data {
        Data("""
            {"model_defaults": {"tdt_durations": \(durations)}, "preprocessor": {"features": 128, "n_fft": 512},
             "encoder": {"n_layers": 24, "d_model": 1024, "n_heads": 8, "subsampling_factor": 8, "conv_kernel_size": 9, "subsampling": "dw_striding",
                         "self_attention_model": "rel_pos", "conv_norm_type": "\(norm)", "causal_downsampling": \(causal)},
             "joint": {"vocabulary": ["a"]}, "decoder": {"prednet": {"pred_rnn_layers": 2}}, "quantization": {"group_size": 64, "bits": 4}}
            """.utf8)
    }

    @Test func onlyWhatRunsIsAccepted() {
        #expect(ParakeetConfig.read(config())?.quantization?.bits == 4)
        #expect(ParakeetConfig.read(config(durations: "null")) == nil, "says nothing about how long a token lasts")
        #expect(ParakeetConfig.read(config(causal: true, norm: "layer_norm")) == nil, "a streaming model")
        #expect(ParakeetConfig.read(Data(#"{"n_mels": 128, "model_type": "whisper"}"#.utf8)) == nil)
    }
}
