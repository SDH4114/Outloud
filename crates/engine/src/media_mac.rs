//! Sound files through macOS, which knows more formats than anyone, and writes them too.

use crate::{Cancel, Error, Result, media::Sink, store, writer::Format};
use std::{
    ffi::c_void,
    os::unix::ffi::OsStrExt,
    path::Path,
    ptr::{null, null_mut},
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Description {
    rate: f64,
    format: u32,
    flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels: u32,
    bits: u32,
    reserved: u32,
}

/// A list of one buffer. The gap is where C aligns the pointer in the buffer's own structure.
#[repr(C)]
struct Buffers {
    count: u32,
    gap: u32,
    channels: u32,
    size: u32,
    data: *mut c_void,
}

type FileRef = *mut c_void;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn ExtAudioFileOpenURL(url: *const c_void, file: *mut FileRef) -> i32;
    fn ExtAudioFileCreateWithURL(
        url: *const c_void, kind: u32, format: *const Description, layout: *const c_void, flags: u32, file: *mut FileRef,
    ) -> i32;
    fn ExtAudioFileGetProperty(file: FileRef, property: u32, size: *mut u32, value: *mut c_void) -> i32;
    fn ExtAudioFileSetProperty(file: FileRef, property: u32, size: u32, value: *const c_void) -> i32;
    fn ExtAudioFileRead(file: FileRef, frames: *mut u32, buffers: *mut Buffers) -> i32;
    fn ExtAudioFileWrite(file: FileRef, frames: u32, buffers: *const Buffers) -> i32;
    fn ExtAudioFileDispose(file: FileRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFURLCreateFromFileSystemRepresentation(allocator: *const c_void, path: *const u8, length: isize, folder: u8) -> *const c_void;
    fn CFRelease(object: *const c_void);
}

const fn code(text: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*text)
}

/// Interleaved f32 samples.
fn plain(rate: f64, channels: u32) -> Description {
    let size = 4 * channels;
    Description {
        rate,
        format: code(b"lpcm"),
        flags: 1 | 8, // Float, packed.
        bytes_per_packet: size,
        frames_per_packet: 1,
        bytes_per_frame: size,
        channels,
        bits: 32,
        reserved: 0,
    }
}

struct Url(*const c_void);
impl Url {
    fn new(path: &Path) -> Option<Self> {
        let path = std::path::absolute(path).ok()?;
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: the bytes outlive the call, which copies them.
        let url = unsafe { CFURLCreateFromFileSystemRepresentation(null(), bytes.as_ptr(), bytes.len() as isize, 0) };
        // Not `then_some`: that would make one of nothing, and release it.
        (!url.is_null()).then(|| Self(url))
    }
}
impl Drop for Url {
    fn drop(&mut self) {
        // SAFETY: created by this type and released once.
        unsafe { CFRelease(self.0) }
    }
}

struct AudioFile(FileRef);
impl Drop for AudioFile {
    fn drop(&mut self) {
        // SAFETY: opened by this module and closed once.
        unsafe { ExtAudioFileDispose(self.0) };
    }
}

impl AudioFile {
    /// Ends the file. What is still to be written may fail only now.
    fn close(self) -> bool {
        let file = self.0;
        std::mem::forget(self);
        // SAFETY: opened by this module, and `drop` won't close it again.
        unsafe { ExtAudioFileDispose(file) == 0 }
    }

    fn get<T: Default>(&self, property: &[u8; 4]) -> Option<T> {
        let (mut value, mut size) = (T::default(), size_of::<T>() as u32);
        // SAFETY: `value` has room for `size` bytes, and T is the type documented for the property.
        let status = unsafe { ExtAudioFileGetProperty(self.0, code(property), &mut size, (&raw mut value).cast()) };
        (status == 0).then_some(value)
    }

    fn talk_in(&self, format: &Description) -> bool {
        // SAFETY: the property takes a stream description.
        unsafe { ExtAudioFileSetProperty(self.0, code(b"cfmt"), size_of::<Description>() as u32, (&raw const *format).cast()) == 0 }
    }
}

