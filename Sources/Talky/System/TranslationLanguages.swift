import AppKit

/// The languages macOS has downloaded for translation. They are the system's own files, shared by all apps:
/// there is no interface to list them, so this reads the names of the packages.
nonisolated struct TranslationLanguages: Equatable {
    var codes: [String] = []
    var bytes = 0

    static let folder = URL(filePath: "/System/Library/AssetsV2/com_apple_MobileAsset_UAF_Translation_Assets", directoryHint: .isDirectory)
    private static let settings = URL(string: "x-apple.systempreferences:com.apple.Localization-Settings.extension")!

    @concurrent static func find() async -> TranslationLanguages {
        var found = TranslationLanguages()
        var codes = Set<String>()
        let files = FileManager.default.enumerator(at: folder, includingPropertiesForKeys: [.totalFileAllocatedSizeKey])
        while let file = files?.nextObject() as? URL {
            found.bytes += (try? file.resourceValues(forKeys: [.totalFileAllocatedSizeKey]))?.totalFileAllocatedSize ?? 0
            guard file.lastPathComponent == "Info.plist", let name = NSDictionary(contentsOf: file)?["CFBundleName"] as? String else { continue }
            // com.apple.….asset.pb.de holds a phrase book, com.apple.….asset.asr.de_DE the recogniser.
            let parts = name.split(separator: ".")
            guard parts.count > 2, ["pb", "asr"].contains(parts[parts.count - 2]) else { continue }
            codes.insert(String(parts.last!.prefix { $0 != "_" && $0 != "-" }))
        }
        found.codes = Array(codes)
        return found
    }

    @MainActor static func show() { NSWorkspace.shared.open(folder) }
    @MainActor static func manage() { NSWorkspace.shared.open(settings) }
}
