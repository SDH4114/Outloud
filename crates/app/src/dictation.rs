//! One recording at a time, from the shortcut to the text in its place.

use crate::{
    app::{Topic, app, changed, go},
    assistant,
    audio::{self, Cue, Recorder, SILENCE},
    models::describe,
    prefs::{OverlayStyle, Preferences},
    shell, sys,
    typist::{self, Delivery},
    words::{stamp, t, tf},
};
use parking_lot::Mutex;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread::sleep,
    time::{Duration, Instant},
};
use outloud_core::{Entry, Kind, LiveText, SPEECH_RATE, Transcript, chunker, cleanup, foreign, inbox, instructions, snippets, vocabulary};
use outloud_engine::{Cancel, DecodeOptions, Error, language, writer::WavFile};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Purpose {
    Dictate,
    Inbox,
    Edit,
}

impl Purpose {
    pub const ALL: [Purpose; 3] = [Purpose::Dictate, Purpose::Inbox, Purpose::Edit];
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    Listening,
    Finishing,
    /// A short word on what went wrong, shown for a moment.
    Notice(String),
}

pub const LEVELS: usize = 28;

/// What the overlay shows.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub phase: Phase,
    pub is_edit: bool,
    pub is_inbox: bool,
    pub text: String,
    /// The last second and a half of loudness, newest last.
    pub levels: [f32; LEVELS],
    pub is_hands_free: bool,
    /// Whether this is surely a dictation. A modifier pressed for an ordinary shortcut starts one too, and shouldn't
    /// make anything flash or beep.
    pub is_settled: bool,
}

/// How the interface and the recording's own thread talk.
#[derive(Clone, Default)]
struct Signals {
    finish: Arc<AtomicBool>,
    /// Stops guessing at what is on screen.
    preview: Cancel,
    /// Stops everything.
    all: Cancel,
}

#[derive(Default)]
struct State {
    /// Tells this recording from earlier ones, whose threads may still be ending.
    run: u64,
    purpose: Option<Purpose>,
    shown: Shown,
    signals: Signals,
    /// The model it began with, which it keeps until the end.
    model: Option<PathBuf>,
}

#[derive(Default)]
pub struct Dictation(Mutex<State>);

/// Long enough to tell a dictation from a modifier held for something else.
const SETTLING: Duration = Duration::from_millis(180);

// Quiets the computer while someone talks, and only ever undoes its own muting.
static HUSHED: Mutex<Option<sys::Silenced>> = Mutex::new(None);

fn begin_hush() {
    let mut hushed = HUSHED.lock();
    if hushed.is_none() {
        *hushed = sys::mute();
    }
}
pub fn end_hush() {
    if let Some(device) = HUSHED.lock().take() {
        sys::unmute(device);
    }
}

impl Dictation {
    pub fn shown(&self) -> Shown {
        self.0.lock().shown.clone()
    }
    pub fn is_listening(&self) -> bool {
        self.0.lock().shown.phase == Phase::Listening
    }
    pub fn busy_with(&self) -> Option<Purpose> {
        let state = self.0.lock();
        state.purpose.filter(|_| matches!(state.shown.phase, Phase::Listening | Phase::Finishing))
    }

    /// What someone is dictating with right now.
    pub fn model(&self) -> Option<PathBuf> {
        let state = self.0.lock();
        state.model.clone().filter(|_| matches!(state.shown.phase, Phase::Listening | Phase::Finishing))
    }

    pub fn start(&self, purpose: Purpose) {
        if self.busy_with().is_some() {
            return;
        }
        if let Some(problem) = app().problem(purpose) {
            let run = {
                let mut state = self.0.lock();
                state.run += 1;
                state.run
            };
            return self.notify(run, problem);
        }
        let (run, signals) = {
            let mut state = self.0.lock();
            state.run += 1;
            state.purpose = Some(purpose);
            state.signals = Signals::default();
            state.model = None;
            state.shown =
                Shown { phase: Phase::Listening, is_edit: purpose == Purpose::Edit, is_inbox: purpose == Purpose::Inbox, ..Default::default() };
            (state.run, state.signals.clone())
        };
        changed(Topic::Dictation);
        shell::show_overlay();
        shell::catch_cancel(true);
        app().engine_is_needed();
        go(move || Session::new(run, purpose, signals).run());
    }

