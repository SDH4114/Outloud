use crate::{Loudness, SoundSource, chunker, subtitles};
use std::{ops::Range, sync::Arc};

/// A sound being edited: an ordered list of clips pointing into sources that are never touched.
/// Edits only change the list, so they are instant and undoing means keeping the previous value.
/// Positions are frames, 48 000 a second.
#[derive(Clone, Default)]
pub struct SoundEdit {
    clips: Vec<Clip>,
    /// Where each clip starts.
    starts: Vec<usize>,
    count: usize,
}

#[derive(Clone)]
struct Clip {
    /// `None` is silence.
    source: Option<Arc<SoundSource>>,
    start: usize,
    count: usize,
    gain: f32,
    /// Straight changes of volume from one end of the clip to the other, multiplied together.
    ramps: Vec<Ramp>,
}

#[derive(Clone, Copy, PartialEq)]
struct Ramp {
    from: f32,
    to: f32,
}

impl PartialEq for Clip {
    fn eq(&self, other: &Self) -> bool {
        self.source.as_ref().map(Arc::as_ptr) == other.source.as_ref().map(Arc::as_ptr)
            && (self.start, self.count, self.gain) == (other.start, other.count, other.gain)
            && self.ramps == other.ramps
    }
}

impl PartialEq for SoundEdit {
    fn eq(&self, other: &Self) -> bool {
        self.clips == other.clips
    }
}

impl std::fmt::Debug for SoundEdit {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} frames in {} clips", self.count, self.clips.len())
    }
}

impl Clip {
    fn new(source: Option<Arc<SoundSource>>, count: usize) -> Self {
        Self { source, start: 0, count, gain: 1.0, ramps: vec![] }
    }

    fn slice(&self, range: Range<usize>) -> Clip {
        let ramps = self.ramps.iter().map(|r| Ramp { from: self.value(r, range.start), to: self.value(r, range.end) }).collect();
        Clip { source: self.source.clone(), start: self.start + range.start, count: range.len(), gain: self.gain, ramps }
    }

    fn value(&self, ramp: &Ramp, frame: usize) -> f32 {
        ramp.from + (ramp.to - ramp.from) * frame as f32 / self.count as f32
    }

    fn volume(&self, frame: usize) -> f32 {
        self.ramps.iter().fold(self.gain, |gain, r| gain * self.value(r, frame))
    }

    /// Whether `next` goes on where this clip ends, without a jump to be heard.
    fn flows_into(&self, next: &Clip) -> bool {
        let is_same = self.source.as_ref().map(Arc::as_ptr) == next.source.as_ref().map(Arc::as_ptr);
        if !is_same || self.source.is_some() && self.start + self.count != next.start {
            return false;
        }
        let (a, b) = (self.volume(self.count), next.volume(0));
        a == b || a.min(b) > 0.0 && a.max(b) / a.min(b) < 2.0
    }
}

/// Where two clips meet mid-wave, volume dips for 3 ms: otherwise every cut clicks.
const EDGE: usize = 144;
/// 20 ms.
const WINDOW: usize = SoundSource::RATE / 50;

impl SoundEdit {
    pub fn new(source: Arc<SoundSource>) -> Self {
        let count = source.count;
        Self::from_clips([Clip::new(Some(source), count)])
    }

    fn from_clips(clips: impl IntoIterator<Item = Clip>) -> Self {
        let mut edit = Self::default();
        for clip in clips.into_iter().filter(|c| c.count > 0) {
            edit.starts.push(edit.count);
            edit.count += clip.count;
            edit.clips.push(clip);
        }
        edit
    }

    /// Length in frames.
    pub fn count(&self) -> usize {
        self.count
    }

    pub fn is_mono(&self) -> bool {
        self.clips.iter().all(|c| c.source.as_ref().is_none_or(|s| s.is_mono))
    }

    pub fn seconds(&self) -> f64 {
        self.count as f64 / SoundSource::RATE as f64
    }

    /// Clips and the parts of them that lie in `range`.
    fn parts(&self, range: Range<usize>) -> impl Iterator<Item = (usize, Range<usize>)> {
        // The last clip starting at or before the range.
        let first = self.starts.partition_point(|s| *s <= range.start).saturating_sub(1);
        (first..self.clips.len()).take_while({
            let end = range.end;
            move |i| self.starts[*i] < end
        }).filter_map(move |i| {
            let start = self.starts[i];
            let part = range.start.saturating_sub(start)..self.clips[i].count.min(range.end - start);
            (part.start < part.end).then_some((i, part))
        })
    }

