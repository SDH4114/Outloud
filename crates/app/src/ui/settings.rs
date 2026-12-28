//! The settings, in tabs by what they are about. What most people want to change comes first.

use super::{
    Item,
    parts::{Card, Chips, Choice, ChoiceRow, FolderRow, Icon, IconButton, MenuButton, PermissionRows, Row, SettingsPage, ShortcutField, TextArea, TextField, ToggleRow},
    use_topic,
};
use crate::{
    app::{Heard, Topic, app},
    assistant,
    audio::{self, Cue, SoundDevice},
    dialogs::{Button, Question},
    dictation::Purpose,
    prefs::{self, Language, Output, OverlayPosition, OverlayStyle, Submit, Theme},
    shortcut::Shortcut,
    sys::{self, Pair},
    words::{self, percent, size, t, tf},
};
use dioxus::prelude::*;
use std::{path::PathBuf, time::Duration};
use outloud_core::{
    instructions::{self, AppStyle},
    press::Mode,
};
use crate::updates::{self, Status};
use outloud_engine::{language, store};
use uuid::Uuid;

const MAC: bool = cfg!(target_os = "macos");

/// Runs something slow without holding up the page.
async fn away<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    tokio::task::spawn_blocking(work).await.ok()
}

fn named<T: Clone>(all: &[(T, &str)]) -> Vec<(T, String)> {
    all.iter().map(|(value, name)| (value.clone(), t(name))).collect()
}

/// The devices there are, with the system's choice first and a missing one last.
fn device_options(devices: Vec<SoundDevice>, chosen: &Option<String>) -> Vec<(Option<String>, String)> {
    let mut all = vec![(None, t("System default"))];
    all.extend(devices.into_iter().map(|d| (Some(d.id), d.name)));
    if !all.iter().any(|(id, _)| id == chosen) {
        all.push((chosen.clone(), t("Not connected")));
    }
    all
}

#[component]
pub fn Main() -> Element {
    use_topic(Topic::Preferences);
    use_topic(Topic::View);
    let p = app().preferences();
    let microphones = use_resource(|| away(audio::microphones));
    let microphones = microphones.read().clone().flatten().unwrap_or_default();
    let modes = named(&[(Mode::Automatic, "Hold or tap"), (Mode::Hold, "Only hold"), (Mode::Toggle, "Press to start and stop")]);
    rsx! {
        SettingsPage {
            // Always here, so that there is one place to look when something doesn’t work.
            Card { title: "Permissions", PermissionRows {} if p.dictate.is_some() { ShortcutCheck {} } }
            Card { title: "Dictation",
                ShortcutRow { purpose: Purpose::Dictate, info: "Types what you say into the app in front.", shortcut: p.dictate.clone(), standard: Shortcut::DICTATE, set: move |s| app().set(|p| p.dictate = s) }
                ChoiceRow {
                    title: "How it works", info: "Hold or tap: hold to talk, or tap once to talk hands-free and again to finish. A lone modifier key needs two taps.",
                    options: modes, value: p.press_mode, set: move |m| app().set(|p| p.press_mode = m),
                }
                ChoiceRow {
                    title: "Microphone", info: "Follows the system’s own choice unless you pick one.",
                    options: device_options(microphones, &p.microphone), value: p.microphone.clone(), set: move |m| app().set(|p| p.microphone = m),
                }
            }
            Card { title: "Languages", Languages {} Translation {} if sys::HAS_TRANSLATOR { Downloaded {} } }
            History {}
        }
    }
}

/// Several apps can have the same shortcut, and only trying shows who gets it.
#[component]
fn ShortcutCheck() -> Element {
    use_topic(Topic::View);
    use_topic(Topic::Preferences);
    let keys = app().prefer(|p| p.dictate.as_ref().map(Shortcut::label)).unwrap_or_default();
    let heard = app().look(|v| v.shortcut);
    let note = match heard {
        Heard::Untried | Heard::Yes => t("To start dictating in any app"),
        Heard::Waiting(_) => tf("Press %@ now", &[&keys]),
        Heard::No => tf("%@ didn’t reach Outloud. The system or another app may be taking it: choose another shortcut below.", &[&keys]),
    };
    rsx! {
        Row { title: "Shortcut", note, warns: heard == Heard::No,
            if heard == Heard::Yes { span { class: "good", Icon { name: "circle-check" } {t("Works")} } }
            if matches!(heard, Heard::Waiting(_)) {
                i { class: "busy" }
            } else {
                button { onclick: move |_| app().check_shortcut(), {t("Check")} }
            }
        }
    }
}

