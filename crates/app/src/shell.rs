//! What surrounds the pages: windows, the menus, the icon in the bar, and shortcuts that work in any app.
//!
//! All of it lives on the main thread. Functions here may be called from anywhere and take effect in a moment.

use crate::{
    app::{Place, app, go},
    commands::Command,
    dialogs,
    dictation::Purpose,
    prefs::{Preferences, Theme},
    shortcut::{Lone, Modifiers, Shortcut},
    sys::{self, LoneEvent},
    words::{self, t},
};
use dioxus::desktop::{
    muda::{
        CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
        accelerator::{Accelerator, CMD_OR_CTRL, Code as MenuCode, Modifiers as MenuModifiers},
    },
    tao::window::Window,
};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers as HotModifiers},
};
use rfd::AsyncFileDialog;
use std::{
    cell::RefCell,
    collections::HashSet,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::Instant,
};
use outloud_core::press::{Action, PressLogic};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// One of the shortcuts that start something.
struct Watched {
    purpose: Purpose,
    logic: PressLogic,
    /// The number of its combination, or its lone key.
    hot: Option<HotKey>,
    lone: Option<Lone>,
}

type OnCapture = Box<dyn FnOnce(Option<Shortcut>)>;

/// Someone is choosing a new shortcut.
struct Capture {
    allows_plain: bool,
    held: Option<Lone>,
    done: OnCapture,
}

#[derive(Default)]
struct Shell {
    main: Option<Arc<Window>>,
    overlay: Option<Arc<Window>>,
    hot_keys: Option<GlobalHotKeyManager>,
    watched: Vec<Watched>,
    cancel: Option<HotKey>,
    catches_cancel: bool,
    capture: Option<Capture>,
    tray: Option<TrayIcon>,
    menu: Option<MenuState>,
}

thread_local! {
    static SHELL: RefCell<Shell> = RefCell::default();
}

fn on_shell(work: impl FnOnce(&mut Shell) + Send + 'static) {
    sys::on_main(move || SHELL.with_borrow_mut(work));
}

static START: LazyLock<Instant> = LazyLock::new(Instant::now);
fn now() -> f64 {
    START.elapsed().as_secs_f64()
}

/// Whether a text field has the keyboard, and letters are for it.
pub static TYPING: AtomicBool = AtomicBool::new(false);

/// Before the interface starts: the first to ask for these events gets them.
pub fn prepare() {
    #[cfg(windows)]
    sys::prepare();
    GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
        sys::on_main(move || hot_key(event.id, event.state == HotKeyState::Pressed));
    }));
    MenuEvent::set_event_handler(Some(|event: MenuEvent| sys::on_main(move || chosen(&event.id))));
    sys::on_lone(lone);
}

/// Windows, as they are made: the main one first.
pub fn add_window(window: Arc<Window>, is_overlay: bool) {
    SHELL.with_borrow_mut(|shell| {
        if is_overlay {
            sys::make_overlay(&window);
            shell.overlay = Some(window);
            return;
        }
        sys::watch_keys(&window, |code, modifiers, held| key(code, Modifiers(modifiers), held));
        shell.main = Some(window);
        shell.hot_keys = GlobalHotKeyManager::new().ok();
    });
    if !is_overlay {
        #[cfg(target_os = "macos")]
        sys::ask_before_ending();
        sys::find_letters();
        apply_theme();
        register_shortcuts();
        refresh_menu();
    }
}

pub fn is_main(window: dioxus::desktop::tao::window::WindowId) -> bool {
    SHELL.with_borrow(|shell| shell.main.as_ref().is_some_and(|w| w.id() == window))
}

/// The main window. Only on the main thread.
pub fn main_window() -> Option<Arc<Window>> {
    SHELL.with_borrow(|shell| shell.main.clone())
}

pub fn show_window() {
    sys::on_main(|| {
        sys::set_in_dock(true);
        if let Some(window) = main_window() {
            window.set_visible(true);
            window.set_minimized(false);
            window.set_focus();
        }
        sys::activate();
    });
}

/// With its window closed the app lives in the bar alone.
pub fn window_closed() {
    // Nobody is choosing a shortcut any more, and the old ones have to work.
    end_capture(None);
    sys::set_in_dock(false);
}

