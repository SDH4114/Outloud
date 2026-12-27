//! The sound that is open: playing it, recording it, and every edit made to it. The file it came from is never
//! changed; edits end up in a new one when exported.

use crate::{
    app::{Place, Topic, app, changed, go},
    audio::{Ended, Player, SoundRecording, Tune},
    commands::Command,
    dialogs::{self, Button, Question},
    models::describe,
    trial,
    words::{decimal, from_system, stamp, t, tf},
};
use chrono::{DateTime, Utc};
use parking_lot::Mutex;
use std::{
    fs,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    thread::sleep,
    time::Duration,
};
use talky_core::{
    SoundEdit, SoundSource, names,
    sound_edit::{clock, gain},
};
use talky_engine::{
    Cancel, media, store,
    writer::{self, Format},
};
use uuid::Uuid;

const RATE: usize = SoundSource::RATE;
pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
/// As close as it gets: 10 ms across the window.
const CLOSEST: usize = RATE / 100;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Empty,
    Opening(f64),
    Recording,
    Ready,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Recording {
    pub path: PathBuf,
    pub date: DateTime<Utc>,
    pub seconds: f64,
}

impl Recording {
    pub fn name(&self) -> String {
        stem(&self.path)
    }
    /// Whether the user named it: by itself a recording is called after its time.
    pub fn is_named(&self) -> bool {
        let name = self.name();
        let shape: String = name.chars().rev().take(19).map(|c| if c.is_ascii_digit() { '0' } else { c }).collect();
        shape != "00.00.00 00-00-0000"
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

#[derive(Clone)]
struct Moment {
    edit: SoundEdit,
    selection: Option<Range<usize>>,
    playhead: usize,
}

pub struct Sound {
    pub phase: Phase,
    /// What the sound is called: a file's name without its ending.
    pub name: String,
    pub edit: SoundEdit,
    /// Where playing starts, and where pasted and recorded sound goes.
    playhead: usize,
    pub selection: Option<Range<usize>>,
    /// The frames on show.
    pub visible: Range<usize>,
    pub loops: bool,
    pub speed: f64,
    pub recordings: Vec<Recording>,
    /// How far an export has come.
    pub exporting: Option<f64>,
    /// A short word on what an edit did, shown for a moment.
    pub notice: Option<String>,
    pub shows_help: bool,
    /// The last seconds of loudness while recording, newest last, and its length.
    pub levels: Vec<f32>,
    pub recorded: f64,
    /// What the recording replaces, or the place it goes to; `None` makes a new sound.
    pub records_into: Option<Range<usize>>,

    undone: Vec<Moment>,
    done: Vec<Moment>,
    /// As opened, and as last exported.
    opened: SoundEdit,
    saved: SoundEdit,
    original: Option<PathBuf>,
    clipboard: Option<SoundEdit>,
    /// The end of the selection that stays put while the other is moved.
    anchor: Option<usize>,
    opening: Cancel,
    recording: Option<SoundRecording>,
    player: Option<Player>,
    /// Tell a player and a notice from later ones.
    plays: u64,
    notices: u64,
}

impl Sound {
    pub fn is_playing(&self) -> bool {
        self.player.is_some()
    }
    pub fn head(&self) -> usize {
        self.player.as_ref().map_or(self.playhead, |p| p.position().min(self.edit.count()))
    }
    fn has_changes(&self) -> bool {
        self.phase == Phase::Ready && self.edit != self.saved
    }
    /// What volume and exports apply to: the selection, or everything.
    pub fn target(&self) -> Range<usize> {
        self.selection.clone().unwrap_or(0..self.edit.count())
    }
    /// The recording that is open, if it's one of the user's own.
    pub fn open_recording(&self) -> Option<Recording> {
        let original = self.original.as_ref().filter(|_| self.phase == Phase::Ready)?;
        self.recordings.iter().find(|r| r.path == *original).cloned()
    }

    pub fn can(&self, command: Command) -> bool {
        use Command::*;
        let is_ready = self.phase == Phase::Ready;
        let is_recording = self.phase == Phase::Recording;
        match command {
            Open | Help => !is_recording,
            Record => !matches!(self.phase, Phase::Opening(_)),
            Undo => is_ready && !self.done.is_empty(),
            Redo => is_ready && !self.undone.is_empty(),
            Paste => is_ready && self.clipboard.is_some(),
            Play | SelectNone if is_recording => true,
            RecordAtEnd | AddFile | AddFileAtEnd => is_ready,
            Delete | Keep | Silence | Cut | Copy | Duplicate | SelectNone | ZoomToSelection => is_ready && self.selection.is_some(),
            Export => is_ready && self.edit.count() > 0 && self.exporting.is_none(),
            _ => is_ready && self.edit.count() > 0,
        }
    }

    // Selecting and looking

    fn select(&mut self, range: Option<Range<usize>>) {
        if let Some(range) = &range
            && !self.is_playing()
            && !range.contains(&self.playhead)
        {
            self.playhead = range.start;
        }
        self.selection = range;
    }

    /// Selects what lies between two places, whichever comes first.
    fn select_between(&mut self, a: usize, b: usize) {
        let end = self.edit.count();
        let (from, to) = (a.min(b).min(end), a.max(b).min(end));
        self.select((from < to).then_some(from..to));
    }

    fn extend(&mut self, frames: isize) {
        // The end nearer to where the last press left off moves; the other stays.
        let head = self.head();
        let (fixed, moving) = match (&self.selection, self.anchor) {
            (Some(s), Some(anchor)) if anchor == s.start => (s.start, s.end),
            (Some(s), Some(anchor)) if anchor == s.end => (s.end, s.start),
            (Some(s), _) if frames > 0 => (s.start, s.end),
            (Some(s), _) => (s.end, s.start),
            (None, _) => (head, head),
        };
        let end = moving.saturating_add_signed(frames).min(self.edit.count());
        self.anchor = Some(fixed);
        self.select_between(fixed, end);
        self.reveal(end, 0.5);
    }

    fn show(&mut self, from: isize, length: usize) {
        let all = self.edit.count().max(1);
        let length = length.max(CLOSEST).min(all);
        let from = from.clamp(0, (all - length) as isize) as usize;
        self.visible = from..from + length;
    }

    fn zoom(&mut self, factor: f64, around: usize) {
        let share = (around as f64 - self.visible.start as f64) / self.visible.len() as f64;
        let length = (self.visible.len() as f64 * factor).min(self.edit.count().max(1) as f64).max(CLOSEST as f64);
        self.show(around as isize - (share * length) as isize, length as usize);
    }

    fn zoom_centre(&self) -> usize {
        let head = self.head();
        if self.visible.contains(&head) { head } else { self.visible.start.midpoint(self.visible.end) }
    }

    fn reveal(&mut self, frame: usize, near: f64) {
        if !self.visible.contains(&frame) && frame != self.visible.end {
            let length = self.visible.len();
            self.show(frame as isize - (length as f64 * near) as isize, length);
        }
    }

    // Changing

    fn now(&self) -> Moment {
        Moment { edit: self.edit.clone(), selection: self.selection.clone(), playhead: self.playhead }
    }

    fn set(&mut self, moment: Moment) {
        self.notice = None;
        let showed_all = self.visible.len() >= self.edit.count();
        self.edit = moment.edit;
        self.selection = moment.selection;
        self.playhead = moment.playhead.min(self.edit.count());
        let (from, length) = if showed_all { (0, self.edit.count()) } else { (self.visible.start as isize, self.visible.len()) };
        self.show(from, length);
        self.reveal(self.playhead, 0.5);
    }

    fn begin(&mut self, new: SoundEdit, path: PathBuf) {
        (self.opened, self.saved, self.edit) = (new.clone(), new.clone(), new);
        self.name = stem(&path);
        self.original = Some(path);
        self.done.clear();
        self.undone.clear();
        (self.selection, self.playhead, self.notice) = (None, 0, None);
        self.visible = 0..self.edit.count().max(1);
    }

    fn stop(&mut self) -> bool {
        self.playhead = self.head();
        self.player.take().is_some()
    }
}

pub struct Desk {
    folder: PathBuf,
    sound: Mutex<Sound>,
}

type Then = Box<dyn FnOnce(&Desk, SoundEdit) + Send>;

impl Desk {
    pub fn new(folder: PathBuf) -> Self {
        let sound = Sound {
            phase: Phase::Empty,
            name: String::new(),
            edit: SoundEdit::default(),
            playhead: 0,
            selection: None,
            visible: 0..1,
            loops: false,
            speed: 1.0,
            recordings: recordings_in(&folder),
            exporting: None,
            notice: None,
            shows_help: false,
            levels: vec![],
            recorded: 0.0,
            records_into: None,
            undone: vec![],
            done: vec![],
            opened: SoundEdit::default(),
            saved: SoundEdit::default(),
            original: None,
            clipboard: None,
            anchor: None,
            opening: Cancel::default(),
            recording: None,
            player: None,
            plays: 0,
            notices: 0,
        };
        Self { folder, sound: Mutex::new(sound) }
    }

    pub fn look<T>(&self, read: impl FnOnce(&Sound) -> T) -> T {
        read(&self.sound.lock())
    }
    fn with<T>(&self, change: impl FnOnce(&mut Sound) -> T) -> T {
        let result = change(&mut self.sound.lock());
        changed(Topic::Sound);
        result
    }
    pub fn has_changes(&self) -> bool {
        self.look(Sound::has_changes)
    }

    /// Does what a key or button asks for. Returns whether it could.
    pub fn perform(&'static self, command: Command) -> bool {
        use Command::*;
        if !self.look(|s| s.can(command)) {
            return false;
        }
        let (phase, head, count, selection) = self.look(|s| (s.phase.clone(), s.head(), s.edit.count(), s.selection.clone()));
        let is_recording = phase == Phase::Recording;
        let selected = selection.clone().unwrap_or_default();
        match command {
            Play | Record if is_recording => self.finish_recording(),
            Play => self.toggle(),
            Record => self.record(false),
            RecordAtEnd => self.record(true),
            AddFile => self.pick_addition(false),
            AddFileAtEnd => self.pick_addition(true),
            Back => self.seek(head.saturating_sub(RATE)),
            Forward => self.seek(head + RATE),
            BackABit => self.seek(head.saturating_sub(RATE / 10)),
            ForwardABit => self.seek(head + RATE / 10),
            ToStart => self.seek(0),
            ToEnd => self.seek(count),
            Loop => {
                self.with(|s| s.loops = !s.loops);
                self.go_on();
            }
            Slower => self.step_speed(false),
            Faster => self.step_speed(true),
            SelectAll => self.with(|s| s.select_between(0, count)),
            SelectNone if is_recording => self.cancel_recording(),
            SelectNone => self.with(|s| s.select(None)),
            SelectFrom => self.with(|s| s.select_between(head, selection.map_or(count, |s| s.end).max(head))),
            SelectTo => self.with(|s| s.select_between(selection.map_or(0, |s| s.start).min(head), head)),
            ExtendBack => self.with(|s| s.extend(-(RATE as isize))),
            ExtendForward => self.with(|s| s.extend(RATE as isize)),
            Delete => self.remove(selected),
            Keep => self.change(|s| (s.edit.copy(selected), None, 0)),
            Silence => self.change(|s| (s.edit.silencing(selected.clone()), Some(selected), s.playhead)),
            Cut => {
                self.copy(selected.clone());
                self.remove(selected);
            }
            Copy => self.copy(selected),
            Paste => {
                // In place of the selection, or at the playhead if that has been moved out of it.
                let place = selection.filter(|s| s.contains(&head)).unwrap_or(head..head);
                if let Some(new) = self.look(|s| s.clipboard.clone()) {
                    self.insert(new, place);
                }
            }
            Duplicate => {
                let end = selected.end;
                self.change(|s| (s.edit.replacing(end..end, &s.edit.copy(selected.clone())), Some(end..end + selected.len()), end));
            }
            FadeIn | FadeOut => {
                // With nothing selected, the first or last second: what a fade is mostly wanted for.
                let (length, rises) = (RATE.min(count), command == FadeIn);
                let range = selection.clone().unwrap_or(if rises { 0..length } else { count - length..count });
                self.change(|s| (s.edit.fading(range, rises), selection, s.playhead));
            }
            Louder => self.amplify(gain(2.0)),
            Quieter => self.amplify(gain(-2.0)),
            Normalise => self.amplify(self.look(|s| s.edit.gain_to_normalise(s.target()))),
            ShortenPauses => self.shorten_pauses(),
            Undo | Redo => {
                self.with(|s| {
                    s.stop();
                    let now = s.now();
                    let (from, to) = if command == Undo { (&mut s.done, &mut s.undone) } else { (&mut s.undone, &mut s.done) };
                    if let Some(moment) = from.pop() {
                        to.push(now);
                        s.set(moment);
                    }
                });
            }
            ZoomIn => self.with(|s| s.zoom(0.5, s.zoom_centre())),
            ZoomOut => self.with(|s| s.zoom(2.0, s.zoom_centre())),
            ZoomToSelection => {
                let margin = selected.len() / 20;
                self.with(|s| s.show(selected.start as isize - margin as isize, selected.len() + 2 * margin));
            }
            ZoomToFit => self.with(|s| s.show(0, count)),
            Open => go(|| {
                if let Some(path) = dialogs::pick_one_media() {
                    app().desk.open(path, true);
                }
            }),
            Export => go(|| _ = app().desk.export()),
            Transcribe => self.transcribe(),
            Help => self.with(|s| s.shows_help = !s.shows_help),
        }
        true
    }

    // Opening

    /// Opens a file and plays it at once if asked to.
    pub fn open(&'static self, path: PathBuf, plays: bool) {
        if self.look(|s| s.phase == Phase::Recording) {
            return;
        }
        go(move || {
            if self.settle() {
                let from = path.clone();
                self.load(path, Box::new(move |desk, sound| {
                    desk.with(|s| s.begin(sound, from));
                    if plays {
                        app().desk.play();
                    }
                }));
            }
        });
    }

    fn pick_addition(&'static self, at_end: bool) {
        go(move || {
            if let Some(path) = dialogs::pick_one_media() {
                self.add(path, at_end);
            }
        });
    }

    /// Joins another file to the sound.
    pub fn add(&'static self, path: PathBuf, at_end: bool) {
        if self.look(|s| s.phase != Phase::Ready) {
            return;
        }
        self.pause();
        let place = self.look(|s| if at_end { s.edit.count() } else { s.playhead });
        go(move || self.load(path, Box::new(move |_, sound| app().desk.insert(sound, place..place))));
    }

    /// Reads a file on this thread.
    fn load(&self, path: PathBuf, then: Then) {
        let cancel = Cancel::default();
        let before = self.with(|s| {
            s.stop();
            std::mem::replace(&mut s.opening, cancel.clone()).cancel();
            s.phase = Phase::Opening(0.0);
            if s.original.is_none() { Phase::Empty } else { Phase::Ready }
        });
        let result = media::sound(&path, &cancel, &mut |share| {
            let share = (share * 50.0).floor() / 50.0;
            if !cancel.is_cancelled() && self.look(|s| matches!(s.phase, Phase::Opening(old) if old < share)) {
                self.with(|s| s.phase = Phase::Opening(share));
            }
        });
        if cancel.is_cancelled() {
            return;
        }
        match result {
            Ok(sound) => {
                self.with(|s| s.phase = Phase::Ready);
                then(self, SoundEdit::new(Arc::new(sound)));
            }
            Err(error) => {
                self.with(|s| s.phase = before);
                app().alert(describe(&error));
            }
        }
    }

    pub fn cancel_opening(&self) {
        self.with(|s| {
            s.opening.cancel();
            s.phase = if s.original.is_none() { Phase::Empty } else { Phase::Ready };
        });
    }

    /// Back to the start page.
    pub fn close(&'static self) {
        go(|| {
            if app().desk.settle() {
                app().desk.forget();
            }
        });
    }

    pub fn forget(&self) {
        let recording = self.with(|s| {
            s.stop();
            s.opening.cancel();
            (s.edit, s.saved, s.opened) = Default::default();
            (s.original, s.selection, s.phase) = (None, None, Phase::Empty);
            s.done.clear();
            s.undone.clear();
            s.recording.take()
        });
        if let Some(mut recording) = recording {
            let _ = recording.finish();
        }
        self.find_recordings();
    }

    /// Asks what to do with changes that would be lost, and waits. Returns whether to go on.
    pub fn settle(&self) -> bool {
        if !self.has_changes() {
            return true;
        }
        let name = self.look(|s| s.name.clone());
        let question = Question::new(
            tf("Export the changes to “%@”?", &[&name]),
            t("The original file stays as it was. Changes that aren’t exported are lost."),
            vec![Button::main(t("Export…")), Button::cancel(), Button::danger(t("Don’t Export"))],
        );
        match question.wait().button {
            0 => self.export(),
            2 => true,
            _ => false,
        }
    }

    // Playing

    pub fn toggle(&'static self) {
        if self.look(Sound::is_playing) { self.pause() } else { self.play() }
    }

    pub fn play(&'static self) {
        if app().dictation.busy_with().is_some() {
            return;
        }
        let tune = self.with(|s| {
            if s.phase != Phase::Ready || s.edit.count() == 0 {
                return None;
            }
            s.stop();
            // From outside the selection it plays on to the end.
            let range = s.selection.clone().filter(|r| r.contains(&s.playhead)).unwrap_or(0..s.edit.count());
            if s.playhead >= range.end {
                s.playhead = range.start;
            }
            s.plays += 1;
            Some((Tune { edit: s.edit.clone(), start: s.playhead, range, loops: s.loops, speed: s.speed }, s.plays))
        });
        let Some((tune, run)) = tune else { return };
        // Opening the speakers may take a moment, so the state isn't held meanwhile.
        match Player::play(tune, move |ended| self.ended(run, ended)) {
            Ok(player) => self.with(|s| if s.plays == run && s.phase == Phase::Ready { s.player = Some(player) }),
            Err(error) => app().alert(tf("The sound can’t be played: %@", &[&error])),
        }
    }

    pub fn pause(&self) {
        // Also stops one that is only just starting.
        if self.with(|s| {
            s.plays += 1;
            s.stop()
        }) {
            changed(Topic::Head);
        }
    }

    /// Starts again from the same place after something changed.
    fn go_on(&'static self) {
        if self.look(Sound::is_playing) {
            self.play();
        }
    }

    fn ended(&'static self, run: u64, ended: Ended) {
        if self.look(|s| s.plays != run) {
            return;
        }
        if ended == Ended::Interrupted {
            return self.go_on();
        }
        self.with(|s| {
            let last = s.head().saturating_sub(1);
            s.stop();
            s.playhead = s.selection.clone().filter(|r| r.contains(&last)).map_or(s.edit.count(), |r| r.start);
        });
    }

    /// Keeps the place being heard in view; for every frame on screen while playing.
    pub fn follow(&self) {
        let is_out = self.look(|s| s.is_playing() && !s.visible.contains(&s.head()) && s.head() < s.edit.count());
        if is_out {
            self.with(|s| s.reveal(s.head(), 0.05));
        }
    }

    pub fn seek(&'static self, frame: usize) {
        let goes_on = self.with(|s| {
            let was_playing = s.stop();
            s.playhead = frame.min(s.edit.count());
            s.reveal(s.playhead, 0.5);
            was_playing && s.playhead < s.edit.count()
        });
        if goes_on {
            self.play();
        }
    }
    /// A click on the wave.
    pub fn go_to(&'static self, frame: usize) {
        self.with(|s| s.selection = None);
        self.seek(frame);
    }

    fn step_speed(&'static self, up: bool) {
        let now = self.look(|s| s.speed);
        let next = if up { SPEEDS.iter().find(|s| **s > now) } else { SPEEDS.iter().rev().find(|s| **s < now) };
        if let Some(next) = next {
            self.set_speed(*next);
        }
    }
    pub fn set_speed(&'static self, speed: f64) {
        self.with(|s| s.speed = speed);
        self.go_on();
    }

    // From the pointer

    pub fn select_between(&self, a: usize, b: usize) {
        self.with(|s| s.select_between(a, b));
    }
    pub fn select_phrase(&self, frame: usize) {
        self.with(|s| {
            let phrase = s.edit.phrase(frame.min(s.edit.count().saturating_sub(1)));
            s.select((!phrase.is_empty()).then_some(phrase));
        });
    }
    pub fn scroll(&self, frames: isize) {
        self.with(|s| s.show(s.visible.start as isize + frames, s.visible.len()));
    }
    pub fn zoom(&self, factor: f64, around: usize) {
        self.with(|s| s.zoom(factor, around));
    }

    // Editing

    /// `make` returns the new sound, what is selected in it, and where the playhead goes.
    fn change(&'static self, make: impl FnOnce(&Sound) -> (SoundEdit, Option<Range<usize>>, usize)) {
        let goes_on = self.with(|s| {
            let was_playing = s.stop();
            let (edit, selection, playhead) = make(s);
            if edit != s.edit {
                s.done.push(s.now());
                s.undone.clear();
                s.set(Moment { edit, selection, playhead });
            }
            was_playing
        });
        if goes_on {
            self.play();
        }
    }

    fn remove(&'static self, range: Range<usize>) {
        self.change(|s| (s.edit.removing(range.clone()), None, range.start));
    }
    fn copy(&'static self, range: Range<usize>) {
        let length = range.len();
        self.with(|s| s.clipboard = Some(s.edit.copy(range)));
        self.say(tf("Copied %@", &[&clock(length, 1)]));
    }
    /// Puts sound in place of `place` and selects it, ready to be heard.
    fn insert(&'static self, new: SoundEdit, place: Range<usize>) {
        self.pause();
        let from = place.start;
        self.change(|s| (s.edit.replacing(place, &new), Some(from..from + new.count()), from));
    }

    fn amplify(&'static self, gain: f32) {
        if (gain - 1.0).abs() <= 0.01 {
            return self.say(t("The volume is right already"));
        }
        self.change(|s| (s.edit.amplifying(s.target(), gain), s.selection.clone(), s.playhead));
        let decibels = 20.0 * gain.log10();
        let sign = if decibels > 0.0 { "+" } else { "−" };
        self.say(format!("{sign}{} {}", decimal(f64::from(decibels.abs()), 1), t("dB")));
    }

    fn shorten_pauses(&'static self) {
        let (old, range, is_part) = self.look(|s| (s.edit.clone(), s.target(), s.selection.is_some()));
        go(move || {
            let short = old.copy(range.clone()).shortening_pauses();
            // Something else may have been changed meanwhile.
            if self.look(|s| s.edit != old) {
                return;
            }
            let saved = range.len() - short.count();
            if saved == 0 {
                return self.say(t("No long pauses here"));
            }
            let selection = is_part.then(|| range.start..range.start + short.count());
            self.change(|s| (s.edit.replacing(range, &short), selection, s.playhead));
            self.say(tf("%@ of pauses cut", &[&clock(saved, 1)]));
        });
    }

    fn say(&'static self, text: String) {
        let run = self.with(|s| {
            s.notice = Some(text);
            s.notices += 1;
            s.notices
        });
        go(move || {
            sleep(Duration::from_secs(2));
            if self.look(|s| s.notices == run && s.notice.is_some()) {
                self.with(|s| s.notice = None);
            }
        });
    }

    // Recording

    /// Records over the selection, or adds at the playhead or the end.
    pub fn record(&'static self, at_end: bool) {
        if trial::microphone().is_none() && !app().look(|v| v.can_hear) {
            return crate::sys::on_main(crate::sys::ask_to_hear);
        }
        if app().dictation.busy_with().is_some() {
            return;
        }
        self.pause();
        let started = self.with(|s| {
            if !matches!(s.phase, Phase::Empty | Phase::Ready) {
                return false;
            }
            let end = s.edit.count();
            let place = if at_end { end..end } else { s.selection.clone().unwrap_or(s.playhead..s.playhead) };
            s.records_into = (s.phase == Phase::Ready).then_some(place);
            (s.phase, s.recorded) = (Phase::Recording, 0.0);
            s.levels.clear();
            true
        });
        if !started {
            return;
        }
        go(move || {
            let microphone = app().prefer(|p| p.microphone.clone());
            let name = format!("{} {}", t("Recording"), stamp());
            match SoundRecording::start(&self.folder, &name, microphone.as_deref()) {
                Ok(recording) => {
                    // It may have been cancelled while the microphone was being opened.
                    let unwanted = self.with(|s| {
                        if s.phase == Phase::Recording && s.recording.is_none() { s.recording = Some(recording); None } else { Some(recording) }
                    });
                    match unwanted {
                        None => self.watch_level(),
                        Some(recording) => {
                            let path = recording.path.clone();
                            drop(recording);
                            let _ = fs::remove_file(path);
                        }
                    }
                }
                Err(error) => {
                    self.with(|s| s.phase = if s.records_into.is_none() { Phase::Empty } else { Phase::Ready });
                    app().alert(error);
                }
            }
        });
    }

    fn watch_level(&self) {
        loop {
            let goes_on = self.with(|s| {
                let Some(recording) = &s.recording else { return false };
                let level = ((recording.decibels() + 60.0) / 55.0).clamp(0.0, 1.0);
                s.recorded = recording.seconds();
                s.levels.push(level);
                if s.levels.len() > 600 {
                    s.levels.drain(..200);
                }
                true
            });
            if !goes_on {
                return;
            }
            sleep(Duration::from_millis(50));
        }
    }

    pub fn finish_recording(&'static self) {
        let Some(mut recording) = self.with(|s| s.recording.take()) else { return };
        go(move || {
            if let Err(error) = recording.finish() {
                app().alert(tf("The recording couldn’t be saved: %@", &[&error]));
            }
            self.find_recordings();
            let place = self.with(|s| {
                s.phase = if s.records_into.is_none() { Phase::Empty } else { Phase::Ready };
                s.records_into.take()
            });
            if recording.seconds() == 0.0 {
                return;
            }
            let path = recording.path.clone();
            let from = path.clone();
            self.load(path, Box::new(move |desk, sound| match place {
                Some(place) => app().desk.insert(sound, place),
                None => desk.with(|s| s.begin(sound, from)),
            }));
        });
    }

    /// Leaves everything as it was. The failed take goes to the Trash.
    pub fn cancel_recording(&'static self) {
        let recording = self.with(|s| {
            s.phase = if s.records_into.take().is_none() { Phase::Empty } else { Phase::Ready };
            s.recording.take()
        });
        go(move || {
            if let Some(mut recording) = recording {
                let _ = recording.finish();
                let _ = trash::delete(&recording.path);
            }
            self.find_recordings();
        });
    }

    pub fn find_recordings(&self) {
        let found = recordings_in(&self.folder);
        self.with(|s| s.recordings = found);
    }

    pub fn ask_to_rename(&'static self, recording: Recording) {
        let question = Question::field(t("Name this recording"), recording.name());
        question.ask(move |answer| if answer.button == 0 { self.rename(&recording, &answer.text) });
    }

    pub fn rename(&self, recording: &Recording, text: &str) {
        let Some(name) = names::file_name(text).filter(|n| *n != recording.name()) else { return };
        // Changing only the case finds the file itself.
        let is_same = |r: &Recording| r.path != recording.path && r.name().to_lowercase() == name.to_lowercase();
        if self.look(|s| s.recordings.iter().any(is_same)) {
            return app().alert(tf("There’s already a recording called “%@”.", &[&name]));
        }
        let target = recording.path.with_file_name(format!("{name}.wav"));
        match fs::rename(&recording.path, &target) {
            Ok(()) => self.with(|s| {
                if s.original.as_ref() == Some(&recording.path) {
                    (s.original, s.name) = (Some(target), name);
                }
            }),
            Err(error) => app().alert(error.to_string()),
        }
        self.find_recordings();
    }

    pub fn trash(&self, recording: &Recording) {
        if let Err(error) = trash::delete(&recording.path) {
            app().alert(error.to_string());
        }
        self.find_recordings();
    }

    // Getting it out

    /// Asks as what and where to, then saves the selection or everything. Returns whether it was saved.
    pub fn export(&self) -> bool {
        let (name, is_part) = self.look(|s| (s.name.clone(), s.selection.is_some()));
        let formats = Format::available();
        let mut buttons: Vec<_> = formats.iter().map(|f| Button::row(f.extension().to_uppercase(), about(*f))).collect();
        buttons.push(Button::cancel());
        let text = if is_part { t("Only the selection is exported.") } else { String::new() };
        let Some(format) = formats.get(Question::new(t("Export as"), text, buttons).wait().button).copied() else { return false };
        let name = format!("{}.{}", tf("%@ edited", &[&name]), format.extension());
        dialogs::save(&name).is_some_and(|path| self.export_to(&path, format))
    }

    pub fn export_to(&self, path: &Path, format: Format) -> bool {
        let (edit, target, is_all) = self.with(|s| {
            s.exporting = Some(0.0);
            (s.edit.clone(), s.target(), s.selection.is_none())
        });
        let result = writer::write(&edit.copy(target), path, format, &Cancel::default(), &mut |share| {
            let share = (share * 50.0).floor() / 50.0;
            if self.look(|s| s.exporting.is_some_and(|old| old < share)) {
                self.with(|s| s.exporting = Some(share));
            }
        });
        self.with(|s| {
            s.exporting = None;
            if is_all && result.is_ok() {
                s.saved = edit;
            }
        });
        match result {
            Ok(()) => app().desk.say(tf("Saved as %@", &[&store::name(path)])),
            Err(ref error) => app().alert(tf("The file couldn’t be saved: %@", &[&describe(error)])),
        }
        result.is_ok()
    }

    /// Hands the sound to the transcriber: the file itself if nothing was changed or selected.
    fn transcribe(&'static self) {
        self.pause();
        let (original, part, name) = self.look(|s| {
            let is_whole = s.selection.is_none() && s.edit == s.opened;
            (s.original.clone().filter(|_| is_whole), s.edit.copy(s.target()), s.name.clone())
        });
        go(move || {
            if let Some(original) = original {
                app().files.add(vec![original], false);
                return app().show(Some(Place::Files));
            }
            let folder = std::env::temp_dir().join(format!("talky-text-{}", Uuid::new_v4()));
            let path = folder.join(format!("{name}.wav"));
            let made = fs::create_dir_all(&folder).map_err(|e| e.to_string());
            match made.and_then(|()| writer::write(&part, &path, Format::Wav, &Cancel::default(), &mut |_| ()).map_err(|e| describe(&e))) {
                Ok(()) => {
                    app().files.add(vec![path], true);
                    app().show(Some(Place::Files));
                }
                Err(error) => app().alert(error),
            }
        });
    }
}

fn about(format: Format) -> String {
    t(match format {
        Format::M4a => "Small, plays everywhere",
        Format::Wav => "Exact, large",
        Format::Flac => "Exact, half the size",
        Format::Mp3 => "Small, for older devices",
    })
}

fn recordings_in(folder: &Path) -> Vec<Recording> {
    let mut found: Vec<_> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            let path = file.path();
            let seconds = path.extension().filter(|e| *e == "wav").and_then(|_| wav_seconds(&path).ok()).filter(|s| *s > 0.0)?;
            let about = file.metadata().ok()?;
            let date = from_system(about.created().or_else(|_| about.modified()).ok()?);
            Some(Recording { path, date, seconds })
        })
        .collect();
    found.sort_by_key(|r| std::cmp::Reverse(r.date));
    found
}

