/// What can go wrong, in words for whoever uses the app.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum Error {
    #[error("The model “{0}” is missing files.")]
    ModelIncomplete(String),
    #[error("“{0}” isn’t a speech model Outloud knows.")]
    UnsupportedModel(String),
    #[error("“{0}” is an MLX model. Those run only on Macs with Apple silicon; look for its GGUF version.")]
    MlxElsewhere(String),
    #[error("“{0}” can’t be found on Hugging Face.")]
    NotOnHub(String),
    #[error("Hugging Face can’t be reached.")]
    Offline,
    #[error("No model is loaded.")]
    NotLoaded,
    #[error("This file has no sound.")]
    NoAudio,
    #[error("“{0}” can’t be read. Installing ffmpeg adds support for more formats.")]
    UnreadableWithoutFfmpeg(String),
    #[error("“{0}” isn’t video or audio that can be read.")]
    Unreadable(String),
    #[error("“{0}” couldn’t be saved.")]
    NotSaved(String),
    #[error("Stopped.")]
    Cancelled,
    #[error("The model failed: {0}")]
    Failed(String),
}

pub type Result<T> = std::result::Result<T, Error>;