pub fn dialog() -> AsyncFileDialog {
    let dialog = AsyncFileDialog::new();
    match main_window().filter(|w| w.is_visible()) {
        Some(window) => dialog.set_parent(&*window),
        None => dialog,
    }
}

pub fn apply_theme() {
    let dark = match app().prefer(|p| p.theme) {
        Theme::System => None,
        Theme::Light => Some(false),
        Theme::Dark => Some(true),
    };
    sys::on_main(move || {
        sys::set_dark(dark);
        #[cfg(windows)]
        if let Some(window) = main_window() {
            use dioxus::desktop::tao::window::Theme;
            window.set_theme(dark.map(|d| if d { Theme::Dark } else { Theme::Light }));
        }
    });
}

// The overlay

/// Puts the overlay where the pointer is. It's always on the screen, see-through while there is nothing to say: a hidden page
/// is put to sleep, and would wake up too late or not at all.
pub fn show_overlay() {
    let on_top = app().prefer(|p| p.overlay_position == crate::prefs::OverlayPosition::Top);
    on_shell(move |shell| {
        if let Some(window) = &shell.overlay {
            sys::show_overlay(window, on_top);
        }
    });
}

// Shortcuts

fn hot(shortcut: &Shortcut) -> Option<HotKey> {
    let Shortcut::Keys { code, modifiers } = shortcut else { return None };
    let mut held = HotModifiers::empty();
    for (own, theirs) in [
        (Modifiers::CONTROL, HotModifiers::CONTROL),
        (Modifiers::OPTION, HotModifiers::ALT),
        (Modifiers::SHIFT, HotModifiers::SHIFT),
        (Modifiers::COMMAND, HotModifiers::SUPER),
    ] {
        if modifiers.has(own) {
            held |= theirs;
        }
    }
    Some(HotKey::new(Some(held), code.parse::<Code>().ok()?))
}

impl Shell {
    fn unregister(&mut self) {
        if let Some(manager) = &self.hot_keys {
            for key in self.watched.iter().filter_map(|w| w.hot) {
                let _ = manager.unregister(key);
            }
            if self.catches_cancel
                && let Some(key) = self.cancel
            {
                let _ = manager.unregister(key);
            }
        }
        self.watched.clear();
        self.catches_cancel = false;
    }

    /// Replaces all shortcuts. Returns those another app has already taken.
    fn register(&mut self, preferences: &Preferences) -> HashSet<Purpose> {
        self.unregister();
        self.cancel = preferences.cancel.as_ref().and_then(hot);
        let mut taken = HashSet::new();
        for (purpose, shortcut) in Purpose::ALL.into_iter().zip([&preferences.dictate, &preferences.inbox, &preferences.edit]) {
            let Some(shortcut) = shortcut else { continue };
            let hot = hot(shortcut);
            if let (Some(key), Some(manager)) = (hot, &self.hot_keys)
                && manager.register(key).is_err()
            {
                taken.insert(purpose);
                continue;
            }
            let lone = if let Shortcut::Modifier(key) = shortcut { Some(*key) } else { None };
            self.watched.push(Watched { purpose, logic: PressLogic::new(preferences.press_mode, shortcut.is_lone()), hot, lone });
        }
        sys::watch_lone(self.watched.iter().any(|w| w.lone.is_some()));
        taken
    }
}

/// Shortcuts were changed during a dictation.
static IS_LATE: AtomicBool = AtomicBool::new(false);

pub fn register_shortcuts() {
    let preferences = app().preferences();
    sys::on_main(move || {
        // The one that is held now has yet to be let go, and the one that cancels is wanted too.
        if app().dictation.busy_with().is_some() {
            return IS_LATE.store(true, Relaxed);
        }
        // Someone is choosing a shortcut; this is called again afterwards.
        let taken = SHELL.with_borrow_mut(|shell| shell.capture.is_none().then(|| shell.register(&preferences)));
        if let Some(taken) = taken
            && app().look(|v| v.taken != taken)
        {
            app().view(|v| v.taken = taken);
        }
    });
}

