import AppKit
import SwiftUI

/// Everything the sound page can do, with the keys for it. Buttons, tooltips, the list of shortcuts
/// and the keyboard all read from here.
enum SoundCommand: CaseIterable {
    case play, record, back, forward, backABit, forwardABit, toStart, toEnd, loop, slower, faster
    case selectAll, selectNone, selectFrom, selectTo, extendBack, extendForward
    case delete, keep, silence, fadeIn, fadeOut, louder, quieter, normalise, shortenPauses
    case cut, copy, paste, duplicate, undo, redo
    case zoomIn, zoomOut, zoomToSelection, zoomToFit
    case open, export, transcribe, help
    case recordAtEnd, addFile, addFileAtEnd

    struct Key: Hashable {
        let name: String
        var command = false, shift = false, option = false

        init(_ name: String, command: Bool = false, shift: Bool = false, option: Bool = false) {
            self.name = name
            self.command = command
            self.shift = shift
            self.option = option
        }

        /// Named after the Latin layout in use, so that letters work while typing in Russian.
        init?(_ event: NSEvent) {
            let modifiers = event.modifierFlags.intersection([.command, .shift, .option, .control])
            if modifiers.contains(.control) { return nil }
            self.init(
                KeyNames.name(event.keyCode), command: modifiers.contains(.command), shift: modifiers.contains(.shift),
                option: modifiers.contains(.option))
        }

        var label: String {
            (option ? "⌥" : "") + (shift ? "⇧" : "") + (command ? "⌘" : "")
                + (name == "Space" ? String(localized: "Space") : name == "Escape" ? "Esc" : name)
        }
    }

    /// The first one is shown; the others are for habit's sake.
    var keys: [Key] {
        switch self {
        case .play: [.init("Space")]
        case .record: [.init("R")]
        case .back: [.init("←")]
        case .forward: [.init("→")]
        case .backABit: [.init("←", option: true)]
        case .forwardABit: [.init("→", option: true)]
        case .toStart: [.init("←", command: true), .init("↖")]
        case .toEnd: [.init("→", command: true), .init("↘")]
        case .loop: [.init("L")]
        case .slower: [.init("[")]
        case .faster: [.init("]")]
        case .selectAll: [.init("A", command: true)]
        case .selectNone: [.init("Escape")]
        case .selectFrom: [.init("I")]
        case .selectTo: [.init("O")]
        case .extendBack: [.init("←", shift: true)]
        case .extendForward: [.init("→", shift: true)]
        case .delete: [.init("⌫"), .init("⌦")]
        case .keep: [.init("T")]
        case .silence: [.init("M")]
        case .fadeIn: [.init("F")]
        case .fadeOut: [.init("G")]
        case .louder: [.init("↑")]
        case .quieter: [.init("↓")]
        case .normalise: [.init("N")]
        case .shortenPauses: [.init("P")]
        case .cut: [.init("X", command: true)]
        case .copy: [.init("C", command: true)]
        case .paste: [.init("V", command: true)]
        case .duplicate: [.init("D", command: true)]
        case .undo: [.init("Z", command: true)]
        case .redo: [.init("Z", command: true, shift: true)]
        case .zoomIn: [.init("="), .init("=", command: true), .init("=", shift: true)]
        case .zoomOut: [.init("-"), .init("-", command: true)]
        case .zoomToSelection: [.init("Z")]
        case .zoomToFit: [.init("0"), .init("0", command: true)]
        case .open: [.init("O", command: true)]
        case .export: [.init("S", command: true)]
        case .transcribe: [.init("↩", command: true)]
        case .help: [.init("H")]
        case .recordAtEnd: [.init("R", shift: true)]
        case .addFile: [.init("A")]
        case .addFileAtEnd: [.init("A", shift: true)]
        }
    }