pub fn read(path: &Path, sink: &mut Sink, cancel: &Cancel, progress: &mut dyn FnMut(f64)) -> Result<()> {
    let unreadable = || Error::Unreadable(store::name(path));
    let url = Url::new(path).ok_or_else(unreadable)?;
    let mut file = null_mut();
    // SAFETY: both pointers are valid for the call.
    if unsafe { ExtAudioFileOpenURL(url.0, &mut file) } != 0 {
        return Err(unreadable());
    }
    let file = AudioFile(file);
    let format: Description = file.get(b"ffmt").ok_or_else(unreadable)?;
    let length: i64 = file.get(b"#frm").unwrap_or(0);
    let channels = format.channels.clamp(1, 32);
    if format.rate < 1000.0 || !file.talk_in(&plain(format.rate, channels)) {
        return Err(unreadable());
    }
    const FRAMES: u32 = 32_768;
    let mut samples = vec![0f32; (FRAMES * channels) as usize];
    loop {
        cancel.check()?;
        let mut frames = FRAMES;
        let mut buffers = Buffers { count: 1, gap: 0, channels, size: FRAMES * channels * 4, data: samples.as_mut_ptr().cast() };
        // SAFETY: the buffer holds `size` bytes.
        if unsafe { ExtAudioFileRead(file.0, &mut frames, &mut buffers) } != 0 {
            // A damaged end still leaves the beginning.
            return if sink.frames > 0 { Ok(()) } else { Err(unreadable()) };
        }
        if frames == 0 {
            return Ok(());
        }
        sink.push(&samples[..(frames * channels) as usize], format.rate.round() as usize, channels as usize)
            .map_err(|_| Error::NotSaved(store::name(path)))?;
        if length > 0 {
            progress((sink.frames as f64 / length as f64).min(1.0));
        }
    }
}

/// Writes interleaved samples, which `next` fills in; it returns how many frames there were.
pub fn write(path: &Path, format: Format, rate: usize, channels: usize, next: &mut dyn FnMut(&mut [f32]) -> usize) -> Option<()> {
    let url = Url::new(path)?;
    let (kind, wanted) = match format {
        Format::M4a => (b"m4af", Description { format: code(b"aac "), ..Default::default() }),
        // For lossless formats the flags say how many bits: 3 is 24.
        Format::Flac => (b"flac", Description { format: code(b"flac"), flags: 3, ..Default::default() }),
        Format::Wav | Format::Mp3 => return None,
    };
    let wanted = Description { rate: rate as f64, channels: channels as u32, ..wanted };
    let mut file = null_mut();
    // SAFETY: all pointers are valid for the call; 1 replaces an existing file.
    if unsafe { ExtAudioFileCreateWithURL(url.0, code(kind), &wanted, null(), 1, &mut file) } != 0 {
        return None;
    }
    let file = AudioFile(file);
    if !file.talk_in(&plain(rate as f64, channels as u32)) {
        return None;
    }
    let mut samples = vec![0f32; 32_768 * channels];
    let mut written = 0;
    loop {
        let frames = next(&mut samples);
        if frames == 0 {
            // On a full disk closing may claim success all the same, so what is there is read back.
            return (file.close() && readable(&url, rate, channels as u32) >= written).then_some(());
        }
        written += frames;
        let buffers = Buffers { count: 1, gap: 0, channels: channels as u32, size: (frames * channels * 4) as u32, data: samples.as_mut_ptr().cast() };
        // SAFETY: the buffer holds `frames` frames.
        if unsafe { ExtAudioFileWrite(file.0, frames as u32, &buffers) } != 0 {
            return None;
        }
    }
}

/// How many frames can be read from a file.
fn readable(url: &Url, rate: usize, channels: u32) -> usize {
    let mut file = null_mut();
    // SAFETY: both pointers are valid for the call.
    if unsafe { ExtAudioFileOpenURL(url.0, &mut file) } != 0 {
        return 0;
    }
    let file = AudioFile(file);
    if !file.talk_in(&plain(rate as f64, channels)) {
        return 0;
    }
    const FRAMES: u32 = 32_768;
    let mut samples = vec![0f32; (FRAMES * channels) as usize];
    let mut all = 0;
    loop {
        let mut frames = FRAMES;
        let mut buffers = Buffers { count: 1, gap: 0, channels, size: FRAMES * channels * 4, data: samples.as_mut_ptr().cast() };
        // SAFETY: the buffer holds `size` bytes.
        if unsafe { ExtAudioFileRead(file.0, &mut frames, &mut buffers) } != 0 || frames == 0 {
            return all;
        }
        all += frames as usize;
    }
}
