import AppKit
import Carbon.HIToolbox
import SpeechCore

/// A key that is only ever held with others, used alone.
enum ModifierKey: String, Codable, CaseIterable {
    case rightCommand, rightOption, rightControl, rightShift, function

    var code: UInt16 {
        switch self {
        case .rightCommand: 54
        case .rightOption: 61
        case .rightControl: 62
        case .rightShift: 60
        case .function: 63
        }
    }

    var flag: NSEvent.ModifierFlags {
        switch self {
        case .rightCommand: .command
        case .rightOption: .option
        case .rightControl: .control
        case .rightShift: .shift
        case .function: .function
        }
    }

    var label: String {
        switch self {
        case .rightCommand: "right ⌘"
        case .rightOption: "right ⌥"
        case .rightControl: "right ⌃"
        case .rightShift: "right ⇧"
        case .function: "fn"
        }
    }
}

enum Shortcut: Codable, Hashable {
    struct Modifiers: OptionSet, Codable, Hashable {
        let rawValue: Int
        static let control = Modifiers(rawValue: 1), option = Modifiers(rawValue: 2)
        static let shift = Modifiers(rawValue: 4), command = Modifiers(rawValue: 8)

        init(rawValue: Int) { self.rawValue = rawValue }
        init(_ flags: NSEvent.ModifierFlags) {
            self = []
            if flags.contains(.control) { insert(.control) }
            if flags.contains(.option) { insert(.option) }
            if flags.contains(.shift) { insert(.shift) }
            if flags.contains(.command) { insert(.command) }
        }

        var carbon: UInt32 {
            var result = 0
            if contains(.control) { result |= controlKey }
            if contains(.option) { result |= optionKey }
            if contains(.shift) { result |= shiftKey }
            if contains(.command) { result |= cmdKey }
            return UInt32(result)
        }

        var label: String {
            (contains(.control) ? "⌃" : "") + (contains(.option) ? "⌥" : "") + (contains(.shift) ? "⇧" : "")
                + (contains(.command) ? "⌘" : "")
        }
    }

    case modifier(ModifierKey)
    case keys(code: UInt16, modifiers: Modifiers)

    var isLoneModifier: Bool { if case .modifier = self { true } else { false } }

    var label: String {
        switch self {
        case .modifier(let key): key.label
        case .keys(let code, let modifiers): modifiers.label + KeyNames.name(code)
        }
    }
}

enum KeyNames {
    private static let special: [Int: String] = [
        kVK_Space: "Space", kVK_Return: "↩", kVK_Tab: "⇥", kVK_Delete: "⌫", kVK_Escape: "Escape", kVK_ForwardDelete: "⌦",
        kVK_LeftArrow: "←", kVK_RightArrow: "→", kVK_UpArrow: "↑", kVK_DownArrow: "↓", kVK_Home: "↖", kVK_End: "↘",
        kVK_PageUp: "⇞", kVK_PageDown: "⇟", kVK_F1: "F1", kVK_F2: "F2", kVK_F3: "F3", kVK_F4: "F4", kVK_F5: "F5",
        kVK_F6: "F6", kVK_F7: "F7", kVK_F8: "F8", kVK_F9: "F9", kVK_F10: "F10", kVK_F11: "F11", kVK_F12: "F12",
        kVK_F13: "F13", kVK_F14: "F14", kVK_F15: "F15", kVK_F16: "F16", kVK_F17: "F17", kVK_F18: "F18", kVK_F19: "F19",
    ]

    static func isFunctionKey(_ code: UInt16) -> Bool {
        special[Int(code)].map { $0.hasPrefix("F") } ?? false
    }

    static func name(_ code: UInt16) -> String {
        special[Int(code)] ?? character(code)?.uppercased() ?? "key \(code)"
    }

    /// What a key types on the Latin layout in use.
    static func character(_ code: UInt16) -> String? {
        guard let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?.takeRetainedValue(),
            let pointer = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData)
        else { return nil }
        let data = Unmanaged<CFData>.fromOpaque(pointer).takeUnretainedValue() as Data
        var dead: UInt32 = 0
        var length = 0
        var characters = [UniChar](repeating: 0, count: 4)
        let status = data.withUnsafeBytes {
            UCKeyTranslate(
                $0.bindMemory(to: UCKeyboardLayout.self).baseAddress!, code, UInt16(kUCKeyActionDisplay), 0,
                UInt32(LMGetKbdType()), OptionBits(kUCKeyTranslateNoDeadKeysBit), &dead, 4, &length, &characters)
        }
        guard status == noErr, length > 0 else { return nil }
        let text = String(utf16CodeUnits: characters, count: length).trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? nil : text
    }

    static func code(typing character: String) -> UInt16? {
        (0..<UInt16(128)).first { self.character($0) == character }
    }
}

/// Listens for the app's shortcuts wherever the user is.
///
/// Key combinations go through Carbon hot keys: they need no permission, reach us even while a
/// password field has the keyboard, and aren't also typed into the front app. A lone modifier
/// has to be watched for, which needs the Accessibility permission.
final class ShortcutCenter {
    enum Purpose: UInt32, CaseIterable { case dictate = 1, inbox, edit }

    var onAction: ((Purpose, PressLogic.Action) -> Void)?
    var onHandsFree: (() -> Void)?
    var onEscape: (() -> Void)?

