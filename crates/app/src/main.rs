//! Outloud: say it, and it's written.

// A console window has no place next to an app. A trial needs one to talk through.
#![cfg_attr(all(windows, not(feature = "trial")), windows_subsystem = "windows")]

mod app;
mod assistant;
mod audio;
mod commands;
mod desk;
mod dialogs;
mod dictation;
mod earlier;
mod files;
mod models;
mod prefs;
mod shell;
mod shortcut;
mod sys;
mod trial;
mod typist;
mod ui;
mod updates;
mod words;

use std::sync::OnceLock;

/// The interface's language as this run began; it doesn't change until the next one.
static START_LANGUAGE: OnceLock<prefs::Language> = OnceLock::new();

fn main() {
    shell::prepare();
    app::start();
    #[cfg(windows)]
    sys::need_pages();
    let _ = START_LANGUAGE.set(app::app().prefer(|p| p.language));
    ui::run()
}
