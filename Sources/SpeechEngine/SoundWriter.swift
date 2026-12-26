import AVFoundation
import Foundation
import SpeechCore

/// What an edited sound can be saved as.
public enum SoundFormat: String, CaseIterable, Sendable {
    case m4a, wav, flac, mp3

    /// macOS plays MP3 but can't write it.
    public static var available: [SoundFormat] { allCases.filter { $0 != .mp3 || MediaDecoder.ffmpegURL() != nil } }

    fileprivate func settings(channels: Int) -> [String: Any] {
        var settings: [String: Any] = [AVSampleRateKey: SoundSource.rate, AVNumberOfChannelsKey: channels]
        switch self {
        case .m4a:
            settings[AVFormatIDKey] = kAudioFormatMPEG4AAC
            settings[AVEncoderBitRateKey] = 96_000 * channels
        case .flac:
            settings[AVFormatIDKey] = kAudioFormatFLAC
            settings[AVLinearPCMBitDepthKey] = 24
        case .wav, .mp3:
            settings[AVFormatIDKey] = kAudioFormatLinearPCM
            settings[AVLinearPCMBitDepthKey] = 24
            settings[AVLinearPCMIsFloatKey] = false
        }
        return settings
    }
}

public enum SoundWriter {
    /// Saves `edit`, replacing whatever is at `url` only once everything has been written.
    @concurrent public static func write(
        _ edit: SoundEdit, to url: URL, as format: SoundFormat, progress: @Sendable (Double) -> Void = { _ in }
    ) async throws {
        let files = FileManager.default
        let folder = try files.url(for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: url, create: true)
        defer { try? files.removeItem(at: folder) }
        var file = folder.appending(path: "sound." + (format == .mp3 ? "wav" : format.rawValue))
        try writeNatively(edit, to: file, as: format, progress)
        if format == .mp3 {
            guard let ffmpeg = MediaDecoder.ffmpegURL() else { throw EngineError.notSaved(url.lastPathComponent) }
            let mp3 = folder.appending(path: "sound.mp3")
            let (status, _, _) = try await MediaDecoder.run(ffmpeg, [
                "-i", file.path(percentEncoded: false), "-c:a", "libmp3lame", "-q:a", "2", mp3.path(percentEncoded: false),
            ])
            guard status == 0 else { throw EngineError.notSaved(url.lastPathComponent) }
            file = mp3
        }
        if files.fileExists(atPath: url.path(percentEncoded: false)) {
            _ = try files.replaceItemAt(url, withItemAt: file)
        } else {
            try files.moveItem(at: file, to: url)
        }
    }

    private static func writeNatively(_ edit: SoundEdit, to url: URL, as format: SoundFormat, _ progress: (Double) -> Void) throws {
        let channels = edit.isMono ? 1 : 2
        let size = 65_536
        let file = try AVAudioFile(
            forWriting: url, settings: format.settings(channels: channels), commonFormat: .pcmFormatFloat32, interleaved: true)
        defer { file.close() }
        guard let buffer = AVAudioPCMBuffer(pcmFormat: file.processingFormat, frameCapacity: AVAudioFrameCount(size)),
            let out = buffer.floatChannelData?[0]
        else { throw EngineError.notSaved(url.lastPathComponent) }
        var stereo = [Float](repeating: 0, count: size * 2)
        for start in stride(from: 0, to: edit.count, by: size) {
            try Task.checkCancellation()
            let count = min(size, edit.count - start)
            stereo.withUnsafeMutableBufferPointer { edit.render(start..<start + count, into: .init(rebasing: $0[..<(count * 2)])) }
            // Past full volume there is nothing; without this, loud peaks would wrap around in some formats.
            for i in 0..<count * channels { out[i] = min(1, max(-1, stereo[channels == 1 ? i * 2 : i])) }
            buffer.frameLength = AVAudioFrameCount(count)
            try file.write(from: buffer)
            progress(Double(start + count) / Double(edit.count))
        }
    }
}
