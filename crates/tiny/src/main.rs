//! outloud-tiny <folder with TinyASR's files>
//!
//! Reads requests from its input, one after another: a line of JSON, then the sound, 16 kHz mono, as 32-bit floats.
//! Answers each with a line of JSON. Ends when the input does.

use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, Read, Write},
    path::{Path, PathBuf},
};
use tinyasr::{DEFAULT_BEAM, Files, Models, Transcription, lid, lid::Mode};

/// More gains nothing, as the steps are small.
const THREADS: usize = 4;

#[derive(Deserialize)]
struct Request {
    samples: usize,
    /// Languages to choose from; empty means all that are here.
    languages: Vec<String>,
}

#[derive(Default, Serialize)]
struct Answer {
    /// `None` when nobody speaks.
    language: Option<String>,
    words: Vec<Word>,
    error: Option<String>,
}

#[derive(Serialize)]
struct Word {
    text: String,
    start: f32,
    end: f32,
    /// Written without a space in front.
    joins: bool,
}

struct Reader {
    folder: PathBuf,
    voice: Vec<u8>,
    ear: lid::Model,
    /// Those used so far, by the names of their files.
    models: HashMap<String, Models>,
}

fn unpack(file: &Path) -> Result<Vec<u8>, String> {
    let mut data = vec![];
    let read = File::open(file).and_then(|f| GzDecoder::new(f).read_to_end(&mut data));
    read.map_err(|e| format!("{}: {e}", file.display()))?;
    Ok(data)
}

/// The languages a file is for, from its name: `en-ru-uk.tzf.gz`.
fn languages(file: &str) -> impl Iterator<Item = &str> {
    file.strip_suffix(".tzf.gz").into_iter().flat_map(|name| name.split('-'))
}

/// "uz" of "uz-Cyrl".
fn base(code: &str) -> &str {
    code.split(['-', '_']).next().unwrap_or(code)
}

impl Reader {
    fn open(folder: &Path) -> Result<Self, String> {
        let voice = unpack(&folder.join("silero_vad.onnx.gz"))?;
        let mut ear = lid::Model::from_bytes(&unpack(&folder.join("tinylid.bin.gz"))?)?;
        ear.set_vad(&voice)?;
        ear.set_threads(THREADS);
        Ok(Self { folder: folder.into(), voice, ear, models: HashMap::new() })
    }

    /// Which of these is spoken; `None` when nobody speaks.
    fn language<'a>(&self, sound: &[f32], choice: &[&'a str]) -> Option<&'a str> {
        let speech = self.ear.speech(sound)?;
        if speech.is_empty() {
            return None;
        }
        if let [only] = choice {
            return Some(only);
        }
        let shares = self.ear.restrict(&self.ear.predict_parallel(&speech, Mode::Fast), choice);
        let ranked = self.ear.languages().iter().zip(shares).filter_map(|(code, share)| Some((choice.iter().find(|c| **c == base(code))?, share)));
        ranked.max_by(|a, b| a.1.total_cmp(&b.1)).map(|(code, _)| *code)
    }

    fn hear(&mut self, sound: &[f32], wanted: &[String]) -> Result<Answer, String> {
        // Looked up each time: another language may have been downloaded.
        let mut files: Vec<String> = fs::read_dir(&self.folder)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|name| languages(name).next().is_some())
            .collect();
        files.sort();
        let here: Vec<&str> = files.iter().flat_map(|f| languages(f)).collect();
        let mut choice: Vec<&str> = here.iter().copied().filter(|l| wanted.iter().any(|w| w == l)).collect();
        if choice.is_empty() {
            choice = here;
        }
        let Some(language) = self.language(sound, &choice) else { return Ok(Answer::default()) };
        let file = files.iter().find(|f| languages(f).any(|l| l == language)).ok_or_else(|| format!("no model for {language}"))?;
        if !self.models.contains_key(file) {
            let mut model = Models::load(Files { asr: &unpack(&self.folder.join(file))?, vad: &self.voice })?;
            model.set_threads(THREADS);
            self.models.insert(file.clone(), model);
        }
        let model = &self.models[file];
        // The first way of writing it that the model has: "sr" before "sr_latn".
        let codes = model.langs();
        let code = codes.iter().find(|c| base(c) == language).ok_or_else(|| format!("{file} lacks {language}"))?;
        let reading = Transcription::new(model, sound, &[code], DEFAULT_BEAM);
        let words = reading.flatten().map(|w| Word { text: w.text, start: w.start, end: w.end, joins: w.join }).collect();
        Ok(Answer { language: Some(language.into()), words, error: None })
    }
}

fn main() -> io::Result<()> {
    let folder = PathBuf::from(std::env::args_os().nth(1).ok_or(io::ErrorKind::InvalidInput)?);
    let mut reader = Reader::open(&folder);
    let (mut input, mut output) = (io::stdin().lock(), io::stdout().lock());
    let mut line = String::new();
    while input.read_line(&mut line)? > 0 {
        let request: Request = serde_json::from_str(&line)?;
        line.clear();
        let mut bytes = vec![0; request.samples * 4];
        input.read_exact(&mut bytes)?;
        let sound: Vec<f32> = bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let answer = match &mut reader {
            Ok(reader) => reader.hear(&sound, &request.languages),
            Err(error) => Err(error.clone()),
        };
        let answer = answer.unwrap_or_else(|error| Answer { error: Some(error), ..Default::default() });
        serde_json::to_writer(&mut output, &answer)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
