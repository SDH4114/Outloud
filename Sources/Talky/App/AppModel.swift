import AppKit
import AVFoundation
import SpeechCore
import SpeechEngine
import Observation
import os

/// Timings, never what was said: log show --predicate 'subsystem == "com.amikolabs.talky"' --info
enum Log {
    static let timing = Logger(subsystem: "com.amikolabs.talky", category: "timing")
}

/// Ties the parts together and owns what they share.
@Observable
final class AppModel {
    enum ModelState: Equatable { case unknown, missing, downloading(Double), ready(URL), failed(String) }

    var preferences: Preferences {
        didSet {
            guard preferences != oldValue else { return }
            preferences.save()
            if [preferences.dictate, preferences.inbox, preferences.edit, preferences.cancel]
                != [oldValue.dictate, oldValue.inbox, oldValue.edit, oldValue.cancel] || preferences.pressMode != oldValue.pressMode
            {
                registerShortcuts()
            }
            if preferences.theme != oldValue.theme { applyTheme() }
            if preferences.unloadsAfter != oldValue.unloadsAfter { engineIsIdle() }
            if preferences.model != oldValue.model { Task { await warmUp() } }
        }
    }
    private(set) var history: History { didSet { spoken = LanguageUse.of(history.entries) } }
    /// The languages dictated so far, the most used first.
    private(set) var spoken: [LanguageUse] = []
    private var states: [String: ModelState] = [:]
    /// Whisper models other tools left in the Hugging Face cache.
    private var found: [Preferences.OwnModel] = []
    /// The model to switch to once it's downloaded.
    private(set) var wanted: String?
    private(set) var takenShortcuts: Set<ShortcutCenter.Purpose> = []
    private(set) var canType = AXIsProcessTrusted()
    private(set) var canHear = AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
    /// Something the user should know that has no better place.
    var alert: String?
    /// What the main window shows, and the transcript open in it.
    var place: RootView.Place? = .all
    var open: HistoryEntry.ID?

    private(set) var dictation: Dictation!
    private(set) var files: FileQueue!
    private(set) var sound: SoundDesk!
    @ObservationIgnored let engine = WhisperEngine()
    @ObservationIgnored let typist = Typist()
    @ObservationIgnored let projectWords = ProjectWords()
    @ObservationIgnored private let shortcuts = ShortcutCenter()
    @ObservationIgnored private var overlay: OverlayPanel?
    @ObservationIgnored private var unload: Task<Void, Never>?
    @ObservationIgnored private var downloads: [String: Task<Void, Never>] = [:]

    static let folder: URL = {
        #if TRIAL
            if let name = Trial.name { return URL.temporaryDirectory.appending(path: name) }
        #endif
        return URL.applicationSupportDirectory.appending(path: "Talky")
    }()

    /// Opens the main window; set as soon as there is a view to ask.
    @ObservationIgnored var openMain: () -> Void = {}

    init() {
        Preferences.moveIn(to: Self.folder)
        let preferences = Preferences.load()
        self.preferences = preferences
        history = History(url: Self.folder.appending(path: "history.json"))
        spoken = LanguageUse.of(history.entries)
        dictation = Dictation(app: self)
        files = FileQueue(app: self)
        sound = SoundDesk(app: self)
    }

    func launch() {
        Log.timing.info("Launched")
        overlay = OverlayPanel(app: self)
        shortcuts.onAction = { [weak self] in self?.act($0, $1) }
        shortcuts.onHandsFree = { [weak self] in self?.dictation.handsFree() }
        shortcuts.onEscape = { [weak self] in self?.dictation.discard() }
        registerShortcuts()
        applyTheme()
        if let project = preferences.project { _ = projectWords.words(for: project) }
        Task { await findModels() }
        Task { await watchPermissions() }
        #if TRIAL
            Trial.listen(self)
        #endif
    }

    private func registerShortcuts() {
        var chosen: [ShortcutCenter.Purpose: Shortcut] = [:]
        chosen[.dictate] = preferences.dictate
        chosen[.inbox] = preferences.inbox
        chosen[.edit] = preferences.edit
        takenShortcuts = shortcuts.register(chosen, cancel: preferences.cancel, mode: preferences.pressMode)
    }

    func act(_ purpose: ShortcutCenter.Purpose, _ action: PressLogic.Action) {
        // The inbox does nothing until it has a folder: its key may be one the user types with.
        if purpose == .inbox, preferences.inboxFolder == nil { return }
        switch action {
        case .start:
            // Started from a button: the shortcut finishes it.
            guard !dictation.isBusy else {
                shortcuts.reset()
                return dictation.finish()
            }
            sound.pause()
            dictation.start(purpose)
            overlay?.show()
            if dictation.phase == .listening { shortcuts.catchEscape(true) }
        case .finish where dictation.purpose == purpose: dictation.finish()
        case .discard where dictation.purpose == purpose: dictation.discard()
        default: break
        }
    }

