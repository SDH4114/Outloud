import AVFoundation
import Foundation
import SpeechCore

/// Reads the sound of an audio or video file: as 16 kHz mono for recognition, or in full quality for the editor.
public enum MediaDecoder {
    /// What the file picker offers. Anything can be dropped: if macOS can't read it, ffmpeg may.
    public static let extensions = [
        "mp4", "mov", "m4v", "mkv", "webm", "avi", "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "aiff", "aif", "caf",
    ]

    public static func samples(from url: URL) async throws -> [Float] {
        try await decode(url) {
            var samples: [Float] = []
            try await readNatively(url, rate: 16_000, channels: 1) { new, length in
                if samples.isEmpty { samples.reserveCapacity(length) }
                samples.append(contentsOf: new)
            }
            return samples
        } fallback: { ffmpeg in
            let data = try await read(url, with: ffmpeg, rate: 16_000, channels: 1, into: "pipe:1")
            guard data.count >= 4 else { throw EngineError.noAudio }
            return data.withUnsafeBytes { raw in
                [Float](unsafeUninitializedCapacity: data.count / 4) { buffer, count in
                    count = data.count / 4
                    UnsafeMutableRawBufferPointer(buffer).copyMemory(from: UnsafeRawBufferPointer(rebasing: raw[..<(count * 4)]))
                }
            }
        }
    }

    /// The whole sound at 48 kHz in stereo. `progress` goes from 0 to 1, if the file can be read without ffmpeg.
    public static func sound(from url: URL, progress: @escaping @Sendable (Double) -> Void = { _ in }) async throws -> SoundSource {
        let raw = URL.temporaryDirectory.appending(path: "talky-\(UUID().uuidString).raw")
        defer { try? FileManager.default.removeItem(at: raw) }
        return try await decode(url) {
            try Data().write(to: raw)
            let file = try FileHandle(forWritingTo: raw)
            defer { try? file.close() }
            var written = 0
            try await readNatively(url, rate: SoundSource.rate, channels: 2) { new, length in
                try file.write(contentsOf: Data(buffer: new))
                written += new.count
                progress(min(1, Double(written) / Double(max(1, length))))
            }
            return try SoundSource(takingOver: raw)
        } fallback: { ffmpeg in
            _ = try await read(url, with: ffmpeg, rate: SoundSource.rate, channels: 2, into: raw.path(percentEncoded: false))
            let sound = try SoundSource(takingOver: raw)
            guard sound.count > 0 else { throw EngineError.noAudio }
            return sound
        }
    }

    private static func decode<Result>(
        _ url: URL, natively: () async throws -> Result, fallback: (URL) async throws -> Result
    ) async throws -> Result {
        do {
            return try await withTaskExecutorPreference(BlockingExecutor.shared) { try await natively() }
        } catch let error as EngineError where error == .noAudio {
            throw error
        } catch is CancellationError {
            throw CancellationError()
        } catch let error as CocoaError where error.code == .fileWriteOutOfSpace {
            throw error
        } catch {
            guard let ffmpeg = ffmpegURL() else { throw EngineError.unreadableFile(url.lastPathComponent) }
            return try await fallback(ffmpeg)
        }
    }