    pub fn hands_free(&self) {
        {
            let mut state = self.0.lock();
            state.shown.is_hands_free = state.shown.phase == Phase::Listening;
        }
        changed(Topic::Voice);
    }

    pub fn finish(&self) {
        {
            let mut state = self.0.lock();
            if state.shown.phase != Phase::Listening {
                return;
            }
            state.shown.phase = Phase::Finishing;
            state.shown.is_settled = true;
            state.signals.finish.store(true, Relaxed);
            state.signals.preview.cancel();
        }
        changed(Topic::Dictation);
    }

    pub fn discard(&self) {
        {
            let mut state = self.0.lock();
            if !matches!(state.shown.phase, Phase::Listening | Phase::Finishing) {
                return;
            }
            state.signals.all.cancel();
            state.signals.preview.cancel();
            state.run += 1;
            state.shown.phase = Phase::Idle;
        }
        end_hush();
        self.ended();
    }

    fn ended(&self) {
        changed(Topic::Dictation);
        shell::catch_cancel(false);
        shell::reset_shortcuts();
        app().catch_up();
    }

    /// Changes what is shown, if `run` is still what is going on.
    fn update(&self, run: u64, topic: Topic, change: impl FnOnce(&mut Shown)) -> bool {
        {
            let mut state = self.0.lock();
            if state.run != run {
                return false;
            }
            change(&mut state.shown);
        }
        changed(topic);
        true
    }

    fn notify(&self, run: u64, message: String) {
        if !self.update(run, Topic::Dictation, |s| s.phase = Phase::Notice(message)) {
            return;
        }
        shell::show_overlay();
        self.ended();
        go(move || {
            sleep(Duration::from_secs(3));
            app().dictation.update(run, Topic::Dictation, |s| if matches!(s.phase, Phase::Notice(_)) { s.phase = Phase::Idle });
        });
    }

    fn end(&self, run: u64, problem: Option<String>) {
        match problem {
            Some(problem) => self.notify(run, problem),
            None => {
                if self.update(run, Topic::Dictation, |s| s.phase = Phase::Idle) {
                    self.ended();
                }
            }
        }
    }
}

/// Why the text can't be delivered. Without words when nobody wants to know: it was cancelled.
struct Problem(Option<String>);

impl From<Error> for Problem {
    fn from(error: Error) -> Self {
        Self(if matches!(error, Error::Cancelled) { None } else { Some(describe(&error)) })
    }
}
impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self(Some(text))
    }
}

/// What one recording needs, on its own thread.
struct Session {
    run: u64,
    purpose: Purpose,
    signals: Signals,
    preferences: Preferences,
    front: sys::FrontApp,
    /// Who gets the text.
    target: Option<String>,
    options: DecodeOptions,
    live: LiveText,
    /// Stretches already decoded for good, and how many samples they cover.
    done: Vec<Transcript>,
    done_samples: usize,
}

impl Session {
    fn new(run: u64, purpose: Purpose, signals: Signals) -> Self {
        Self {
            run,
            purpose,
            signals,
            preferences: app().preferences(),
            front: Default::default(),
            target: None,
            options: Default::default(),
            live: Default::default(),
            done: vec![],
            done_samples: 0,
        }
    }

    fn is_over(&self) -> bool {
        self.signals.finish.load(Relaxed) || self.signals.all.is_cancelled()
    }

    /// Waits, but not longer than the recording lasts.
    fn pause(&self, time: Duration) {
        let end = Instant::now() + time;
        while !self.is_over() && Instant::now() < end {
            sleep(Duration::from_millis(5));
        }
    }

    fn run(mut self) {
        let dictation = &app().dictation;
        let mut recorder = match Recorder::start(self.preferences.microphone.as_deref(), SPEECH_RATE, None) {
            Ok(recorder) => recorder,
            Err(error) => return dictation.notify(self.run, error),
        };
        // The words come first: the microphone is on before anything is asked about the app in front.
        self.front = sys::front_app(self.purpose == Purpose::Edit);
        self.options = DecodeOptions {
            languages: self.preferences.languages.clone(),
            familiar: app().familiar_languages(),
            prompt: self.vocabulary(),
            ..Default::default()
        };
        std::thread::scope(|scope| {
            let (run, recorder, signals) = (self.run, &recorder, self.signals.clone());
            scope.spawn(move || watch_level(run, recorder, &signals));
            self.preview(recorder);
            // Until the key is let go: the preview ends early when there is no model, or it failed.
            while !self.is_over() {
                if recorder.is_broken() {
                    // The microphone is gone. What it heard until then is worth having.
                    self.signals.finish.store(true, Relaxed);
                }
                sleep(Duration::from_millis(5));
            }
        });
        if !self.signals.all.is_cancelled() {
            // Sound comes in pieces, and the last word is in one still on its way.
            sleep(Duration::from_millis(120));
        }
        recorder.stop();
        if self.signals.all.is_cancelled() {
            return;
        }
        end_hush();
        audio::cue(Cue::End, &self.preferences);
        match self.deliver(&recorder) {
            Ok(problem) => dictation.end(self.run, problem),
            Err(Problem(Some(problem))) => dictation.notify(self.run, problem),
            Err(Problem(None)) => dictation.end(self.run, None),
        }
    }

