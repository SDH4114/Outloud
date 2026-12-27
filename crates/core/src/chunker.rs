//! Cuts long audio at its quietest moments and skips the stretches with no speech.

use crate::SPEECH_RATE;
use std::ops::Range;

const FRAME: usize = 320; // 20 ms

#[derive(Clone, Copy, Debug)]
pub struct Chunker {
    /// The longest piece, in seconds. Whisper reads 30 s at a time.
    pub max_seconds: f64,
    /// How far back from the limit a pause is looked for, in seconds.
    pub search_seconds: f64,
}

impl Default for Chunker {
    fn default() -> Self {
        Self { max_seconds: 28.0, search_seconds: 12.0 }
    }
}

impl Chunker {
    /// Sample ranges that together cover all the speech, in order, never overlapping. Only long
    /// silences are left out: a word cut off is worse than a second of quiet decoded.
    pub fn chunks(&self, samples: &[f32]) -> Vec<Range<usize>> {
        let levels = levels(samples);
        if !levels_have_speech(&levels) {
            return vec![];
        }
        let limit = (self.max_seconds * 50.0) as usize;
        if levels.len() <= limit {
            return vec![0..samples.len()];
        }
        let floor = speech_threshold(&levels);
        let mut result = vec![];
        let mut start = 0;
        while let Some(quiet) = levels[start..].iter().position(|l| *l > floor) {
            if quiet > 100 {
                start += quiet - 25;
            }
            let mut end = levels.len();
            if end - start > limit {
                end = quietest(&levels, start + limit - (self.search_seconds * 50.0) as usize..start + limit);
            }
            result.push(start * FRAME..samples.len().min(end * FRAME));
            start = end;
        }
        result
    }
}

/// Whether `samples` may hold speech. Leans towards yes: the model has its own say later.
pub fn has_speech(samples: &[f32]) -> bool {
    levels_have_speech(&levels(samples))
}

fn levels_have_speech(levels: &[f32]) -> bool {
    let (noise, loud) = range(levels);
    // Speech rises and falls; a fan or an empty room stays level.
    if loud <= 0.0003 || !(loud > noise * 3.0 || loud > 0.03) {
        return false;
    }
    // A click or a key press is shorter than any word: ask for 100 ms.
    let floor = speech_threshold(levels);
    levels.iter().filter(|l| **l > floor).count() >= 5
}

/// The last pause of at least `seconds`, as the sample in the middle of it, looking only at samples after `from`.
pub fn last_pause(samples: &[f32], from: usize, seconds: f64) -> Option<usize> {
    let levels = levels(samples);
    let floor = speech_threshold(&levels);
    let need = (seconds * 50.0) as usize;
    let mut run = 0;
    for i in (from / FRAME..levels.len()).rev() {
        run = if levels[i] <= floor { run + 1 } else { 0 };
        if run >= need {
            return Some((i + need / 2) * FRAME);
        }
    }
    None
}

/// Splits `samples` at its pauses into phrases of at least `min_seconds`, which together cover all of it.
pub fn phrases(samples: &[f32], min_seconds: f64, pause: f64) -> Vec<Range<usize>> {
    let levels = levels(samples);
    let floor = speech_threshold(&levels);
    let (need, least) = ((pause * 50.0) as usize, (min_seconds * 50.0) as usize);
    let mut cuts = vec![0];
    let mut quiet = 0;
    for (i, level) in levels.iter().enumerate() {
        if *level <= floor {
            quiet += 1;
            continue;
        }
        // A pause has just ended: cut in the middle of it.
        let middle = i - quiet / 2;
        if quiet >= need && middle - cuts[cuts.len() - 1] >= least && levels.len() - middle >= least {
            cuts.push(middle);
        }
        quiet = 0;
    }
    let ends = cuts.iter().skip(1).map(|c| c * FRAME).chain([samples.len()]);
    cuts.iter().map(|c| c * FRAME).zip(ends).map(|(a, b)| a..b).collect()
}

/// Loudness (RMS) of each 20 ms.
pub fn levels(samples: &[f32]) -> Vec<f32> {
    samples.chunks(FRAME).map(|f| (f.iter().map(|s| s * s).sum::<f32>() / f.len() as f32).sqrt()).collect()
}

/// The level above which a frame counts as speech. Relative to the recording itself:
/// microphones differ a hundredfold in how loud they make the same voice.
pub fn speech_threshold(levels: &[f32]) -> f32 {
    let (noise, loud) = range(levels);
    (noise * 2.5).min(loud * 0.1).max(0.0001)
}

/// The recording's quiet and loud ends. The loud end is near the top, so that one short
/// word in a long silence still counts: in an hour of quiet, too, only a fifth of a second is passed over.
fn range(levels: &[f32]) -> (f32, f32) {
    if levels.is_empty() {
        return (0.0, 0.0);
    }
    let mut sorted = levels.to_vec();
    sorted.sort_by(f32::total_cmp);
    let n = sorted.len();
    (sorted[n / 10], sorted[(n - 1).saturating_sub((n / 50).clamp(4, 10))])
}

/// The middle of the quietest 200 ms in `range`.
fn quietest(levels: &[f32], range: Range<usize>) -> usize {
    const WIDTH: usize = 10;
    let upper = range.end.min(levels.len());
    if upper <= range.start + WIDTH {
        return upper;
    }
    let mut sum: f32 = levels[range.start..range.start + WIDTH].iter().sum();
    let mut best = (sum, range.start);
    for i in range.start + 1..=upper - WIDTH {
        sum += levels[i + WIDTH - 1] - levels[i - 1];
        if sum <= best.0 {
            best = (sum, i);
        }
    }
    best.1 + WIDTH / 2
}

