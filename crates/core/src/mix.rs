//! Several sounds on top of each other: tracks, and clips on them that can be moved, cut and pulled longer again.
//!
//! A clip shows part of a `SoundEdit` that stays whole behind it, so cutting a clip loses nothing. Clips on a track never
//! overlap: what is put on top of another cuts it short.

use crate::{Loudness, SoundEdit, sound_edit::gain_to_normalise};
use std::{
    collections::BTreeSet,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
};

/// Where a cut makes sound begin or end mid-wave, volume dips for 3 ms: otherwise it clicks.
const EDGE: usize = 144;
/// Clips can't be made shorter than 10 ms: there would be nothing left to grab.
pub const SHORTEST: usize = 480;

/// Names tracks and clips for as long as the app runs.
fn fresh() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Relaxed) + 1
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub id: u64,
    pub name: Arc<str>,
    /// Where it starts on the track.
    pub at: usize,
    pub gain: f32,
    /// How long it takes to rise from silence, and to sink into it.
    pub fade_in: usize,
    pub fade_out: usize,
    whole: Arc<SoundEdit>,
    shown: Range<usize>,
}

impl PartialEq for Clip {
    fn eq(&self, other: &Self) -> bool {
        (self.id, &self.name, self.at, self.gain) == (other.id, &other.name, other.at, other.gain)
            && (self.fade_in, self.fade_out, &self.shown) == (other.fade_in, other.fade_out, &other.shown)
            && (Arc::ptr_eq(&self.whole, &other.whole) || self.whole == other.whole)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Start,
    End,
}

impl Clip {
    pub fn new(sound: SoundEdit, name: &str) -> Self {
        let shown = 0..sound.count();
        Self { id: fresh(), name: name.into(), at: 0, gain: 1.0, fade_in: 0, fade_out: 0, whole: Arc::new(sound), shown }
    }

    pub fn len(&self) -> usize {
        self.shown.len()
    }
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }
    pub fn end(&self) -> usize {
        self.at + self.len()
    }
    /// Where it lies on the track.
    pub fn place(&self) -> Range<usize> {
        self.at..self.end()
    }
    /// How far its ends could be pulled out, over sound that was cut away.
    pub fn hidden(&self) -> (usize, usize) {
        (self.shown.start, self.whole.count() - self.shown.end)
    }

    /// Volume at a frame of the clip.
    pub fn volume(&self, frame: usize) -> f32 {
        let mut volume = self.gain;
        if frame < self.fade_in {
            volume *= frame as f32 / self.fade_in as f32;
        }
        let left = self.len().saturating_sub(frame);
        if left < self.fade_out {
            volume *= left as f32 / self.fade_out as f32;
        }
        volume
    }

    /// The part of it in `range`, which counts from its start.
    fn slice(&self, range: Range<usize>) -> Clip {
        let is_cut = |from: usize, to: usize| [range.start, range.end].iter().any(|cut| from < *cut && *cut < to);
        // A fade that's cut in two goes on as volume of the sound itself, as each half has only part of it.
        let (rise, fall) = (is_cut(0, self.fade_in), is_cut(self.len() - self.fade_out, self.len()));
        let mut whole = self.whole.clone();
        if rise {
            whole = Arc::new(whole.ramping(self.shown.start..self.shown.start + self.fade_in, 0.0, 1.0));
        }
        if fall {
            whole = Arc::new(whole.ramping(self.shown.end - self.fade_out..self.shown.end, 1.0, 0.0));
        }
        Clip {
            id: fresh(),
            name: self.name.clone(),
            at: self.at + range.start,
            gain: self.gain,
            fade_in: if rise || range.start > 0 { 0 } else { self.fade_in },
            fade_out: if fall || range.end < self.len() { 0 } else { self.fade_out },
            whole,
            shown: self.shown.start + range.start..self.shown.start + range.end,
        }
    }

    /// The sound in `range` of the clip as it's heard, but for the panning of its track.
    fn sound(&self, range: Range<usize>) -> SoundEdit {
        let mut sound = self.whole.copy(self.shown.start + range.start..self.shown.start + range.end).amplifying(0..range.len(), self.gain);
        let rise = range.start..self.fade_in.clamp(range.start, range.end);
        if !rise.is_empty() {
            let at = |frame: usize| frame as f32 / self.fade_in as f32;
            sound = sound.ramping(0..rise.len(), at(rise.start), at(rise.end));
        }
        let fall = (self.len() - self.fade_out).clamp(range.start, range.end)..range.end;
        if !fall.is_empty() {
            let at = |frame: usize| (self.len() - frame) as f32 / self.fade_out as f32;
            sound = sound.ramping(fall.start - range.start..range.len(), at(fall.start), at(fall.end));
        }
        sound
    }

