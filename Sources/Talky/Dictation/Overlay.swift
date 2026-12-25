import AppKit
import SwiftUI

/// Floats over everything while recording, without ever taking the keyboard from the app in front.
final class OverlayPanel: NSPanel {
    private static let area = NSSize(width: 620, height: 260)

    init(app: AppModel) {
        self.app = app
        dictation = app.dictation
        super.init(
            contentRect: NSRect(origin: .zero, size: Self.area), styleMask: [.borderless, .nonactivatingPanel],
            backing: .buffered, defer: true)
        level = .statusBar
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        ignoresMouseEvents = true
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
        contentView = NSHostingView(rootView: OverlayView(app: app))
    }

    override var canBecomeKey: Bool { false }

    private let app: AppModel
    private let dictation: Dictation
    private var hiding: Task<Void, Never>?

    /// Comes up on the screen the pointer is on.
    func show() {
        let screen = NSScreen.screens.first { $0.frame.contains(NSEvent.mouseLocation) } ?? NSScreen.main
        if let area = screen?.visibleFrame {
            setFrameOrigin(NSPoint(x: area.midX - Self.area.width / 2, y: app.preferences.overlayPosition == .top ? area.maxY - Self.area.height - 4 : area.minY + 12))
        }
        orderFrontRegardless()
        hiding?.cancel()
        hiding = Task { [weak self, dictation] in
            while dictation.phase != .idle, !Task.isCancelled { try? await Task.sleep(for: .milliseconds(300)) }
            // Time to fade out.
            try? await Task.sleep(for: .milliseconds(500))
            if !Task.isCancelled { self?.orderOut(nil) }
        }
    }
}

struct OverlayView: View {
    let app: AppModel
    private var dictation: Dictation { app.dictation }
    private var isOnTop: Bool { app.preferences.overlayPosition == .top }
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var isShown: Bool {
        // Something going wrong is worth showing even to those who want no overlay.
        if app.preferences.overlay == .off { return if case .notice = dictation.phase { true } else { false } }
        return dictation.phase == .listening ? dictation.isSettled : dictation.phase != .idle
    }

    var body: some View {
        VStack {
            if !isOnTop { Spacer(minLength: 0) }
            if isShown {
                OverlayCard(dictation: dictation)
                    .transition(reduceMotion ? .opacity : .scale(scale: 0.86, anchor: isOnTop ? .top : .bottom).combined(with: .opacity))
            }
            if isOnTop { Spacer(minLength: 0) }
        }
        .padding(20)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .animation(.spring(response: 0.32, dampingFraction: 1), value: dictation.phase)
        .animation(.spring(response: 0.32, dampingFraction: 1), value: isShown)
        .animation(.spring(response: 0.32, dampingFraction: 1), value: dictation.live.isEmpty)
        .environment(\.colorScheme, .dark)
    }
}

private struct OverlayCard: View {
    let dictation: Dictation

    var body: some View {
        content
            .foregroundStyle(.white)
            .glassEffect(.regular.tint(.black.opacity(0.55)), in: .rect(cornerRadius: 24))
            .shadow(color: .black.opacity(0.25), radius: 18, y: 8)
    }

    @ViewBuilder private var content: some View {
        switch dictation.phase {
        case .notice(let message):
            Label(message, systemImage: "exclamationmark.bubble")
                .font(.callout.weight(.medium))
                .padding(.horizontal, 18).padding(.vertical, 13)
        case _ where dictation.live.isEmpty:
            HStack(spacing: 12) {
                badge
                Waveform(levels: dictation.levels).frame(width: 122, height: 24)
            }
            .padding(.horizontal, 18).padding(.vertical, 12)
        default:
            VStack(alignment: .leading, spacing: 10) {
                ScrollView {
                    Text("\(Text(settled + (settled.isEmpty ? "" : " ")).foregroundStyle(.white))\(Text(dictation.live.tentative).foregroundStyle(.white.opacity(0.55)))")
                        .font(.page(17))
                        .lineSpacing(3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .defaultScrollAnchor(.bottom)
                .defaultScrollAnchor(.topLeading, for: .alignment)
                .scrollIndicators(.hidden)
                .frame(height: CGFloat(min(lines, 4)) * 25)
                .mask {
                    // Lines that have scrolled away fade out instead of being cut in half.
                    LinearGradient(
                        stops: [.init(color: .black.opacity(lines > 4 ? 0 : 1), location: 0), .init(color: .black, location: 0.22)],
                        startPoint: .top, endPoint: .bottom)
                }
                HStack(spacing: 10) {
                    badge
                    Spacer()
                    Waveform(levels: dictation.levels).frame(width: 122, height: 16)
                }
            }
            .padding(.horizontal, 20).padding(.vertical, 16)
            .frame(width: 520)
        }
    }

    private var settled: String {
        [dictation.live.committed, dictation.live.stable].filter { !$0.isEmpty }.joined(separator: " ")
    }

    /// About how many lines the text takes. The card grows from one to four, then scrolls.
    private var lines: Int { max(1, Int((Double(dictation.live.full.count) / 56).rounded(.up))) }

    @ViewBuilder private var badge: some View {
        if dictation.phase == .finishing {
            HStack(spacing: 7) {
                ProgressView().controlSize(.small).tint(.white)
                Text(dictation.purpose == .edit ? "Editing" : "Finishing")
            }
            .font(.caption.weight(.medium)).foregroundStyle(.white.opacity(0.8))
        } else {
            HStack(spacing: 7) {
                Circle().fill(Color.voice).frame(width: 8, height: 8)
                Text(title)
            }
            .font(.caption.weight(.medium)).foregroundStyle(.white.opacity(0.8))
        }
    }

    private var title: String {
        let what = switch dictation.purpose {
        case .dictate: String(localized: "Listening")
        case .inbox: String(localized: "To inbox")
        case .edit: String(localized: "What to change?")
        }
        return dictation.isHandsFree ? what + String(localized: " · press again to finish") : what
    }
}
