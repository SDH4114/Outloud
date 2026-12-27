//! The sound that is open: playing it, recording it, and every edit made to it. The files it came from are never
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
    collections::BTreeSet,
    fs,
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::{Path, PathBuf},
    sync::Arc,
    thread::sleep,
    time::Duration,
};
use outloud_core::{
    Mix, SoundEdit, SoundSource,
    mix::{Clip, Cutting, Edge, Track, snap},
    names,
    sound_edit::{clock, gain},
};
use outloud_engine::{
    Cancel, media, store,
    writer::{self, Format},
};
use uuid::Uuid;

const RATE: usize = SoundSource::RATE;
pub const SPEEDS: [f64; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];
/// As close as it gets: 10 ms across the window.
const CLOSEST: usize = RATE / 100;
static NO_CLIPS: BTreeSet<u64> = BTreeSet::new();
/// How long a fade is when nobody says.
const FADE: usize = RATE;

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

/// The arrangement and what is picked in it: what undoing brings back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Moment {
    pub mix: Mix,
    /// A stretch of time on some tracks. There is either this or `chosen`.
    pub selection: Option<Range<usize>>,
    pub lanes: Vec<u64>,
    /// Clips picked as a whole.
    pub chosen: BTreeSet<u64>,
    /// The track that new sound goes to, and that commands mean when nothing is picked.
    pub focus: u64,
    /// Where playing starts, and where pasted and recorded sound goes.
    playhead: usize,
}

impl Moment {
    /// The tracks an edit is for.
    fn tracks(&self) -> Vec<u64> {
        if self.selection.is_some() && !self.lanes.is_empty() {
            return self.lanes.clone();
        }
        let of_chosen: Vec<u64> = self.chosen.iter().filter_map(|c| Some(self.mix.clip(*c)?.0.id)).collect();
        if of_chosen.is_empty() { vec![self.focus] } else { of_chosen }
    }
    /// The clips a change of volume is for, when no time is selected.
    fn meant(&self) -> BTreeSet<u64> {
        if !self.chosen.is_empty() {
            return self.chosen.clone();
        }
        self.mix.track(self.focus).map(|t| t.clips().iter().map(|c| c.id).collect()).unwrap_or_default()
    }
    fn pick(&mut self, clips: BTreeSet<u64>) {
        if let Some((track, _)) = clips.first().and_then(|c| self.mix.clip(*c)) {
            self.focus = track.id;
        }
        self.selection = None;
        self.chosen = clips;
    }
    /// What dragged things snap to, but for the clips that are dragged.
    fn marks(&self, without: &BTreeSet<u64>) -> Vec<usize> {
        let mut marks = self.mix.marks(without);
        marks.push(self.playhead);
        marks
    }
    /// Forgets what isn't there any more.
    fn tidy(&mut self) {
        if self.mix.track(self.focus).is_none() {
            self.focus = self.mix.tracks.first().map_or(0, |t| t.id);
        }
        self.lanes.retain(|l| self.mix.index(*l).is_some());
        self.chosen.retain(|c| self.mix.clip(*c).is_some());
        let end = self.mix.count();
        self.selection = self.selection.take().map(|s| s.start.min(end)..s.end.min(end)).filter(|s| !s.is_empty());
    }
}

/// Where new sound goes.
#[derive(Clone, Debug, PartialEq)]
pub enum Spot {
    /// In place of the selection, or else at the playhead, moving what comes after.
    Here,
    End,
    /// On a track of its own, at the playhead.
    NewTrack,
}

/// A recording for a sound that is open already.
#[derive(Clone, Debug, PartialEq)]
pub struct Take {
    pub spot: Spot,
    pub track: u64,
    /// The tracks it replaces something on.
    lanes: Vec<u64>,
    pub at: usize,
    /// How much it replaces.
    pub replaces: usize,
    /// Frames recorded before the other tracks began to play along.
    lead: usize,
}

pub struct Sound {
    pub phase: Phase,
    /// What the sound is called: a file's name without its ending.
    pub name: String,
    pub now: Moment,
    /// The frames on show.
    pub visible: Range<usize>,
    pub loops: bool,
    pub speed: f64,
    /// Whether dragged things stop at the edges of others.
    pub snaps: bool,
    pub recordings: Vec<Recording>,
    /// How far an export has come, and a file being added.
    pub exporting: Option<f64>,
    pub adding: Option<f64>,
    /// A short word on what an edit did, shown for a moment.
    pub notice: Option<String>,
    pub shows_help: bool,
    /// Loudness while recording, 20 times a second, and its length.
    pub levels: Vec<f32>,
    pub recorded: f64,
    /// Where the recording goes; `None` makes a new sound.
    pub take: Option<Take>,

    undone: Vec<Moment>,
    done: Vec<Moment>,
    /// How it was before what is being dragged was picked up.
    before: Option<Moment>,
    /// How it was before a recording on top of it began.
    underneath: Option<Moment>,
    /// A finished take is on its way into the sound.
    is_placing: bool,
    /// Tells a recording from earlier ones, whose microphones may still be opening.
    attempts: u64,
    /// It was ended before the microphone was open.
    is_unwanted: bool,
    /// As opened, and as last exported.
    opened: Mix,
    saved: Mix,
    original: Option<PathBuf>,
    clipboard: Option<Cutting>,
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
    pub fn count(&self) -> usize {
        self.now.mix.count()
    }
    pub fn head(&self) -> usize {
        if let (Phase::Recording, Some(take)) = (&self.phase, &self.take) {
            return take.at + ((self.recorded * RATE as f64) as usize).saturating_sub(take.lead);
        }
        self.player.as_ref().map_or(self.now.playhead, |p| p.position().min(self.count()))
    }
    fn has_changes(&self) -> bool {
        match self.phase {
            Phase::Ready => self.is_placing || self.now.mix != self.saved,
            Phase::Recording => self.take.is_some(),
            _ => false,
        }
    }
    /// What exports are of: the selection, or everything.
    fn target(&self) -> Range<usize> {
        self.now.selection.clone().unwrap_or(0..self.count())
    }
    /// The recording that is open, if it's one of the user's own.
    pub fn open_recording(&self) -> Option<Recording> {
        let original = self.original.as_ref().filter(|_| self.phase == Phase::Ready)?;
        self.recordings.iter().find(|r| r.path == *original).cloned()
    }
    /// Loudest moments left and right of what is being heard, from 0 to 1 and beyond.
    pub fn meter(&self) -> [f32; 2] {
        let mut sound = [0.0; 2_048];
        if self.is_playing() {
            self.now.mix.render(self.head().saturating_sub(1_024), &mut sound);
        }
        sound.chunks_exact(2).fold([0.0; 2], |peak, frame| [peak[0].max(frame[0].abs()), peak[1].max(frame[1].abs())])
    }