    pub fn loudness(&self, range: Range<usize>) -> Loudness {
        let found = self.whole.loudness(self.shown.start + range.start..self.shown.start + range.end);
        let (from, to) = (self.volume(range.start), self.volume(range.end.max(1) - 1));
        Loudness { peak: found.peak * from.max(to), power: found.power * (from * from + to * to) / 2.0 }
    }

    /// Whether it goes on where `last` ends, as after a cut nothing was done to.
    fn follows(&self, last: &Clip) -> bool {
        last.end() == self.at
            && last.shown.end == self.shown.start
            && Arc::ptr_eq(&last.whole, &self.whole)
            && (last.gain, last.fade_out, self.fade_in) == (self.gain, 0, 0)
    }

    /// Writes stereo from a frame of the clip on over `out`, which mustn't reach past its end.
    pub fn render(&self, from: usize, out: &mut [f32]) {
        self.render_between(from, out, false, false);
    }

    fn render_between(&self, from: usize, out: &mut [f32], joins_last: bool, joins_next: bool) {
        self.whole.render(self.shown.start + from, out);
        let length = self.len();
        let edge = EDGE.min(length / 2);
        let dips_in = self.shown.start > 0 && !joins_last;
        let dips_out = self.shown.end < self.whole.count() && !joins_next;
        for (n, frame) in out.chunks_exact_mut(2).enumerate() {
            let place = from + n;
            let mut volume = self.volume(place);
            if dips_in && place < edge {
                volume *= place as f32 / edge as f32;
            }
            if dips_out && place + edge >= length {
                volume *= (length - 1 - place) as f32 / edge as f32;
            }
            frame[0] *= volume;
            frame[1] *= volume;
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub id: u64,
    /// Empty until the user gives it one.
    pub name: String,
    pub gain: f32,
    /// −1 is left, 1 is right.
    pub pan: f32,
    pub is_muted: bool,
    /// While any track is solo, only those are heard.
    pub is_solo: bool,
    /// In order, never overlapping.
    clips: Vec<Clip>,
}

impl Default for Track {
    fn default() -> Self {
        Self { id: fresh(), name: String::new(), gain: 1.0, pan: 0.0, is_muted: false, is_solo: false, clips: vec![] }
    }
}

impl Track {
    pub fn clips(&self) -> &[Clip] {
        &self.clips
    }
    pub fn end(&self) -> usize {
        self.clips.last().map_or(0, Clip::end)
    }
    pub fn clip_at(&self, frame: usize) -> Option<&Clip> {
        self.clips.iter().find(|c| c.place().contains(&frame))
    }
    /// A twin with names of its own.
    pub fn copied(&self) -> Track {
        let clips = self.clips.iter().map(|c| Clip { id: fresh(), ..c.clone() }).collect();
        Track { id: fresh(), clips, ..self.clone() }
    }

    fn cut(&mut self, at: usize) {
        if let Some(i) = self.clips.iter().position(|c| c.at < at && at < c.end()) {
            let clip = &self.clips[i];
            let place = at - clip.at;
            let halves = [clip.slice(0..place), clip.slice(place..clip.len())];
            self.clips.splice(i..=i, halves);
        }
    }
    /// Takes out what lies in `range`, leaving a gap.
    fn lift(&mut self, range: &Range<usize>) -> Vec<Clip> {
        if range.is_empty() {
            return vec![];
        }
        self.cut(range.start);
        self.cut(range.end);
        self.clips.extract_if(.., |c| c.at >= range.start && c.at < range.end).collect()
    }
    fn shift(&mut self, from: usize, by: isize) {
        self.clips.iter_mut().filter(|c| c.at >= from).for_each(|c| c.at = c.at.saturating_add_signed(by));
    }
    /// Puts a clip where it says, over whatever is there.
    fn put(&mut self, clip: Clip) {
        if clip.is_empty() {
            return;
        }
        self.lift(&clip.place());
        let i = self.clips.partition_point(|c| c.at < clip.at);
        self.clips.insert(i, clip);
    }
    /// Puts clips in at `at`, moving what comes after only as far as needed.
    fn insert(&mut self, at: usize, clips: Vec<Clip>, length: usize) {
        self.cut(at);
        if let Some(next) = self.clips.iter().find(|c| c.at >= at).map(|c| c.at) {
            self.shift(at, (at + length).saturating_sub(next) as isize);
        }
        for clip in clips {
            self.put(Clip { at: at + clip.at, id: fresh(), ..clip });
        }
    }
}

/// Clips taken from one track or more, to be put in somewhere else.
#[derive(Clone, Debug, Default)]
pub struct Cutting {
    /// For each track from the top one, clips whose places count from the start of the cutting.
    tracks: Vec<Vec<Clip>>,
    pub length: usize,
}

impl Cutting {
    pub fn new(sound: SoundEdit, name: &str) -> Self {
        let length = sound.count();
        Self { tracks: vec![vec![Clip::new(sound, name)]], length }
    }
    /// Without the first frames, which can be pulled out again.
    pub fn without_lead(mut self, frames: usize) -> Self {
        if let Some(clip) = self.tracks.first_mut().and_then(|t| t.first_mut())
            && frames + SHORTEST < clip.len()
        {
            clip.shown.start += frames;
            self.length -= frames;
        }
        self
    }
}

/// The whole arrangement. Changing it copies only short lists, never sound: undoing means keeping the old value.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mix {
    pub tracks: Vec<Track>,
}

impl Mix {
    pub fn new(sound: SoundEdit, name: &str) -> Self {
        let mut track = Track::default();
        track.put(Clip::new(sound, name));
        Self { tracks: vec![track] }
    }

