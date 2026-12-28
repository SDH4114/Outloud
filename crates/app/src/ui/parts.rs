//! Pieces that every page is made of.

use super::{Item, open_menu, use_topic};
use crate::{
    app::{Place, Topic, app},
    dialogs, shell, sys,
    shortcut::Shortcut,
    words::t,
};
use dioxus::prelude::*;
use std::{path::PathBuf, sync::atomic::Ordering::Relaxed};

macro_rules! icons {
    ($($name:literal)+) => {
        fn drawing(name: &str) -> &'static str {
            match name {
                $($name => include_str!(concat!("../../assets/icons/", $name, ".svg")),)+
                _ => "",
            }
        }
    };
}
icons! {
    "app-window" "arrow-right" "audio-lines" "audio-waveform" "book-a" "check" "chevron-down" "chevron-left" "chevron-right" "chevron-up" "circle"
    "circle-alert" "circle-arrow-down" "circle-check" "circle-dot" "circle-question-mark" "circle-x" "clock" "command" "copy" "crop"
    "download" "ellipsis" "file-plus" "fold-horizontal" "folder" "headphones" "info" "keyboard" "languages" "layers" "magnet" "mic" "move-horizontal" "package" "pause"
    "pencil" "play" "plus" "redo-2" "refresh-cw" "repeat" "rotate-ccw" "rotate-cw" "scissors" "search" "settings" "share" "skip-back" "skip-forward"
    "square" "text-cursor" "text-quote" "trash-2" "trending-down" "trending-up" "undo-2" "volume-1" "volume-2" "volume-x"
    "wand-sparkles" "x" "zoom-in" "zoom-out"
}

#[component]
pub fn Icon(name: String, #[props(default = 16)] size: u32) -> Element {
    // Only our own files go in here.
    rsx! { span { class: "icon", style: "width:{size}px;height:{size}px", aria_hidden: "true", dangerous_inner_html: drawing(&name) } }
}

/// A button that is only an icon.
#[component]
pub fn IconButton(
    icon: String,
    /// What it does, in the interface's language.
    label: String,
    #[props(default)] class: String,
    #[props(default)] disabled: bool,
    onclick: EventHandler<MouseEvent>,
) -> Element {
    rsx! {
        button {
            class: "icon-button {class}", title: "{label}", aria_label: "{label}", disabled,
            onclick: move |event| {
                event.stop_propagation();
                onclick(event);
            },
            Icon { name: icon }
        }
    }
}

#[component]
pub fn KeyCap(label: String) -> Element {
    rsx! { kbd { "{label}" } }
}

/// Loudness as a row of rounded strokes, newest on the right.
#[component]
pub fn Waveform(levels: Vec<f32>) -> Element {
    let last = levels.len().saturating_sub(1).max(1) as f32;
    rsx! {
        div { class: "waveform", aria_hidden: "true",
            for (i, level) in levels.iter().enumerate() {
                i { key: "{i}", style: "height:{level * 100.0:.0}%;opacity:{0.35 + 0.65 * i as f32 / last:.2}" }
            }
        }
    }
}

/// A page: its name and buttons on top, and the rest scrolling under them.
#[component]
pub fn Page(
    title: String,
    #[props(default)] note: String,
    /// Leads back to where this page belongs.
    back: Option<EventHandler<()>>,
    /// Whether the page fills the window instead of scrolling.
    #[props(default)] fills: bool,
    tools: Option<Element>,
    children: Element,
) -> Element {
    let back_label = t("Back");
    rsx! {
        header {
            super::Grip {}
            if let Some(back) = back {
                IconButton { icon: "chevron-left", label: back_label, class: "back", onclick: move |_| back(()) }
            }
            h1 { title: "{title}", "{title}" }
            if !note.is_empty() { span { class: "note", "{note}" } }
            div { class: "tools", {tools} }
        }
        if fills { div { class: "fill", {children} } } else { main { div { class: "column", {children} } } }
    }
}

/// A page of the settings, under the tabs that lead to all of them.
#[component]
pub fn SettingsPage(children: Element) -> Element {
    use_topic(Topic::View);
    let current = app().look(|v| v.place);
    let tabs = [
        (Place::Settings, "General", "settings"),
        (Place::Text, "Text", "text-cursor"),
        (Place::Talking, "While you talk", "audio-lines"),
        (Place::Shortcuts, "Shortcuts", "command"),
        (Place::Assistant, "Assistant", "wand-sparkles"),
        (Place::App, "App", "app-window"),
    ];
    rsx! {
        Page { title: t("Settings"),
            div { class: "tabs", role: "group", aria_label: t("Settings"),
                for (place, name, icon) in tabs {
                    button {
                        key: "{name}", class: if place == current { "on" }, aria_current: if place == current { "page" },
                        onclick: move |_| app().go_to(place),
                        Icon { name: icon }
                        span { {t(name)} }
                    }
                }
            }
            div { class: "cards", {children} }
        }
    }
}