    // Editing

    pub fn copy(&self, range: Range<usize>) -> SoundEdit {
        Self::from_clips(self.parts(range).map(|(i, part)| {
            let clip = &self.clips[i];
            if part == (0..clip.count) { clip.clone() } else { clip.slice(part) }
        }))
    }

    pub fn replacing(&self, range: Range<usize>, with: &SoundEdit) -> SoundEdit {
        Self::from_clips([self.copy(0..range.start).clips, with.clips.clone(), self.copy(range.end..self.count).clips].concat())
    }

    pub fn removing(&self, range: Range<usize>) -> SoundEdit {
        self.replacing(range, &SoundEdit::default())
    }

    fn changing(&self, range: Range<usize>, change: impl Fn(&mut Clip, usize)) -> SoundEdit {
        let mut part = self.copy(range.clone());
        for (clip, start) in part.clips.iter_mut().zip(&part.starts) {
            change(clip, *start);
        }
        self.replacing(range, &part)
    }

    pub fn silencing(&self, range: Range<usize>) -> SoundEdit {
        self.replacing(range.clone(), &Self::silent(range.len()))
    }

    pub fn amplifying(&self, range: Range<usize>, gain: f32) -> SoundEdit {
        self.changing(range, |clip, _| clip.gain *= gain)
    }

    /// From nothing to full volume over `range`, or the other way round.
    pub fn fading(&self, range: Range<usize>, rises: bool) -> SoundEdit {
        if rises { self.ramping(range, 0.0, 1.0) } else { self.ramping(range, 1.0, 0.0) }
    }

    /// Changes the volume in a straight line over `range`.
    pub fn ramping(&self, range: Range<usize>, from: f32, to: f32) -> SoundEdit {
        let length = range.len() as f32;
        let at = |frame: usize| from + (to - from) * frame as f32 / length;
        self.changing(range, |clip, offset| clip.ramps.push(Ramp { from: at(offset), to: at(offset + clip.count) }))
    }

    pub fn silent(count: usize) -> SoundEdit {
        Self::from_clips([Clip::new(None, count)])
    }

    /// One after another.
    pub fn joined(parts: impl IntoIterator<Item = SoundEdit>) -> SoundEdit {
        Self::from_clips(parts.into_iter().flat_map(|p| p.clips))
    }

    // Listening

    /// Writes interleaved stereo samples from `start` on, silent past the end, over `out`.
    pub fn render(&self, start: usize, out: &mut [f32]) {
        out.fill(0.0);
        let range = start..start + out.len() / 2;
        for (i, part) in self.parts(range.clone()) {
            let clip = &self.clips[i];
            let Some(source) = &clip.source else { continue };
            let place = self.starts[i] + part.start - range.start;
            let out = &mut out[place * 2..(place + part.len()) * 2];
            let input = source.samples(clip.start + part.start..clip.start + part.end);
            let edge = EDGE.min(clip.count / 2);
            let dips_in = if i > 0 { !self.clips[i - 1].flows_into(clip) } else { clip.start > 0 };
            let dips_out = match self.clips.get(i + 1) {
                Some(next) => !clip.flows_into(next),
                None => clip.start + clip.count < source.count,
            };
            for (n, (out, input)) in out.chunks_exact_mut(2).zip(input.chunks_exact(2)).enumerate() {
                let frame = part.start + n;
                let mut gain = if clip.ramps.is_empty() { clip.gain } else { clip.volume(frame) };
                if dips_in && frame < edge {
                    gain *= frame as f32 / edge as f32;
                }
                if dips_out && frame >= clip.count - edge {
                    gain *= (clip.count - 1 - frame) as f32 / edge as f32;
                }
                out[0] = input[0] * gain;
                out[1] = input[1] * gain;
            }
        }
    }

    // Looking

