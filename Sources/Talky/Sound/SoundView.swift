import SpeechCore
import SwiftUI

/// Listening to a sound, recording one, and editing it.
struct SoundView: View {
    let app: AppModel
    @State private var keys = KeyWatcher()
    @State private var isRenaming = false

    private var desk: SoundDesk { app.sound }

    var body: some View {
        Group {
            switch desk.phase {
            case .empty: SoundStart(app: app)
            case .opening(let share): opening(share)
            case .recording: RecordingView(desk: desk)
            case .ready: EditorView(desk: desk)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .navigationTitle(desk.phase == .ready ? Text(verbatim: desk.name) : Text("Sound"))
        .navigationSubtitle(desk.hasChanges ? Text("Not exported") : Text(verbatim: ""))
        .toolbar { toolbar }
        .renames($isRenaming, "Rename the recording", from: desk.name) { name in desk.openRecording.map { desk.rename($0, to: name) } }
        .onAppear {
            desk.findRecordings()
            keys.start(desk)
        }
        .onDisappear { keys.stop() }
        .sheet(isPresented: Bindable(desk).showsHelp) { ShortcutSheet { desk.showsHelp = false } }
    }

    private func opening(_ share: Double) -> some View {
        VStack(spacing: 14) {
            ProgressView(value: share > 0 ? share : nil).progressViewStyle(.linear).tint(.voice).frame(width: 240)
            Text("Reading the sound").foregroundStyle(.secondary)
            Button("Cancel") { desk.cancelOpening() }
        }
    }

    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        if desk.phase == .ready {
            ToolbarItem(placement: .navigation) { Button("Close", systemImage: "chevron.left") { desk.close() }.help("Close this sound") }
            ToolbarItemGroup {
                CommandButton(desk: desk, command: .undo)
                CommandButton(desk: desk, command: .redo)
            }
            if desk.openRecording != nil {
                ToolbarItem { Button("Rename…", systemImage: "pencil") { isRenaming = true }.help("Rename…") }
            }
            ToolbarItemGroup {
                CommandButton(desk: desk, command: .help)
                CommandButton(desk: desk, command: .open)
                CommandButton(desk: desk, command: .transcribe)
            }
            ToolbarItem {
                if let share = desk.exporting {
                    ProgressView(value: share).progressViewStyle(.circular).controlSize(.small).padding(.horizontal, 10)
                } else {
                    CommandButton(desk: desk, command: .export).labelStyle(.titleAndIcon)
                }
            }
        }
    }
}

/// A button for a command, with its key in the tooltip.
private struct CommandButton: View {
    let desk: SoundDesk
    let command: SoundCommand

    var body: some View {
        Button(command.title, systemImage: command.symbol) { desk.perform(command) }
            .disabled(!desk.can(command))
            .help(command.help)
    }
}

// MARK: - Start

private struct SoundStart: View {
    let app: AppModel
    private var desk: SoundDesk { app.sound }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 28) {
                VStack(alignment: .leading, spacing: 10) {
                    Strip(icon: "play.fill", action: "Open a sound or video", press: { desk.perform(.open) }) {
                        Text("Drop a video or audio file")
                    } hint: {
                        Text("It plays at once, and can be cut and improved. The file itself never changes.")
                    } side: {
                        KeyCap("⌘O")
                    }
                    Strip(icon: "mic.fill", action: "Record", press: { desk.perform(.record) }) {
                        Text("Record")
                    } hint: {
                        Text(app.canHear ? "Just the sound, in full quality, without turning it into text." : "Allow the microphone in System Settings")
                    } side: {
                        KeyCap("R")
                    }
                }
                if !desk.recordings.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Your recordings").font(.headline).padding(.leading, 12).padding(.bottom, 4)
                        ForEach(desk.recordings) { RecordingRow(app: app, recording: $0) }
                    }
                }
            }
            .frame(maxWidth: 760)
            .padding(.horizontal, 28).padding(.vertical, 20)
            .frame(maxWidth: .infinity)
        }
    }
}