    // While talking

    /// Decodes what has been said so far, over and over. Finished stretches are decoded once more at full quality and
    /// kept, so that at the end only the last few seconds are left to do.
    fn preview(&mut self, recorder: &Recorder) {
        let dictation = &app().dictation;
        self.pause(SETTLING);
        if self.is_over() {
            return;
        }
        dictation.update(self.run, Topic::Dictation, |s| s.is_settled = true);
        audio::cue(Cue::Start, &self.preferences);
        if self.preferences.mutes_while_recording {
            // Not before the sound that says we're listening is over.
            if self.preferences.plays_sounds {
                self.pause(Duration::from_millis(300));
            }
            if self.is_over() {
                return;
            }
            begin_hush();
            // Cancelled in between: nobody else would undo it.
            if self.signals.all.is_cancelled() {
                return end_hush();
            }
        }
        if !app().load_engine() {
            return;
        }
        {
            let mut state = dictation.0.lock();
            if state.run == self.run {
                state.model = app().speech.loaded();
            }
        }
        let quick = DecodeOptions { short_window: true, ..self.options.clone() };
        let mut seen = 0;
        while !self.is_over() && !recorder.is_broken() {
            let count = recorder.count();
            if count - seen <= 4_800 {
                self.pause(Duration::from_millis(40));
                continue;
            }
            seen = count;
            let pending = recorder.from(self.done_samples);
            if (pending.len() as f64) < LiveText::FIRST_GUESS * SPEECH_RATE as f64 {
                continue;
            }
            if let Some(cut) = chunker::stretch_end(&pending) {
                let Ok(stretch) = app().speech.hear(pending[..cut].into(), &self.options, &self.signals.preview) else { return };
                let stretch = self.in_its_place(self.keeping_words(stretch));
                self.live.commit(&stretch.text());
                self.done.push(stretch);
                self.done_samples += cut;
            } else if self.preferences.overlay == OverlayStyle::Live {
                let Ok(guess) = app().speech.hear(pending.into(), &quick, &self.signals.preview) else { return };
                let text = guess.text();
                if !cleanup::is_invention(&text) {
                    self.live.update(&text);
                }
            }
            let text = self.live.full();
            dictation.update(self.run, Topic::Voice, |s| s.text = text);
        }
    }

    /// The final reading of a stretch, with words from other languages spelled as they were on screen, and without what
    /// the model makes up in silence.
    fn keeping_words(&self, mut stretch: Transcript) -> Transcript {
        if cleanup::is_invention(&stretch.text()) {
            stretch.segments.clear();
        }
        let words = self.live.words();
        for segment in &mut stretch.segments {
            segment.text = foreign::keep(&words, &segment.text);
        }
        stretch
    }

    /// With times that count from the beginning of the recording.
    fn in_its_place(&self, mut stretch: Transcript) -> Transcript {
        let before = self.done_samples as f64 / SPEECH_RATE as f64;
        for segment in &mut stretch.segments {
            segment.start += before;
            segment.end += before;
        }
        stretch
    }

    /// The user's own words and the project's, as a hint of what may come up.
    fn vocabulary(&self) -> String {
        let mut words = self.preferences.words.clone();
        if self.preferences.uses_project_words {
            let folder = self.front.document.as_deref().and_then(vocabulary::root).or_else(|| self.preferences.project.clone());
            words.extend(folder.map(|f| app().words_of(&f)).unwrap_or_default());
        }
        words.truncate(60);
        if words.is_empty() { String::new() } else { words.join(", ") + "." }
    }

    // Afterwards

