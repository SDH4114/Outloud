//! Reads the sound of an audio or video file: as 16 kHz mono for recognition, or in full quality for the editor.

use crate::{Cancel, Error, Result, store};
use std::{
    fs::File,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};
use symphonia::core::{
    codecs::audio::AudioDecoderOptions,
    errors::Error as MediaError,
    formats::{FormatOptions, TrackType, probe::Hint},
    io::MediaSourceStream,
    meta::MetadataOptions,
};
use outloud_core::{SPEECH_RATE, SoundSource, resample::Resampler};

/// What the file picker offers. Anything can be dropped: ffmpeg, if there is one, reads the rest.
pub const EXTENSIONS: [&str; 16] =
    ["mp4", "mov", "m4v", "mkv", "webm", "avi", "mp3", "m4a", "aac", "wav", "flac", "ogg", "opus", "aiff", "aif", "caf"];

/// Takes decoded sound of any rate and number of channels, and passes it on as wanted.
pub(crate) struct Sink<'a> {
    rate: usize,
    channels: usize,
    resampler: Option<(usize, Resampler)>,
    mixed: Vec<f32>,
    out: Vec<f32>,
    write: &'a mut dyn FnMut(&[f32]) -> io::Result<()>,
    pub frames: usize,
}

impl<'a> Sink<'a> {
    fn new(rate: usize, channels: usize, write: &'a mut dyn FnMut(&[f32]) -> io::Result<()>) -> Self {
        Self { rate, channels, resampler: None, mixed: vec![], out: vec![], write, frames: 0 }
    }

    pub fn push(&mut self, samples: &[f32], rate: usize, channels: usize) -> io::Result<()> {
        if rate == 0 || channels == 0 {
            return Ok(());
        }
        self.mixed.clear();
        mix(samples, channels, self.channels, &mut self.mixed);
        self.frames += samples.len() / channels;
        if self.resampler.as_ref().is_none_or(|(from, _)| *from != rate) {
            self.flush()?;
            self.resampler = Some((rate, Resampler::new(rate, self.rate, self.channels)));
        }
        self.out.clear();
        if let Some((_, resampler)) = &mut self.resampler {
            resampler.process(&self.mixed, &mut self.out);
        }
        (self.write)(&self.out)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.out.clear();
        if let Some((_, mut resampler)) = self.resampler.take() {
            resampler.finish(&mut self.out);
        }
        (self.write)(&self.out)
    }
}

/// To one or two channels, from however many there are.
fn mix(samples: &[f32], from: usize, to: usize, out: &mut Vec<f32>) {
    match (from, to) {
        _ if from == to => out.extend_from_slice(samples),
        (1, _) => out.extend(samples.iter().flat_map(|s| [*s, *s])),
        (_, 1) => out.extend(samples.chunks_exact(from).map(|f| f.iter().sum::<f32>() / from as f32)),
        (3, _) => out.extend(samples.chunks_exact(from).flat_map(|f| [f[0] + 0.7 * f[2], f[1] + 0.7 * f[2]].map(|s| s * 0.6))),
        (4, _) => out.extend(samples.chunks_exact(from).flat_map(|f| [f[0] + f[2], f[1] + f[3]].map(|s| s * 0.5))),
        _ => {
            let shares = shares(from);
            let scale = 1.2 / shares.iter().map(|s| s.0).sum::<f32>();
            out.extend(samples.chunks_exact(from).flat_map(|f| {
                let both = f.iter().zip(&shares).fold((0.0, 0.0), |sum, (s, share)| (sum.0 + s * share.0, sum.1 + s * share.1));
                [both.0 * scale, both.1 * scale]
            }));
        }
    }
}

/// How much of each channel goes to the left and to the right, in the usual order: left, right, middle, bass (left out),
/// and those behind and beside. Speech is mostly in the middle.
fn shares(channels: usize) -> Vec<(f32, f32)> {
    const FRONT: [(f32, f32); 3] = [(1.0, 0.0), (0.0, 1.0), (0.7, 0.7)];
    const BASS: (f32, f32) = (0.0, 0.0);
    const SIDES: [(f32, f32); 2] = [(0.7, 0.0), (0.0, 0.7)];
    match channels {
        5 => [&FRONT[..], &SIDES].concat(),
        6 => [&FRONT[..], &[BASS], &SIDES].concat(),
        7 => [&FRONT[..], &[BASS, (0.5, 0.5)], &SIDES].concat(),
        8 => [&FRONT[..], &[BASS], &SIDES, &SIDES].concat(),
        // Nobody knows what these are: nothing is lost, at least.
        _ => (0..channels).map(|i| if i % 2 == 0 { (1.0, 0.0) } else { (0.0, 1.0) }).collect(),
    }
}