#[component]
pub fn Card(title: String, #[props(default)] footer: String, children: Element) -> Element {
    rsx! {
        section { class: "card",
            h2 { {t(&title)} }
            div { class: "rows", {children} }
            if !footer.is_empty() { p { class: "footer", {t(&footer)} } }
        }
    }
}

/// A name, an explanation behind the “i”, and the control on the right.
#[component]
pub fn Row(
    title: String,
    #[props(default)] info: String,
    #[props(default)] note: String,
    #[props(default)] warns: bool,
    children: Element,
) -> Element {
    rsx! {
        div { class: "row",
            div { class: "name",
                div {
                    span { {t(&title)} }
                    if !info.is_empty() { Info { text: t(&info) } }
                }
                if !note.is_empty() { small { class: if warns { "bad" }, "{note}" } }
            }
            div { class: "control", {children} }
        }
    }
}

#[component]
pub fn Info(text: String) -> Element {
    let mut is_open = use_signal(|| false);
    let label = t("About this setting");
    rsx! {
        span { class: "info",
            button { class: "plain", title: "{text}", aria_label: "{label}", aria_expanded: is_open(), onclick: move |_| is_open.toggle(),
                Icon { name: "info", size: 14 }
            }
            if is_open() {
                div { class: "cover", onclick: move |_| is_open.set(false) }
                div { class: "popover", "{text}" }
            }
        }
    }
}

#[component]
pub fn Switch(title: String, on: bool, #[props(default)] disabled: bool, set: EventHandler<bool>) -> Element {
    rsx! {
        input { class: "switch", r#type: "checkbox", role: "switch", aria_label: t(&title), checked: on, disabled, onchange: move |e| set(e.checked()) }
    }
}

#[component]
pub fn ToggleRow(title: String, info: String, on: bool, set: EventHandler<bool>) -> Element {
    rsx! { Row { title: title.clone(), info, Switch { title, on, set } } }
}

/// A menu of choices.
#[component]
pub fn Choice(
    title: String,
    /// In the interface's language.
    names: Vec<String>,
    chosen: usize,
    #[props(default)] disabled: bool,
    set: EventHandler<usize>,
) -> Element {
    rsx! {
        span { class: "select",
            select {
                aria_label: t(&title), disabled, value: "{chosen}",
                onchange: move |e| if let Ok(i) = e.value().parse() { set(i) },
                for (i, name) in names.iter().enumerate() { option { key: "{i}", value: "{i}", selected: i == chosen, "{name}" } }
            }
            Icon { name: "chevron-down", size: 13 }
        }
    }
}

/// One of a few values, each with its name.
#[component]
pub fn ChoiceRow<T: Clone + PartialEq + 'static>(
    title: String,
    info: String,
    options: Vec<(T, String)>,
    value: T,
    #[props(default)] disabled: bool,
    set: EventHandler<T>,
) -> Element {
    let names = options.iter().map(|(_, name)| name.clone()).collect::<Vec<_>>();
    let chosen = options.iter().position(|(v, _)| *v == value).unwrap_or(0);
    rsx! {
        Row { title: title.clone(), info,
            Choice { title, names, chosen, disabled, set: move |i: usize| set(options[i].0.clone()) }
        }
    }
}

/// While it has the keyboard, letters aren't shortcuts.
#[component]
pub fn TextField(
    label: String,
    value: String,
    #[props(default)] hint: String,
    #[props(default)] class: String,
    #[props(default)] secret: bool,
    #[props(default)] focused: bool,
    set: EventHandler<String>,
    enter: Option<EventHandler<()>>,
) -> Element {
    use_drop(|| shell::TYPING.store(false, Relaxed));
    rsx! {
        input {
            class: "{class}", r#type: if secret { "password" } else { "text" }, aria_label: "{label}", placeholder: "{hint}", value: "{value}",
            spellcheck: "false", autocomplete: "off",
            oninput: move |e| set(e.value()),
            onfocusin: move |_| shell::TYPING.store(true, Relaxed),
            onfocusout: move |_| shell::TYPING.store(false, Relaxed),
            onmounted: move |e| async move { if focused { let _ = e.set_focus(true).await; } },
            onkeydown: move |e| {
                if e.key() == Key::Enter && let Some(enter) = enter {
                    e.stop_propagation();
                    enter(());
                }
            },
        }
    }
}

#[component]
pub fn TextArea(label: String, value: String, hint: String, set: EventHandler<String>) -> Element {
    use_drop(|| shell::TYPING.store(false, Relaxed));
    let lines = value.lines().count().max(value.chars().count() / 60 + 1).clamp(1, 6);
    rsx! {
        textarea {
            rows: "{lines}", aria_label: "{label}", placeholder: "{hint}", value: "{value}",
            oninput: move |e| set(e.value()),
            onfocusin: move |_| shell::TYPING.store(true, Relaxed),
            onfocusout: move |_| shell::TYPING.store(false, Relaxed),
            onkeydown: move |e| if e.key() == Key::Enter { e.stop_propagation() },
        }
    }
}

