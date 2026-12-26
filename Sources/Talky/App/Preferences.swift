import Foundation
import SpeechCore
import SpeechEngine

/// What the user has chosen. Saved as a whole on every change.
struct Preferences: Codable, Equatable {
    enum Assistant: String, Codable, CaseIterable { case off, apple, server }
    enum OverlayStyle: String, Codable, CaseIterable { case live, waveform, off }
    enum OverlayPosition: String, Codable, CaseIterable { case bottom, top }
    enum Output: String, Codable, CaseIterable { case typing, pasting, historyOnly }
    enum Submit: String, Codable, CaseIterable { case off, enter, commandEnter }
    enum Theme: String, Codable, CaseIterable { case system, light, dark }

    /// A model the user brought along: a folder on this Mac, or a Hugging Face repository.
    struct OwnModel: Codable, Equatable {
        var id: String
        var name: String
        var megabytes: Int
    }

    var version = 2

    // Speech
    var model = SpeechModel.standard.id
    var ownModels: [OwnModel] = []
    /// Languages to expect; empty means any.
    var languages: [String] = []
    /// The language to put everything into; `nil` types it as spoken.
    var translateTo: String?
    var removesHesitations = true
    /// Names and terms to expect.
    var words: [String] = []
    var usesProjectWords = true
    /// The project whose names to expect when the front window doesn't say.
    var project: URL?
    var snippets: [Snippet] = []

    // Shortcuts
    var dictate: Shortcut? = Preferences.standardDictate
    var inbox: Shortcut? = .modifier(.rightOption)
    var edit: Shortcut? = .keys(code: 49, modifiers: [.control, .option])  // ⌃⌥Space
    var cancel: Shortcut? = Preferences.standardCancel
    var pressMode = PressLogic.Mode.automatic

    // Sound. Devices are kept by the identifier macOS gives them; `nil` follows the system.
    var microphone: String?
    var mutesWhileRecording = false
    var playsSounds = true
    var soundDevice: String?
    var soundVolume = 0.5

    // Output
    var output = Output.typing
    var alsoCopies = false
    var submit = Submit.off
    var addsSpace = false
    var inboxFolder: URL?

    // App
    var startsHidden = false
    var showsMenuBarIcon = true
    var overlay = OverlayStyle.live
    var overlayPosition = OverlayPosition.bottom
    /// Minutes without use after which the model leaves memory; `nil` keeps it.
    var unloadsAfter: Int? = 5
    var theme = Theme.system
    /// How many dictations, and how many transcripts of files, the history keeps; `nil` is all of them.
    var keepsLast: Int? = 10
    /// Words dictated in each language, for the marks on the Models page.
    var heard: [String: LanguageUse.Count] = [:]

    // Assistant
    var assistant = Assistant.off
    var serverURL = "http://localhost:11434/v1"
    var serverModel = ""
    var styles: [AppStyle] = []

    var finishedSetup = false

    static let standardDictate = Shortcut.keys(code: 49, modifiers: .option)  // ⌥Space
    static let standardCancel = Shortcut.keys(code: 53, modifiers: [])  // Escape

    // MARK: - Saving

    /// Reads saved settings over the defaults. One added later, or that no longer reads, keeps its default.
    init(saved data: Data) {
        self.init()
        guard let saved = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
            let defaults = Self.dictionary(self)
        else { return }
        if let all = Self.read(defaults.merging(saved) { $1 }) {
            self = all
        } else {
            var good = defaults
            for (key, value) in saved where Self.read(good.merging([key: value]) { $1 }) != nil { good[key] = value }
            self = Self.read(good) ?? self
        }
        // Right ⌘ was the default before settings had a version.
        if saved["version"] == nil, dictate == .modifier(.rightCommand) { dictate = Self.standardDictate }
        version = 2
    }

    init() {}

    /// "No shortcut" is a choice, not a missing setting, so what is empty but isn't by default is written as null.
    var data: Data? {
        guard var own = Self.dictionary(self), let defaults = Self.dictionary(Preferences()) else { return nil }
        for key in defaults.keys where own[key] == nil { own[key] = NSNull() }
        return try? JSONSerialization.data(withJSONObject: own)
    }

    private static func dictionary(_ preferences: Preferences) -> [String: Any]? {
        guard let data = try? JSONEncoder().encode(preferences) else { return nil }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }

    private static func read(_ dictionary: [String: Any]) -> Preferences? {
        guard let data = try? JSONSerialization.data(withJSONObject: dictionary) else { return nil }
        return try? JSONDecoder().decode(Preferences.self, from: data)
    }

    private static let key = "preferences"

    /// A debug build can be tried out without touching the real settings.
    private static var store: UserDefaults {
        #if TRIAL
            if let name = Trial.name { return UserDefaults(suiteName: name)! }
        #endif
        return .standard
    }

    static func load() -> Preferences { store.data(forKey: key).map(Preferences.init(saved:)) ?? Preferences() }

    #if TRIAL
        /// These settings with those in `json` put over them.
        func changed(_ json: String) -> Preferences? {
            guard let new = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return nil }
            return Self.dictionary(self).flatMap { Self.read($0.merging(new) { $1 }) }
        }
    #endif

    func save() {
        if let data { Self.store.set(data, forKey: Self.key) }
    }

    /// Brings settings and history over from when the app was called Natter. The old ones stay where they are.
    static func moveIn(to folder: URL) {
        var old = "com.amikolabs.natter"
        var history = URL.applicationSupportDirectory.appending(path: "Natter/history.json")
        #if TRIAL
            if Trial.name != nil {
                old = "natter-trial"
                history = URL.temporaryDirectory.appending(path: "natter-trial/history.json")
            }
        #endif
        if store.data(forKey: key) == nil, let data = UserDefaults(suiteName: old)?.data(forKey: key) { store.set(data, forKey: key) }
        let files = FileManager.default
        let new = folder.appending(path: "history.json")
        if files.fileExists(atPath: history.path), !files.fileExists(atPath: new.path) {
            try? files.createDirectory(at: folder, withIntermediateDirectories: true)
            try? files.copyItem(at: history, to: new)
        }
    }
}