    private var logic: [Purpose: PressLogic] = [:]
    private var modifiers: [Purpose: ModifierKey] = [:]
    private var hotKeys: [EventHotKeyRef] = []
    private var escape: EventHotKeyRef?
    private var cancelKey: Shortcut?
    private var monitors: [Any] = []
    private static let signature: OSType = 0x54_4C_4B_59  // "TLKY"
    private static let escapeID: UInt32 = 99

    init() {
        var events = [
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyPressed)),
            EventTypeSpec(eventClass: OSType(kEventClassKeyboard), eventKind: UInt32(kEventHotKeyReleased)),
        ]
        InstallEventHandler(
            GetApplicationEventTarget(),
            { _, event, context in
                var id = EventHotKeyID()
                GetEventParameter(
                    event, EventParamName(kEventParamDirectObject), EventParamType(typeEventHotKeyID), nil,
                    MemoryLayout<EventHotKeyID>.size, nil, &id)
                let pressed = GetEventKind(event) == UInt32(kEventHotKeyPressed)
                let center = Unmanaged<ShortcutCenter>.fromOpaque(context!).takeUnretainedValue()
                let key = id.id
                MainActor.assumeIsolated { center.hotKey(key, pressed: pressed) }
                return noErr
            }, 2, &events, Unmanaged.passUnretained(self).toOpaque(), nil)
    }

    /// Replaces all shortcuts. Returns those another app has already taken.
    @discardableResult
    func register(_ shortcuts: [Purpose: Shortcut], cancel: Shortcut?, mode: PressLogic.Mode) -> Set<Purpose> {
        hotKeys.forEach { UnregisterEventHotKey($0) }
        hotKeys = []
        modifiers = [:]
        cancelKey = cancel
        logic = shortcuts.mapValues { PressLogic(mode: mode, needsDoubleTap: $0.isLoneModifier) }
        var taken: Set<Purpose> = []
        for (purpose, shortcut) in shortcuts {
            switch shortcut {
            case .modifier(let key): modifiers[purpose] = key
            case .keys(let code, let flags):
                var key: EventHotKeyRef?
                let id = EventHotKeyID(signature: Self.signature, id: purpose.rawValue)
                if RegisterEventHotKey(UInt32(code), flags.carbon, id, GetApplicationEventTarget(), 0, &key) == noErr,
                    let key
                {
                    hotKeys.append(key)
                } else {
                    taken.insert(purpose)
                }
            }
        }
        watchModifiers()
        return taken
    }

    /// The recording ended without the shortcut.
    func reset() { for purpose in logic.keys { logic[purpose]?.reset() } }

    /// Escape, or whatever cancels, is ours only while there is something to cancel: other apps need it too.
    func catchEscape(_ on: Bool) {
        if on, escape == nil, case .keys(let code, let flags) = cancelKey {
            RegisterEventHotKey(
                UInt32(code), flags.carbon, EventHotKeyID(signature: Self.signature, id: Self.escapeID),
                GetApplicationEventTarget(), 0, &escape)
        } else if !on, let key = escape {
            UnregisterEventHotKey(key)
            escape = nil
        }
    }

    /// Call again once Accessibility is granted: monitors made before that stay deaf.
    func watchModifiers() {
        monitors.forEach(NSEvent.removeMonitor)
        monitors = []
        guard !modifiers.isEmpty else { return }
        let mask: NSEvent.EventTypeMask = [.flagsChanged, .keyDown, .leftMouseDown]
        if let global = NSEvent.addGlobalMonitorForEvents(matching: mask, handler: { [weak self] in self?.watch($0) }) {
            monitors.append(global)
        }
        if let local = NSEvent.addLocalMonitorForEvents(matching: mask, handler: { [weak self] in self?.watch($0); return $0 }) {
            monitors.append(local)
        }
    }

    private func hotKey(_ id: UInt32, pressed: Bool) {
        if id == Self.escapeID {
            if pressed { onEscape?() }
        } else if let purpose = Purpose(rawValue: id) {
            // Right ⌥ held for ⌥Space isn't the lone right ⌥. The monitors never see the Space.
            if pressed { for other in modifiers.keys { send(other, logic[other]?.interrupt()) } }
            send(purpose, pressed ? logic[purpose]?.press(at: now) : logic[purpose]?.release(at: now))
        }
    }

    private func watch(_ event: NSEvent) {
        for (purpose, key) in modifiers {
            guard event.type == .flagsChanged else {
                send(purpose, logic[purpose]?.interrupt())
                continue
            }
            if event.keyCode == key.code {
                let others = event.modifierFlags.intersection([.command, .option, .control, .shift]).subtracting(key.flag)
                let down = event.modifierFlags.contains(key.flag)
                if down, !others.isEmpty { continue }
                send(purpose, down ? logic[purpose]?.press(at: now) : logic[purpose]?.release(at: now))
            } else {
                send(purpose, logic[purpose]?.interrupt())
            }
        }
    }

    private var now: TimeInterval { ProcessInfo.processInfo.systemUptime }

    private func send(_ purpose: Purpose, _ action: PressLogic.Action?) {
        if let action { onAction?(purpose, action) }
        if logic[purpose]?.isHandsFree == true { onHandsFree?() }
    }
}