    pub fn loudness(&self, range: Range<usize>) -> Loudness {
        let mut result = Loudness::default();
        for (i, part) in self.parts(range.clone()) {
            let clip = &self.clips[i];
            let Some(source) = &clip.source else { continue };
            let found = source.loudness(clip.start + part.start..clip.start + part.end);
            let (from, to) = (clip.volume(part.start), clip.volume(part.end));
            result.peak = result.peak.max(found.peak * from.max(to));
            result.power += found.power * (from * from + to * to) / 2.0 * part.len() as f32;
        }
        result.power /= range.len().max(1) as f32;
        result
    }

    fn levels(&self, range: Range<usize>) -> Vec<f32> {
        range.clone().step_by(WINDOW).map(|at| self.loudness(at..(at + WINDOW).min(range.end)).level()).collect()
    }

    /// Stretches of at least `seconds` where nobody speaks. None in sound that is even all along, like music.
    pub fn pauses(&self, seconds: f64) -> Vec<Range<usize>> {
        let levels = self.levels(0..self.count);
        if levels.iter().all(|l| *l == 0.0) {
            return vec![];
        }
        let threshold = threshold(&levels);
        let need = (seconds * 50.0) as usize;
        let mut result = vec![];
        let mut quiet = 0;
        for i in 0..=levels.len() {
            if levels.get(i).is_some_and(|l| *l <= threshold) {
                quiet += 1;
                continue;
            }
            if quiet >= need && quiet > 0 {
                result.push((i - quiet) * WINDOW..self.count.min(i * WINDOW));
            }
            quiet = 0;
        }
        result
    }

    /// Cuts pauses longer than 0.7 seconds down to half of that, keeping the parts next to the words.
    pub fn shortening_pauses(&self) -> SoundEdit {
        let side = (0.35 / 2.0 * SoundSource::RATE as f64) as usize;
        let mut kept = vec![];
        let mut from = 0;
        for pause in self.pauses(0.7) {
            kept.extend(self.copy(from..pause.start + side).clips);
            from = pause.end - side;
        }
        if from == 0 {
            return self.clone();
        }
        kept.extend(self.copy(from..self.count).clips);
        Self::from_clips(kept)
    }

    /// What is said without a break around `frame`.
    pub fn phrase(&self, frame: usize) -> Range<usize> {
        let pauses = self.pauses(0.3);
        if let Some(here) = pauses.iter().find(|p| p.contains(&frame)) {
            return here.clone();
        }
        // A little air, so that soft first and last sounds stay in.
        let air = SoundSource::RATE / 20;
        let from = pauses.iter().rfind(|p| p.end <= frame).map_or(0, |p| p.end - air);
        let to = pauses.iter().find(|p| p.start > frame).map_or(self.count, |p| p.start + air);
        from..to
    }

}

/// How much to amplify `count` frames of sound for its speech to be as loud as podcasts usually are, without distortion.
/// It's listened to from beginning to end: a peak that was only guessed at would distort.
pub fn gain_to_normalise(count: usize, render: impl Fn(usize, &mut [f32])) -> f32 {
    let (mut peak, mut levels, mut sound) = (0f32, vec![], vec![]);
    for at in (0..count).step_by(WINDOW) {
        sound.resize((count - at).min(WINDOW) * 2, 0.0);
        render(at, &mut sound);
        peak = sound.iter().fold(peak, |peak, s| peak.max(s.abs()));
        levels.push((sound.iter().map(|s| s * s).sum::<f32>() / sound.len() as f32).sqrt());
    }
    if peak <= 0.0001 {
        return 1.0;
    }
    let threshold = threshold(&levels);
    let loud: Vec<_> = levels.iter().filter(|l| **l > threshold).collect();
    let power = loud.iter().map(|l| **l * **l).sum::<f32>() / loud.len().max(1) as f32;
    (gain(-18.0) / power.sqrt().max(1e-5)).min(gain(-1.0) / peak)
}

/// Silence made by editing says nothing about how quiet the room was.
fn threshold(levels: &[f32]) -> f32 {
    chunker::speech_threshold(&levels.iter().copied().filter(|l| *l > 0.0).collect::<Vec<_>>())
}

pub fn gain(decibels: f32) -> f32 {
    10f32.powf(decibels / 20.0)
}

