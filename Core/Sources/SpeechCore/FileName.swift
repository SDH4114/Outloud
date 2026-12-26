import Foundation

public enum FileName {
    /// What the user typed as a name for a file, made fit for one. `nil` when nothing is left of it.
    public static func clean(_ text: String) -> String? {
        let name = text.components(separatedBy: .newlines).joined(separator: " ")
            .replacing("/", with: "-").replacing(":", with: "-")
            .trimmingCharacters(in: .whitespaces)
        // A dot in front would hide the file.
        var short = String(name.drop { $0 == "." || $0 == " " })
        // Names end at 255 bytes, the extension included.
        while short.utf8.count > 240 { short.removeLast() }
        return short.isEmpty ? nil : short
    }
}
