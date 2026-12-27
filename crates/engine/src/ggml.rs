//! Models in ggml's formats, `.gguf` and whisper.cpp's `.bin`, on any system. A dozen kinds of them.

use crate::{Cancel, DecodeOptions, Error, Heard, Piece, Result, language, phrases};
use std::{ops::Range, path::Path};
use outloud_core::Segment;
use transcribe_cpp as cpp;
use transcribe_cpp::{Feature, TimestampKind};

pub struct Ggml {
    session: cpp::Session,
    languages: Vec<String>,
    is_whisper: bool,
    takes_prompt: bool,
    takes_vocabulary: bool,
    finest: TimestampKind,
}

fn failed(error: cpp::Error) -> Error {
    match error {
        cpp::Error::Aborted { .. } => Error::Cancelled,
        other => Error::Failed(other.to_string()),
    }
}

/// To be called before anything else of ggml's.
pub(crate) fn prepare() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        cpp::disable_logging();
        #[cfg(windows)]
        without_vulkan();
    });
}

/// Vulkan comes with the graphics driver. Where there is none, ggml's first call to it would end the program, so it's told
/// to leave it alone and use the processor.
#[cfg(windows)]
fn without_vulkan() {
    use std::ffi::{c_char, c_int, c_void};
    unsafe extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
    }
    unsafe extern "C" {
        // C keeps its own copy of the environment, which `std::env::set_var` doesn't reach.
        fn _putenv_s(name: *const c_char, value: *const c_char) -> c_int;
    }
    // SAFETY: both are given texts that end in a zero, and this runs once, before ggml reads the variable.
    unsafe {
        if LoadLibraryA(c"vulkan-1.dll".as_ptr()).is_null() {
            _putenv_s(c"GGML_DISABLE_VULKAN".as_ptr(), c"1".as_ptr());
        }
    }
}

impl Ggml {
    pub fn load(file: &Path, on_graphics: bool) -> Result<Self> {
        prepare();
        let backend = if on_graphics { cpp::Backend::Auto } else { cpp::Backend::Cpu };
        let options = cpp::ModelOptions { backend, ..Default::default() };
        let model = cpp::Model::load_with(file, &options).map_err(|e| Error::Failed(e.to_string()))?;
        let known = model.capabilities().map_err(failed)?;
        Ok(Self {
            languages: known.languages,
            is_whisper: model.arch().contains("whisper"),
            takes_prompt: model.supports(Feature::InitialPrompt),
            takes_vocabulary: model.supports(Feature::Vocabulary),
            finest: known.max_timestamp_kind,
            session: model.session().map_err(failed)?,
        })
    }

    pub fn decode(&mut self, samples: &[f32], windows: &[Range<usize>], options: &DecodeOptions, cancel: &Cancel) -> Result<Heard> {
        let mut heard = Heard::default();
        for window in windows {
            cancel.check()?;
            let clip = &samples[window.clone()];
            // Shorter than this there's nothing to hear, and some models refuse.
            if clip.len() < 1_600 {
                continue;
            }
            let (found, code) = self.read(clip, options)?;
            let offset = window.start as f64 / 16_000.0;
            heard.segments.extend(self.segments(found, offset, clip.len() as f64 / 16_000.0, options.timestamps));
            if let Some(code) = code {
                *heard.languages.entry(code).or_default() += window.len();
            }
        }
        Ok(heard)
    }

    fn read(&mut self, clip: &[f32], options: &DecodeOptions) -> Result<(cpp::Transcript, Option<String>)> {
        let allowed: Vec<&String> = options.languages.iter().filter(|l| self.languages.contains(l)).collect();
        if let [only] = allowed[..] {
            return Ok((self.run(clip, Some(only), options)?, Some(only.clone())));
        }
        let mut found = self.run(clip, None, options)?;
        let mut code = found.language.clone().filter(|l| !l.is_empty());
        if let Some(heard) = &code
            && !allowed.is_empty()
            && !allowed.contains(&heard)
        {
            // It heard a language nobody speaks here: the most confident reading in one of theirs, then.
            let mut best = f32::NEG_INFINITY;
            for language in allowed.iter().take(4) {
                let reading = self.run(clip, Some(language), options)?;
                let sure = confidence(&reading);
                if sure > best {
                    (best, found, code) = (sure, reading, Some(language.to_string()));
                }
            }
        }
        // Many models don't say what they heard.
        let code = code.or_else(|| match &self.languages[..] {
            [only] => Some(only.clone()),
            _ => language::guess(&found.text, &options.languages).map(|(code, _)| code.to_string()),
        });
        Ok((found, code))
    }

