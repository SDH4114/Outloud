import Foundation
import SpeechCore
import SpeechEngine

// talky-cli get <model>...
// talky-cli bench <refs.json> <model>... [--languages ru,en] [--short] [--timestamps] [--verbose] [--prompt text] [--familiar ru,en]
// talky-cli live <refs.json> <model> [same flags] [--verbose]     what is shown while someone talks
// talky-cli transcribe <file> <model> [same flags] [--batch n]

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
/// Decode twice, giving the second go the quick first one as a hint, as dictation does.
let echoes = flag("--echo")
if let foreign = value("--foreign").flatMap(Float.init) { options.foreign = foreign }
if let room = value("--room").flatMap(Double.init) { options.room = room }
options.familiar = value("--familiar")?.split(separator: ",").map(String.init) ?? []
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

guard let command = arguments.first else { fail("usage: talky-cli get|bench|transcribe …") }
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
            var hinted = options
            if echoes {
                var quick = options
                quick.shortWindow = true
                hinted.prompt = try await engine.transcribe(samples, options: quick).text
            }
            times.append(milliseconds(try await clock.measure {
                transcript = try await engine.transcribe(samples, options: hinted)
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

case "live":
    // Speech arrives as fast as it was spoken, and decoding takes as long as it takes, as in the app.
    struct Clip: Decodable { let file: String; let text: String }
    guard arguments.count == 2 else { fail("live needs refs.json and a model") }
    let list = URL(filePath: arguments[0])
    try await engine.load(try await model(arguments[1]))
    var quick = options
    quick.shortWindow = true
    var shown = 0, changed = 0, early = 0, earlyChanged = 0
    var firsts: [Double] = []
    var finals = [(0, 0), (0, 0)]
    for clip in try JSONDecoder().decode([Clip].self, from: Data(contentsOf: list)) {
        let samples = try readWAV(list.deletingLastPathComponent().appending(path: clip.file))
        var live = LiveText(), now = LiveText.firstGuess, first: Double?
        var before: [String] = []
        if verbose { print("== \(clip.text)") }
        while now * 16_000 < Double(samples.count) {
            let count = Int(now * 16_000)
            guard count >= Int(LiveText.firstGuess * 16_000) else { now += 0.04; continue }
            var guess = Transcript()
            let time = try await clock.measure { guess = try await engine.transcribe(Array(samples[..<count]), options: quick) }
            now += max(0.3, time / .seconds(1))
            live.update(guess.text)
            let words = words(live.full)
            if first == nil, !words.isEmpty { first = now }
            // Words that were on screen and are no longer what they were.
            let same = zip(before, words).prefix { $0 == $1 }.count
            shown += max(0, words.count - same)
            changed += before.count - same
            if now < 4 { early += max(0, words.count - same); earlyChanged += before.count - same }
            before = words
            if verbose { print(String(format: "%5.2f  ", now) + live.full + "   <- " + guess.text) }
        }
        firsts.append(first ?? now)
        let final = try await engine.transcribe(samples, options: options).text
        let kept = ForeignWords.keep(from: live.words, in: final)
        for (i, text) in [final, kept].enumerated() {
            let (wrong, all) = errors(text, clip.text)
            finals[i].0 += wrong
            finals[i].1 += all
        }
        if verbose || kept != final { print("final  \(final)\n  kept \(kept)") }
    }
    func percent(_ a: Int, _ b: Int) -> String { String(format: "%.0f%%", 100 * Double(a) / Double(max(1, b))) }
    print("rewritten \(percent(changed, shown)) of \(shown) words shown, in the first 4 s \(percent(earlyChanged, early)) of \(early);",
        "words wrong in the end \(percent(finals[0].0, finals[0].1)), with foreign words kept \(percent(finals[1].0, finals[1].1));",
        String(format: "first text after %.1f s", firsts.sorted()[firsts.count / 2]))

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
