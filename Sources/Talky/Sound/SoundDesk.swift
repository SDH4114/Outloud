import AppKit
import AVFoundation
import Observation
import SpeechCore
import SpeechEngine
import UniformTypeIdentifiers

/// The sound that is open: playing it, recording it, and every edit made to it.
/// The file it came from is never changed; edits end up in a new one when exported.
@Observable
final class SoundDesk {
    enum Phase: Equatable { case empty, opening(Double), recording, ready }

    struct Recording: Identifiable {
        let url: URL
        let date: Date
        let seconds: Double
        var id: URL { url }
        var name: String { url.deletingPathExtension().lastPathComponent }
        /// Whether the user named it: by itself a recording is called after its time.
        var isNamed: Bool { name.wholeMatch(of: /.+ \d{4}-\d\d-\d\d \d\d\.\d\d\.\d\d/) == nil }
    }

    private struct Moment {
        var edit: SoundEdit
        var selection: Range<Int>?
        var playhead: Int
    }

    private(set) var phase = Phase.empty
    /// What the sound is called: a file's name without its extension.
    private(set) var name = ""
    private(set) var edit = SoundEdit()
    /// Where playing starts, and where pasted and recorded sound goes.
    private(set) var playhead = 0
    private(set) var selection: Range<Int>?
    /// The frames on show.
    private(set) var visible: Range<Int> = 0..<1
    private(set) var isPlaying = false
    var loops = false { didSet { if loops != oldValue { goOn() } } }
    private(set) var speed = 1.0
    private(set) var recordings: [Recording] = []
    /// How far an export has come.
    private(set) var exporting: Double?
    /// A short word on what an edit did, shown for a moment.
    private(set) var notice: String?
    var showsHelp = false
    /// The last seconds of loudness while recording, newest last, and its length.
    private(set) var levels: [Float] = []
    private(set) var recorded = 0.0
    /// What the recording replaces, or the place it goes to; `nil` makes a new sound.
    private(set) var recordsInto: Range<Int>?

    private var undone: [Moment] = []
    private var done: [Moment] = []
    /// As opened, and as last exported.
    private var opened = SoundEdit()
    private var saved = SoundEdit()
    @ObservationIgnored private var original: URL?
    @ObservationIgnored private var clipboard: SoundEdit?
    /// The end of the selection that stays put while the other is moved.
    @ObservationIgnored private var anchor: Int?
    @ObservationIgnored private var opening: Task<Void, Never>?
    @ObservationIgnored private var recording: SoundRecording?
    @ObservationIgnored private var meter: Task<Void, Never>?
    @ObservationIgnored private var hideNotice: Task<Void, Never>?
    @ObservationIgnored private let player = SoundPlayer()
    @ObservationIgnored private unowned let app: AppModel

    static let speeds = [0.5, 0.75, 1, 1.25, 1.5, 2]
    private static var folder: URL { AppModel.folder.appending(path: "Recordings") }
    /// As close as it gets: 10 ms across the window.
    private static let closest = SoundSource.rate / 100

    init(app: AppModel) {
        self.app = app
        player.onEnd = { [weak self] in self?.playedToTheEnd() }
        player.onInterruption = { [weak self] in self?.goOn() }
    }

    var hasChanges: Bool { phase == .ready && edit != saved }
    var canUndo: Bool { !done.isEmpty }
    var canRedo: Bool { !undone.isEmpty }
    /// What volume and exports apply to: the selection, or everything.
    private var target: Range<Int> { selection ?? 0..<edit.count }

    func can(_ command: SoundCommand) -> Bool {
        switch command {
        case .open, .help: return phase != .recording
        case .record: return phase == .recording || phase == .empty || phase == .ready
        case .undo: return phase == .ready && canUndo
        case .redo: return phase == .ready && canRedo
        case .paste: return phase == .ready && clipboard != nil
        case .play where phase == .recording, .selectNone where phase == .recording: return true
        case .recordAtEnd, .addFile, .addFileAtEnd: return phase == .ready
        case .delete, .keep, .silence, .cut, .copy, .duplicate, .selectNone, .zoomToSelection: return phase == .ready && selection != nil
        case .export: return phase == .ready && edit.count > 0 && exporting == nil
        default: return phase == .ready && edit.count > 0
        }
    }