    /// Hands over the samples piece by piece, along with how many to expect in all.
    private static func readNatively(
        _ url: URL, rate: Int, channels: Int, _ receive: (UnsafeBufferPointer<Float>, _ length: Int) throws -> Void
    ) async throws {
        let asset = AVURLAsset(url: url)
        // An unreadable container also reports no tracks; only a playable file truly has no sound.
        guard let track = try await asset.loadTracks(withMediaType: .audio).first else {
            throw try await asset.load(.isPlayable) ? EngineError.noAudio : EngineError.unreadableFile(url.lastPathComponent)
        }
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: rate, AVNumberOfChannelsKey: channels,
            AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true, AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ])
        output.alwaysCopiesSampleData = false
        reader.add(output)
        guard reader.startReading() else { throw reader.error ?? EngineError.unreadableFile(url.lastPathComponent) }
        let length = Int(try await asset.load(.duration).seconds.clamped(to: 0...86_400) * Double(rate * channels))
        var piece: [Float] = []
        var isEmpty = true
        while let buffer = output.copyNextSampleBuffer() {
            try Task.checkCancellation()
            guard let block = CMSampleBufferGetDataBuffer(buffer) else { continue }
            let count = CMBlockBufferGetDataLength(block) / 4
            guard count > 0 else { continue }
            if piece.count < count { piece = [Float](repeating: 0, count: count) }
            try piece.withUnsafeMutableBytes { bytes in
                _ = CMBlockBufferCopyDataBytes(block, atOffset: 0, dataLength: count * 4, destination: bytes.baseAddress!)
                try receive(UnsafeBufferPointer(rebasing: UnsafeRawBufferPointer(bytes).bindMemory(to: Float.self)[..<count]), length)
            }
            isEmpty = false
        }
        guard reader.status == .completed else { throw reader.error ?? EngineError.unreadableFile(url.lastPathComponent) }
        guard !isEmpty else { throw EngineError.noAudio }
    }

    static func ffmpegURL() -> URL? {
        ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/opt/local/bin/ffmpeg"]
            .first { FileManager.default.isExecutableFile(atPath: $0) }.map { URL(filePath: $0) }
    }

    /// Writes raw samples to `target`, a file or `pipe:1`; what comes through the pipe is returned.
    private static func read(_ url: URL, with ffmpeg: URL, rate: Int, channels: Int, into target: String) async throws -> Data {
        // Local files only: a crafted playlist mustn't make ffmpeg fetch addresses.
        let (status, data, message) = try await run(ffmpeg, [
            "-protocol_whitelist", "file,pipe", "-i", url.path(percentEncoded: false),
            "-map", "0:a:0", "-ar", "\(rate)", "-ac", "\(channels)", "-f", "f32le", target,
        ])
        guard status == 0 else {
            // ffmpeg's words for a file whose first audio stream doesn't exist.
            throw message.contains("matches no streams") ? EngineError.noAudio : EngineError.unreadableFile(url.lastPathComponent)
        }
        return data
    }

    static func run(_ ffmpeg: URL, _ arguments: [String]) async throws -> (status: Int32, output: Data, message: String) {
        let process = Process()
        process.executableURL = ffmpeg
        process.arguments = ["-nostdin", "-v", "error", "-y"] + arguments
        let output = Pipe(), errors = Pipe()
        process.standardOutput = output
        process.standardError = errors
        // Not waitUntilExit(): off the main thread it can miss the exit and wait for ever.
        let (exits, exit) = AsyncStream.makeStream(of: Int32.self)
        process.terminationHandler = {
            exit.yield($0.terminationStatus)
            exit.finish()
        }
        try process.run()
        let (data, message) = await withTaskCancellationHandler {
            async let message = Task.detached { errors.fileHandleForReading.readDataToEndOfFile() }.value
            let data = await Task.detached { output.fileHandleForReading.readDataToEndOfFile() }.value
            return (data, await message)
        } onCancel: {
            process.terminate()
        }
        try Task.checkCancellation()
        let status = await exits.first { _ in true }
        try Task.checkCancellation()
        return (status ?? -1, data, String(decoding: message, as: UTF8.self))
    }
}

/// Threads for code that waits. AVAssetReader blocks until macOS has decoded the next piece, and macOS
/// may need one of Swift's few threads for that: with several files at once, all of them waited for ever.
private final class BlockingExecutor: TaskExecutor {
    static let shared = BlockingExecutor()
    private let queue = DispatchQueue(label: "com.amikolabs.talky.reading", qos: .userInitiated, attributes: .concurrent)

    func enqueue(_ job: consuming ExecutorJob) {
        let job = UnownedJob(job)
        queue.async { job.runSynchronously(on: self.asUnownedTaskExecutor()) }
    }
}

extension Double {
    func clamped(to range: ClosedRange<Double>) -> Double {
        isFinite ? Swift.min(Swift.max(self, range.lowerBound), range.upperBound) : range.lowerBound
    }
}
