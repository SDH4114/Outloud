//! The windows and their pages. They only draw what the rest of the app knows and pass on what is asked for.

mod library;
mod models;
mod overlay;
mod parts;
mod settings;
mod sound;
mod transcript;
mod wave;
mod words_page;

use crate::{
    app::{self, Place, Topic, app},
    dialogs::{self, Look},
    shell,
    shortcut::Modifiers,
    trial,
    updates::{self, Status},
    words::{self, size, t, tf},
};
use dioxus::{
    html::HasFileData,
    desktop::{
        Config, LogicalSize, WindowBuilder, WindowCloseBehaviour, WindowEvent, muda,
        tao::event::Event,
        window,
    },
    prelude::*,
};
use parts::{Icon, PermissionRows, Row, TextField};
use std::{path::PathBuf, rc::Rc};

/// Draws the component again whenever `topic` changes.
pub fn use_topic(topic: Topic) {
    let mut version = use_signal(|| 0u64);
    use_future(move || {
        // From before the first drawing on: a change between that and the first wait would never show.
        let mut changes = app::watch(topic);
        async move {
            while changes.changed().await.is_ok() {
                version += 1;
            }
        }
    });
    // Reading it is what ties the component to it.
    let _ = version();
}

const STYLE: &str = include_str!("../../assets/style.css");
const SCRIPT: &str = include_str!("../../assets/page.js");

fn head(kind: &str) -> String {
    let system = if cfg!(target_os = "macos") { "mac" } else { "windows" };
    // Turkish capitals, Chinese or Japanese shapes of the same characters.
    let language = words::code();
    format!("<style>{STYLE}</style><script>const page=document.documentElement;page.className='{kind} {system}';page.lang='{language}';{SCRIPT}</script>")
}

fn data_folder() -> PathBuf {
    app().folder.join("WebView")
}

/// Opens the main window and runs the app until it ends.
pub fn run() -> ! {
    let main = WindowBuilder::new()
        .with_title("Outloud")
        // It's shown once there is something in it.
        .with_visible(false)
        .with_inner_size(LogicalSize::new(1120.0, 740.0))
        .with_min_inner_size(LogicalSize::new(760.0, 500.0));
    #[cfg(target_os = "macos")]
    let main = {
        use dioxus::desktop::tao::platform::macos::WindowBuilderExtMacOS;
        main.with_titlebar_transparent(true).with_title_hidden(true).with_fullsize_content_view(true)
    };
    #[cfg(windows)]
    let main = {
        use dioxus::desktop::tao::{platform::windows::IconExtWindows, window::Icon};
        main.with_window_icon(Icon::from_resource(1, None).ok())
    };
    let config = Config::new()
        .with_window(main)
        .with_menu(shell::main_menu())
        .with_close_behaviour(WindowCloseBehaviour::WindowHides)
        .with_exits_when_last_window_closes(false)
        .with_disable_context_menu(true)
        .with_data_directory(data_folder())
        .with_custom_head(head("main"))
        .with_on_window(|window, _| shell::add_window(window, false))
        .with_custom_event_handler(|event, _| match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, window_id, .. } if shell::is_main(*window_id) => shell::window_closed(),
            #[cfg(target_os = "macos")]
            Event::Opened { urls } => shell::open_files(urls.iter().filter_map(|u| u.to_file_path().ok()).collect()),
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => app().show(None),
            Event::LoopDestroyed => {
                app().end();
                crate::app::leave();
            }
            _ => (),
        });
    dioxus::desktop::launch::launch_virtual_dom(VirtualDom::new(Main), config)
}

