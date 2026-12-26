import SpeechCore
import SwiftUI

/// Everything said and transcribed, by day.
struct LibraryView: View {
    let app: AppModel
    let place: RootView.Place
    let pick: () -> Void
    @State private var query = ""

    /// The inbox is for those who use it.
    private var hasInbox: Bool {
        place == .inbox || app.preferences.inboxFolder != nil || app.history.entries.contains { $0.kind == .inbox }
    }

    private var filter: some View {
        Picker("Show", selection: Binding { place } set: { app.place = $0 }) {
            Text("Everything").tag(RootView.Place.all)
            Text("Dictations").tag(RootView.Place.dictations)
            Text("Files").tag(RootView.Place.files)
            if hasInbox { Text("Inbox").tag(RootView.Place.inbox) }
        }
        .pickerStyle(.segmented).labelsHidden().fixedSize()
    }

    /// `nil` means all.
    private var kinds: Set<HistoryEntry.Kind>? {
        switch place {
        case .dictations: [.dictation, .edit]
        case .files: [.file]
        case .inbox: [.inbox]
        default: nil
        }
    }

    private var days: [(day: Date, entries: [HistoryEntry])] {
        let shown = app.history.search(query).filter { kinds?.contains($0.kind) ?? true }
        return Dictionary(grouping: shown) { Calendar.current.startOfDay(for: $0.date) }
            .sorted { $0.key > $1.key }.map { ($0.key, $0.value) }
    }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if query.isEmpty { strip.padding(.bottom, 20) }
                filter.frame(maxWidth: .infinity).padding(.bottom, 24)
                if kinds?.contains(.file) ?? true, !app.files.jobs.isEmpty {
                    JobList(files: app.files).padding(.bottom, 28)
                }
                if days.isEmpty {
                    empty
                } else {
                    ForEach(days, id: \.day) { day, entries in
                        Text(Self.name(of: day))
                            .font(.headline)
                            .padding(.leading, 68).padding(.bottom, 6)
                        ForEach(entries) { entry in EntryRow(app: app, entry: entry) { app.open = entry.id } }
                        Spacer().frame(height: 26)
                    }
                }
            }
            .frame(maxWidth: 760)
            .padding(.horizontal, 28).padding(.vertical, 20)
            .frame(maxWidth: .infinity)
        }
        .overlay(alignment: .bottom) {
            if !app.deleted.isEmpty { DeletedBar(app: app).transition(.move(edge: .bottom).combined(with: .opacity)) }
        }
        .animation(.spring(response: 0.3, dampingFraction: 1), value: app.deleted.isEmpty)
        .searchable(text: $query, placement: .toolbar, prompt: "Search everything you said")
        .navigationTitle("History")
    }

    /// How to add to what this screen shows.
    @ViewBuilder private var strip: some View {
        switch place {
        case .files:
            Strip(icon: "plus", action: "Choose files", press: pick) {
                Text("Drop a video or audio file")
            } hint: {
                Text("Anywhere in this window, or on the Dock icon. It’s transcribed on this Mac.")
            }
        case .inbox: InboxStrip(app: app)
        default: TalkStrip(app: app)
        }
    }

    private var empty: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(query.isEmpty ? "Nothing here yet" : "Nothing matches “\(query)”").font(.page(22))
            if query.isEmpty { Text(promise).foregroundStyle(.secondary) }
        }
        .padding(.leading, 68).padding(.top, 20)
    }

    private var promise: LocalizedStringKey {
        switch place {
        case .files: "Transcripts of your files will be kept here."
        case .inbox: "Thoughts you send to the inbox will be listed here too."
        case .dictations: "What you dictate will be kept here."
        default: "What you dictate and the files you drop will be kept here."
        }
    }

    private static func name(of day: Date) -> String {
        if Calendar.current.isDateInToday(day) { return String(localized: "Today") }
        if Calendar.current.isDateInYesterday(day) { return String(localized: "Yesterday") }
        return day.formatted(.dateTime.weekday(.wide).day().month(.wide))
    }
}

/// The way back from a deletion.
private struct DeletedBar: View {
    let app: AppModel

    var body: some View {
        HStack(spacing: 14) {
            Text(app.deleted.count == 1 ? String(localized: "Deleted") : String(localized: "Deleted: \(app.deleted.count)"))
            Button("Undo") { app.undelete() }.buttonStyle(.borderless).foregroundStyle(Color.voice).fontWeight(.medium)
        }
        .padding(.horizontal, 18).padding(.vertical, 10)
        .glassEffect(.regular, in: .capsule)
        .padding(.bottom, 18)
    }
}