private struct RecordingRow: View {
    let app: AppModel
    let recording: SoundDesk.Recording
    @State private var isHovered = false
    @State private var isRenaming = false

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: "play.circle.fill").font(.title2).foregroundStyle(isHovered ? AnyShapeStyle(Color.voice) : AnyShapeStyle(.tertiary))
            if recording.isNamed { Text(verbatim: recording.name).lineLimit(1).truncationMode(.middle) }
            Text(recording.date, format: .dateTime.day().month(.wide).hour().minute())
                .foregroundStyle(recording.isNamed ? .secondary : .primary).lineLimit(1).layoutPriority(1)
            Spacer()
            Text(SoundClock.text(Int(recording.seconds * Double(SoundSource.rate)), decimals: 0)).monospacedDigit().foregroundStyle(.secondary)
            if isHovered {
                Button("Rename…", systemImage: "pencil") { isRenaming = true }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).help("Rename…")
                Button("Export a copy…", systemImage: "square.and.arrow.up") { app.exportCopy(of: recording.url) }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).help("Export a copy…")
                Button("Move to Trash", systemImage: "trash") { app.sound.trash(recording) }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).help("Move to Trash")
            }
            Menu("More", systemImage: "ellipsis") { actions }
                .labelStyle(.iconOnly).menuStyle(.button).buttonStyle(.borderless).menuIndicator(.hidden).fixedSize()
        }
        .padding(.horizontal, 12).padding(.vertical, 9)
        .background(isHovered ? AnyShapeStyle(.quaternary.opacity(0.5)) : AnyShapeStyle(.clear), in: .rect(cornerRadius: 12))
        .contentShape(.rect)
        .onHover { isHovered = $0 }
        .onTapGesture { app.sound.open(recording.url) }
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isButton)
        .contextMenu { actions }
        .renames($isRenaming, "Rename the recording", from: recording.name) { app.sound.rename(recording, to: $0) }
    }

    @ViewBuilder private var actions: some View {
        Button("Open", systemImage: "play") { app.sound.open(recording.url) }
        Button("Rename…", systemImage: "pencil") { isRenaming = true }
        Button("Get the text", systemImage: "text.quote") {
            app.files.add([recording.url])
            app.show(.files)
        }
        Button("Export a copy…", systemImage: "square.and.arrow.up") { app.exportCopy(of: recording.url) }
        Button("Show in Finder", systemImage: "folder") { NSWorkspace.shared.activateFileViewerSelecting([recording.url]) }
        Divider()
        Button("Move to Trash", systemImage: "trash", role: .destructive) { app.sound.trash(recording) }
    }
}

// MARK: - Recording

private struct RecordingView: View {
    let desk: SoundDesk

    var body: some View {
        VStack(spacing: 28) {
            VStack(spacing: 8) {
                Text(SoundClock.text(Int(desk.recorded * Double(SoundSource.rate))))
                    .font(.system(size: 56, weight: .medium, design: .rounded))
                if let place = desk.recordsInto {
                    Group {
                        if !place.isEmpty {
                            Text("Replaces \(SoundClock.text(place.lowerBound)) – \(SoundClock.text(place.upperBound)), \(SoundClock.text(place.count)) long")
                        } else if place.lowerBound == desk.edit.count {
                            Text("Goes on at the end")
                        } else {
                            Text("Goes in at \(SoundClock.text(place.lowerBound))")
                        }
                    }
                    .foregroundStyle(.secondary)
                }
            }
            .monospacedDigit()
            GeometryReader { space in
                Waveform(levels: Array(desk.levels.suffix(Int(space.size.width / 5))), width: 3, spacing: 2)
            }
            .frame(height: 140)
            VStack(spacing: 10) {
                RoundButton(symbol: "stop.fill", size: 64, title: String(localized: "Finish")) { desk.finishRecording() }
                HStack(spacing: 6) {
                    KeyCap("R")
                    Text("finishes the recording")
                    Button { desk.cancelRecording() } label: {
                        HStack(spacing: 6) {
                            KeyCap("Esc")
                            Text("throws it away")
                        }
                    }
                    .buttonStyle(.plain).padding(.leading, 12)
                }
                .font(.callout).foregroundStyle(.secondary)
            }
        }
        .padding(40)
    }
}

private struct RoundButton: View {
    let symbol: String
    let size: CGFloat
    let title: String
    let press: () -> Void

    var body: some View {
        Button(action: press) {
            Image(systemName: symbol).font(.system(size: size * 0.38, weight: .semibold)).foregroundStyle(.white)
                .contentTransition(.symbolEffect(.replace.downUp))
                .frame(width: size, height: size).background(Color.voice, in: .circle)
        }
        .buttonStyle(PressableStyle())
        .accessibilityLabel(title)
    }
}

// MARK: - Editor

private struct EditorView: View {
    let desk: SoundDesk

