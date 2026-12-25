import AVFoundation
import Foundation

/// Reads the sound of an audio or video file as 16 kHz mono.
public enum MediaDecoder {
    /// What the file picker offers. Anything can be dropped: if macOS can't read it, ffmpeg may.
    public static let extensions = [
        "mp4", "mov", "m4v", "mkv", "webm", "avi", "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "aiff", "aif", "caf",
    ]

    public static func samples(from url: URL) async throws -> [Float] {
        do {
            return try await readNatively(url)
        } catch let error as EngineError where error == .noAudio {
            throw error
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            guard let ffmpeg = ffmpegURL() else { throw EngineError.unreadableFile(url.lastPathComponent) }
            return try await read(url, with: ffmpeg)
        }
    }

    private static func readNatively(_ url: URL) async throws -> [Float] {
        let asset = AVURLAsset(url: url)
        // An unreadable container also reports no tracks; only a playable file truly has no sound.
        guard let track = try await asset.loadTracks(withMediaType: .audio).first else {
            throw try await asset.load(.isPlayable) ? EngineError.noAudio : EngineError.unreadableFile(url.lastPathComponent)
        }
        let reader = try AVAssetReader(asset: asset)
        let output = AVAssetReaderTrackOutput(track: track, outputSettings: [
            AVFormatIDKey: kAudioFormatLinearPCM, AVSampleRateKey: 16_000, AVNumberOfChannelsKey: 1,
            AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true, AVLinearPCMIsBigEndianKey: false,
            AVLinearPCMIsNonInterleaved: false,
        ])
        output.alwaysCopiesSampleData = false
        reader.add(output)
        guard reader.startReading() else { throw reader.error ?? EngineError.unreadableFile(url.lastPathComponent) }
        var samples: [Float] = []
        samples.reserveCapacity(Int(try await asset.load(.duration).seconds.clamped(to: 0...86_400) * 16_000))
        while let buffer = output.copyNextSampleBuffer() {
            try Task.checkCancellation()
            guard let block = CMSampleBufferGetDataBuffer(buffer) else { continue }
            let count = CMBlockBufferGetDataLength(block) / 4
            let start = samples.count
            samples.append(contentsOf: repeatElement(0, count: count))
            samples.withUnsafeMutableBytes { bytes in
                _ = CMBlockBufferCopyDataBytes(
                    block, atOffset: 0, dataLength: count * 4, destination: bytes.baseAddress! + start * 4)
            }
        }
        guard reader.status == .completed else { throw reader.error ?? EngineError.unreadableFile(url.lastPathComponent) }
        guard !samples.isEmpty else { throw EngineError.noAudio }
        return samples
    }

    static func ffmpegURL() -> URL? {
        ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg", "/opt/local/bin/ffmpeg"]
            .first { FileManager.default.isExecutableFile(atPath: $0) }.map { URL(filePath: $0) }
    }

    private static func read(_ url: URL, with ffmpeg: URL) async throws -> [Float] {
        let process = Process()
        process.executableURL = ffmpeg
        // Local files only: a crafted playlist mustn't make ffmpeg fetch addresses.
        process.arguments = [
            "-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-i", url.path(percentEncoded: false),
            "-map", "0:a:0", "-ar", "16000", "-ac", "1", "-f", "f32le", "pipe:1",
        ]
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
        guard status == 0, data.count >= 4 else {
            // ffmpeg's words for a file whose first audio stream doesn't exist.
            let noAudio = String(decoding: message, as: UTF8.self).contains("matches no streams")
            throw noAudio ? EngineError.noAudio : EngineError.unreadableFile(url.lastPathComponent)
        }
        return data.withUnsafeBytes { raw in
            [Float](unsafeUninitializedCapacity: data.count / 4) { buffer, count in
                count = data.count / 4
                UnsafeMutableRawBufferPointer(buffer).copyMemory(from: UnsafeRawBufferPointer(rebasing: raw[..<(count * 4)]))
            }
        }
    }
}

extension Double {
    func clamped(to range: ClosedRange<Double>) -> Double {
        isFinite ? Swift.min(Swift.max(self, range.lowerBound), range.upperBound) : range.lowerBound
    }
}
