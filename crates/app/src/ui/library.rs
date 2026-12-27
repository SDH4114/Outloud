//! Everything said and transcribed, by day.

use super::{
    Item, open_menu,
    parts::{IconButton, KeyCap, MenuButton, Page, Progress, Strip, TextField, Waveform, pick_folder},
    use_topic,
};
use crate::{
    app::{Place, Topic, app},
    dictation::{Phase, Purpose},
    files::{Job, State},
    shell, sys,
    words::{self, percent, t, tf},
};
use dioxus::prelude::*;
use std::time::Duration;
use outloud_core::{Entry, Kind, press::Mode, subtitles};

/// More than this at once makes long histories slow.
const PAGE: usize = 150;

#[component]
pub fn Library(place: Place) -> Element {
    use_topic(Topic::History);
    use_topic(Topic::Preferences);
    let mut query = use_signal(String::new);
    let mut room = use_signal(|| PAGE);
    let everything = app().entries(&query());
    let has_inbox = place == Place::Inbox || app().prefer(|p| p.inbox_folder.is_some()) || everything.iter().any(|e| e.kind == Kind::Inbox);
    let fits = |entry: &Entry| match place {
        Place::Dictations => matches!(entry.kind, Kind::Dictation | Kind::Edit),
        Place::Files => entry.kind == Kind::File,
        Place::Inbox => entry.kind == Kind::Inbox,
        _ => true,
    };
    let entries: Vec<Entry> = everything.into_iter().filter(fits).collect();
    let count = entries.len();
    let mut days: Vec<(String, Vec<Entry>)> = vec![];
    for entry in entries.into_iter().take(room()) {
        let day = words::day(entry.date);
        match days.last_mut() {
            Some((name, all)) if *name == day => all.push(entry),
            _ => days.push((day, vec![entry])),
        }
    }
    let filters = [(Place::All, "Everything"), (Place::Dictations, "Dictations"), (Place::Files, "Files"), (Place::Inbox, "Inbox")];
    let promise = match place {
        Place::Files => "Transcripts of your files will be kept here.",
        Place::Inbox => "Thoughts you send to the inbox will be listed here too.",
        Place::Dictations => "What you dictate will be kept here.",
        _ => "What you dictate and the files you drop will be kept here.",
    };
    let deleted = app().deleted();
    let tools = rsx! {
        TextField { class: "search", label: t("Search"), hint: t("Search everything you said"), value: query(), set: move |text| query.set(text) }
        IconButton { icon: "plus", label: t("Transcribe a file"), onclick: move |_| shell::pick_files() }
    };
    rsx! {
        Page { title: t("History"), tools,
            if query.read().is_empty() {
                match place {
                    Place::Files => rsx! {
                        Strip {
                            icon: "plus", action: t("Choose files"), onclick: move |_| shell::pick_files(), title: rsx! { {t("Drop a video or audio file")} },
                            hint: t("Anywhere in this window, or on the app’s icon. It’s transcribed on this computer."),
                        }
                    },
                    Place::Inbox => rsx! { InboxStrip {} },
                    _ => rsx! { TalkStrip {} },
                }
            }
            div { class: "segments", role: "tablist",
                for (filter, name) in filters.into_iter().filter(|(f, _)| *f != Place::Inbox || has_inbox) {
                    button { key: "{name}", role: "tab", aria_selected: filter == place, class: if filter == place { "on" }, onclick: move |_| app().go_to(filter), {t(name)} }
                }
            }
            if matches!(place, Place::All | Place::Files) { Jobs {} }
            if days.is_empty() {
                div { class: "empty",
                    h3 { {if query.read().is_empty() { t("Nothing here yet") } else { tf("Nothing matches “%@”", &[&query()]) }} }
                    if query.read().is_empty() { p { {t(promise)} } }
                }
            }
            for (day, entries) in days {
                section { key: "{day}", class: "day",
                    h2 { "{day}" }
                    for entry in entries { EntryRow { key: "{entry.id}", entry } }
                }
            }
            if count > room() { button { class: "more", onclick: move |_| room += PAGE, {t("Show more")} } }
        }
        if deleted > 0 {
            div { class: "toast",
                {if deleted == 1 { t("Deleted") } else { tf("Deleted: %@", &[&deleted]) }}
                button { class: "plain voice", onclick: move |_| app().undelete(), {t("Undo")} }
            }
        }
    }
}

