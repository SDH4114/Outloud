//! Letters, punctuation, and putting pieces of text together.

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

pub fn is_punctuation(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Punctuation
}

/// `word` in lower case, without the punctuation around it.
pub fn bare(word: &str) -> String {
    word.to_lowercase().trim_matches(is_punctuation).to_string()
}

/// For searching: neither case nor accents matter.
pub fn fold(text: &str) -> String {
    text.nfd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).collect()
}

/// Chinese, Japanese and Thai, among others, are written without spaces.
fn is_unspaced(c: char) -> bool {
    matches!(c as u32,
        0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF // Thai, Lao, Burmese, Khmer
        | 0x3000..=0x30FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFF65) // Chinese, Japanese
}

pub fn join<S: AsRef<str>>(parts: impl IntoIterator<Item = S>) -> String {
    let mut text = String::new();
    for part in parts {
        let part = part.as_ref();
        let Some(next) = part.chars().next() else { continue };
        if text.chars().last().is_some_and(|last| !(is_unspaced(last) && is_unspaced(next))) {
            text.push(' ');
        }
        text.push_str(part);
    }
    text
}

/// The words of `text`, each with the space before it; a letter at a time where there are no spaces.
pub fn pieces(text: &str) -> Vec<String> {
    let mut result: Vec<String> = vec![];
    for word in text.split_whitespace() {
        let mut starts = true;
        for c in word.chars() {
            let after_unspaced = result.last().and_then(|p| p.chars().last()).is_some_and(is_unspaced);
            if starts || ((is_unspaced(c) || after_unspaced) && !is_combining_mark(c)) {
                result.push(if starts && !result.is_empty() { format!(" {c}") } else { c.to_string() });
            } else if let Some(last) = result.last_mut() {
                last.push(c);
            }
            starts = false;
        }
    }
    result
}