    pub fn can(&self, command: Command) -> bool {
        use Command::*;
        let is_ready = self.phase == Phase::Ready;
        let is_recording = self.phase == Phase::Recording;
        let now = &self.now;
        match command {
            Open | Help => !is_recording,
            Record => !matches!(self.phase, Phase::Opening(_)),
            Undo => is_ready && !self.done.is_empty(),
            Redo => is_ready && !self.undone.is_empty(),
            Paste => is_ready && self.clipboard.is_some(),
            Play | SelectNone if is_recording => true,
            RecordAtEnd | RecordOnTop | AddFile | AddFileAtEnd | AddFileOnTop | NewTrack | Mute | Solo | Snap => is_ready,
            TrackAbove => is_ready && now.mix.index(now.focus).is_some_and(|i| i > 0),
            TrackBelow => is_ready && now.mix.index(now.focus).is_some_and(|i| i + 1 < now.mix.tracks.len()),
            DeleteTrack => is_ready && now.mix.tracks.len() > 1,
            Keep | Silence => is_ready && now.selection.is_some(),
            Delete | DeleteOther | Cut | Copy | Duplicate | SelectNone | ZoomToSelection => is_ready && (now.selection.is_some() || !now.chosen.is_empty()),
            MoveUp | MoveDown | NudgeBack | NudgeForward => is_ready && !now.chosen.is_empty(),
            CloseGap => is_ready && now.mix.gap(now.focus, self.head()).is_some(),
            Export => is_ready && self.count() > 0 && self.exporting.is_none(),
            _ => is_ready && self.count() > 0,
        }
    }

    // Selecting and looking

    /// `lanes` are the tracks it's for; none leaves them as they are.
    fn select(&mut self, range: Option<Range<usize>>, lanes: Option<Vec<u64>>) {
        if let Some(range) = &range {
            if !self.is_playing() && !range.contains(&self.now.playhead) {
                self.now.playhead = range.start;
            }
            if let Some(lanes) = lanes.or_else(|| self.now.selection.is_none().then(|| self.now.tracks())) {
                self.now.lanes = lanes;
            }
        }
        self.now.chosen.clear();
        self.now.selection = range;
    }

    /// Selects what lies between two places, whichever comes first.
    fn select_between(&mut self, a: usize, b: usize, lanes: Option<Vec<u64>>) {
        let end = self.count();
        let (from, to) = (a.min(b).min(end), a.max(b).min(end));
        self.select((from < to).then_some(from..to), lanes);
    }

    fn extend(&mut self, frames: isize) {
        // The end nearer to where the last press left off moves; the other stays.
        let head = self.head();
        let (fixed, moving) = match (&self.now.selection, self.anchor) {
            (Some(s), Some(anchor)) if anchor == s.start => (s.start, s.end),
            (Some(s), Some(anchor)) if anchor == s.end => (s.end, s.start),
            (Some(s), _) if frames > 0 => (s.start, s.end),
            (Some(s), _) => (s.end, s.start),
            (None, _) => (head, head),
        };
        let end = moving.saturating_add_signed(frames).min(self.count());
        self.anchor = Some(fixed);
        self.select_between(fixed, end, None);
        self.reveal(end, 0.5);
    }

    /// There is room past the end, to put things there.
    fn show(&mut self, from: isize, length: usize) {
        let all = self.count().max(1);
        let length = length.clamp(CLOSEST, (all + all / 4).max(CLOSEST));
        let last = (all + length / 2).saturating_sub(length);
        let from = from.clamp(0, last as isize) as usize;
        self.visible = from..from + length;
    }
    fn shows_all(&self) -> bool {
        self.visible == (0..self.count().max(CLOSEST))
    }