/// The recording ended without the shortcut.
pub fn reset_shortcuts() {
    on_shell(|shell| shell.watched.iter_mut().for_each(|w| w.logic.reset()));
    if IS_LATE.swap(false, Relaxed) {
        register_shortcuts();
    }
}

/// Escape, or whatever cancels, is ours only while there is something to cancel: other apps need it too.
pub fn catch_cancel(on: bool) {
    on_shell(move |shell| {
        // Orders may come late: what counts is whether something is going on now.
        let on = on && app().dictation.busy_with().is_some();
        if let (Some(key), Some(manager)) = (shell.cancel, &shell.hot_keys)
            && on != shell.catches_cancel
        {
            let is_done = if on { manager.register(key) } else { manager.unregister(key) }.is_ok();
            shell.catches_cancel = on && is_done;
        }
    });
}

/// Passes something to the shortcuts it concerns, and does what they say.
fn tell(change: impl Fn(&mut Watched) -> Option<Action>) {
    let mut actions = vec![];
    let mut is_hands_free = false;
    SHELL.with_borrow_mut(|shell| {
        for watched in &mut shell.watched {
            if let Some(action) = change(watched) {
                actions.push((watched.purpose, action));
            }
            is_hands_free |= watched.logic.is_hands_free();
        }
    });
    for (purpose, action) in actions {
        if app().is_checked_by(purpose) {
            SHELL.with_borrow_mut(|shell| shell.watched.iter_mut().for_each(|w| w.logic.reset()));
            return;
        }
        app().act(purpose, action);
    }
    if is_hands_free && !app().dictation.shown().is_hands_free {
        app().dictation.hands_free();
    }
}

fn hot_key(id: u32, pressed: bool) {
    if SHELL.with_borrow(|shell| shell.catches_cancel && shell.cancel.is_some_and(|k| k.id() == id)) {
        if pressed {
            app().dictation.discard();
        }
        return;
    }
    tell(|w| match w.hot {
        Some(key) if key.id() == id => if pressed { w.logic.press(now()) } else { w.logic.release(now()) },
        // Right ⌥ held for ⌥Space isn't the lone right ⌥. Whoever watches the modifiers may never see the Space.
        None if pressed => w.logic.interrupt(),
        _ => None,
    });
}

/// Presses and lets go of the shortcut for dictation, as if the system had told us.
#[cfg(feature = "trial")]
pub fn press_shortcut() {
    let id = SHELL.with_borrow(|shell| shell.watched.iter().find(|w| w.purpose == Purpose::Dictate).and_then(|w| w.hot).map(|k| k.id()));
    if let Some(id) = id {
        hot_key(id, true);
        hot_key(id, false);
    }
}

fn lone(event: LoneEvent) {
    if SHELL.with_borrow(|shell| shell.capture.is_some()) {
        return capture_lone(event);
    }
    tell(|w| match (w.lone?, event) {
        (own, LoneEvent::Down { key, alone }) if own == key => if alone { w.logic.press(now()) } else { None },
        (own, LoneEvent::Up(key)) if own == key => w.logic.release(now()),
        // Letting go of another key doesn't matter to it; pressing one does.
        _ => w.logic.interrupt(),
    });
}

// Choosing a new shortcut

/// Waits for the next key or lone modifier; `None` when nothing was chosen. Only on the main thread.
/// Returns whether it does: not during a dictation, which needs its shortcuts.
pub fn capture(allows_plain: bool, done: impl FnOnce(Option<Shortcut>) + 'static) -> bool {
    if app().dictation.busy_with().is_some() {
        return false;
    }
    let old = SHELL.with_borrow_mut(|shell| {
        // Pressing the old one now mustn't start anything.
        shell.unregister();
        sys::watch_lone(true);
        shell.capture.replace(Capture { allows_plain, held: None, done: Box::new(done) })
    });
    if let Some(old) = old {
        (old.done)(None);
    }
    true
}

pub fn end_capture(chosen: Option<Shortcut>) {
    if let Some(capture) = SHELL.with_borrow_mut(|shell| shell.capture.take()) {
        (capture.done)(chosen);
        register_shortcuts();
    }
}

