#if TRIAL
    import AppKit
    import CoreGraphics
    import SwiftUI

    /// Drives a debug build from outside, for checking it without a microphone, permissions or anyone's
    /// real data. Run with TALKY_TRIAL=<name>, then send commands with scripts/trial.sh.
    enum Trial {
        static let name = ProcessInfo.processInfo.environment["TALKY_TRIAL"]

        static func listen(_ app: AppModel) {
            guard let name else { return }
            DistributedNotificationCenter.default().addObserver(forName: .init("talky.\(name)"), object: nil, queue: .main) { note in
                let command = note.object as? String ?? ""
                MainActor.assumeIsolated { run(command, app) }
            }
        }

        private static func run(_ command: String, _ app: AppModel) {
            let parts = command.split(separator: " ", maxSplits: 1).map(String.init)
            let argument = parts.count > 1 ? parts[1] : ""
            switch parts.first {
            case "press": app.act(purpose(argument), .start)
            case "release": app.act(purpose(argument), .finish)
            case "cancel": app.dictation.discard()
            case "file": app.files.add([URL(filePath: argument)])
            case "download": app.download(app.preferences.model)
            case "use": app.use(argument)
            case "delete-model": app.deleteModel(argument)
            case "type":
                let view = NSTextView()
                for pair in Typist.events(typing: argument.replacing("|", with: "\n")) {
                    // Handed straight to the view: posting keys needs a permission.
                    if let event = pair.first.flatMap(NSEvent.init(cgEvent:)) { view.interpretKeyEvents([event]) }
                }
                print("typed:", view.string.debugDescription, view.string.unicodeScalars.filter { $0.properties.isWhitespace && $0 != " " }.map(\.value))
                fflush(stdout)
            case "setup": app.preferences.finishedSetup = argument == "done"
            case "place": app.place = RootView.Place(rawValue: argument); app.open = nil
            case "open": app.open = app.history.entries.first?.id
            case "look": NSApp.appearance = NSAppearance(named: argument == "dark" ? .darkAqua : .aqua)
            case "inbox": app.preferences.inboxFolder = URL(filePath: argument)
            case "assistant": app.preferences.assistant = .init(rawValue: argument) ?? .off
            case "style":
                // For whichever app is in front, which is the one a dictation would go to.
                let front = FrontApp.current()
                app.preferences.styles = [.init(bundleID: front.bundleID ?? "", appName: front.name ?? "", instructions: argument)]
            case "snippet":
                let halves = argument.split(separator: "=", maxSplits: 1).map(String.init)
                app.preferences.snippets = [.init(trigger: halves[0], text: halves[1])]
            case "translate":
                app.preferences.translateTo = argument
                Task {
                    for source in ["ru", "en", "az"] { print("status", source, argument, await Translator.status(from: source, to: argument)) }
                    let text = "Привет! Встретимся завтра в шесть у входа в парк."
                    do { print("translated:", try await Translator.translate(text, from: "ru", to: argument, with: Assistant(app.preferences))) }
                    catch { print("translate failed:", error.localizedDescription) }
                    fflush(stdout)
                }
            case "set": if let new = app.preferences.changed(argument) { app.preferences = new } else { print("Can't read", argument) }
            case "add-folder": app.addModel(folder: URL(filePath: argument))
            case "add-repo": app.addModel(repository: argument)
            case "show": app.show(argument.isEmpty ? nil : RootView.Place(rawValue: argument))
            case "close": NSApp.windows.filter { $0.isVisible && $0.canBecomeMain }.forEach { $0.performClose(nil) }
            case "state":
                let windows = NSApp.windows.filter(\.isVisible).filter { $0.frame.width > 20 || $0.title == "Item-0" }
                    .map { "\($0.identifier?.rawValue ?? "-"):\($0.title) \($0.frame.debugDescription)" }
                print("policy", NSApp.activationPolicy().rawValue, "windows", windows, "alert", app.alert ?? "-", "model", app.preferences.model,
                    "phase", app.dictation.phase, "dictate", app.preferences.dictate as Any, "entries", app.history.entries.count, "spoken", app.spoken.map(\.code))
                fflush(stdout)
            case "sound": app.show(.sound); app.sound.open(URL(filePath: argument), plays: false)
            case "key": key(argument)
            case "drag":
                // From x y to x y, in points from the window's top left corner.
                guard let window = AppDelegate.window else { break }
                let at = argument.split(separator: " ").compactMap { Double($0) }
                for (type, i) in [(NSEvent.EventType.leftMouseDown, 0), (.leftMouseDragged, 2), (.leftMouseUp, 2)] {
                    let event = NSEvent.mouseEvent(
                        with: type, location: NSPoint(x: at[i], y: window.frame.height - at[i + 1]), modifierFlags: [],
                        timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber, context: nil, eventNumber: 0,
                        clickCount: at.count > 4 ? Int(at[4]) : 1, pressure: 1)
                    event.map { NSApp.postEvent($0, atStart: false) }
                }
            case "size":
                let size = argument.split(separator: " ").compactMap { Double($0) }
                AppDelegate.window?.setContentSize(NSSize(width: size[0], height: size[1]))
            case "select":
                let ends = argument.split(separator: " ").compactMap { Double($0) }.map { Int($0 * 48_000) }
                app.sound.select(ends[0], ends[1])
            case "seek": app.sound.seek(Int((Double(argument) ?? 0) * 48_000))
            case "export": Task { print("exported", await app.sound.export(to: URL(filePath: argument))); fflush(stdout) }
            case "add": app.sound.add(URL(filePath: argument), atEnd: true)
            case "delete-first": app.delete(Set(app.history.entries.prefix(1).map(\.id)))
            case "rename-first": app.history.entries.first.map { app.rename($0, to: argument) }
            case "rename-recording": app.sound.recordings.first.map { app.sound.rename($0, to: argument) }
            case "undelete": app.undelete()
            case "copy-over":
                let paths = argument.split(separator: " ").map { URL(filePath: String($0)) }
                do { try AppModel.copy(paths[0], to: paths[1]); print("copied") } catch { print("copy failed", error) }
            case "sound-state":
                let desk = app.sound!
                print("sound", desk.phase, desk.name, "length", desk.edit.seconds, "clips", desk.edit.clips.count, "head", Double(desk.playhead) / 48_000,
                    "selection", desk.selection.map { "\(Double($0.lowerBound) / 48_000)-\(Double($0.upperBound) / 48_000)" } ?? "-",
                    "playing", desk.isPlaying, "speed", desk.speed, "changed", desk.hasChanges, "notice", desk.notice ?? "-", "recordings", desk.recordings.count,
                    "visible", Double(desk.visible.count) / 48_000, "peak", desk.edit.loudness(0..<desk.edit.count).peak)
                fflush(stdout)
            case "sample": sample(app)
            case "shot": shoot(to: URL(filePath: argument))
            case "answer":
                // 1000 is an alert's first button, 1001 the second, and so on.
                if let window = AppDelegate.window, let sheet = window.attachedSheet { window.endSheet(sheet, returnCode: .init(Int(argument) ?? 0)) }
            case "ask-quit": NSApp.terminate(nil)
            case "quit": app.sound.forget(); NSApp.terminate(nil)
            default: print("Unknown command: \(command)")
            }
        }

        /// Presses keys in the main window, like `⌘Z` or `Space`: the real way in, through the event queue.
        private static func key(_ names: String) {
            guard let window = AppDelegate.window else { return }
            for name in names.split(separator: " ") {
                var flags: NSEvent.ModifierFlags = []
                if name.contains("⌘") { flags.insert(.command) }
                if name.contains("⇧") { flags.insert(.shift) }
                if name.contains("⌥") { flags.insert(.option) }
                let key = name.filter { !"⌘⇧⌥".contains($0) }
                // As if a Russian layout were on: the characters say nothing useful.
                guard let code = (0..<UInt16(128)).first(where: { KeyNames.name($0) == key }),
                    let event = NSEvent.keyEvent(
                        with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                        windowNumber: window.windowNumber, context: nil, characters: "ф", charactersIgnoringModifiers: "ф",
                        isARepeat: false, keyCode: code)
                else { print("No such key:", name); continue }
                NSApp.postEvent(event, atStart: false)
            }
        }

        private static func purpose(_ name: String) -> ShortcutCenter.Purpose {
            switch name { case "inbox": .inbox; case "edit": .edit; default: .dictate }
        }

        private static func sample(_ app: AppModel) {
            app.preferences.words = ["Talky", "WhisperEngine", "Ghostty", "Neovim", "Obsidian", "amikolabs"]
            app.preferences.snippets = [.init(trigger: "my site", text: "https://amikolabs.com")]
            app.preferences.styles = [
                .init(bundleID: "com.apple.mail", appName: "Mail", instructions: "Polite and complete, with a greeting."),
                .init(bundleID: "com.apple.MobileSMS", appName: "Messages", instructions: "Short and casual, no full stop at the end."),
            ]
            app.preferences.languages = ["ru", "en"]
        }

        /// Saves every visible window, glass and all. macOS lets an app picture its own windows without
        /// the screen recording permission, though Swift no longer declares the function.
        private static func shoot(to folder: URL) {
            typealias Capture = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
            guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { return }
            let capture = unsafeBitCast(symbol, to: Capture.self)
            try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            for window in NSApp.windows where window.isVisible && window.frame.width > 200 {
                let name = window is OverlayPanel ? "overlay" : window.title.isEmpty ? "window" : window.title
                guard let image = capture(.null, 8, UInt32(window.windowNumber), 1)?.takeRetainedValue() else { continue }
                let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:])
                try? data?.write(to: folder.appending(path: name + ".png"))
            }
        }
    }
#endif
