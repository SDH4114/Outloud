import Foundation

/// Turns presses of a shortcut into starting and stopping a recording.
///
/// Hold to talk; let go to finish. To talk hands-free, tap a key combination once, or a lone
/// modifier key twice (lone modifiers get brushed by accident too often for one tap to count).
/// While talking hands-free, the next press finishes.
public struct PressLogic: Sendable {
    public enum Action: Equatable, Sendable { case start, finish, discard }

    enum State: Equatable {
        case idle
        /// Key down and recording since the given time.
        case holding(since: TimeInterval)
        /// A first tap of a lone modifier ended at the given time.
        case tappedOnce(at: TimeInterval)
        case handsFree
        /// Finished on key down; the key up that follows means nothing.
        case releasing
    }

    /// What a press means.
    public enum Mode: String, Codable, CaseIterable, Sendable {
        /// Hold to talk, or tap to talk hands-free.
        case automatic
        /// Only while held.
        case hold
        /// One press starts, the next finishes.
        case toggle
    }

    public var mode: Mode
    public var needsDoubleTap: Bool
    public var holdThreshold: TimeInterval = 0.3
    public var doubleTapWindow: TimeInterval = 0.4
    private(set) var state = State.idle

    public init(mode: Mode = .automatic, needsDoubleTap: Bool) {
        self.mode = mode
        self.needsDoubleTap = needsDoubleTap
    }

    public var isHandsFree: Bool { state == .handsFree }

    public mutating func press(at time: TimeInterval) -> Action? {
        switch state {
        case .idle:
            state = .holding(since: time)
            return .start
        case .tappedOnce(let last):
            guard time - last <= doubleTapWindow else {
                state = .holding(since: time)
                return .start
            }
            state = .handsFree
            return .start
        case .handsFree:
            state = .releasing
            return .finish
        case .holding, .releasing:
            return nil  // Key repeat.
        }
    }

    public mutating func release(at time: TimeInterval) -> Action? {
        switch state {
        case .holding(let since) where mode != .toggle && time - since >= holdThreshold:
            state = .idle
            return .finish
        case .holding where mode == .hold:
            // Too short to have said anything.
            state = .idle
            return .discard
        case .holding:
            state = needsDoubleTap ? .tappedOnce(at: time) : .handsFree
            return needsDoubleTap ? .discard : nil
        case .releasing:
            state = .idle
            return nil
        case .idle, .tappedOnce, .handsFree:
            return nil
        }
    }

    /// Another key was pressed with the modifier: it was a shortcut of some other kind.
    public mutating func interrupt() -> Action? {
        guard case .holding = state else {
            if case .tappedOnce = state { state = .idle }
            return nil
        }
        state = .idle
        return .discard
    }

    /// The recording ended, perhaps some other way than by the key. A first tap goes on waiting for the second.
    public mutating func reset() {
        switch state {
        case .holding, .handsFree: state = .idle
        case .idle, .tappedOnce, .releasing: break
        }
    }
}