    var title: String {
        switch self {
        case .play: String(localized: "Play or pause")
        case .record: String(localized: "Record")
        case .back: String(localized: "Back 1 second")
        case .forward: String(localized: "Forward 1 second")
        case .backABit: String(localized: "Back 0.1 seconds")
        case .forwardABit: String(localized: "Forward 0.1 seconds")
        case .toStart: String(localized: "To the start")
        case .toEnd: String(localized: "To the end")
        case .loop: String(localized: "Repeat")
        case .slower: String(localized: "Slower")
        case .faster: String(localized: "Faster")
        case .selectAll: String(localized: "Select all")
        case .selectNone: String(localized: "Clear the selection")
        case .selectFrom: String(localized: "Start the selection here")
        case .selectTo: String(localized: "End the selection here")
        case .extendBack: String(localized: "Select backwards")
        case .extendForward: String(localized: "Select forwards")
        case .delete: String(localized: "Delete")
        case .keep: String(localized: "Trim")
        case .silence: String(localized: "Silence")
        case .fadeIn: String(localized: "Fade in")
        case .fadeOut: String(localized: "Fade out")
        case .louder: String(localized: "Louder")
        case .quieter: String(localized: "Quieter")
        case .normalise: String(localized: "Normalise")
        case .shortenPauses: String(localized: "Cut pauses")
        case .cut: String(localized: "Cut")
        case .copy: String(localized: "Copy")
        case .paste: String(localized: "Paste")
        case .duplicate: String(localized: "Duplicate")
        case .undo: String(localized: "Undo")
        case .redo: String(localized: "Redo")
        case .zoomIn: String(localized: "Zoom in")
        case .zoomOut: String(localized: "Zoom out")
        case .zoomToSelection: String(localized: "Zoom to the selection")
        case .zoomToFit: String(localized: "Show everything")
        case .open: String(localized: "Open a sound or video")
        case .export: String(localized: "Export")
        case .transcribe: String(localized: "Get the text")
        case .help: String(localized: "Shortcuts")
        case .recordAtEnd: String(localized: "Record at the end")
        case .addFile: String(localized: "Add a file here")
        case .addFileAtEnd: String(localized: "Add a file at the end")
        }
    }

    /// More than the title says, for tooltips.
    private var detail: String? {
        switch self {
        case .record: String(localized: "Records over the selection, or adds at the playhead when nothing is selected")
        case .keep: String(localized: "Keeps only what’s selected")
        case .louder: String(localized: "2 dB louder")
        case .quieter: String(localized: "2 dB quieter")
        case .normalise: String(localized: "Brings speech to a good volume without distorting it")
        case .shortenPauses: String(localized: "Shortens every pause longer than 0.7 seconds")
        case .loop: String(localized: "Repeats the selection, or everything")
        default: nil
        }
    }

    var help: String {
        let name = title + (keys.first.map { " (\($0.label))" } ?? "")
        return detail.map { name + "\n" + $0 } ?? name
    }

    var symbol: String {
        switch self {
        case .record: "record.circle"
        case .back: "gobackward"
        case .forward: "goforward"
        case .toStart: "backward.end.fill"
        case .toEnd: "forward.end.fill"
        case .loop: "repeat"
        case .delete: "trash"
        case .keep: "crop"
        case .silence: "speaker.slash"
        case .fadeIn: "arrow.up.right"
        case .fadeOut: "arrow.down.right"
        case .louder: "speaker.plus"
        case .quieter: "speaker.minus"
        case .normalise: "waveform.badge.checkmark"
        case .shortenPauses: "arrow.right.and.line.vertical.and.arrow.left"
        case .undo: "arrow.uturn.backward"
        case .redo: "arrow.uturn.forward"
        case .zoomIn: "plus.magnifyingglass"
        case .zoomOut: "minus.magnifyingglass"
        case .zoomToFit: "arrow.left.and.right"
        case .open: "folder"
        case .export: "square.and.arrow.up"
        case .transcribe: "text.quote"
        case .help: "keyboard"
        case .recordAtEnd: "record.circle"
        case .addFile, .addFileAtEnd: "waveform.badge.plus"
        default: "play.fill"
        }
    }

    /// Whether holding the key down goes on doing it.
    var repeats: Bool {
        switch self {
        case .back, .forward, .backABit, .forwardABit, .extendBack, .extendForward, .zoomIn, .zoomOut, .louder, .quieter, .undo, .redo: true
        default: false
        }
    }

    static let groups: [(title: LocalizedStringKey, commands: [SoundCommand])] = [
        ("Playback", [.play, .back, .forward, .backABit, .forwardABit, .toStart, .toEnd, .loop, .slower, .faster]),
        ("Selecting", [.selectAll, .selectNone, .selectFrom, .selectTo, .extendBack, .extendForward]),
        ("Edits", [.delete, .keep, .silence, .cut, .copy, .paste, .duplicate, .undo, .redo]),
        ("Volume", [.louder, .quieter, .normalise, .fadeIn, .fadeOut, .shortenPauses]),
        ("View", [.zoomIn, .zoomOut, .zoomToSelection, .zoomToFit]),
        ("Adding", [.record, .recordAtEnd, .addFile, .addFileAtEnd]),
        ("File", [.open, .export, .transcribe, .help]),
    ]

    static let byKey: [Key: SoundCommand] = Dictionary(
        allCases.flatMap { command in command.keys.map { ($0, command) } }, uniquingKeysWith: { first, _ in first })
}