/// How to dictate, and the same thing as a button.
#[component]
fn TalkStrip() -> Element {
    use_topic(Topic::Preferences);
    use_topic(Topic::View);
    use_topic(Topic::Dictation);
    use_topic(Topic::Models);
    let is_listening = app().dictation.is_listening();
    let (dictate, cancel, mode) = app().prefer(|p| (p.dictate.clone(), p.cancel.clone(), p.press_mode));
    let hint = if is_listening {
        cancel.map(|c| tf("%@ cancels", &[&c.label()])).unwrap_or_default()
    } else if let Some(problem) = app().problem(Purpose::Dictate) {
        problem
    } else if mode == Mode::Hold {
        t("Let go to finish. Drop a video or audio file anywhere here to get its text.")
    } else if mode == Mode::Toggle && !dictate.as_ref().is_some_and(|d| d.is_lone()) {
        t("Press it again to finish. Drop a video or audio file anywhere here to get its text.")
    } else if dictate.as_ref().is_some_and(|d| d.is_lone()) {
        t("Tap it twice to talk hands-free. Drop a video or audio file anywhere here to get its text.")
    } else {
        t("Tap it to talk hands-free. Drop a video or audio file anywhere here to get its text.")
    };
    let lacks_microphone = crate::trial::microphone().is_none() && !app().look(|v| v.can_hear);
    let title = match dictate {
        _ if is_listening => rsx! { {t("Listening")} },
        Some(shortcut) if mode == Mode::Toggle => rsx! { {t("Press")} KeyCap { label: shortcut.label() } {t("to talk")} },
        Some(shortcut) => rsx! { {t("Hold")} KeyCap { label: shortcut.label() } {t("and talk")} },
        None => rsx! { {t("Set a shortcut to talk from any app")} },
    };
    rsx! {
        Strip {
            icon: if is_listening { "square" } else { "mic" }, action: t(if is_listening { "Finish" } else { "Start talking" }),
            onclick: move |_| app().toggle_dictation(Purpose::Dictate), title, hint,
            side: rsx! {
                if is_listening {
                    Levels {}
                } else if lacks_microphone {
                    button { class: "main", onclick: move |_| sys::on_main(sys::ask_to_hear), {t("Allow…")} }
                }
            },
        }
    }
}

/// On its own, since it changes twenty times a second.
#[component]
fn Levels() -> Element {
    use_topic(Topic::Voice);
    let shown = app().dictation.shown();
    rsx! { if shown.phase == Phase::Listening { Waveform { levels: shown.levels.to_vec() } } }
}

#[component]
fn InboxStrip() -> Element {
    use_topic(Topic::Preferences);
    let (folder, shortcut) = app().prefer(|p| (p.inbox_folder.clone(), p.inbox.clone()));
    let Some(folder) = folder else {
        return rsx! {
            Strip {
                icon: "folder", action: t("Choose a folder"),
                onclick: move |_| pick_folder(EventHandler::new(|f| app().set(|p| p.inbox_folder = f))),
                title: rsx! { {t("Choose where your daily notes are")} },
                hint: t("Thoughts you say are added to today’s note, in Obsidian or any folder of Markdown files."),
            }
        };
    };
    let name = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let title = match shortcut {
        Some(shortcut) if app().prefer(|p| p.press_mode) == Mode::Toggle => {
            rsx! { {t("Press")} KeyCap { label: shortcut.label() } {t("to talk")} }
        }
        Some(shortcut) => rsx! { {t("Hold")} KeyCap { label: shortcut.label() } {t("and say a thought")} },
        None => rsx! { {t("Say a thought")} },
    };
    rsx! {
        Strip {
            icon: "mic", action: t("Add a thought"), onclick: move |_| app().toggle_dictation(Purpose::Inbox), title,
            hint: tf("It’s added to today’s note in %@.", &[&name]),
        }
    }
}

/// Copies, and says so for a moment.
#[component]
pub fn CopyButton(text: String, #[props(default)] label: String, #[props(default)] class: String) -> Element {
    let mut is_copied = use_signal(|| false);
    let copy = move |_| {
        sys::copy(&text, false);
        is_copied.set(true);
        spawn(async move {
            tokio::time::sleep(Duration::from_millis(1200)).await;
            is_copied.set(false);
        });
    };
    let icon = if is_copied() { "check" } else { "copy" };
    let name = if is_copied() { t("Copied") } else if label.is_empty() { t("Copy") } else { label.clone() };
    rsx! {
        if label.is_empty() {
            IconButton { icon, label: name, class: if is_copied() { "{class} shown" } else { "{class}" }, onclick: copy }
        } else {
            button { class: "main", onclick: copy, super::parts::Icon { name: icon, size: 14 } "{name}" }
        }
    }
}