fn open_overlay() {
    let builder = WindowBuilder::new()
        .with_title("overlay")
        .with_visible(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_focused(false)
        .with_inner_size(LogicalSize::new(620.0, 260.0));
    #[cfg(windows)]
    let builder = {
        use dioxus::desktop::tao::platform::windows::WindowBuilderExtWindows;
        builder.with_skip_taskbar(true)
    };
    let config = Config::new()
        .with_window(builder)
        .with_menu(None::<muda::Menu>)
        .with_background_color((0, 0, 0, 0))
        .with_data_directory(data_folder())
        .with_custom_head(head("overlay"))
        .with_on_window(|window, _| shell::add_window(window, true));
    window().new_window(VirtualDom::new(overlay::Overlay), config);
}

/// The part of the top that moves the window.
#[component]
pub fn Grip() -> Element {
    rsx! { div { class: "grip", onmousedown: move |_| window().drag(), ondoubleclick: move |_| window().toggle_maximized() } }
}

#[component]
fn Main() -> Element {
    use_topic(Topic::Preferences);
    use_topic(Topic::View);
    use_hook(|| {
        trial::add_page(window());
        open_overlay();
        app().launch();
        trial::listen();
        let starts_hidden = app().prefer(|p| p.starts_hidden && p.finished_setup);
        if starts_hidden { shell::window_closed() } else { shell::show_window() }
    });
    let mut is_targeted = use_signal(|| false);
    let is_set_up = app().prefer(|p| p.finished_setup);
    rsx! {
        div {
            class: "root", tabindex: "-1",
            onkeydown: key,
            ondragover: move |e| {
                e.prevent_default();
                if !is_targeted() { is_targeted.set(true) }
            },
            ondragleave: move |_| is_targeted.set(false),
            ondrop: move |e| {
                e.prevent_default();
                is_targeted.set(false);
                drop_files(e.files().iter().map(|f| f.path()).collect());
            },
            if is_set_up {
                Sidebar {}
                div { class: "detail", Detail {} }
            } else {
                Setup {}
            }
            if is_targeted() { DropHint {} }
            Dialog {}
            FloatingMenu {}
        }
    }
}

/// Keys nobody else wanted.
fn key(event: KeyboardEvent) {
    let held = event.modifiers();
    let modifiers = [Modifiers::CONTROL, Modifiers::OPTION, Modifiers::SHIFT, Modifiers::COMMAND]
        .into_iter()
        .zip([keyboard_types::CONTROL, keyboard_types::ALT, keyboard_types::SHIFT, keyboard_types::META])
        .filter(|(_, theirs)| held.contains(*theirs))
        .fold(Modifiers::NONE, |all, (own, _)| all.and(own));
    // On the Mac these were offered before the page got them.
    if cfg!(windows) && shell::key(&event.code().to_string(), modifiers, event.is_auto_repeating()) {
        return event.prevent_default();
    }
    let is_escape = event.key() == Key::Escape;
    if MENU.peek().is_some() {
        if is_escape {
            *MENU.write() = None;
        }
        return;
    }
    if let Some(buttons) = app().look(|v| v.questions.first().map(|q| q.buttons.clone())) {
        let wanted = if is_escape { Look::Plain } else { Look::Main };
        if is_escape || event.key() == Key::Enter {
            // A question without a way back is only something to read.
            let button = buttons.iter().position(|b| b.look == wanted).or((buttons.len() == 1).then_some(0));
            if let Some(button) = button {
                dialogs::answer(button, DRAFT.peek().clone());
            }
        }
        return;
    }
    if is_escape && app().look(|v| v.open.is_some()) {
        app().view(|v| v.open = None);
    }
    if cfg!(windows) && modifiers == Modifiers::MAIN {
        match event.code().to_string().as_str() {
            "KeyO" => shell::pick_files(),
            "Comma" => app().go_to(Place::Settings),
            "KeyQ" => app().quit(),
            _ => (),
        }
    }
}
use dioxus::prelude::Modifiers as KeyboardModifiers;
mod keyboard_types {
    use super::KeyboardModifiers;
    pub const CONTROL: KeyboardModifiers = KeyboardModifiers::CONTROL;
    pub const ALT: KeyboardModifiers = KeyboardModifiers::ALT;
    pub const SHIFT: KeyboardModifiers = KeyboardModifiers::SHIFT;
    pub const META: KeyboardModifiers = KeyboardModifiers::META;
}

#[component]
fn Sidebar() -> Element {
    use_topic(Topic::View);
    let section = app().look(|v| v.place.section());
    let rows = [
        (Place::All, "History", "text-quote"),
        (Place::Sound, "Sound", "audio-lines"),
        (Place::Words, "Words", "book-a"),
        (Place::Models, "Models", "package"),
        (Place::Settings, "Settings", "settings"),
    ];
    rsx! {
        nav {
            Grip {}
            for (place, name, icon) in rows {
                button {
                    key: "{name}", class: if place == section { "on" }, aria_current: if place == section { "page" },
                    onclick: move |_| app().go_to(place),
                    Icon { name: icon }
                    {t(name)}
                }
            }
            NewVersion {}
        }
    }
}

/// At the foot of the sidebar, for a version that was put off.
#[component]
fn NewVersion() -> Element {
    use_topic(Topic::View);
    match updates::status() {
        Status::Found(version) => rsx! {
            button { class: "new", onclick: move |_| updates::ask(), Icon { name: "circle-arrow-down" } {tf("Update to %@", &[&version])} }
        },
        Status::Downloading(share) => rsx! {
            div { class: "new", span { class: "ring", style: "--share:{share}" } {t("Updating…")} }
        },
        _ => rsx! {},
    }
}

#[component]
fn Detail() -> Element {
    use_topic(Topic::View);
    use_topic(Topic::History);
    let (place, open) = app().look(|v| (v.place, v.open));
    if let Some(entry) = open.and_then(|id| app().entry(id)) {
        return rsx! { transcript::Transcript { key: "{entry.id}", entry } };
    }
    match place {
        Place::All | Place::Dictations | Place::Files | Place::Inbox => rsx! { library::Library { place } },
        Place::Sound => rsx! { sound::Sound {} },
        Place::Words => rsx! { words_page::Words {} },
        Place::Models => rsx! { models::Models {} },
        Place::Settings => rsx! { settings::Main {} },
        Place::Shortcuts => rsx! { settings::Shortcuts {} },
        Place::Talking => rsx! { settings::Talking {} },
        Place::Text => rsx! { settings::Text {} },
        Place::Assistant => rsx! { settings::Assistant {} },
        Place::App => rsx! { settings::App {} },
    }
}

fn is_sound() -> bool {
    app().look(|v| v.place == Place::Sound && v.open.is_none())
}

fn drop_files(paths: Vec<PathBuf>) {
    // A folder or a file of a model's own kind can only be a model.
    let is_model = |p: &PathBuf| p.is_dir() || p.extension().is_some_and(|e| e == "gguf" || e == "bin");
    let (models, files): (Vec<_>, Vec<_>) = paths.into_iter().partition(is_model);
    let has_models = !models.is_empty();
    models.into_iter().for_each(|m| app().add_model_at(m));
    if files.is_empty() {
        if has_models {
            app().go_to(Place::Models);
        }
        return;
    }
    if is_sound() {
        return app().desk.take_in(files);
    }
    app().files.add(files, false);
    if app().look(|v| v.place != Place::All || v.open.is_some()) {
        app().go_to(Place::Files);
    }
}

#[component]
fn DropHint() -> Element {
    use_topic(Topic::View);
    let (title, hint) = if is_sound() {
        if app().desk.look(|s| s.phase == crate::desk::Phase::Ready) {
            ("Drop to add layers", "Each video or audio file gets a track of its own, at the playhead")
        } else {
            ("Drop to listen and edit", "Several files become several tracks")
        }
    } else {
        ("Drop to get the text", "Video or audio, as many files as you like")
    };
    rsx! { div { class: "drop", Icon { name: "file-plus", size: 40 } h1 { {t(title)} } p { {t(hint)} } } }
}

// Questions

/// What is in the question's text field.
static DRAFT: GlobalSignal<String> = Signal::global(String::new);

#[component]
fn Dialog() -> Element {
    use_topic(Topic::View);
    // A list of one, as only lists tell a new question from a changed one. By address: two may ask the same.
    let question = app().look(|v| v.questions.first().cloned());
    let question = question.map(|q| (std::sync::Arc::as_ptr(&q.answer).cast::<()>() as usize, Asked(q)));
    rsx! { for (id, asked) in question { Ask { key: "{id}", asked } } }
}

#[derive(Clone)]
struct Asked(dialogs::Question);
impl PartialEq for Asked {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0.answer, &other.0.answer)
    }
}

