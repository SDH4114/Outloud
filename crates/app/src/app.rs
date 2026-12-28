//! What the parts share, and how they tell the interface about changes.
//!
//! Everything here works without the interface: a hidden window's web view may be put to sleep, and dictation mostly
//! happens while the window is hidden. Pages read this state and are drawn again when a `Topic` they watch changes.
//!
//! Locks are held for a moment and never while another part is called.

use crate::{
    desk::Desk,
    dialogs::{self, Button, Question},
    dictation::{Dictation, Purpose},
    files::Files,
    models::Models,
    prefs::Preferences,
    shell, sys, trial,
    words::{self, t, tf},
};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        LazyLock, OnceLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};
use outloud_core::{
    Entry, History, Kind,
    language_use::{self, LanguageUse},
    names, press, subtitles, vocabulary,
};
use outloud_engine::Speech;
use tokio::sync::watch;
use uuid::Uuid;

/// Something that pages show and that may change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Topic {
    View,
    Preferences,
    History,
    Models,
    /// Whether and how someone dictates.
    Dictation,
    /// Its text and loudness, many times a second.
    Voice,
    Files,
    Sound,
    /// The place being heard, for every frame on screen.
    Head,
}

static VERSIONS: LazyLock<[watch::Sender<u64>; 9]> = LazyLock::new(|| std::array::from_fn(|_| watch::channel(0).0));

pub fn changed(topic: Topic) {
    VERSIONS[topic as usize].send_modify(|version| *version += 1);
    if !matches!(topic, Topic::Voice | Topic::Head) {
        shell::refresh_menu();
    }
}
pub fn watch(topic: Topic) -> watch::Receiver<u64> {
    VERSIONS[topic as usize].subscribe()
}

/// Runs `work` in the background.
pub fn go(work: impl FnOnce() + Send + 'static) {
    thread::spawn(work);
}

/// What the main window shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Place {
    /// The history, whole or filtered.
    All,
    Dictations,
    Files,
    Inbox,
    Sound,
    Words,
    Models,
    /// The settings: this is the first tab, and the next five are the others.
    Settings,
    Shortcuts,
    Talking,
    Text,
    Assistant,
    App,
}

impl Place {
    /// Its row in the sidebar.
    pub fn section(self) -> Place {
        match self {
            Place::Dictations | Place::Files | Place::Inbox => Place::All,
            Place::Shortcuts | Place::Talking | Place::Text | Place::Assistant | Place::App => Place::Settings,
            other => other,
        }
    }

    #[cfg_attr(not(feature = "trial"), expect(dead_code, reason = "only trials use it"))]
    pub fn named(name: &str) -> Option<Place> {
        use Place::*;
        [All, Dictations, Files, Inbox, Sound, Words, Models, Settings, Shortcuts, Talking, Text, Assistant, App]
            .into_iter()
            .find(|p| format!("{p:?}").to_lowercase() == name)
    }
}

/// Whether the shortcut reaches us. The system lets several apps ask for the same one, and tells none of them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Heard {
    #[default]
    Untried,
    /// It should be pressed now; since when.
    Waiting(Instant),
    Yes,
    No,
}

pub struct View {
    pub place: Place,
    /// The transcript that is open.
    pub open: Option<Uuid>,
    /// What is being asked, one thing after another.
    pub questions: Vec<Question>,
    pub can_type: bool,
    pub can_hear: bool,
    /// Shortcuts another app has already taken.
    pub taken: HashSet<Purpose>,
    pub shortcut: Heard,
    /// Languages to translate into.
    pub targets: Vec<String>,
}

struct Library {
    history: History,
    /// What was just deleted, for as long as it can be taken back.
    deleted: Vec<Entry>,
}

/// A project's words, and when they were read.
type ProjectWords = HashMap<PathBuf, (Vec<String>, Instant)>;

pub struct App {
    pub folder: PathBuf,
    preferences: Mutex<Preferences>,
    library: Mutex<Library>,
    view: Mutex<View>,
    pub models: Models,
    pub speech: Speech,
    pub dictation: Dictation,
    pub files: Files,
    pub desk: Desk,
    project_words: Mutex<ProjectWords>,
    /// Counts deletions and uses of the model, so that a timer knows whether it's still wanted.
    deletions: AtomicU64,
    uses: AtomicU64,
}

static APP: OnceLock<App> = OnceLock::new();