#[component]
fn ShortcutRow(purpose: Purpose, info: String, shortcut: Option<Shortcut>, standard: Shortcut, set: EventHandler<Option<Shortcut>>) -> Element {
    use_topic(Topic::View);
    let is_taken = app().look(|v| v.taken.contains(&purpose));
    rsx! {
        Row { title: "Shortcut", info, note: if is_taken { t("Another app is using this one") } else { String::new() }, warns: true,
            ShortcutField { shortcut, standard, set }
        }
    }
}

#[component]
fn Languages() -> Element {
    use_topic(Topic::Preferences);
    let chosen = app().prefer(|p| p.languages.clone());
    let rest = move |()| {
        let mut all: Vec<_> = language::CODES.iter().filter(|c| !app().prefer(|p| p.languages.iter().any(|l| l == *c))).map(|c| (words::language(c), *c)).collect();
        all.sort();
        all.into_iter().map(|(name, code)| Item::new(name, "", move || app().set(|p| p.languages.push(code.into())))).collect::<Vec<_>>()
    };
    rsx! {
        div { class: "row stacked",
            Row {
                title: "Languages I speak",
                info: "Any language is recognised by itself. Add yours only if short phrases are taken for another one. With a single language nothing else is ever written.",
                MenuButton { icon: "plus", label: t("Add"), shows_label: true, items: rest }
            }
            if chosen.is_empty() {
                small { {t("Any language")} }
            } else {
                Chips { items: chosen.iter().map(|c| (c.clone(), words::language(c))).collect::<Vec<_>>(), remove: move |code: String| app().set(|p| p.languages.retain(|l| *l != code)) }
            }
        }
    }
}

/// What to translate into, and whether the system has the languages for it.
#[component]
fn Translation() -> Element {
    use_topic(Topic::Preferences);
    let p = app().preferences();
    let mut checks = use_signal(|| 0);
    let (target, own) = (p.translate_to.clone(), if p.languages.is_empty() { app().familiar_languages() } else { p.languages.clone() });
    let missing = use_resource(use_reactive!(|(target, own)| {
        checks();
        away(move || {
            let Some(target) = target else { return vec![] };
            let others = own.into_iter().filter(|code| *code != target);
            others.map(|code| (sys::pair(&code, &target), code)).filter(|(pair, _)| *pair != Pair::Ready).collect::<Vec<_>>()
        })
    }));
    let missing = missing.read().clone().flatten().unwrap_or_default();
    let mut options = vec![(None, t("Off"))];
    options.extend(app().translations().into_iter().map(|code| (Some(code.clone()), words::language(&code))));
    let info = if MAC {
        "Say it in one language, get it typed in another. Translated on this Mac by Apple’s translator, or by the assistant for languages Apple doesn’t know."
    } else {
        "Say it in one language, get it typed in another. The assistant translates, so choose one first."
    };
    let line = |pair: Pair, code: String| {
        let name = words::language(&code);
        let target = p.translate_to.clone().unwrap_or_default();
        if pair == Pair::ToDownload {
            return rsx! {
                div { class: "line",
                    small { {tf("%@ has to be downloaded first", &[&name])} }
                    button {
                        onclick: move |_| {
                            #[cfg(target_os = "macos")]
                            if let Some(window) = crate::shell::main_window() {
                                let (done, wait) = tokio::sync::oneshot::channel();
                                sys::download_languages(&window, &code, &target, move || _ = done.send(()));
                                spawn(async move {
                                    let _ = wait.await;
                                    checks += 1;
                                });
                            }
                            let _ = (&code, &target, &mut checks);
                        },
                        {t("Download")}
                    }
                }
            };
        }
        let is_known = assistant::knows(&code, &p) && assistant::knows(&target, &p);
        let text = if is_known {
            "%@ is translated by the assistant"
        } else if MAC {
            "Apple can’t translate from %@. It needs an assistant that knows it, on a server."
        } else {
            "Translating from %@ needs an assistant"
        };
        rsx! { small { {tf(text, &[&name])} } }
    };
    rsx! {
        div { class: "row stacked",
            ChoiceRow { title: "Translate to", info, options, value: p.translate_to.clone(), set: move |to| app().set(|p| p.translate_to = to) }
            for (pair, code) in missing { {line(pair, code)} }
        }
    }
}