/// A round button with a line about what it does.
struct Strip<Title: View, Hint: View, Side: View>: View {
    let icon: String
    let action: LocalizedStringKey
    let press: () -> Void
    @ViewBuilder let title: Title
    @ViewBuilder let hint: Hint
    @ViewBuilder let side: Side

    var body: some View {
        HStack(spacing: 16) {
            Button(action: press) {
                Image(systemName: icon)
                    .font(.system(size: 19, weight: .semibold))
                    .foregroundStyle(.white)
                    .frame(width: 48, height: 48)
                    .background(Color.voice, in: .circle)
            }
            .buttonStyle(PressableStyle())
            .accessibilityLabel(action)
            .help(action)
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 6) { title }.font(.title3.weight(.semibold))
                hint.font(.callout).foregroundStyle(.secondary)
            }
            Spacer(minLength: 0)
            side
        }
        .padding(16)
        .background(.background.secondary, in: .rect(cornerRadius: 18))
    }
}

extension Strip where Side == EmptyView {
    init(icon: String, action: LocalizedStringKey, press: @escaping () -> Void, @ViewBuilder title: () -> Title, @ViewBuilder hint: () -> Hint) {
        self.init(icon: icon, action: action, press: press, title: title, hint: hint, side: { EmptyView() })
    }
}

/// How to dictate, and the same thing as a button.
private struct TalkStrip: View {
    let app: AppModel
    private var isListening: Bool { app.dictation.phase == .listening }

    var body: some View {
        Strip(
            icon: isListening ? "stop.fill" : "mic.fill", action: isListening ? "Finish" : "Start talking",
            press: { app.toggleDictation() }
        ) {
            if isListening {
                Text("Listening")
            } else if let shortcut = app.preferences.dictate {
                Text("Hold")
                KeyCap(shortcut.label)
                Text("and talk")
            } else {
                Text("Set a shortcut to talk from any app")
            }
        } hint: {
            Text(hint)
        } side: {
            if isListening { Waveform(levels: app.dictation.levels).frame(width: 122, height: 30) }
        }
    }

    private var hint: String {
        if isListening { return app.preferences.cancel.map { String(localized: "\($0.label) cancels") } ?? "" }
        if let problem = app.problem(with: .dictate) { return problem }
        return app.preferences.dictate?.isLoneModifier == true
            ? String(localized: "Tap it twice to talk hands-free. Drop a video or audio file anywhere here to get its text.")
            : String(localized: "Tap it to talk hands-free. Drop a video or audio file anywhere here to get its text.")
    }
}

private struct InboxStrip: View {
    let app: AppModel

    var body: some View {
        if let folder = app.preferences.inboxFolder {
            Strip(icon: "mic.fill", action: "Add a thought", press: { app.toggleDictation(.inbox) }) {
                if let shortcut = app.preferences.inbox {
                    Text("Hold")
                    KeyCap(shortcut.label)
                    Text("and say a thought")
                } else {
                    Text("Say a thought")
                }
            } hint: {
                Text("It’s added to today’s note in \(folder.lastPathComponent).")
            }
        } else {
            Strip(icon: "folder.fill", action: "Choose a folder", press: choose) {
                Text("Choose where your daily notes are")
            } hint: {
                Text("Thoughts you say are added to today’s note, in Obsidian or any folder of Markdown files.")
            }
        }
    }

    private func choose() { FolderPicker.choose { app.preferences.inboxFolder = $0 } }
}