pub fn app() -> &'static App {
    APP.get().expect("start() comes first")
}

pub fn start() {
    let mut folder = trial::folder().unwrap_or_else(sys::data_folder);
    // A trial must not touch what the user has.
    if trial::name().is_none() {
        let old = folder.with_file_name("Talky");
        let brought = crate::earlier::bring_over(&old, &folder);
        if !matches!(brought, Ok(false)) {
            // macOS may ask the user whether the new app may read it, which mustn't hold up the start.
            go(|| crate::assistant::bring_key_over(true));
        } else {
            go(|| crate::assistant::bring_key_over(false));
        }
        if brought.is_err() {
            // The disk may be full. Then everything stays where it is for now, and the next start tries again.
            folder = old;
        }
    }
    let (mut preferences, is_known) = Preferences::load(&folder);
    if !is_known {
        // How much of the history to keep is lost with the rest. Until the user says it again, everything stays.
        preferences.keeps_last = None;
    }
    words::choose(preferences.language);
    let file = folder.join("history.json");
    let mut history = History::open(&file);
    // Before there was a limit, the history itself was counted.
    if preferences.heard.is_empty() {
        history.entries().iter().for_each(|entry| language_use::count(entry, &mut preferences.heard));
    }
    preferences.save(&folder);
    // More than the limit can only be from before there was one. Nobody agreed to losing that, so a copy stays.
    // Without the user's settings, nobody knows what the limit is.
    let old = if is_known { history.excess(preferences.keeps_last) } else { HashSet::new() };
    let mut copy = folder.join("history-before-limit.json");
    if copy.exists() {
        copy = folder.join(format!("history-before-limit {}.json", words::stamp()));
    }
    if !old.is_empty() && fs::copy(&file, &copy).is_ok() {
        let _ = history.remove(&old);
    }
    let app = App {
        desk: Desk::new(folder.join("Recordings")),
        folder,
        preferences: Mutex::new(preferences),
        library: Mutex::new(Library { history, deleted: vec![] }),
        view: Mutex::new(View {
            place: Place::All,
            open: None,
            questions: vec![],
            can_type: sys::can_type(),
            can_hear: sys::can_hear(),
            taken: HashSet::new(),
            shortcut: Heard::Untried,
            targets: vec![],
        }),
        models: Models::default(),
        speech: Speech::default(),
        dictation: Dictation::default(),
        files: Files::default(),
        project_words: Mutex::default(),
        deletions: AtomicU64::new(0),
        uses: AtomicU64::new(0),
    };
    assert!(APP.set(app).is_ok(), "start() is called once");
}

impl App {
    /// Whatever can wait until the window is there.
    pub fn launch(&'static self) {
        if let Some(project) = self.preferences().project {
            self.words_of(&project);
        }
        go(|| app().find_models());
        go(|| app().find_translations());
        go(|| app().watch_permissions());
        go(crate::updates::watch);
    }

    // Preferences

    pub fn preferences(&self) -> Preferences {
        self.preferences.lock().clone()
    }

    /// Reads one thing without copying everything.
    pub fn prefer<T>(&self, read: impl FnOnce(&Preferences) -> T) -> T {
        read(&self.preferences.lock())
    }

    pub fn set(&'static self, change: impl FnOnce(&mut Preferences)) {
        let (old, new) = {
            let mut preferences = self.preferences.lock();
            let old = preferences.clone();
            change(&mut preferences);
            if *preferences == old {
                return;
            }
            preferences.save(&self.folder);
            (old, preferences.clone())
        };
        changed(Topic::Preferences);
        let shortcuts = |p: &Preferences| (p.dictate.clone(), p.inbox.clone(), p.edit.clone(), p.cancel.clone(), p.press_mode);
        if shortcuts(&old) != shortcuts(&new) {
            shell::register_shortcuts();
            self.view(|v| v.shortcut = Heard::Untried);
        }
        if old.theme != new.theme {
            shell::apply_theme();
        }
        if old.unloads_after != new.unloads_after {
            self.engine_is_idle();
        }
        if old.uses_graphics != new.uses_graphics {
            // Not here: it waits for whatever is being read right now.
            go(|| {
                app().speech.unload();
                app().warm_up();
            });
        }
        if old.model != new.model {
            changed(Topic::Models);
            go(|| app().warm_up());
        }
        if old.model != new.model || old.languages != new.languages {
            go(|| app().fetch_languages());
        }
        if old.assistant != new.assistant {
            go(|| app().find_translations());
        }
    }