/// The languages the Mac has for translation, and the way to be rid of one.
#[component]
fn Downloaded() -> Element {
    let mut found = use_signal(|| (vec![], 0u64));
    use_future(move || async move {
        // A download or a removal may end at any moment, also one started elsewhere.
        loop {
            if let Some(now) = away(sys::downloaded_languages).await
                && now != *found.peek()
            {
                found.set(now);
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
    let (languages, megabytes) = found();
    let mut languages: Vec<_> = languages.into_iter().map(|(code, megabytes)| (words::language(&code), megabytes)).collect();
    languages.sort();
    let note = if languages.is_empty() { t("Nothing yet") } else { size(megabytes) };
    // macOS lets no other app remove them, so this can only lead to where it's done.
    let remove = |name: String| {
        let text = "macOS shares these languages between all apps, and only System Settings can remove them. Click Translation Languages at the bottom of the page that opens, and remove %@ there. This list updates by itself.";
        Question::new(tf("Remove %@?", &[&name]), tf(text, &[&name]), vec![Button::main(t("Open System Settings")), Button::cancel()])
            .ask(|answer| if answer.button == 0 { sys::manage_downloaded_languages() });
    };
    rsx! {
        div { class: "row stacked",
            Row { title: "Downloaded for translation", note, info: "Some of the space is shared by all languages.",
                if !languages.is_empty() { button { onclick: move |_| sys::show_downloaded_languages(), {t("Show in Finder")} } }
            }
            for (name, megabytes) in languages {
                div { key: "{name}", class: "line language",
                    strong { "{name}" }
                    span { class: "path", {size(megabytes)} }
                    button { aria_label: tf("Remove %@?", &[&name]), onclick: move |_| remove(name.clone()), {t("Remove…")} }
                }
            }
        }
    }
}

/// How much of what was said is kept. Whatever would delete something asks first.
#[component]
fn History() -> Element {
    use_topic(Topic::Preferences);
    use_topic(Topic::History);
    let limit = app().prefer(|p| p.keeps_last);
    let mut draft = use_signal(|| None::<String>);
    let mut choose = move |new: usize| {
        draft.set(None);
        let new = new.clamp(1, 100_000);
        let gone = app().excess(Some(new));
        if gone == 0 {
            return app().keep_last(Some(new));
        }
        let text = tf("Entries to delete: %@. This can’t be undone.", &[&gone]);
        Question::new(t("Delete older entries?"), text, vec![Button::danger(t("Delete")), Button::cancel()])
            .ask(move |answer| if answer.button == 0 { app().keep_last(Some(new)) });
    };
    let shown = draft().or(limit.map(|l| l.to_string())).unwrap_or_default();
    rsx! {
        Card { title: "History",
            ToggleRow {
                title: "Keep everything", info: "Otherwise the oldest entries are deleted as new ones come.", on: limit.is_none(),
                set: move |on| if on { app().keep_last(None) } else { choose(10) },
            }
            if let Some(limit) = limit {
                Row { title: "Keep the last", info: "Dictations and transcripts of files are counted separately: this many of each. Sound recordings are never deleted.",
                    div {
                        // Leaving the field is as good as Enter.
                        onfocusout: move |_| if let Some(text) = draft() { choose(text.trim().parse().unwrap_or(limit)) },
                        TextField { class: "number", label: t("Keep the last"), value: shown, set: move |text| draft.set(Some(text)), enter: move |()| if let Some(text) = draft() { choose(text.trim().parse().unwrap_or(limit)) } }
                    }
                    button { aria_label: "−", onclick: move |_| choose(limit.saturating_sub(1)), "−" }
                    button { aria_label: "+", onclick: move |_| choose(limit + 1), "+" }
                }
            }
            Row { title: "Delete all history", info: "Removes every dictation and transcript from Outloud. Files they came from stay.",
                button { class: "bad", disabled: !app().has_entries(), onclick: move |_| app().ask_to_delete_history(), {t("Delete…")} }
            }
        }
    }
}

#[component]
pub fn Text() -> Element {
    use_topic(Topic::Preferences);
    let p = app().preferences();
    let outputs = named(&[
        (Output::Typing, "Typing"), (Output::Pasting, if MAC { "Pasting (⌘V)" } else { "Pasting (Ctrl+V)" }), (Output::HistoryOnly, "Nothing, keep in History"),
    ]);
    let submits = named(&[(Submit::Off, "Nothing"), (Submit::Enter, if MAC { "↩" } else { "Enter" }), (Submit::CommandEnter, if MAC { "⌘↩" } else { "Ctrl+Enter" })]);
    rsx! {
        SettingsPage {
            Card { title: "Text",
                ChoiceRow {
                    title: "Put the text in by", info: "Typing leaves the clipboard alone. Pasting is instant for long texts and puts the clipboard back afterwards.",
                    options: outputs, value: p.output, set: move |o| app().set(|p| p.output = o),
                }
                ToggleRow { title: "Also copy it", info: "Leaves the text on the clipboard as well.", on: p.also_copies, set: move |on| app().set(|p| p.also_copies = on) }
                ChoiceRow { title: "Then press", info: "Sends the message right after the text, for chats.", options: submits, value: p.submit, set: move |s| app().set(|p| p.submit = s) }
                ToggleRow { title: "Add a space", info: "Ends the text with a space, ready for the next sentence.", on: p.adds_space, set: move |on| app().set(|p| p.adds_space = on) }
                ToggleRow { title: "Leave out “um” and “uh”", info: "Drops sounds that aren’t words. Real words always stay.", on: p.removes_hesitations, set: move |on| app().set(|p| p.removes_hesitations = on) }
            }
        }
    }
}

#[component]
pub fn Talking() -> Element {
    use_topic(Topic::Preferences);
    let p = app().preferences();
    let outputs = use_resource(|| away(audio::outputs));
    let outputs = outputs.read().clone().flatten().unwrap_or_default();
    let styles = named(&[(OverlayStyle::Live, "Live text"), (OverlayStyle::Waveform, "Only the waveform"), (OverlayStyle::Off, "Nothing")]);
    let places = named(&[(OverlayPosition::Bottom, "Bottom"), (OverlayPosition::Top, "Top")]);
    rsx! {
        SettingsPage {
            Card { title: "On the screen",
                ChoiceRow { title: "Overlay", info: "What floats on the screen while you talk.", options: styles, value: p.overlay, set: move |o| app().set(|p| p.overlay = o) }
                ChoiceRow {
                    title: "Overlay position", info: "On the screen the pointer is on.", options: places, value: p.overlay_position,
                    disabled: p.overlay == OverlayStyle::Off, set: move |o| app().set(|p| p.overlay_position = o),
                }
            }
            Card { title: "Sound",
                ToggleRow { title: "Mute while recording", info: "Silences the computer while you talk, so music doesn’t end up in the text.", on: p.mutes_while_recording, set: move |on| app().set(|p| p.mutes_while_recording = on) }
                ToggleRow { title: "Sounds", info: "A short sound when listening starts and ends.", on: p.plays_sounds, set: move |on| app().set(|p| p.plays_sounds = on) }
                ChoiceRow {
                    title: "Play sounds on", info: "Where the short sounds are heard.", options: device_options(outputs, &p.sound_device), value: p.sound_device.clone(),
                    disabled: !p.plays_sounds, set: move |d| app().set(|p| p.sound_device = d),
                }
                Row { title: "Volume", info: "How loud the short sounds are.",
                    input {
                        r#type: "range", min: "0", max: "1", step: "0.01", value: "{p.sound_volume}", disabled: !p.plays_sounds, aria_label: t("Volume"),
                        oninput: move |e| if let Ok(volume) = e.value().parse() { app().set(|p| p.sound_volume = volume) },
                        onchange: move |_| audio::cue(Cue::Start, &app().preferences()),
                    }
                    span { class: "percent", {percent(f64::from(p.sound_volume))} }
                }
            }
        }
    }
}

#[component]
pub fn Shortcuts() -> Element {
    use_topic(Topic::Preferences);
    use_topic(Topic::View);
    let p = app().preferences();
    rsx! {
        SettingsPage {
            Card { title: "Dictation",
                ShortcutRow { purpose: Purpose::Dictate, info: "Types what you say into the app in front.", shortcut: p.dictate.clone(), standard: Shortcut::DICTATE, set: move |s| app().set(|p| p.dictate = s) }
                Row { title: "Cancel", info: "Throws the recording away. Works only while Outloud listens, so the key stays free for other apps.",
                    ShortcutField { shortcut: p.cancel.clone(), standard: Shortcut::CANCEL, allows_plain: true, set: move |s| app().set(|p| p.cancel = s) }
                }
            }
            Card { title: "Voice inbox",
                ShortcutRow { purpose: Purpose::Inbox, info: "Adds a thought to today’s note.", shortcut: p.inbox.clone(), standard: Shortcut::INBOX, set: move |s| app().set(|p| p.inbox = s) }
                FolderRow { title: "Inbox folder", none: "Not chosen", folder: p.inbox_folder.clone(), set: move |f| app().set(|p| p.inbox_folder = f) }
            }
            Card { title: "Edit by voice",
                ShortcutRow { purpose: Purpose::Edit, info: "Changes the selected text as you ask. Needs an assistant.", shortcut: p.edit.clone(), standard: Shortcut::EDIT, set: move |s| app().set(|p| p.edit = s) }
            }
        }
    }
}

#[component]
pub fn App() -> Element {
    use_topic(Topic::Preferences);
    let p = app().preferences();
    let at_start = use_hook(|| crate::START_LANGUAGE.get().copied().unwrap_or_default());
    let mut opens_at_login = use_signal(sys::starts_at_login);
    let languages: Vec<_> = [(Language::System, t("System default"))].into_iter().chain(words::INTERFACES.map(|(l, _, name)| (l, name.to_string()))).collect();
    let themes = named(&[(Theme::System, "System default"), (Theme::Light, "Light"), (Theme::Dark, "Dark")]);
    let times = named(&[
        (Some(1), "After a minute"), (Some(5), "After 5 minutes"), (Some(15), "After 15 minutes"), (Some(60), "After an hour"), (None, "Never"),
    ]);
    let chosen = languages.iter().position(|(l, _)| *l == p.language).unwrap_or(0);
    let names: Vec<_> = languages.iter().map(|(_, name)| name.clone()).collect();
    let is_new = p.language != at_start;
    let mut is_waiting = use_signal(|| false);
    let begin = move |_| {
        is_waiting.set(true);
        spawn(async move {
            away(restart).await;
            is_waiting.set(false);
        });
    };
    rsx! {
        SettingsPage {
            Card { title: "Looks",
                Row {
                    title: "App language", info: "The language of menus and buttons, not of what you say.",
                    note: if is_new { t("Takes effect when Outloud opens again") } else { String::new() },
                    if is_new { button { disabled: is_waiting(), onclick: begin, {t(if is_waiting() { "Waiting" } else { "Restart" })} } }
                    Choice { title: "App language", names, chosen, set: move |i: usize| app().set(|p| p.language = languages[i].0) }
                }
                ChoiceRow { title: "Theme", info: "Light, dark, or whatever the system uses.", options: themes, value: p.theme, set: move |new| app().set(|p| p.theme = new) }
            }
            Card { title: "Start-up",
                ToggleRow {
                    title: "Open at login", info: "Starts Outloud when you log in.", on: opens_at_login(),
                    set: move |on| {
                        if let Err(error) = sys::start_at_login(on) {
                            app().alert(tf("Couldn’t change the login item: %@", &[&error]));
                        }
                        opens_at_login.set(on);
                        opens_at_login.set(sys::starts_at_login());
                    },
                }
                ToggleRow { title: "Start hidden", info: if MAC { "Starts without a window, only in the menu bar." } else { "Starts without a window, only in the taskbar’s corner." }, on: p.starts_hidden, set: move |on| app().set(|p| p.starts_hidden = on) }
                ToggleRow {
                    title: if MAC { "Menu bar icon" } else { "Taskbar icon" }, info: "Without it, open Outloud again to get its window back.",
                    on: p.shows_menu_bar_icon, set: move |on| app().set(|p| p.shows_menu_bar_icon = on),
                }
            }
            Card { title: "Updates",
                Version {}
                ToggleRow {
                    title: "Look for updates", info: "Asks GitHub a few times a day whether there is a newer version. Nothing about you is sent.",
                    on: p.looks_for_updates, set: move |on| app().set(|p| p.looks_for_updates = on),
                }
            }
            Card { title: "Storage",
                ChoiceRow {
                    title: "Unload the model", info: "Gives its memory back when you don’t dictate. Loading it again takes about half a second.",
                    options: times, value: p.unloads_after, set: move |new| app().set(|p| p.unloads_after = new),
                }
                // On a Mac there is only one kind of graphics, and it works.
                if !MAC {
                    ToggleRow {
                        title: "Use the graphics card", info: "Much faster. Turn it off if the text comes out as nonsense.", on: p.uses_graphics,
                        set: move |on| app().set(|p| p.uses_graphics = on),
                    }
                }
                Place_ { title: "Data", info: "Your settings, your history and your recordings.", folder: app().folder.clone() }
                Place_ { title: "Downloaded models", info: "The cache shared by all Hugging Face tools.", folder: store::folder() }
            }
        }
    }
}

/// The version, and whether there is a newer one.
#[component]
fn Version() -> Element {
    use_topic(Topic::View);
    let status = updates::status();
    let note = match &status {
        Status::Unknown => String::new(),
        Status::Checking => t("Looking…"),
        Status::Latest => t("This is the latest version"),
        Status::Found(version) => tf("Outloud %@ is out", &[version]),
        Status::Downloading(share) => tf("%@ downloaded", &[&words::percent(*share)]),
        Status::Failed => t("GitHub can’t be reached. Check the connection."),
    };
    let is_busy = matches!(status, Status::Checking | Status::Downloading(_));
    rsx! {
        Row { title: "Version", info: "The version of Outloud on this computer.", note,
            span { class: "path", {env!("CARGO_PKG_VERSION")} }
            if matches!(status, Status::Found(_)) {
                button { class: "main", onclick: move |_| updates::ask(), {t("Update…")} }
            } else {
                button { disabled: is_busy, onclick: move |_| updates::check_now(), {t("Check now")} }
            }
        }
    }
}

fn restart() {
    let is_busy = || app().dictation.busy_with().is_some() || app().files.is_running();
    loop {
        // Not while someone talks or files are read: that would be lost.
        while is_busy() {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        if !app().desk.settle() {
            return;
        }
        if !is_busy() {
            break;
        }
    }
    app().end();
    sys::on_main(|| {
        sys::restart();
        crate::app::leave();
    });
}

/// Where something is kept.
#[component]
#[allow(non_snake_case)]
fn Place_(title: String, info: String, folder: PathBuf) -> Element {
    let name = crate::models::shorten(&folder.to_string_lossy());
    rsx! {
        Row { title, info,
            span { class: "path", title: "{name}", "{name}" }
            button { onclick: move |_| sys::open(&folder), {t("Open")} }
        }
    }
}

#[component]
pub fn Assistant() -> Element {
    use_topic(Topic::Preferences);
    let p = app().preferences();
    let mut key = use_signal(|| assistant::key(&app().prefer(|p| p.server_url.clone())).unwrap_or_default());
    let mut outcome = use_signal(|| None::<String>);
    let mut is_trying = use_signal(|| false);
    let mut choices = vec![(prefs::Assistant::Off, t("Off"))];
    if MAC {
        choices.push((prefs::Assistant::Apple, t("Apple’s model on this Mac")));
    }
    choices.push((prefs::Assistant::Server, t("A server of my choice")));
    let attempt = move |_| {
        is_trying.set(true);
        spawn(async move {
            let request = instructions::restyle("so um can we meet at five no wait at six tomorrow", "A polite message");
            let answer = away(move || assistant::answer(&request, &app().preferences())).await;
            outcome.set(answer.map(|a| a.unwrap_or_else(|error| error)));
            is_trying.set(false);
        });
    };
    rsx! {
        SettingsPage {
            Card { title: "Assistant",
                ChoiceRow {
                    title: "Assistant", info: "Used for styles, editing by voice and some translations. Speech itself is always recognised on this computer.",
                    options: choices, value: p.assistant, set: move |a| app().set(|p| p.assistant = a),
                }
                if p.assistant == prefs::Assistant::Server {
                    Row { title: "Address", info: "Any server with an OpenAI-style chat API. Your text goes to that address, and nowhere else.",
                        TextField { class: "wide", label: t("Address"), hint: "http://localhost:11434/v1", value: p.server_url.clone(), set: move |text: String| {
                            // Each server has a key of its own.
                            if assistant::origin(&text) != assistant::origin(&app().prefer(|p| p.server_url.clone())) {
                                key.set(assistant::key(&text).unwrap_or_default());
                            }
                            app().set(|p| p.server_url = text);
                        } }
                    }
                    Row { title: "Model", info: "The model’s name as the server knows it.",
                        TextField { class: "wide", label: t("Model"), hint: t("Name of the model"), value: p.server_model.clone(), set: move |text| app().set(|p| p.server_model = text) }
                    }
                    Row { title: "Key", info: "Not needed for most local servers. Kept with the system’s passwords.",
                        TextField {
                            class: "wide", secret: true, label: t("Key"), value: key(),
                            set: move |text: String| {
                                assistant::set_key(&app().prefer(|p| p.server_url.clone()), &text);
                                key.set(text);
                            },
                        }
                    }
                }
                if p.assistant != prefs::Assistant::Off {
                    div { class: "row trying",
                        button { disabled: is_trying(), onclick: attempt, {t("Try it")} }
                        if is_trying() { i { class: "busy" } }
                        if let Some(text) = outcome() { p { "{text}" } }
                    }
                }
            }
            if p.assistant != prefs::Assistant::Off { Styles { styles: p.styles.clone() } }
        }
    }
}

/// A different way of writing in each app.
#[component]
fn Styles(styles: Vec<AppStyle>) -> Element {
    let candidates = move |()| {
        let used = app().prefer(|p| p.styles.iter().map(|s| s.app.clone()).collect::<Vec<_>>());
        let add = |(id, name): (String, String)| {
            Item::new(name.clone(), "", move || {
                let style = AppStyle { id: Uuid::new_v4(), app: id.clone(), app_name: name.clone(), instructions: String::new() };
                app().set(|p| p.styles.push(style));
            })
        };
        sys::open_apps().into_iter().filter(|(id, _)| !used.contains(id)).map(add).collect::<Vec<_>>()
    };
    rsx! {
        Card { title: "Styles",
            for (i, style) in styles.into_iter().enumerate() {
                div { key: "{style.id}", class: "row stacked",
                    div { class: "line",
                        AppIcon { id: style.app.clone() }
                        strong { "{style.app_name}" }
                        IconButton { icon: "trash-2", label: t("Delete"), onclick: move |_| app().set(|p| drop(p.styles.remove(i))) }
                    }
                    TextArea { label: t("Style"), hint: t("Short and casual, no full stop at the end"), value: style.instructions, set: move |text| app().set(|p| p.styles[i].instructions = text) }
                }
            }
            Row { title: "A style for an app", info: "What you dictate into it is rewritten that way. Open the app first to see it in the list.",
                MenuButton { icon: "plus", label: t("Add an app"), shows_label: true, items: candidates }
            }
        }
    }
}

#[component]
fn AppIcon(id: String) -> Element {
    let source = use_hook(|| sys::app_icon(&id).map(|png| format!("data:image/png;base64,{}", base64(&png))));
    rsx! { if let Some(source) = source { img { src: "{source}", width: "22", height: "22", alt: "" } } }
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let bits = chunk.iter().fold(0u32, |all, byte| all << 8 | u32::from(*byte)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            text.push(if i <= chunk.len() { LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn encodes_in_base_64() {
        assert_eq!(["", "f", "fo", "foo", "foob"].map(|s| super::base64(s.as_bytes())), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }
}