    /// Does what a key or button asks for. Returns whether it could.
    @discardableResult
    func perform(_ command: SoundCommand) -> Bool {
        guard can(command) else { return false }
        let second = SoundSource.rate
        switch command {
        case .play: if phase == .recording { finishRecording() } else { togglePlaying() }
        case .record: if phase == .recording { finishRecording() } else { record() }
        case .recordAtEnd: record(atEnd: true)
        case .addFile: pickAddition(atEnd: false)
        case .addFileAtEnd: pickAddition(atEnd: true)
        case .back: seek(playhead - second)
        case .forward: seek(playhead + second)
        case .backABit: seek(playhead - second / 10)
        case .forwardABit: seek(playhead + second / 10)
        case .toStart: seek(0)
        case .toEnd: seek(edit.count)
        case .loop: loops.toggle()
        case .slower: setSpeed(Self.speeds.last { $0 < speed } ?? speed)
        case .faster: setSpeed(Self.speeds.first { $0 > speed } ?? speed)
        case .selectAll: select(0..<edit.count)
        case .selectNone: if phase == .recording { cancelRecording() } else { select(nil) }
        case .selectFrom: select(playhead, max(selection?.upperBound ?? edit.count, playhead))
        case .selectTo: select(min(selection?.lowerBound ?? 0, playhead), playhead)
        case .extendBack: extend(by: -second)
        case .extendForward: extend(by: second)
        case .delete: remove()
        case .keep:
            guard let selection else { break }
            change(edit.copy(selection), select: nil, playhead: 0)
        case .silence:
            guard let selection else { break }
            change(edit.silencing(selection), select: selection)
        case .cut:
            copy()
            remove()
        case .copy: copy()
        case .paste:
            // In place of the selection, or at the playhead if that has been moved out of it.
            let place = selection.flatMap { $0.contains(playhead) ? $0 : nil } ?? playhead..<playhead
            clipboard.map { insert($0, at: place) }
        case .duplicate:
            guard let selection else { break }
            let end = selection.upperBound
            change(edit.replacing(end..<end, with: edit.copy(selection)), select: end..<end + selection.count, playhead: end)
        case .fadeIn: fade(in: true)
        case .fadeOut: fade(in: false)
        case .louder: amplify(by: SoundEdit.gain(decibels: 2))
        case .quieter: amplify(by: SoundEdit.gain(decibels: -2))
        case .normalise: amplify(by: edit.gainToNormalise(target))
        case .shortenPauses: shortenPauses()
        case .undo: travel(from: &done, to: &undone)
        case .redo: travel(from: &undone, to: &done)
        case .zoomIn: zoom(by: 0.5, around: zoomCentre)
        case .zoomOut: zoom(by: 2, around: zoomCentre)
        case .zoomToSelection:
            guard let selection else { break }
            show(selection.lowerBound - selection.count / 20..<selection.upperBound + selection.count / 20)
        case .zoomToFit: show(0..<edit.count)
        case .open: pick()
        case .export: Task { _ = await export() }
        case .transcribe: transcribe()
        case .help: showsHelp.toggle()
        }
        return true
    }

    // MARK: - Opening