    pub fn add_word(&'static self, word: &str) {
        let word = word.trim().to_string();
        self.set(|p| if !word.is_empty() && !p.words.contains(&word) { p.words.push(word) });
    }

    // View

    pub fn look<T>(&self, read: impl FnOnce(&View) -> T) -> T {
        read(&self.view.lock())
    }
    pub fn view(&self, change: impl FnOnce(&mut View)) {
        change(&mut self.view.lock());
        changed(Topic::View);
    }
    pub fn go_to(&self, place: Place) {
        self.view(|view| (view.place, view.open) = (place, None));
    }
    /// Shows a page of the main window, opening it if it's closed.
    pub fn show(&self, place: Option<Place>) {
        if let Some(place) = place {
            self.go_to(place);
        }
        shell::show_window();
    }
    /// Something the user should know that has no better place.
    pub fn alert(&self, text: impl Into<String>) {
        dialogs::tell(t("Something went wrong"), text.into());
    }

    // Languages

    /// The languages dictated so far, the most used first.
    pub fn spoken(&self) -> Vec<LanguageUse> {
        self.prefer(|p| language_use::ranked(&p.heard))
    }
    /// Languages this person can be expected to speak: those dictated before and the computer's own.
    pub fn familiar_languages(&self) -> Vec<String> {
        let mut all: Vec<_> = self.spoken().into_iter().map(|l| l.code).chain(sys::languages()).collect();
        all.sort();
        all.dedup();
        all
    }
    /// The languages a model has to know: those chosen, or else those that are likely.
    pub fn languages(&self) -> Vec<String> {
        let chosen = self.prefer(|p| p.languages.clone());
        if chosen.is_empty() { self.familiar_languages() } else { chosen }
    }
    /// Languages to translate into, by name.
    pub fn translations(&self) -> Vec<String> {
        let mut all = self.look(|v| v.targets.clone());
        if let Some(chosen) = self.prefer(|p| p.translate_to.clone())
            && !all.contains(&chosen)
        {
            all.push(chosen);
        }
        all.sort_by_key(|code| words::language(code));
        all
    }
    fn find_translations(&self) {
        let targets = crate::assistant::targets(&self.preferences());
        self.view(|v| v.targets = targets);
    }

    /// The names found last time, while a stale or missing list is refreshed for the next one, so that starting to
    /// dictate never waits for the disk.
    pub fn words_of(&'static self, folder: &Path) -> Vec<String> {
        let mut known = self.project_words.lock();
        let found = known.get(folder).cloned();
        if found.as_ref().is_none_or(|(_, at)| at.elapsed() > Duration::from_secs(600)) {
            known.insert(folder.into(), (found.clone().unwrap_or((vec![], Instant::now())).0, Instant::now()));
            let folder = folder.to_path_buf();
            go(move || {
                let words = vocabulary::terms(&folder);
                app().project_words.lock().insert(folder, (words, Instant::now()));
            });
        }
        found.map(|(words, _)| words).unwrap_or_default()
    }

    // Dictation

    pub fn act(&'static self, purpose: Purpose, action: press::Action) {
        // The inbox does nothing until it has a folder: its key may be one the user types with.
        if purpose == Purpose::Inbox && self.prefer(|p| p.inbox_folder.is_none()) {
            return;
        }
        let busy_with = self.dictation.busy_with();
        match action {
            press::Action::Start => match busy_with {
                // Started from a button: the shortcut finishes it.
                Some(_) => {
                    shell::reset_shortcuts();
                    self.dictation.finish();
                }
                None => {
                    self.desk.pause();
                    self.dictation.start(purpose);
                }
            },
            press::Action::Finish if busy_with == Some(purpose) => self.dictation.finish(),
            press::Action::Discard if busy_with == Some(purpose) => self.dictation.discard(),
            _ => (),
        }
    }

    /// Starts or finishes from a button.
    pub fn toggle_dictation(&'static self, purpose: Purpose) {
        if self.dictation.is_listening() {
            self.dictation.finish();
        } else {
            self.act(purpose, press::Action::Start);
            self.dictation.hands_free();
        }
    }

