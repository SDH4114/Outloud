//! What each system does in its own way. Both sides have the same functions.

#[cfg(target_os = "macos")]
mod mac;
#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

use crate::shortcut::Lone;
use std::{path::PathBuf, sync::OnceLock};

/// The app being dictated into, and what it lets us know.
#[derive(Clone, Debug, Default)]
pub struct FrontApp {
    pub name: Option<String>,
    /// Its bundle identifier on the Mac, its program's file name on Windows.
    pub id: Option<String>,
    /// The file or folder its front window shows.
    pub document: Option<PathBuf>,
    /// The selected text; `None` when the app doesn't say.
    pub selection: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Press {
    Paste,
    Copy,
    Enter,
    /// ⌘↩ on the Mac, Ctrl+Enter elsewhere.
    MainEnter,
}

/// What happened to a modifier key, wherever the user is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LoneEvent {
    /// `alone`: no other modifier was held.
    Down { key: Lone, alone: bool },
    Up(Lone),
    /// Another key or the mouse was pressed.
    Other,
}

/// Can text be translated on this computer without a server?
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pair {
    Ready,
    /// The system knows both languages, but has to download them.
    ToDownload,
    Unknown,
}

type OnLone = Box<dyn Fn(LoneEvent) + Send + Sync>;
static ON_LONE: OnceLock<OnLone> = OnceLock::new();

/// Who to tell about modifier keys. Called on the main thread.
pub fn on_lone(tell: impl Fn(LoneEvent) + Send + Sync + 'static) {
    let _ = ON_LONE.set(Box::new(tell));
}

fn tell_lone(event: LoneEvent) {
    if let Some(tell) = ON_LONE.get() {
        tell(event);
    }
}
