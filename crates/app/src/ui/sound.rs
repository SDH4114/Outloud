//! Listening to a sound, recording one, and editing it.

use super::{
    Item, open_menu,
    library::reveal_label,
    parts::{Icon, IconButton, KeyCap, MenuButton, Page, Progress, Strip, Waveform},
    use_topic,
    wave::{Overview, Wave, use_head},
};
use crate::{
    app::{Place, Topic, app, go},
    commands::Command,
    desk::{Phase, Recording, SPEEDS},
    sys,
    words::{self, decimal, t, tf},
};
use dioxus::prelude::*;
use talky_core::{SoundSource, sound_edit::clock};

fn in_seconds(seconds: f64, decimals: usize) -> String {
    clock((seconds * SoundSource::RATE as f64) as usize, decimals)
}

#[component]
pub fn Sound() -> Element {
    use_topic(Topic::Sound);
    use_hook(|| go(|| app().desk.find_recordings()));
    let (phase, name, is_changed, recording, exporting, shows_help) =
        app().desk.look(|s| (s.phase.clone(), s.name.clone(), s.edit.clone(), s.open_recording(), s.exporting, s.shows_help));
    let is_changed = is_changed.count() > 0 && app().desk.has_changes();
    let help = rsx! { if shows_help { Help {} } };
    match phase {
        Phase::Empty => rsx! { Page { title: t("Sound"), Start {} } {help} },
        Phase::Opening(share) => rsx! {
            Page { title: t("Sound"), fills: true,
                div { class: "waiting",
                    Progress { share: (share > 0.0).then_some(share) }
                    p { {t("Reading the sound")} }
                    button { onclick: move |_| app().desk.cancel_opening(), {t("Cancel")} }
                }
            }
        },
        Phase::Recording => rsx! { Page { title: t("Sound"), fills: true, Recorder {} } },
        Phase::Ready => {
            let tools = rsx! {
                Tool { command: Command::Undo }
                Tool { command: Command::Redo }
                if let Some(recording) = recording {
                    IconButton { icon: "pencil", label: t("Rename…"), onclick: move |_| app().desk.ask_to_rename(recording.clone()) }
                }
                Tool { command: Command::Help }
                Tool { command: Command::Open }
                Tool { command: Command::Transcribe }
                if let Some(share) = exporting {
                    span { class: "ring", style: "--share:{share}" }
                } else {
                    button { class: "main", title: Command::Export.help(), disabled: !can(Command::Export), onclick: move |_| perform(Command::Export), Icon { name: "share", size: 14 } {Command::Export.title()} }
                }
            };
            rsx! {
                Page { title: name, note: if is_changed { t("Not exported") } else { String::new() }, fills: true, tools, back: move |()| app().desk.close(), Editor {} }
                {help}
            }
        }
    }
}

fn can(command: Command) -> bool {
    app().desk.look(|s| s.can(command))
}
fn perform(command: Command) {
    app().desk.perform(command);
}

/// A button for a command, with its key in the tooltip.
#[component]
fn Tool(command: Command) -> Element {
    use_topic(Topic::Sound);
    let is_on = command == Command::Loop && app().desk.look(|s| s.loops);
    rsx! { IconButton { icon: command.icon(), label: command.help(), class: if is_on { "on" } else { "" }, disabled: !can(command), onclick: move |_| perform(command) } }
}

#[component]
fn Start() -> Element {
    use_topic(Topic::Sound);
    use_topic(Topic::View);
    let recordings = app().desk.look(|s| s.recordings.clone());
    let hint = if app().look(|v| v.can_hear) || crate::trial::microphone().is_some() {
        "Just the sound, in full quality, without turning it into text."
    } else {
        "Allow the microphone in System Settings"
    };
    rsx! {
        div { class: "strips",
            Strip {
                icon: "play", action: Command::Open.title(), onclick: move |_| perform(Command::Open), title: rsx! { {t("Drop a video or audio file")} },
                hint: t("It plays at once, and can be cut and improved. The file itself never changes."), side: rsx! { KeyCap { label: Command::Open.key() } },
            }
            Strip {
                icon: "mic", action: t("Record"), onclick: move |_| perform(Command::Record), title: rsx! { {t("Record")} },
                hint: t(hint), side: rsx! { KeyCap { label: Command::Record.key() } },
            }
        }
        if !recordings.is_empty() {
            section { class: "recordings",
                h2 { {t("Your recordings")} }
                for recording in recordings { RecordingRow { key: "{recording.path:?}", recording } }
            }
        }
    }
}