    /// Why a recording for `purpose` can't start, if it can't.
    pub fn problem(&self, purpose: Purpose) -> Option<String> {
        if let Some(problem) = self.models.problem(&self.prefer(|p| p.model.clone())) {
            return Some(problem);
        }
        if trial::microphone().is_none() && !self.look(|v| v.can_hear) {
            return Some(t("Allow the microphone in System Settings"));
        }
        let lacks_assistant = purpose == Purpose::Edit && self.prefer(|p| p.assistant == crate::prefs::Assistant::Off);
        lacks_assistant.then(|| t("Choose an assistant in Settings to edit by voice"))
    }

    // The model in memory

    /// Makes sure the chosen model is in memory. It takes about half a second, during which the user is already talking.
    /// What was begun with another one is finished with that first.
    pub fn load_engine(&self) -> bool {
        if let Some(path) = self.files.model().or_else(|| self.dictation.model())
            && self.speech.load(&path).is_ok()
        {
            return true;
        }
        let id = self.prefer(|p| p.model.clone());
        let Some(path) = self.models.path(&id) else { return false };
        let is_new = self.speech.loaded().as_deref() != Some(&path);
        outloud_engine::use_graphics(self.prefer(|p| p.uses_graphics));
        let start = Instant::now();
        match self.speech.load(&path) {
            Ok(()) => {
                if is_new {
                    sys::log(&format!("Model loaded in {:?}", start.elapsed()));
                }
                true
            }
            Err(error) => {
                self.models.fail(&id, crate::models::describe(&error));
                false
            }
        }
    }

    /// Loads the model ahead of the first dictation. The very first time, the system compiles the code for the graphics
    /// chip, which takes longer than most dictations last.
    pub fn warm_up(&'static self) {
        if self.load_engine() {
            self.engine_is_idle();
        }
    }

    /// When something has ended: another model may have been chosen meanwhile.
    pub fn catch_up(&'static self) {
        let chosen = self.models.path(&self.prefer(|p| p.model.clone()));
        if chosen.is_some() && self.speech.loaded().is_some_and(|loaded| Some(loaded) != chosen) {
            go(|| app().warm_up());
        } else {
            self.engine_is_idle();
        }
    }

    pub fn engine_is_needed(&self) {
        self.uses.fetch_add(1, Relaxed);
    }

    /// Gives the memory back after a few minutes without use.
    pub fn engine_is_idle(&'static self) {
        let use_now = self.uses.fetch_add(1, Relaxed) + 1;
        let is_busy = || app().dictation.busy_with().is_some() || app().files.is_running();
        let Some(minutes) = self.prefer(|p| p.unloads_after) else { return };
        if is_busy() {
            return;
        }
        go(move || {
            thread::sleep(Duration::from_secs(minutes * 60));
            if app().uses.load(Relaxed) == use_now && !is_busy() {
                app().speech.unload();
            }
        });
    }

    // History

    pub fn entries(&self, query: &str) -> Vec<Entry> {
        self.library.lock().history.search(query).into_iter().cloned().collect()
    }
    pub fn entry(&self, id: Uuid) -> Option<Entry> {
        self.library.lock().history.entries().iter().find(|e| e.id == id).cloned()
    }
    pub fn latest(&self) -> Option<Entry> {
        self.library.lock().history.entries().first().cloned()
    }
    pub fn has_entries(&self) -> bool {
        !self.library.lock().history.entries().is_empty()
    }
    pub fn deleted(&self) -> usize {
        self.library.lock().deleted.len()
    }
    /// How many entries a limit would delete.
    pub fn excess(&self, limit: Option<usize>) -> usize {
        self.library.lock().history.excess(limit).len()
    }

    fn change_history(&self, change: impl FnOnce(&mut Library) -> io::Result<()>) {
        let result = change(&mut self.library.lock());
        changed(Topic::History);
        if let Err(error) = result {
            self.alert(tf("History couldn’t be saved: %@", &[&error]));
        }
    }

    pub fn record(&'static self, entry: Entry) {
        let limit = self.prefer(|p| p.keeps_last);
        self.set(|p| language_use::count(&entry, &mut p.heard));
        self.change_history(|l| l.history.add(entry, limit));
    }

