use memmap2::Mmap;
use std::{fs::File, io, ops::Range};

/// How loud a stretch of sound is: its highest point, and its power (mean square).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Loudness {
    pub peak: f32,
    pub power: f32,
}

impl Loudness {
    pub fn level(self) -> f32 {
        self.power.sqrt()
    }

    fn of(samples: &[f32]) -> Self {
        let (peak, sum) = samples.iter().fold((0.0f32, 0.0f32), |(peak, sum), s| (peak.max(s.abs()), sum + s * s));
        Self { peak, power: sum / samples.len().max(1) as f32 }
    }

    fn combined(bins: &[Loudness]) -> Self {
        let (peak, sum) = bins.iter().fold((0.0f32, 0.0f32), |(peak, sum), b| (peak.max(b.peak), sum + b.power));
        Self { peak, power: sum / bins.len().max(1) as f32 }
    }
}

/// Decoded sound that never changes: 48 kHz stereo, interleaved. It lies in a file rather than in memory,
/// since an hour takes 1.4 GB; the system reads in what is needed.
pub struct SoundSource {
    /// Length in frames.
    pub count: usize,
    /// Whether both channels are the same.
    pub is_mono: bool,
    data: Data,
    /// Loudness of every 256 frames, then of every 2048, and so on: a whole hour is drawn from few numbers.
    levels: Vec<Vec<Loudness>>,
}

enum Data {
    File(Mmap),
    Memory(Vec<f32>),
}

impl Data {
    fn samples(&self) -> &[f32] {
        match self {
            // SAFETY: any bits are a valid f32, and a mapping starts at a page.
            Data::File(map) => unsafe { map.align_to::<f32>().1 },
            Data::Memory(samples) => samples,
        }
    }
}

const BIN: usize = 256;
const STEP: usize = 8;

impl SoundSource {
    pub const RATE: usize = 48_000;

    /// Reads raw samples from a file nobody else writes to, best one without a name: then nothing
    /// is left behind however the app ends.
    pub fn from_file(file: &File) -> io::Result<Self> {
        if file.metadata()?.len() < 8 {
            return Ok(Self::from_samples(vec![]));
        }
        // SAFETY: the file is the app's own, and complete.
        Ok(Self::new(Data::File(unsafe { Mmap::map(file)? })))
    }

    pub fn from_samples(samples: Vec<f32>) -> Self {
        Self::new(Data::Memory(samples))
    }

    fn new(data: Data) -> Self {
        let samples = data.samples();
        let count = samples.len() / 2;
        let is_mono = samples.chunks_exact(2).all(|f| f[0] == f[1]);
        let mut levels = vec![samples[..count * 2].chunks(BIN * 2).map(Loudness::of).collect::<Vec<_>>()];
        while let Some(last) = levels.last().filter(|l| l.len() > STEP) {
            levels.push(last.chunks(STEP).map(Loudness::combined).collect());
        }
        Self { count, is_mono, levels, data }
    }

    /// Interleaved samples of `range`, which must lie within the sound.
    pub fn samples(&self, range: Range<usize>) -> &[f32] {
        &self.data.samples()[range.start * 2..range.end * 2]
    }

    pub fn loudness(&self, range: Range<usize>) -> Loudness {
        // Exact when close up. Farther out, bins that stick out at the ends don't show.
        if range.len() < BIN * 2 {
            return Loudness::of(self.samples(range));
        }
        let (mut size, mut level) = (BIN, 0);
        while level + 1 < self.levels.len() && size * STEP * 2 <= range.len() {
            size *= STEP;
            level += 1;
        }
        let bins = &self.levels[level];
        let first = range.start / size;
        // The very last bin is a short one, which nothing else would show.
        let last = if range.end == self.count { bins.len() } else { (range.end / size).max(first + 1).min(bins.len()) };
        Loudness::combined(&bins[first..last])
    }
}