/// A position in a sound as text: `1:02:03.4`, or `2:03.4` within the first hour.
pub fn clock(frame: usize, decimals: usize) -> String {
    let scale = 10usize.pow(decimals as u32);
    let ticks = frame * scale / SoundSource::RATE;
    let whole = subtitles::clock((ticks / scale) as f64);
    if decimals == 0 { whole } else { format!("{whole}.{:0decimals$}", ticks % scale) }
}

/// Seconds between marks on a ruler, so that they are at least `room` seconds apart.
pub fn ruler_step(room: f64) -> f64 {
    const STEPS: [f64; 18] =
        [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0];
    STEPS.into_iter().find(|s| *s >= room).unwrap_or(3600.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SECOND: usize = SoundSource::RATE;

    /// Stereo sound whose left channel is `left` and right its negative.
    fn sound(count: usize, left: impl Fn(usize) -> f32) -> SoundEdit {
        SoundEdit::new(Arc::new(SoundSource::from_samples((0..count).flat_map(|i| [left(i), -left(i)]).collect())))
    }
    /// Left channel only.
    fn left_of(edit: &SoundEdit, range: Range<usize>) -> Vec<f32> {
        let mut out = vec![9.0; range.len() * 2];
        edit.render(range.start, &mut out);
        out.into_iter().step_by(2).collect()
    }
    fn left(edit: &SoundEdit) -> Vec<f32> {
        left_of(edit, 0..edit.count)
    }
    /// Speech-like: a tone where `is_loud` says so, faint noise elsewhere.
    fn speech(seconds: usize, is_loud: impl Fn(f64) -> bool) -> SoundEdit {
        sound(seconds * SECOND, |i| {
            if is_loud(i as f64 / SECOND as f64) { 0.1 * (i as f32 * 0.05).sin() } else if i % 2 == 0 { 0.0005 } else { -0.0005 }
        })
    }

    #[test]
    fn untouched_sound_comes_out_the_same() {
        let edit = sound(5000, |i| i as f32);
        assert_eq!(left(&edit), (0..5000).map(|i| i as f32).collect::<Vec<_>>());
        assert_eq!(left_of(&edit, 4998..5002), [4998.0, 4999.0, 0.0, 0.0], "silence past the end");
        assert!(!edit.is_mono());
        assert!(SoundEdit::new(Arc::new(SoundSource::from_samples(vec![1.0, 1.0, 2.0, 2.0]))).is_mono());
    }

    #[test]
    fn samples_come_from_a_file_too() {
        use std::io::Write;
        let mut file = tempfile::tempfile().unwrap();
        for i in 0..1000 {
            file.write_all(&(i as f32).to_ne_bytes()).unwrap();
        }
        let source = SoundSource::from_file(&file).unwrap();
        assert_eq!((source.count, source.samples(2..3)), (500, &[4.0, 5.0][..]));
        assert_eq!(SoundSource::from_file(&tempfile::tempfile().unwrap()).unwrap().count, 0);
    }

    #[test]
    fn cuts_and_pastes_go_where_they_should() {
        let edit = sound(10_000, |i| i as f32);
        let cut = edit.removing(2000..5000);
        assert_eq!(cut.count, 7000);
        assert_eq!((left(&cut)[1000], left(&cut)[4000]), (1000.0, 7000.0));
        let back = cut.replacing(2000..2000, &edit.copy(2000..5000));
        assert_eq!(left(&back), left(&edit), "put back, the pieces join without a trace");
        assert_eq!(edit.removing(0..10_000).count, 0);
        let silenced = edit.silencing(1000..3000);
        assert_eq!(silenced.count, 10_000);
        assert!(left(&silenced)[1000..3000].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn cuts_dont_click() {
        let samples = left(&sound(10_000, |_| 1.0).removing(2000..5000));
        let jump = samples.windows(2).map(|w| (w[0] - w[1]).abs()).fold(0.0, f32::max);
        assert!(jump <= 1.01 / EDGE as f32);
        assert_eq!([samples[1500], samples[2500], samples[0], samples[6999]], [1.0; 4]);
    }

    #[test]
    fn pieces_render_like_the_whole() {
        let edit = sound(20_000, |i| (i as f32 * 0.01).sin())
            .removing(3000..4000)
            .fading(1000..9000, true)
            .amplifying(5000..12_000, 0.5)
            .silencing(9000..9100);
        let whole = left(&edit);
        let pieces: Vec<f32> = (0..edit.count).step_by(777).flat_map(|at| left_of(&edit, at..(at + 777).min(edit.count))).collect();
        assert_eq!(whole.len(), pieces.len());
        assert!(whole.iter().zip(&pieces).all(|(a, b)| (a - b).abs() < 1e-4));
    }

    #[test]
    fn fades_survive_being_cut() {
        let edit = sound(10_000, |_| 1.0).fading(0..10_000, true);
        assert!((left(&edit)[5000] - 0.5).abs() < 0.001);
        assert!((left(&edit.removing(0..2500))[2500] - 0.5).abs() < 0.001);
        assert!((left(&edit.fading(0..10_000, false))[5000] - 0.25).abs() < 0.001);
    }

    #[test]
    fn loudness_follows_the_edit() {
        let edit = sound(100_000, |i| if (i / 50) % 2 == 0 { 0.5 } else { -0.5 });
        for range in [0..100, 0..5000, 0..100_000, 99_999..100_000] {
            assert!((edit.loudness(range.clone()).peak - 0.5).abs() < 1e-4);
            assert!((edit.loudness(range).level() - 0.5).abs() < 1e-3);
        }
        assert!((edit.amplifying(0..100_000, 2.0).loudness(0..100_000).peak - 1.0).abs() < 1e-4);
        assert_eq!(edit.silencing(0..50_000).loudness(0..40_000), Loudness::default());
        assert_eq!(SoundEdit::default().loudness(0..10), Loudness::default());
    }

    #[test]
    fn long_pauses_are_shortened() {
        // Two words a second and a half apart, and a short breath that must stay.
        let edit = speech(6, |t| (1.0..2.0).contains(&t) || (3.5..4.0).contains(&t) || (4.3..5.0).contains(&t));
        assert_eq!(edit.pauses(0.7).len(), 3);
        let short = edit.shortening_pauses();
        assert!((short.seconds() - (0.35 * 3.0 + 1.0 + 0.5 + 0.3 + 0.7)).abs() < 0.1);
        assert_eq!(short.shortening_pauses(), short, "a second time changes nothing");
        assert_eq!(edit.silencing(0..SECOND).pauses(0.7), edit.pauses(0.7), "silence made by editing doesn't hide the other pauses");
        let music = speech(6, |_| true);
        assert_eq!(music.shortening_pauses(), music);
        assert_eq!(SoundEdit::default().shortening_pauses(), SoundEdit::default());
    }

    #[test]
    fn a_phrase_is_found_around_a_place() {
        let edit = speech(6, |t| (1.0..2.0).contains(&t) || (3.5..5.0).contains(&t));
        let phrase = edit.phrase(4 * SECOND);
        assert!(phrase.start.abs_diff(3 * SECOND + SECOND / 2) < SECOND / 10);
        assert!(phrase.end.abs_diff(5 * SECOND) < SECOND / 10);
        assert!(edit.phrase(3 * SECOND).contains(&(5 * SECOND / 2)), "in a pause, the pause itself");
    }

    #[test]
    fn normalising_raises_quiet_speech_without_distortion() {
        let edit = speech(4, |t| t > 1.0 && t < 3.0);
        let louder = edit.amplifying(0..edit.count, gain_to_normalise(edit.count, |at, out| edit.render(at, out)));
        assert!((louder.loudness(2 * SECOND..5 * SECOND / 2).level() - 0.126).abs() < 0.01);
        assert!(louder.loudness(0..edit.count).peak <= 0.9);
        assert_eq!(gain_to_normalise(0, |_, _| ()), 1.0);
        // A peak in the very last frames counts too.
        let edit = sound(100_100, |i| if i > 100_090 { 0.9 } else if i % 2 == 0 { 0.01 } else { -0.01 });
        assert!(gain_to_normalise(edit.count, |at, out| edit.render(at, out)) < 1.0);
    }

    #[test]
    fn times_read_well() {
        assert_eq!(clock(SECOND * 83 + SECOND / 2, 1), "1:23.5");
        assert_eq!(clock(SECOND * 3723, 0), "1:02:03");
        assert_eq!(clock(SECOND / 100 * 7, 2), "0:00.07");
        assert_eq!((ruler_step(3.0), ruler_step(9999.0)), (5.0, 3600.0));
    }
}