    var body: some View {
        VStack(spacing: 18) {
            VStack(spacing: 0) {
                WaveView(
                    desk: desk, edit: desk.edit, visible: desk.visible, selection: desk.selection, playhead: desk.playhead, isPlaying: desk.isPlaying)
                    .frame(minHeight: 150)
                    .overlay { if desk.edit.count == 0 { Text("Nothing is left. ⌘Z brings it back.").foregroundStyle(.secondary) } }
                Divider()
                WaveOverview(desk: desk).frame(height: 40).padding(.vertical, 4)
                Divider()
                status.padding(.horizontal, 14).padding(.vertical, 8)
            }
            .background(.background.secondary.opacity(0.6), in: .rect(cornerRadius: 14))
            .clipShape(.rect(cornerRadius: 14))
            .overlay(RoundedRectangle(cornerRadius: 14).strokeBorder(.separator))

            ViewThatFits(in: .horizontal) {
                ToolRow(desk: desk, isCompact: false)
                ToolRow(desk: desk, isCompact: true)
            }
            Transport(desk: desk)
        }
        .padding(.horizontal, 24).padding(.top, 14).padding(.bottom, 20)
    }

    private var status: some View {
        HStack(spacing: 10) {
            Group {
                if let notice = desk.notice {
                    Text(notice).foregroundStyle(.primary)
                } else if let selection = desk.selection {
                    Text("\(SoundClock.text(selection.lowerBound)) – \(SoundClock.text(selection.upperBound))  ·  \(SoundClock.text(selection.count)) selected")
                } else {
                    Text("Drag to select. Double-click selects a phrase.")
                }
            }
            .monospacedDigit().lineLimit(1)
            Spacer()
            ForEach([SoundCommand.zoomOut, .zoomToFit, .zoomIn], id: \.self) { command in
                CommandButton(desk: desk, command: command).labelStyle(.iconOnly).buttonStyle(.borderless)
            }
        }
        .font(.callout).foregroundStyle(.secondary)
    }
}

private struct ToolRow: View {
    let desk: SoundDesk
    let isCompact: Bool
    private static let groups: [[SoundCommand]] = [
        [.keep, .delete, .silence], [.fadeIn, .fadeOut], [.quieter, .louder, .normalise], [.shortenPauses],
    ]

    var body: some View {
        HStack(spacing: isCompact ? 6 : 12) {
            HStack(spacing: 0) {
                ToolButton(desk: desk, command: .record, isCompact: isCompact)
                Menu {
                    ForEach([SoundCommand.record, .recordAtEnd, .addFile, .addFileAtEnd], id: \.self) { command in
                        if command == .addFile { Divider() }
                        Button("\(command == .record ? SoundCommand.record.title(in: desk) : command.title)  \(command.keys[0].label)", systemImage: command.symbol) {
                            desk.perform(command)
                        }
                    }
                } label: {
                    ToolLabel(title: String(localized: "Add"), symbol: "plus", isCompact: isCompact)
                }
                .menuStyle(.button).buttonStyle(PressableStyle()).menuIndicator(.hidden)
                .help("Record or add a file, here or at the end").accessibilityLabel("Add")
            }
            .background(.background.secondary.opacity(0.6), in: .rect(cornerRadius: 12))
            .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.separator))
            ForEach(Self.groups, id: \.self) { group in
                HStack(spacing: 0) {
                    ForEach(group, id: \.self) { ToolButton(desk: desk, command: $0, isCompact: isCompact) }
                }
                .background(.background.secondary.opacity(0.6), in: .rect(cornerRadius: 12))
                .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.separator))
            }
        }
    }
}

private struct ToolButton: View {
    let desk: SoundDesk
    let command: SoundCommand
    let isCompact: Bool
    @State private var isHovered = false

    var body: some View {
        Button { desk.perform(command) } label: {
            ZStack {
                // Both names take up room, so that nothing jumps when one replaces the other.
                if command == .record { ToolLabel(title: SoundCommand.recordOver, symbol: "", isCompact: isCompact).hidden() }
                ToolLabel(title: command.title(in: desk), symbol: command.symbol, isCompact: isCompact)
            }
            .foregroundStyle(command == .record ? AnyShapeStyle(Color.voice) : AnyShapeStyle(.primary))
            .background(.primary.opacity(isHovered && desk.can(command) ? 0.08 : 0), in: .rect(cornerRadius: 12))
            .contentShape(.rect)
        }
        .buttonStyle(PressableStyle())
        .disabled(!desk.can(command))
        .opacity(desk.can(command) ? 1 : 0.35)
        .onHover { isHovered = $0 }
        .help(command.help)
        .accessibilityLabel(command.title(in: desk))
    }
}

private struct ToolLabel: View {
    let title: String
    let symbol: String
    let isCompact: Bool

    var body: some View {
        VStack(spacing: 5) {
            Image(systemName: symbol).font(.system(size: 15, weight: .medium)).frame(height: 18)
            if !isCompact { Text(title).font(.caption).lineLimit(1).fixedSize() }
        }
        .padding(.horizontal, 8).frame(minWidth: isCompact ? 36 : 54).frame(height: isCompact ? 36 : 52)
        .contentShape(.rect)
    }
}