/// A modifier counts alone when it is pressed and let go with nothing in between.
fn capture_lone(event: LoneEvent) {
    let chosen = SHELL.with_borrow_mut(|shell| {
        let capture = shell.capture.as_mut().filter(|c| !c.allows_plain)?;
        match event {
            LoneEvent::Down { key, alone: true } => capture.held = Some(key),
            LoneEvent::Up(key) if capture.held == Some(key) => return Some(Shortcut::Modifier(key)),
            _ => capture.held = None,
        }
        None
    });
    if chosen.is_some() {
        end_capture(chosen);
    }
}

/// A key in the main window, before anyone else gets it. Returns whether it was used.
pub fn key(code: &str, modifiers: Modifiers, is_held: bool) -> bool {
    if let Some(allows_plain) = SHELL.with_borrow(|shell| shell.capture.as_ref().map(|c| c.allows_plain)) {
        // On Windows pressing a modifier is a key of its own; the other key is still to come.
        if crate::shortcut::is_modifier_key(code) {
            return true;
        }
        let is_plain = modifiers.0 & !Modifiers::SHIFT.0 == 0 && !crate::shortcut::is_function_key(code);
        if !allows_plain && code == "Escape" && modifiers == Modifiers::NONE {
            end_capture(None);
        } else if allows_plain || !is_plain {
            // A plain letter can't be a shortcut that is always on: it would no longer type.
            end_capture(Some(Shortcut::Keys { code: code.to_string().into(), modifiers }));
        }
        return true;
    }
    let is_ours = app().look(|v| v.place == Place::Sound && v.open.is_none() && v.questions.is_empty());
    if !is_ours || TYPING.load(Relaxed) {
        return false;
    }
    let Some(command) = Command::for_key(code, modifiers) else { return false };
    if app().desk.look(|s| s.shows_help) && command != Command::Help {
        // Escape closes the list; nothing else happens behind it.
        return command != Command::SelectNone || app().desk.perform(Command::Help);
    }
    // Holding a key down repeats moves, not edits.
    if is_held && !command.repeats() {
        return true;
    }
    app().desk.perform(command) || !modifiers.has(Modifiers::MAIN)
}

// Menus

#[derive(Clone, PartialEq)]
struct MenuState {
    is_shown: bool,
    is_listening: bool,
    has_entries: bool,
    is_playing: bool,
    is_recording: bool,
    target: Option<String>,
    targets: Vec<String>,
    model: String,
    models: Vec<(String, String)>,
    lacks_permission: bool,
}

impl MenuState {
    fn now() -> Self {
        let app = app();
        let is_ready = |id: &str| app.models.path(id).is_some();
        let (is_shown, target, model) = app.prefer(|p| (p.shows_menu_bar_icon, p.translate_to.clone(), p.model.clone()));
        let (is_playing, is_recording) = app.desk.look(|s| (s.is_playing(), s.phase == crate::desk::Phase::Recording));
        Self {
            is_shown,
            is_listening: app.dictation.is_listening(),
            has_entries: app.has_entries(),
            is_playing,
            is_recording,
            target,
            targets: app.translations(),
            model,
            models: app.models.all().into_iter().filter(|m| is_ready(&m.id)).map(|m| (m.id, m.name)).collect(),
            lacks_permission: app.look(|v| !(v.can_hear && v.can_type)),
        }
    }
}

static IS_STALE: AtomicBool = AtomicBool::new(false);

/// Brings the menu in the bar up to date. Many calls in a row cost as much as one.
pub fn refresh_menu() {
    if !IS_STALE.swap(true, Relaxed) {
        sys::on_main(|| {
            IS_STALE.store(false, Relaxed);
            let new = MenuState::now();
            SHELL.with_borrow_mut(|shell| {
                if shell.main.is_none() || shell.menu.as_ref() == Some(&new) {
                    return;
                }
                if !new.is_shown {
                    shell.tray = None;
                } else if let Some(tray) = &shell.tray {
                    tray.set_menu(Some(Box::new(tray_menu(&new))));
                    let _ = tray.set_icon_with_as_template(tray_icon(new.is_listening), cfg!(target_os = "macos"));
                } else {
                    let builder = TrayIconBuilder::new().with_menu(Box::new(tray_menu(&new))).with_tooltip("Outloud");
                    let builder = builder.with_icon_as_template(cfg!(target_os = "macos"));
                    let builder = tray_icon(new.is_listening).into_iter().fold(builder, |b, icon| b.with_icon(icon));
                    shell.tray = builder.build().ok();
                }
                shell.menu = Some(new);
            });
        });
    }
}