    /// Starts or finishes from a button.
    func toggleDictation(_ purpose: ShortcutCenter.Purpose = .dictate) {
        if dictation.phase == .listening { dictation.finish() } else {
            act(purpose, .start)
            dictation.handsFree()
        }
    }

    func dictationEnded() {
        shortcuts.catchEscape(false)
        shortcuts.reset()
        engineIsIdle()
    }

    /// Why a recording for `purpose` can't start, if it can't.
    func problem(with purpose: ShortcutCenter.Purpose) -> String? {
        switch model {
        case .ready: break
        case .downloading(let share): return String(localized: "The speech model is \(Int(share * 100))% downloaded")
        default: return String(localized: "Download a speech model first")
        }
        #if TRIAL
            if ProcessInfo.processInfo.environment["TALKY_FAKE_MIC"] != nil { return nil }
        #endif
        if !canHear { return String(localized: "Allow the microphone in System Settings") }
        if purpose == .edit, preferences.assistant == .off { return String(localized: "Choose an assistant in Settings to edit by voice") }
        return nil
    }

    func addWord(_ text: String) {
        let word = text.trimmingCharacters(in: .whitespaces)
        if !word.isEmpty, !preferences.words.contains(word) { preferences.words.append(word) }
    }

    // MARK: - History

    /// Languages this person can be expected to speak: those dictated before, the Mac's own, and English.
    var familiarLanguages: [String] {
        let own = Locale.preferredLanguages.compactMap { Locale(identifier: $0).language.languageCode?.identifier }
        return Array(Set(spoken.map(\.code) + own + ["en"]))
    }

    func record(_ entry: HistoryEntry) { attempt { try history.add(entry) } }
    func delete(_ ids: Set<UUID>) { attempt { try history.remove(ids) } }

    private func attempt(_ change: () throws -> Void) {
        do { try change() } catch { alert = String(localized: "History couldn’t be saved: \(error.localizedDescription)") }
    }

    // MARK: - Speech model

    /// Where the chosen model stands.
    var model: ModelState { state(of: preferences.model) }

    func state(of id: String) -> ModelState { states[id] ?? .unknown }

    /// Everything on offer: the catalogue, and the user's own.
    var models: [SpeechModel] {
        SpeechModel.all + (preferences.ownModels + found).map { own in
            SpeechModel(
                id: own.id, name: own.name,
                detail: own.id.hasPrefix("/") ? (own.id as NSString).abbreviatingWithTildeInPath : own.id, megabytes: own.megabytes)
        }
    }

    var chosenModel: SpeechModel? { models.first { $0.id == preferences.model } }

    func findModels() async {
        let known = Set(SpeechModel.all.map(\.id) + preferences.ownModels.map(\.id))
        found = await Task.detached { ModelStore.others(besides: known) }.value
            .map { .init(id: $0.id, name: $0.id.split(separator: "/").last.map(String.init) ?? $0.id, megabytes: $0.megabytes) }
        // The chosen model first: dictation may be waiting for it.
        for id in [preferences.model] + models.map(\.id) where downloads[id] == nil {
            states[id] = await ModelStore.local(id).map(ModelState.ready) ?? .missing
        }
        // One that is no longer offered, or whose folder is gone.
        if chosenModel == nil || preferences.model.hasPrefix("/") && model == .missing { preferences.model = SpeechModel.standard.id }
        await warmUp()
    }

    /// Takes a folder with a model in it, and switches to it.
    func addModel(folder: URL) {
        let id = folder.standardizedFileURL.path(percentEncoded: false).trimmingSuffix("/")
        attemptToAdd(id, name: folder.lastPathComponent) { try ModelStore.inspect(folder) }
    }

