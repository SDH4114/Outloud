import Foundation
import FoundationModels
import SpeechCore
import Security

/// Rewrites text on request: Apple's on-device model, or any server that speaks OpenAI's chat format.
struct Assistant {
    enum Failure: LocalizedError {
        case off, unavailable(String), server(Int, String), empty

        var errorDescription: String? {
            switch self {
            case .off: String(localized: "Choose an assistant in Settings to use this.")
            case .unavailable(let why): why
            case .server(let code, let message): String(localized: "The assistant’s server answered \(code): \(message)")
            case .empty: String(localized: "The assistant answered with nothing.")
            }
        }
    }

    let kind: Preferences.Assistant
    let server: String
    let model: String

    init(_ preferences: Preferences) {
        kind = preferences.assistant
        server = preferences.serverURL
        model = preferences.serverModel
    }

    var isOn: Bool { kind != .off }

    func answer(_ prompt: (system: String, user: String)) async throws -> String {
        let raw: String
        switch kind {
        case .off: throw Failure.off
        case .apple:
            let system = SystemLanguageModel(guardrails: .permissiveContentTransformations)
            guard case .available = system.availability else {
                throw Failure.unavailable(String(localized: "Apple’s on-device model isn’t available. Turn on Apple Intelligence in System Settings."))
            }
            let session = LanguageModelSession(model: system, instructions: prompt.system)
            raw = try await session.respond(to: prompt.user, options: GenerationOptions(temperature: 0.2)).content
        case .server: raw = try await ask(prompt)
        }
        let text = Instructions.clean(raw)
        if text.isEmpty { throw Failure.empty }
        return text
    }

    private func ask(_ prompt: (system: String, user: String)) async throws -> String {
        struct Message: Codable { let role: String; let content: String }
        struct Body: Encodable { let model: String; let messages: [Message]; let temperature: Double; let stream: Bool }
        struct Reply: Decodable { struct Choice: Decodable { let message: Message }; let choices: [Choice] }

        guard let base = URL(string: server.trimmingCharacters(in: .whitespaces)), base.host() != nil else {
            throw Failure.unavailable(String(localized: "The assistant’s server address isn’t valid."))
        }
        var request = URLRequest(url: base.appending(path: "chat/completions"), timeoutInterval: 30)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let key = Keychain.key, !key.isEmpty { request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization") }
        request.httpBody = try JSONEncoder().encode(Body(
            model: model,
            messages: [Message(role: "system", content: prompt.system), Message(role: "user", content: prompt.user)],
            temperature: 0.2, stream: false))
        let (data, response) = try await URLSession.shared.data(for: request)
        let code = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard code == 200 else { throw Failure.server(code, String(decoding: data.prefix(200), as: UTF8.self)) }
        return try JSONDecoder().decode(Reply.self, from: data).choices.first?.message.content ?? ""
    }
}

/// The assistant server's key.
enum Keychain {
    private static let query: [CFString: Any] = [
        kSecClass: kSecClassGenericPassword, kSecAttrService: "com.amikolabs.talky", kSecAttrAccount: "assistant",
    ]

    static var key: String? {
        get {
            var result: CFTypeRef?
            let read = query.merging([kSecReturnData: true]) { $1 }
            guard SecItemCopyMatching(read as CFDictionary, &result) == errSecSuccess else { return nil }
            return (result as? Data).map { String(decoding: $0, as: UTF8.self) }
        }
        set {
            SecItemDelete(query as CFDictionary)
            guard let newValue, !newValue.isEmpty else { return }
            SecItemAdd(query.merging([kSecValueData: Data(newValue.utf8)]) { $1 } as CFDictionary, nil)
        }
    }
}
