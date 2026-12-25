import SpeechCore
import SpeechEngine
import ServiceManagement
import SwiftUI
import Translation

/// Shortcuts, languages and sound.
struct GeneralSettings: View {
    @Bindable var app: AppModel
    @State private var microphones: [SoundDevice] = []
    @State private var outputs: [SoundDevice] = []

    var body: some View {
        SettingsPage(title: "General") {
            if !(app.canHear && app.canType) { SettingsCard(title: "Permissions") { PermissionRows(app: app) } }
            SettingsCard(title: "Shortcuts") {
                shortcut("Dictate", "Types what you say into the app in front.", .dictate, $app.preferences.dictate, Preferences.standardDictate)
                ChoiceRow(
                    title: "How it works", info: "Hold or tap: hold to talk, or tap once to talk hands-free and again to finish. A lone modifier key needs two taps.",
                    selection: $app.preferences.pressMode
                ) {
                    Text("Hold or tap").tag(PressLogic.Mode.automatic)
                    Text("Only hold").tag(PressLogic.Mode.hold)
                    Text("Press to start and stop").tag(PressLogic.Mode.toggle)
                }
                SettingRow(title: "Cancel", info: "Throws the recording away. Works only while Talky listens, so the key stays free for other apps.") {
                    ShortcutField(shortcut: $app.preferences.cancel, allowsPlainKeys: true)
                    ResetButton(value: $app.preferences.cancel, standard: Preferences.standardCancel)
                }
                shortcut("Inbox", "Adds a thought to today’s note.", .inbox, $app.preferences.inbox, Preferences().inbox)
                shortcut("Edit by voice", "Changes the selected text as you ask. Needs an assistant.", .edit, $app.preferences.edit, Preferences().edit)
            }
            SettingsCard(title: "Languages") {
                PreferredLanguages(app: app)
                TranslationRow(app: app)
            }
            SettingsCard(title: "Sound") {
                ChoiceRow(title: "Microphone", info: "Follows the Mac’s own choice unless you pick one.", selection: $app.preferences.microphone) {
                    DeviceChoices(devices: microphones, chosen: app.preferences.microphone)
                }
                ToggleRow(title: "Mute while recording", info: "Silences the Mac while you talk, so music doesn’t end up in the text.", isOn: $app.preferences.mutesWhileRecording)
                ToggleRow(title: "Sounds", info: "A short sound when listening starts and ends.", isOn: $app.preferences.playsSounds)
                Group {
                    ChoiceRow(title: "Play sounds on", info: "Where the short sounds are heard.", selection: $app.preferences.soundDevice) {
                        DeviceChoices(devices: outputs, chosen: app.preferences.soundDevice)
                    }
                    SettingRow(title: "Volume", info: "How loud the short sounds are.") {
                        Slider(value: $app.preferences.soundVolume, in: 0...1) { editing in
                            if !editing { Cue.play("Tink", app.preferences) }
                        }
                        .frame(width: 170)
                        Text(app.preferences.soundVolume, format: .percent.precision(.fractionLength(0)))
                            .monospacedDigit().frame(width: 44, alignment: .trailing)
                    }
                }
                .disabled(!app.preferences.playsSounds)
            }
        }
        .onAppear {
            microphones = Sound.microphones()
            outputs = Sound.outputs()
        }
    }

    private func shortcut(
        _ title: LocalizedStringKey, _ info: LocalizedStringKey, _ purpose: ShortcutCenter.Purpose, _ value: Binding<Shortcut?>,
        _ standard: Shortcut?
    ) -> some View {
        SettingRow(
            title: title, info: info, note: app.takenShortcuts.contains(purpose) ? "Another app is using this one" : nil, isWarning: true
        ) {
            ShortcutField(shortcut: value)
            ResetButton(value: value, standard: standard)
        }
    }
}

private struct DeviceChoices: View {
    let devices: [SoundDevice]
    let chosen: String?

    var body: some View {
        Text("System default").tag(String?.none)
        ForEach(devices) { Text($0.name).tag(String?.some($0.id)) }
        if let chosen, !devices.contains(where: { $0.id == chosen }) { Text("Not connected").tag(String?.some(chosen)) }
    }
}