fn item(id: &str, text: &str, enabled: bool, key: Option<Accelerator>) -> MenuItem {
    MenuItem::with_id(id, t(text), enabled, key)
}

fn tray_menu(state: &MenuState) -> Menu {
    let menu = Menu::new();
    let line = PredefinedMenuItem::separator;
    let check = |id: String, text: &str, on: bool| CheckMenuItem::with_id(id, text, true, on, None);
    let targets = Submenu::new(t("Translate to"), true);
    let _ = targets.append(&check("translate:".into(), &t("Off"), state.target.is_none()));
    for code in &state.targets {
        let _ = targets.append(&check(format!("translate:{code}"), &words::language(code), state.target.as_ref() == Some(code)));
    }
    let models = Submenu::new(t("Model"), !state.models.is_empty());
    for (id, name) in &state.models {
        let _ = models.append(&check(format!("model:{id}"), name, *id == state.model));
    }
    let mut items: Vec<Box<dyn IsMenuItem>> = vec![
        Box::new(item("dictate", if state.is_listening { "Finish Dictation" } else { "Start Dictation" }, true, None)),
        Box::new(item("copy-last", "Copy Last Text", state.has_entries, None)),
        Box::new(item("transcribe", "Transcribe a File…", true, None)),
    ];
    if state.is_playing {
        items.push(Box::new(item("pause", "Pause Sound", true, None)));
    }
    items.push(Box::new(item("record", if state.is_recording { "Finish Recording Sound" } else { "Record Sound" }, true, None)));
    items.push(Box::new(line()));
    items.push(Box::new(targets));
    items.push(Box::new(models));
    items.push(Box::new(line()));
    items.push(Box::new(item("open", "Open Outloud", true, None)));
    items.push(Box::new(item("settings", "Settings…", true, None)));
    let check = if state.lacks_permission { "⚠ A permission is missing…" } else { "Check Permissions…" };
    items.push(Box::new(item("permissions", check, true, None)));
    items.push(Box::new(line()));
    items.push(Box::new(item("quit", "Quit Outloud", true, None)));
    for item in &items {
        let _ = menu.append(&**item);
    }
    menu
}

/// The Mac's menu bar. Elsewhere the window has none.
pub fn main_menu() -> Option<Menu> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let main = |code| Some(Accelerator::new(Some(CMD_OR_CTRL), code));
    let shifted = |code| Some(Accelerator::new(Some(CMD_OR_CTRL | MenuModifiers::SHIFT), code));
    let line = PredefinedMenuItem::separator;
    let own = Submenu::new("Outloud", true);
    let _ = own.append_items(&[
        &PredefinedMenuItem::about(Some(&t("About Outloud")), None),
        &line(),
        &item("settings", "Settings…", true, main(MenuCode::Comma)),
        &line(),
        &PredefinedMenuItem::hide(Some(&t("Hide Outloud"))),
        &PredefinedMenuItem::hide_others(Some(&t("Hide Others"))),
        &PredefinedMenuItem::show_all(Some(&t("Show All"))),
        &line(),
        &item("quit", "Quit Outloud", true, main(MenuCode::KeyQ)),
    ]);
    let file = Submenu::new(t("File"), true);
    let _ = file.append_items(&[
        &item("transcribe", "Transcribe a File…", true, main(MenuCode::KeyO)),
        &item("open-sound", "Open Sound…", true, shifted(MenuCode::KeyO)),
        &line(),
        &PredefinedMenuItem::close_window(Some(&t("Close Window"))),
    ]);
    let edit = Submenu::new(t("Edit"), true);
    let _ = edit.append_items(&[
        &PredefinedMenuItem::undo(Some(&t("Undo"))),
        &PredefinedMenuItem::redo(Some(&t("Redo"))),
        &line(),
        &PredefinedMenuItem::cut(Some(&t("Cut"))),
        &PredefinedMenuItem::copy(Some(&t("Copy"))),
        &PredefinedMenuItem::paste(Some(&t("Paste"))),
        &PredefinedMenuItem::select_all(Some(&t("Select all"))),
    ]);
    let window = Submenu::new(t("Window"), true);
    let _ = window.append_items(&[
        &PredefinedMenuItem::minimize(Some(&t("Minimise"))),
        &PredefinedMenuItem::maximize(Some(&t("Zoom"))),
        &PredefinedMenuItem::fullscreen(Some(&t("Full Screen"))),
    ]);
    Menu::with_items(&[&own, &file, &edit, &window]).ok()
}