#[component]
fn RecordingRow(recording: Recording) -> Element {
    let (path, menu, named, exported, gone) =
        (recording.path.clone(), recording.clone(), recording.clone(), recording.path.clone(), recording.clone());
    let items = move || {
        let (a, b, c, d, e, f) = (menu.path.clone(), menu.clone(), menu.path.clone(), menu.path.clone(), menu.path.clone(), menu.clone());
        vec![
            Item::new(t("Open"), "play", move || app().desk.open(a.clone(), true)),
            Item::new(t("Rename…"), "pencil", move || app().desk.ask_to_rename(b.clone())),
            Item::new(t("Get the text"), "text-quote", move || {
                app().files.add(vec![c.clone()], false);
                app().go_to(Place::Files);
            }),
            Item::new(t("Export a copy…"), "share", move || app().export_copy(d.clone())),
            Item::new(reveal_label(), "folder", move || sys::reveal(&e)),
            Item::new(t("Move to Trash"), "trash-2", move || app().desk.trash(&f)).danger(),
        ]
    };
    let context = items.clone();
    rsx! {
        div {
            class: "recording", role: "button", tabindex: "0",
            onclick: move |_| app().desk.open(path.clone(), true), oncontextmenu: move |event| open_menu(&event, context()),
            span { class: "play", Icon { name: "play", size: 14 } }
            if recording.is_named() { strong { {recording.name()} } }
            span { class: if recording.is_named() { "date" }, {words::date_and_time(recording.date)} }
            div { class: "actions",
                IconButton { icon: "pencil", label: t("Rename…"), onclick: move |_| app().desk.ask_to_rename(named.clone()) }
                IconButton { icon: "share", label: t("Export a copy…"), onclick: move |_| app().export_copy(exported.clone()) }
                IconButton { icon: "trash-2", label: t("Move to Trash"), onclick: move |_| app().desk.trash(&gone) }
            }
            span { class: "length", {in_seconds(recording.seconds, 0)} }
            MenuButton { icon: "ellipsis", label: t("More"), items: move |()| items() }
        }
    }
}

#[component]
fn Recorder() -> Element {
    use_topic(Topic::Sound);
    let (recorded, into, count, levels) = app().desk.look(|s| {
        (s.recorded, s.records_into.clone(), s.edit.count(), s.levels[s.levels.len().saturating_sub(220)..].to_vec())
    });
    let place = into.map(|place| {
        if !place.is_empty() {
            tf("Replaces %@ – %@, %@ long", &[&clock(place.start, 1), &clock(place.end, 1), &clock(place.len(), 1)])
        } else if place.start == count {
            t("Goes on at the end")
        } else {
            tf("Goes in at %@", &[&clock(place.start, 1)])
        }
    });
    rsx! {
        div { class: "recorder",
            time { {in_seconds(recorded, 1)} }
            if let Some(place) = place { p { "{place}" } }
            Waveform { levels }
            button { class: "round big", aria_label: t("Finish"), title: t("Finish"), onclick: move |_| app().desk.finish_recording(), Icon { name: "square", size: 24 } }
            p {
                KeyCap { label: Command::Record.key() }
                {t("finishes the recording")}
                button { class: "plain", onclick: move |_| app().desk.cancel_recording(), KeyCap { label: "Esc" } {t("throws it away")} }
            }
        }
    }
}