private struct PreferredLanguages: View {
    @Bindable var app: AppModel

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            SettingRow(
                title: "Only these languages",
                info: "Leave it empty to recognise any language. Name yours if short phrases are taken for another one. With a single language nothing else is ever written."
            ) {
                Menu("Add", systemImage: "plus") {
                    ForEach(suggested, id: \.self) { code in Button(languageName(code)) { app.preferences.languages.append(code) } }
                    Divider()
                    ForEach(others, id: \.self) { code in Button(languageName(code)) { app.preferences.languages.append(code) } }
                }
                .fixedSize()
            }
            if app.preferences.languages.isEmpty {
                Text("Any language").font(.callout).foregroundStyle(.secondary)
            } else {
                Chips(items: app.preferences.languages, name: { languageName($0) }) { code in app.preferences.languages.removeAll { $0 == code } }
            }
        }
    }

    private var suggested: [String] { app.familiarLanguages.filter { !app.preferences.languages.contains($0) }.sorted { languageName($0) < languageName($1) } }
    private var others: [String] {
        SpeechLanguages.codes.filter { !suggested.contains($0) && !app.preferences.languages.contains($0) }
            .sorted { languageName($0) < languageName($1) }
    }
}

/// Words in capsules, each with a cross.
struct Chips: View {
    let items: [String]
    var name: (String) -> String = { $0 }
    let remove: (String) -> Void

    var body: some View {
        FlowLayout(spacing: 6) {
            ForEach(items, id: \.self) { item in
                Button { remove(item) } label: {
                    HStack(spacing: 5) {
                        Text(name(item))
                        Image(systemName: "xmark").font(.caption2.weight(.bold)).foregroundStyle(.secondary)
                    }
                    .padding(.horizontal, 10).padding(.vertical, 4)
                    .background(.quaternary, in: .capsule)
                }
                .buttonStyle(.plain).accessibilityLabel("Remove \(name(item))")
            }
        }
    }
}

/// What to translate into, and whether macOS has the languages for it.
private struct TranslationRow: View {
    @Bindable var app: AppModel
    @State private var targets: [String] = []
    /// The languages spoken that can't be translated yet, with what is missing.
    @State private var missing: [(code: String, status: LanguageAvailability.Status)] = []
    @State private var download: TranslationSession.Configuration?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            ChoiceRow(
                title: "Translate to", info: "Say it in one language, get it typed in another. Translated on this Mac by Apple’s translator, or by the assistant for languages Apple doesn’t know.",
                selection: $app.preferences.translateTo
            ) {
                Text("Off").tag(String?.none)
                ForEach(choices.own, id: \.self) { Text(languageName($0)).tag(String?.some($0)) }
                Divider()
                ForEach(choices.others, id: \.self) { Text(languageName($0)).tag(String?.some($0)) }
            }
            ForEach(missing, id: \.code) { language in
                HStack {
                    if language.status == .supported {
                        Text("\(languageName(language.code)) has to be downloaded first").foregroundStyle(.secondary)
                        Spacer()
                        Button("Download") {
                            download = .init(source: .init(identifier: language.code), target: app.preferences.translateTo.map(Locale.Language.init(identifier:)))
                        }
                    } else {
                        Text(isLeftToAssistant(language.code)
                            ? "\(languageName(language.code)) is translated by the assistant"
                            : "Apple can’t translate from \(languageName(language.code)). It needs an assistant that knows it, on a server.")
                            .foregroundStyle(.secondary)
                    }
                }
                .font(.callout)
            }
        }
        .task { targets = await Translator.targets() }
        .task(id: app.preferences.translateTo) { await check() }
        .translationTask(download) { session in
            // Asks the user, then downloads.
            nonisolated(unsafe) let session = session
            try? await session.prepareTranslation()
            await check()
        }
    }

    /// The user's own languages come first, whether or not Apple's translator knows them.
    private var choices: (own: [String], others: [String]) {
        var own = Set(app.familiarLanguages + app.preferences.languages)
        if let chosen = app.preferences.translateTo { own.insert(chosen) }
        return (own.sorted { languageName($0) < languageName($1) }, targets.filter { !own.contains($0) })
    }

    private func isLeftToAssistant(_ source: String) -> Bool {
        let assistant = Assistant(app.preferences)
        return Translator.knows(source, assistant) && app.preferences.translateTo.map { Translator.knows($0, assistant) } == true
    }

    private func check() async {
        guard let target = app.preferences.translateTo else { return missing = [] }
        let own = app.preferences.languages.isEmpty ? app.familiarLanguages : app.preferences.languages
        var found: [(String, LanguageAvailability.Status)] = []
        for code in own.sorted() where code != target {
            let status = await Translator.status(from: code, to: target)
            if status != .installed { found.append((code, status)) }
        }
        missing = found
    }
}

/// How the app behaves and what it does with the text.
struct AdvancedSettings: View {
    @Bindable var app: AppModel
    @State private var opensAtLogin = SMAppService.mainApp.status == .enabled
    @State private var word = ""