    fn run(&mut self, clip: &[f32], language: Option<&str>, options: &DecodeOptions) -> Result<cpp::Transcript> {
        let mut run = cpp::RunOptions { language: language.map(String::from), ..Default::default() };
        run.timestamps = match (options.timestamps, self.finest) {
            (false, _) => TimestampKind::None,
            // Whisper's own phrases are good, and its words cost another pass.
            (true, TimestampKind::Word | TimestampKind::Token) if !self.is_whisper => TimestampKind::Word,
            (true, TimestampKind::None) => TimestampKind::None,
            (true, _) => TimestampKind::Segment,
        };
        if !options.prompt.is_empty() {
            if self.takes_prompt {
                let hints = cpp::WhisperRunOptions { initial_prompt: Some(options.prompt.clone()), ..Default::default() };
                run.family = Some(cpp::RunExtension::Whisper(hints));
            } else if self.takes_vocabulary {
                run.vocabulary = options.prompt.split([',', '.', '\n']).map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
            }
        }
        self.session.run(clip, &run).or_else(|error| match error {
            // It stopped too early or began to repeat itself. What it had by then is better than nothing.
            cpp::Error::OutputTruncated { partial: Some(found), .. } | cpp::Error::OutputRepetition { partial: Some(found), .. } => Ok(*found),
            other => Err(failed(other)),
        })
    }

    fn segments(&self, found: cpp::Transcript, offset: f64, length: f64, splits: bool) -> Vec<Segment> {
        let seconds = |ms: i64| (ms as f64 / 1000.0).clamp(0.0, length);
        if splits && !self.is_whisper && !found.words.is_empty() {
            let pieces = found.words.iter().map(|w| Piece {
                text: format!(" {}", w.text.trim()),
                start: seconds(w.t0_ms),
                end: seconds(w.t1_ms),
            });
            return phrases(pieces, offset, true);
        }
        if splits && found.segments.iter().any(|s| s.t1_ms > 0) {
            let rows = found.segments.iter().filter(|s| !s.text.trim().is_empty());
            return rows.map(|s| Segment::new(offset + seconds(s.t0_ms), offset + seconds(s.t1_ms), s.text.trim())).collect();
        }
        let text = found.text.trim();
        if text.is_empty() { vec![] } else { vec![Segment::new(offset, offset + length, text)] }
    }
}

fn confidence(found: &cpp::Transcript) -> f32 {
    let sure: Vec<f32> = found.tokens.iter().map(|t| t.p).filter(|p| p.is_finite() && *p > 0.0).map(f32::ln).collect();
    if sure.is_empty() { f32::MIN } else { sure.iter().sum::<f32>() / sure.len() as f32 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Crashes instead of failing when ggml's `gguf_get_key` is mixed up with MLX's; see .cargo/config.toml.
    #[test]
    fn a_strange_gguf_file_is_refused() {
        let file = tempfile::Builder::new().suffix(".gguf").tempfile().unwrap();
        let mut data = b"GGUF\x03\0\0\0".to_vec();
        data.extend(0u64.to_le_bytes());
        data.extend(40u64.to_le_bytes());
        for i in 0..40 {
            let key = format!("something.long.enough.{i}");
            data.extend((key.len() as u64).to_le_bytes());
            data.extend(key.as_bytes());
            data.extend(8u32.to_le_bytes());
            data.extend(5u64.to_le_bytes());
            data.extend(b"value");
        }
        data.resize(data.len() + 64, 0);
        std::fs::write(file.path(), data).unwrap();
        assert!(Ggml::load(file.path(), true).is_err());
    }
}
