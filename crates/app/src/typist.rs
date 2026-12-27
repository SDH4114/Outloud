//! Puts text into the front app: by typing it, which leaves the clipboard alone, or by pasting.

use crate::{
    prefs::{Output, Preferences, Submit},
    sys::{self, Press},
    trial,
};
use std::{thread::sleep, time::Duration};
use outloud_core::keystrokes;
use outloud_engine::Cancel;

/// Delivers `text` the way the user prefers. Returns `false` when the system doesn't let us press keys.
pub fn deliver(text: &str, preferences: &Preferences, cancel: &Cancel) -> bool {
    let text = if preferences.adds_space { format!("{text} ") } else { text.into() };
    if preferences.also_copies {
        sys::copy(&text, false);
    }
    // In a trial, whatever is in front belongs to someone who isn't trying Outloud out.
    let is_done = match preferences.output {
        Output::HistoryOnly => return true,
        _ if trial::name().is_some() => false,
        Output::Typing => sys::type_keys(&keystrokes::typing(&text), &|| cancel.is_cancelled()),
        Output::Pasting => paste(&text, !preferences.also_copies),
    };
    if is_done && preferences.submit != Submit::Off && !cancel.is_cancelled() {
        // The app needs a moment to take the text in.
        sleep(Duration::from_millis(120));
        sys::press(if preferences.submit == Submit::Enter { Press::Enter } else { Press::MainEnter });
    }
    is_done
}

/// Pastes, then puts back what was on the clipboard if it is to be kept.
fn paste(text: &str, keeps: bool) -> bool {
    if !sys::can_type() {
        return false;
    }
    let before = keeps.then(sys::clipboard);
    sys::copy(text, keeps);
    let own = sys::clipboard_count();
    let is_done = sys::press(Press::Paste);
    if let Some(before) = before {
        sleep(Duration::from_millis(500));
        // Anything newer is the user's own copy.
        if sys::clipboard_count() == own {
            sys::restore(before);
        }
    }
    is_done
}

/// The front app's selected text, by way of copying it, for apps that don't share it directly.
pub fn copy_selection(app: Option<&str>) -> String {
    // On Windows the same keys stop whatever runs in a terminal when nothing is selected there.
    let stops_programs = cfg!(windows) && app.is_some_and(is_terminal);
    if trial::name().is_some() || stops_programs {
        return String::new();
    }
    let (before, count) = (sys::clipboard(), sys::clipboard_count());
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