/// Something was chosen in a menu.
fn chosen(id: &MenuId) {
    let app = app();
    match id.0.as_str() {
        "dictate" => app.toggle_dictation(Purpose::Dictate),
        "copy-last" => {
            if let Some(entry) = app.latest() {
                sys::copy(&entry.text(), false);
            }
        }
        "transcribe" => pick_files(),
        "open-sound" => {
            app.show(Some(Place::Sound));
            app.desk.perform(Command::Open);
        }
        "pause" => app.desk.pause(),
        "record" => {
            app.show(Some(Place::Sound));
            app.desk.perform(Command::Record);
        }
        "open" => app.show(None),
        // Its first card.
        "settings" | "permissions" => app.show(Some(Place::Settings)),
        "quit" => app.quit(),
        other => {
            if let Some(code) = other.strip_prefix("translate:") {
                app.set(|p| p.translate_to = Some(code.to_string()).filter(|c| !c.is_empty()));
            } else if let Some(model) = other.strip_prefix("model:") {
                app.use_model(model);
            }
        }
    }
    // The system flips the mark by itself, also on the one that was on already.
    SHELL.with_borrow_mut(|shell| shell.menu = None);
    refresh_menu();
}

/// Asks for files to transcribe.
pub fn pick_files() {
    app().show(None);
    go(|| {
        let files = dialogs::pick_media();
        if !files.is_empty() {
            app().files.add(files, false);
            app().go_to(Place::Files);
        }
    });
}

/// Files dropped on the app's icon, or opened with it.
pub fn open_files(files: Vec<std::path::PathBuf>) {
    app().show(Some(Place::Files));
    app().files.add(files, false);
}

/// The O of the name and the sound going out of it; in a filled circle while listening.
fn tray_icon(is_listening: bool) -> Option<Icon> {
    const SIZE: usize = 44;
    const FINE: usize = 4;
    let ink = |x: f32, y: f32| {
        let (dx, dy) = (x - 0.5, y - 0.5);
        let scale = if is_listening { 0.62 } else { 0.92 };
        let (x, y) = (dx / scale + 0.27, dy / scale);
        let far = x.hypot(y);
        // A wave ends round, a little short of a quarter turn.
        let on_wave = |radius: f32| {
            let turn = y.atan2(x).clamp(-0.72, 0.72);
            (x - radius * turn.cos()).hypot(y - radius * turn.sin()) <= 0.048
        };
        let is_mark = (far - 0.165).abs() <= 0.055 || on_wave(0.42) || on_wave(0.62);
        if is_listening { dx.hypot(dy) <= 0.48 && !is_mark } else { is_mark }
    };
    // Black for the Mac, which colours it itself; the voice's own colour elsewhere.
    let colour = if cfg!(target_os = "macos") { [0, 0, 0] } else { [255, 94, 51] };
    let mut pixels = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let place = |i: usize, fine: usize| (i as f32 + (fine as f32 + 0.5) / FINE as f32) / SIZE as f32;
            let hits = (0..FINE * FINE).filter(|i| ink(place(x, i % FINE), place(y, i / FINE))).count();
            pixels.extend(colour);
            pixels.push((hits * 255 / (FINE * FINE)) as u8);
        }
    }
    Icon::from_rgba(pixels, SIZE as u32, SIZE as u32).ok()
}
