//! Whisper's special tokens and its text tokenizer.

use crate::{Error, Result, language, store};
use serde_json::Value;
use std::{fs, path::Path};
use tokenizers::Tokenizer;

pub const END: u32 = 50257;
pub const START: u32 = 50258;

pub struct Tokens {
    text: Tokenizer,
    languages: u32,
    pub suppressed: Vec<u32>,
    /// Tokens that begin a word in Latin letters. Not the shortest: "na" and "to" are words in many alphabets.
    pub latin_word_starts: Vec<u32>,
}

impl Tokens {
    pub fn load(folder: &Path, vocabulary: usize) -> Result<Self> {
        let incomplete = || Error::ModelIncomplete(store::name(folder));
        let languages = match vocabulary {
            51_865 => 99,
            51_866 => 100,
            _ => return Err(Error::UnsupportedModel(store::name(folder))),
        };
        let file = tokenizer(folder, vocabulary).ok_or_else(incomplete)?;
        let text = Tokenizer::from_bytes(fs::read(file).map_err(|_| incomplete())?).map_err(|_| incomplete())?;
        // In the vocabulary a space is written Ġ; letters of other alphabets are bytes, none of them a–z alone.
        let is_latin_start = |id: &u32| {
            let word = text.id_to_token(*id).unwrap_or_default();
            word.strip_prefix('Ġ').is_some_and(|w| w.len() > 2 && w.bytes().all(|b| b.is_ascii_alphabetic()))
        };
        let latin_word_starts = (0..END).filter(is_latin_start).collect();
        let generation: Value =
            fs::read(folder.join("generation_config.json")).ok().and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default();
        let suppressed = generation["suppress_tokens"].as_array().into_iter().flatten().filter_map(Value::as_u64);
        let suppressed = suppressed.filter(|t| *t < vocabulary as u64).map(|t| t as u32).collect();
        Ok(Self { text, languages, suppressed, latin_word_starts })
    }

    pub fn transcribe(&self) -> u32 {
        START + self.languages + 2
    }
    fn start_of_previous(&self) -> u32 {
        START + self.languages + 4
    }
    pub fn no_speech(&self) -> u32 {
        START + self.languages + 5
    }
    pub fn no_timestamps(&self) -> u32 {
        START + self.languages + 6
    }
    pub fn first_timestamp(&self) -> u32 {
        START + self.languages + 7
    }

    pub fn of_language(&self, code: &str) -> Option<u32> {
        language::CODES[..self.languages as usize].iter().position(|c| *c == code).map(|i| START + 1 + i as u32)
    }
    pub fn all_languages(&self) -> Vec<u32> {
        (START + 1..=START + self.languages).collect()
    }
    pub fn language(&self, token: u32) -> Option<&'static str> {
        token.checked_sub(START + 1).filter(|i| *i < self.languages).map(|i| language::CODES[i as usize])
    }

    pub fn decode(&self, tokens: &[u32]) -> String {
        let words: Vec<u32> = tokens.iter().copied().filter(|t| *t < END).collect();
        self.text.decode(&words, false).unwrap_or_default()
    }

    /// `text` as context the model takes for something said earlier. Whisper keeps at most 223 tokens.
    pub fn prompt(&self, text: &str) -> Vec<u32> {
        if text.is_empty() {
            return vec![];
        }
        let Ok(found) = self.text.encode(format!(" {text}"), false) else { return vec![] };
        let ids: Vec<u32> = found.get_ids().iter().copied().filter(|t| *t < END).take(200).collect();
        if ids.is_empty() { ids } else { [vec![self.start_of_previous()], ids].concat() }
    }
}

/// Many converted models come without their tokenizer. It is the same for all models of a vocabulary size.
fn tokenizer(folder: &Path, vocabulary: usize) -> Option<std::path::PathBuf> {
    let has_same_words = |folder: &Path| {
        let config: Option<Value> = fs::read(folder.join("config.json")).ok().and_then(|d| serde_json::from_slice(&d).ok());
        config.is_some_and(|c| c.get("n_vocab").or(c.get("vocab_size")).and_then(Value::as_u64) == Some(vocabulary as u64))
    };
    let own = folder.join("tokenizer.json");
    if own.is_file() {
        return Some(own);
    }
    let others = store::all().into_iter().filter(|m| !m.is_ggml()).filter_map(|m| store::local(&m.id));
    others.filter(|f| has_same_words(f)).map(|f| f.join("tokenizer.json")).find(|f| f.is_file())
}
