import Foundation
import Testing
@testable import SpeechCore

private func tone(_ seconds: Double, level: Float = 0.2) -> [Float] {
    (0..<Int(seconds * 16_000)).map { sin(Float($0) * 0.2) * level }
}
private func silence(_ seconds: Double) -> [Float] { [Float](repeating: 0.0003, count: Int(seconds * 16_000)) }

@Suite struct ChunkerTests {
    @Test func phrasesCoverEverythingAndEndInPauses() {
        func tone(_ seconds: Double) -> [Float] { (0..<Int(seconds * 16_000)).map { 0.1 * sin(Float($0) * 0.1) } }
        func quiet(_ seconds: Double) -> [Float] { [Float](repeating: 0, count: Int(seconds * 16_000)) }
        // The 0.5 s word is too short to stand alone, and a 0.1 s gap is no pause.
        let samples = tone(3) + quiet(0.4) + tone(2) + quiet(0.1) + tone(1) + quiet(0.4) + tone(0.5) + quiet(0.4) + tone(3)
        let phrases = AudioChunker.phrases(samples)
        #expect(phrases.first?.lowerBound == 0)
        #expect(phrases.last?.upperBound == samples.count)
        #expect(zip(phrases, phrases.dropFirst()).allSatisfy { $0.upperBound == $1.lowerBound })
        #expect(phrases.map { Double($0.lowerBound) / 16_000 }.map { ($0 * 10).rounded() / 10 } == [0, 3.2, 6.7])
        #expect(AudioChunker.phrases(tone(5)) == [0..<80_000])
        #expect(AudioChunker.phrases([]) == [0..<0])
    }

    @Test func silenceHasNoSpeechAndNoChunks() {
        #expect(!AudioChunker.hasSpeech(silence(3)))
        #expect(!AudioChunker.hasSpeech([]))
        #expect(AudioChunker().chunks(silence(40)).isEmpty)
    }

    @Test func aClickIsNotSpeech() {
        #expect(!AudioChunker.hasSpeech(silence(1) + tone(0.04) + silence(1)))
        #expect(AudioChunker.hasSpeech(silence(1) + tone(0.4) + silence(1)))
    }

    /// Levels measured on real clips: whole sentences as quiet as this, over an even quieter room.
    @Test func aQuietVoiceIsSpeechAndKeepsItsTail() {
        let room = [Float](repeating: 0.00005, count: 8_000)
        let audio = room + tone(2, level: 0.003) + tone(1, level: 0.0006) + room
        #expect(AudioChunker.hasSpeech(audio))
        #expect(AudioChunker().chunks(audio) == [0..<audio.count])
    }

    @Test func steadyNoiseIsNotSpeech() {
        var random = SystemRandomNumberGenerator()
        let fan = (0..<48_000).map { _ in Float.random(in: -0.01...0.01, using: &random) }
        #expect(!AudioChunker.hasSpeech(fan))
    }

    @Test func longAudioIsCutInThePause() {
        let audio = tone(20) + silence(1) + tone(15)
        let chunks = AudioChunker().chunks(audio)
        #expect(chunks.count == 2)
        #expect((20.0...21.0).contains(Double(chunks[0].upperBound) / 16_000))
        #expect((20.0...21.0).contains(Double(chunks[1].lowerBound) / 16_000))
    }

    @Test func speechWithoutPausesLosesNothing() {
        let audio = tone(95)
        let chunks = AudioChunker().chunks(audio)
        #expect(chunks.first?.lowerBound == 0)
        #expect(chunks.last?.upperBound == audio.count)
        #expect(zip(chunks, chunks.dropFirst()).allSatisfy { $0.upperBound == $1.lowerBound })
        #expect(chunks.allSatisfy { $0.count <= 28 * 16_000 })
    }

    @Test func findsTheLastPause() throws {
        let audio = tone(3) + silence(1) + tone(2)
        let pause = try #require(AudioChunker.lastPause(in: audio, from: 0))
        #expect((3.0...4.0).contains(Double(pause) / 16_000))
        #expect(AudioChunker.lastPause(in: audio, from: 5 * 16_000) == nil)
        #expect(AudioChunker.lastPause(in: tone(5), from: 0) == nil)
    }
}

@Suite struct RepetitionTests {
    @Test func cutsALoopToOneCopy() {
        let loop = [1, 2, 3] + Array(repeating: [7, 8, 9], count: 10).flatMap { $0 }
        #expect(RepetitionGuard.loopCut(in: loop) == 6)
    }