    /// Length in frames.
    pub fn count(&self) -> usize {
        self.tracks.iter().map(Track::end).max().unwrap_or(0)
    }
    pub fn is_audible(&self, track: &Track) -> bool {
        !track.is_muted && (track.is_solo || self.tracks.iter().all(|t| !t.is_solo))
    }
    fn audible(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| self.is_audible(t))
    }
    pub fn is_mono(&self) -> bool {
        self.audible().all(|t| t.clips.is_empty() || t.pan == 0.0 && t.clips.iter().all(|c| c.whole.is_mono()))
    }

    pub fn index(&self, track: u64) -> Option<usize> {
        self.tracks.iter().position(|t| t.id == track)
    }
    pub fn track(&self, id: u64) -> Option<&Track> {
        self.tracks.iter().find(|t| t.id == id)
    }
    pub fn track_mut(&mut self, id: u64) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.id == id)
    }
    pub fn clips(&self) -> impl Iterator<Item = &Clip> {
        self.tracks.iter().flat_map(|t| &t.clips)
    }
    /// A clip and the track it's on.
    pub fn clip(&self, id: u64) -> Option<(&Track, &Clip)> {
        self.tracks.iter().find_map(|t| Some((t, t.clips.iter().find(|c| c.id == id)?)))
    }
    pub fn change_clips(&mut self, ids: &BTreeSet<u64>, mut change: impl FnMut(&mut Clip)) {
        self.tracks.iter_mut().flat_map(|t| &mut t.clips).filter(|c| ids.contains(&c.id)).for_each(&mut change);
    }
    /// From where the first of these clips starts to where the last ends.
    pub fn span(&self, ids: &BTreeSet<u64>) -> Option<Range<usize>> {
        let of = || self.clips().filter(|c| ids.contains(&c.id));
        Some(of().map(|c| c.at).min()?..of().map(Clip::end).max()?)
    }
    /// Clips on these tracks that touch `range`.
    pub fn touching(&self, tracks: &[u64], range: &Range<usize>) -> BTreeSet<u64> {
        let on = self.tracks.iter().filter(|t| tracks.contains(&t.id)).flat_map(|t| &t.clips);
        on.filter(|c| c.at < range.end && c.end() > range.start).map(|c| c.id).collect()
    }
    fn on(&mut self, tracks: &[u64]) -> impl Iterator<Item = &mut Track> {
        self.tracks.iter_mut().filter(|t| tracks.contains(&t.id))
    }

    // Changing

    /// Cuts clips in two at `at`.
    pub fn split(&mut self, tracks: &[u64], at: usize) {
        self.on(tracks).for_each(|t| t.cut(at));
    }
    /// Takes out what lies in `range`. What comes after closes up, or a gap stays.
    pub fn remove(&mut self, tracks: &[u64], range: Range<usize>, closes: bool) {
        for track in self.on(tracks) {
            track.lift(&range);
            if closes {
                track.shift(range.end, -(range.len() as isize));
            }
        }
    }
    pub fn remove_clips(&mut self, ids: &BTreeSet<u64>, closes: bool) {
        for track in &mut self.tracks {
            for gone in track.clips.extract_if(.., |c| ids.contains(&c.id)).collect::<Vec<_>>().into_iter().rev() {
                if closes {
                    track.shift(gone.end(), -(gone.len() as isize));
                }
            }
        }
    }
    /// Keeps only `range`, on all tracks.
    pub fn crop(&mut self, range: Range<usize>) {
        for track in &mut self.tracks {
            track.clips = track.lift(&range);
            track.shift(0, -(range.start as isize));
        }
    }
    pub fn copy(&self, tracks: &[u64], range: Range<usize>) -> Cutting {
        let mut from = self.clone();
        let tracks = from.on(tracks).map(|t| {
            let clips = t.lift(&range).into_iter();
            clips.map(|c| Clip { at: c.at - range.start, ..c }).collect()
        });
        Cutting { tracks: tracks.collect(), length: range.len() }
    }
    pub fn copy_clips(&self, ids: &BTreeSet<u64>) -> Cutting {
        let Some(span) = self.span(ids) else { return Cutting::default() };
        let of = |t: &Track| t.clips.iter().filter(|c| ids.contains(&c.id)).map(|c| Clip { at: c.at - span.start, ..c.clone() }).collect();
        let mut tracks: Vec<Vec<Clip>> = self.tracks.iter().map(of).collect();
        let first = tracks.iter().position(|t| !t.is_empty()).unwrap_or(0);
        tracks.drain(..first);
        while tracks.last().is_some_and(Vec::is_empty) {
            tracks.pop();
        }
        Cutting { tracks, length: span.len() }
    }
    /// Puts a cutting in, from `track` downwards, making tracks when they run out. Returns its clips.
    pub fn insert(&mut self, track: u64, at: usize, cutting: &Cutting) -> BTreeSet<u64> {
        let first = self.index(track).unwrap_or(self.tracks.len());
        let before: BTreeSet<u64> = self.clips().map(|c| c.id).collect();
        let mut cut = vec![];
        for (i, clips) in cutting.tracks.iter().enumerate() {
            if first + i >= self.tracks.len() {
                self.tracks.push(Track::default());
            }
            let track = &mut self.tracks[first + i];
            // Halves of a clip that was cut here are new too, but not what was put in.
            track.cut(at);
            cut.extend(track.clips.iter().map(|c| c.id));
            track.insert(at, clips.clone(), cutting.length);
        }
        self.clips().map(|c| c.id).filter(|id| !before.contains(id) && !cut.contains(id)).collect()
    }
    pub fn add_track(&mut self, below: Option<u64>) -> u64 {
        let track = Track::default();
        let id = track.id;
        let place = below.and_then(|b| self.index(b)).map_or(self.tracks.len(), |i| i + 1);
        self.tracks.insert(place, track);
        id
    }

    /// Moves clips by `by` frames and `lanes` tracks, over whatever is there. They keep their distance to each other, and
    /// go no farther than the start and the outer tracks.
    pub fn move_clips(&mut self, ids: &BTreeSet<u64>, by: isize, lanes: isize) {
        self.carry(ids, by, lanes, false);
    }
    /// Leaves the clips where they are and moves copies of them. Returns the copies.
    pub fn move_copies(&mut self, ids: &BTreeSet<u64>, by: isize, lanes: isize) -> BTreeSet<u64> {
        self.carry(ids, by, lanes, true)
    }
    fn carry(&mut self, ids: &BTreeSet<u64>, by: isize, lanes: isize, copies: bool) -> BTreeSet<u64> {
        let Some(span) = self.span(ids) else { return BTreeSet::new() };
        let by = by.max(-(span.start as isize));
        let used: Vec<usize> = (0..self.tracks.len()).filter(|i| self.tracks[*i].clips.iter().any(|c| ids.contains(&c.id))).collect();
        let (first, last) = (used[0] as isize, used[used.len() - 1] as isize);
        let lanes = lanes.clamp(-first, self.tracks.len() as isize - 1 - last);
        let mut moved = vec![];
        for i in used {
            let clips = &mut self.tracks[i].clips;
            if copies {
                moved.extend(clips.iter().filter(|c| ids.contains(&c.id)).map(|c| (i, Clip { id: fresh(), ..c.clone() })));
            } else {
                moved.extend(clips.extract_if(.., |c| ids.contains(&c.id)).map(|c| (i, c)));
            }
        }
        let names = moved.iter().map(|(_, c)| c.id).collect();
        for (i, mut clip) in moved {
            clip.at = clip.at.saturating_add_signed(by);
            self.tracks[i.saturating_add_signed(lanes)].put(clip);
        }
        names
    }

    /// Moves one end of a clip to `to`: as far as its sound goes, and not over its neighbours.
    pub fn trim(&mut self, id: u64, edge: Edge, to: usize) {
        let Some(track) = self.tracks.iter_mut().find(|t| t.clips.iter().any(|c| c.id == id)) else { return };
        let Some(i) = track.clips.iter().position(|c| c.id == id) else { return };
        let before = if i > 0 { track.clips[i - 1].end() } else { 0 };
        let after = track.clips.get(i + 1).map_or(usize::MAX, |c| c.at);
        let clip = &mut track.clips[i];
        let least = SHORTEST.min(clip.len());
        let (head, tail) = clip.hidden();
        match edge {
            Edge::Start => {
                let to = to.clamp(clip.at.saturating_sub(head).max(before), clip.end() - least);
                clip.shown.start = clip.shown.start + to - clip.at;
                clip.at = to;
            }
            Edge::End => {
                let to = to.clamp(clip.at + least, clip.end().saturating_add(tail).min(after));
                clip.shown.end = clip.shown.start + to - clip.at;
            }
        }
        clip.fade_in = clip.fade_in.min(clip.len());
        clip.fade_out = clip.fade_out.min(clip.len() - clip.fade_in);
    }

    /// Sets how long a clip fades at one end; both fades fit in it.
    pub fn fade(&mut self, id: u64, edge: Edge, length: usize) {
        self.change_clips(&[id].into(), |clip| match edge {
            Edge::Start => clip.fade_in = length.min(clip.len() - clip.fade_out),
            Edge::End => clip.fade_out = length.min(clip.len() - clip.fade_in),
        });
    }

    /// Changes sound in place. `change` gets each whole sound, the part of it that lies in `range`, and how far into
    /// `range` that part starts; its length must stay.
    fn change_sound(&mut self, tracks: &[u64], range: &Range<usize>, change: impl Fn(&SoundEdit, Range<usize>, usize) -> SoundEdit) {
        for clip in self.on(tracks).flat_map(|t| &mut t.clips).filter(|c| c.at < range.end && c.end() > range.start) {
            let (from, to) = (clip.at.max(range.start), clip.end().min(range.end));
            let part = clip.shown.start + from - clip.at..clip.shown.start + to - clip.at;
            clip.whole = Arc::new(change(&clip.whole, part, from - range.start));
        }
    }
    pub fn silence(&mut self, tracks: &[u64], range: &Range<usize>) {
        self.change_sound(tracks, range, |sound, part, _| sound.silencing(part));
    }
    pub fn amplify(&mut self, tracks: &[u64], range: &Range<usize>, gain: f32) {
        self.change_sound(tracks, range, |sound, part, _| sound.amplifying(part, gain));
    }
    pub fn ramp(&mut self, tracks: &[u64], range: &Range<usize>, rises: bool) {
        let length = range.len() as f32;
        self.change_sound(tracks, range, |sound, part, offset| {
            let at = |frame: usize| if rises { frame as f32 / length } else { 1.0 - frame as f32 / length };
            let (from, to) = (at(offset), at(offset + part.len()));
            sound.ramping(part, from, to)
        });
    }

    /// Shortens long pauses inside clips that touch `range`; what comes after closes up. Returns how much went, on the
    /// track that lost most.
    pub fn shorten_pauses(&mut self, tracks: &[u64], range: &Range<usize>) -> usize {
        let mut most = 0;
        for track in self.on(tracks) {
            let mut saved = 0;
            for clip in &mut track.clips {
                let place = clip.place();
                clip.at -= saved;
                let (from, to) = (place.start.max(range.start), place.end.min(range.end));
                if from >= to {
                    continue;
                }
                let part = clip.shown.start + from - place.start..clip.shown.start + to - place.start;
                let short = clip.whole.copy(part.clone()).shortening_pauses();
                let less = part.len() - short.count();
                if less > 0 {
                    clip.whole = Arc::new(clip.whole.replacing(part, &short));
                    clip.shown.end -= less;
                    clip.fade_in = clip.fade_in.min(clip.len());
                    clip.fade_out = clip.fade_out.min(clip.len() - clip.fade_in);
                    saved += less;
                }
            }
            most = most.max(saved);
        }
        most
    }

    /// The gap at `at`, or else the next one after it.
    pub fn gap(&self, track: u64, at: usize) -> Option<Range<usize>> {
        let mut end = 0;
        self.track(track)?.clips.iter().find_map(|clip| {
            let gap = end..clip.at;
            end = clip.end();
            (!gap.is_empty() && gap.end > at).then_some(gap)
        })
    }

    // Listening

    /// Writes interleaved stereo from `start` on over `out`; silent where there is nothing.
    pub fn render(&self, start: usize, out: &mut [f32]) {
        out.fill(0.0);
        let range = start..start + out.len() / 2;
        let mut sound = vec![];
        for track in self.audible() {
            let (left, right) = (track.gain * (1.0 - track.pan).min(1.0), track.gain * (1.0 + track.pan).min(1.0));
            let first = track.clips.partition_point(|c| c.end() <= range.start);
            for (i, clip) in track.clips.iter().enumerate().skip(first).take_while(|(_, c)| c.at < range.end) {
                let (from, to) = (clip.at.max(range.start), clip.end().min(range.end));
                sound.resize((to - from) * 2, 0.0);
                let joins_last = i > 0 && clip.follows(&track.clips[i - 1]);
                let joins_next = track.clips.get(i + 1).is_some_and(|next| next.follows(clip));
                clip.render_between(from - clip.at, &mut sound, joins_last, joins_next);
                let place = (from - range.start) * 2..(to - range.start) * 2;
                for (out, new) in out[place].chunks_exact_mut(2).zip(sound.chunks_exact(2)) {
                    out[0] += new[0] * left;
                    out[1] += new[1] * right;
                }
            }
        }
    }

    // Looking

    /// Roughly, for a picture: exact peaks of several tracks at once would take rendering them.
    pub fn loudness(&self, range: Range<usize>) -> Loudness {
        let mut result = Loudness::default();
        for track in self.audible() {
            let first = track.clips.partition_point(|c| c.end() <= range.start);
            for clip in track.clips[first..].iter().take_while(|c| c.at < range.end) {
                let (from, to) = (clip.at.max(range.start), clip.end().min(range.end));
                let found = clip.loudness(from - clip.at..to - clip.at);
                result.peak = result.peak.max(found.peak * track.gain);
                result.power += found.power * track.gain * track.gain * (to - from) as f32 / range.len() as f32;
            }
        }
        result
    }

    /// What is said without a break around `frame`, no farther than the clip goes.
    pub fn phrase(&self, track: u64, frame: usize) -> Option<Range<usize>> {
        let clip = self.track(track)?.clip_at(frame)?;
        let found = clip.sound(0..clip.len()).phrase(frame - clip.at);
        (!found.is_empty()).then(|| clip.at + found.start..clip.at + found.end)
    }

    /// How much to amplify these tracks in `range` for their speech to have a good volume.
    pub fn gain_to_normalise(&self, tracks: &[u64], range: &Range<usize>) -> f32 {
        self.gain_together(range.clone(), |track, _| tracks.contains(&track.id))
    }
    pub fn gain_to_normalise_clips(&self, ids: &BTreeSet<u64>) -> f32 {
        self.gain_together(self.span(ids).unwrap_or_default(), |_, clip| ids.contains(&clip.id))
    }
    /// Sounds at the same time add up, so they are measured together.
    fn gain_together(&self, range: Range<usize>, is_meant: impl Fn(&Track, &Clip) -> bool) -> f32 {
        let mut mix = self.clone();
        for (track, own) in mix.tracks.iter_mut().zip(&self.tracks) {
            track.clips.retain(|c| is_meant(own, c));
            (track.is_muted, track.is_solo) = (false, false);
        }
        mix.tracks.retain(|t| !t.clips.is_empty());
        // By itself a sound gets a good volume of its own, and the track's fader stays what it is.
        if let [track] = &mut mix.tracks[..] {
            (track.gain, track.pan) = (1.0, 0.0);
        }
        gain_to_normalise(range.len(), |at, out| mix.render(range.start + at, out))
    }

    /// Places worth stopping at: the start, and where clips other than these begin and end.
    pub fn marks(&self, without: &BTreeSet<u64>) -> Vec<usize> {
        let others = self.clips().filter(|c| !without.contains(&c.id));
        [0].into_iter().chain(others.flat_map(|c| [c.at, c.end()])).collect()
    }
}

