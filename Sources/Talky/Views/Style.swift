import SwiftUI

extension Color {
    /// The one accent: the voice, wherever it shows.
    static let voice = Color(red: 1.0, green: 0.37, blue: 0.2)
}

extension Font {
    /// What people said is set like a page; everything the app says is set in the system face.
    static func page(_ size: CGFloat) -> Font { .system(size: size, design: .serif) }
}

/// Loudness as a row of rounded strokes, newest on the right.
struct Waveform: View {
    var levels: [Float]
    var color = Color.voice
    var width: CGFloat = 2.5
    var spacing: CGFloat = 2

    var body: some View {
        GeometryReader { space in
            HStack(spacing: spacing) {
                ForEach(levels.indices, id: \.self) { i in
                    let age = Double(i) / Double(max(1, levels.count - 1))
                    Capsule().fill(color.opacity(0.35 + 0.65 * age))
                        .frame(width: width, height: max(width, space.size.height * CGFloat(levels[i])))
                }
            }
            .frame(width: space.size.width, height: space.size.height, alignment: .trailing)
        }
        .animation(.linear(duration: 0.05), value: levels)
        .accessibilityHidden(true)
    }
}

/// A key as it looks on the keyboard.
struct KeyCap: View {
    let label: String
    init(_ label: String) { self.label = label }

    var body: some View {
        Text(label)
            .font(.system(.callout, design: .rounded, weight: .medium))
            .padding(.horizontal, 7).padding(.vertical, 2)
            .background(.background.secondary, in: .rect(cornerRadius: 6))
            .overlay(RoundedRectangle(cornerRadius: 6).strokeBorder(.separator))
            .fixedSize()
    }
}

struct PressableStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed ? 0.97 : 1)
            .animation(.spring(response: 0.25, dampingFraction: 1), value: configuration.isPressed)
    }
}

nonisolated func languageName(_ code: String, in language: String? = nil) -> String {
    (language.map(Locale.init(identifier:)) ?? Locale(identifier: Bundle.main.preferredLocalizations.first ?? "en")).localizedString(forLanguageCode: code)?.localizedCapitalized ?? code.uppercased()
}
