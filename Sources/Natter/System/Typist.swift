import AppKit
import Carbon.HIToolbox
import NatterCore

/// Puts text into the front app by typing it. The clipboard isn't involved.
final class Typist {
    private let pasteboard: NSPasteboard = {
        #if TRIAL
            if let name = Trial.name { return NSPasteboard(name: .init(name)) }
        #endif
        return .general
    }()

    /// Returns `false` when macOS doesn't let us press keys.
    func type(_ text: String) async -> Bool {
        #if TRIAL
            // Whatever is in front then belongs to someone who isn't trying Natter out.
            if Trial.name != nil { return false }
        #endif
        guard AXIsProcessTrusted() else { return false }
        for pair in Self.events(typing: text) {
            pair.forEach { $0.post(tap: .cgSessionEventTap) }
            // Some apps drop events that arrive all at once.
            try? await Task.sleep(for: .milliseconds(4))
        }
        return true
    }

    /// Key down and key up for each piece of `text`.
    static func events(typing text: String) -> [[CGEvent]] {
        // Its own source, so that a shortcut key still held down doesn't join in.
        let source = CGEventSource(stateID: .privateState)
        return Keystroke.typing(text).map { stroke in
            [true, false].compactMap { down in
                switch stroke {
                case .lineBreak:
                    let event = CGEvent(keyboardEventSource: source, virtualKey: UInt16(kVK_Return), keyDown: down)
                    event?.flags = .maskShift
                    var unit = UniChar(13)
                    event?.keyboardSetUnicodeString(stringLength: 1, unicodeString: &unit)
                    return event
                case .text(let piece):
                    let event = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                    event?.flags = []
                    let units = Array(piece.utf16)
                    event?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                    return event
                }
            }
        }
    }

    /// For the Copy buttons.
    func copy(_ text: String) {
        pasteboard.clearContents()
        pasteboard.setString(text, forType: .string)
    }

    /// The front app's selected text, by way of ⌘C, for apps that don't share it directly.
    func copySelection() async -> String {
        let before = snapshot()
        let count = pasteboard.changeCount
        press(KeyNames.code(typing: "c") ?? UInt16(kVK_ANSI_C), .maskCommand)
        for _ in 0..<20 where pasteboard.changeCount == count { try? await Task.sleep(for: .milliseconds(20)) }
        guard pasteboard.changeCount != count else { return "" }
        let text = pasteboard.string(forType: .string) ?? ""
        restore(before)
        return text
    }

    private func snapshot() -> [[NSPasteboard.PasteboardType: Data]] {
        (pasteboard.pasteboardItems ?? []).map { item in
            Dictionary(item.types.compactMap { type in item.data(forType: type).map { (type, $0) } }) { a, _ in a }
        }
    }

    private func restore(_ items: [[NSPasteboard.PasteboardType: Data]]) {
        pasteboard.clearContents()
        pasteboard.writeObjects(items.filter { !$0.isEmpty }.map { contents in
            let item = NSPasteboardItem()
            for (type, data) in contents { item.setData(data, forType: type) }
            return item
        })
    }

    private func press(_ key: UInt16, _ flags: CGEventFlags) {
        // Its own source, so that a shortcut key still held down doesn't join in.
        let source = CGEventSource(stateID: .privateState)
        for down in [true, false] {
            let event = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down)
            event?.flags = flags
            event?.post(tap: .cgSessionEventTap)
        }
    }
}
