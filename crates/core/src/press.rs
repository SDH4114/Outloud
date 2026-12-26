use serde::{Deserialize, Serialize};

/// Turns presses of a shortcut into starting and stopping a recording.
///
/// Hold to talk; let go to finish. To talk hands-free, tap a key combination once, or a lone
/// modifier key twice (lone modifiers get brushed by accident too often for one tap to count).
/// While talking hands-free, the next press finishes. Times are in seconds.
#[derive(Clone, Debug)]
pub struct PressLogic {
    pub mode: Mode,
    pub needs_double_tap: bool,
    state: State,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Start,
    Finish,
    Discard,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum State {
    Idle,
    /// Key down and recording since the given time.
    Holding(f64),
    /// A first tap of a lone modifier ended at the given time.
    TappedOnce(f64),
    HandsFree,
    /// Finished on key down; the key up that follows means nothing.
    Releasing,
}

/// What a press means.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Hold to talk, or tap to talk hands-free.
    #[default]
    Automatic,
    /// Only while held.
    Hold,
    /// One press starts, the next finishes.
    Toggle,
}

const HOLD: f64 = 0.3;
const DOUBLE_TAP: f64 = 0.4;

impl PressLogic {
    pub fn new(mode: Mode, needs_double_tap: bool) -> Self {
        Self { mode, needs_double_tap, state: State::Idle }
    }

    pub fn is_hands_free(&self) -> bool {
        self.state == State::HandsFree
    }

    pub fn press(&mut self, time: f64) -> Option<Action> {
        let (state, action) = match self.state {
            State::TappedOnce(last) if time - last <= DOUBLE_TAP => (State::HandsFree, Action::Start),
            State::Idle | State::TappedOnce(_) => (State::Holding(time), Action::Start),
            State::HandsFree => (State::Releasing, Action::Finish),
            State::Holding(_) | State::Releasing => return None, // Key repeat.
        };
        self.state = state;
        Some(action)
    }

    pub fn release(&mut self, time: f64) -> Option<Action> {
        let (state, action) = match self.state {
            State::Holding(since) if self.mode != Mode::Toggle && time - since >= HOLD => (State::Idle, Some(Action::Finish)),
            // Too short to have said anything.
            State::Holding(_) if self.mode == Mode::Hold => (State::Idle, Some(Action::Discard)),
            State::Holding(_) if self.needs_double_tap => (State::TappedOnce(time), Some(Action::Discard)),
            State::Holding(_) => (State::HandsFree, None),
            State::Releasing => (State::Idle, None),
            state => (state, None),
        };
        self.state = state;
        action
    }

    /// Another key was pressed with the modifier: it was a shortcut of some other kind.
    pub fn interrupt(&mut self) -> Option<Action> {
        match self.state {
            State::Holding(_) => {
                self.state = State::Idle;
                Some(Action::Discard)
            }
            State::TappedOnce(_) => {
                self.state = State::Idle;
                None
            }
            _ => None,
        }
    }

    /// The recording ended, perhaps some other way than by the key. A first tap goes on waiting for the second.
    pub fn reset(&mut self) {
        if matches!(self.state, State::Holding(_) | State::HandsFree) {
            self.state = State::Idle;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, *};

    #[test]
    fn hold_to_talk() {
        for double in [true, false] {
            let mut logic = PressLogic::new(Mode::Automatic, double);
            assert_eq!(logic.press(0.0), Some(Start));
            assert_eq!(logic.press(0.1), None, "key repeat");
            assert_eq!(logic.release(2.0), Some(Finish));
            assert_eq!(logic.state, State::Idle);
        }
    }

    #[test]
    fn a_tap_of_a_combination_is_hands_free() {
        let mut logic = PressLogic::new(Mode::Automatic, false);
        assert_eq!(logic.press(0.0), Some(Start));
        assert_eq!(logic.release(0.1), None);
        assert!(logic.is_hands_free());
        assert_eq!(logic.press(9.0), Some(Finish));
        assert_eq!(logic.release(9.1), None);
        assert_eq!(logic.state, State::Idle);
    }

    /// The app resets the logic whenever a recording ends, which the first tap of two also does.
    #[test]
    fn ending_the_first_taps_recording_keeps_the_double_tap() {
        let mut logic = PressLogic::new(Mode::Automatic, true);
        assert_eq!(logic.press(0.0), Some(Start));
        assert_eq!(logic.release(0.1), Some(Discard));
        logic.reset();
        assert_eq!(logic.press(0.3), Some(Start));
        assert!(logic.is_hands_free());
        assert_eq!(logic.release(0.4), None);
        logic.reset();
        assert!(!logic.is_hands_free());
        assert_eq!(logic.press(5.0), Some(Start));
        assert_eq!(logic.release(6.0), Some(Finish));
    }

    #[test]
    fn two_slow_taps_do_nothing() {
        let mut logic = PressLogic::new(Mode::Automatic, true);
        logic.press(0.0);
        logic.release(0.1);
        assert_eq!(logic.press(3.0), Some(Start));
        assert_eq!(logic.release(3.1), Some(Discard));
        assert!(!logic.is_hands_free());
    }

    #[test]
    fn command_c_is_not_dictation() {
        let mut logic = PressLogic::new(Mode::Automatic, true);
        logic.press(0.0);
        assert_eq!(logic.interrupt(), Some(Discard));
        assert_eq!(logic.release(1.0), None);
        assert_eq!(logic.interrupt(), None);
    }

    #[test]
    fn typing_does_not_stop_hands_free() {
        let mut logic = PressLogic::new(Mode::Automatic, false);
        logic.press(0.0);
        logic.release(0.1);
        assert_eq!(logic.interrupt(), None);
        assert!(logic.is_hands_free());
    }

    #[test]
    fn hold_only_records_while_held() {
        let mut logic = PressLogic::new(Mode::Hold, false);
        assert_eq!(logic.press(0.0), Some(Start));
        assert_eq!(logic.release(0.1), Some(Discard));
        assert_eq!(logic.press(1.0), Some(Start));
        assert_eq!(logic.release(3.0), Some(Finish));
        assert!(!logic.is_hands_free());
    }

    #[test]
    fn toggle_ignores_how_long_the_key_is_held() {
        let mut logic = PressLogic::new(Mode::Toggle, false);
        assert_eq!(logic.press(0.0), Some(Start));
        assert_eq!(logic.release(2.0), None);
        assert!(logic.is_hands_free());
        assert_eq!(logic.press(5.0), Some(Finish));
        assert_eq!(logic.release(5.1), None);
        assert_eq!(logic.press(6.0), Some(Start));
    }
}