private extension SoundCommand {
    static var recordOver: String { String(localized: "Re-record") }
    /// Recording with something selected replaces it.
    func title(in desk: SoundDesk) -> String { self == .record && desk.selection != nil ? Self.recordOver : title }
}

private struct Transport: View {
    let desk: SoundDesk

    var body: some View {
        HStack(spacing: 0) {
            TimeLabel(desk: desk).frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: 18) {
                button(.toStart)
                button(.back)
                RoundButton(symbol: desk.isPlaying ? "pause.fill" : "play.fill", size: 52, title: SoundCommand.play.title) { desk.perform(.play) }
                    .help(SoundCommand.play.help).disabled(!desk.can(.play))
                button(.forward)
                button(.toEnd)
            }
            HStack(spacing: 14) {
                Button(SoundCommand.loop.title, systemImage: SoundCommand.loop.symbol) { desk.perform(.loop) }
                    .labelStyle(.iconOnly).buttonStyle(.borderless).font(.title3)
                    .foregroundStyle(desk.loops ? AnyShapeStyle(Color.voice) : AnyShapeStyle(.secondary))
                    .help(SoundCommand.loop.help).accessibilityAddTraits(desk.loops ? .isSelected : [])
                Menu {
                    Picker("Speed", selection: Binding { desk.speed } set: { desk.setSpeed($0) }) {
                        ForEach(SoundDesk.speeds, id: \.self) { Text(Self.name($0)).tag($0) }
                    }
                    .pickerStyle(.inline).labelsHidden()
                } label: {
                    Text(Self.name(desk.speed)).monospacedDigit()
                }
                .menuStyle(.button).buttonStyle(.bordered).fixedSize().help("Speed ([ and ])")
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
        }
    }

    private func button(_ command: SoundCommand) -> some View {
        CommandButton(desk: desk, command: command).labelStyle(.iconOnly).buttonStyle(.borderless).font(.title3).foregroundStyle(.secondary)
    }

    private static func name(_ speed: Double) -> String { speed.formatted(.number.precision(.fractionLength(0...2))) + "×" }
}

/// On its own, since it changes with every frame while playing.
private struct TimeLabel: View {
    let desk: SoundDesk

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(SoundClock.text(desk.playhead)).font(.system(size: 26, weight: .medium, design: .rounded))
            Text("of \(SoundClock.text(desk.edit.count))").font(.callout).foregroundStyle(.secondary)
        }
        .monospacedDigit()
        .accessibilityElement(children: .combine)
    }
}

// MARK: - Shortcuts

private struct ShortcutSheet: View {
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 20) {
            HStack {
                Text("Shortcuts").font(.title2.weight(.semibold))
                Spacer()
                Button("Done", action: close).keyboardShortcut(.defaultAction)
            }
            HStack(alignment: .top, spacing: 36) {
                ForEach([0..<2, 2..<4, 4..<7], id: \.self) { column in
                    VStack(alignment: .leading, spacing: 22) {
                        ForEach(column, id: \.self) { group(SoundCommand.groups[$0]) }
                    }
                }
            }
            Text("Scroll to move along the sound, pinch or ⌘-scroll to zoom, ⇧-click to extend the selection. Volume and fades change the selection, or everything when nothing is selected; a fade then takes 1 second.")
                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
        .padding(28).frame(width: 860)
        .onExitCommand(perform: close)
    }

    private func group(_ group: (title: LocalizedStringKey, commands: [SoundCommand])) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            Text(group.title).font(.headline).padding(.bottom, 2)
            ForEach(group.commands, id: \.self) { command in
                HStack {
                    Text(command.title).foregroundStyle(.secondary)
                    Spacer(minLength: 12)
                    KeyCap(command.keys[0].label)
                }
            }
        }
        .frame(maxWidth: .infinity)
    }
}

/// Hears keys while the sound page is up. Not a menu's shortcuts: letters on their own would then be
/// taken from every text field, and wouldn't work with a Russian layout.
private final class KeyWatcher {
    private var monitor: Any?

    func start(_ desk: SoundDesk) {
        stop()
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak desk] event in
            guard let desk, let window = event.window, AppDelegate.isMain(window), window.attachedSheet == nil,
                !(window.firstResponder is NSText), let key = SoundCommand.Key(event), let command = SoundCommand.byKey[key]
            else { return event }
            // Holding a key down repeats moves, not edits.
            if event.isARepeat, !command.repeats { return nil }
            return desk.perform(command) || !key.command ? nil : event
        }
    }

    func stop() {
        monitor.map(NSEvent.removeMonitor)
        monitor = nil
    }
}
