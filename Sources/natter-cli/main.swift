import Foundation
import NatterCore
import NatterEngine

// natter-cli get <model>...
// natter-cli bench <refs.json> <model>... [--languages ru,en] [--short] [--timestamps] [--verbose] [--prompt text] [--expect right|wrong]
// natter-cli transcribe <file> <model> [same flags] [--batch n]

func fail(_ message: String) -> Never {
    FileHandle.standardError.write(Data((message + "\n").utf8))
    exit(1)
}

var arguments = Array(CommandLine.arguments.dropFirst())
@MainActor func flag(_ name: String) -> Bool {
    guard let i = arguments.firstIndex(of: name) else { return false }
    arguments.remove(at: i)
    return true
}
@MainActor func value(_ name: String) -> String? {
    guard let i = arguments.firstIndex(of: name), i + 1 < arguments.count else { return nil }
    defer { arguments.removeSubrange(i...(i + 1)) }
    return arguments[i + 1]
}

var options = DecodeOptions()
options.shortWindow = flag("--short")
let verbose = flag("--verbose")
/// Bench only: tell the engine to expect each clip's own language, or some other one.
let expectation = value("--expect")
options.timestamps = flag("--timestamps")
options.languages = value("--languages")?.split(separator: ",").map(String.init) ?? []
options.prompt = value("--prompt") ?? ""
if let n = value("--batch").flatMap(Int.init) { options.batch = n }

/// 16-bit mono 16 kHz WAV, as the benchmark clips are.
func readWAV(_ url: URL) throws -> [Float] {
    let data = try Data(contentsOf: url)
    guard let header = data.range(of: Data("data".utf8)) else { fail("not a WAV: \(url.path)") }
    return data[(header.upperBound + 4)...].withUnsafeBytes { raw in
        (0..<(raw.count / 2)).map { Float(raw.loadUnaligned(fromByteOffset: $0 * 2, as: Int16.self)) / 32768 }
    }
}

func words(_ text: String) -> [String] {
    text.lowercased().replacing("ё", with: "е")
        .split { !$0.isLetter && !$0.isNumber }.map(String.init)
}

/// Word error rate as errors and reference length.
func errors(_ hypothesis: String, _ reference: String) -> (Int, Int) {
    let h = words(hypothesis), r = words(reference)
    var row = Array(0...h.count)
    for i in 1...max(1, r.count) where !r.isEmpty {
        var diagonal = row[0]
        row[0] = i
        for j in 1...max(1, h.count) where !h.isEmpty {
            let up = row[j]
            row[j] = min(diagonal + (r[i - 1] == h[j - 1] ? 0 : 1), up + 1, row[j - 1] + 1)
            diagonal = up
        }
    }
    return (row[h.count], r.count)
}

func model(_ id: String) async throws -> URL {
    if id.hasPrefix("/") { return URL(filePath: id) }
    if let found = await ModelStore.local(id) { return found }
    return try await ModelStore.download(id)
}

let clock = ContinuousClock()
func milliseconds(_ d: Duration) -> Int { Int(d / .milliseconds(1)) }

guard let command = arguments.first else { fail("usage: natter-cli get|bench|transcribe …") }
arguments.removeFirst()
let engine = WhisperEngine()

do { try await run() } catch { fail(error.localizedDescription) }

@MainActor func run() async throws {
switch command {
case "get":
    for id in arguments {
        let time = try await clock.measure { _ = try await model(id) }
        print(id, "\(milliseconds(time)) ms")
    }

case "bench":
    struct Clip: Decodable { let file: String; let lang: String; let text: String; let secs: Double }
    guard let list = arguments.first else { fail("bench needs refs.json") }
    let listURL = URL(filePath: list)
    let clips = try JSONDecoder().decode([Clip].self, from: Data(contentsOf: listURL))
    let audio = try clips.map { try readWAV(listURL.deletingLastPathComponent().appending(path: $0.file)) }
    for id in arguments.dropFirst() {
        let directory = try await model(id)
        await engine.unload()
        let load = try await clock.measure { try await engine.load(directory) }
        var times: [Int] = []
        var score: [String: (Int, Int)] = [:]
        var wrongLanguage = 0
        for (clip, samples) in zip(clips, audio) {
            var transcript = Transcript()
            if expectation == "right" { options.expected = clip.lang }
            if expectation == "wrong" { options.expected = ["ru": "en", "en": "az", "az": "ru"][clip.lang] }
            times.append(milliseconds(try await clock.measure {
                transcript = try await engine.transcribe(samples, options: options)
            }))
            let (e, n) = errors(transcript.text, clip.text)
            score[clip.lang, default: (0, 0)].0 += e
            score[clip.lang, default: (0, 0)].1 += n
            if transcript.language != clip.lang { wrongLanguage += 1 }
            if verbose, e > 0 {
                print("\(clip.file) [\(transcript.language ?? "?")] \(e)/\(n)\n  got  \(transcript.text)\n  want \(clip.text)")
            }
        }
        let wer = score.keys.sorted().map { "\($0) \(String(format: "%.1f", 100 * Double(score[$0]!.0) / Double(score[$0]!.1)))%" }
        let total = clips.reduce(0) { $0 + $1.secs }
        print(
            id, "| load \(milliseconds(load)) ms | median \(times.sorted()[times.count / 2]) ms, max \(times.max()!) ms",
            "| \(String(format: "%.1f", total * 1000 / Double(times.reduce(0, +))))x | WER", wer.joined(separator: ", "),
            "| wrong language \(wrongLanguage)/\(clips.count)")
    }

case "transcribe":
    guard arguments.count == 2 else { fail("transcribe needs a file and a model") }
    let samples = try await MediaDecoder.samples(from: URL(filePath: arguments[0]))
    try await engine.load(try await model(arguments[1]))
    var transcript = Transcript()
    let time = try await clock.measure { transcript = try await engine.transcribe(samples, options: options) }
    for s in transcript.segments { print(String(format: "[%6.2f – %6.2f] ", s.start, s.end) + s.text) }
    print("-- \(transcript.language ?? "?"), \(milliseconds(time)) ms for \(samples.count / 16_000) s")

default: fail("unknown command \(command)")
}
}
