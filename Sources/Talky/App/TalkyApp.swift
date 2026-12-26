import AppKit
import SwiftUI

@main
struct TalkyApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    private var app: AppModel { delegate.app }

    var body: some Scene {
        Window("Talky", id: "main") { RootView(app: app).modifier(WindowOpener(app: app)) }
            .defaultSize(width: 1020, height: 720)
            .defaultLaunchBehavior(app.startsInBackground ? .suppressed : .presented)
            .restorationBehavior(.disabled)
            .commands {
                CommandGroup(replacing: .newItem) {
                    Button("Transcribe a File…", action: pick).keyboardShortcut("o")
                    Button("Open Sound…", action: openSound).keyboardShortcut("o", modifiers: [.command, .shift])
                }
                CommandGroup(replacing: .appSettings) {
                    Button("Settings…") { app.show(.general) }.keyboardShortcut(",")
                }
            }

        MenuBarExtra(isInserted: Bindable(app).preferences.showsMenuBarIcon) {
            MenuBarMenu(app: app, pick: pick)
        } label: {
            Image(systemName: app.dictation.phase == .listening ? "waveform.circle.fill" : "waveform")
                .modifier(WindowOpener(app: app))
        }
    }

    private func openSound() {
        app.show(.sound)
        app.sound.pick()
    }

    private func pick() {
        app.show()
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = RootView.media
        if panel.runModal() == .OK { app.files.add(panel.urls) }
    }
}

private struct MenuBarMenu: View {
    @Bindable var app: AppModel
    let pick: () -> Void

    var body: some View {
        Button(app.dictation.phase == .listening ? "Finish Dictation" : "Start Dictation") { app.toggleDictation() }
        Button("Copy Last Text") { app.history.entries.first.map { app.typist.copy($0.text) } }
            .disabled(app.history.entries.isEmpty)
        Button("Transcribe a File…", action: pick)
        if app.sound.isPlaying { Button("Pause Sound") { app.sound.pause() } }
        if app.sound.phase == .recording {
            Button("Finish Recording Sound") { app.sound.finishRecording() }
        } else {
            Button("Record Sound") {
                app.show(.sound)
                app.sound.record()
            }
        }
        Divider()
        Picker("Translate to", selection: $app.preferences.translateTo) {
            Text("Off").tag(String?.none)
            ForEach(translations, id: \.self) { Text(languageName($0)).tag(String?.some($0)) }
        }
        Picker("Model", selection: Binding { app.preferences.model } set: { app.use($0) }) {
            ForEach(app.models.filter { if case .ready = app.state(of: $0.id) { true } else { false } }) { Text($0.name).tag($0.id) }
        }
        Divider()
        Button("Open Talky") { app.show() }
        Button("Settings…") { app.show(.general) }
        Divider()
        Button("Quit Talky") { NSApp.terminate(nil) }
    }

    /// A short list for the menu; Settings has them all.
    private var translations: [String] {
        var codes = app.familiarLanguages
        if let chosen = app.preferences.translateTo, !codes.contains(chosen) { codes.append(chosen) }
        return codes.sorted { languageName($0) < languageName($1) }
    }
}

/// Only views can open windows, so the first one to appear lends the app its way of doing it.
private struct WindowOpener: ViewModifier {
    let app: AppModel
    @Environment(\.openWindow) private var openWindow

    func body(content: Content) -> some View {
        content.onAppear { app.openMain = { openWindow(id: "main") } }
    }
}

/// With its window closed the app lives in the menu bar alone; ⌘Q ends it altogether.
final class AppDelegate: NSObject, NSApplicationDelegate {
    let app = AppModel()

    override init() {
        super.init()
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(windowWillClose), name: NSWindow.willCloseNotification, object: nil)
        center.addObserver(self, selector: #selector(windowIsKey), name: NSWindow.didBecomeKeyNotification, object: nil)
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        if app.startsInBackground { NSApp.setActivationPolicy(.accessory) }
    }

    func applicationDidFinishLaunching(_ notification: Notification) { app.launch() }

    /// Files dropped on the Dock icon, or opened with Talky from the Finder.
    func application(_ application: NSApplication, open urls: [URL]) {
        app.show(.files)
        app.files.add(urls.filter(\.isFileURL))
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }

    /// Opened again from the Finder or Spotlight: the way back when the menu bar icon is hidden.
    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows: Bool) -> Bool {
        app.show()
        return true
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        guard app.sound.hasChanges else { return .terminateNow }
        app.show(.sound)
        Task {
            guard await app.sound.settle() else { return }
            app.sound.forget()
            NSApp.terminate(nil)
        }
        return .terminateCancel
    }

    /// Never leave the Mac muted, or a recording without its end.
    func applicationWillTerminate(_ notification: Notification) {
        app.dictation.discard()
        app.sound.forget()
    }

    @objc private func windowIsKey(_ notification: Notification) {
        if let window = notification.object as? NSWindow, Self.isMain(window) { NSApp.setActivationPolicy(.regular) }
    }

    @objc private func windowWillClose(_ notification: Notification) {
        guard let closing = notification.object as? NSWindow, Self.isMain(closing) else { return }
        NSApp.setActivationPolicy(.accessory)
    }

    /// The main window while it's open, also when another app is in front.
    static var window: NSWindow? { NSApp.windows.first { $0.isVisible && isMain($0) } }
    static func isMain(_ window: NSWindow) -> Bool { window.identifier?.rawValue.hasPrefix("main") == true }
}