/// How long a WAV is, from its header alone.
fn wav_seconds(path: &Path) -> io::Result<f64> {
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(12))?;
    let mut rate = 0;
    loop {
        let mut head = [0; 8];
        file.read_exact(&mut head)?;
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        let place = file.stream_position()?;
        match &head[..4] {
            b"fmt " => {
                let mut format = [0; 16];
                file.read_exact(&mut format)?;
                rate = u32::from_le_bytes([format[8], format[9], format[10], format[11]]);
            }
            // After a crash the size was never filled in.
            b"data" => return Ok(if rate == 0 { 0.0 } else { u64::from(size).min(length - place) as f64 / f64::from(rate) }),
            _ => (),
        }
        file.seek(SeekFrom::Start(place + u64::from(size) + u64::from(size % 2)))?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recording(name: &str) -> Recording {
        Recording { path: PathBuf::from(format!("/x/{name}.wav")), date: Utc::now(), seconds: 1.0 }
    }

    #[test]
    fn knows_a_given_name_from_a_time() {
        assert!(!recording("Recording 2026-12-27 01.02.03").is_named());
        assert!(recording("Interview").is_named());
        assert!(recording("Interview 2026").is_named());
    }

    #[test]
    fn reads_the_length_of_a_recording() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.wav");
        let mut file = writer::WavFile::create(&path, RATE, 1, 24).unwrap();
        file.write(&vec![0.1; RATE * 3 / 2]).unwrap();
        file.finish().unwrap();
        assert_eq!(wav_seconds(&path).unwrap(), 1.5);
        assert_eq!(recordings_in(folder.path()).len(), 1);
    }
}