pub fn samples(path: &Path, cancel: &Cancel) -> Result<Vec<f32>> {
    let mut samples = vec![];
    decode(path, SPEECH_RATE, 1, cancel, &mut |_| (), &mut |piece| {
        match piece {
            Some(piece) => samples.extend_from_slice(piece),
            None => samples.clear(),
        }
        Ok(())
    })?;
    Ok(samples)
}

/// The whole sound at 48 kHz in stereo. `progress` goes from 0 to 1, if the file can be read without ffmpeg.
pub fn sound(path: &Path, cancel: &Cancel, progress: &mut dyn FnMut(f64)) -> Result<SoundSource> {
    let unsaved = |_| Error::NotSaved(store::name(path));
    // The file has no name: nothing is left behind however the app ends.
    let mut file = BufWriter::with_capacity(1 << 20, tempfile::tempfile().map_err(unsaved)?);
    decode(path, SoundSource::RATE, 2, cancel, progress, &mut |piece| match piece {
        Some(piece) => file.write_all(bytes(piece)),
        None => {
            io::Seek::rewind(&mut file)?;
            file.get_ref().set_len(0)
        }
    })?;
    let file = file.into_inner().map_err(|e| unsaved(e.into_error()))?;
    let sound = SoundSource::from_file(&file).map_err(unsaved)?;
    if sound.count == 0 { Err(Error::NoAudio) } else { Ok(sound) }
}

fn bytes(samples: &[f32]) -> &[u8] {
    // SAFETY: any f32 is four valid bytes.
    unsafe { std::slice::from_raw_parts(samples.as_ptr().cast(), size_of_val(samples)) }
}

/// Gets decoded pieces; `None` means to forget them all, since another decoder starts over.
type Receive<'a> = dyn FnMut(Option<&[f32]>) -> io::Result<()> + 'a;

fn decode(path: &Path, rate: usize, channels: usize, cancel: &Cancel, progress: &mut dyn FnMut(f64), receive: &mut Receive) -> Result<()> {
    if !path.is_file() {
        return Err(Error::Unreadable(store::name(path)));
    }
    let mut failure = None;
    let mut heard = 0;
    #[cfg(target_os = "macos")]
    let decoders = [crate::media_mac::read, read_here];
    #[cfg(not(target_os = "macos"))]
    let decoders = [read_here];
    for read in decoders {
        receive(None).map_err(|_| Error::NotSaved(store::name(path)))?;
        let mut write = |piece: &[f32]| {
            heard += piece.len();
            receive(Some(piece))
        };
        let mut sink = Sink::new(rate, channels, &mut write);
        match read(path, &mut sink, cancel, progress) {
            Ok(()) => {
                sink.flush().map_err(|_| Error::NotSaved(store::name(path)))?;
                if heard > 0 {
                    return Ok(());
                }
                failure = Some(Error::NoAudio);
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(error @ Error::NotSaved(_)) => return Err(error),
            Err(error) => failure = Some(error),
        }
        heard = 0;
    }
    match ffmpeg() {
        Some(ffmpeg) => {
            receive(None).map_err(|_| Error::NotSaved(store::name(path)))?;
            read_with(&ffmpeg, path, rate, channels, cancel, receive)
        }
        None => Err(match failure {
            Some(Error::NoAudio) => Error::NoAudio,
            _ => Error::UnreadableWithoutFfmpeg(store::name(path)),
        }),
    }
}

/// Decodes without help from the system.
fn read_here(path: &Path, sink: &mut Sink, cancel: &Cancel, progress: &mut dyn FnMut(f64)) -> Result<()> {
    let unreadable = || Error::Unreadable(store::name(path));
    let file = File::open(path).map_err(|_| unreadable())?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&hint, stream, FormatOptions::default(), MetadataOptions::default())
        .map_err(|_| unreadable())?;
    let track = format.default_track(TrackType::Audio).ok_or(Error::NoAudio)?;
    let (id, length) = (track.id, track.num_frames);
    let parameters = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(unreadable)?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(parameters, &AudioDecoderOptions::default())
        .map_err(|_| unreadable())?;
    let mut samples: Vec<f32> = vec![];
    // Ends early in a file that was cut off: what there is of it is still worth having.
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != id {
            continue;
        }
        cancel.check()?;
        match decoder.decode(&packet) {
            Ok(decoded) => {
                samples.resize(decoded.samples_interleaved(), 0.0);
                decoded.copy_to_slice_interleaved(&mut samples);
                let (rate, channels) = (decoded.spec().rate() as usize, decoded.spec().channels().count());
                sink.push(&samples, rate, channels).map_err(|_| Error::NotSaved(store::name(path)))?;
                if let Some(length) = length.filter(|l| *l > 0) {
                    progress((sink.frames as f64 / length as f64).min(1.0));
                }
            }
            Err(MediaError::DecodeError(_)) => (),
            Err(_) => return Err(unreadable()),
        }
    }
    if sink.frames == 0 { Err(unreadable()) } else { Ok(()) }
}

