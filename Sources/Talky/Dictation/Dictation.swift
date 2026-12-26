import AppKit
import NaturalLanguage
import SpeechCore
import SpeechEngine
import Observation

/// One recording at a time, from the shortcut to the text in its place.
@Observable
final class Dictation {
    enum Phase: Equatable {
        case idle, listening, finishing
        /// A short word on what went wrong, shown for a moment.
        case notice(String)
    }

    private(set) var phase = Phase.idle
    private(set) var purpose = ShortcutCenter.Purpose.dictate
    private(set) var live = LiveText()
    /// The last couple of seconds of loudness, newest last.
    private(set) var levels = [Float](repeating: 0, count: Dictation.levelCount)
    private(set) var isHandsFree = false
    /// Whether this is surely a dictation. A modifier pressed for an ordinary shortcut starts one too,
    /// and shouldn't make anything flash or beep.
    private(set) var isSettled = false
    private static let settling = Duration.milliseconds(180)
    static let levelCount = 28

    @ObservationIgnored private unowned let app: AppModel
    @ObservationIgnored private let recorder = Recorder()
    @ObservationIgnored private var front = FrontApp(name: nil, bundleID: nil, document: nil, selection: nil)
    @ObservationIgnored private var options = DecodeOptions()
    @ObservationIgnored private var work: Task<Void, Never>?
    @ObservationIgnored private var meter: Task<Void, Never>?
    @ObservationIgnored private var hide: Task<Void, Never>?
    /// Stretches already decoded for good, and how many samples they cover.
    @ObservationIgnored private var done: [Transcript] = []
    @ObservationIgnored private var doneSamples = 0
    @ObservationIgnored private let hush = Hush()
    @ObservationIgnored private var quietest = Recorder.silence
    @ObservationIgnored private var loudest = Recorder.silence

    init(app: AppModel) { self.app = app }

    var isBusy: Bool { phase == .listening || phase == .finishing }

