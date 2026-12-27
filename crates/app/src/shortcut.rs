//! Keys and combinations, as saved, shown and matched. A key goes by the name browsers give its place on the
//! keyboard (`KeyA`, `Space`), which is the same on all systems and in all layouts.

use crate::{sys, words::{t, tf}};
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;

/// A key that is only ever held with others, used alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Lone {
    RightCommand,
    RightOption,
    RightControl,
    RightShift,
    Function,
}

impl Lone {
    pub fn label(self) -> String {
        let mac = cfg!(target_os = "macos");
        let key = match self {
            Lone::RightCommand => if mac { "⌘" } else { "Win" },
            Lone::RightOption => if mac { "⌥" } else { "Alt" },
            Lone::RightControl => if mac { "⌃" } else { "Ctrl" },
            Lone::RightShift => if mac { "⇧" } else { "Shift" },
            Lone::Function => return "fn".into(),
        };
        tf("right %@", &[&key])
    }
}

/// Bits, as the Swift app saved them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Modifiers(pub u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const CONTROL: Self = Self(1);
    pub const OPTION: Self = Self(2);
    pub const SHIFT: Self = Self(4);
    pub const COMMAND: Self = Self(8);
    /// What does on this system what ⌘ does on the Mac.
    pub const MAIN: Self = if cfg!(target_os = "macos") { Self::COMMAND } else { Self::CONTROL };

    pub const fn and(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub fn has(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    pub fn label(self) -> String {
        const MAC: [&str; 4] = ["⌃", "⌥", "⇧", "⌘"];
        const WINDOWS: [&str; 4] = ["Ctrl+", "Alt+", "Shift+", "Win+"];
        let names = if cfg!(target_os = "macos") { MAC } else { WINDOWS };
        (0..4).filter(|i| self.0 & 1 << i != 0).map(|i| names[i]).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Shortcut {
    Modifier(Lone),
    Keys { code: Cow<'static, str>, modifiers: Modifiers },
}

impl<'de> Deserialize<'de> for Shortcut {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum AnyLone {
            New(Lone),
            Swift {
                #[serde(rename = "_0")]
                key: Lone,
            },
        }
        /// The Swift app saved the Mac's number of the key.
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum AnyCode {
            Name(String),
            Mac(u16),
        }
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        enum Saved {
            Modifier(AnyLone),
            Keys { code: AnyCode, modifiers: Modifiers },
        }
        Ok(match Saved::deserialize(from)? {
            Saved::Modifier(AnyLone::New(key) | AnyLone::Swift { key }) => Shortcut::Modifier(key),
            Saved::Keys { code: AnyCode::Name(name), modifiers } => Shortcut::Keys { code: name.into(), modifiers },
            Saved::Keys { code: AnyCode::Mac(number), modifiers } => {
                let name = MAC_CODES.iter().find(|(_, n)| *n == number).ok_or_else(|| serde::de::Error::custom("unknown key"))?.0;
                Shortcut::Keys { code: name.into(), modifiers }
            }
        })
    }
}

impl Shortcut {
    pub const DICTATE: Self = Self::keys("Space", Modifiers::OPTION);
    pub const EDIT: Self = Self::keys("Space", Modifiers::CONTROL.and(Modifiers::OPTION));
    pub const CANCEL: Self = Self::keys("Escape", Modifiers::NONE);
    /// Many layouts on Windows type with the right Alt.
    pub const INBOX: Self = Self::Modifier(if cfg!(windows) { Lone::RightControl } else { Lone::RightOption });

    pub const fn keys(code: &'static str, modifiers: Modifiers) -> Self {
        Self::Keys { code: Cow::Borrowed(code), modifiers }
    }

    pub fn is_lone(&self) -> bool {
        matches!(self, Shortcut::Modifier(_))
    }

    pub fn label(&self) -> String {
        match self {
            Shortcut::Modifier(key) => key.label(),
            Shortcut::Keys { code, modifiers } => modifiers.label() + &name(code),
        }
    }
}

/// `ControlLeft` and the like.
pub fn is_modifier_key(code: &str) -> bool {
    let name = code.trim_end_matches("Left").trim_end_matches("Right");
    ["Control", "Shift", "Alt", "Meta", "OS", "Super", "AltGraph", "CapsLock", "Fn"].contains(&name)
}

pub fn is_function_key(code: &str) -> bool {
    code.strip_prefix('F').is_some_and(|n| n.parse::<u8>().is_ok())
}

/// Keys that have a name rather than a character.
fn special(code: &str) -> Option<&'static str> {
    const MAC: bool = cfg!(target_os = "macos");
    Some(match code {
        "Space" => "Space",
        "Escape" => "Esc",
        "Enter" if MAC => "↩",
        "Enter" => "Enter",
        "Tab" if MAC => "⇥",
        "Tab" => "Tab",
        "Backspace" if MAC => "⌫",
        "Backspace" => "Backspace",
        "Delete" if MAC => "⌦",
        "Delete" => "Del",
        "ArrowLeft" => "←",
        "ArrowRight" => "→",
        "ArrowUp" => "↑",
        "ArrowDown" => "↓",
        "Home" if MAC => "↖",
        "Home" => "Home",
        "End" if MAC => "↘",
        "End" => "End",
        "PageUp" if MAC => "⇞",
        "PageUp" => "PgUp",
        "PageDown" if MAC => "⇟",
        "PageDown" => "PgDn",
        _ => return None,
    })
}

/// What tells keys apart for shortcuts inside the app: the character in the Latin layout in use, so that letters work
/// while typing in Russian, or the key's own name. Call it on the main thread.
pub fn identity(code: &str) -> String {
    if special(code).is_some() || is_function_key(code) {
        return code.into();
    }
    sys::key_character(code).unwrap_or_else(|| plain(code)).to_uppercase()
}

/// What is printed on a key. Call it on the main thread.
pub fn name(code: &str) -> String {
    special(code).map_or_else(|| identity(code), t)
}

/// The name on an American keyboard.
fn plain(code: &str) -> String {
    let sign = match code {
        "Minus" => "-",
        "Equal" => "=",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backquote" => "`",
        _ => code.strip_prefix("Key").or(code.strip_prefix("Digit")).unwrap_or(code),
    };
    sign.into()
}

/// Browsers' names of keys and the numbers the Mac gives them.
pub const MAC_CODES: [(&str, u16); 82] = [
    ("KeyA", 0), ("KeyS", 1), ("KeyD", 2), ("KeyF", 3), ("KeyH", 4), ("KeyG", 5), ("KeyZ", 6), ("KeyX", 7), ("KeyC", 8),
    ("KeyV", 9), ("IntlBackslash", 10), ("KeyB", 11), ("KeyQ", 12), ("KeyW", 13), ("KeyE", 14), ("KeyR", 15), ("KeyY", 16),
    ("KeyT", 17), ("Digit1", 18), ("Digit2", 19), ("Digit3", 20), ("Digit4", 21), ("Digit6", 22), ("Digit5", 23), ("Equal", 24),
    ("Digit9", 25), ("Digit7", 26), ("Minus", 27), ("Digit8", 28), ("Digit0", 29), ("BracketRight", 30), ("KeyO", 31), ("KeyU", 32),
    ("BracketLeft", 33), ("KeyI", 34), ("KeyP", 35), ("Enter", 36), ("KeyL", 37), ("KeyJ", 38), ("Quote", 39), ("KeyK", 40),
    ("Semicolon", 41), ("Backslash", 42), ("Comma", 43), ("Slash", 44), ("KeyN", 45), ("KeyM", 46), ("Period", 47), ("Tab", 48),
    ("Space", 49), ("Backquote", 50), ("Backspace", 51), ("Escape", 53), ("F17", 64), ("F18", 79), ("F19", 80), ("F20", 90),
    ("F5", 96), ("F6", 97), ("F7", 98), ("F3", 99), ("F8", 100), ("F9", 101), ("F11", 103), ("F13", 105), ("F16", 106), ("F14", 107),
    ("F10", 109), ("F12", 111), ("F15", 113), ("Home", 115), ("PageUp", 116), ("Delete", 117), ("F4", 118), ("End", 119), ("F2", 120),
    ("PageDown", 121), ("F1", 122), ("ArrowLeft", 123), ("ArrowRight", 124), ("ArrowDown", 125), ("ArrowUp", 126),
];

#[cfg(target_os = "macos")]
pub fn mac_code(code: &str) -> Option<u16> {
    MAC_CODES.iter().find(|(name, _)| *name == code).map(|(_, number)| *number)
}
