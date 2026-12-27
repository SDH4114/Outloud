//! Models in MLX's format, on Apple silicon: Whisper and Parakeet TDT.

mod mel;
mod parakeet;
mod sampling;
mod tokens;
mod weights;
mod whisper;

use crate::{Cancel, DecodeOptions, Error, Heard, Result, store};
use mlx_rs::{Array, error::Exception};
use std::{fs, ops::Range, path::Path};

type Op<T> = std::result::Result<T, Exception>;

impl From<Exception> for Error {
    fn from(error: Exception) -> Self {
        Error::Failed(error.to_string())
    }
}

/// A number of the same type as `like`: a plain one would turn half precision into full.
fn number(value: f32, like: &Array) -> Op<Array> {
    Array::from(value).as_dtype(like.dtype())
}

pub enum Mlx {
    Whisper(Box<whisper::Whisper>),
    Parakeet(Box<parakeet::Parakeet>),
}

impl Mlx {
    pub fn load(folder: &Path) -> Result<Self> {
        mlx_rs::memory::set_cache_limit(512 << 20)?;
        let incomplete = |_| Error::ModelIncomplete(store::name(folder));
        let config = fs::read(folder.join("config.json")).map_err(incomplete)?;
        let config = serde_json::from_slice(&config).map_err(|_| Error::UnsupportedModel(store::name(folder)))?;
        Ok(if store::is_parakeet(&config) {
            Self::Parakeet(Box::new(parakeet::Parakeet::load(folder, &config)?))
        } else {
            Self::Whisper(Box::new(whisper::Whisper::load(folder, &config)?))
        })
    }

    /// Whether several windows at once are quicker than one by one.
    pub fn batches(&self) -> bool {
        matches!(self, Self::Whisper(_))
    }

    pub fn decode(&mut self, samples: &[f32], windows: &[Range<usize>], options: &DecodeOptions, cancel: &Cancel) -> Result<Heard> {
        match self {
            Self::Whisper(model) => model.decode(samples, windows, options, cancel),
            Self::Parakeet(model) => model.decode(samples, windows, options, cancel),
        }
    }
}
