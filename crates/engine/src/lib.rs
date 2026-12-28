//! Speech recognition and everything around models and sound files.

mod error;
mod ggml;
pub mod language;
pub mod media;
#[cfg(target_os = "macos")]
mod media_mac;
#[cfg(target_os = "macos")]
mod mlx;
pub mod store;
mod tiny;
mod worker;
pub mod writer;

pub use error::{Error, Result};
pub use worker::{Speech, Urgency};

use std::{
    collections::HashMap,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};
use outloud_core::Segment;

#[derive(Clone, Debug)]
pub struct DecodeOptions {
    /// Languages to choose from, as ISO 639-1 codes. Empty means any.
    pub languages: Vec<String>,
    /// The languages this person is known to speak. All are favoured alike over the rest of the world's,
    /// never one over another: what was spoken last says little about what is spoken now.
    pub familiar: Vec<String>,
    /// Names and terms likely to come up, or the text just before this audio.
    pub prompt: String,
    /// Splits the text into phrases with times. Dictation doesn't need it and is quicker without.
    pub timestamps: bool,
    /// Encode only as much of Whisper's 30 s window as there is audio. Quicker, slightly less accurate.
    pub short_window: bool,
    /// Seconds of silence after the audio in a short window. With 2 the model often said everything twice.
    pub room: f64,
    /// Leaves words from languages in Latin letters as they are, instead of spelling them in the alphabet of the rest.
    pub foreign: f32,
    /// Windows decoded side by side.
    pub batch: usize,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            languages: vec![],
            familiar: vec![],
            prompt: String::new(),
            timestamps: false,
            short_window: false,
            room: 6.0,
            foreign: 3.0,
            batch: 4,
        }
    }
}

/// Stops work from another thread.
#[derive(Clone, Debug, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Relaxed)
    }
    fn check(&self) -> Result<()> {
        if self.is_cancelled() { Err(Error::Cancelled) } else { Ok(()) }
    }
}

/// What was heard in some windows of a recording.
#[derive(Clone, Debug, Default)]
pub(crate) struct Heard {
    pub segments: Vec<Segment>,
    /// Samples heard in each language. Empty when the model doesn't say.
    pub languages: HashMap<String, usize>,
}

/// One loaded model, of whichever kind. It stays on one thread; `Speech` is the way to it from others.
struct Engine {
    model: Model,
    path: PathBuf,
}

enum Model {
    Ggml(ggml::Ggml),
    Tiny(tiny::Tiny),
    #[cfg(target_os = "macos")]
    Mlx(mlx::Mlx),
}

/// Whether ggml's models may run on the graphics card. Some drivers get them wrong without noticing.
static ON_GRAPHICS: AtomicBool = AtomicBool::new(true);

/// For models loaded from now on.
pub fn use_graphics(on: bool) {
    ON_GRAPHICS.store(on, Relaxed);
}

impl Engine {
    /// Loads the model and runs it once, so that the first real request doesn't pay for compiling shaders.
    fn load(path: &Path) -> Result<Self> {
        let on_graphics = ON_GRAPHICS.load(Relaxed);
        // A graphics card with too little memory or a bad driver fails here at the latest.
        Self::load_on(path, on_graphics).or_else(|error| match error {
            Error::Failed(_) if on_graphics && matches!(store::format(path), Ok(store::Format::Ggml(_))) => Self::load_on(path, false),
            other => Err(other),
        })
    }

    fn load_on(path: &Path, on_graphics: bool) -> Result<Self> {
        let model = match store::format(path)? {
            store::Format::Ggml(file) => Model::Ggml(ggml::Ggml::load(&file, on_graphics)?),
            store::Format::Tiny => Model::Tiny(tiny::Tiny::load(path)?),
            #[cfg(target_os = "macos")]
            store::Format::Mlx => Model::Mlx(mlx::Mlx::load(path)?),
            #[cfg(not(target_os = "macos"))]
            store::Format::Mlx => return Err(Error::MlxElsewhere(store::name(path))),
        };
        let mut engine = Self { model, path: path.to_path_buf() };
        let quiet = vec![0.0; 32_000];
        engine.decode(&quiet, &[0..quiet.len()], &DecodeOptions { short_window: true, ..Default::default() }, &Cancel::default())?;
        Ok(engine)
    }

    /// How many windows are worth decoding at once.
    #[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
    fn batch(&self, options: &DecodeOptions) -> usize {
        match &self.model {
            Model::Ggml(_) | Model::Tiny(_) => 1,
            #[cfg(target_os = "macos")]
            Model::Mlx(model) if model.batches() => options.batch.max(1),
            #[cfg(target_os = "macos")]
            Model::Mlx(_) => 1,
        }
    }

    fn decode(&mut self, samples: &[f32], windows: &[Range<usize>], options: &DecodeOptions, cancel: &Cancel) -> Result<Heard> {
        match &mut self.model {
            Model::Ggml(model) => model.decode(samples, windows, options, cancel),
            Model::Tiny(model) => model.decode(samples, windows, options, cancel),
            #[cfg(target_os = "macos")]
            Model::Mlx(model) => model.decode(samples, windows, options, cancel),
        }
    }
}

/// A piece of text with its place in the sound, in seconds. `text` starts with a space where a word does.
pub(crate) struct Piece {
    pub text: String,
    pub start: f64,
    pub end: f64,
}

/// Text with times: a new phrase after each sentence and each pause, and at a comma when it gets long.
pub(crate) fn phrases(pieces: impl IntoIterator<Item = Piece>, offset: f64, splits: bool) -> Vec<Segment> {
    let mut result = vec![];
    let (mut text, mut start, mut end) = (String::new(), 0.0, 0.0);
    let mut close = |text: &mut String, start: f64, end: f64| {
        let words = text.trim();
        if !words.is_empty() {
            result.push(Segment::new(offset + start, offset + end, words));
        }
        text.clear();
    };
    for piece in pieces {
        if splits
            && piece.text.starts_with(' ')
            && let Some(last) = text.chars().last()
        {
            let is_over = ".?!…".contains(last)
                || piece.start - end > 0.8
                || end - start > 6.0 && ",;:".contains(last)
                || end - start > 12.0;
            if is_over {
                close(&mut text, start, end);
            }
        }
        if text.is_empty() {
            start = piece.start;
        }
        text.push_str(&piece.text);
        end = piece.end.max(piece.start);
    }
    close(&mut text, start, end);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_end_with_sentences_and_pauses() {
        let piece = |text: &str, start: f64, end: f64| Piece { text: text.into(), start, end };
        let pieces = || [piece(" One", 0.0, 0.4), piece(".", 0.4, 0.4), piece(" Two", 0.5, 0.8), piece(" three", 2.0, 2.4)];
        let found = phrases(pieces(), 10.0, true);
        assert_eq!(found.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(), ["One.", "Two", "three"]);
        assert_eq!((found[1].start, found[1].end), (10.5, 10.8));
        assert_eq!(phrases(pieces(), 0.0, false).len(), 1);
    }
}
