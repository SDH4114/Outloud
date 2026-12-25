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
            case "sample": sample(app)
            case "shot": shoot(to: URL(filePath: argument))
            case "quit": NSApp.terminate(nil)
            default: print("Unknown command: \(command)")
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