private struct EntryRow: View {
    let app: AppModel
    let entry: HistoryEntry
    let open: () -> Void
    @State private var isHovered = false
    @State private var copied = false
    @State private var isRenaming = false

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 16) {
            Text(entry.date, format: .dateTime.hour().minute())
                .font(.callout.monospacedDigit()).foregroundStyle(.tertiary)
                .frame(width: 52, alignment: .trailing)
            VStack(alignment: .leading, spacing: 5) {
                if let title = entry.title { Text(verbatim: title).fontWeight(.semibold).lineLimit(1) }
                Text(entry.text.isEmpty ? String(localized: "No speech") : String(entry.text.prefix(600)))
                    .font(.page(16)).lineSpacing(4).lineLimit(entry.kind == .file ? 3 : 6)
                    .foregroundStyle(entry.text.isEmpty ? .secondary : .primary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(details).font(.caption).foregroundStyle(.secondary)
            }
            if entry.bookmark != nil {
                Button("Show in Finder", systemImage: "folder", action: { app.openOriginal(of: entry) })
                    .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary).help("Show in Finder")
            }
            Button(copied ? "Copied" : "Copy", systemImage: copied ? "checkmark" : "doc.on.doc", action: copy)
                .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary).help("Copy")
                .opacity(isHovered || copied ? 1 : 0)
            Menu("Export", systemImage: "square.and.arrow.up") { ExportButtons(app: app, entry: entry) }
                .labelStyle(.iconOnly).menuStyle(.button).buttonStyle(.borderless).menuIndicator(.hidden).fixedSize()
                .foregroundStyle(.secondary).help("Export").opacity(isHovered ? 1 : 0)
            Button("Delete", systemImage: "trash") { app.delete([entry.id]) }
                .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary).help("Delete")
                .opacity(isHovered ? 1 : 0)
        }
        .padding(.vertical, 11).padding(.trailing, 12)
        .background(isHovered ? AnyShapeStyle(.quaternary.opacity(0.5)) : AnyShapeStyle(.clear), in: .rect(cornerRadius: 12))
        .contentShape(.rect)
        .onHover { isHovered = $0 }
        .onTapGesture(perform: open)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction(named: "Copy", copy)
        .accessibilityAction(named: "Delete") { app.delete([entry.id]) }
        .contextMenu {
            Button("Copy", action: copy)
            Button("Open", action: open)
            Button("Rename…") { isRenaming = true }
            Menu("Export") { ExportButtons(app: app, entry: entry) }
            if entry.bookmark != nil { OriginalFileButtons(app: app, entry: entry) }
            Divider()
            Button("Delete", role: .destructive) { app.delete([entry.id]) }
        }
        .renames($isRenaming, "Name this entry", from: entry.title ?? "") { app.rename(entry, to: $0) }
    }

    private var details: String {
        var parts: [String] = []
        if let source = entry.source { parts.append(source) }
        parts.append(SubtitleWriter.clock(entry.duration))
        if let language = entry.transcript.language { parts.append(languageName(language)) }
        if entry.kind == .edit { parts.append(String(localized: "Edited by voice")) }
        return parts.joined(separator: "  ·  ")
    }

    private func copy() {
        app.typist.copy(entry.text)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(1.2))
            copied = false
        }
    }
}

private struct JobList: View {
    let files: FileQueue

    var body: some View {
        VStack(spacing: 10) {
            ForEach(files.jobs) { job in
                HStack(spacing: 14) {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text(job.name).fontWeight(.medium).lineLimit(1).truncationMode(.middle)
                            Spacer()
                            Text(status(job)).font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                        }
                        switch job.state {
                        case .transcribing(let share): ProgressView(value: share).tint(.voice)
                        case .reading: ProgressView().progressViewStyle(.linear).tint(.voice)
                        default: EmptyView()
                        }
                        if !job.text.isEmpty {
                            Text(job.text).font(.page(14)).foregroundStyle(.secondary).lineLimit(2).truncationMode(.head)
                        }
                        if case .failed(let reason) = job.state { Text(reason).font(.callout).foregroundStyle(.red) }
                    }
                    Button("Remove", systemImage: "xmark") { files.remove(job.id) }
                        .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
                }
                .padding(14)
                .background(.background.secondary, in: .rect(cornerRadius: 14))
            }
        }
    }

    private func status(_ job: FileQueue.Job) -> String {
        switch job.state {
        case .waiting: String(localized: "Waiting")
        case .reading: String(localized: "Reading the sound")
        case .transcribing(let share): share.formatted(.percent.precision(.fractionLength(0)))
        case .failed: String(localized: "Couldn’t transcribe")
        }
    }
}

/// Ways back to the video or audio a transcript came from.
struct OriginalFileButtons: View {
    let app: AppModel
    let entry: HistoryEntry

    var body: some View {
        Button("Show in Finder", systemImage: "folder") { app.openOriginal(of: entry) }
        Button("Play Original", systemImage: "play") { app.openOriginal(of: entry, play: true) }
        Button("Open in the Sound Editor", systemImage: "waveform") { app.editOriginal(of: entry) }
    }
}