#[component]
fn Editor() -> Element {
    use_topic(Topic::Sound);
    let (count, notice, selection, is_playing, speed, has_selection) =
        app().desk.look(|s| (s.edit.count(), s.notice.clone(), s.selection.clone(), s.is_playing(), s.speed, s.selection.is_some()));
    let status = match (notice, selection) {
        (Some(notice), _) => notice,
        (None, Some(s)) => tf("%@ – %@  ·  %@ selected", &[&clock(s.start, 1), &clock(s.end, 1), &clock(s.len(), 1)]),
        _ => t("Drag to select. Double-click selects a phrase."),
    };
    let record_title = move |command: Command| if command == Command::Record && has_selection { t("Re-record") } else { command.title() };
    let additions = move |()| {
        [Command::Record, Command::RecordAtEnd, Command::AddFile, Command::AddFileAtEnd]
            .map(|c| {
                let item = Item::new(record_title(c), c.icon(), move || perform(c)).detail(c.key());
                if c == Command::AddFile { item.line() } else { item }
            })
            .to_vec()
    };
    let groups: [&[Command]; 4] = [
        &[Command::Keep, Command::Delete, Command::Silence],
        &[Command::FadeIn, Command::FadeOut],
        &[Command::Quieter, Command::Louder, Command::Normalise],
        &[Command::ShortenPauses],
    ];
    let big = move |command: Command| {
        rsx! {
            button {
                class: if command == Command::Record { "voice" }, title: command.help(), disabled: !can(command), onclick: move |_| perform(command),
                Icon { name: command.icon(), size: 18 }
                span { {record_title(command)} }
            }
        }
    };
    let speed_name = |speed: f64| format!("{}×", decimal(speed, 2));
    let speeds = move |()| SPEEDS.iter().map(|s| Item::new(speed_name(*s), "", move || app().desk.set_speed(*s)).on(*s == speed)).collect::<Vec<_>>();
    rsx! {
        div { class: "editor",
            div { class: "board",
                Wave {}
                if count == 0 { p { class: "nothing", {tf("Nothing is left. %@ brings it back.", &[&Command::Undo.key()])} } }
                Overview {}
                div { class: "status",
                    span { "{status}" }
                    Tool { command: Command::ZoomOut }
                    Tool { command: Command::ZoomToFit }
                    Tool { command: Command::ZoomIn }
                }
            }
            div { class: "toolbox",
                div { class: "group", {big(Command::Record)} MenuButton { icon: "plus", label: t("Add"), shows_label: true, items: additions } }
                for (i, group) in groups.into_iter().enumerate() {
                    div { key: "{i}", class: "group", for command in group { {big(*command)} } }
                }
            }
            div { class: "transport",
                Clock { count }
                div { class: "keys",
                    Tool { command: Command::ToStart }
                    Tool { command: Command::Back }
                    button { class: "round", title: Command::Play.help(), aria_label: Command::Play.title(), disabled: !can(Command::Play), onclick: move |_| perform(Command::Play), Icon { name: if is_playing { "pause" } else { "play" }, size: 22 } }
                    Tool { command: Command::Forward }
                    Tool { command: Command::ToEnd }
                }
                div { class: "side",
                    Tool { command: Command::Loop }
                    MenuButton { icon: "", label: speed_name(speed), shows_label: true, items: speeds }
                }
            }
        }
    }
}

/// On its own, since it changes with every frame while playing.
#[component]
fn Clock(count: usize) -> Element {
    let head = use_head();
    rsx! { div { class: "clock", time { {clock(head(), 1)} } small { {tf("of %@", &[&clock(count, 1)])} } } }
}

#[component]
fn Help() -> Element {
    let groups = Command::groups();
    let close = move |_| perform(Command::Help);
    let list = |group: &(&'static str, Vec<Command>)| {
        rsx! {
            section {
                h3 { {t(group.0)} }
                for command in group.1.iter() { div { span { {command.title()} } KeyCap { label: command.key() } } }
            }
        }
    };
    let zoom = if cfg!(target_os = "macos") { "Scroll to move along the sound, pinch or ⌘-scroll to zoom, ⇧-click to extend the selection." } else { "Scroll to move along the sound, Ctrl-scroll to zoom, Shift-click to extend the selection." };
    rsx! {
        div { class: "scrim", onclick: close,
            div { class: "dialog help", role: "dialog", aria_label: t("Shortcuts"), onclick: move |e| e.stop_propagation(),
                div { class: "top", h2 { {t("Shortcuts")} } button { class: "main", onclick: close, {t("Done")} } }
                div { class: "columns",
                    for (i, column) in [0..2, 2..4, 4..7].into_iter().enumerate() {
                        div { key: "{i}", for group in &groups[column] { {list(group)} } }
                    }
                }
                p { {t(zoom)} " " {t("Volume and fades change the selection, or everything when nothing is selected; a fade then takes 1 second.")} }
            }
        }
    }
}
