//! Saves an edited sound.

use crate::{Cancel, Error, Result, media, store};
use std::{
    cell::Cell,
    fs::{self, File},
    io::{self, BufWriter, Seek, Write},
    path::Path,
};
use outloud_core::{Mix, SoundSource};

/// What an edited sound can be saved as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Format {
    M4a,
    Wav,
    Flac,
    Mp3,
}

impl Format {
    /// Only macOS writes M4A and FLAC by itself, and nobody writes MP3.
    pub fn available() -> Vec<Format> {
        let all = [Format::M4a, Format::Wav, Format::Flac, Format::Mp3];
        let has_ffmpeg = media::ffmpeg().is_some();
        all.into_iter().filter(|f| *f == Format::Wav || has_ffmpeg || cfg!(target_os = "macos") && *f != Format::Mp3).collect()
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::M4a => "m4a",
            Format::Wav => "wav",
            Format::Flac => "flac",
            Format::Mp3 => "mp3",
        }
    }
}

/// Saves `mix`, replacing whatever is at `path` only once everything has been written.
pub fn write(mix: &Mix, path: &Path, format: Format, cancel: &Cancel, progress: &mut dyn FnMut(f64)) -> Result<()> {
    let unsaved = || Error::NotSaved(store::name(path));
    let folder = path.parent().filter(|f| !f.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let work = tempfile::Builder::new().prefix(".outloud-").tempdir_in(folder).map_err(|_| unsaved())?;
    let mut file = work.path().join(format!("sound.{}", format.extension()));
    let channels = if mix.is_mono() { 1 } else { 2 };
    let place = Cell::new(0);
    let mut stereo = vec![];
    let mut next = |out: &mut [f32]| {
        let at = place.get();
        let count = (out.len() / channels).min(mix.count() - at);
        if cancel.is_cancelled() {
            return 0;
        }
        stereo.resize(count * 2, 0.0);
        mix.render(at, &mut stereo);
        // Past full volume there is nothing; without this, loud peaks would wrap around in some formats.
        for (i, sample) in out[..count * channels].iter_mut().enumerate() {
            *sample = stereo[if channels == 1 { i * 2 } else { i }].clamp(-1.0, 1.0);
        }
        place.set(at + count);
        progress((at + count) as f64 / mix.count().max(1) as f64);
        count
    };
    #[cfg(target_os = "macos")]
    let done = matches!(format, Format::M4a | Format::Flac)
        && crate::media_mac::write(&file, format, SoundSource::RATE, channels, &mut next).is_some();
    #[cfg(not(target_os = "macos"))]
    let done = false;
    if !done {
        cancel.check()?;
        // The other way may have got somewhere before it failed.
        place.set(0);
        let wav = work.path().join("plain.wav");
        write_wav(&wav, SoundSource::RATE, channels, &mut next).map_err(|_| unsaved())?;
        cancel.check()?;
        if format == Format::Wav {
            file = wav;
        } else {
            let ffmpeg = media::ffmpeg().ok_or_else(unsaved)?;
            let how: &[&str] = match format {
                Format::Mp3 => &["-c:a", "libmp3lame", "-q:a", "2"],
                Format::M4a if channels == 1 => &["-c:a", "aac", "-b:a", "96k"],
                Format::M4a => &["-c:a", "aac", "-b:a", "192k"],
                _ => &[],
            };
            let status = media::command(&ffmpeg).args(["-nostdin", "-v", "error", "-y", "-i"]).arg(&wav).args(how).arg(&file).status();
            if !status.is_ok_and(|s| s.success()) {
                return Err(unsaved());
            }
        }
    }
    cancel.check()?;
    fs::rename(&file, path).map_err(|_| unsaved())
}

/// 24-bit WAV.
fn write_wav(path: &Path, rate: usize, channels: usize, next: &mut dyn FnMut(&mut [f32]) -> usize) -> io::Result<()> {
    let mut file = WavFile::create(path, rate, channels, 24)?;
    let mut samples = vec![0f32; 65_536 * channels];
    loop {
        match next(&mut samples) {
            0 => return file.finish(),
            frames => file.write(&samples[..frames * channels])?,
        }
    }
}

/// A WAV file written as sound comes in. Its header is kept up to date, so that a crash loses next to nothing.
pub struct WavFile {
    file: BufWriter<File>,
    bytes: u32,
    since_header: u32,
    bits: u16,
}

impl WavFile {
    pub fn create(path: &Path, rate: usize, channels: usize, bits: u16) -> io::Result<Self> {
        // Two recordings begun within a second have the same name; the first must not be written over.
        let mut file = BufWriter::with_capacity(1 << 18, File::create_new(path)?);
        let frame = channels as u32 * bits as u32 / 8;
        file.write_all(b"RIFF\x24\0\0\0WAVEfmt \x10\0\0\0\x01\0")?;
        file.write_all(&(channels as u16).to_le_bytes())?;
        file.write_all(&(rate as u32).to_le_bytes())?;
        file.write_all(&(rate as u32 * frame).to_le_bytes())?;
        file.write_all(&(frame as u16).to_le_bytes())?;
        file.write_all(&bits.to_le_bytes())?;
        file.write_all(b"data\0\0\0\0")?;
        Ok(Self { file, bytes: 0, since_header: 0, bits })
    }

    pub fn write(&mut self, samples: &[f32]) -> io::Result<()> {
        let size = self.bits as u32 / 8;
        let length = samples.len() as u32 * size;
        // The format counts its bytes in 32 bits.
        if self.bytes.checked_add(length + 64).is_none() {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let top = (1i64 << (self.bits - 1)) as f32;
        for sample in samples {
            let value = (sample * top).round().clamp(-top, top - 1.0) as i32;
            self.file.write_all(&value.to_le_bytes()[..size as usize])?;
        }
        self.bytes += length;
        self.since_header += length;
        if self.since_header > 1 << 16 {
            self.header()?;
        }
        Ok(())
    }

    fn header(&mut self) -> io::Result<()> {
        self.since_header = 0;
        self.file.seek(io::SeekFrom::Start(4))?;
        self.file.write_all(&(36 + self.bytes).to_le_bytes())?;
        self.file.seek(io::SeekFrom::Start(40))?;
        self.file.write_all(&self.bytes.to_le_bytes())?;
        self.file.seek(io::SeekFrom::End(0))?;
        self.file.flush()
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.header()
    }
}

/// Writes the lengths into the header of a `WavFile` that was never finished.
pub fn mend(path: &Path) -> io::Result<()> {
    let mut file = File::options().read(true).write(true).open(path)?;
    let mut header = [0; 44];
    io::Read::read_exact(&mut file, &mut header)?;
    let bytes = u32::try_from(file.metadata()?.len() - 44).unwrap_or(u32::MAX - 36);
    if &header[36..40] != b"data" || header[40..] != [0; 4] || bytes == 0 {
        return Ok(());
    }
    let frame = u32::from(header[32]).max(1);
    let bytes = bytes / frame * frame;
    file.seek(io::SeekFrom::Start(4))?;
    file.write_all(&(36 + bytes).to_le_bytes())?;
    file.seek(io::SeekFrom::Start(40))?;
    file.write_all(&bytes.to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use outloud_core::SoundEdit;

    #[test]
    fn what_is_saved_can_be_read_again() {
        let folder = tempfile::tempdir().unwrap();
        let samples = (0..96_000).map(|i| ((i / 2) as f32 * 0.05).sin() * 0.5).collect();
        let mix = Mix::new(SoundEdit::new(Arc::new(SoundSource::from_samples(samples))), "sound");
        for format in Format::available() {
            let path = folder.path().join(format!("звук.{}", format.extension()));
            std::fs::write(&path, "something older").unwrap();
            let mut last = 0.0;
            write(&mix, &path, format, &Cancel::default(), &mut |p| last = p).unwrap();
            assert_eq!(last, 1.0);
            let sound = media::sound(&path, &Cancel::default(), &mut |_| ()).unwrap();
            assert!(sound.count.abs_diff(48_000) < 4_000, "{format:?}: {}", sound.count);
            let level = sound.loudness(10_000..40_000).level();
            assert!((level - 0.3535).abs() < 0.01, "{format:?}: {level}");
            assert!(sound.is_mono);
            let speech = media::samples(&path, &Cancel::default()).unwrap();
            assert!(speech.len().abs_diff(16_000) < 1_400, "{format:?}: {}", speech.len());
        }
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), Format::available().len(), "nothing is left lying around");
    }

    #[test]
    fn a_recording_cut_off_by_a_crash_is_mended() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("a.wav");
        let mut file = WavFile::create(&path, 48_000, 1, 24).unwrap();
        file.write(&[0.5; 1000]).unwrap();
        file.file.flush().unwrap();
        std::mem::forget(file);
        let length = |path: &Path| u32::from_le_bytes(std::fs::read(path).unwrap()[40..44].try_into().unwrap());
        assert_eq!(length(&path), 0);
        mend(&path).unwrap();
        assert_eq!(length(&path), 3000);
        assert_eq!(media::sound(&path, &Cancel::default(), &mut |_| ()).unwrap().count, 1000);
    }

    #[test]
    fn whats_no_sound_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("notes.mp4");
        std::fs::write(&path, "just text ".repeat(100)).unwrap();
        assert!(matches!(media::samples(&path, &Cancel::default()), Err(Error::Unreadable(_) | Error::UnreadableWithoutFfmpeg(_))));
        let stop = Cancel::default();
        stop.cancel();
        assert_eq!(write(&Mix::default(), &path, Format::Wav, &stop, &mut |_| ()), Err(Error::Cancelled));
        assert!(std::fs::read_to_string(&path).unwrap().starts_with("just text"), "a cancelled export leaves the old file");
    }
}
