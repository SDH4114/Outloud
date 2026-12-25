import AppKit
import SpeechCore

/// The app being dictated into, and what it lets us know.
struct FrontApp {
    let name: String?
    let bundleID: String?
    /// The file or folder its front window shows.
    let document: URL?
    /// The selected text; `nil` when the app doesn't say.
    let selection: String?

    static func current(wantsSelection: Bool = false) -> FrontApp {
        guard let app = NSWorkspace.shared.frontmostApplication else {
            return FrontApp(name: nil, bundleID: nil, document: nil, selection: nil)
        }
        let element = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(element, 0.25)
        var document: URL?
        if let window = copy(element, kAXFocusedWindowAttribute), let path = copy(window as! AXUIElement, kAXDocumentAttribute) as? String {
            document = URL(string: path).flatMap { $0.isFileURL ? $0 : nil }
        }
        var selection: String?
        if wantsSelection, let focused = copy(element, kAXFocusedUIElementAttribute) {
            selection = copy(focused as! AXUIElement, kAXSelectedTextAttribute) as? String
        }
        return FrontApp(name: app.localizedName, bundleID: app.bundleIdentifier, document: document, selection: selection)
    }

    private static func copy(_ element: AXUIElement, _ attribute: String) -> CFTypeRef? {
        var value: CFTypeRef?
        return AXUIElementCopyAttributeValue(element, attribute as CFString, &value) == .success ? value : nil
    }
}

/// Remembers each project's names, so that starting to dictate never waits for the disk.
final class ProjectWords {
    private var known: [URL: (words: [String], at: Date)] = [:]

    /// The names found last time, while a stale or missing list is refreshed for the next one.
    func words(for folder: URL) -> [String] {
        let cached = known[folder]
        if cached.map({ $0.at.timeIntervalSinceNow < -600 }) ?? true {
            known[folder] = (cached?.words ?? [], .now)
            Task {
                let words = await Task.detached(priority: .utility) { ProjectVocabulary.terms(in: folder) }.value
                known[folder] = (words, .now)
            }
        }
        return cached?.words ?? []
    }
}