/// How far to move so that one of `edges` lands on the nearest of `marks`, if any is within `reach`; and that mark.
pub fn snap(edges: &[usize], marks: &[usize], reach: usize) -> Option<(isize, usize)> {
    let pairs = edges.iter().flat_map(|e| marks.iter().map(move |m| (*m as isize - *e as isize, *m)));
    pairs.filter(|(by, _)| by.unsigned_abs() <= reach).min_by_key(|(by, _)| by.unsigned_abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SoundSource;

    const S: usize = SoundSource::RATE;

    fn sound(count: usize, value: impl Fn(usize) -> f32) -> SoundEdit {
        SoundEdit::new(Arc::new(SoundSource::from_samples((0..count).flat_map(|i| [value(i); 2]).collect())))
    }
    fn level(count: usize, value: f32) -> SoundEdit {
        sound(count, |_| value)
    }
    fn left(mix: &Mix) -> Vec<f32> {
        let mut out = vec![9.0; mix.count() * 2];
        mix.render(0, &mut out);
        out.into_iter().step_by(2).collect()
    }
    fn places(mix: &Mix) -> Vec<Vec<Range<usize>>> {
        mix.tracks.iter().map(|t| t.clips.iter().map(Clip::place).collect()).collect()
    }
    fn ids(mix: &Mix, track: usize, clips: &[usize]) -> BTreeSet<u64> {
        clips.iter().map(|c| mix.tracks[track].clips[*c].id).collect()
    }
    /// Three clips of 1000 frames with 100, 200, 300 … in them, and an empty track below.
    fn three() -> (Mix, u64) {
        let mut mix = Mix::new(sound(3000, |i| i as f32), "a");
        let track = mix.tracks[0].id;
        mix.split(&[track], 1000);
        mix.split(&[track], 2000);
        mix.add_track(None);
        (mix, track)
    }

    #[test]
    fn tracks_are_normalised_by_what_they_are_together() {
        let wave = |i: usize| if (i / 50).is_multiple_of(2) { 0.5 } else { -0.5 };
        let mut mix = Mix::new(sound(S, wave), "a");
        let first = mix.tracks[0].id;
        let alone = mix.gain_to_normalise(&[first], &(0..S));
        let second = mix.add_track(None);
        mix.insert(second, 0, &Cutting::new(sound(S, wave), "b"));
        assert!((mix.gain_to_normalise(&[first, second], &(0..S)) - alone / 2.0).abs() < 1e-3);
        assert!((mix.gain_to_normalise_clips(&mix.clips().map(|c| c.id).collect()) - alone / 2.0).abs() < 1e-3);
        // The fader of a single track is left out of it.
        mix.tracks[0].gain = 0.1;
        assert!((mix.gain_to_normalise(&[first], &(0..S)) - alone).abs() < 1e-3);
    }

    #[test]
    fn cutting_changes_nothing_to_hear() {
        let (mix, _) = three();
        assert_eq!(places(&mix), [vec![0..1000, 1000..2000, 2000..3000], vec![]]);
        assert_eq!(left(&mix), (0..3000).map(|i| i as f32).collect::<Vec<_>>());
    }

    #[test]
    fn removing_closes_up_or_leaves_a_gap() {
        let (mut mix, track) = three();
        let mut gap = mix.clone();
        mix.remove(&[track], 500..1500, true);
        assert_eq!(places(&mix)[0], [0..500, 500..1000, 1000..2000]);
        assert_eq!(left(&mix)[1700], 2700.0);
        gap.remove(&[track], 500..1500, false);
        assert_eq!(places(&gap)[0], [0..500, 1500..2000, 2000..3000]);
        assert_eq!(left(&gap)[1000], 0.0);
        assert_eq!(gap.gap(track, 0), Some(500..1500));
        assert_eq!(gap.gap(track, 1600), None);
        let middle = ids(&three().0, 0, &[1]);
        let (mut mix, _) = three();
        mix.remove_clips(&middle, true);
        assert_eq!(places(&mix)[0].len(), 3, "names of another arrangement mean nothing here");
        let both = ids(&mix, 0, &[0, 1]);
        mix.remove_clips(&both, true);
        assert_eq!(places(&mix)[0], [0..1000]);
    }

    #[test]
    fn cut_ends_can_be_pulled_out_again() {
        let (mut mix, track) = three();
        mix.remove(&[track], 500..1500, false);
        let first = mix.tracks[0].clips[0].id;
        mix.trim(first, Edge::End, 1200);
        assert_eq!(places(&mix)[0][0], 0..1200);
        assert_eq!(left(&mix)[1000], 1000.0, "what was cut away is back");
        mix.trim(first, Edge::End, 9999);
        assert_eq!(places(&mix)[0][0], 0..1500, "no farther than the next clip");
        let last = mix.tracks[0].clips[2].id;
        mix.trim(last, Edge::End, 9999);
        assert_eq!(places(&mix)[0][2], 2000..3000, "no farther than its sound goes");
        mix.trim(last, Edge::Start, 9999);
        assert_eq!(mix.tracks[0].clips[2].len(), SHORTEST);
    }

    #[test]
    fn clips_move_between_tracks_and_cover_what_is_there() {
        let (mix, _) = three();
        let first = ids(&mix, 0, &[0]);
        let mut moved = mix.clone();
        moved.move_clips(&first, 1500, 0);
        assert_eq!(places(&moved)[0], [1000..1500, 1500..2500, 2500..3000]);
        let mut below = mix.clone();
        below.move_clips(&first, 1500, 1);
        assert_eq!(places(&below), [vec![1000..2000, 2000..3000], vec![1500..2500]]);
        let mut out = mix.clone();
        out.move_clips(&ids(&mix, 0, &[1, 2]), -5000, 7);
        assert_eq!(places(&out), [vec![0..1000], vec![0..1000, 1000..2000]], "stops at the start and the last track, together");
        let mut twin = mix.clone();
        let copy = twin.move_copies(&first, 4000, 0);
        assert_eq!(places(&twin)[0], [0..1000, 1000..2000, 2000..3000, 4000..5000]);
        assert_eq!(twin.span(&copy), Some(4000..5000));
    }

    #[test]
    fn what_is_put_in_pushes_only_as_far_as_needed() {
        let (mix, track) = three();
        let new = Cutting::new(level(500, 7.0), "new");
        let mut inside = mix.clone();
        let added = inside.insert(track, 1500, &new);
        assert_eq!(places(&inside)[0], [0..1000, 1000..1500, 1500..2000, 2000..2500, 2500..3500]);
        assert_eq!(added.len(), 1);
        assert_eq!(inside.span(&added), Some(1500..2000));
        let mut gap = mix.clone();
        gap.remove(&[track], 1000..2000, false);
        gap.insert(track, 1200, &new);
        assert_eq!(places(&gap)[0], [0..1000, 1200..1700, 2000..3000], "it fits in the gap");
        let mut below = mix.clone();
        below.insert(mix.tracks[1].id, 100, &mix.copy(&[track, mix.tracks[1].id], 500..1500));
        assert_eq!(below.tracks.len(), 3, "a track was made for the second one");
        assert_eq!(places(&below)[1], [100..600, 600..1100]);
    }

    #[test]
    fn tracks_are_heard_together() {
        let mut mix = Mix::new(level(1000, 0.5), "a");
        let music = mix.add_track(None);
        mix.insert(music, 500, &Cutting::new(level(1000, 0.25), "b"));
        assert_eq!((mix.count(), left(&mix)[100], left(&mix)[700], left(&mix)[1200]), (1500, 0.5, 0.75, 0.25));
        mix.track_mut(music).unwrap().gain = 0.5;
        assert_eq!(left(&mix)[700], 0.625);
        assert!(mix.is_mono());
        mix.track_mut(music).unwrap().pan = 1.0;
        assert_eq!(left(&mix)[1200], 0.0);
        assert!(!mix.is_mono());
        mix.track_mut(music).unwrap().is_solo = true;
        assert_eq!(left(&mix)[100], 0.0);
        mix.track_mut(music).unwrap().is_muted = true;
        assert_eq!(left(&mix)[100], 0.0, "muted wins over solo, and solo still silences the rest");
    }

    #[test]
    fn pieces_render_like_the_whole() {
        let (mut mix, track) = three();
        mix.move_clips(&ids(&mix, 0, &[1]), 333, 1);
        mix.fade(mix.tracks[0].clips[0].id, Edge::Start, 600);
        mix.ramp(&[track], &(200..2500), false);
        let whole = left(&mix);
        let mut pieces = vec![];
        for at in (0..mix.count()).step_by(77) {
            let mut out = vec![0.0; 77.min(mix.count() - at) * 2];
            mix.render(at, &mut out);
            pieces.extend(out.into_iter().step_by(2));
        }
        assert!(whole.iter().zip(&pieces).all(|(a, b)| (a - b).abs() < 0.01));
    }

    #[test]
    fn fades_stay_when_cut_and_never_cross() {
        let mut mix = Mix::new(level(10_000, 1.0), "a");
        let (track, clip) = (mix.tracks[0].id, mix.tracks[0].clips[0].id);
        mix.fade(clip, Edge::Start, 4000);
        mix.fade(clip, Edge::End, 9000);
        let faded = &mix.tracks[0].clips[0];
        assert_eq!((faded.fade_in, faded.fade_out), (4000, 6000));
        let before = left(&mix);
        mix.split(&[track], 2000);
        mix.split(&[track], 7000);
        let after = left(&mix);
        // But for the dips at the cuts.
        for at in [1000, 3000, 3900, 6000, 8000] {
            assert!((before[at] - after[at]).abs() < 0.01, "{at}: {} {}", before[at], after[at]);
        }
    }

    #[test]
    fn cropping_keeps_tracks_in_step() {
        let mut mix = Mix::new(level(1000, 0.5), "a");
        let below = mix.add_track(None);
        mix.insert(below, 600, &Cutting::new(level(1000, 0.25), "b"));
        mix.crop(500..1200);
        assert_eq!(places(&mix), [vec![0..500], vec![100..700]]);
    }

    #[test]
    fn pauses_are_shortened_inside_clips() {
        let speech = sound(6 * S, |i| {
            let t = i as f64 / S as f64;
            if (1.0..2.0).contains(&t) || t > 4.0 { 0.1 * (i as f32 * 0.05).sin() } else if i % 2 == 0 { 0.0005 } else { -0.0005 }
        });
        let mut mix = Mix::new(speech.clone(), "a");
        let track = mix.tracks[0].id;
        mix.insert(track, 6 * S, &Cutting::new(level(S, 0.5), "b"));
        let saved = mix.shorten_pauses(&[track], &(0..mix.count()));
        assert!(saved > 2 * S && saved < 3 * S, "{saved}");
        assert_eq!(mix.tracks[0].clips.len(), 2);
        assert_eq!(mix.tracks[0].clips[1].at, 6 * S - saved);
        assert_eq!(mix.shorten_pauses(&[track], &(0..mix.count())), 0);
        let whole = Mix::new(speech, "a");
        let phrase = whole.phrase(whole.tracks[0].id, 3 * S / 2).unwrap();
        assert!(phrase.start.abs_diff(S) < S / 10 && phrase.end.abs_diff(2 * S) < S / 10);
    }

    #[test]
    fn a_take_can_lose_its_lead() {
        let mut mix = Mix::default();
        let track = mix.add_track(None);
        mix.insert(track, 100, &Cutting::new(sound(5000, |i| i as f32), "take").without_lead(1000));
        assert_eq!(places(&mix), [vec![100..4100]]);
        assert_eq!(mix.tracks[0].clips[0].hidden(), (1000, 0));
    }

    #[test]
    fn edges_are_drawn_to_marks_nearby() {
        assert_eq!(snap(&[100, 200], &[0, 205, 500], 10), Some((5, 205)));
        assert_eq!(snap(&[100], &[0, 205], 10), None);
        let (mix, _) = three();
        assert_eq!(mix.marks(&ids(&mix, 0, &[0, 1])), [0, 2000, 3000]);
    }
}