    /// Takes a Hugging Face repository, as `name/model` or its address, downloads it and switches to it.
    func addModel(repository text: String) {
        let id = text.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacing(/^(https?:\/\/)?(www\.)?huggingface\.co\//, with: "")
            .split(separator: "/").prefix(2).joined(separator: "/")
        attemptToAdd(id, name: id.split(separator: "/").last.map(String.init) ?? id) { try await ModelStore.inspect(repository: id) }
    }

    private(set) var isAddingModel = false

    private func attemptToAdd(_ id: String, name: String, _ inspect: @escaping () async throws -> Int) {
        if models.contains(where: { $0.id == id }) { return use(id) }
        isAddingModel = true
        Task {
            do {
                let megabytes = try await inspect()
                preferences.ownModels.append(.init(id: id, name: name, megabytes: megabytes))
                if let folder = await ModelStore.local(id) { states[id] = .ready(folder) }
                use(id)
            } catch {
                alert = error.localizedDescription
            }
            isAddingModel = false
        }
    }

    /// Loads the model ahead of the first dictation. The very first time, macOS compiles the
    /// GPU code for it, which takes longer than most dictations last.
    private func warmUp() async {
        if await loadEngine() { engineIsIdle() }
    }

    /// Switches to a model, downloading it first if need be. The current one works until then.
    func use(_ id: String) {
        switch state(of: id) {
        case .ready:
            wanted = nil
            preferences.model = id
        case .downloading: wanted = id
        default:
            wanted = id
            download(id)
        }
    }

    func download(_ id: String) {
        states[id] = .downloading(0)
        downloads[id] = Task {
            do {
                let folder = try await ModelStore.download(id) { share in
                    // Reported many times a second; only whole percents show.
                    let share = ModelState.downloading((share * 100).rounded(.down) / 100)
                    if case .downloading = self.state(of: id), self.states[id] != share { self.states[id] = share }
                }
                try Task.checkCancellation()
                states[id] = .ready(folder)
                if preferences.model == id {
                    await warmUp()
                } else if wanted == id {
                    use(id)
                }
                downloads[id] = nil
            } catch {
                // Cancelled ones were tidied up already, and may have been started again since.
                guard !Task.isCancelled else { return }
                downloads[id] = nil
                states[id] = .failed(error.localizedDescription)
            }
        }
    }

    func cancelDownload(_ id: String) {
        downloads.removeValue(forKey: id)?.cancel()
        states[id] = .missing
        if wanted == id { wanted = nil }
    }

    func deleteModel(_ id: String) {
        guard id != preferences.model else { return }
        do {
            try ModelStore.delete(id)
            states[id] = .missing
            preferences.ownModels.removeAll { $0.id == id }
            found.removeAll { $0.id == id }
        } catch {
            alert = String(localized: "The model couldn’t be deleted: \(error.localizedDescription)")
        }
    }

    /// Makes sure the chosen model is in memory. It takes about half a second, during which the
    /// user is already talking.
    func loadEngine() async -> Bool {
        guard case .ready(let folder) = model else { return false }
        do {
            let start = ContinuousClock.now
            let wasLoaded = await engine.loadedModel == folder
            try await engine.load(folder)
            if !wasLoaded { Log.timing.info("Model loaded in \((ContinuousClock.now - start).description, privacy: .public)") }
            return true
        } catch {
            states[preferences.model] = .failed(error.localizedDescription)
            return false
        }
    }

    func engineIsNeeded() { unload?.cancel() }

    /// Gives the memory back after a few minutes without use.
    func engineIsIdle() {
        unload?.cancel()
        guard !dictation.isBusy, !files.isRunning, let minutes = preferences.unloadsAfter else { return }
        unload = Task {
            try? await Task.sleep(for: .seconds(minutes * 60))
            if !Task.isCancelled, !dictation.isBusy, !files.isRunning { await engine.unload() }
        }
    }

    // MARK: - Window

    /// Nobody asked for the window: only once everything is set up, though.
    var startsInBackground: Bool { preferences.startsHidden && preferences.finishedSetup }

    /// Shows a page of the main window, opening it if it's closed.
    func show(_ page: RootView.Place? = nil) {
        if let page {
            place = page
            open = nil
        }
        NSApp.setActivationPolicy(.regular)
        openMain()
        NSApp.activate()
    }

    private func applyTheme() {
        NSApp.appearance = switch preferences.theme {
        case .system: nil
        case .light: NSAppearance(named: .aqua)
        case .dark: NSAppearance(named: .darkAqua)
        }
    }

    private func original(of entry: HistoryEntry) -> URL? {
        if let file = entry.file { return file }
        alert = String(localized: "“\(entry.source ?? "")” can’t be found. It may have been deleted, or its disk isn’t connected.")
        return nil
    }

    func editOriginal(of entry: HistoryEntry) {
        guard let file = original(of: entry) else { return }
        show(.sound)
        sound.open(file)
    }

    /// Finds an original file in the Finder, or plays it.
    func openOriginal(of entry: HistoryEntry, play: Bool = false) {
        guard let file = original(of: entry) else { return }
        if play { NSWorkspace.shared.open(file) } else { NSWorkspace.shared.activateFileViewerSelecting([file]) }
    }

    // MARK: - Permissions

    /// macOS doesn't announce changes to these, so look now and then while one is missing.
    private func watchPermissions() async {
        while !(canType && canHear) {
            try? await Task.sleep(for: .seconds(1))
            canHear = AVCaptureDevice.authorizationStatus(for: .audio) == .authorized
            if AXIsProcessTrusted(), !canType {
                canType = true
                shortcuts.watchModifiers()
            }
        }
    }

    func askForMicrophone() {
        if AVCaptureDevice.authorizationStatus(for: .audio) == .notDetermined {
            Task { canHear = await AVCaptureDevice.requestAccess(for: .audio) }
        } else {
            openSettings("Privacy_Microphone")
        }
    }

    func askForAccessibility() {
        #if TRIAL
            if Trial.name != nil { return }
        #endif
        let prompt = "AXTrustedCheckOptionPrompt" as CFString
        if !AXIsProcessTrustedWithOptions([prompt: true] as CFDictionary) { openSettings("Privacy_Accessibility") }
    }

    private func openSettings(_ pane: String) {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)")!)
    }
}

extension String {
    func trimmingSuffix(_ suffix: String) -> String { count > 1 && hasSuffix(suffix) ? String(dropLast(suffix.count)) : self }
}