/// An app started from the desktop doesn't get the terminal's search path, so the usual places are looked at too.
pub fn ffmpeg() -> Option<PathBuf> {
    let program = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    // Only whole paths: a bare one would mean whatever folder the app was started in.
    let searched = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).filter(|f| f.is_absolute()).collect::<Vec<_>>());
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from);
    usual.into_iter().chain(searched.unwrap_or_default()).map(|folder| folder.join(program)).find(|file| file.is_file())
}

pub(crate) fn command(program: &Path) -> Command {
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW, or a console flashes up.
    }
    command
}

fn read_with(ffmpeg: &Path, path: &Path, rate: usize, channels: usize, cancel: &Cancel, receive: &mut Receive) -> Result<()> {
    let unreadable = || Error::Unreadable(store::name(path));
    let full = std::path::absolute(path).map_err(|_| unreadable())?;
    let mut process = command(ffmpeg)
        // Local files only: a crafted playlist mustn't make ffmpeg fetch addresses.
        .args(["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(full)
        .args(["-map", "0:a:0", "-ar", &rate.to_string(), "-ac", &channels.to_string(), "-f", "f32le", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| unreadable())?;
    let (mut output, mut errors) = (process.stdout.take().expect("piped"), process.stderr.take().expect("piped"));
    let message = thread::spawn(move || {
        let mut text = vec![];
        let _ = errors.read_to_end(&mut text);
        String::from_utf8_lossy(&text).into_owned()
    });
    let mut buffer = vec![0f32; 1 << 16];
    let mut result = Ok(());
    let mut total = 0;
    'reading: loop {
        // Whole buffers but for the last, so that no sample is cut in two.
        let mut filled = 0;
        let raw = unsafe { std::slice::from_raw_parts_mut(buffer.as_mut_ptr().cast::<u8>(), buffer.len() * 4) };
        while filled < raw.len() {
            if cancel.is_cancelled() {
                result = Err(Error::Cancelled);
                break 'reading;
            }
            match output.read(&mut raw[filled..]) {
                Ok(0) | Err(_) => break,
                Ok(count) => filled += count,
            }
        }
        total += filled / 4;
        if filled < 4 {
            break;
        }
        if receive(Some(&buffer[..filled / 4])).is_err() {
            result = Err(Error::NotSaved(store::name(path)));
            break;
        }
    }
    if result.is_err() {
        let _ = process.kill();
    }
    let status = process.wait();
    let message = message.join().unwrap_or_default();
    result?;
    if !status.is_ok_and(|s| s.success()) {
        // ffmpeg's words for a file whose first audio stream doesn't exist.
        return Err(if message.contains("matches no streams") { Error::NoAudio } else { unreadable() });
    }
    if total == 0 { Err(Error::NoAudio) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channels_are_mixed() {
        let mixed = |samples: &[f32], from, to| {
            let mut out = vec![];
            mix(samples, from, to, &mut out);
            out
        };
        assert_eq!(mixed(&[0.2, 0.4], 1, 2), [0.2, 0.2, 0.4, 0.4]);
        assert_eq!(mixed(&[0.2, 0.4], 2, 1), [0.3]);
        assert_eq!(mixed(&[0.0, 0.0, 1.0, 0.0, 0.0, 0.0], 6, 2), [0.35, 0.35]);
    }
}