/// Words in capsules, each with a cross.
#[component]
pub fn Chips(items: Vec<(String, String)>, remove: EventHandler<String>) -> Element {
    let label = t("Remove");
    rsx! {
        div { class: "chips",
            for (id, name) in items {
                button { key: "{id}", aria_label: "{label} {name}", onclick: move |_| remove(id.clone()), "{name}", Icon { name: "x", size: 12 } }
            }
        }
    }
}

#[component]
pub fn FolderRow(title: String, none: String, folder: Option<PathBuf>, #[props(default)] disabled: bool, set: EventHandler<Option<PathBuf>>) -> Element {
    let name = folder.as_ref().map_or_else(|| t(&none), |f| crate::models::shorten(&f.to_string_lossy()));
    rsx! {
        Row { title,
            span { class: "path", title: "{name}", "{name}" }
            if folder.is_some() { button { disabled, onclick: move |_| set(None), {t("Clear")} } }
            button { disabled, onclick: move |_| pick_folder(set), {t("Choose…")} }
        }
    }
}

/// Asks for a folder without holding anything up.
pub fn pick_folder(set: EventHandler<Option<PathBuf>>) {
    spawn(async move {
        if let Ok(Some(folder)) = tokio::task::spawn_blocking(dialogs::pick_folder).await {
            set(Some(folder));
        }
    });
}

/// Click, then press the new shortcut.
#[component]
pub fn ShortcutField(
    shortcut: Option<Shortcut>,
    standard: Option<Shortcut>,
    /// Whether a key may stand alone, Escape included. It must not for a shortcut that is always on.
    #[props(default)] allows_plain: bool,
    set: EventHandler<Option<Shortcut>>,
) -> Element {
    let mut listens = use_signal(|| false);
    use_drop(move || if *listens.peek() { shell::end_capture(None) });
    let label = if listens() { t("Press keys…") } else { shortcut.as_ref().map_or_else(|| t("Set…"), Shortcut::label) };
    let is_standard = shortcut == standard;
    let listen = move |_| {
        if listens() {
            return shell::end_capture(None);
        }
        let is_listening = shell::capture(allows_plain, move |chosen| {
            listens.set(false);
            if chosen.is_some() {
                set(chosen);
            }
        });
        listens.set(is_listening);
    };
    rsx! {
        button { class: if listens() { "shortcut on" } else { "shortcut" }, onclick: listen, "{label}" }
        if shortcut.is_some() && !listens() {
            IconButton { icon: "circle-x", label: t("Clear"), onclick: move |_| set(None) }
        }
        IconButton { icon: "rotate-ccw", label: t("Back to the default"), disabled: is_standard, onclick: move |_| set(standard.clone()) }
    }
}

/// A round button with a line about what it does.
#[component]
pub fn Strip(icon: String, action: String, onclick: EventHandler<()>, title: Element, hint: String, side: Option<Element>) -> Element {
    rsx! {
        div { class: "strip",
            button { class: "round", title: "{action}", aria_label: "{action}", onclick: move |_| onclick(()), Icon { name: icon, size: 21 } }
            div { class: "about",
                div { class: "title", {title} }
                p { "{hint}" }
            }
            {side}
        }
    }
}

#[component]
pub fn Progress(share: Option<f64>) -> Element {
    rsx! { div { class: if share.is_some() { "progress" } else { "progress unknown" }, role: "progressbar", i { style: "width:{share.unwrap_or(0.3) * 100.0:.0}%" } } }
}

#[component]
pub fn PermissionRows() -> Element {
    use_topic(Topic::View);
    let (can_hear, can_type) = app().look(|v| (v.can_hear, v.can_type));
    let row = |title: &str, why: &str, missing: &str, granted: bool, ask: fn()| {
        rsx! {
            Row { title, note: t(if granted { why } else { missing }),
                if granted {
                    span { class: "good", Icon { name: "circle-check" } {t("Allowed")} }
                } else {
                    button { onclick: move |_| ask(), {t("Allow…")} }
                }
            }
        }
    };
    rsx! {
        {row("Microphone", "To hear you", "To hear you", can_hear, sys::ask_to_hear)}
        // Windows lets every program type.
        if cfg!(target_os = "macos") { {row("Accessibility", "To type for you and notice the shortcut",
            "To type for you and notice the shortcut. If it’s on in System Settings already, remove Outloud from that list and add it again.", can_type, sys::ask_to_type)} }
    }
}

/// A button that opens a menu under itself.
#[component]
pub fn MenuButton(icon: String, label: String, #[props(default)] class: String, #[props(default)] shows_label: bool, items: Callback<(), Vec<Item>>) -> Element {
    rsx! {
        button {
            class: if shows_label { "{class}" } else { "icon-button {class}" }, title: "{label}", aria_label: "{label}", aria_haspopup: "menu",
            onclick: move |event| {
                event.stop_propagation();
                open_menu(&event, items(()));
            },
            Icon { name: icon }
            if shows_label { "{label}" }
        }
    }
}