    func pick() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = RootView.media
        Task { if await Self.ask(panel) == .OK, let url = panel.url { open(url) } }
    }

    /// Opens a file and, unless told otherwise, plays it at once.
    func open(_ url: URL, plays: Bool = true) {
        guard phase != .recording else { return }
        Task {
            guard await settle() else { return }
            load(url) { sound in
                self.start(SoundEdit(sound), name: url.deletingPathExtension().lastPathComponent, from: url)
                if plays { self.play() }
            }
        }
    }

    private func pickAddition(atEnd: Bool) {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = RootView.media
        panel.message = atEnd ? String(localized: "It’s added at the end.") : String(localized: "It’s added at the playhead, \(SoundClock.text(playhead)).")
        Task { if await Self.ask(panel) == .OK, let url = panel.url { add(url, atEnd: atEnd) } }
    }

    /// Joins another file to the sound.
    func add(_ url: URL, atEnd: Bool) {
        guard phase == .ready else { return }
        pause()
        let place = atEnd ? edit.count : playhead
        load(url) { self.insert(SoundEdit($0), at: place..<place) }
    }

    private func load(_ url: URL, _ then: @escaping (SoundSource) -> Void) {
        pause()
        opening?.cancel()
        let before: Phase = phase == .empty || edit.count == 0 && original == nil ? .empty : .ready
        phase = .opening(0)
        opening = Task {
            do {
                let sound = try await MediaDecoder.sound(from: url) { share in
                    let share = (share * 50).rounded(.down) / 50
                    Task { @MainActor in
                        if case .opening(let old) = self.phase, old < share { self.phase = .opening(share) }
                    }
                }
                guard !Task.isCancelled else { return }
                phase = .ready
                then(sound)
            } catch {
                guard !Task.isCancelled else { return }
                phase = before
                app.alert = error.localizedDescription
            }
        }
    }

    func cancelOpening() {
        opening?.cancel()
        phase = original == nil ? .empty : .ready
    }

    private func start(_ new: SoundEdit, name: String, from url: URL) {
        edit = new
        opened = new
        saved = new
        self.name = name
        original = url
        done = []
        undone = []
        selection = nil
        playhead = 0
        visible = 0..<max(1, new.count)
    }

    /// Back to the start page.
    func close() {
        Task {
            guard await settle() else { return }
            forget()
        }
    }

    func forget() {
        pause()
        opening?.cancel()
        recording?.stop()
        recording = nil
        edit = SoundEdit()
        saved = edit
        original = nil
        done = []
        undone = []
        selection = nil
        phase = .empty
        findRecordings()
    }

    /// Asks what to do with changes that would be lost. Returns whether to go on.
    func settle() async -> Bool {
        guard hasChanges else { return true }
        let alert = NSAlert()
        alert.messageText = String(localized: "Export the changes to “\(name)”?")
        alert.informativeText = String(localized: "The original file stays as it was. Changes that aren’t exported are lost.")
        alert.addButton(withTitle: String(localized: "Export…"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.addButton(withTitle: String(localized: "Don’t Export")).hasDestructiveAction = true
        let answer = if let window = AppDelegate.window { await alert.beginSheetModal(for: window) } else { alert.runModal() }
        switch answer {
        case .alertFirstButtonReturn: return await export()
        case .alertThirdButtonReturn: return true
        default: return false
        }
    }

    static func ask(_ panel: NSSavePanel) async -> NSApplication.ModalResponse {
        if let window = AppDelegate.window { await panel.beginSheetModal(for: window) } else { await panel.begin() }
    }

    // MARK: - Playing

    func togglePlaying() { if isPlaying { pause() } else { play() } }

    func play() {
        guard phase == .ready, edit.count > 0, !app.dictation.isBusy else { return }
        // From outside the selection it plays on to the end.
        var range = 0..<edit.count
        if let selection, selection.contains(playhead) { range = selection }
        if playhead >= range.upperBound { playhead = range.lowerBound }
        do {
            player.speed = speed
            try player.play(edit, from: playhead, in: range, loops: loops)
            isPlaying = true
        } catch {
            app.alert = String(localized: "The sound can’t be played: \(error.localizedDescription)")
        }
    }

    func pause() {
        guard isPlaying else { return }
        player.stop()
        playhead = min(player.position, edit.count)
        isPlaying = false
    }

    /// Starts again from the same place after something changed.
    func goOn() {
        guard isPlaying else { return }
        pause()
        play()
    }

    private func playedToTheEnd() {
        isPlaying = false
        playhead = selection.map { $0.contains(max(0, player.position - 1)) ? $0.lowerBound : edit.count } ?? edit.count
    }

    /// Called for every frame on screen while playing.
    func tick(follows: Bool) {
        guard isPlaying else { return }
        playhead = min(player.position, edit.count)
        if follows, !visible.contains(playhead), playhead < edit.count { reveal(playhead, near: 0.05) }
    }

    func seek(_ frame: Int, keepsSelection: Bool = true) {
        let wasPlaying = isPlaying
        if wasPlaying { pause() }
        playhead = min(max(0, frame), edit.count)
        if !keepsSelection { selection = nil }
        reveal(playhead)
        if wasPlaying, playhead < edit.count { play() }
    }

    func setSpeed(_ new: Double) {
        speed = new
        player.speed = new
    }

    // MARK: - Selecting

    /// Selects what lies between two places, whichever comes first.
    func select(_ a: Int, _ b: Int) {
        let from = min(max(0, min(a, b)), edit.count), to = min(max(0, max(a, b)), edit.count)
        select(from < to ? from..<to : nil)
    }

    func select(_ range: Range<Int>?) {
        selection = range
        if let range, !isPlaying, !range.contains(playhead) { playhead = range.lowerBound }
    }

    func selectPhrase(at frame: Int) { select(edit.phrase(at: min(max(0, frame), max(0, edit.count - 1)))) }

    private func extend(by frames: Int) {
        // The end nearer to where the last press left off moves; the other stays.
        let fixed: Int, moving: Int
        if let selection, let anchor, anchor == selection.lowerBound || anchor == selection.upperBound {
            fixed = anchor
            moving = anchor == selection.lowerBound ? selection.upperBound : selection.lowerBound
        } else if let selection {
            fixed = frames > 0 ? selection.lowerBound : selection.upperBound
            moving = frames > 0 ? selection.upperBound : selection.lowerBound
        } else {
            fixed = playhead
            moving = playhead
        }
        let end = min(max(0, moving + frames), edit.count)
        anchor = fixed
        select(fixed, end)
        reveal(end)
    }

    // MARK: - Editing

    private func change(_ new: SoundEdit, select: Range<Int>?, playhead place: Int? = nil) {
        guard new != edit else { return }
        let wasPlaying = isPlaying
        pause()
        done.append(Moment(edit: edit, selection: selection, playhead: playhead))
        undone = []
        set(Moment(edit: new, selection: select, playhead: place ?? playhead))
        if wasPlaying { play() }
    }

    private func set(_ moment: Moment) {
        notice = nil
        let showedAll = visible.count >= edit.count
        edit = moment.edit
        selection = moment.selection
        playhead = min(moment.playhead, edit.count)
        show(showedAll ? 0..<edit.count : visible)
        reveal(playhead)
    }

    private func travel(from: inout [Moment], to: inout [Moment]) {
        guard let moment = from.popLast() else { return }
        pause()
        to.append(Moment(edit: edit, selection: selection, playhead: playhead))
        set(moment)
    }

    private func remove() {
        guard let selection else { return }
        change(edit.replacing(selection), select: nil, playhead: selection.lowerBound)
    }

    private func copy() {
        guard let selection else { return }
        clipboard = edit.copy(selection)
        say(String(localized: "Copied \(SoundClock.text(selection.count))"))
    }

    /// Puts sound in place of `place` and selects it, ready to be heard.
    private func insert(_ new: SoundEdit, at place: Range<Int>) {
        pause()
        change(edit.replacing(place, with: new), select: place.lowerBound..<place.lowerBound + new.count, playhead: place.lowerBound)
    }

    private func fade(in rises: Bool) {
        // With nothing selected, the first or last second: what a fade is mostly wanted for.
        let length = min(SoundSource.rate, edit.count)
        let range = selection ?? (rises ? 0..<length : edit.count - length..<edit.count)
        change(edit.fading(range, in: rises), select: selection)
    }

    private func amplify(by gain: Float) {
        guard abs(gain - 1) > 0.01 else { return say(String(localized: "The volume is right already")) }
        change(edit.amplifying(target, by: gain), select: selection)
        let decibels = 20 * log10(gain)
        say((decibels > 0 ? "+" : "−") + abs(decibels).formatted(.number.precision(.fractionLength(0...1))) + " " + String(localized: "dB"))
    }

    private func shortenPauses() {
        let old = edit
        let range = target
        let selected = selection != nil
        Task {
            let short = await Task.detached { old.copy(range).shorteningPauses() }.value
            // Something else may have been changed meanwhile.
            guard edit == old else { return }
            let saved = range.count - short.count
            guard saved > 0 else { return say(String(localized: "No long pauses here")) }
            change(old.replacing(range, with: short), select: selected ? range.lowerBound..<range.lowerBound + short.count : nil)
            say(String(localized: "\(SoundClock.text(saved)) of pauses cut"))
        }
    }

    private func say(_ text: String) {
        notice = text
        hideNotice?.cancel()
        hideNotice = Task {
            try? await Task.sleep(for: .seconds(2))
            if !Task.isCancelled { notice = nil }
        }
    }

    // MARK: - Looking

    private var zoomCentre: Int { visible.contains(playhead) ? playhead : (visible.lowerBound + visible.upperBound) / 2 }

    func show(_ range: Range<Int>) {
        let all = max(1, edit.count)
        let length = min(max(range.count, Self.closest), all)
        let from = min(max(0, range.lowerBound), all - length)
        visible = from..<from + length
    }

    func scroll(by frames: Int) { show(visible.lowerBound + frames..<visible.upperBound + frames) }

    /// `frame` stays where it is on screen.
    func zoom(by factor: Double, around frame: Int) {
        let share = Double(frame - visible.lowerBound) / Double(visible.count)
        let length = max(Double(Self.closest), min(Double(visible.count) * factor, Double(max(1, edit.count))))
        let from = frame - Int(share * length)
        show(from..<from + Int(length))
    }

    private func reveal(_ frame: Int, near share: Double = 0.5) {
        guard !visible.contains(frame), frame != visible.upperBound else { return }
        let from = frame - Int(Double(visible.count) * share)
        show(from..<from + visible.count)
    }

    // MARK: - Recording

    /// Records over the selection, or adds at the playhead or the end.
    func record(atEnd: Bool = false) {
        guard phase == .empty || phase == .ready else { return }
        guard canRecord else { return app.askForMicrophone() }
        pause()
        let place = atEnd ? edit.count..<edit.count : selection ?? playhead..<playhead
        recordsInto = phase == .empty ? nil : place
        do {
            recording = try SoundRecording(in: Self.folder, microphone: app.preferences.microphone)
        } catch {
            app.alert = error.localizedDescription
            return
        }
        phase = .recording
        levels = []
        recorded = 0
        meter = Task {
            while !Task.isCancelled, let recording {
                recorded = recording.seconds
                levels.append(max(0, min(1, (recording.decibels + 60) / 55)))
                if levels.count > 600 { levels.removeFirst(200) }
                try? await Task.sleep(for: .milliseconds(50))
            }
        }
    }

    private var canRecord: Bool {
        #if TRIAL
            if ProcessInfo.processInfo.environment["TALKY_FAKE_MIC"] != nil { return true }
        #endif
        return app.canHear
    }

    func finishRecording() {
        guard let recording else { return }
        self.recording = nil
        meter?.cancel()
        Task {
            do {
                try await recording.finish()
            } catch {
                app.alert = String(localized: "The recording couldn’t be saved: \(error.localizedDescription)")
            }
            findRecordings()
            let place = recordsInto
            phase = place == nil ? .empty : .ready
            guard recording.seconds > 0 else { return }
            load(recording.url) { sound in
                guard let place else {
                    self.start(SoundEdit(sound), name: recording.url.deletingPathExtension().lastPathComponent, from: recording.url)
                    return
                }
                self.insert(SoundEdit(sound), at: place)
            }
        }
    }

    /// Leaves everything as it was. The failed take goes to the Trash.
    func cancelRecording() {
        guard let recording else { return }
        self.recording = nil
        meter?.cancel()
        recording.stop()
        try? FileManager.default.trashItem(at: recording.url, resultingItemURL: nil)
        phase = recordsInto == nil ? .empty : .ready
        findRecordings()
    }

    func findRecordings() {
        let files = (try? FileManager.default.contentsOfDirectory(at: Self.folder, includingPropertiesForKeys: [.creationDateKey])) ?? []
        recordings = files.filter { $0.pathExtension == "wav" }.compactMap { url in
            guard let file = try? AVAudioFile(forReading: url), file.length > 0 else { return nil }
            let date = (try? url.resourceValues(forKeys: [.creationDateKey]))?.creationDate ?? .distantPast
            return Recording(url: url, date: date, seconds: Double(file.length) / file.processingFormat.sampleRate)
        }.sorted { $0.date > $1.date }
    }

    /// The recording that is open, if it's one of the user's own.
    var openRecording: Recording? {
        phase == .ready ? recordings.first { $0.name == name && $0.url.lastPathComponent == original?.lastPathComponent } : nil
    }

    func rename(_ recording: Recording, to text: String) {
        guard let name = FileName.clean(text), name != recording.name else { return }
        let target = recording.url.deletingLastPathComponent().appending(path: name + ".wav")
        // Changing only the case finds the file itself.
        let isTaken = recordings.contains { $0.id != recording.id && $0.name.localizedCaseInsensitiveCompare(name) == .orderedSame }
        do {
            guard !isTaken else { return app.alert = String(localized: "There’s already a recording called “\(name)”.") }
            try FileManager.default.moveItem(at: recording.url, to: target)
            if original == recording.url { (original, self.name) = (target, name) }
        } catch {
            app.alert = error.localizedDescription
        }
        findRecordings()
    }

    func trash(_ recording: Recording) {
        do {
            try FileManager.default.trashItem(at: recording.url, resultingItemURL: nil)
        } catch {
            app.alert = error.localizedDescription
        }
        findRecordings()
    }

    // MARK: - Getting it out

    /// Asks where to, then saves the selection or everything. Returns whether it was saved.
    func export() async -> Bool {
        let panel = NSSavePanel()
        let formats = SoundFormat.available
        panel.allowedContentTypes = formats.compactMap { UTType(filenameExtension: $0.rawValue) }
        panel.showsContentTypes = true
        panel.nameFieldStringValue = String(localized: "\(name) edited")
        panel.message = selection == nil ? "" : String(localized: "Only the selection is exported.")
        guard await Self.ask(panel) == .OK, let url = panel.url else { return false }
        return await export(to: url)
    }

    @discardableResult
    func export(to url: URL) async -> Bool {
        let format = SoundFormat(rawValue: url.pathExtension.lowercased()) ?? .m4a
        let edit = edit, isAll = selection == nil
        exporting = 0
        defer { exporting = nil }
        do {
            try await SoundWriter.write(edit.copy(target), to: url, as: format) { share in
                let share = (share * 50).rounded(.down) / 50
                Task { @MainActor in if let old = self.exporting, old < share { self.exporting = share } }
            }
            if isAll { saved = edit }
            say(String(localized: "Saved as \(url.lastPathComponent)"))
            return true
        } catch {
            app.alert = String(localized: "The file couldn’t be saved: \(error.localizedDescription)")
            return false
        }
    }

    /// Hands the sound to the transcriber: the file itself if nothing was changed or selected.
    private func transcribe() {
        pause()
        if selection == nil, edit == opened, let original {
            app.files.add([original])
            return app.show(.files)
        }
        let part = edit.copy(target)
        let folder = URL.temporaryDirectory.appending(path: "talky-text-\(UUID().uuidString)")
        let url = folder.appending(path: name + ".wav")
        Task {
            do {
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                try await SoundWriter.write(part, to: url, as: .wav)
                app.files.add([url], temporary: true)
                app.show(.files)
            } catch {
                app.alert = error.localizedDescription
            }
        }
    }
}