/// Ways to take a copy of an entry out of the app: its text, and for files the original too.
pub fn export_items(entry: &Entry) -> Vec<Item> {
    use subtitles::Format;
    let formats = [
        (Format::Text, "Text"), (Format::Timestamped, "Text with times"), (Format::Srt, "Subtitles (SRT)"), (Format::Vtt, "Subtitles (VTT)"),
    ];
    let mut items: Vec<Item> = formats
        .into_iter()
        .map(|(format, name)| {
            let entry = entry.clone();
            Item::new(t(name), "share", move || app().export(&entry, format))
        })
        .collect();
    if has_original(entry) {
        let entry = entry.clone();
        items.push(Item::new(t("Copy of the original file…"), "copy", move || app().export_original(&entry)).line());
    }
    items
}

pub fn has_original(entry: &Entry) -> bool {
    entry.path.is_some() || entry.bookmark.is_some()
}

pub fn reveal_label() -> String {
    t(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in Explorer" })
}

/// Ways back to the video or audio a transcript came from.
pub fn original_items(entry: &Entry) -> Vec<Item> {
    let (a, b, c) = (entry.clone(), entry.clone(), entry.clone());
    vec![
        Item::new(reveal_label(), "folder", move || app().reveal_original(&a)).line(),
        Item::new(t("Play Original"), "play", move || app().play_original(&b)),
        Item::new(t("Open in the Sound Editor"), "audio-lines", move || app().edit_original(&c)),
    ]
}

#[component]
fn EntryRow(entry: Entry) -> Element {
    let text = entry.text();
    let shown: String = if text.is_empty() { t("No speech") } else { text.chars().take(600).collect() };
    let mut details: Vec<String> = entry.source.clone().into_iter().collect();
    details.push(subtitles::clock(entry.duration));
    details.extend(entry.transcript.language.as_deref().map(words::language));
    if entry.kind == Kind::Edit {
        details.push(t("Edited by voice"));
    }
    let details = details.join("  ·  ");
    let id = entry.id;
    let open = move || app().view(|v| v.open = Some(id));
    let (whole, exported, original, copied) = (entry.clone(), entry.clone(), entry.clone(), text.clone());
    let menu = move |event: MouseEvent| {
        let (text, named) = (copied.clone(), whole.clone());
        let mut items = vec![
            Item::new(t("Copy"), "copy", move || _ = sys::copy(&text, false)),
            Item::new(t("Open"), "text-quote", open),
            Item::new(t("Rename…"), "pencil", move || app().ask_to_rename(&named)),
        ];
        let mut exports = export_items(&whole);
        exports[0] = exports[0].clone().line();
        items.extend(exports);
        if has_original(&whole) {
            items.extend(original_items(&whole));
        }
        items.push(Item::new(t("Delete"), "trash-2", move || app().delete(id)).danger());
        open_menu(&event, items);
    };
    rsx! {
        article {
            tabindex: "0", role: "button", onclick: move |_| open(), oncontextmenu: menu,
            onkeydown: move |e| if e.key() == Key::Enter { e.stop_propagation(); open() },
            time { {words::time(entry.date)} }
            div { class: "body",
                if let Some(title) = &entry.title { strong { "{title}" } }
                p { class: if text.is_empty() { "said none" } else if entry.kind == Kind::File { "said brief" } else { "said" }, "{shown}" }
                small { "{details}" }
            }
            div { class: "actions",
                if has_original(&entry) {
                    IconButton { icon: "folder", label: reveal_label(), class: "shown", onclick: move |_| app().reveal_original(&original) }
                }
                CopyButton { text: text.clone() }
                MenuButton { icon: "share", label: t("Export"), items: move |()| export_items(&exported) }
                IconButton { icon: "trash-2", label: t("Delete"), onclick: move |_| app().delete(id) }
            }
        }
    }
}

#[component]
fn Jobs() -> Element {
    use_topic(Topic::Files);
    rsx! { div { class: "jobs", for job in app().files.jobs() { JobRow { key: "{job.id}", job: Shown(job) } } } }
}

/// Every change to the queue draws its rows anew.
#[derive(Clone)]
struct Shown(Job);
impl PartialEq for Shown {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

#[component]
fn JobRow(job: Shown) -> Element {
    let job = job.0;
    let status = match &job.state {
        State::Waiting => t("Waiting"),
        State::Reading => t("Reading the sound"),
        State::Transcribing(share) => percent(*share),
        State::Failed(_) => t("Couldn’t transcribe"),
    };
    let id = job.id;
    rsx! {
        div { class: "job",
            div { class: "body",
                div { class: "top", strong { {job.name()} } span { "{status}" } }
                match &job.state {
                    State::Transcribing(share) => rsx! { Progress { share: *share } },
                    State::Reading => rsx! { Progress {} },
                    State::Failed(reason) => rsx! { p { class: "bad", "{reason}" } },
                    State::Waiting => rsx! {},
                }
                if !job.text.is_empty() { p { class: "said", "{job.text}" } }
            }
            IconButton { icon: "x", label: t("Remove"), onclick: move |_| app().files.remove(id) }
        }
    }
}
