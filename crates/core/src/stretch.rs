//! Plays sound faster or slower without changing its pitch: overlapping pieces are taken closer together or further
//! apart, each moved a little to where it goes on best from the one before (WSOLA).

use std::f32::consts::PI;

/// Frames from one piece to the next, 20 ms at 48 kHz.
const HOP: usize = 960;
/// How far a piece may be moved.
const REACH: usize = 480;

/// Takes and gives interleaved stereo.
pub struct Stretcher {
    speed: f64,
    input: Vec<f32>,
    /// Frames already dropped from the start of `input`.
    dropped: usize,
    /// Where the next piece should come from, in frames of the whole input.
    place: f64,
    /// Where the last piece was taken from.
    last: Option<usize>,
}

impl Stretcher {
    pub fn new(speed: f64) -> Self {
        Self { speed, input: vec![], dropped: 0, place: 0.0, last: None }
    }

    /// Adds sound and writes to `out` whatever is ready. Call with `ends` for the last piece.
    pub fn process(&mut self, new: &[f32], ends: bool, out: &mut Vec<f32>) {
        self.input.extend_from_slice(new);
        let end = self.dropped + self.input.len() / 2;
        if ends {
            // Silence to reach into, so that the last piece comes out whole.
            self.input.resize(self.input.len() + (2 * HOP + REACH) * 2, 0.0);
        }
        loop {
            let wanted = self.place as usize;
            let natural = self.last.map_or(0, |l| l + HOP);
            let have = self.dropped + self.input.len() / 2;
            if wanted.max(natural) + REACH + HOP > have || ends && wanted >= end {
                break;
            }
            let from = if self.last.is_some() { self.best(natural, wanted) } else { wanted };
            for i in 0..HOP {
                let rise = 0.5 - 0.5 * (PI * i as f32 / HOP as f32).cos();
                for channel in 0..2 {
                    let new = self.input[(from - self.dropped + i) * 2 + channel];
                    let old = if self.last.is_some() { self.input[(natural - self.dropped + i) * 2 + channel] } else { new };
                    out.push(old * (1.0 - rise) + new * rise);
                }
            }
            self.last = Some(from);
            self.place += HOP as f64 * self.speed;
            let unused = (from + HOP).min((self.place as usize).saturating_sub(REACH)).saturating_sub(self.dropped);
            // Not every time: it moves everything behind.
            if unused > 48_000 {
                self.input.drain(..unused * 2);
                self.dropped += unused;
            }
        }
    }

    fn mono(&self, frame: usize) -> f32 {
        let at = (frame - self.dropped) * 2;
        self.input[at] + self.input[at + 1]
    }

    /// The place near `wanted` whose sound is most like what would have come next at `natural`.
    fn best(&self, natural: usize, wanted: usize) -> usize {
        let likeness = |from: usize| {
            let (mut product, mut power) = (0.0, 1e-6);
            for i in (0..HOP).step_by(4) {
                let (a, b) = (self.mono(natural + i), self.mono(from + i));
                product += a * b;
                power += b * b;
            }
            product / f32::sqrt(power)
        };
        let lowest = wanted.saturating_sub(REACH).max(self.dropped);
        let better = |range: std::ops::RangeInclusive<usize>, step| {
            range.step_by(step).map(|f| (likeness(f), f)).max_by(|a, b| a.0.total_cmp(&b.0)).map_or(wanted, |(_, f)| f)
        };
        let rough = better(lowest..=wanted + REACH, 8);
        better(rough.saturating_sub(7).max(lowest)..=(rough + 7).min(wanted + REACH), 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_the_length_and_keeps_the_pitch() {
        let tone: Vec<f32> = (0..96_000).flat_map(|i| [(i as f32 * 440.0 * 2.0 * PI / 48_000.0).sin() * 0.5; 2]).collect();
        for speed in [0.5, 0.75, 1.5, 2.0] {
            let (mut stretcher, mut out) = (Stretcher::new(speed), vec![]);
            let mut pieces = tone.chunks(10_000).peekable();
            while let Some(piece) = pieces.next() {
                stretcher.process(piece, pieces.peek().is_none(), &mut out);
            }
            let frames = out.len() / 2;
            assert!((frames as f64 - 96_000.0 / speed).abs() < 3_000.0, "{speed}: {frames}");
            let middle: Vec<f32> = out.iter().step_by(2).copied().skip(4_800).take(24_000).collect();
            let waves = middle.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            assert!((218..=222).contains(&waves), "{speed}: {waves}");
            let loudest = middle.iter().fold(0f32, |a, b| a.max(b.abs()));
            assert!((0.45..0.55).contains(&loudest), "{speed}: {loudest}");
        }
    }
}
