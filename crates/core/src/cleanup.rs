//! Fixes that need no language model.

use crate::text::is_punctuation;

/// Sounds, not words, in the languages Whisper writes them down in. Real words stay, even
/// overused ones: "ну" and "like" can carry meaning.
const HESITATIONS: &[&str] = &[
    "um", "umm", "uh", "uhh", "uhm", "erm", "hmm", "mhm", "э", "ээ", "эээ", "эм", "эмм", "ммм", "хм", "гм", "äh", "ähm",
    "ehm", "euh", "ıı", "ııı", "əə", "əəə", "eee",
];

/// Phrases Whisper is known to make up over silence and music, from subtitles it learned on, and that
/// also turn up behind real words, in the silence at the end.
const ENDINGS: &[&str] = &[
    "субтитры сделал dimatorzok",
    "субтитры создавал dimatorzok",
    "продолжение следует",
    "редактор субтитров асемкин корректор аегорова",
    "altyazı mk",
];

/// More of them, which may well have been said when something else was too.
const INVENTIONS: &[&str] = &[
    "спасибо за просмотр",
    "thanks for watching",
    "thank you for watching",
    "please subscribe",
    "you",
    "izlədiyiniz üçün təşəkkürlər",
    "izlediğiniz için teşekkürler",
];

/// Languages where "um" is a word: a German at or around, a Portuguese one. There it stays.
const UM_IS_A_WORD: &[&str] = &["de", "pt", "is", "fo", "lb"];

/// `language` is what the text is in, if known.
pub fn remove_hesitations(text: &str, language: Option<&str>) -> String {
    let keeps_um = language.is_none_or(|l| UM_IS_A_WORD.contains(&l));
    let mut kept: Vec<String> = vec![];
    let mut capitalize_next = false;
    for word in text.split_whitespace() {
        let bare = crate::text::bare(word);
        if HESITATIONS.contains(&bare.as_str()) && !(keeps_um && bare == "um") {
            capitalize_next |= word.chars().next().is_some_and(char::is_uppercase);
            // "Um... so" keeps no dots; "that's it, um." keeps the full stop.
            if let Some(end) = word.chars().last().filter(|c| ".?!".contains(*c) && !word.ends_with(".."))
                && let Some(last) = kept.last_mut().filter(|l| l.ends_with(|c: char| c.is_alphanumeric() || c == ','))
            {
                *last = format!("{}{end}", last.trim_matches(','));
            }
            continue;
        }
        let mut letters = word.chars();
        kept.push(match letters.next() {
            Some(first) if capitalize_next => first.to_uppercase().chain(letters).collect(),
            _ => word.to_string(),
        });
        capitalize_next = false;
    }
    kept.join(" ")
}

/// Whether the whole text is one of the phrases the model makes up when nobody speaks.
pub fn is_invention(text: &str) -> bool {
    let text = words(text);
    ENDINGS.contains(&text.as_str()) || INVENTIONS.contains(&text.as_str())
}

/// Drops a made-up sentence from the end of what was really said.
pub fn remove_invented_ending(text: &str) -> &str {
    let end = text.trim_end_matches(|c: char| c.is_whitespace() || is_punctuation(c)).len();
    let Some((stop, mark)) = text[..end].char_indices().rfind(|(_, c)| ".?!…\n".contains(*c)) else { return text };
    let start = stop + mark.len_utf8();
    if ENDINGS.contains(&words(&text[start..]).as_str()) { text[..start].trim() } else { text }
}

fn words(text: &str) -> String {
    let letters: String = text.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == ' ').collect();
    letters.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hesitations() {
        for (input, expected) in [
            ("Um, so this works", "So this works"),
            ("Эээ, давай завтра", "Давай завтра"),
            ("Мы, эм, идём домой", "Мы, идём домой"),
            ("That's it, um.", "That's it."),
            ("Ну да, umbrella", "Ну да, umbrella"),
            ("um", ""),
        ] {
            assert_eq!(remove_hesitations(input, Some("en")), expected);
        }
        assert_eq!(remove_hesitations("Wir treffen uns, äh, um drei Uhr", Some("de")), "Wir treffen uns, um drei Uhr");
        assert_eq!(remove_hesitations("Tenho um carro", Some("pt")), "Tenho um carro");
        assert_eq!(remove_hesitations("Um die Ecke", None), "Um die Ecke");
    }

    #[test]
    fn inventions() {
        assert!(is_invention("Субтитры сделал DimaTorzok"));
        assert!(is_invention(" Thanks for watching!"));
        assert!(!is_invention("Thanks for watching the kids"));
        assert!(!is_invention(""));
    }

    #[test]
    fn invented_endings() {
        for (input, expected) in [
            ("Добавь ещё моделей. Продолжение следует...", "Добавь ещё моделей."),
            ("Всё. Субтитры сделал DimaTorzok", "Всё."),
            ("Напиши, что продолжение следует.", "Напиши, что продолжение следует."),
            ("Продолжение следует. А пока всё.", "Продолжение следует. А пока всё."),
            ("That’s it. Thanks for watching!", "That’s it. Thanks for watching!"),
            ("Привет", "Привет"),
            ("...", "..."),
            ("", ""),
        ] {
            assert_eq!(remove_invented_ending(input), expected);
        }
    }
}