    var body: some View {
        SettingsPage(title: "Advanced") {
            SettingsCard(title: "App") {
                ToggleRow(title: "Open at login", info: "Starts Talky when you log in to the Mac.", isOn: $opensAtLogin)
                    .onChange(of: opensAtLogin) { _, on in setLogin(on) }
                ToggleRow(title: "Start hidden", info: "Starts without a window, only in the menu bar.", isOn: $app.preferences.startsHidden)
                ToggleRow(
                    title: "Menu bar icon", info: "Without it, open Talky again from Spotlight or the Finder to get its window back.",
                    isOn: $app.preferences.showsMenuBarIcon)
                ChoiceRow(title: "Overlay", info: "What floats on the screen while you talk.", selection: $app.preferences.overlay) {
                    Text("Live text").tag(Preferences.OverlayStyle.live)
                    Text("Only the waveform").tag(Preferences.OverlayStyle.waveform)
                    Text("Nothing").tag(Preferences.OverlayStyle.off)
                }
                ChoiceRow(title: "Overlay position", info: "On the screen the pointer is on.", selection: $app.preferences.overlayPosition) {
                    Text("Bottom").tag(Preferences.OverlayPosition.bottom)
                    Text("Top").tag(Preferences.OverlayPosition.top)
                }
                .disabled(app.preferences.overlay == .off)
                ChoiceRow(
                    title: "Unload the model", info: "Gives its memory back when you don’t dictate. Loading it again takes about half a second.",
                    selection: $app.preferences.unloadsAfter
                ) {
                    Text("After a minute").tag(Int?.some(1))
                    Text("After 5 minutes").tag(Int?.some(5))
                    Text("After 15 minutes").tag(Int?.some(15))
                    Text("After an hour").tag(Int?.some(60))
                    Text("Never").tag(Int?.none)
                }
            }
            SettingsCard(title: "Output") {
                ChoiceRow(
                    title: "Put the text in by", info: "Typing leaves the clipboard alone. Pasting is instant for long texts and puts the clipboard back afterwards.",
                    selection: $app.preferences.output
                ) {
                    Text("Typing").tag(Preferences.Output.typing)
                    Text("Pasting (⌘V)").tag(Preferences.Output.pasting)
                    Text("Nothing, keep in History").tag(Preferences.Output.historyOnly)
                }
                ToggleRow(title: "Also copy it", info: "Leaves the text on the clipboard as well.", isOn: $app.preferences.alsoCopies)
                ChoiceRow(title: "Then press", info: "Sends the message right after the text, for chats.", selection: $app.preferences.submit) {
                    Text("Nothing").tag(Preferences.Submit.off)
                    Text("↩").tag(Preferences.Submit.enter)
                    Text("⌘↩").tag(Preferences.Submit.commandEnter)
                }
                ToggleRow(title: "Add a space", info: "Ends the text with a space, ready for the next sentence.", isOn: $app.preferences.addsSpace)
                FolderPicker(title: "Inbox folder", none: "Not chosen", folder: $app.preferences.inboxFolder)
            }
            SettingsCard(title: "Transcription") {
                ToggleRow(title: "Leave out “um” and “uh”", info: "Drops sounds that aren’t words. Real words always stay.", isOn: $app.preferences.removesHesitations)
                VStack(alignment: .leading, spacing: 10) {
                    SettingRow(title: "Your words", info: "Names and terms, spelled the way they should be typed. Recognition leans towards them.") {
                        TextField("Word", text: $word, prompt: Text("Add a word")).frame(width: 160).onSubmit(add)
                        Button("Add", action: add).disabled(word.trimmingCharacters(in: .whitespaces).isEmpty)
                    }
                    if !app.preferences.words.isEmpty {
                        Chips(items: app.preferences.words) { word in app.preferences.words.removeAll { $0 == word } }
                    }
                }
            }
        }
    }

    private func add() {
        app.addWord(word)
        word = ""
    }

    private func setLogin(_ on: Bool) {
        guard on != (SMAppService.mainApp.status == .enabled) else { return }
        do {
            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        } catch {
            app.alert = String(localized: "Couldn’t change the login item: \(error.localizedDescription)")
            opensAtLogin = SMAppService.mainApp.status == .enabled
        }
    }
}

struct AssistantSettings: View {
    @Bindable var app: AppModel
    @State private var key = Keychain.key ?? ""
    @State private var trial: String?
    @State private var isTrying = false

