import SpeechCore
import SwiftUI

/// A page of settings: titled cards of rows.
struct SettingsPage<Content: View>: View {
    let title: LocalizedStringKey
    /// Leads back to the page this one belongs to.
    var back: (() -> Void)?
    @ViewBuilder let content: Content

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 26) { content }
                .frame(maxWidth: 760, alignment: .leading)
                .padding(.horizontal, 28).padding(.vertical, 20)
                .frame(maxWidth: .infinity)
        }
        .navigationTitle(title)
        .toolbar {
            if let back {
                ToolbarItem(placement: .navigation) {
                    Button("Settings", systemImage: "chevron.left", action: back).help("Back to Settings").keyboardShortcut("[")
                }
            }
        }
    }
}

/// Leads to a page with more.
struct PageRow: View {
    let title: LocalizedStringKey
    let detail: LocalizedStringKey
    let icon: String
    let open: () -> Void

    var body: some View {
        Button(action: open) {
            HStack(spacing: 12) {
                Image(systemName: icon).foregroundStyle(.secondary).frame(width: 20)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title)
                    Text(detail).font(.caption).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(.tertiary)
            }
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
    }
}

struct SettingsCard<Content: View>: View {
    let title: LocalizedStringKey
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title).textCase(.uppercase).font(.caption.weight(.medium)).kerning(0.6)
                .foregroundStyle(.secondary).padding(.leading, 4)
                .accessibilityAddTraits(.isHeader)
            VStack(spacing: 0) {
                Group(subviews: content) { rows in
                    ForEach(rows) { row in
                        if row.id != rows.first?.id { Divider() }
                        row.padding(.horizontal, 16).padding(.vertical, 11).frame(minHeight: 46)
                    }
                }
            }
            .background(.background.secondary.opacity(0.6), in: .rect(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.separator))
        }
    }
}

/// A name, an explanation behind the “i”, and the control on the right.
struct SettingRow<Control: View>: View {
    let title: LocalizedStringKey
    let info: LocalizedStringKey
    var note: LocalizedStringKey?
    var isWarning = false
    @ViewBuilder let control: Control

    var body: some View {
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(title)
                    InfoButton(text: info)
                }
                if let note { Text(note).font(.caption).foregroundStyle(isWarning ? AnyShapeStyle(.red) : AnyShapeStyle(.secondary)) }
            }
            Spacer(minLength: 16)
            control.labelsHidden()
        }
    }
}

struct InfoButton: View {
    let text: LocalizedStringKey
    @State private var isOpen = false

    var body: some View {
        Button("About this setting", systemImage: "info.circle") { isOpen.toggle() }
            .labelStyle(.iconOnly).buttonStyle(.plain).foregroundStyle(.tertiary)
            .help(Text(text))
            .popover(isPresented: $isOpen, arrowEdge: .bottom) {
                Text(text).font(.callout).fixedSize(horizontal: false, vertical: true).frame(width: 260, alignment: .leading).padding(14)
            }
    }
}

struct ToggleRow: View {
    let title: LocalizedStringKey
    let info: LocalizedStringKey
    @Binding var isOn: Bool

    var body: some View {
        SettingRow(title: title, info: info) { Toggle(title, isOn: $isOn).toggleStyle(.switch).tint(.voice) }
    }
}

/// A menu of choices, all of the same width so that a card lines up.
struct ChoiceRow<Value: Hashable, Choices: View>: View {
    let title: LocalizedStringKey
    let info: LocalizedStringKey
    var note: LocalizedStringKey?
    @Binding var selection: Value
    @ViewBuilder let choices: Choices

    var body: some View {
        SettingRow(title: title, info: info, note: note) {
            Picker(title, selection: $selection) { choices }.fixedSize().frame(minWidth: 0, alignment: .trailing)
        }
    }
}

struct ResetButton<Value: Equatable>: View {
    @Binding var value: Value
    let standard: Value

    var body: some View {
        Button("Back to the default", systemImage: "arrow.counterclockwise") { value = standard }
            .labelStyle(.iconOnly).buttonStyle(.borderless).help("Back to the default")
            .disabled(value == standard).opacity(value == standard ? 0.3 : 1)
    }
}

/// Click, then press the new shortcut.
struct ShortcutField: View {
    @Binding var shortcut: Shortcut?
    /// Whether a key may stand alone, Escape included. It must not for a shortcut that is always on.
    var allowsPlainKeys = false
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

    private var label: String {
        monitor != nil ? String(localized: "Press keys…") : shortcut?.label ?? String(localized: "Set…")
    }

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
        if !allowsPlainKeys {
            if event.keyCode == 53, modifiers.isEmpty { return stop() }
            // A plain letter can't be a shortcut: it would no longer type.
            guard KeyNames.isFunctionKey(event.keyCode) || !modifiers.subtracting(.shift).isEmpty else { return }
        }
        choose(.keys(code: event.keyCode, modifiers: modifiers))
    }

    /// A modifier counts alone when it is pressed and let go with nothing in between.
    private func modifierChanged(_ event: NSEvent) {
        guard !allowsPlainKeys, let key = ModifierKey.allCases.first(where: { $0.code == event.keyCode }) else { return held = nil }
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

struct PermissionRows: View {
    let app: AppModel

    var body: some View {
        row("Microphone", "To hear you", app.canHear, app.askForMicrophone)
        row("Accessibility", "To type for you and notice the shortcut", app.canType, app.askForAccessibility)
    }

    private func row(
        _ title: LocalizedStringKey, _ why: LocalizedStringKey, _ granted: Bool, _ ask: @escaping () -> Void
    ) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                Text(why).font(.caption).foregroundStyle(.secondary)
            }
            Spacer()
            if granted {
                Label("Allowed", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
            } else {
                Button("Allow…", action: ask)
            }
        }
    }
}

extension View {
    /// Asks for a new name.
    func renames(_ isAsking: Binding<Bool>, _ title: LocalizedStringKey, from name: String, to save: @escaping (String) -> Void) -> some View {
        modifier(Renaming(isAsking: isAsking, title: title, name: name, save: save))
    }
}

private struct Renaming: ViewModifier {
    @Binding var isAsking: Bool
    let title: LocalizedStringKey
    let name: String
    let save: (String) -> Void
    @State private var text = ""

    func body(content: Content) -> some View {
        content
            .onChange(of: isAsking) { if isAsking { text = name } }
            .alert(title, isPresented: $isAsking) {
                TextField("Name", text: $text)
                Button("Rename") { save(text) }
                Button("Cancel", role: .cancel) {}
            }
    }
}
