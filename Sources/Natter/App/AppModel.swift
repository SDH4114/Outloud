import AppKit
import AVFoundation
import NatterCore
import NatterEngine
import Observation
import os

/// Timings, never what was said: log show --predicate 'subsystem == "com.amikolabs.natter"' --info
enum Log {
    static let timing = Logger(subsystem: "com.amikolabs.natter", category: "timing")
}

/// Ties the parts together and owns what they share.
@Observable
final class AppModel {
    enum ModelState: Equatable { case unknown, missing, downloading(Double), ready(URL), failed(String) }

    var preferences: Preferences {
        didSet {
            guard preferences != oldValue else { return }
            preferences.save()
            if [preferences.dictate, preferences.inbox, preferences.edit] != [oldValue.dictate, oldValue.inbox, oldValue.edit] {
                registerShortcuts()
            }
            if preferences.model != oldValue.model { Task { await findModel() } }
        }
    }
    private(set) var history: History
    private(set) var model = ModelState.unknown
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
    @ObservationIgnored let engine = WhisperEngine()
    @ObservationIgnored let paster = Paster()
    @ObservationIgnored let projectWords = ProjectWords()
    @ObservationIgnored private let shortcuts = ShortcutCenter()
    @ObservationIgnored private var overlay: OverlayPanel?
    @ObservationIgnored private var unload: Task<Void, Never>?
    @ObservationIgnored private var download: Task<Void, Never>?

    static let folder: URL = {
        #if TRIAL
            if let name = Trial.name { return URL.temporaryDirectory.appending(path: name) }
        #endif
        return URL.applicationSupportDirectory.appending(path: "Natter")
    }()

    init(preferences: Preferences = .load(), historyURL: URL = AppModel.folder.appending(path: "history.json")) {
        self.preferences = preferences
        history = History(url: historyURL)
        dictation = Dictation(app: self)
        files = FileQueue(app: self)
    }

    func launch() {
        Log.timing.info("Launched")
        overlay = OverlayPanel(app: self)
        shortcuts.onAction = { [weak self] in self?.act($0, $1) }
        shortcuts.onHandsFree = { [weak self] in self?.dictation.handsFree() }
        shortcuts.onEscape = { [weak self] in self?.dictation.discard() }
        registerShortcuts()
        if let project = preferences.project { _ = projectWords.words(for: project) }
        Task { await findModel() }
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
        takenShortcuts = shortcuts.register(chosen)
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

    func playStart() {
        guard preferences.playsSounds, let sound = NSSound(named: "Tink") else { return }
        sound.volume = 0.25
        sound.play()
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
        case .downloading(let share): return "The speech model is \(Int(share * 100))% downloaded"
        default: return "Download a speech model first"
        }
        #if TRIAL
            if ProcessInfo.processInfo.environment["NATTER_FAKE_MIC"] != nil { return nil }
        #endif
        if !canHear { return "Allow the microphone in System Settings" }
        if purpose == .edit, preferences.assistant == .off { return "Choose an assistant in Settings to edit by voice" }
        return nil
    }

    // MARK: - History

    /// The language last dictated, from a phrase long enough to be sure of it.
    var recentLanguage: String? {
        history.entries.first { $0.kind != .file && $0.duration >= 3 && $0.transcript.language != nil }?.transcript.language
    }

    func record(_ entry: HistoryEntry) { attempt { try history.add(entry) } }
    func delete(_ ids: Set<UUID>) { attempt { try history.remove(ids) } }

    private func attempt(_ change: () throws -> Void) {
        do { try change() } catch { alert = "History couldn’t be saved: \(error.localizedDescription)" }
    }

    // MARK: - Speech model

    private func findModel() async {
        let id = preferences.model
        let found = await ModelStore.local(id)
        guard id == preferences.model else { return }
        if case .downloading = model, found == nil { return }
        model = found.map(ModelState.ready) ?? .missing
        await warmUp()
    }

    /// Loads the model ahead of the first dictation. The very first time, macOS compiles the
    /// GPU code for it, which takes longer than most dictations last.
    private func warmUp() async {
        if await loadEngine() { engineIsIdle() }
    }

    func downloadModel() {
        download?.cancel()
        let id = preferences.model
        model = .downloading(0)
        download = Task {
            do {
                let folder = try await ModelStore.download(id) { [weak self] share in
                    // Reported many times a second; only whole percents show.
                    let share = (share * 100).rounded(.down) / 100
                    if self?.preferences.model == id, self?.model != .downloading(share) { self?.model = .downloading(share) }
                }
                if preferences.model == id {
                    model = .ready(folder)
                    await warmUp()
                }
            } catch is CancellationError {
            } catch {
                if preferences.model == id { model = .failed(error.localizedDescription) }
            }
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
            model = .failed(error.localizedDescription)
            return false
        }
    }

    func engineIsNeeded() { unload?.cancel() }

    /// Gives the memory back after a few minutes without use.
    func engineIsIdle() {
        unload?.cancel()
        guard !dictation.isBusy, !files.isRunning else { return }
        unload = Task {
            try? await Task.sleep(for: .seconds(300))
            if !Task.isCancelled, !dictation.isBusy, !files.isRunning { await engine.unload() }
        }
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
        let prompt = "AXTrustedCheckOptionPrompt" as CFString
        if !AXIsProcessTrustedWithOptions([prompt: true] as CFDictionary) { openSettings("Privacy_Accessibility") }
    }

    private func openSettings(_ pane: String) {
        NSWorkspace.shared.open(URL(string: "x-apple.systempreferences:com.apple.preference.security?\(pane)")!)
    }
}
