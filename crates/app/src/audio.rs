//! Microphones and speakers: recording, playing an edited sound, and the short sounds when listening starts and ends.

use crate::{prefs::Preferences, trial, words::t};
use cpal::{
    Data, Device, ErrorKind, SampleFormat, Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use parking_lot::Mutex;
use std::{
    collections::VecDeque,
    f32::consts::TAU,
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::Duration,
};
use outloud_core::{Mix, SPEECH_RATE, SoundSource, resample::Resampler, stretch::Stretcher};
use outloud_engine::{Cancel, media, writer::WavFile};

pub const SILENCE: f32 = -75.0;

/// A microphone, or something to hear with.
#[derive(Clone, Debug, PartialEq)]
pub struct SoundDevice {
    /// Stays the same when the device is unplugged and comes back.
    pub id: String,
    pub name: String,
}

fn id(device: &Device) -> Option<String> {
    // The Swift app saved it without the name of the sound system in front.
    device.id().ok().map(|id| id.id().to_string())
}

fn named(devices: impl Iterator<Item = Device>) -> Vec<SoundDevice> {
    devices
        .filter_map(|d| Some(SoundDevice { id: id(&d)?, name: d.description().ok()?.name().to_string() }))
        // Made up by macOS while an app records.
        .filter(|d| !d.id.starts_with("CADefaultDeviceAggregate"))
        .collect()
}
pub fn microphones() -> Vec<SoundDevice> {
    cpal::default_host().input_devices().map(named).unwrap_or_default()
}
pub fn outputs() -> Vec<SoundDevice> {
    cpal::default_host().output_devices().map(named).unwrap_or_default()
}

/// The device of that name, or the system's choice when it's `None` or unplugged.
fn input(wanted: Option<&str>) -> Option<Device> {
    let host = cpal::default_host();
    let found = wanted.and_then(|w| host.input_devices().ok()?.find(|d| id(d).as_deref() == Some(w)));
    found.or_else(|| host.default_input_device())
}
fn output(wanted: Option<&str>) -> Option<Device> {
    let host = cpal::default_host();
    let found = wanted.and_then(|w| host.output_devices().ok()?.find(|d| id(d).as_deref() == Some(w)));
    found.or_else(|| host.default_output_device())
}

/// Whether playing or recording can't go on after this error.
fn is_fatal(kind: ErrorKind) -> bool {
    !matches!(kind, ErrorKind::Xrun | ErrorKind::RealtimeDenied | ErrorKind::DeviceChanged)
}

fn to_floats(data: &Data, out: &mut Vec<f32>) {
    out.clear();
    match data.sample_format() {
        SampleFormat::F32 => out.extend(data.as_slice::<f32>().unwrap_or_default()),
        SampleFormat::I16 => out.extend(data.as_slice::<i16>().unwrap_or_default().iter().map(|s| f32::from(*s) / 32_768.0)),
        SampleFormat::I32 => out.extend(data.as_slice::<i32>().unwrap_or_default().iter().map(|s| *s as f32 / 2_147_483_648.0)),
        SampleFormat::U16 => out.extend(data.as_slice::<u16>().unwrap_or_default().iter().map(|s| (f32::from(*s) - 32_768.0) / 32_768.0)),
        SampleFormat::U8 => out.extend(data.as_slice::<u8>().unwrap_or_default().iter().map(|s| (f32::from(*s) - 128.0) / 128.0)),
        SampleFormat::F64 => out.extend(data.as_slice::<f64>().unwrap_or_default().iter().map(|s| *s as f32)),
        _ => (),
    }
}

// Recording

type Sink = Box<dyn FnMut(&[f32]) + Send>;

struct Taken {
    samples: Mutex<Vec<f32>>,
    /// Loudness right now, in decibels below the loudest possible, as bits.
    level: AtomicU32,
    sink: Mutex<Option<Sink>>,
    /// The microphone was unplugged, or something like that.
    is_broken: AtomicBool,
}

impl Taken {
    fn add(&self, new: &[f32]) {
        if new.is_empty() {
            return;
        }
        let power = new.iter().map(|s| s * s).sum::<f32>() / new.len() as f32;
        self.level.store((20.0 * power.sqrt().max(1e-6).log10()).max(SILENCE).to_bits(), Relaxed);
        match &mut *self.sink.lock() {
            Some(sink) => sink(new),
            None => self.samples.lock().extend_from_slice(new),
        }
    }
}

/// Records a microphone in mono, into memory or wherever `sink` puts it, until dropped.
pub struct Recorder {
    taken: Arc<Taken>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Recorder {
    pub fn start(microphone: Option<&str>, rate: usize, sink: Option<Sink>) -> Result<Self, String> {
        let taken = Arc::new(Taken { samples: Mutex::default(), level: AtomicU32::new(SILENCE.to_bits()), sink: Mutex::new(sink), is_broken: AtomicBool::new(false) });
        let (stop, stopped) = mpsc::channel();
        let (ready, started) = mpsc::channel();
        let (own, microphone) = (taken.clone(), microphone.map(String::from));
        let thread = thread::spawn(move || {
            if let Some(file) = trial::microphone() {
                let _ = ready.send(Ok(()));
                return play_file(&file, rate, &own, &stopped);
            }
            // The stream lives on this thread, as some systems want.
            match listen(microphone.as_deref(), rate, own) {
                Ok(stream) => {
                    let _ = ready.send(Ok(()));
                    let _ = stopped.recv();
                    drop(stream);
                }
                Err(error) => drop(ready.send(Err(error))),
            }
        });
        started.recv().unwrap_or_else(|_| Err(t("No microphone found.")))?;
        Ok(Self { taken, stop: Some(stop), thread: Some(thread) })
    }

    pub fn count(&self) -> usize {
        self.taken.samples.lock().len()
    }
    /// What was recorded after the first `start` samples. Copying only this keeps long dictations cheap.
    pub fn from(&self, start: usize) -> Vec<f32> {
        let samples = self.taken.samples.lock();
        samples[start.min(samples.len())..].to_vec()
    }
    pub fn decibels(&self) -> f32 {
        f32::from_bits(self.taken.level.load(Relaxed))
    }
    /// Whether nothing more will come.
    pub fn is_broken(&self) -> bool {
        self.taken.is_broken.load(Relaxed)
    }
    pub fn stop(&mut self) {
        self.stop = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        *self.taken.sink.lock() = None;
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
    }
}

fn listen(microphone: Option<&str>, rate: usize, taken: Arc<Taken>) -> Result<Stream, String> {
    let device = input(microphone).ok_or_else(|| t("No microphone found."))?;
    let config = device.default_input_config().map_err(|e| e.to_string())?;
    let channels = usize::from(config.channels()).max(1);
    let mut resampler = Resampler::new(config.sample_rate() as usize, rate, 1);
    let (mut all, mut mono, mut out) = (vec![], vec![], vec![]);
    let errors = taken.clone();
    let on_error = move |error: cpal::Error| {
        if is_fatal(error.kind()) {
            errors.is_broken.store(true, Relaxed);
        }
    };
    let stream = device
        .build_input_stream_raw(
            config.config(),
            config.sample_format(),
            move |data: &Data, _: &_| {
                to_floats(data, &mut all);
                mono.clear();
                mono.extend(all.chunks_exact(channels).map(|frame| frame.iter().sum::<f32>() / channels as f32));
                out.clear();
                resampler.process(&mono, &mut out);
                taken.add(&out);
            },
            on_error,
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(stream)
}

/// Plays a file as if it were being spoken, for trying dictation without a microphone.
fn play_file(path: &Path, rate: usize, taken: &Taken, stopped: &mpsc::Receiver<()>) {
    let Ok(speech) = media::samples(path, &Cancel::default()) else { return };
    let speech = outloud_core::resample::resample(&speech, SPEECH_RATE, rate);
    for piece in speech.chunks(rate / 10) {
        if !matches!(stopped.recv_timeout(Duration::from_millis(100)), Err(mpsc::RecvTimeoutError::Timeout)) {
            return;
        }
        taken.add(piece);
    }
    let _ = stopped.recv();
}

/// A recording kept as sound, without a word being recognised. It goes to a file as it's made: nothing is lost if the
/// app ends, and length doesn't matter.
pub struct SoundRecording {
    pub path: PathBuf,
    recorder: Recorder,
    count: Arc<AtomicUsize>,
    file: Arc<Mutex<(Option<WavFile>, Option<io::Error>)>>,
}

impl SoundRecording {
    pub fn start(folder: &Path, name: &str, microphone: Option<&str>) -> Result<Self, String> {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
        let path = folder.join(format!("{name}.wav"));
        let file = WavFile::create(&path, SoundSource::RATE, 1, 24).map_err(|e| e.to_string())?;
        let file = Arc::new(Mutex::new((Some(file), None)));
        let count = Arc::new(AtomicUsize::new(0));
        let (own, counted) = (file.clone(), count.clone());
        let sink = move |new: &[f32]| {
            let mut state = own.lock();
            if state.1.is_some() {
                return;
            }
            let Some(file) = &mut state.0 else { return };
            match file.write(new) {
                Ok(()) => drop(counted.fetch_add(new.len(), Relaxed)),
                Err(error) => state.1 = Some(error),
            }
        };
        match Recorder::start(microphone, SoundSource::RATE, Some(Box::new(sink))) {
            Ok(recorder) => Ok(Self { path, recorder, count, file }),
            Err(error) => {
                file.lock().0 = None;
                let _ = fs::remove_file(&path);
                Err(error)
            }
        }
    }

    pub fn seconds(&self) -> f64 {
        self.count.load(Relaxed) as f64 / SoundSource::RATE as f64
    }
    pub fn decibels(&self) -> f32 {
        self.recorder.decibels()
    }
    /// Whether it can't go on: no microphone any more, or no room on the disk.
    pub fn is_broken(&self) -> bool {
        self.recorder.is_broken() || self.file.lock().1.is_some()
    }
    pub fn finish(&mut self) -> io::Result<()> {
        self.recorder.stop();
        let mut state = self.file.lock();
        let closed = state.0.take().map_or(Ok(()), WavFile::finish);
        state.1.take().map_or(closed, Err)
    }
}

// Playing

/// Stereo at the device's rate, waiting to be heard.
struct Waiting {
    frames: Mutex<VecDeque<[f32; 2]>>,
    played: AtomicUsize,
    is_broken: AtomicBool,
}

/// Opens the device and lets it take what is in `waiting`. Returns the stream and the device's rate.
fn speak(device: Option<&str>, waiting: Arc<Waiting>) -> Result<(Stream, usize), String> {
    let device = output(device).ok_or_else(|| t("No speakers found."))?;
    let config = device.default_output_config().map_err(|e| e.to_string())?;
    let (channels, rate) = (usize::from(config.channels()).max(1), config.sample_rate() as usize);
    let errors = waiting.clone();
    let on_error = move |error: cpal::Error| {
        if is_fatal(error.kind()) {
            errors.is_broken.store(true, Relaxed);
        }
    };
    let fill = move |count: usize, put: &mut dyn FnMut(usize, f32)| {
        let mut frames = waiting.frames.lock();
        let mut played = 0;
        for frame in 0..count / channels {
            let sound = frames.pop_front();
            played += usize::from(sound.is_some());
            let [left, right] = sound.unwrap_or_default();
            for channel in 0..channels {
                let value = match (channels, channel) {
                    (1, _) => (left + right) / 2.0,
                    (_, 0) => left,
                    (_, 1) => right,
                    _ => 0.0,
                };
                put(frame * channels + channel, value.clamp(-1.0, 1.0));
            }
        }
        waiting.played.fetch_add(played, Relaxed);
    };
    let stream = device.build_output_stream_raw(
        config.config(),
        config.sample_format(),
        move |data: &mut Data, _: &_| {
            let count = data.len();
            match data.sample_format() {
                SampleFormat::F32 => {
                    if let Some(out) = data.as_slice_mut::<f32>() { fill(count, &mut |i, v| out[i] = v) }
                }
                SampleFormat::I16 => {
                    if let Some(out) = data.as_slice_mut::<i16>() { fill(count, &mut |i, v| out[i] = (v * 32_767.0) as i16) }
                }
                SampleFormat::I32 => {
                    if let Some(out) = data.as_slice_mut::<i32>() { fill(count, &mut |i, v| out[i] = (v * 2_147_483_520.0) as i32) }
                }
                _ => (),
            }
        },
        on_error,
        None,
    );
    let stream = stream.map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    Ok((stream, rate))
}

/// Why playing stopped by itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ended {
    /// The end was reached.
    Done,
    /// The device is gone, headphones say: it has to be started again.
    Interrupted,
}

/// Plays an arrangement straight from its clips, without preparing a file first. Stops when dropped.
pub struct Player {
    waiting: Arc<Waiting>,
    is_stopped: Arc<AtomicBool>,
    start: usize,
    range: Range<usize>,
    loops: bool,
    /// Frames of the sound that pass with each frame of the device.
    pace: f64,
    mix: Arc<Mutex<Arc<Mix>>>,
}

pub struct Tune {
    pub mix: Arc<Mix>,
    pub start: usize,
    pub range: Range<usize>,
    pub loops: bool,
    pub speed: f64,
}

impl Player {
    /// Plays from `start` to the end of `range`, or round and round in it.
    pub fn play(tune: Tune, on_end: impl FnOnce(Ended) + Send + 'static) -> Result<Self, String> {
        let waiting = Arc::new(Waiting { frames: Mutex::default(), played: AtomicUsize::new(0), is_broken: AtomicBool::new(false) });
        let is_stopped = Arc::new(AtomicBool::new(false));
        let loops = tune.loops && tune.range.len() > SoundSource::RATE / 100;
        let (start, range, speed) = (tune.start, tune.range.clone(), tune.speed);
        let (ready, started) = mpsc::channel();
        let (own, stop) = (waiting.clone(), is_stopped.clone());
        let mix = Arc::new(Mutex::new(tune.mix.clone()));
        let heard = mix.clone();
        thread::spawn(move || {
            let (stream, rate) = match speak(None, own.clone()) {
                Ok(open) => open,
                Err(error) => return drop(ready.send(Err(error))),
            };
            let _ = ready.send(Ok(rate));
            if let Some(ended) = feed(&tune, &heard, loops, rate, &own, &stop) {
                drop(stream);
                on_end(ended);
            }
        });
        let rate = started.recv().unwrap_or_else(|_| Err(String::new()))?;
        Ok(Self { waiting, is_stopped, start, range, loops, pace: SoundSource::RATE as f64 / rate as f64 * speed, mix })
    }

    /// Goes on with another arrangement of the same length, in a moment.
    pub fn change(&self, mix: Arc<Mix>) {
        *self.mix.lock() = mix;
    }

    /// The frame being heard.
    pub fn position(&self) -> usize {
        let place = self.start + (self.waiting.played.load(Relaxed) as f64 * self.pace) as usize;
        if self.loops && place >= self.range.end {
            return self.range.start + (place - self.range.start) % self.range.len();
        }
        place.min(self.range.end)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.is_stopped.store(true, Relaxed);
    }
}

fn feed(tune: &Tune, mix: &Mutex<Arc<Mix>>, loops: bool, rate: usize, waiting: &Waiting, stop: &AtomicBool) -> Option<Ended> {
    const PIECE: usize = 4_096;
    let mut next = tune.start;
    let mut stretcher = (tune.speed != 1.0).then(|| Stretcher::new(tune.speed));
    let mut resampler = Resampler::new(SoundSource::RATE, rate, 2);
    let mut is_over = false;
    let volume = if trial::name().is_some() { 0.0 } else { 1.0 };
    loop {
        if stop.load(Relaxed) {
            return None;
        }
        if waiting.is_broken.load(Relaxed) {
            return Some(Ended::Interrupted);
        }
        let ready = waiting.frames.lock().len();
        if is_over && ready == 0 {
            return Some(Ended::Done);
        }
        if is_over || ready > rate / 6 {
            thread::sleep(Duration::from_millis(10));
            continue;
        }
        if next >= tune.range.end && loops {
            next = tune.range.start;
        }
        let count = PIECE.min(tune.range.end.saturating_sub(next));
        let mut sound = vec![0.0; count * 2];
        let now = mix.lock().clone();
        now.render(next, &mut sound);
        next += count;
        is_over = !loops && next >= tune.range.end;
        if let Some(stretcher) = &mut stretcher {
            let mut out = vec![];
            stretcher.process(&sound, is_over, &mut out);
            sound = out;
        }
        let mut out = vec![];
        resampler.process(&sound, &mut out);
        if is_over {
            resampler.finish(&mut out);
        }
        waiting.frames.lock().extend(out.chunks_exact(2).map(|f| [f[0] * volume, f[1] * volume]));
    }
}

/// The short sounds when listening starts and ends: two soft notes up, or down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    Start,
    End,
}

pub fn cue(cue: Cue, preferences: &Preferences) {
    if !preferences.plays_sounds || trial::name().is_some() {
        return;
    }
    let (device, volume) = (preferences.sound_device.clone(), preferences.sound_volume);
    thread::spawn(move || {
        let waiting = Arc::new(Waiting { frames: Mutex::default(), played: AtomicUsize::new(0), is_broken: AtomicBool::new(false) });
        let Ok((stream, rate)) = speak(device.as_deref(), waiting.clone()) else { return };
        let notes = if cue == Cue::Start { [784.0, 1174.7] } else { [1046.5, 698.5] };
        let sound = (0..rate * 22 / 100).map(|i| {
            let time = i as f32 / rate as f32;
            let note = |pitch: f32, from: f32| {
                let age = time - from;
                if age < 0.0 { 0.0 } else { (TAU * pitch * age).sin() * (age / 0.004).min(1.0) * (-age * 28.0).exp() }
            };
            [(note(notes[0], 0.0) + note(notes[1], 0.07)) * 0.35 * volume; 2]
        });
        waiting.frames.lock().extend(sound);
        while !waiting.frames.lock().is_empty() && !waiting.is_broken.load(Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
        // What was handed over last is still on its way to the ear.
        thread::sleep(Duration::from_millis(120));
        drop(stream);
    });
}
