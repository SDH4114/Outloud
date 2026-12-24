import AppKit
import SwiftUI

@main
struct NatterApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate
    @Environment(\.openWindow) private var openWindow

    var body: some Scene {
        Window("Natter", id: "main") { RootView(app: delegate.app) }
            .defaultSize(width: 980, height: 680)
            .commands {
                CommandGroup(replacing: .newItem) {
                    Button("Transcribe a File…", action: pick).keyboardShortcut("o")
                }
            }

        Settings { SettingsView(app: delegate.app).tint(.voice) }

        MenuBarExtra {
            Button(delegate.app.dictation.phase == .listening ? "Finish Dictation" : "Start Dictation") {
                delegate.app.toggleDictation()
            }
            Button("Copy Last Text") { delegate.app.history.entries.first.map { delegate.app.paster.copy($0.text) } }
                .disabled(delegate.app.history.entries.isEmpty)
            Button("Transcribe a File…", action: pick)
            Divider()
            Button("Open Natter", action: showWindow)
            SettingsLink { Text("Settings…") }
            Divider()
            Button("Quit Natter") { NSApp.terminate(nil) }
        } label: {
            Image(systemName: delegate.app.dictation.phase == .listening ? "waveform.circle.fill" : "waveform")
        }
    }

    private func showWindow() {
        openWindow(id: "main")
        NSApp.activate()
    }

    private func pick() {
        showWindow()
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.allowedContentTypes = RootView.media
        if panel.runModal() == .OK { delegate.app.files.add(panel.urls) }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    let app = AppModel()

    func applicationDidFinishLaunching(_ notification: Notification) { app.launch() }

    /// Files dropped on the Dock icon, or opened with Natter from the Finder.
    func application(_ application: NSApplication, open urls: [URL]) { app.files.add(urls.filter(\.isFileURL)) }

    /// Stays in the menu bar.
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
}