    fn check(&self) -> Result<(), Problem> {
        if self.signals.all.is_cancelled() { Err(Problem(None)) } else { Ok(()) }
    }

    /// Returns what went wrong without costing any words.
    fn deliver(&mut self, recorder: &Recorder) -> Result<Option<String>, Problem> {
        let released = Instant::now();
        // One may well look something up while talking. From here on the text is for whatever is in front.
        self.target = sys::front_id();
        let duration = recorder.count() as f64 / SPEECH_RATE as f64;
        if !app().load_engine() {
            return Err(self.rescue(recorder, Error::NotLoaded, duration));
        }
        let rest = recorder.from(self.done_samples);
        let left = rest.len() as f64 / SPEECH_RATE as f64;
        if rest.len() > 3_200 {
            match app().speech.hear(rest.into(), &self.options, &self.signals.all) {
                Ok(last) => {
                    let last = self.in_its_place(self.keeping_words(last));
                    self.done.push(last);
                }
                Err(Error::Cancelled) => return Err(Problem(None)),
                Err(error) => return Err(self.rescue(recorder, error, duration)),
            }
        }
        self.check()?;
        sys::log(&format!("Text ready {:?} after {duration:.0} s of speech, {left:.0} s of it left to decode", released.elapsed()));

        let language = main_language(&self.done);
        let heard = Transcript { segments: self.done.drain(..).flat_map(|p| p.segments).collect(), language };
        let text = heard.text();
        if text.is_empty() || cleanup::is_invention(&text) {
            return Err(t("Didn’t catch that").into());
        }
        let mut text = cleanup::remove_invented_ending(&text).to_string();
        if self.preferences.removes_hesitations {
            let guess = || language::guess::<&str>(&text, &[]).filter(|(_, share)| *share > 0.6).map(|(code, _)| code.to_string());
            let spoken = heard.language.clone().or_else(guess);
            text = cleanup::remove_hesitations(&text, spoken.as_deref());
        }
        text = snippets::expand(&text, &self.preferences.snippets);
        if text.trim().is_empty() {
            return Err(t("Didn’t catch that").into());
        }
        match self.purpose {
            Purpose::Dictate => self.type_out(text, heard, duration),
            Purpose::Inbox => self.file(text, heard, duration),
            Purpose::Edit => self.edit(&text, heard, duration),
        }
    }

    /// The model failed: nobody should have to say it all again. What was read already goes to the history, and the sound
    /// to the other recordings, where it can be read once the model works.
    fn rescue(&mut self, recorder: &Recorder, error: Error, duration: f64) -> Problem {
        let language = main_language(&self.done);
        let heard = Transcript { segments: self.done.drain(..).flat_map(|p| p.segments).collect(), language };
        let text = heard.text();
        if !text.is_empty() {
            self.record(Kind::Dictation, heard, &text, self.front.name.clone(), duration);
        }
        let folder = app().folder.join("Recordings");
        let path = folder.join(format!("{} {}.wav", t("Dictation"), stamp()));
        let saved = std::fs::create_dir_all(&folder).and_then(|()| {
            let mut file = WavFile::create(&path, SPEECH_RATE, 1, 16)?;
            file.write(&recorder.from(0))?;
            file.finish()
        });
        let why = describe(&error);
        Problem(Some(if saved.is_ok() { tf("%@ What you said is kept on the Sound page.", &[&why]) } else { why }))
    }

    fn type_out(&self, mut text: String, heard: Transcript, duration: f64) -> Result<Option<String>, Problem> {
        let mut problem = None;
        if let Some(target) = &self.preferences.translate_to {
            match assistant::translate(&text, heard.language.as_deref(), target, &self.preferences) {
                Ok(translated) => text = translated,
                Err(error) => problem = Some(error),
            }
            self.check()?;
        }
        let style = self.preferences.styles.iter().find(|s| Some(&s.app) == self.front.id.as_ref());
        if let Some(style) = style.filter(|_| self.preferences.assistant != crate::prefs::Assistant::Off) {
            // The words matter more than their polish.
            match assistant::answer(&instructions::restyle(&text, &style.instructions), &self.preferences) {
                Err(error) => problem = Some(tf("Typed without the style: %@", &[&error])),
                // Small models like to answer in the language of the instructions.
                Ok(styled) if changes_language(&text, &styled) => {
                    problem = Some(t("Typed without the style, which changed the language"));
                }
                Ok(styled) => {
                    let words: Vec<_> = text.split_whitespace().map(String::from).collect();
                    text = foreign::keep(&words, &styled);
                }
            }
        }
        self.check()?;
        self.record(Kind::Dictation, heard, &text, self.front.name.clone(), duration);
        Ok(self.hand_over(&text, self.target.as_deref()).or(problem))
    }

