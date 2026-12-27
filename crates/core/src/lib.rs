//! Outloud's logic, apart from models, windows and the system, so that its tests take a second.

pub mod chunker;
pub mod cleanup;
pub mod foreign;
pub mod history;
pub mod inbox;
pub mod instructions;
pub mod keystrokes;
pub mod language_use;
pub mod live_text;
pub mod mix;
pub mod names;
pub mod press;
pub mod repetition;
pub mod resample;
pub mod snippets;
pub mod sound;
pub mod sound_edit;
pub mod stretch;
pub mod subtitles;
pub mod text;
pub mod transcript;
pub mod vocabulary;
pub mod version;

pub use history::{Entry, History, Kind};
pub use live_text::LiveText;
pub use mix::Mix;
pub use sound::{Loudness, SoundSource};
pub use sound_edit::SoundEdit;
pub use transcript::{Segment, Transcript};

/// What speech models listen to, in samples a second.
pub const SPEECH_RATE: usize = 16_000;