    /// Deletes at once, and can be taken back for a few seconds.
    pub fn delete(&'static self, id: Uuid) {
        let Some(entry) = self.entry(id) else { return };
        self.change_history(|l| {
            // Several deleted in a row come back together.
            l.deleted.push(entry);
            l.history.remove(&HashSet::from([id]))
        });
        if self.look(|v| v.open == Some(id)) {
            self.view(|v| v.open = None);
        }
        let deletion = self.deletions.fetch_add(1, Relaxed) + 1;
        go(move || {
            thread::sleep(Duration::from_secs(8));
            if app().deletions.load(Relaxed) == deletion {
                app().change_history(|l| {
                    l.deleted.clear();
                    Ok(())
                });
            }
        });
    }

    pub fn undelete(&self) {
        self.deletions.fetch_add(1, Relaxed);
        self.change_history(|l| {
            let deleted = std::mem::take(&mut l.deleted);
            l.history.restore(&deleted)
        });
    }

    /// Changes how much is kept, forgetting what is over at once.
    pub fn keep_last(&'static self, limit: Option<usize>) {
        self.set(|p| p.keeps_last = limit);
        self.change_history(|l| {
            let old = l.history.excess(limit);
            if old.is_empty() { Ok(()) } else { l.history.remove(&old) }
        });
    }

    pub fn delete_history(&self) {
        self.change_history(|l| {
            l.deleted.clear();
            let all = l.history.entries().iter().map(|e| e.id).collect();
            l.history.remove(&all)
        });
    }

    /// An empty name takes the user's own away.
    pub fn rename(&self, id: Uuid, name: &str) {
        let name = Some(name.trim().to_string()).filter(|n| !n.is_empty());
        self.change_history(|l| l.history.rename(id, name));
    }
    pub fn ask_to_rename(&'static self, entry: &Entry) {
        let id = entry.id;
        let question = Question::field(t("Name this entry"), entry.title.clone().unwrap_or_default());
        question.ask(move |answer| if answer.button == 0 { app().rename(id, &answer.text) });
    }

    /// Where the file an entry was made from is now.
    fn original(&self, entry: &Entry) -> Option<PathBuf> {
        let found = entry.path.clone().filter(|p| p.exists()).or_else(|| sys::find(entry.bookmark.as_ref()?));
        if found.is_none() {
            let name = entry.source.clone().unwrap_or_default();
            self.alert(tf("“%@” can’t be found. It may have been deleted, or its disk isn’t connected.", &[&name]));
        }
        found
    }
    pub fn reveal_original(&self, entry: &Entry) {
        self.original(entry).inspect(|p| sys::reveal(p));
    }
    pub fn play_original(&self, entry: &Entry) {
        self.original(entry).inspect(|p| sys::open(p));
    }
    pub fn edit_original(&'static self, entry: &Entry) {
        if let Some(file) = self.original(entry) {
            self.show(Some(Place::Sound));
            self.desk.open(file, true);
        }
    }

    // Exporting

    pub fn export(&'static self, entry: &Entry, format: subtitles::Format) {
        let name = entry.title.as_deref().and_then(names::file_name).unwrap_or_else(|| {
            if entry.kind == Kind::File {
                let source = entry.source.clone().unwrap_or_else(|| t("File"));
                Path::new(&source).file_stem().map_or(source.clone(), |s| s.to_string_lossy().into_owned())
            } else {
                format!("{} {}", t("Dictation"), entry.date.with_timezone(&chrono::Local).format("%Y-%m-%d"))
            }
        });
        let text = match (format, &entry.output) {
            (subtitles::Format::Text, Some(output)) => output.clone(),
            _ => subtitles::render(&entry.transcript, format),
        };
        self.save_as(format!("{name}.{}", format.extension()), move |path| write_over(path, &text));
    }
    pub fn export_original(&'static self, entry: &Entry) {
        if let Some(file) = self.original(entry) {
            self.export_copy(file);
        }
    }
    pub fn export_copy(&'static self, file: PathBuf) {
        self.save_as(outloud_engine::store::name(&file), move |path| copy_over(&file, path));
    }
    fn save_as(&'static self, name: String, write: impl FnOnce(&Path) -> io::Result<()> + Send + 'static) {
        go(move || {
            let Some(path) = dialogs::save(&name) else { return };
            if let Err(error) = write(&path) {
                app().alert(tf("The file couldn’t be saved: %@", &[&error]));
            }
        });
    }

    // Permissions

