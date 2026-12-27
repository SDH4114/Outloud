//! Listening to a sound, recording one, and editing it.

use super::{
    Item, open_menu,
    library::reveal_label,
    parts::{Icon, IconButton, KeyCap, MenuButton, Page, Progress, Strip, Waveform},
    use_topic,
    wave::{HINT, Meter, Overview, Tracks, use_head},
};
use crate::{
    app::{Place, Topic, app, go},
    commands::Command,
    desk::{Phase, Recording, SPEEDS, Spot, track_name},
    sys,
    words::{self, decimal, t, tf},
};
use dioxus::prelude::*;
use outloud_core::{SoundSource, sound_edit::clock};

fn in_seconds(seconds: f64, decimals: usize) -> String {
    clock((seconds * SoundSource::RATE as f64) as usize, decimals)
}

#[component]
pub fn Sound() -> Element {
    use_topic(Topic::Sound);
    use_hook(|| go(|| app().desk.find_recordings()));
    let (phase, name, has_sound, recording, exporting, shows_help) =
        app().desk.look(|s| (s.phase.clone(), s.name.clone(), s.count() > 0, s.open_recording(), s.exporting, s.shows_help));
    let adds_to = app().desk.look(|s| s.take.is_some());
    let is_changed = has_sound && app().desk.has_changes();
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
        Phase::Recording if adds_to => rsx! { Page { title: name, note: t("Recording"), fills: true, Editor {} } },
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
pub fn perform(command: Command) {
    app().desk.perform(command);
}
/// A command in a menu, if it can be done now.
pub fn item(command: Command) -> Option<Item> {
    can(command).then(|| Item::new(command.title(), command.icon(), move || perform(command)).detail(command.key()))
}

/// A button for a command, with its key in the tooltip.
#[component]
fn Tool(command: Command) -> Element {
    use_topic(Topic::Sound);
    let is_on = app().desk.look(|s| (command == Command::Loop && s.loops) || (command == Command::Snap && s.snaps));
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
    let (recorded, levels) = app().desk.look(|s| (s.recorded, s.levels[s.levels.len().saturating_sub(220)..].to_vec()));
    rsx! {
        div { class: "recorder",
            time { {in_seconds(recorded, 1)} }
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
    let (count, notice, selection, chosen, is_playing, speed, adding, is_recording) = app().desk.look(|s| {
        let chosen = s.now.mix.span(&s.now.chosen).map(|span| (s.now.chosen.len(), span));
        (s.count(), s.notice.clone(), s.now.selection.clone(), chosen, s.is_playing(), s.speed, s.adding, s.phase == Phase::Recording)
    });
    let has_selection = selection.is_some();
    let status = match (HINT(), notice, selection, chosen) {
        (Some(hint), ..) => hint,
        (_, Some(notice), ..) => notice,
        (.., Some(s), _) => tf("%@ – %@  ·  %@ selected", &[&clock(s.start, 1), &clock(s.end, 1), &clock(s.len(), 1)]),
        (.., Some((1, s))) => tf("Clip: %@ – %@  ·  %@ long", &[&clock(s.start, 1), &clock(s.end, 1), &clock(s.len(), 1)]),
        (.., Some((clips, _))) => tf("Clips selected: %@", &[&clips]),
        _ => t("Drag a clip by its name, or drag below it to select time."),
    };
    let record_title = move |command: Command| if command == Command::Record && has_selection { t("Re-record") } else { command.title() };
    let additions = move |()| {
        [Command::Record, Command::RecordAtEnd, Command::RecordOnTop, Command::AddFile, Command::AddFileAtEnd, Command::AddFileOnTop]
            .map(|c| {
                let item = Item::new(record_title(c), c.icon(), move || perform(c)).detail(c.key());
                if c == Command::AddFile { item.line() } else { item }
            })
            .to_vec()
    };
    let groups: [&[Command]; 4] = [
        &[Command::Split, Command::Delete, Command::Keep, Command::Silence],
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
                Tracks {}
                if count == 0 && !is_recording { p { class: "nothing", {tf("Nothing is left. %@ brings it back.", &[&Command::Undo.key()])} } }
                Overview {}
                div { class: "status",
                    if let Some(share) = adding {
                        span { class: "adding", {t("Reading the sound")} Progress { share: (share > 0.0).then_some(share) } button { class: "plain", onclick: move |_| app().desk.cancel_opening(), {t("Cancel")} } }
                    } else {
                        span { role: "status", "{status}" }
                    }
                    Tool { command: Command::Snap }
                    Tool { command: Command::ZoomOut }
                    Tool { command: Command::ZoomToFit }
                    Tool { command: Command::ZoomIn }
                }
            }
            if is_recording { TakeBar {} } else {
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
                    Meter {}
                    Tool { command: Command::Loop }
                    MenuButton { icon: "", label: speed_name(speed), shows_label: true, items: speeds }
                }
            }
            }
        }
    }
}

/// While something is recorded for the sound that is open.
#[component]
fn TakeBar() -> Element {
    use_topic(Topic::Sound);
    let about = app().desk.look(|s| {
        let take = s.take.as_ref()?;
        Some(match take.spot {
            Spot::NewTrack => tf("On %@, while the others play. Headphones keep them out of the recording.", &[&track_name(&s.now.mix, take.track)?]),
            _ if take.replaces > 0 => tf("Replaces %@ – %@, %@ long", &[&clock(take.at, 1), &clock(take.at + take.replaces, 1), &clock(take.replaces, 1)]),
            Spot::End => t("Goes on at the end"),
            Spot::Here => tf("Goes in at %@", &[&clock(take.at, 1)]),
        })
    });
    let recorded = app().desk.look(|s| s.recorded);
    rsx! {
        div { class: "take",
            div { class: "clock", time { {in_seconds(recorded, 1)} } small { {about.unwrap_or_default()} } }
            button { onclick: move |_| app().desk.cancel_recording(), {t("Throw it away")} KeyCap { label: "Esc" } }
            button { class: "main", onclick: move |_| app().desk.finish_recording(), Icon { name: "square", size: 13 } {t("Finish")} }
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
    let more = if cfg!(target_os = "macos") {
        "Volume and fades change what’s selected, or else the whole track. ⌥-drag a clip to copy it, ⇧-click to pick several."
    } else {
        "Volume and fades change what’s selected, or else the whole track. Alt-drag a clip to copy it, Shift-click to pick several."
    };
    rsx! {
        div { class: "scrim", onclick: close,
            div { class: "dialog help", role: "dialog", aria_label: t("Shortcuts"), onclick: move |e| e.stop_propagation(),
                div { class: "top", h2 { {t("Shortcuts")} } button { class: "main", onclick: close, {t("Done")} } }
                div { class: "columns",
                    for (i, column) in [0..3, 3..5, 5..8].into_iter().enumerate() {
                        div { key: "{i}", for group in &groups[column] { {list(group)} } }
                    }
                }
                p { {t(zoom)} " " {t(more)} }
            }
        }
    }
}
