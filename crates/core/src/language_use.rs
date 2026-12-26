//! How much someone speaks a language, going by what they dictated.

use crate::history::{Entry, Kind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub struct LanguageUse {
    /// ISO 639-1 code.
    pub code: String,
    pub words: usize,
    /// Share of all dictated words.
    pub share: f64,
}

/// How much was dictated in one language. Kept apart from the history, which forgets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Count {
    pub recordings: usize,
    pub words: usize,
}

/// Adds `entry` to `counts`, which go by language. Files don't count: they are other people's voices.
pub fn count(entry: &Entry, counts: &mut HashMap<String, Count>) {
    if entry.kind == Kind::File {
        return;
    }
    let Some(code) = &entry.transcript.language else { return };
    let count = counts.entry(code.clone()).or_default();
    count.recordings += 1;
    count.words += entry.transcript.text().split_whitespace().count();
}

/// The languages counted, the most spoken first. One heard once, or hardly ever, is left out:
/// it's as likely a mistake of recognition.
pub fn ranked(found: &HashMap<String, Count>) -> Vec<LanguageUse> {
    let total = found.values().map(|c| c.words).sum::<usize>().max(1) as f64;
    let mut result: Vec<_> = found
        .iter()
        .map(|(code, c)| (c.recordings, LanguageUse { code: code.clone(), words: c.words, share: c.words as f64 / total }))
        .filter(|(recordings, l)| *recordings >= 2 && l.share >= 0.03)
        .map(|(_, l)| l)
        .collect();
    result.sort_by(|a, b| b.words.cmp(&a.words).then(a.code.cmp(&b.code)));
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Segment, Transcript};

    fn of(said: &[(&str, Option<&str>, Kind)]) -> Vec<LanguageUse> {
        let mut counts = HashMap::new();
        for (text, language, kind) in said {
            let transcript = Transcript { segments: vec![Segment::new(0.0, 1.0, *text)], language: language.map(String::from) };
            count(&Entry::new(*kind, transcript, 1.0), &mut counts);
        }
        ranked(&counts)
    }

    #[test]
    fn languages_appear_once_spoken_more_than_once() {
        use Kind::Dictation as D;
        let mut said = vec![("привет как дела", Some("ru"), D), ("всё хорошо", Some("ru"), D), ("hello there", Some("en"), D)];
        assert_eq!(of(&said).iter().map(|l| l.code.as_str()).collect::<Vec<_>>(), ["ru"]);
        said.push(("see you later then my friend", Some("en"), D));
        let found = of(&said);
        assert_eq!(found.iter().map(|l| l.code.as_str()).collect::<Vec<_>>(), ["en", "ru"]);
        assert_eq!(found[0].words, 8);
        assert!((found.iter().map(|l| l.share).sum::<f64>() - 1.0).abs() < 1e-9);
    }

    #[test]
    fn files_and_silence_dont_count() {
        use Kind::*;
        assert!(of(&[("a b", Some("de"), File), ("c d", Some("de"), File), ("", None, Dictation), ("", None, Dictation)]).is_empty());
    }
}