/// Where to end the stretch being dictated: in a pause once there's enough of it, or at the quietest
/// moment when nobody pauses for breath.
pub fn stretch_end(pending: &[f32]) -> Option<usize> {
    if pending.len() > 10 * SPEECH_RATE
        && let Some(pause) = last_pause(pending, 7 * SPEECH_RATE, 0.45)
    {
        return Some(pause);
    }
    if pending.len() <= 26 * SPEECH_RATE {
        return None;
    }
    // Without any speech it ends there too: hours of noise mustn't pile up.
    Some(Chunker { max_seconds: 25.0, search_seconds: 15.0 }.chunks(pending).first().map_or(25 * SPEECH_RATE, |r| r.end))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f64, level: f32) -> Vec<f32> {
        (0..(seconds * 16_000.0) as usize).map(|i| (i as f32 * 0.2).sin() * level).collect()
    }
    fn silence(seconds: f64) -> Vec<f32> {
        vec![0.0003; (seconds * 16_000.0) as usize]
    }
    fn seconds(sample: usize) -> f64 {
        sample as f64 / 16_000.0
    }

    #[test]
    fn silence_does_not_pile_up() {
        assert_eq!(stretch_end(&silence(20.0)), None);
        assert!(stretch_end(&silence(27.0)).is_some());
    }

    #[test]
    fn phrases_cover_everything_and_end_in_pauses() {
        let tone = |s: f64| (0..(s * 16_000.0) as usize).map(|i| 0.1 * (i as f32 * 0.1).sin()).collect::<Vec<_>>();
        let quiet = |s: f64| vec![0.0; (s * 16_000.0) as usize];
        // The 0.5 s word is too short to stand alone, and a 0.1 s gap is no pause.
        let samples =
            [tone(3.0), quiet(0.4), tone(2.0), quiet(0.1), tone(1.0), quiet(0.4), tone(0.5), quiet(0.4), tone(3.0)].concat();
        let found = phrases(&samples, 2.0, 0.24);
        assert_eq!(found[0].start, 0);
        assert_eq!(found.last().unwrap().end, samples.len());
        assert!(found.windows(2).all(|w| w[0].end == w[1].start));
        let starts: Vec<_> = found.iter().map(|r| (seconds(r.start) * 10.0).round() / 10.0).collect();
        assert_eq!(starts, [0.0, 3.2, 6.7]);
        assert_eq!(phrases(&tone(5.0), 2.0, 0.24), [0..80_000]);
        assert_eq!(phrases(&[], 2.0, 0.24), [0..0]);
    }

    #[test]
    fn silence_has_no_speech_and_no_chunks() {
        assert!(!has_speech(&silence(3.0)));
        assert!(!has_speech(&[]));
        assert!(Chunker::default().chunks(&silence(40.0)).is_empty());
    }

    #[test]
    fn a_click_is_not_speech() {
        assert!(!has_speech(&[silence(1.0), tone(0.04, 0.2), silence(1.0)].concat()));
        assert!(has_speech(&[silence(1.0), tone(0.4, 0.2), silence(1.0)].concat()));
        let word = [silence(300.0), tone(0.4, 0.2), silence(300.0)].concat();
        let found = Chunker::default().chunks(&word);
        assert!(found.iter().any(|r| r.start <= 300 * 16_000 && r.end >= 300 * 16_000 + 6_400), "{found:?}");
    }

    /// Levels measured on real clips: whole sentences as quiet as this, over an even quieter room.
    #[test]
    fn a_quiet_voice_is_speech_and_keeps_its_tail() {
        let room = vec![0.00005; 8_000];
        let audio = [room.clone(), tone(2.0, 0.003), tone(1.0, 0.0006), room].concat();
        assert!(has_speech(&audio));
        assert_eq!(Chunker::default().chunks(&audio), [0..audio.len()]);
    }

    #[test]
    fn steady_noise_is_not_speech() {
        let mut seed = 1u32;
        let fan: Vec<f32> = (0..48_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1 << 24) as f32 * 0.02 - 0.01
            })
            .collect();
        assert!(!has_speech(&fan));
    }

    #[test]
    fn long_audio_is_cut_in_the_pause() {
        let chunks = Chunker::default().chunks(&[tone(20.0, 0.2), silence(1.0), tone(15.0, 0.2)].concat());
        assert_eq!(chunks.len(), 2);
        assert!((20.0..=21.0).contains(&seconds(chunks[0].end)));
        assert!((20.0..=21.0).contains(&seconds(chunks[1].start)));
    }

    #[test]
    fn speech_without_pauses_loses_nothing() {
        let audio = tone(95.0, 0.2);
        let chunks = Chunker::default().chunks(&audio);
        assert_eq!((chunks[0].start, chunks.last().unwrap().end), (0, audio.len()));
        assert!(chunks.windows(2).all(|w| w[0].end == w[1].start));
        assert!(chunks.iter().all(|c| c.len() <= 28 * 16_000));
    }

    #[test]
    fn finds_the_last_pause() {
        let audio = [tone(3.0, 0.2), silence(1.0), tone(2.0, 0.2)].concat();
        assert!((3.0..=4.0).contains(&seconds(last_pause(&audio, 0, 0.45).unwrap())));
        assert_eq!(last_pause(&audio, 5 * 16_000, 0.45), None);
        assert_eq!(last_pause(&tone(5.0, 0.2), 0, 0.45), None);
    }
}