#[component]
fn Ask(asked: Asked) -> Element {
    let question = asked.0;
    let has_rows = question.buttons.iter().any(|b| b.look == Look::Row);
    rsx! {
        div { class: "scrim",
            div { class: "dialog", role: "alertdialog", aria_label: "{question.title}",
                h2 { "{question.title}" }
                if !question.text.is_empty() { p { "{question.text}" } }
                if let Some(start) = question.field.clone() { Draft { start, label: question.title.clone(), hint: question.hint.clone() } }
                if has_rows {
                    div { class: "choices",
                        for (i, button) in question.buttons.iter().enumerate().filter(|(_, b)| b.look == Look::Row) {
                            button { key: "{i}", onclick: move |_| dialogs::answer(i, String::new()), "{button.label}", small { "{button.detail}" } }
                        }
                    }
                }
                div { class: "buttons",
                    for (i, button) in question.buttons.iter().enumerate().filter(|(_, b)| b.look != Look::Row).rev() {
                        button {
                            key: "{i}", class: match button.look { Look::Main => "main", Look::Danger => "danger", _ => "" },
                            onclick: move |_| dialogs::answer(i, DRAFT.peek().clone()),
                            "{button.label}"
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Draft(start: String, label: String, hint: String) -> Element {
    use_hook(|| *DRAFT.write() = start);
    let answer = move |()| dialogs::answer(0, DRAFT.peek().clone());
    rsx! { TextField { label, hint, value: DRAFT(), focused: true, set: move |text| *DRAFT.write() = text, enter: answer } }
}

// Menus

#[derive(Clone)]
pub struct Item {
    label: String,
    icon: &'static str,
    /// The key that does the same.
    detail: String,
    is_danger: bool,
    /// Whether a line goes above.
    has_line: bool,
    is_on: bool,
    act: Rc<dyn Fn()>,
}

impl Item {
    /// `label` is in the interface's language.
    pub fn new(label: String, icon: &'static str, act: impl Fn() + 'static) -> Self {
        Self { label, icon, detail: String::new(), is_danger: false, has_line: false, is_on: false, act: Rc::new(act) }
    }
    pub fn line(mut self) -> Self {
        self.has_line = true;
        self
    }
    pub fn danger(mut self) -> Self {
        self.is_danger = true;
        self.line()
    }
    pub fn detail(mut self, detail: String) -> Self {
        self.detail = detail;
        self
    }
    pub fn on(mut self, on: bool) -> Self {
        self.is_on = on;
        self
    }
}

#[derive(Clone)]
struct OpenMenu {
    x: f64,
    y: f64,
    items: Vec<Item>,
}

static MENU: GlobalSignal<Option<OpenMenu>> = Signal::global(|| None);

/// Opens a menu where the mouse is.
pub fn open_menu(event: &MouseEvent, items: Vec<Item>) {
    event.prevent_default();
    event.stop_propagation();
    let place = event.client_coordinates();
    // Opened by a key, a click says it was at the corner.
    let room = window().inner_size().to_logical::<f64>(window().scale_factor());
    let height = 14.0 + items.iter().map(|i| if i.has_line { 39.0 } else { 28.0 }).sum::<f64>();
    let x = place.x.min(room.width - 260.0).max(8.0);
    let y = place.y.min(room.height - height.min(420.0) - 8.0).max(8.0);
    *MENU.write() = Some(OpenMenu { x, y, items });
}

#[component]
fn FloatingMenu() -> Element {
    let Some(menu) = MENU() else { return rsx! {} };
    let close = move |_| *MENU.write() = None;
    rsx! {
        div { class: "cover", onclick: close, oncontextmenu: close }
        div { class: "menu", role: "menu", style: "left:{menu.x}px;top:{menu.y}px",
            for (i, item) in menu.items.into_iter().enumerate() {
                Fragment { key: "{i}",
                if item.has_line { hr {} }
                button {
                    role: "menuitem", class: if item.is_danger { "danger" },
                    onclick: move |_| {
                        *MENU.write() = None;
                        (item.act)();
                    },
                    Icon { name: if item.is_on { "check" } else { item.icon }, size: 14 }
                    span { "{item.label}" }
                    if !item.detail.is_empty() { small { "{item.detail}" } }
                }
                }
            }
        }
    }
}

/// The first run: two permissions and a model.
#[component]
fn Setup() -> Element {
    use_topic(Topic::View);
    use_topic(Topic::Preferences);
    use_topic(Topic::Models);
    let model = app().chosen_model();
    let id = app().prefer(|p| p.model.clone());
    let is_ready = app().models.path(&id).is_some() && app().look(|v| v.can_hear && v.can_type);
    let promise = if cfg!(target_os = "macos") {
        "Outloud types what you say in any app, and turns video and audio into text. Speech never leaves this Mac."
    } else {
        "Outloud types what you say in any app, and turns video and audio into text. Speech never leaves this computer."
    };
    rsx! {
        Grip {}
        div { class: "setup",
            div { class: "logo", for height in [30, 62, 95, 50, 26] { i { style: "height:{height}%" } } }
            h1 { {t("Say it. It’s written.")} }
            p { {t(promise)} }
            section { class: "card",
                div { class: "rows",
                    PermissionRows {}
                    Row { title: "Speech model", note: tf("A one-time download of %@", &[&size(model.map_or(0, |m| m.megabytes))]),
                        models::Status { id }
                    }
                }
            }
            div { class: "buttons",
                button { class: "main big", onclick: move |_| app().set(|p| p.finished_setup = true),
                    {t(if is_ready { "Start" } else { "Finish later" })}
                }
            }
        }
    }
}
