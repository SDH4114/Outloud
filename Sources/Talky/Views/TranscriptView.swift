import SpeechCore
import SwiftUI
import UniformTypeIdentifiers

/// One transcript, to read, copy and export.
struct TranscriptView: View {
    let app: AppModel
    let entry: HistoryEntry
    let close: () -> Void
    @State private var showsTimes: Bool
    @State private var copied = false
    @State private var isRenaming = false

    init(app: AppModel, entry: HistoryEntry, close: @escaping () -> Void) {
        self.app = app
        self.entry = entry
        self.close = close
        _showsTimes = State(initialValue: entry.kind == .file)
    }

    private var title: String {
        entry.title ?? (entry.kind == .file ? entry.source ?? String(localized: "File") : entry.date.formatted(date: .long, time: .shortened))
    }

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: showsTimes ? 12 : 18) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(title).font(.page(28)).textSelection(.enabled)
                    Text(details).foregroundStyle(.secondary)
                }
                .padding(.leading, showsTimes ? 68 : 0).padding(.bottom, 14)

                if entry.text.isEmpty {
                    Text("Nobody speaks in this file.").foregroundStyle(.secondary).padding(.leading, showsTimes ? 68 : 0)
                } else if showsTimes {
                    ForEach(Array(entry.transcript.segments.enumerated()), id: \.offset) { _, segment in
                        HStack(alignment: .firstTextBaseline, spacing: 16) {
                            Text(SubtitleWriter.clock(segment.start))
                                .font(.callout.monospacedDigit()).foregroundStyle(.tertiary)
                                .frame(width: 52, alignment: .trailing)
                            paragraph(segment.text)
                        }
                    }
                } else {
                    ForEach(Array(plain.components(separatedBy: "\n\n").enumerated()), id: \.offset) { _, text in paragraph(text) }
                }
            }
            .frame(maxWidth: 720)
            .padding(.horizontal, 28).padding(.vertical, 24)
            .frame(maxWidth: .infinity)
        }
        .navigationTitle(title)
        .toolbar {
            ToolbarItem(placement: .navigation) { Button("Back", systemImage: "chevron.left", action: close) }
            if entry.kind == .file {
                if entry.bookmark != nil { ToolbarItemGroup { OriginalFileButtons(app: app, entry: entry) } }
                ToolbarItem { Toggle("Times", systemImage: "clock", isOn: $showsTimes) }
            }
            ToolbarItem { Button("Rename…", systemImage: "pencil") { isRenaming = true }.help("Rename…") }
            ToolbarItem {
                Menu("Export", systemImage: "square.and.arrow.up") { ExportButtons(app: app, entry: entry) }
            }
            ToolbarItem { Button("Delete", systemImage: "trash") { app.delete([entry.id]) }.help("Delete") }
            ToolbarItem {
                Button(copied ? "Copied" : "Copy all", systemImage: copied ? "checkmark" : "doc.on.doc", action: copy)
                    .labelStyle(.titleAndIcon)
                    .keyboardShortcut("c", modifiers: [.command, .shift])
            }
        }
        .renames($isRenaming, "Name this entry", from: entry.title ?? "") { app.rename(entry, to: $0) }
        .onExitCommand(perform: close)
    }

    private func paragraph(_ text: String) -> some View {
        Text(text).font(.page(17)).lineSpacing(5).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
    }

    private var plain: String { entry.output ?? SubtitleWriter.paragraphs(entry.transcript) }

    private var details: String {
        let words = entry.text.split(whereSeparator: \.isWhitespace).count
        return [
            SubtitleWriter.clock(entry.duration), entry.transcript.language.map { languageName($0) },
            String(localized: "\(words.formatted()) words"),
        ].compactMap { $0 }.joined(separator: "  ·  ")
    }

    private func copy() {
        app.typist.copy(plain)
        copied = true
        Task {
            try? await Task.sleep(for: .seconds(1.2))
            copied = false
        }
    }
}

/// Ways to take a copy of an entry out of the app: its text, and for files the original too.
struct ExportButtons: View {
    let app: AppModel
    let entry: HistoryEntry

    var body: some View {
        Button("Text") { app.export(entry, as: .text) }
        Button("Text with times") { app.export(entry, as: .timestamped) }
        Button("Subtitles (SRT)") { app.export(entry, as: .srt) }
        Button("Subtitles (VTT)") { app.export(entry, as: .vtt) }
        if entry.bookmark != nil {
            Divider()
            Button("Copy of the original file…") { app.exportOriginal(of: entry) }
        }
    }
}
