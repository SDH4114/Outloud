//! TinyASR's models, which run in a program of their own, `outloud-tiny`: TinyASR is under the GPL, and Outloud isn't.

use crate::{Cancel, DecodeOptions, Error, Heard, Piece, Result, phrases};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, BufRead, BufReader, Write},
    ops::Range,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
};

#[derive(Serialize)]
struct Request<'a> {
    samples: usize,
    languages: &'a [String],
}

#[derive(Deserialize)]
struct Answer {
    language: Option<String>,
    words: Vec<Word>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Word {
    text: String,
    start: f64,
    end: f64,
    joins: bool,
}

pub struct Tiny {
    folder: PathBuf,
    helper: Helper,
}

struct Helper {
    process: Child,
    to: ChildStdin,
    from: BufReader<ChildStdout>,
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

/// Beside this program, wherever that is; tests run one folder deeper.
fn program() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?;
    let name = format!("outloud-tiny{}", std::env::consts::EXE_SUFFIX);
    own.ancestors().skip(1).take(2).map(|folder| folder.join(&name)).find(|f| f.is_file())
}

impl Helper {
    fn start(folder: &Path) -> io::Result<Self> {
        let program = program().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "outloud-tiny is missing"))?;
        let mut command = Command::new(program);
        command.arg(folder.join("models")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No black window.
            command.creation_flags(0x0800_0000);
        }
        let mut process = command.spawn()?;
        let (Some(to), Some(from)) = (process.stdin.take(), process.stdout.take()) else { return Err(io::ErrorKind::BrokenPipe.into()) };
        Ok(Self { process, to, from: BufReader::new(from) })
    }

    fn ask(&mut self, sound: &[f32], languages: &[String]) -> io::Result<Answer> {
        let mut message = serde_json::to_vec(&Request { samples: sound.len(), languages })?;
        message.push(b'\n');
        message.extend(sound.iter().flat_map(|s| s.to_le_bytes()));
        self.to.write_all(&message)?;
        self.to.flush()?;
        let mut line = String::new();
        self.from.read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    }
}

impl Tiny {
    pub fn load(folder: &Path) -> Result<Self> {
        let helper = Helper::start(folder).map_err(|e| Error::Failed(e.to_string()))?;
        Ok(Self { folder: folder.into(), helper })
    }

    pub fn decode(&mut self, samples: &[f32], windows: &[Range<usize>], options: &DecodeOptions, cancel: &Cancel) -> Result<Heard> {
        let mut heard = Heard::default();
        for window in windows {
            cancel.check()?;
            let sound = &samples[window.clone()];
            let answer = self.helper.ask(sound, &options.languages).or_else(|_| {
                // It has ended, perhaps killed for want of memory. Once more with a new one.
                self.helper = Helper::start(&self.folder)?;
                self.helper.ask(sound, &options.languages)
            });
            let answer = answer.map_err(|e| Error::Failed(e.to_string()))?;
            if let Some(error) = answer.error {
                return Err(Error::Failed(error));
            }
            let pieces = answer.words.into_iter().map(|w| Piece {
                text: if w.joins { w.text } else { format!(" {}", w.text) },
                start: w.start,
                end: w.end,
            });
            heard.segments.extend(phrases(pieces, window.start as f64 / 16_000.0, options.timestamps));
            if let Some(language) = answer.language {
                *heard.languages.entry(language).or_default() += window.len();
            }
        }
        Ok(heard)
    }
}
