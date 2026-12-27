// The few parts of macOS that only speak Swift: Apple's translator and its language model.
// Everything here answers through a C function, once, on any thread.

import AppKit
import Foundation
import FoundationModels
import SwiftUI
import Translation

public typealias Answer = @convention(c) (UnsafeMutableRawPointer?, Bool, UnsafePointer<CChar>?) -> Void

private struct Reply: @unchecked Sendable {
    let context: UnsafeMutableRawPointer?
    let answer: Answer
    func callAsFunction(_ isGood: Bool, _ text: String) { text.withCString { answer(context, isGood, $0) } }
}

private func text(_ pointer: UnsafePointer<CChar>) -> String { String(cString: pointer) }

/// Answers "ready", "download" or "unknown".
@_cdecl("outloud_pair")
public func pair(_ from: UnsafePointer<CChar>, _ to: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?, _ answer: @escaping Answer) {
    let (from, to, reply) = (text(from), text(to), Reply(context: context, answer: answer))
    Task.detached {
        switch await LanguageAvailability().status(from: .init(identifier: from), to: .init(identifier: to)) {
        case .installed: reply(true, "ready")
        case .supported: reply(true, "download")
        default: reply(true, "unknown")
        }
    }
}

/// Codes of the languages Apple's translator knows, with commas between.
@_cdecl("outloud_languages")
public func languages(_ context: UnsafeMutableRawPointer?, _ answer: @escaping Answer) {
    let reply = Reply(context: context, answer: answer)
    Task.detached {
        let found = await LanguageAvailability().supportedLanguages.compactMap { $0.languageCode?.identifier }
        reply(true, Set(found).sorted().joined(separator: ","))
    }
}

@_cdecl("outloud_translate")
public func translate(
    _ words: UnsafePointer<CChar>, _ from: UnsafePointer<CChar>, _ to: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?,
    _ answer: @escaping Answer
) {
    let (words, from, to, reply) = (text(words), text(from), text(to), Reply(context: context, answer: answer))
    Task.detached {
        do {
            let session = TranslationSession(installedSource: .init(identifier: from), target: .init(identifier: to))
            reply(true, try await session.translate(words).targetText)
        } catch {
            reply(false, error.localizedDescription)
        }
    }
}

/// Asks the user and downloads what is missing. Only a view may do that, so an empty one is put in the window for it.
@_cdecl("outloud_download")
@MainActor public func download(
    _ window: UnsafeMutableRawPointer, _ from: UnsafePointer<CChar>, _ to: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?,
    _ answer: @escaping Answer
) {
    let reply = Reply(context: context, answer: answer)
    let window = Unmanaged<NSWindow>.fromOpaque(window).takeUnretainedValue()
    var host: NSView?
    let view = Downloader(from: text(from), to: text(to)) { problem in
        host?.removeFromSuperview()
        host = nil
        reply(problem == nil, problem ?? "")
    }
    host = NSHostingView(rootView: view)
    host?.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
    if let host { window.contentView?.addSubview(host) }
}

private struct Downloader: View {
    let from: String, to: String
    let done: (String?) -> Void
    @State private var configuration: TranslationSession.Configuration?

    var body: some View {
        Color.clear
            .onAppear { configuration = .init(source: .init(identifier: from), target: .init(identifier: to)) }
            .translationTask(configuration) { session in
                nonisolated(unsafe) let session = session
                do {
                    try await session.prepareTranslation()
                    done(nil)
                } catch {
                    done(error.localizedDescription)
                }
            }
    }
}

@_cdecl("outloud_model_ready")
public func modelReady() -> Bool {
    if case .available = SystemLanguageModel(guardrails: .permissiveContentTransformations).availability { true } else { false }
}

@_cdecl("outloud_model_knows")
public func modelKnows(_ language: UnsafePointer<CChar>) -> Bool {
    SystemLanguageModel.default.supportsLocale(Locale(identifier: text(language)))
}

@_cdecl("outloud_model_ask")
public func modelAsk(_ system: UnsafePointer<CChar>, _ user: UnsafePointer<CChar>, _ context: UnsafeMutableRawPointer?, _ answer: @escaping Answer) {
    let (system, user, reply) = (text(system), text(user), Reply(context: context, answer: answer))
    Task.detached {
        do {
            let model = SystemLanguageModel(guardrails: .permissiveContentTransformations)
            let session = LanguageModelSession(model: model, instructions: system)
            reply(true, try await session.respond(to: user, options: GenerationOptions(temperature: 0.2)).content)
        } catch {
            reply(false, error.localizedDescription)
        }
    }
}