    fn zoom(&mut self, factor: f64, around: usize) {
        let share = (around as f64 - self.visible.start as f64) / self.visible.len() as f64;
        let length = (self.visible.len() as f64 * factor).min(self.count().max(CLOSEST) as f64 * 1.25).max(CLOSEST as f64);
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

    fn set(&mut self, moment: Moment) {
        self.notice = None;
        let showed_all = self.shows_all();
        self.now = moment;
        self.now.tidy();
        self.now.playhead = self.now.playhead.min(self.count());
        let (from, length) = if showed_all { (0, self.count()) } else { (self.visible.start as isize, self.visible.len()) };
        self.show(from, length);
        self.reveal(self.now.playhead, 0.5);
    }

    fn begin(&mut self, sound: SoundEdit, path: PathBuf) {
        self.name = stem(&path);
        let mix = Mix::new(sound, &self.name);
        (self.opened, self.saved) = (mix.clone(), mix.clone());
        self.now = Moment { focus: mix.tracks[0].id, mix, ..Default::default() };
        self.original = Some(path);
        self.done.clear();
        self.undone.clear();
        (self.before, self.notice) = (None, None);
        self.visible = 0..self.count().max(CLOSEST);
    }

    fn stop(&mut self) -> bool {
        self.now.playhead = self.head();
        self.player.take().is_some()
    }
}

pub struct Desk {
    folder: PathBuf,
    sound: Mutex<Sound>,
    /// Held while something is read and put into the sound, as reading a second file stops the first.
    adding: Mutex<()>,
}

impl Desk {
    pub fn new(folder: PathBuf) -> Self {
        mend_recordings(&folder);
        let sound = Sound {
            phase: Phase::Empty,
            name: String::new(),
            now: Moment::default(),
            visible: 0..1,
            loops: false,
            speed: 1.0,
            snaps: true,
            recordings: recordings_in(&folder),
            exporting: None,
            adding: None,
            notice: None,
            shows_help: false,
            levels: vec![],
            recorded: 0.0,
            take: None,
            undone: vec![],
            done: vec![],
            before: None,
            underneath: None,
            is_placing: false,
            attempts: 0,
            is_unwanted: false,
            opened: Mix::default(),
            saved: Mix::default(),
            original: None,
            clipboard: None,
            anchor: None,
            opening: Cancel::default(),
            recording: None,
            player: None,
            plays: 0,
            notices: 0,
        };
        Self { folder, sound: Mutex::new(sound), adding: Mutex::new(()) }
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
        if self.look(|s| s.before.is_some() && s.phase == Phase::Ready) {
            // Something is being dragged: Escape lets go of it, everything else waits.
            if command == SelectNone {
                self.give_up();
            }
            return true;
        }
        if !self.look(|s| s.can(command)) {
            return false;
        }
        let (phase, head, count, selection) = self.look(|s| (s.phase.clone(), s.head(), s.count(), s.now.selection.clone()));
        let is_recording = phase == Phase::Recording;
        match command {
            Play | Record if is_recording => self.finish_recording(),
            Play => self.toggle(),
            Record => self.record(Spot::Here),
            RecordAtEnd => self.record(Spot::End),
            RecordOnTop => self.record(Spot::NewTrack),
            AddFile => self.pick_addition(Spot::Here),
            AddFileAtEnd => self.pick_addition(Spot::End),
            AddFileOnTop => self.pick_addition(Spot::NewTrack),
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
            Snap => {
                let snaps = self.with(|s| {
                    s.snaps = !s.snaps;
                    s.snaps
                });
                self.say(t(if snaps { "Clips snap to each other" } else { "Clips move freely" }));
            }
            SelectAll => self.with(|s| {
                let all = s.now.mix.tracks.iter().map(|t| t.id).collect();
                s.select_between(0, count, Some(all));
            }),
            SelectNone if is_recording => self.cancel_recording(),
            SelectNone => self.with(|s| s.select(None, None)),
            SelectFrom => self.with(|s| s.select_between(head, selection.map_or(count, |s| s.end).max(head), None)),
            SelectTo => self.with(|s| s.select_between(selection.map_or(0, |s| s.start).min(head), head, None)),
            ExtendBack => self.with(|s| s.extend(-(RATE as isize))),
            ExtendForward => self.with(|s| s.extend(RATE as isize)),
            Split => {
                let mut is_cut = false;
                self.change(|m| {
                    let (tracks, before) = (m.tracks(), m.mix.clone());
                    match &m.selection {
                        Some(range) => {
                            m.mix.split(&tracks, range.start);
                            m.mix.split(&tracks, range.end);
                        }
                        None => m.mix.split(&tracks, head),
                    }
                    is_cut = m.mix != before;
                    if is_cut && m.selection.is_none() {
                        // The second half, ready to be moved or deleted.
                        let after = tracks.iter().filter_map(|t| m.mix.track(*t)?.clip_at(head)).map(|c| c.id).collect();
                        m.pick(after);
                    }
                });
                if !is_cut {
                    self.say(t("There’s no clip to split here"));
                }
            }
            Delete => self.remove(false),
            DeleteOther => self.remove(true),
            Keep => self.change(|m| {
                if let Some(range) = m.selection.take() {
                    m.mix.crop(range);
                    m.playhead = 0;
                }
            }),
            Silence => self.change(|m| {
                if let Some(range) = &m.selection {
                    m.mix.silence(&m.lanes, range);
                }
            }),
            CloseGap => self.change(|m| {
                if let Some(gap) = m.mix.gap(m.focus, head) {
                    m.playhead = gap.start;
                    m.mix.remove(&[m.focus], gap, true);
                }
            }),
            Cut => {
                self.copy();
                self.remove(false);
            }
            Copy => self.copy(),
            Paste => {
                if let Some(cutting) = self.look(|s| s.clipboard.clone()) {
                    self.change(|m| {
                        // In place of the selection, or at the playhead if that has been moved out of it.
                        let place = m.selection.clone().filter(|s| s.contains(&head));
                        put_in(m, &cutting, place, head);
                    });
                }
            }
            Duplicate => self.change(|m| {
                let (cutting, end, track) = match &m.selection {
                    Some(range) => (m.mix.copy(&m.lanes, range.clone()), range.end, m.tracks().first().copied()),
                    None => {
                        let top = m.mix.tracks.iter().find(|t| t.clips().iter().any(|c| m.chosen.contains(&c.id))).map(|t| t.id);
                        (m.mix.copy_clips(&m.chosen), m.mix.span(&m.chosen).map_or(0, |s| s.end), top)
                    }
                };
                m.focus = track.unwrap_or(m.focus);
                put_in(m, &cutting, None, end);
            }),
            FadeIn | FadeOut => self.fade(if command == FadeIn { Edge::Start } else { Edge::End }),
            Louder => self.amplify(gain(2.0)),
            Quieter => self.amplify(gain(-2.0)),
            Normalise => self.amplify(self.look(|s| match &s.now.selection {
                Some(range) => s.now.mix.gain_to_normalise(&s.now.lanes, range),
                None => s.now.mix.gain_to_normalise_clips(&s.now.meant()),
            })),
            ShortenPauses => self.shorten_pauses(),
            MoveUp => self.change(|m| {
                let chosen = m.chosen.clone();
                m.mix.move_clips(&chosen, 0, -1);
                m.pick(chosen);
            }),
            MoveDown => self.change(|m| {
                let chosen = m.chosen.clone();
                // Past the last track, a new one.
                if m.mix.tracks.last().is_some_and(|t| t.clips().iter().any(|c| chosen.contains(&c.id))) {
                    m.mix.add_track(None);
                }
                m.mix.move_clips(&chosen, 0, 1);
                m.pick(chosen);
            }),
            NudgeBack => self.change(|m| m.mix.move_clips(&m.chosen, -(RATE as isize / 10), 0)),
            NudgeForward => self.change(|m| m.mix.move_clips(&m.chosen, RATE as isize / 10, 0)),
            NewTrack => self.change(|m| {
                m.focus = m.mix.add_track(Some(m.focus));
                (m.selection, m.chosen) = Default::default();
            }),
            DeleteTrack => {
                let track = self.look(|s| s.now.focus);
                self.delete_track(track);
            }
            TrackAbove | TrackBelow => self.with(|s| {
                let place = s.now.mix.index(s.now.focus).unwrap_or(0);
                let next = if command == TrackAbove { place.saturating_sub(1) } else { place + 1 };
                if let Some(track) = s.now.mix.tracks.get(next) {
                    s.now.focus = track.id;
                }
            }),
            Mute => self.mute(self.look(|s| s.now.focus)),
            Solo => self.solo(self.look(|s| s.now.focus)),
            Undo | Redo => {
                self.with(|s| {
                    s.stop();
                    let now = s.now.clone();
                    let (from, to) = if command == Undo { (&mut s.done, &mut s.undone) } else { (&mut s.undone, &mut s.done) };
                    if let Some(moment) = from.pop() {
                        to.push(now);
                        s.set(moment);
                    }
                });
            }
            ZoomIn => self.with(|s| s.zoom(0.5, s.zoom_centre())),
            ZoomOut => self.with(|s| s.zoom(2.0, s.zoom_centre())),
            ZoomToSelection => self.with(|s| {
                if let Some(range) = s.now.selection.clone().or_else(|| s.now.mix.span(&s.now.chosen)) {
                    let margin = range.len() / 20;
                    s.show(range.start as isize - margin as isize, range.len() + 2 * margin);
                }
            }),
            ZoomToFit => self.with(|s| s.show(0, count)),
            Open => go(|| {
                if let Some(path) = dialogs::pick_one_media() {
                    app().desk.open(path, true);
                }
            }),
            Export => go(|| _ = app().desk.export(false)),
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
                self.read_new(path, plays);
            }
        });
    }

    fn read_new(&'static self, path: PathBuf, plays: bool) {
        if let Some(sound) = self.load(&path, false) {
            self.with(|s| s.begin(sound, path));
            if plays {
                self.play();
            }
        }
    }

    /// Files dropped on the page: layers for the sound that is open, or a new one.
    pub fn take_in(&'static self, files: Vec<PathBuf>) {
        let phase = self.look(|s| s.phase.clone());
        if matches!(phase, Phase::Recording | Phase::Opening(_)) {
            return;
        }
        go(move || {
            for (i, file) in files.into_iter().enumerate() {
                if i == 0 && phase == Phase::Empty { self.read_new(file, false) } else { self.read_more(&file, &Spot::NewTrack) }
            }
        });
    }

    fn pick_addition(&'static self, spot: Spot) {
        go(move || {
            if let Some(path) = dialogs::pick_one_media() {
                self.read_more(&path, &spot);
            }
        });
    }

    #[cfg_attr(not(feature = "trial"), expect(dead_code, reason = "only trials use it"))]
    /// Adds another file to the sound.
    pub fn add(&'static self, path: PathBuf, spot: Spot) {
        go(move || self.read_more(&path, &spot));
    }

    fn read_more(&'static self, path: &Path, spot: &Spot) {
        let _turn = self.adding.lock();
        if self.look(|s| s.phase != Phase::Ready) {
            return;
        }
        if let Some(sound) = self.load(path, true)
            && self.look(|s| s.phase == Phase::Ready)
        {
            let at = self.look(Sound::head);
            self.put(&Cutting::new(sound, &stem(path)), spot, at, None, None);
        }
    }

    /// Reads a file on this thread. The sound that is open stays usable when it `adds` to that.
    fn load(&self, path: &Path, adds: bool) -> Option<SoundEdit> {
        let cancel = Cancel::default();
        let before = self.with(|s| {
            std::mem::replace(&mut s.opening, cancel.clone()).cancel();
            if adds {
                s.adding = Some(0.0);
                return Phase::Ready;
            }
            // What was being added belonged to the sound before.
            s.adding = None;
            s.stop();
            s.phase = Phase::Opening(0.0);
            if s.original.is_none() { Phase::Empty } else { Phase::Ready }
        });
        let result = media::sound(path, &cancel, &mut |share| {
            let share = (share * 50.0).floor() / 50.0;
            let old = self.look(|s| if adds { s.adding } else if let Phase::Opening(old) = s.phase { Some(old) } else { None });
            if !cancel.is_cancelled() && old.is_some_and(|old| old < share) {
                self.with(|s| if adds { s.adding = Some(share) } else { s.phase = Phase::Opening(share) });
            }
        });
        if cancel.is_cancelled() {
            return None;
        }
        self.with(|s| {
            if adds {
                s.adding = None;
            } else {
                s.phase = if result.is_ok() { Phase::Ready } else { before };
            }
        });
        match result {
            Ok(sound) => Some(SoundEdit::new(Arc::new(sound))),
            Err(error) => {
                app().alert(describe(&error));
                None
            }
        }
    }

    pub fn cancel_opening(&self) {
        self.with(|s| {
            s.opening.cancel();
            if s.adding.take().is_none() {
                s.phase = if s.original.is_none() { Phase::Empty } else { Phase::Ready };
            }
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
            s.plays += 1;
            s.stop();
            s.opening.cancel();
            (s.now, s.saved, s.opened) = Default::default();
            (s.original, s.phase, s.before, s.adding, s.take) = (None, Phase::Empty, None, None, None);
            (s.underneath, s.is_placing) = (None, false);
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
    pub fn settle(&'static self) -> bool {
        loop {
            self.settle_take();
            if !self.has_changes() {
                return true;
            }
            if let Some(answer) = self.ask_about_changes() {
                return answer;
            }
        }
    }

    /// `None` once they are exported: more may have been changed while that took its time.
    fn ask_about_changes(&'static self) -> Option<bool> {
        let name = self.look(|s| s.name.clone());
        let question = Question::new(
            tf("Export the changes to “%@”?", &[&name]),
            t("The original file stays as it was. Changes that aren’t exported are lost."),
            vec![Button::main(t("Export…")), Button::cancel(), Button::danger(t("Don’t Export"))],
        );
        match question.wait().button {
            // Everything, whatever is selected: the rest would be gone.
            0 if self.export(true) => None,
            2 => Some(true),
            _ => Some(false),
        }
    }

    /// Ends a recording that goes into the open sound, and waits until it's in its place.
    fn settle_take(&'static self) {
        // The microphone may be only just opening, or an earlier press is ending the recording already.
        while self.look(|s| s.is_placing || s.phase == Phase::Recording && s.take.is_some() && s.recording.is_none()) {
            sleep(Duration::from_millis(30));
        }
        if self.look(|s| s.phase == Phase::Recording && s.take.is_some())
            && let Some(recording) = self.take_recording()
        {
            self.place(recording);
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
            if s.phase != Phase::Ready || s.count() == 0 {
                return None;
            }
            s.stop();
            // From outside the selection it plays on to the end.
            let head = s.now.playhead;
            let range = s.now.selection.clone().filter(|r| r.contains(&head)).unwrap_or(0..s.count());
            if head >= range.end {
                s.now.playhead = range.start;
            }
            s.plays += 1;
            Some((Tune { mix: Arc::new(s.now.mix.clone()), start: s.now.playhead, range, loops: s.loops, speed: s.speed }, s.plays))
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
        if self.look(|s| s.is_playing() && s.phase == Phase::Ready) {
            self.play();
        }
    }

    fn ended(&'static self, run: u64, ended: Ended) {
        if self.look(|s| s.plays != run) {
            return;
        }
        if self.look(|s| s.phase == Phase::Recording) {
            // The other tracks are over; the recording goes on.
            return self.with(|s| s.player = None);
        }
        if ended == Ended::Interrupted {
            return self.go_on();
        }
        self.with(|s| {
            let last = s.head().saturating_sub(1);
            s.stop();
            s.now.playhead = s.now.selection.clone().filter(|r| r.contains(&last)).map_or(s.count(), |r| r.start);
        });
    }

    /// Keeps the place being heard in view; for every frame on screen while playing.
    pub fn follow(&self) {
        let is_out = self.look(|s| {
            let (head, moves) = (s.head(), s.is_playing() || s.phase == Phase::Recording);
            moves && (s.before.is_none() || s.phase == Phase::Recording) && !s.visible.contains(&head) && (head < s.count() || s.phase == Phase::Recording)
        });
        if is_out {
            self.with(|s| {
                let (head, length) = (s.head(), s.visible.len());
                let from = head.saturating_sub(length / 20);
                s.visible = from..from + length;
            });
        }
    }

    pub fn seek(&'static self, frame: usize) {
        let goes_on = self.with(|s| {
            let was_playing = s.stop();
            s.now.playhead = frame.min(s.count());
            s.reveal(s.now.playhead, 0.5);
            was_playing && s.now.playhead < s.count()
        });
        if goes_on {
            self.play();
        }
    }
    /// A click on a track.
    pub fn go_to(&'static self, frame: usize, track: Option<u64>) {
        self.with(|s| {
            s.select(None, None);
            s.now.focus = track.unwrap_or(s.now.focus);
        });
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

    pub fn select_between(&self, a: usize, b: usize, lanes: Option<Vec<u64>>) {
        self.with(|s| {
            if let Some(first) = lanes.as_ref().and_then(|l| l.first()) {
                s.now.focus = *first;
            }
            s.select_between(a, b, lanes);
        });
    }
    pub fn select_phrase(&self, track: u64, frame: usize) {
        self.with(|s| {
            if let Some(phrase) = s.now.mix.phrase(track, frame) {
                s.now.focus = track;
                s.select(Some(phrase), Some(vec![track]));
            }
        });
    }
    /// Picks a clip; `adds` puts it with those picked already, or takes it out again.
    pub fn choose(&self, clip: u64, adds: bool) {
        self.with(|s| {
            let mut chosen = if adds { s.now.chosen.clone() } else { BTreeSet::new() };
            if !(chosen.remove(&clip)) {
                chosen.insert(clip);
            }
            s.now.pick(chosen);
            if let Some((track, _)) = s.now.mix.clip(clip) {
                s.now.focus = track.id;
            }
        });
    }
    pub fn focus(&self, track: u64) {
        if self.look(|s| s.now.focus != track) {
            self.with(|s| s.now.focus = track);
        }
    }
    pub fn scroll(&self, frames: isize) {
        self.with(|s| s.show(s.visible.start as isize + frames, s.visible.len()));
    }
    pub fn zoom(&self, factor: f64, around: usize) {
        self.with(|s| s.zoom(factor, around));
    }

    /// Begins something that changes with every move of the pointer, and is one step to undo.
    pub fn grab(&self) {
        // While recording on top, what is shown isn't the sound itself, and goes when the take ends.
        self.with(|s| if s.phase != Phase::Recording { s.before = Some(s.now.clone()) });
    }
    pub fn holds(&self) -> bool {
        self.look(|s| s.before.is_some())
    }
    /// Shows how it would be. `make` starts from how it was when grabbed, so that nothing on the way is damaged.
    pub fn drag(&self, make: impl FnOnce(&mut Moment)) {
        self.with(|s| {
            let Some(mut moment) = s.before.clone() else { return };
            moment.playhead = s.now.playhead;
            make(&mut moment);
            s.now = moment;
            if let Some(player) = &s.player {
                player.change(Arc::new(s.now.mix.clone()));
            }
        });
    }
    /// Carries the clips that are picked, or copies of them. Below the last track they get a new one. Returns the place
    /// they snapped to.
    pub fn drag_clips(&self, by: isize, lanes: isize, copies: bool, reach: usize) -> Option<usize> {
        let mut mark = None;
        let snaps = self.look(|s| s.snaps);
        self.drag(|m| {
            let Some(span) = m.mix.span(&m.chosen) else { return };
            let mut by = by.max(-(span.start as isize));
            if snaps {
                let marks = m.marks(if copies { &NO_CLIPS } else { &m.chosen });
                let edges = [span.start.saturating_add_signed(by), span.end.saturating_add_signed(by)];
                if let Some((more, place)) = snap(&edges, &marks, reach) {
                    by += more;
                    mark = Some(place);
                }
            }
            let last = m.mix.tracks.iter().rposition(|t| t.clips().iter().any(|c| m.chosen.contains(&c.id))).unwrap_or(0);
            if last as isize + lanes >= m.mix.tracks.len() as isize {
                m.mix.add_track(None);
            }
            if copies {
                m.chosen = m.mix.move_copies(&m.chosen, by, lanes);
            } else {
                m.mix.move_clips(&m.chosen, by, lanes);
            }
            let chosen = m.chosen.clone();
            m.pick(chosen);
        });
        mark
    }
    /// Pulls an end of a clip to `to`. Returns the place it snapped to.
    pub fn drag_edge(&self, clip: u64, edge: Edge, to: usize, reach: usize) -> Option<usize> {
        let mut mark = None;
        let snaps = self.look(|s| s.snaps);
        self.drag(|m| {
            let found = if snaps { snap(&[to], &m.marks(&[clip].into()), reach) } else { None };
            mark = found.map(|(_, place)| place);
            m.mix.trim(clip, edge, mark.unwrap_or(to));
        });
        mark
    }
    pub fn drag_fade(&self, clip: u64, edge: Edge, length: usize) {
        self.drag(|m| m.mix.fade(clip, edge, length));
    }
    /// `frame`, or an edge of a clip or the playhead when that's within `reach`.
    pub fn snapped(&self, frame: usize, reach: usize) -> usize {
        self.look(|s| {
            let found = if s.snaps { snap(&[frame], &s.now.marks(&NO_CLIPS), reach) } else { None };
            found.map_or(frame, |(_, place)| place)
        })
    }

    pub fn release(&'static self) {
        let is_other_length = self.with(|s| {
            let Some(before) = s.before.take() else { return false };
            if before.mix == s.now.mix {
                return false;
            }
            let (old, was_all) = (before.mix.count(), s.visible == (0..before.mix.count().max(CLOSEST)));
            s.done.push(before);
            s.undone.clear();
            s.now.tidy();
            if was_all {
                s.show(0, s.count());
            }
            old != s.count()
        });
        if is_other_length {
            self.go_on();
        }
    }
    pub fn give_up(&self) {
        self.with(|s| {
            if let Some(before) = s.before.take() {
                s.now = Moment { playhead: s.now.playhead, ..before };
                if let Some(player) = &s.player {
                    player.change(Arc::new(s.now.mix.clone()));
                }
            }
        });
    }

    // Tracks

    /// Changes how a track sounds, without interrupting what is playing.
    fn change_track(&'static self, track: u64, make: impl FnOnce(&mut Track)) {
        if self.look(|s| s.phase == Phase::Recording) {
            return;
        }
        let is_dragged = self.holds();
        if !is_dragged {
            self.grab();
        }
        self.drag(|m| {
            m.focus = track;
            if let Some(track) = m.mix.track_mut(track) {
                make(track);
            }
        });
        if !is_dragged {
            self.release();
        }
    }
    pub fn mute(&'static self, track: u64) {
        self.change_track(track, |t| t.is_muted = !t.is_muted);
    }
    pub fn solo(&'static self, track: u64) {
        self.change_track(track, |t| t.is_solo = !t.is_solo);
    }
    /// While a slider is held, `grab` comes before and `release` after.
    pub fn set_gain(&'static self, track: u64, gain: f32) {
        self.change_track(track, |t| t.gain = gain);
    }
    pub fn set_pan(&'static self, track: u64, pan: f32) {
        self.change_track(track, |t| t.pan = pan);
    }
    pub fn ask_to_rename_track(&'static self, track: u64) {
        let Some(name) = self.look(|s| track_name(&s.now.mix, track)) else { return };
        Question::field(t("Name this track"), name).ask(move |answer| {
            if answer.button == 0 {
                self.change_track(track, |t| t.name = answer.text.trim().into());
            }
        });
    }
    pub fn delete_track(&'static self, track: u64) {
        self.change(|m| {
            if m.mix.tracks.len() > 1
                && let Some(place) = m.mix.index(track)
            {
                m.mix.tracks.remove(place);
                m.focus = m.mix.tracks[place.min(m.mix.tracks.len() - 1)].id;
            }
        });
    }
    pub fn duplicate_track(&'static self, track: u64) {
        self.change(|m| {
            if let Some(place) = m.mix.index(track) {
                let twin = m.mix.tracks[place].copied();
                m.focus = twin.id;
                m.mix.tracks.insert(place + 1, twin);
            }
        });
    }
    pub fn move_track(&'static self, track: u64, by: isize) {
        self.change(|m| {
            if let Some(place) = m.mix.index(track) {
                let last = m.mix.tracks.len() - 1;
                let moved = m.mix.tracks.remove(place);
                m.mix.tracks.insert(place.saturating_add_signed(by).min(last), moved);
            }
        });
    }

    // Editing

    fn change(&'static self, make: impl FnOnce(&mut Moment)) {
        let goes_on = self.with(|s| {
            let was_playing = s.stop();
            let mut new = s.now.clone();
            make(&mut new);
            if new.mix != s.now.mix {
                s.done.push(s.now.clone());
                s.undone.clear();
                s.set(new);
            }
            was_playing
        });
        if goes_on {
            self.play();
        }
    }

    /// A stretch of time closes up; clips leave their place empty. Or the `other` way round.
    fn remove(&'static self, other: bool) {
        self.change(|m| match m.selection.take() {
            Some(range) => {
                m.mix.remove(&m.lanes, range.clone(), !other);
                m.playhead = range.start;
            }
            None => {
                m.playhead = m.mix.span(&m.chosen).map_or(m.playhead, |s| s.start);
                m.mix.remove_clips(&m.chosen, other);
                m.chosen.clear();
            }
        });
    }
    fn copy(&'static self) {
        let length = self.with(|s| {
            let cutting = match &s.now.selection {
                Some(range) => s.now.mix.copy(&s.now.lanes, range.clone()),
                None => s.now.mix.copy_clips(&s.now.chosen),
            };
            let length = cutting.length;
            s.clipboard = Some(cutting);
            length
        });
        self.say(tf("Copied %@", &[&clock(length, 1)]));
    }

    /// Puts new sound in and picks it, ready to be heard.
    /// `lanes` are the tracks it was meant for from the start, whatever was picked since.
    fn put(&'static self, cutting: &Cutting, spot: &Spot, at: usize, replaces: Option<Range<usize>>, lanes: Option<&[u64]>) {
        self.pause();
        self.change(|m| {
            let replaces = match lanes {
                Some(lanes) => aim(m, lanes, replaces),
                None => replaces,
            };
            match spot {
                Spot::Here => put_in(m, cutting, replaces, at),
                Spot::End => {
                    let end = m.mix.track(m.focus).map_or(0, Track::end);
                    put_in(m, cutting, None, end);
                }
                Spot::NewTrack => {
                    m.focus = m.mix.add_track(None);
                    put_in(m, cutting, None, at);
                }
            }
        });
    }

    fn fade(&'static self, edge: Edge) {
        self.change(|m| {
            if let Some(range) = &m.selection {
                return m.mix.ramp(&m.lanes, range, edge == Edge::Start);
            }
            let ids = if m.chosen.is_empty() {
                // The start or end of the track: what a fade is mostly wanted for.
                let clips = m.mix.track(m.focus).map_or(&[][..], Track::clips);
                let clip = if edge == Edge::Start { clips.first() } else { clips.last() };
                clip.map(|c| c.id).into_iter().collect()
            } else {
                m.chosen.clone()
            };
            for id in ids {
                let Some((_, clip)) = m.mix.clip(id) else { continue };
                // A second time takes it away.
                let is_faded = if edge == Edge::Start { clip.fade_in } else { clip.fade_out } > 0;
                let length = if is_faded { 0 } else { FADE.min(clip.len() / 2) };
                m.mix.fade(id, edge, length);
            }
        });
    }

    fn amplify(&'static self, gain: f32) {
        if (gain - 1.0).abs() <= 0.01 {
            return self.say(t("The volume is right already"));
        }
        self.change(|m| match &m.selection {
            Some(range) => m.mix.amplify(&m.lanes, range, gain),
            None => {
                let meant = m.meant();
                m.mix.change_clips(&meant, |c: &mut Clip| c.gain *= gain);
            }
        });
        self.say(decibels(gain));
    }

    fn shorten_pauses(&'static self) {
        let old = self.look(|s| s.now.clone());
        go(move || {
            let mut new = old.clone();
            let range = old.selection.clone().or_else(|| old.mix.span(&old.chosen)).unwrap_or(0..old.mix.count());
            let saved = new.mix.shorten_pauses(&old.tracks(), &range);
            // Something else may have been changed meanwhile.
            if self.look(|s| s.now.mix != old.mix) {
                return;
            }
            if saved == 0 {
                return self.say(t("No long pauses here"));
            }
            self.change(|m| {
                m.mix = new.mix;
                m.selection = m.selection.take().map(|s| s.start..s.end.saturating_sub(saved).max(s.start));
            });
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

    /// Records over the selection, or adds at the playhead or the end, or on top of the rest while that plays.
    pub fn record(&'static self, spot: Spot) {
        if trial::microphone().is_none() && !app().look(|v| v.can_hear) {
            return crate::sys::on_main(crate::sys::ask_to_hear);
        }
        if app().dictation.busy_with().is_some() {
            return;
        }
        self.pause();
        let attempt = self.with(|s| {
            if !matches!(s.phase, Phase::Empty | Phase::Ready) {
                return None;
            }
            s.attempts += 1;
            s.is_unwanted = false;
            // A drag that was going on ends where it is.
            s.before = None;
            s.take = (s.phase == Phase::Ready).then(|| {
                let replaced = s.now.selection.clone().filter(|_| spot == Spot::Here);
                let at = match (&spot, &replaced) {
                    (Spot::End, _) => s.now.mix.track(s.now.focus).map_or(0, Track::end),
                    (_, Some(range)) => range.start,
                    _ => s.now.playhead,
                };
                if spot == Spot::NewTrack {
                    // Only for show: the real one is made when there is something to put on it.
                    s.underneath = Some(s.now.clone());
                    s.now.focus = s.now.mix.add_track(None);
                    s.select(None, None);
                }
                let lanes = if replaced.is_some() { s.now.tracks() } else { vec![s.now.focus] };
                Take { spot, track: lanes[0], lanes, at, replaces: replaced.map_or(0, |r| r.len()), lead: 0 }
            });
            (s.phase, s.recorded) = (Phase::Recording, 0.0);
            s.levels.clear();
            Some(s.attempts)
        });
        let Some(attempt) = attempt else { return };
        go(move || {
            let microphone = app().prefer(|p| p.microphone.clone());
            let name = format!("{} {}", t("Recording"), stamp());
            match SoundRecording::start(&self.folder, &name, microphone.as_deref()) {
                Ok(recording) => {
                    // It may have been cancelled while the microphone was being opened.
                    let unwanted = self.with(|s| {
                        if s.attempts != attempt || s.phase != Phase::Recording {
                            return Some(recording);
                        }
                        // Ended already, before a word could be heard.
                        if s.is_unwanted {
                            s.end_take();
                            return Some(recording);
                        }
                        s.recording = Some(recording);
                        None
                    });
                    match unwanted {
                        None => {
                            self.play_along();
                            self.watch_level();
                        }
                        Some(recording) => {
                            let path = recording.path.clone();
                            drop(recording);
                            let _ = fs::remove_file(path);
                        }
                    }
                }
                Err(error) => {
                    let is_own = self.with(|s| {
                        let is_own = s.attempts == attempt && s.phase == Phase::Recording;
                        if is_own {
                            s.end_take();
                        }
                        is_own
                    });
                    if is_own {
                        app().alert(error);
                    }
                }
            }
        });
    }

    /// Plays the other tracks while recording on top of them.
    fn play_along(&'static self) {
        let tune = self.with(|s| {
            let take = s.take.as_ref().filter(|t| t.spot == Spot::NewTrack && t.at < s.count())?;
            let (mix, start, range) = (Arc::new(s.now.mix.clone()), take.at, 0..s.count());
            s.plays += 1;
            Some((Tune { mix, start, range, loops: false, speed: 1.0 }, s.plays))
        });
        let Some((tune, run)) = tune else { return };
        if let Ok(player) = Player::play(tune, move |ended| self.ended(run, ended)) {
            self.with(|s| {
                if s.plays == run && s.phase == Phase::Recording {
                    let recorded = s.recording.as_ref().map_or(0.0, SoundRecording::seconds);
                    if let Some(take) = &mut s.take {
                        take.lead = (recorded * RATE as f64) as usize;
                    }
                    s.player = Some(player);
                }
            });
        }
    }

    fn watch_level(&'static self) {
        loop {
            if self.look(|s| s.recording.as_ref().is_some_and(SoundRecording::is_broken)) {
                app().alert(t("The recording stopped: the microphone or the disk is gone. What was recorded until then is kept."));
                return self.finish_recording();
            }
            let goes_on = self.with(|s| {
                let Some(recording) = &s.recording else { return false };
                let level = ((recording.decibels() + 60.0) / 55.0).clamp(0.0, 1.0);
                s.recorded = recording.seconds();
                s.levels.push(level);
                true
            });
            if !goes_on {
                return;
            }
            self.follow();
            sleep(Duration::from_millis(50));
        }
    }

    pub fn finish_recording(&'static self) {
        if let Some(recording) = self.take_recording() {
            go(move || self.place(recording));
        }
    }

    /// Whoever gets the recording has to `place` it.
    fn take_recording(&self) -> Option<SoundRecording> {
        self.with(|s| {
            let recording = s.recording.take();
            s.is_placing |= recording.is_some();
            s.is_unwanted = recording.is_none() && s.phase == Phase::Recording && !s.is_placing;
            recording
        })
    }

    /// Ends a recording and puts it where it was to go.
    fn place(&'static self, mut recording: SoundRecording) {
        if let Err(error) = recording.finish() {
            app().alert(tf("The recording couldn’t be saved: %@", &[&error]));
        }
        self.find_recordings();
        let take = self.with(Sound::end_take);
        if recording.seconds() > 0.0 {
            if let Some(take) = take {
                let _turn = self.adding.lock();
                if let Some(sound) = self.load(&recording.path, true) {
                    let replaces = (take.replaces > 0).then(|| take.at..take.at + take.replaces);
                    let cutting = Cutting::new(sound, &stem(&recording.path)).without_lead(take.lead);
                    self.put(&cutting, &take.spot, take.at, replaces, Some(&take.lanes));
                }
            } else {
                self.read_new(recording.path.clone(), false);
            }
        }
        self.with(|s| s.is_placing = false);
    }

    /// Leaves everything as it was. The failed take goes to the Trash.
    pub fn cancel_recording(&'static self) {
        let recording = self.with(|s| {
            // Too late once it's being put in its place.
            if s.is_placing || s.phase != Phase::Recording {
                return None;
            }
            s.end_take();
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
        // The list may not know of every file.
        let is_own = || matches!((fs::canonicalize(&target), fs::canonicalize(&recording.path)), (Ok(a), Ok(b)) if a == b);
        if fs::symlink_metadata(&target).is_ok() && !is_own() {
            return app().alert(tf("There’s already a recording called “%@”.", &[&name]));
        }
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

    /// Asks as what and where to, then saves the selection, or everything without one or if `whole`.
    /// Returns whether it was saved.
    pub fn export(&self, whole: bool) -> bool {
        let (name, is_part) = self.look(|s| (s.name.clone(), !whole && s.now.selection.is_some()));
        let formats = Format::available();
        let mut buttons: Vec<_> = formats.iter().map(|f| Button::row(f.extension().to_uppercase(), about(*f))).collect();
        buttons.push(Button::cancel());
        let text = if is_part { t("Only the selection is exported.") } else { String::new() };
        let Some(format) = formats.get(Question::new(t("Export as"), text, buttons).wait().button).copied() else { return false };
        let name = format!("{}.{}", tf("%@ edited", &[&name]), format.extension());
        dialogs::save(&name).is_some_and(|path| self.export_to(&path, format, whole))
    }

    pub fn export_to(&self, path: &Path, format: Format, whole: bool) -> bool {
        let (mix, target, is_all) = self.with(|s| {
            s.exporting = Some(0.0);
            (s.now.mix.clone(), if whole { 0..s.count() } else { s.target() }, whole || s.now.selection.is_none())
        });
        let mut part = mix.clone();
        part.crop(target);
        let result = writer::write(&part, path, format, &Cancel::default(), &mut |share| {
            let share = (share * 50.0).floor() / 50.0;
            if self.look(|s| s.exporting.is_some_and(|old| old < share)) {
                self.with(|s| s.exporting = Some(share));
            }
        });
        self.with(|s| {
            s.exporting = None;
            if is_all && result.is_ok() {
                s.saved = mix;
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
            let is_whole = s.now.selection.is_none() && s.now.mix == s.opened;
            let mut part = s.now.mix.clone();
            part.crop(s.target());
            (s.original.clone().filter(|_| is_whole), part, s.name.clone())
        });
        go(move || {
            if let Some(original) = original {
                app().files.add(vec![original], false);
                return app().show(Some(Place::Files));
            }
            let folder = std::env::temp_dir().join(format!("outloud-text-{}", Uuid::new_v4()));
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

impl Sound {
    /// Back from recording to how things were. Returns where the take was to go.
    fn end_take(&mut self) -> Option<Take> {
        self.plays += 1;
        self.player = None;
        if let Some(before) = self.underneath.take() {
            self.now = before;
        }
        self.phase = if self.take.is_none() { Phase::Empty } else { Phase::Ready };
        self.take.take()
    }
}

/// Picks tracks again that were picked when a recording began. Nothing is replaced if they are gone.
fn aim(m: &mut Moment, lanes: &[u64], replaces: Option<Range<usize>>) -> Option<Range<usize>> {
    let lanes: Vec<u64> = lanes.iter().copied().filter(|l| m.mix.index(*l).is_some()).collect();
    let first = lanes.first()?;
    m.focus = *first;
    m.chosen.clear();
    m.selection = replaces.clone();
    m.lanes = lanes;
    replaces
}

/// Puts a cutting on the focused track, in place of `replaced` or at `at`, and picks it.
fn put_in(m: &mut Moment, cutting: &Cutting, replaced: Option<Range<usize>>, at: usize) {
    if let Some(range) = &replaced {
        let lanes = m.tracks();
        m.focus = lanes.first().copied().unwrap_or(m.focus);
        m.mix.remove(&lanes, range.clone(), true);
    }
    let at = replaced.map_or(at, |r| r.start);
    let new = m.mix.insert(m.focus, at, cutting);
    m.pick(new);
    m.playhead = at;
}

/// What a track is called: by the user, or else by its place.
pub fn track_name(mix: &Mix, track: u64) -> Option<String> {
    let place = mix.index(track)?;
    let name = &mix.tracks[place].name;
    Some(if name.is_empty() { tf("Track %@", &[&(place + 1)]) } else { name.clone() })
}

/// A change of volume, as text.
pub fn decibels(gain: f32) -> String {
    let decibels = 20.0 * gain.max(1e-4).log10();
    let sign = if decibels > 0.04 { "+" } else if decibels < -0.04 { "−" } else { "" };
    format!("{sign}{} {}", decimal(f64::from(decibels.abs()), 1), t("dB"))
}

fn about(format: Format) -> String {
    t(match format {
        Format::M4a => "Small, plays everywhere",
        Format::Wav => "Exact, large",
        Format::Flac => "Exact, half the size",
        Format::Mp3 => "Small, for older devices",
    })
}

/// A crash in the first moments of a recording leaves a header that says there is no sound.
fn mend_recordings(folder: &Path) {
    for file in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = file.path();
        if path.extension().is_some_and(|e| e == "wav") && wav_seconds(&path).is_ok_and(|s| s == 0.0) {
            let _ = writer::mend(&path);
        }
    }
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
    fn a_take_goes_where_it_was_meant_to() {
        let sound = |count: usize| SoundEdit::new(Arc::new(outloud_core::SoundSource::from_samples(vec![0.1; count * 2])));
        let mut m = Moment { mix: Mix::new(sound(3000), "a"), ..Default::default() };
        let first = m.mix.tracks[0].id;
        let second = m.mix.add_track(None);
        m.mix.insert(second, 0, &Cutting::new(sound(3000), "b"));
        // Something else was picked meanwhile.
        (m.focus, m.selection, m.lanes) = (first, Some(0..10), vec![first]);
        let replaces = aim(&mut m, &[second], Some(1000..2000));
        put_in(&mut m, &Cutting::new(sound(500), "take"), replaces, 1000);
        assert_eq!((m.mix.tracks[0].end(), m.mix.tracks[1].end()), (3000, 2500));
        assert_eq!(aim(&mut m, &[99], Some(0..10)), None);
    }

    #[test]
    fn knows_a_given_name_from_a_time() {
        assert!(!recording("Recording 2026-12-27 01.02.03").is_named());
        assert!(recording("Interview").is_named());
        assert!(recording("Interview 2026").is_named());
    }

    #[test]
    fn what_is_put_in_is_picked_and_undoing_forgets_it() {
        let sound = |count: usize| SoundEdit::new(Arc::new(SoundSource::from_samples(vec![0.5; count * 2])));
        let mix = Mix::new(sound(5000), "a");
        let mut m = Moment { focus: mix.tracks[0].id, mix, selection: Some(1000..2000), ..Default::default() };
        m.lanes = vec![m.focus];
        let before = m.clone();
        put_in(&mut m, &Cutting::new(sound(3000), "b"), Some(1000..2000), 9);
        assert_eq!((m.mix.count(), m.selection.clone(), m.playhead), (7000, None, 1000));
        assert_eq!(m.mix.span(&m.chosen), Some(1000..4000));
        assert_eq!(m.tracks(), [m.focus]);
        m.mix = before.mix;
        m.tidy();
        assert!(m.chosen.is_empty());
        m.selection = Some(4000..9000);
        m.tidy();
        assert_eq!(m.selection, Some(4000..5000));
    }

    #[test]
    fn volumes_read_well() {
        assert_eq!(decibels(1.0).split(' ').next(), Some(decimal(0.0, 1).as_str()));
        assert!(decibels(2.0).starts_with('+') && decibels(0.5).starts_with('−'));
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
