import NatterCore
import NatterEngine
import ServiceManagement
import SwiftUI

struct SettingsView: View {
    let app: AppModel

    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") { GeneralSettings(app: app) }
            Tab("Speech", systemImage: "waveform") { SpeechSettings(app: app) }
            Tab("Assistant", systemImage: "wand.and.sparkles") { AssistantSettings(app: app) }
        }
        .formStyle(.grouped)
        .frame(width: 560, height: 520)
    }
}

private struct GeneralSettings: View {
    @Bindable var app: AppModel
    @State private var opensAtLogin = SMAppService.mainApp.status == .enabled

    var body: some View {
        Form {
            Section {
                shortcut("Dictate", "Types what you say", .dictate, $app.preferences.dictate)
                shortcut("Inbox", "Adds a thought to today’s note", .inbox, $app.preferences.inbox)
                shortcut("Edit by voice", "Changes the selected text as you ask", .edit, $app.preferences.edit)
            } header: {
                Text("Shortcuts")
            } footer: {
                Text("Hold to talk, let go to finish. Tap to talk hands-free; a lone modifier key needs two taps. Escape cancels.")
            }
            Section("Inbox") {
                FolderPicker(title: "Daily notes", none: "Not chosen", folder: $app.preferences.inboxFolder)
            }
            Section("Behaviour") {
                Toggle("Leave out “um” and “uh”", isOn: $app.preferences.removesHesitations)
                Toggle("Play sounds", isOn: $app.preferences.playsSounds)
                Toggle("Open at login", isOn: $opensAtLogin)
                    .onChange(of: opensAtLogin) { _, on in
                        do {
                            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                        } catch {
                            app.alert = "Couldn’t change the login item: \(error.localizedDescription)"
                            opensAtLogin = SMAppService.mainApp.status == .enabled
                        }
                    }
            }
            if !(app.canHear && app.canType) {
                Section("Permissions") { PermissionRows(app: app) }
            }
        }
    }

    private func shortcut(
        _ title: String, _ detail: String, _ purpose: ShortcutCenter.Purpose, _ value: Binding<Shortcut?>
    ) -> some View {
        LabeledContent {
            ShortcutField(shortcut: value)
        } label: {
            Text(title)
            if app.takenShortcuts.contains(purpose) {
                Text("Another app is using this one").foregroundStyle(.red)
            } else {
                Text(detail)
            }
        }
    }
}

/// Click, then press the new shortcut.
private struct ShortcutField: View {
    @Binding var shortcut: Shortcut?
    @State private var monitor: Any?
    @State private var held: ModifierKey?

    var body: some View {
        HStack(spacing: 6) {
            Button(label) { if monitor == nil { listen() } else { stop() } }
            if shortcut != nil, monitor == nil {
                Button("Clear", systemImage: "xmark.circle.fill") { shortcut = nil }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
            }
        }
        .onDisappear(perform: stop)
    }

    private var label: String { monitor != nil ? "Press keys…" : shortcut?.label ?? "Set…" }

    private func listen() {
        held = nil
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { event in
            if event.type == .keyDown { pressed(event) } else { modifierChanged(event) }
            return nil
        }
    }

    private func pressed(_ event: NSEvent) {
        held = nil
        let modifiers = Shortcut.Modifiers(event.modifierFlags)
        if event.keyCode == 53, modifiers.isEmpty { return stop() }
        // A plain letter can't be a shortcut: it would no longer type.
        let isFunctionKey = KeyNames.isFunctionKey(event.keyCode)
        guard isFunctionKey || !modifiers.subtracting(.shift).isEmpty else { return }
        choose(.keys(code: event.keyCode, modifiers: modifiers))
    }

    /// A modifier counts alone when it is pressed and let go with nothing in between.
    private func modifierChanged(_ event: NSEvent) {
        guard let key = ModifierKey.allCases.first(where: { $0.code == event.keyCode }) else { return held = nil }
        if event.modifierFlags.contains(key.flag) {
            held = key
        } else if held == key {
            choose(.modifier(key))
        }
    }

    private func choose(_ new: Shortcut) {
        shortcut = new
        stop()
    }

    private func stop() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }
}

private struct SpeechSettings: View {
    @Bindable var app: AppModel