    func start(_ purpose: ShortcutCenter.Purpose) {
        guard !isBusy else { return }
        hide?.cancel()
        self.purpose = purpose
        if let problem = app.problem(with: purpose) { return notify(problem) }
        front = FrontApp.current(wantsSelection: purpose == .edit)
        live = LiveText()
        levels = levels.map { _ in 0 }
        done = []
        doneSamples = 0
        quietest = -50
        loudest = Recorder.silence
        isHandsFree = false
        isSettled = false
        do {
            try recorder.start(app.preferences.microphone)
        } catch {
            return notify(error.localizedDescription)
        }
        phase = .listening
        app.engineIsNeeded()
        options = DecodeOptions(languages: app.preferences.languages, familiar: app.familiarLanguages, prompt: vocabulary())
        meter = Task { [weak self] in
            while !Task.isCancelled {
                self?.sampleLevel()
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
        work = Task { [weak self] in await self?.preview() }
    }

    func handsFree() { isHandsFree = phase == .listening }

    func finish() {
        guard phase == .listening else { return }
        phase = .finishing
        isSettled = true
        let previewing = work
        work = Task {
            let samples = await recorder.finish()
            meter?.cancel()
            hush.end()
            Cue.play("Pop", app.preferences)
            previewing?.cancel()
            await previewing?.value
            await deliver(samples)
        }
    }

    func discard() {
        guard isBusy else { return }
        work?.cancel()
        meter?.cancel()
        recorder.stop()
        phase = .idle
        hush.end()
        app.dictationEnded()
    }

    // MARK: - While talking

    /// Decodes what has been said so far, over and over. Finished stretches are decoded once more
    /// at full quality and kept, so that at the end only the last few seconds are left to do.
    private func preview() async {
        try? await Task.sleep(for: Self.settling)
        guard !Task.isCancelled else { return }
        isSettled = true
        Cue.play("Tink", app.preferences)
        if app.preferences.mutesWhileRecording {
            // Not before the sound that says we're listening is over.
            if app.preferences.playsSounds { try? await Task.sleep(for: .milliseconds(250)) }
            guard !Task.isCancelled else { return }
            hush.begin()
        }
        guard await app.loadEngine() else { return }
        var quick = options
        quick.shortWindow = true
        var seen = 0
        while !Task.isCancelled {
            let count = recorder.count
            guard count - seen > 4_800 else {
                try? await Task.sleep(for: .milliseconds(40))
                continue
            }
            seen = count
            let pending = recorder.samples(from: doneSamples)
            guard pending.count >= Int(LiveText.firstGuess * Double(AudioChunker.sampleRate)) else { continue }
            do {
                if let cut = Self.cut(pending) {
                    let stretch = keepingWords(try await app.engine.transcribe(Array(pending[..<cut]), options: options))
                    try Task.checkCancellation()
                    done.append(stretch)
                    doneSamples += cut
                    live.commit(stretch.text)
                } else if app.preferences.overlay == .live {
                    let guess = try await app.engine.transcribe(pending, options: quick)
                    try Task.checkCancellation()
                    if !TextCleanup.isInvention(guess.text) { live.update(guess.text) }
                }
            } catch { return }
        }
    }

    /// The final reading of the current stretch, with words from other languages spelled as they were on screen,
    /// and without what the model makes up in silence.
    private func keepingWords(_ stretch: Transcript) -> Transcript {
        var stretch = stretch
        if TextCleanup.isInvention(stretch.text) { stretch.segments = [] }
        for i in stretch.segments.indices { stretch.segments[i].text = ForeignWords.keep(from: live.words, in: stretch.segments[i].text) }
        return stretch
    }

    /// Where to end the current stretch: in a pause once there's enough of it, or at the quietest
    /// moment when nobody pauses for breath.
    static func cut(_ pending: [Float]) -> Int? {
        let rate = AudioChunker.sampleRate
        if pending.count > 10 * rate, let pause = AudioChunker.lastPause(in: pending, from: 7 * rate) { return pause }
        guard pending.count > 26 * rate else { return nil }
        return AudioChunker(maxSeconds: 25, searchSeconds: 15).chunks(pending).first?.upperBound
    }

    /// Drawn against the room's own quiet and the voice's own peaks, so a soft voice or a distant
    /// microphone moves the waveform as much as a loud one.
    private func sampleLevel() {
        let now = recorder.decibels
        quietest = min(quietest + 0.05, now)
        loudest = max(loudest - 0.1, now, quietest + 20)
        levels.removeFirst()
        levels.append(min(max((now - quietest - 4) / (loudest - quietest - 4), 0), 1))
    }

    /// The user's own words and the project's, as a hint of what may come up.
    private func vocabulary() -> String {
        var words = app.preferences.words
        if app.preferences.usesProjectWords {
            let folder = front.document.flatMap(ProjectVocabulary.root(containing:)) ?? app.preferences.project
            if let folder { words += app.projectWords.words(for: folder) }
        }
        return words.isEmpty ? "" : words.prefix(60).joined(separator: ", ") + "."
    }

    // MARK: - Afterwards

    private func deliver(_ samples: [Float]) async {
        do {
            let released = ContinuousClock.now
            guard await app.loadEngine() else { throw EngineError.notLoaded }
            var parts = done
            let rest = Array(samples[min(doneSamples, samples.count)...])
            if rest.count > 3_200 { parts.append(keepingWords(try await app.engine.transcribe(rest, options: options))) }
            try Task.checkCancellation()
            Log.timing.info("Text ready \((ContinuousClock.now - released).description, privacy: .public) after \(samples.count / 16_000) s of speech, \(rest.count / 16_000) s of it left to decode")

            var heard = Transcript(segments: parts.flatMap(\.segments), language: Self.mainLanguage(parts))
            if TextCleanup.isInvention(heard.text) { heard.segments = [] }
            guard !heard.text.isEmpty else { return notify(String(localized: "Didn’t catch that")) }

            var text = TextCleanup.removeInventedEnding(heard.text)
            if app.preferences.removesHesitations { text = TextCleanup.removeHesitations(text) }
            text = Snippets.expand(text, with: app.preferences.snippets)
            let duration = Double(samples.count) / 16_000
            switch purpose {
            case .dictate: try await type(text, heard, duration)
            case .inbox: try file(text, heard, duration)
            case .edit: try await edit(text, heard, duration)
            }
        } catch is CancellationError {
            return
        } catch {
            notify(error.localizedDescription)
        }
    }

    /// `nil` when it's too short or too mixed to say.
    private static func language(of text: String) -> NLLanguage? {
        let recognizer = NLLanguageRecognizer()
        recognizer.processString(text)
        guard let (language, share) = recognizer.languageHypotheses(withMaximum: 1).first, share > 0.6 else { return nil }
        return language
    }

    /// The language most of the text is in.
    private static func mainLanguage(_ parts: [Transcript]) -> String? {
        var letters: [String: Int] = [:]
        for part in parts { if let language = part.language { letters[language, default: 0] += part.text.count } }
        return letters.max { ($0.value, $1.key) < ($1.value, $0.key) }?.key
    }

    private func type(_ plain: String, _ heard: Transcript, _ duration: Double) async throws {
        var text = plain
        var problem: String?
        let assistant = Assistant(app.preferences)
        if let target = app.preferences.translateTo {
            do {
                text = try await Translator.translate(text, from: heard.language, to: target, with: assistant)
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                problem = error.localizedDescription
            }
        }
        if assistant.isOn, let style = app.preferences.styles.first(where: { $0.bundleID == front.bundleID }) {
            do {
                let styled = try await assistant.answer(Instructions.restyle(text, style: style.instructions))
                // Small models like to answer in the language of the instructions.
                let (before, after) = (Self.language(of: text), Self.language(of: styled))
                if !ForeignWords.leavesAlphabet(of: text, in: styled), before == nil || after == nil || before == after {
                    text = ForeignWords.keep(from: text.split(separator: " ").map(String.init), in: styled)
                } else {
                    problem = String(localized: "Typed without the style, which changed the language")
                }
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                // The words matter more than their polish.
                problem = String(localized: "Typed without the style: \(error.localizedDescription)")
            }
        }
        record(.dictation, heard, text, front.name, duration)
        try Task.checkCancellation()
        if !(await app.typist.deliver(text, app.preferences)) { problem = cannotType() }
        end(problem)
    }

    private func file(_ text: String, _ heard: Transcript, _ duration: Double) throws {
        record(.inbox, heard, text, "Inbox", duration)
        guard let folder = app.preferences.inboxFolder else { return notify(String(localized: "Choose a folder for the inbox in Settings")) }
        try Inbox.append(text, to: folder)
        end(nil)
    }

    private func edit(_ request: String, _ heard: Transcript, _ duration: Double) async throws {
        var selection = front.selection ?? ""
        if selection.isEmpty { selection = await app.typist.copySelection() }
        let text = try await Assistant(app.preferences).answer(Instructions.edit(selection, request: request))
        record(.edit, heard, text, front.name, duration)
        end(await app.typist.deliver(text, app.preferences) ? nil : cannotType())
    }

    private func cannotType() -> String {
        app.askForAccessibility()
        return String(localized: "Kept in History. Allow Accessibility so Talky can type")
    }

    private func record(
        _ kind: HistoryEntry.Kind, _ heard: Transcript, _ text: String, _ source: String?, _ duration: Double
    ) {
        app.record(HistoryEntry(
            kind: kind, transcript: heard, output: text == heard.text ? nil : text, source: source, duration: duration))
    }

    private func end(_ problem: String?) {
        if let problem { return notify(problem) }
        phase = .idle
        app.dictationEnded()
    }

    private func notify(_ message: String) {
        phase = .notice(message)
        app.dictationEnded()
        hide = Task {
            try? await Task.sleep(for: .seconds(3))
            if !Task.isCancelled, case .notice = phase { phase = .idle }
        }
    }
}