    @Test func ordinaryRepetitionIsKept() {
        #expect(RepetitionGuard.loopCut(in: [5, 5, 5, 5, 5]) == nil)
        #expect(RepetitionGuard.loopCut(in: Array(0..<60)) == nil)
        #expect(RepetitionGuard.loopCut(in: []) == nil)
    }
}

@Suite struct LiveTextTests {
    @Test func wordsShowOnceTwoGuessesAgree() {
        var live = LiveText()
        live.update("Привет как")
        #expect(live.isEmpty)
        live.update("Привет, как дела")
        #expect(live.full == "Привет, как")
        live.commit("Привет, как дела?")
        live.update("Hello")
        live.update("Hello there")
        #expect(live.full == "Привет, как дела? Hello")
    }

    @Test func scriptsWithoutSpacesGrowLetterByLetter() {
        var live = LiveText()
        live.update("今日は天")
        live.update("今日は天気が")
        #expect(live.full == "今日は天")
        live.commit("今日は天気がいい。")
        live.update("散歩 with Tom")
        live.update("散歩 with Tom")
        #expect(live.full == "今日は天気がいい。散歩 with Tom")
    }

    @Test func oneOddGuessChangesNothing() {
        var live = LiveText()
        live.update("one two three four")
        live.update("one two three four")
        live.update("won too")
        #expect(live.full == "one two three four")
        live.update("one two three four five")
        #expect(live.full == "one two three four")
        live.update("one two free for")
        live.update("one two free for all")
        #expect(live.full == "one two free for", "two in a row do")
    }
}

@Suite struct ForeignWordTests {
    @Test func aTranslationLeavesTheAlphabet() {
        let said = "Мне нужно сделать deploy на production и проверить pull request."
        #expect(ForeignWords.leavesAlphabet(of: said, in: "I need to deploy to production and check the pull request."))
        #expect(!ForeignWords.leavesAlphabet(of: said, in: "Надо сделать deploy на production, проверить pull request"))
        #expect(!ForeignWords.leavesAlphabet(of: "Größe über alles", in: "Die Größe zählt"))
    }

    @Test(arguments: [
        ("Мне нужно сделать Deploy na production", "Мне нужно сделать деплой на production.", "Мне нужно сделать Deploy на production."),
        ("Я написал email", "Я написал имейл, вчера.", "Я написал email, вчера."),
        ("обновить backend потому что", "Надо обновить бэкенд, потому что", "Надо обновить backend, потому что"),
        // Another word altogether, and text that needs nothing.
        ("Это good", "Это хорошо", "Это хорошо"),
        ("Wir haben ein Meeting", "Wir haben ein Treffen", "Wir haben ein Treffen"),
        ("", "Привет", "Привет"),
        ("Το server", "Το σέρβερ δεν δουλεύει", "Το server δεν δουλεύει"),
    ]) func keepsWhatWasOnScreen(_ seen: String, _ text: String, _ expected: String) {
        #expect(ForeignWords.keep(from: seen.split(separator: " ").map(String.init), in: text) == expected)
    }
}

@Suite struct CleanupTests {
    @Test(arguments: [
        ("Um, so this works", "So this works"),
        ("Эээ, давай завтра", "Давай завтра"),
        ("Мы, эм, идём домой", "Мы, идём домой"),
        ("That's it, um.", "That's it."),
        ("Ну да, umbrella", "Ну да, umbrella"),
        ("um", ""),
    ]) func hesitations(_ input: String, _ expected: String) {
        #expect(TextCleanup.removeHesitations(input) == expected)
    }

    @Test func inventions() {
        #expect(TextCleanup.isInvention("Субтитры сделал DimaTorzok"))
        #expect(TextCleanup.isInvention(" Thanks for watching!"))
        #expect(!TextCleanup.isInvention("Thanks for watching the kids"))
        #expect(!TextCleanup.isInvention(""))
    }

    @Test(arguments: [
        ("Добавь ещё моделей. Продолжение следует...", "Добавь ещё моделей."),
        ("Всё. Субтитры сделал DimaTorzok", "Всё."),
        ("Напиши, что продолжение следует.", "Напиши, что продолжение следует."),
        ("Продолжение следует. А пока всё.", "Продолжение следует. А пока всё."),
        ("That’s it. Thanks for watching!", "That’s it. Thanks for watching!"),
        ("Привет", "Привет"), ("...", "..."), ("", ""),
    ]) func inventedEndings(_ input: String, _ expected: String) {
        #expect(TextCleanup.removeInventedEnding(input) == expected)
    }

