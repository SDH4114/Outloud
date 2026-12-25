import Foundation
import NatterCore
import NatterEngine

/// What the user has chosen. Saved as a whole on every change.
struct Preferences: Codable, Equatable {
    enum Assistant: String, Codable, CaseIterable { case off, apple, server }

    var model = SpeechModel.standard.id
    /// Languages to expect; empty means any.
    var languages: [String] = []
    var dictate: Shortcut? = Preferences.optionSpace
    var inbox: Shortcut? = .modifier(.rightOption)
    var edit: Shortcut? = .keys(code: 49, modifiers: [.control, .option])  // ⌃⌥Space
    var removesHesitations = true
    var playsSounds = true
    var snippets: [Snippet] = []
    /// Names and terms to expect.
    var words: [String] = []
    var usesProjectWords = true
    /// The project whose names to expect when the front window doesn't say.
    var project: URL?
    var inboxFolder: URL?
    var styles: [AppStyle] = []
    var assistant = Assistant.off
    var serverURL = "http://localhost:11434/v1"
    var serverModel = ""
    var finishedSetup = false

    private static let optionSpace = Shortcut.keys(code: 49, modifiers: .option)

    init() {}

    /// Settings added later, or that no longer read, fall back to their defaults one by one.
    init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        func read<T: Decodable>(_ key: CodingKeys, into value: inout T) {
            if let saved = try? c.decode(T.self, forKey: key) { value = saved }
        }
        func read<T: Decodable>(_ key: CodingKeys, into value: inout T?) {
            if c.contains(key) { value = (try? c.decodeIfPresent(T.self, forKey: key)) ?? nil }
        }
        read(.model, into: &model)
        read(.languages, into: &languages)
        read(.dictate, into: &dictate)
        // Right ⌘ was the default before settings had a version.
        if !c.contains(.version), dictate == .modifier(.rightCommand) { dictate = Self.optionSpace }
        read(.inbox, into: &inbox)
        read(.edit, into: &edit)
        read(.removesHesitations, into: &removesHesitations)
        read(.playsSounds, into: &playsSounds)
        read(.snippets, into: &snippets)
        read(.words, into: &words)
        read(.usesProjectWords, into: &usesProjectWords)
        read(.project, into: &project)
        read(.inboxFolder, into: &inboxFolder)
        read(.styles, into: &styles)
        read(.assistant, into: &assistant)
        read(.serverURL, into: &serverURL)
        read(.serverModel, into: &serverModel)
        read(.finishedSetup, into: &finishedSetup)
    }

    func encode(to encoder: any Encoder) throws {
        var c = encoder.container(keyedBy: CodingKeys.self)
        try c.encode(model, forKey: .model)
        try c.encode(languages, forKey: .languages)
        try c.encode(1, forKey: .version)
        // Written even when empty: "no shortcut" is a choice, not a missing setting.
        try c.encode(dictate, forKey: .dictate)
        try c.encode(inbox, forKey: .inbox)
        try c.encode(edit, forKey: .edit)
        try c.encode(removesHesitations, forKey: .removesHesitations)
        try c.encode(playsSounds, forKey: .playsSounds)
        try c.encode(snippets, forKey: .snippets)
        try c.encode(words, forKey: .words)
        try c.encode(usesProjectWords, forKey: .usesProjectWords)
        try c.encode(project, forKey: .project)
        try c.encode(inboxFolder, forKey: .inboxFolder)
        try c.encode(styles, forKey: .styles)
        try c.encode(assistant, forKey: .assistant)
        try c.encode(serverURL, forKey: .serverURL)
        try c.encode(serverModel, forKey: .serverModel)
        try c.encode(finishedSetup, forKey: .finishedSetup)
    }

    private enum CodingKeys: String, CodingKey {
        case version, model, languages, dictate, inbox, edit, removesHesitations, playsSounds, snippets, words
        case usesProjectWords, project, inboxFolder, styles, assistant, serverURL, serverModel, finishedSetup
    }

    private static let key = "preferences"

    /// A debug build can be tried out without touching the real settings.
    private static var store: UserDefaults {
        #if TRIAL
            if let name = Trial.name { return UserDefaults(suiteName: name)! }
        #endif
        return .standard
    }

    static func load() -> Preferences {
        store.data(forKey: key).flatMap { try? JSONDecoder().decode(Preferences.self, from: $0) }
            ?? Preferences()
    }

    func save() {
        if let data = try? JSONEncoder().encode(self) { Self.store.set(data, forKey: Self.key) }
    }
}
