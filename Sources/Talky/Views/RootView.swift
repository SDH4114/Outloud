import SpeechCore
import SpeechEngine
import SwiftUI
import UniformTypeIdentifiers

struct RootView: View {
    enum Place: String { case all, dictations, files, inbox, sound, words, styles, models, general, advanced, assistant, about }

    @Bindable var app: AppModel
    @State private var isTargeted = false
    @State private var picksFiles = false

    var body: some View {
        Group {
            if app.preferences.finishedSetup { main } else { SetupView(app: app) }
        }
        .frame(minWidth: 760, minHeight: 500)
        .tint(.voice)
        .alert("Something went wrong", isPresented: Binding { app.alert != nil } set: { if !$0 { app.alert = nil } }) {
            Button("OK") {}
        } message: {
            Text(app.alert ?? "")
        }
    }

    private var main: some View {
        NavigationSplitView {
            List(selection: $app.place) {
                Section("Said") {
                    Label("Everything", systemImage: "text.quote").tag(Place.all)
                    Label("Dictations", systemImage: "mic").tag(Place.dictations)
                    Label("Files", systemImage: "film").tag(Place.files)
                    Label("Inbox", systemImage: "tray").tag(Place.inbox)
                }
                Section("Listen and edit") {
                    Label("Sound", systemImage: "waveform").tag(Place.sound)
                }
                Section("How it’s written") {
                    Label("Words", systemImage: "character.book.closed").tag(Place.words)
                    Label("Styles", systemImage: "paintbrush.pointed").tag(Place.styles)
                    Label("Models", systemImage: "shippingbox").tag(Place.models)
                }
                Section("Settings") {
                    Label("General", systemImage: "gearshape").tag(Place.general)
                    Label("Advanced", systemImage: "slider.horizontal.3").tag(Place.advanced)
                    Label("Assistant", systemImage: "wand.and.sparkles").tag(Place.assistant)
                    Label("About", systemImage: "info.circle").tag(Place.about)
                }
            }
            .navigationSplitViewColumnWidth(min: 180, ideal: 200, max: 260)
            .onChange(of: app.place) { app.open = nil }
        } detail: {
            detail
                .toolbar {
                    if app.open == nil, app.place != .sound {
                        ToolbarItem { Button("Transcribe a file", systemImage: "plus") { picksFiles = true } }
                    }
                }
        }
        .overlay { if isTargeted { DropHint(isForSound: isSound).transition(.opacity) } }
        .animation(.easeOut(duration: 0.15), value: isTargeted)
        .dropDestination(for: URL.self) { urls, _ in
            if isSound, let url = urls.first(where: { $0.isFileURL && !$0.hasDirectoryPath }) { app.sound.open(url) } else { transcribe(urls) }
            return !urls.isEmpty
        } isTargeted: { isTargeted = $0 }
        .fileImporter(isPresented: $picksFiles, allowedContentTypes: Self.media, allowsMultipleSelection: true) {
            if case .success(let urls) = $0 { transcribe(urls) }
        }
    }

    private var isSound: Bool { app.place == .sound && app.open == nil }

    @ViewBuilder private var detail: some View {
        if let entry = app.history.entries.first(where: { $0.id == app.open }) {
            TranscriptView(app: app, entry: entry) { app.open = nil }.id(entry.id)
        } else {
            switch app.place ?? .all {
            case .all, .dictations, .files, .inbox:
                LibraryView(app: app, place: app.place ?? .all) { picksFiles = true }.id(app.place)
            case .sound: SoundView(app: app)
            case .words: WordsView(app: app)
            case .styles: StylesView(app: app)
            case .models: ModelsView(app: app)
            case .general: GeneralSettings(app: app)
            case .advanced: AdvancedSettings(app: app)
            case .assistant: AssistantSettings(app: app)
            case .about: AboutSettings(app: app)
            }
        }
    }

    private func transcribe(_ urls: [URL]) {
        // A folder dropped here can only be a model.
        let folders = urls.filter(\.hasDirectoryPath)
        folders.forEach(app.addModel(folder:))
        guard folders.count < urls.count else { return app.show(.models) }
        app.files.add(urls.filter { $0.isFileURL && !$0.hasDirectoryPath })
        app.open = nil
        if app.place != .all { app.place = .files }
    }

    static let media = [UTType.audiovisualContent] + MediaDecoder.extensions.compactMap { UTType(filenameExtension: $0) }
}

private struct DropHint: View {
    let isForSound: Bool

    var body: some View {
        VStack(spacing: 10) {
            Image(systemName: "waveform.badge.plus").font(.system(size: 40)).foregroundStyle(Color.voice)
            Text(isForSound ? "Drop to listen and edit" : "Drop to get the text").font(.page(28))
            Text(isForSound ? "One video or audio file" : "Video or audio, as many files as you like").foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(.ultraThickMaterial)
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }
}

/// The first run: two permissions and a model.
private struct SetupView: View {
    @Bindable var app: AppModel

    private var modelIsReady: Bool { if case .ready = app.model { true } else { false } }

    var body: some View {
        VStack(alignment: .leading, spacing: 24) {
            Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 84, height: 84).padding(.leading, -8)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 8) {
                Text("Say it. It’s written.").font(.page(36))
                Text("Talky types what you say in any app, and turns video and audio into text. Speech never leaves this Mac.")
                    .font(.title3).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
            Form {
                PermissionRows(app: app)
                LabeledContent {
                    ModelStatus(app: app).frame(maxWidth: 200, alignment: .trailing)
                } label: {
                    Text("Speech model")
                    Text("A one-time download of \(app.chosenModel?.megabytes ?? 0) MB")
                }
            }
            .formStyle(.grouped).scrollDisabled(true).scrollContentBackground(.hidden).padding(.horizontal, -20)
            .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer()
                Button(app.canHear && app.canType && modelIsReady ? "Start" : "Finish later") {
                    app.preferences.finishedSetup = true
                }
                .buttonStyle(.borderedProminent).controlSize(.large).keyboardShortcut(.defaultAction)
            }
        }
        .frame(maxWidth: 560)
        .padding(40)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}
