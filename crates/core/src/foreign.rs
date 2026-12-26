//! Words borrowed from another language in the middle of a sentence.

use crate::text::{bare, is_punctuation};

/// `text`, with the words that `seen` had in Latin letters and `text` spells in another alphabet put back.
///
/// Two readings of the same speech often differ in just that: "deploy" on screen, then "деплой" typed.
/// What was on screen is what the speaker expects. Only words that sound alike are taken over.
pub fn keep(seen: &[String], text: &str) -> String {
    let words: Vec<&str> = text.split(' ').collect();
    if !seen.iter().any(|w| is_latin(w)) || words.iter().all(|w| is_latin(w)) || words.len() * seen.len() >= 250_000 {
        return text.to_string();
    }
    // The usual alignment of two texts, where changing the alphabet costs less than changing the word.
    let sounds: Vec<_> = words.iter().map(|w| sound(w)).collect();
    let heard: Vec<_> = seen.iter().map(|w| sound(w)).collect();
    let price = |i: usize, j: usize| {
        if bare(words[i]) == bare(&seen[j]) {
            0.0
        } else if alike(&sounds[i], &heard[j]) {
            0.3
        } else {
            1.5
        }
    };
    let mut costs = vec![vec![0.0f64; seen.len() + 1]; words.len() + 1];
    for i in 0..=words.len() {
        for j in 0..=seen.len() {
            costs[i][j] = if i == 0 || j == 0 {
                (i + j) as f64
            } else {
                (costs[i - 1][j - 1] + price(i - 1, j - 1)).min(costs[i - 1][j] + 1.0).min(costs[i][j - 1] + 1.0)
            };
        }
    }
    let mut result: Vec<String> = words.iter().map(|w| w.to_string()).collect();
    let (mut i, mut j) = (words.len(), seen.len());
    while i > 0 && j > 0 {
        if costs[i][j] == costs[i - 1][j - 1] + price(i - 1, j - 1) {
            i -= 1;
            j -= 1;
            if is_latin(&seen[j]) && !is_latin(words[i]) && alike(&sounds[i], &heard[j]) {
                result[i] = dress(&seen[j], words[i]);
            }
        } else if costs[i][j] == costs[i - 1][j] + 1.0 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    result.join(" ")
}

/// Whether a rewrite left the alphabet of `text`: a sure sign of a translation, even where words of two languages mix.
pub fn leaves_alphabet(text: &str, new: &str) -> bool {
    let share = |text: &str| {
        let letters = text.chars().filter(|c| c.is_alphabetic()).count();
        text.chars().filter(|c| c.is_alphabetic() && *c as u32 > 0x24F).count() as f64 / letters.max(1) as f64
    };
    let (before, after) = (share(text), share(new));
    before > 0.2 && after < 0.05 || before < 0.05 && after > 0.2
}

fn is_latin(word: &str) -> bool {
    let mut letters = word.chars().filter(|c| c.is_alphabetic()).peekable();
    letters.peek().is_some() && letters.all(|c| c.is_ascii())
}

/// The consonants, roughly as they sound: vowels are what alphabets disagree on most.
fn sound(word: &str) -> Vec<char> {
    let mut result = vec![];
    for c in any_ascii::any_ascii(&bare(word)).to_lowercase().chars() {
        if !c.is_ascii_alphabetic() || "aeiouyjhw".contains(c) {
            continue;
        }
        let c = match c {
            'c' | 'q' => 'k',
            'z' => 's',
            _ => c,
        };
        if result.last() != Some(&c) {
            result.push(c);
        }
    }
    result
}

/// Short words sound like too many others.
fn alike(a: &[char], b: &[char]) -> bool {
    if a.len() < 2 || b.len() < 2 {
        return false;
    }
    a == b || a.len() >= 3 && b.len() >= 3 && a.len().abs_diff(b.len()) <= 1 && distance(a, b) <= a.len().max(b.len()) / 3
}

/// Changes, insertions and deletions that turn one into the other.
pub fn distance<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, y) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = (diagonal + (x != y) as usize).min(up + 1).min(row[j] + 1);
            diagonal = up;
        }
    }
    row[b.len()]
}

/// `word` with the punctuation that `other` had around it.
fn dress(word: &str, other: &str) -> String {
    let inner = other.trim_start_matches(is_punctuation);
    let head = &other[..other.len() - inner.len()];
    let tail = &inner[inner.trim_end_matches(is_punctuation).len()..];
    format!("{head}{}{tail}", word.trim_matches(is_punctuation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_translation_leaves_the_alphabet() {
        let said = "Мне нужно сделать deploy на production и проверить pull request.";
        assert!(leaves_alphabet(said, "I need to deploy to production and check the pull request."));
        assert!(!leaves_alphabet(said, "Надо сделать deploy на production, проверить pull request"));
        assert!(!leaves_alphabet("Größe über alles", "Die Größe zählt"));
    }

    #[test]
    fn keeps_what_was_on_screen() {
        for (seen, text, expected) in [
            ("Мне нужно сделать Deploy na production", "Мне нужно сделать деплой на production.", "Мне нужно сделать Deploy на production."),
            ("Я написал email", "Я написал имейл, вчера.", "Я написал email, вчера."),
            ("обновить backend потому что", "Надо обновить бэкенд, потому что", "Надо обновить backend, потому что"),
            // Another word altogether, and text that needs nothing.
            ("Это good", "Это хорошо", "Это хорошо"),
            ("Wir haben ein Meeting", "Wir haben ein Treffen", "Wir haben ein Treffen"),
            ("", "Привет", "Привет"),
            ("Το server", "Το σέρβερ δεν δουλεύει", "Το server δεν δουλεύει"),
        ] {
            let seen: Vec<_> = seen.split_whitespace().map(String::from).collect();
            assert_eq!(keep(&seen, text), expected);
        }
    }
}