    /// The system doesn't announce changes to these, so look now and then; more often while one is missing.
    fn watch_permissions(&self) {
        loop {
            let (could_type, could_hear) = self.look(|v| (v.can_type, v.can_hear));
            thread::sleep(Duration::from_secs(if could_type && could_hear { 5 } else { 1 }));
            let (can_type, can_hear) = (sys::can_type(), sys::can_hear());
            if (can_type, can_hear) != (could_type, could_hear) {
                self.view(|v| (v.can_type, v.can_hear) = (can_type, can_hear));
                shell::register_shortcuts();
            }
        }
    }

    /// Waits for the shortcut for dictation, which does nothing else meanwhile.
    pub fn check_shortcut(&'static self) {
        if self.dictation.busy_with().is_some() {
            return;
        }
        let waiting = Heard::Waiting(Instant::now());
        self.view(|v| v.shortcut = waiting);
        go(move || {
            thread::sleep(Duration::from_secs(8));
            if app().look(|v| v.shortcut == waiting) {
                app().view(|v| v.shortcut = Heard::No);
            }
        });
    }
    /// A shortcut was pressed. Returns whether that was only for the check.
    pub fn is_checked_by(&self, purpose: Purpose) -> bool {
        let is_check = purpose == Purpose::Dictate && self.look(|v| matches!(v.shortcut, Heard::Waiting(_)));
        if is_check {
            self.view(|v| v.shortcut = Heard::Yes);
        }
        is_check
    }

    pub fn ask_to_type(&self) {
        if trial::name().is_none() {
            sys::on_main(sys::ask_to_type);
        }
    }

    /// Before the app ends: never leave the computer muted, or a recording without its end.
    pub fn end(&'static self) {
        self.dictation.discard();
        crate::dictation::end_hush();
        self.desk.forget();
    }

    /// Ends the app, after asking about changes to the open sound.
    pub fn quit(&'static self) {
        go(|| {
            if app().desk.has_changes() {
                app().show(Some(Place::Sound));
                if !app().desk.settle() {
                    return;
                }
            }
            app().end();
            sys::on_main(|| leave());
        });
    }

    pub fn ask_to_delete_history(&'static self) {
        Question::new(t("Delete all history?"), t("This can’t be undone."), vec![Button::danger(t("Delete")), Button::cancel()])
            .ask(|answer| if answer.button == 0 { app().delete_history() });
    }
}

/// Replaces what is at `target` only once the copy is complete, and never a file with itself.
pub fn copy_over(file: &Path, target: &Path) -> io::Result<()> {
    if target.exists() && fs::canonicalize(file)? == fs::canonicalize(target)? {
        return Ok(());
    }
    let folder = target.parent().unwrap_or(Path::new("."));
    let mut new = tempfile::NamedTempFile::new_in(folder)?;
    io::copy(&mut fs::File::open(file)?, &mut new)?;
    #[cfg(unix)]
    fs::set_permissions(new.path(), fs::metadata(file)?.permissions())?;
    new.persist(target)?;
    Ok(())
}

/// Writes a file in one step: when that fails, the one that was there is still whole.
fn write_over(target: &Path, text: &str) -> io::Result<()> {
    let mut new = tempfile::NamedTempFile::new_in(target.parent().unwrap_or(Path::new(".")))?;
    io::Write::write_all(&mut new, text.as_bytes())?;
    #[cfg(unix)]
    {
        // A temporary file is for its owner alone.
        use std::os::unix::fs::PermissionsExt;
        let wanted = fs::metadata(target).map_or_else(|_| fs::Permissions::from_mode(0o644), |m| m.permissions());
        fs::set_permissions(new.path(), wanted)?;
    }
    new.persist(target)?;
    Ok(())
}

/// Ends the program at once; `App::end` comes first. An ordinary exit runs ggml's cleaning up, which aborts when a model is
/// still in memory, and waiting for the model could take as long as the file being transcribed.
pub fn leave() -> ! {
    unsafe extern "C" {
        fn _exit(code: std::ffi::c_int) -> !;
    }
    let _ = std::io::Write::flush(&mut std::io::stdout());
    // SAFETY: C's own function, on every system. Settings and history are on disk as soon as they change.
    unsafe { _exit(0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_over_another_file_but_not_over_itself() {
        let folder = tempfile::tempdir().unwrap();
        let (a, b) = (folder.path().join("a"), folder.path().join("b"));
        fs::write(&a, "new").unwrap();
        fs::write(&b, "old").unwrap();
        copy_over(&a, &a).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        copy_over(&a, &b).unwrap();
        assert_eq!(fs::read_to_string(&b).unwrap(), "new");
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 2);
    }
}