    fn file(&self, text: String, heard: Transcript, duration: f64) -> Result<Option<String>, Problem> {
        self.record(Kind::Inbox, heard, &text, Some("Inbox".into()), duration);
        let Some(folder) = &self.preferences.inbox_folder else { return Err(t("Choose a folder for the inbox in Settings").into()) };
        inbox::append(&text, folder, chrono::Local::now().naive_local()).map_err(|e| Problem(Some(e.to_string())))?;
        Ok(None)
    }

    fn edit(&self, request: &str, heard: Transcript, duration: f64) -> Result<Option<String>, Problem> {
        // The selection is in the app where it began, so the answer mustn't go anywhere else.
        let app = self.front.id.as_deref();
        if !typist::is_still(app) {
            self.record(Kind::Edit, heard, request, self.front.name.clone(), duration);
            return Ok(Some(is_elsewhere()));
        }
        let selection =
            self.front.selection.clone().filter(|s| !s.is_empty()).unwrap_or_else(|| typist::copy_selection(app, &self.signals.all));
        self.check()?;
        let text = match assistant::answer(&instructions::edit(&selection, request), &self.preferences) {
            Ok(text) => text,
            Err(error) => {
                // At least the request isn't lost.
                self.record(Kind::Edit, heard, request, self.front.name.clone(), duration);
                return Err(error.into());
            }
        };
        self.check()?;
        self.record(Kind::Edit, heard, &text, self.front.name.clone(), duration);
        Ok(self.hand_over(&text, app))
    }

    /// Returns what kept the text from its place.
    fn hand_over(&self, text: &str, app: Option<&str>) -> Option<String> {
        match typist::deliver(text, app, &self.preferences, &self.signals.all) {
            Delivery::Done => None,
            Delivery::Refused => Some(cannot_type()),
            Delivery::Elsewhere => Some(is_elsewhere()),
        }
    }

    fn record(&self, kind: Kind, heard: Transcript, text: &str, source: Option<String>, duration: f64) {
        let mut entry = Entry::new(kind, heard, duration);
        entry.output = Some(text.to_string()).filter(|t| *t != entry.transcript.text());
        entry.source = source;
        app().record(entry);
    }
}

fn is_elsewhere() -> String {
    t("Kept in History, as another app came to the front")
}

fn cannot_type() -> String {
    app().ask_to_type();
    t("Kept in History. Allow Accessibility so Outloud can type")
}

fn changes_language(old: &str, new: &str) -> bool {
    // Too short or too mixed to say: then nothing is known to have changed.
    let sure = |text: &str| language::guess::<&str>(text, &[]).filter(|(_, share)| *share > 0.6).map(|(code, _)| code);
    foreign::leaves_alphabet(old, new) || matches!((sure(old), sure(new)), (Some(a), Some(b)) if a != b)
}

/// The language most of the text is in.
fn main_language(parts: &[Transcript]) -> Option<String> {
    let mut letters: HashMap<&str, usize> = HashMap::new();
    for part in parts {
        if let Some(language) = &part.language {
            *letters.entry(language).or_default() += part.text().chars().count();
        }
    }
    letters.into_iter().max_by_key(|(code, n)| (*n, std::cmp::Reverse(*code))).map(|(code, _)| code.into())
}

/// Drawn against the room's own quiet and the voice's own peaks, so a soft voice or a distant microphone moves the
/// waveform as much as a loud one.
fn watch_level(run: u64, recorder: &Recorder, signals: &Signals) {
    let (mut quietest, mut loudest) = (-50f32, SILENCE);
    while !signals.finish.load(Relaxed) && !signals.all.is_cancelled() {
        let now = recorder.decibels();
        quietest = now.min(quietest + 0.05);
        loudest = (loudest - 0.1).max(now).max(quietest + 20.0);
        let level = ((now - quietest - 4.0) / (loudest - quietest - 4.0)).clamp(0.0, 1.0);
        app().dictation.update(run, Topic::Voice, |s| {
            s.levels.rotate_left(1);
            s.levels[LEVELS - 1] = level;
        });
        sleep(Duration::from_millis(50));
    }
}
