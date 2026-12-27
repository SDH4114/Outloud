//! Puts text into the front app: by typing it, which leaves the clipboard alone, or by pasting.

use crate::{
    prefs::{Output, Preferences, Submit},
    sys::{self, Press},
    trial,
};
use std::{cell::Cell, thread::sleep, time::Duration};
use outloud_core::keystrokes;
use outloud_engine::Cancel;

/// What became of the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Delivery {
    Done,
    /// The system doesn't let us press keys.
    Refused,
    /// Another app has come to the front, and the text isn't for that one.
    Elsewhere,
}

/// Whether the app that was in front still is. When the system can't say, nothing is known to have changed.
pub fn is_still(app: Option<&str>) -> bool {
    match (app, sys::front_id()) {
        (Some(app), Some(now)) => app == now,
        _ => true,
    }
}

/// Delivers `text` to the app with this identifier, the way the user prefers.
pub fn deliver(text: &str, app: Option<&str>, preferences: &Preferences, cancel: &Cancel) -> Delivery {
    if text.trim().is_empty() {
        return Delivery::Done;
    }
    let text = if preferences.adds_space { format!("{text} ") } else { text.into() };
    if preferences.also_copies {
        sys::copy(&text, false);
    }
    // In a trial, whatever is in front belongs to someone who isn't trying Outloud out.
    let is_done = match preferences.output {
        Output::HistoryOnly => return Delivery::Done,
        _ if trial::name().is_some() => false,
        _ if !is_still(app) => return Delivery::Elsewhere,
        // Without the clipboard, which another program may be holding on to, there are still the keys.
        Output::Pasting => paste(&text, !preferences.also_copies, cancel).unwrap_or_else(|| type_into(&text, app, cancel)),
        Output::Typing => type_into(&text, app, cancel),
    };
    if !is_done {
        return Delivery::Refused;
    }
    if !is_still(app) {
        return Delivery::Elsewhere;
    }
    if preferences.submit != Submit::Off {
        // The app needs a moment to take the text in.
        sleep(Duration::from_millis(120));
        if !cancel.is_cancelled() && is_still(app) {
            sys::press(if preferences.submit == Submit::Enter { Press::Enter } else { Press::MainEnter });
        }
    }
    Delivery::Done
}

/// Long texts take a while, so it's looked at now and then whether they still go to the right app.
fn type_into(text: &str, app: Option<&str>, cancel: &Cancel) -> bool {
    let typed = Cell::new(0);
    let is_stopped = || {
        typed.set(typed.get() + 1);
        cancel.is_cancelled() || typed.get() % 16 == 0 && !is_still(app)
    };
    sys::type_keys(&keystrokes::typing(text), &is_stopped)
}

/// Pastes, then puts back what was on the clipboard if it is to be kept. `None` when the clipboard couldn't be used.
fn paste(text: &str, keeps: bool, cancel: &Cancel) -> Option<bool> {
    if !sys::can_type() {
        return Some(false);
    }
    let before = if keeps { Some(sys::clipboard()?) } else { None };
    let is_copied = sys::copy(text, keeps);
    let own = sys::clipboard_count();
    if !is_copied || cancel.is_cancelled() {
        before.into_iter().for_each(sys::restore);
        return is_copied.then_some(true);
    }
    let is_done = sys::press(Press::Paste);
    if let Some(before) = before {
        sleep(Duration::from_millis(500));
        // Anything newer is the user's own copy.
        if sys::clipboard_count() == own {
            sys::restore(before);
        }
    }
    Some(is_done)
}

/// The front app's selected text, by way of copying it, for apps that don't share it directly.
pub fn copy_selection(app: Option<&str>, cancel: &Cancel) -> String {
    // On Windows the same keys stop whatever runs in a terminal when nothing is selected there.
    let stops_programs = cfg!(windows) && app.is_some_and(is_terminal);
    if trial::name().is_some() || stops_programs {
        return String::new();
    }
    // What can't be put back isn't touched.
    let Some(before) = sys::clipboard() else { return String::new() };
    let count = sys::clipboard_count();
    if cancel.is_cancelled() {
        return String::new();
    }
    sys::press(Press::Copy);
    for _ in 0..20 {
        if sys::clipboard_count() != count {
            let text = sys::clipboard_text().unwrap_or_default();
            sys::restore(before);
            return text;
        }
        sleep(Duration::from_millis(20));
    }
    String::new()
}

/// Whether a Windows program, by its file's name, is a terminal.
fn is_terminal(program: &str) -> bool {
    const TERMINALS: [&str; 14] = [
        "windowsterminal", "openconsole", "conhost", "cmd", "powershell", "pwsh", "wezterm-gui", "alacritty", "mintty", "conemu64",
        "conemu", "putty", "tabby", "ghostty",
    ];
    TERMINALS.contains(&program.trim_end_matches(".exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminals_are_known() {
        assert!(is_terminal("windowsterminal.exe") && is_terminal("cmd.exe"));
        assert!(!is_terminal("winword.exe"));
    }
}
