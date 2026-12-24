import AppKit
import NatterCore
import SwiftUI

/// Names to expect, and phrases that type something longer.
struct WordsView: View {
    @Bindable var app: AppModel
    @State private var word = ""

    var body: some View {
        Form {
            Section {
                HStack {
                    TextField("Word", text: $word, prompt: Text("A name or a term, like Ghostty or Əliyev")).labelsHidden().onSubmit(add)
                    Button("Add", action: add).disabled(word.trimmingCharacters(in: .whitespaces).isEmpty)
                }
                if !app.preferences.words.isEmpty {
                    FlowLayout(spacing: 6) {
                        ForEach(app.preferences.words, id: \.self) { word in
                            Button { app.preferences.words.removeAll { $0 == word } } label: {
                                HStack(spacing: 5) {
                                    Text(word)
                                    Image(systemName: "xmark").font(.caption2.weight(.bold)).foregroundStyle(.secondary)
                                }
                                .padding(.horizontal, 10).padding(.vertical, 4)
                                .background(.quaternary, in: .capsule)
                            }
                            .buttonStyle(.plain).accessibilityLabel("Remove \(word)")
                        }
                    }
                }
            } header: {
                Text("Your words")
            } footer: {
                Text("Spell them the way they should be typed. Recognition will lean towards them.")
            }

            Section {
                Toggle("Expect names from the project I’m in", isOn: $app.preferences.usesProjectWords)
                FolderPicker(title: "Project", none: "Only the front window’s", folder: $app.preferences.project)
                    .disabled(!app.preferences.usesProjectWords)
            } header: {
                Text("Project")
            } footer: {
                Text("File, type and function names are read from the code on this Mac. The front window’s project is used when the app tells which one it is; otherwise the one chosen here.")
            }

            Section {
                ForEach($app.preferences.snippets) { $snippet in
                    HStack(alignment: .firstTextBaseline) {
                        TextField("Say", text: $snippet.trigger, prompt: Text("my address")).frame(width: 180)
                        Image(systemName: "arrow.right").foregroundStyle(.tertiary)
                        TextField("Type", text: $snippet.text, prompt: Text("What to type"), axis: .vertical).lineLimit(1...6)
                        Button("Delete", systemImage: "trash") {
                            app.preferences.snippets.removeAll { $0.id == snippet.id }
                        }
                        .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
                    }
                    .labelsHidden()
                }
                Button("Add a snippet", systemImage: "plus") {
                    app.preferences.snippets.append(Snippet(trigger: "", text: ""))
                }
            } header: {
                Text("Snippets")
            } footer: {
                Text("Say the phrase on the left, alone or in a sentence, to type the text on the right.")
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Words")
    }

    private func add() {
        let new = word.trimmingCharacters(in: .whitespaces)
        if !new.isEmpty, !app.preferences.words.contains(new) { app.preferences.words.append(new) }
        word = ""
    }
}

/// A different way of writing in each app.
struct StylesView: View {
    @Bindable var app: AppModel

    var body: some View {
        Form {
            if app.preferences.assistant == .off {
                Section {
                    LabeledContent {
                        SettingsLink { Text("Choose an assistant…") }
                    } label: {
                        Text("Styles need an assistant")
                        Text("It rewrites what you say. Without one, text is typed as you said it.")
                    }
                }
            }
            Section {
                ForEach($app.preferences.styles) { $style in
                    VStack(alignment: .leading, spacing: 8) {
                        HStack {
                            AppIcon(bundleID: style.bundleID)
                            Text(style.appName).fontWeight(.medium)
                            Spacer()
                            Button("Delete", systemImage: "trash") {
                                app.preferences.styles.removeAll { $0.id == style.id }
                            }
                            .labelStyle(.iconOnly).buttonStyle(.borderless).foregroundStyle(.secondary)
                        }
                        TextField(
                            "Style", text: $style.instructions, prompt: Text("Short and casual, no full stop at the end"),
                            axis: .vertical
                        )
                        .labelsHidden().lineLimit(2...6)
                    }
                    .padding(.vertical, 4)
                }
                Menu("Add an app", systemImage: "plus") {
                    ForEach(candidates, id: \.bundleIdentifier) { running in
                        Button(running.localizedName ?? "") { add(running) }
                    }
                }
                .fixedSize()
            } header: {
                Text("Styles")
            } footer: {
                Text("Open the app first to see it in the list.")
            }
        }
        .formStyle(.grouped)
        .navigationTitle("Styles")
    }

    private var candidates: [NSRunningApplication] {
        let used = Set(app.preferences.styles.map(\.bundleID))
        return NSWorkspace.shared.runningApplications
            .filter { $0.activationPolicy == .regular && $0.bundleIdentifier.map { !used.contains($0) } == true }
            .sorted { ($0.localizedName ?? "") < ($1.localizedName ?? "") }
    }

    private func add(_ running: NSRunningApplication) {
        guard let id = running.bundleIdentifier else { return }
        app.preferences.styles.append(AppStyle(bundleID: id, appName: running.localizedName ?? id, instructions: ""))
    }
}

private struct AppIcon: View {
    let bundleID: String

    var body: some View {
        if let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: bundleID) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: url.path)).resizable().frame(width: 22, height: 22)
        }
    }
}

struct FolderPicker: View {
    let title: String
    let none: String
    @Binding var folder: URL?

    var body: some View {
        LabeledContent(title) {
            HStack {
                Text(folder.map { ($0.path(percentEncoded: false) as NSString).abbreviatingWithTildeInPath } ?? none)
                    .foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                if folder != nil { Button("Clear") { folder = nil } }
                Button("Choose…") { Self.choose { folder = $0 } }
            }
        }
    }

    static func choose(_ use: (URL) -> Void) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = false
        panel.canCreateDirectories = true
        if panel.runModal() == .OK, let url = panel.url { use(url) }
    }
}

/// Lays views out like words, wrapping at the edge.
struct FlowLayout: Layout {
    var spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(subviews, width: proposal.width ?? .infinity).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (view, point) in zip(subviews, arrange(subviews, width: bounds.width).points) {
            view.place(at: CGPoint(x: bounds.minX + point.x, y: bounds.minY + point.y), proposal: .unspecified)
        }
    }

    private func arrange(_ subviews: Subviews, width: CGFloat) -> (points: [CGPoint], size: CGSize) {
        var points: [CGPoint] = []
        var x: CGFloat = 0, y: CGFloat = 0, row: CGFloat = 0, widest: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                x = 0
                y += row + spacing
                row = 0
            }
            points.append(CGPoint(x: x, y: y))
            x += size.width + spacing
            row = max(row, size.height)
            widest = max(widest, x - spacing)
        }
        return (points, CGSize(width: widest, height: y + row))
    }
}