    @Test(arguments: [
        (" Идея для песни ", "Идея для песни"), ("a/b: c", "a-b- c"), ("..hidden", "hidden"), ("  ", nil), ("...", nil),
        (String(repeating: "я", count: 300), String(repeating: "я", count: 120)),
    ] as [(String, String?)]) func fileNames(_ input: String, _ expected: String?) {
        #expect(FileName.clean(input) == expected)
    }
}

@Suite struct SnippetTests {
    let snippets = [
        Snippet(trigger: "my address", text: "12 Main St"),
        Snippet(trigger: "my address book", text: "contacts.vcf"),
        Snippet(trigger: "моя почта", text: "me@example.com ($1)"),
        Snippet(trigger: " ", text: "never"),
    ]

    @Test(arguments: [
        ("Send it to my address, please", "Send it to 12 Main St, please"),
        ("My address.", "12 Main St"),
        ("open my address book now", "open contacts.vcf now"),
        ("Моя, почта и my address", "me@example.com ($1) и 12 Main St"),
        ("my addresses", "my addresses"),
    ]) func expands(_ input: String, _ expected: String) {
        #expect(Snippets.expand(input, with: snippets) == expected)
    }
}

@Suite struct SubtitleTests {
    let transcript = Transcript(segments: [
        Segment(start: 0, end: 1.5, text: "Раз."), Segment(start: 3661.25, end: 3662, text: "Два."),
    ])

    @Test func srt() {
        #expect(SubtitleWriter.render(transcript, as: .srt) == """
            1
            00:00:00,000 --> 00:00:01,500
            Раз.

            2
            01:01:01,250 --> 01:01:02,000
            Два.

            """)
    }

    @Test func otherFormats() {
        #expect(SubtitleWriter.render(transcript, as: .vtt).hasPrefix("WEBVTT\n\n00:00:00.000 --> 00:00:01.500\n"))
        #expect(SubtitleWriter.render(transcript, as: .text) == "Раз.\n\nДва.")
        #expect(SubtitleWriter.render(transcript, as: .timestamped) == "[0:00] Раз.\n[1:01:01] Два.\n")
        #expect(SubtitleWriter.render(Transcript(), as: .srt).isEmpty)
    }
}

@Suite struct FolderTests {
    let folder = FileManager.default.temporaryDirectory.appending(path: "talky-tests-\(UUID().uuidString)")

    @Test func vocabularyFindsTheProjectsNames() throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        for sub in [".git", "src/deep", "node_modules"] {
            try FileManager.default.createDirectory(at: folder.appending(path: sub), withIntermediateDirectories: true)
        }
        try "struct EngineSupervisor {}\nfn load_model() {}\nfn main() {}".write(
            to: folder.appending(path: "src/deep/engine_supervisor.rs"), atomically: true, encoding: .utf8)
        try "class HiddenThing {}".write(
            to: folder.appending(path: "node_modules/x.js"), atomically: true, encoding: .utf8)
        #expect(ProjectVocabulary.root(containing: folder.appending(path: "src/deep"))?.path == folder.standardizedFileURL.path)
        let terms = ProjectVocabulary.terms(in: folder)
        #expect(terms.first == "engine_supervisor")
        #expect(Set(terms) == ["engine_supervisor", "EngineSupervisor", "load_model"])
    }

    @Test func inboxOnlyAppends() throws {
        defer { try? FileManager.default.removeItem(at: folder) }
        var utc = Calendar(identifier: .gregorian)
        utc.timeZone = .gmt
        let date = Date(timeIntervalSince1970: 1_798_121_100)  // 2026-12-24 14:05 UTC
        let note = try Inbox.append("Первая", to: folder, at: date, calendar: utc)
        #expect(note.lastPathComponent == "2026-12-24.md")
        try "# Day\nno newline at end".write(to: note, atomically: true, encoding: .utf8)
        try Inbox.append("Вторая\nстрока", to: folder, at: date, calendar: utc)
        #expect(try String(contentsOf: note, encoding: .utf8) == "# Day\nno newline at end\n- 14:05 Вторая\n  строка\n")
    }
}
