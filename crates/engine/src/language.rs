//! Languages by their ISO 639-1 codes, and telling one from another by its text.

use whatlang::{Detector, Lang};

/// The languages Whisper knows, the best-known first, in the order of their tokens.
#[rustfmt::skip]
pub const CODES: [&str; 100] = [
    "en", "zh", "de", "es", "ru", "ko", "fr", "ja", "pt", "tr", "pl", "ca", "nl", "ar", "sv", "it", "id", "hi", "fi", "vi",
    "he", "uk", "el", "ms", "cs", "ro", "da", "hu", "ta", "no", "th", "ur", "hr", "bg", "lt", "la", "mi", "ml", "cy", "sk",
    "te", "fa", "lv", "bn", "sr", "az", "sl", "kn", "et", "mk", "br", "eu", "is", "hy", "ne", "mn", "bs", "kk", "sq", "sw",
    "gl", "mr", "pa", "si", "km", "sn", "yo", "so", "af", "oc", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "uz", "fo",
    "ht", "ps", "tk", "nn", "mt", "sa", "lb", "my", "bo", "tl", "mg", "as", "tt", "haw", "ln", "ha", "ba", "jw", "su", "yue",
];

/// Written in letters other than Latin ones.
const OWN_ALPHABET: &[&str] = &[
    "zh", "ru", "ko", "ja", "ar", "hi", "he", "uk", "el", "ta", "th", "ur", "bg", "ml", "te", "fa", "bn", "sr", "kn", "mk", "hy",
    "ne", "mn", "kk", "mr", "pa", "si", "km", "ka", "be", "tg", "sd", "gu", "am", "yi", "lo", "ps", "sa", "my", "bo", "as", "tt",
    "ba", "yue",
];

pub fn has_own_alphabet(code: &str) -> bool {
    OWN_ALPHABET.contains(&code)
}

/// The languages that can be told by their text, with the codes the recogniser has for them.
const RECOGNISED: &[(&str, Lang)] = &[
    ("ar", Lang::Ara), ("az", Lang::Aze), ("be", Lang::Bel), ("bg", Lang::Bul), ("ca", Lang::Cat), ("cs", Lang::Ces),
    ("da", Lang::Dan), ("de", Lang::Deu), ("el", Lang::Ell), ("en", Lang::Eng), ("es", Lang::Spa), ("et", Lang::Est),
    ("fa", Lang::Pes), ("fi", Lang::Fin), ("fr", Lang::Fra), ("he", Lang::Heb), ("hi", Lang::Hin), ("hr", Lang::Hrv),
    ("hu", Lang::Hun), ("hy", Lang::Hye), ("id", Lang::Ind), ("it", Lang::Ita), ("ja", Lang::Jpn), ("ka", Lang::Kat),
    ("ko", Lang::Kor), ("lt", Lang::Lit), ("lv", Lang::Lav), ("mk", Lang::Mkd), ("nl", Lang::Nld), ("no", Lang::Nob),
    ("pl", Lang::Pol), ("pt", Lang::Por), ("ro", Lang::Ron), ("ru", Lang::Rus), ("sk", Lang::Slk), ("sl", Lang::Slv),
    ("sr", Lang::Srp), ("sv", Lang::Swe), ("th", Lang::Tha), ("tr", Lang::Tur), ("uk", Lang::Ukr), ("vi", Lang::Vie),
    ("zh", Lang::Cmn),
];

/// The language of `text` among `codes`, or among all when there are none, and how sure that is, from 0 to 1.
/// `None` when one of `codes` can't be told by its text: the others would get its share.
pub fn guess<S: AsRef<str>>(text: &str, codes: &[S]) -> Option<(&'static str, f64)> {
    let known = |code: &str| RECOGNISED.iter().find(|(c, _)| *c == code).map(|(_, lang)| *lang);
    let allowed: Vec<Lang> = if codes.is_empty() {
        RECOGNISED.iter().map(|(_, lang)| *lang).collect()
    } else {
        codes.iter().map(|c| known(c.as_ref())).collect::<Option<_>>()?
    };
    let info = Detector::with_allowlist(allowed).detect(text)?;
    let (code, _) = RECOGNISED.iter().find(|(_, lang)| *lang == info.lang())?;
    Some((code, info.confidence()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_told_by_their_text() {
        assert_eq!(guess::<&str>("Мне нужно купить хлеб и молоко, а потом вернуться домой", &[]).unwrap().0, "ru");
        assert_eq!(guess("I need to buy some bread and go back home", &["en", "de"]).unwrap().0, "en");
        assert_eq!(guess("whatever", &["en", "haw"]), None);
        assert_eq!(guess("...", &["en", "de"]), None);
        assert!(OWN_ALPHABET.iter().all(|c| CODES.contains(c)));
    }
}