    var body: some View {
        Form {
            Section("Model") {
                ForEach(SpeechModel.all) { model in
                    HStack {
                        Image(systemName: app.preferences.model == model.id ? "largecircle.fill.circle" : "circle")
                            .foregroundStyle(app.preferences.model == model.id ? AnyShapeStyle(Color.voice) : AnyShapeStyle(.secondary))
                        VStack(alignment: .leading) {
                            Text(model.name)
                            Text(model.detail).font(.callout).foregroundStyle(.secondary)
                        }
                        Spacer()
                        Text(Int64(model.megabytes * 1_000_000), format: .byteCount(style: .file)).foregroundStyle(.secondary)
                    }
                    .contentShape(.rect)
                    .onTapGesture { app.preferences.model = model.id }
                    .accessibilityAddTraits(.isButton)
                }
                ModelStatus(app: app)
            }
            Section {
                ForEach(app.preferences.languages, id: \.self) { code in
                    LabeledContent(languageName(code)) {
                        Button("Remove", systemImage: "minus.circle") { app.preferences.languages.removeAll { $0 == code } }
                            .labelStyle(.iconOnly).buttonStyle(.borderless)
                    }
                }
                Menu("Add a language", systemImage: "plus") {
                    ForEach(suggested, id: \.self) { code in Button(languageName(code)) { add(code) } }
                    Divider()
                    ForEach(others, id: \.self) { code in Button(languageName(code)) { add(code) } }
                }
                .fixedSize()
            } header: {
                Text("Languages you speak")
            } footer: {
                Text(app.preferences.languages.isEmpty
                    ? "Any language is recognised. Naming yours keeps short phrases from being taken for another."
                    : "Each phrase is written in whichever of these it was spoken in.")
            }
        }
    }

    /// The Mac's own languages, not yet chosen.
    private var suggested: [String] {
        var result: [String] = []
        for identifier in Locale.preferredLanguages {
            guard let code = Locale(identifier: identifier).language.languageCode?.identifier else { continue }
            let isNew = !result.contains(code) && !app.preferences.languages.contains(code)
            if isNew, SpeechLanguages.codes.contains(code) { result.append(code) }
        }
        return result
    }

    private var others: [String] {
        SpeechLanguages.codes.filter { !suggested.contains($0) && !app.preferences.languages.contains($0) }
            .sorted { languageName($0) < languageName($1) }
    }

    private func add(_ code: String) { app.preferences.languages.append(code) }
}

/// Where the speech model stands, with the button that moves it along.
struct ModelStatus: View {
    let app: AppModel

    var body: some View {
        switch app.model {
        case .unknown: ProgressView().controlSize(.small)
        case .ready: Label("Ready", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
        case .missing: Button("Download", action: app.downloadModel).buttonStyle(.borderedProminent).tint(.voice)
        case .downloading(let share):
            HStack {
                ProgressView(value: share).tint(.voice)
                Text(share, format: .percent.precision(.fractionLength(0))).monospacedDigit().foregroundStyle(.secondary)
            }
        case .failed(let reason):
            VStack(alignment: .leading) {
                Text(reason).foregroundStyle(.red)
                Button("Try again", action: app.downloadModel)
            }
        }
    }
}

private struct AssistantSettings: View {
    @Bindable var app: AppModel
    @State private var key = Keychain.key ?? ""
    @State private var trial: String?
    @State private var isTrying = false

    var body: some View {
        Form {
            Section {
                Picker("Assistant", selection: $app.preferences.assistant) {
                    Text("Off").tag(Preferences.Assistant.off)
                    Text("Apple’s model on this Mac").tag(Preferences.Assistant.apple)
                    Text("A server of my choice").tag(Preferences.Assistant.server)
                }
                if app.preferences.assistant == .server {
                    TextField("Address", text: $app.preferences.serverURL, prompt: Text("http://localhost:11434/v1"))
                    TextField("Model", text: $app.preferences.serverModel, prompt: Text("Name of the model"))
                    SecureField("Key", text: $key, prompt: Text("Not needed for most local servers"))
                        .onChange(of: key) { _, new in Keychain.key = new }
                }
            } footer: {
                Text(app.preferences.assistant == .server
                    ? "Any server with an OpenAI-style chat API. Your text goes to that address, and nowhere else. The key is kept in the Keychain."
                    : "Used for styles and editing by voice. Speech itself is always recognised on this Mac.")
            }
            if app.preferences.assistant != .off {
                Section {
                    HStack {
                        Button("Try it", action: attempt).disabled(isTrying)
                        if isTrying { ProgressView().controlSize(.small) }
                        if let trial { Text(trial).foregroundStyle(.secondary).textSelection(.enabled) }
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

struct PermissionRows: View {
    let app: AppModel

    var body: some View {
        row("Microphone", "To hear you", app.canHear, app.askForMicrophone)
        row("Accessibility", "To type for you and notice the shortcut", app.canType, app.askForAccessibility)
    }

    private func row(_ title: String, _ why: String, _ granted: Bool, _ ask: @escaping () -> Void) -> some View {
        LabeledContent {
            if granted {
                Label("Allowed", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
            } else {
                Button("Allow…", action: ask)
            }
        } label: {
            Text(title)
            Text(why)
        }
    }
}