    var body: some View {
        SettingsPage(title: "Assistant") {
            SettingsCard(title: "Assistant") {
                ChoiceRow(
                    title: "Assistant", info: "Used for styles, editing by voice and some translations. Speech itself is always recognised on this Mac.",
                    selection: $app.preferences.assistant
                ) {
                    Text("Off").tag(Preferences.Assistant.off)
                    Text("Apple’s model on this Mac").tag(Preferences.Assistant.apple)
                    Text("A server of my choice").tag(Preferences.Assistant.server)
                }
                if app.preferences.assistant == .server {
                    SettingRow(title: "Address", info: "Any server with an OpenAI-style chat API. Your text goes to that address, and nowhere else.") {
                        TextField("Address", text: $app.preferences.serverURL, prompt: Text(verbatim: "http://localhost:11434/v1")).frame(width: 280)
                    }
                    SettingRow(title: "Model", info: "The model’s name as the server knows it.") {
                        TextField("Model", text: $app.preferences.serverModel, prompt: Text("Name of the model")).frame(width: 280)
                    }
                    SettingRow(title: "Key", info: "Not needed for most local servers. Kept in the Keychain.") {
                        SecureField("Key", text: $key).frame(width: 280).onChange(of: key) { _, new in Keychain.key = new }
                    }
                }
                if app.preferences.assistant != .off {
                    HStack {
                        Button("Try it", action: attempt).disabled(isTrying)
                        if isTrying { ProgressView().controlSize(.small) }
                        if let trial { Text(trial).foregroundStyle(.secondary).textSelection(.enabled) }
                        Spacer(minLength: 0)
                    }
                }
            }
        }
    }

    private func attempt() {
        isTrying = true
        Task {
            do {
                trial = try await Assistant(app.preferences).answer(
                    Instructions.restyle("so um can we meet at five no wait at six tomorrow", style: "A polite message"))
            } catch {
                trial = error.localizedDescription
            }
            isTrying = false
        }
    }
}

struct AboutSettings: View {
    @Bindable var app: AppModel
    @State private var language = AppLanguage.current
    private let atLaunch = AppLanguage.current

    var body: some View {
        SettingsPage(title: "About") {
            SettingsCard(title: "About") {
                SettingRow(title: "App language", info: "The language of menus and buttons, not of what you say.", note: language == atLaunch ? nil : "Takes effect when Talky opens again") {
                    if language != atLaunch { Button("Restart", action: AppLanguage.restart) }
                    Picker("App language", selection: $language) {
                        Text("System default").tag(AppLanguage.system)
                        Text(verbatim: "English").tag(AppLanguage.en)
                        Text(verbatim: "Русский").tag(AppLanguage.ru)
                    }
                    .fixedSize()
                    .onChange(of: language) { _, new in new.apply() }
                }
                ChoiceRow(title: "Theme", info: "Light, dark, or whatever the Mac uses.", selection: $app.preferences.theme) {
                    Text("System default").tag(Preferences.Theme.system)
                    Text("Light").tag(Preferences.Theme.light)
                    Text("Dark").tag(Preferences.Theme.dark)
                }
                SettingRow(title: "Version", info: "The version of Talky on this Mac.") {
                    Text(verbatim: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "–").monospaced()
                }
                FolderRow(title: "Data", info: "Your history, as one JSON file.", folder: AppModel.folder)
                FolderRow(title: "Downloaded models", info: "The cache shared by all Hugging Face tools.", folder: ModelStore.folder)
            }
        }
    }
}

private struct FolderRow: View {
    let title: LocalizedStringKey
    let info: LocalizedStringKey
    let folder: URL

    var body: some View {
        SettingRow(title: title, info: info) {
            Text(verbatim: (folder.path(percentEncoded: false) as NSString).abbreviatingWithTildeInPath)
                .font(.callout.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle).textSelection(.enabled)
            Button("Open") { NSWorkspace.shared.open(folder) }
        }
    }
}

/// macOS keeps an app's own language among its settings and reads it at launch.
enum AppLanguage: String, CaseIterable {
    case system, en, ru

    private static let key = "AppleLanguages"

    static var current: AppLanguage {
        // Only what was set for this app: the plain lookup also finds the Mac's own list.
        let own = Bundle.main.bundleIdentifier.flatMap { UserDefaults.standard.persistentDomain(forName: $0) }?[key] as? [String]
        return own?.first.flatMap(AppLanguage.init(rawValue:)) ?? .system
    }

    func apply() {
        if self == .system { UserDefaults.standard.removeObject(forKey: Self.key) } else { UserDefaults.standard.set([rawValue], forKey: Self.key) }
    }

    static func restart() {
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        NSWorkspace.shared.openApplication(at: Bundle.main.bundleURL, configuration: configuration) { _, error in
            if error == nil { Task { @MainActor in NSApp.terminate(nil) } }
        }
    }
}
