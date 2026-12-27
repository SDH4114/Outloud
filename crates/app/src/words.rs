//! The interface's own words: English in the code, other languages in assets/strings, and the names and dates that go
//! with each.

use crate::{prefs::Language, sys};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

/// A language the interface speaks, and how dates and numbers are written in it. As in Unicode's own tables.
struct Speech {
    code: &'static str,
    strings: &'static str,
    /// A day, with its weekday, and with its year; `d`, `m`, `w` and `y` in braces.
    day: &'static str,
    weekday: &'static str,
    year: &'static str,
    months: &'static str,
    /// From Monday on.
    days: &'static str,
    comma: &'static str,
    thousands: &'static str,
    percent: &'static str,
    units: (&'static str, &'static str),
}

/// What the interface can be shown in: the setting, the code, and the language's own name.
pub const INTERFACES: [(Language, &str, &str); 10] = [
    (Language::Az, "az", "Azərbaycanca"),
    (Language::De, "de", "Deutsch"),
    (Language::En, "en", "English"),
    (Language::Es, "es", "Español"),
    (Language::Fr, "fr", "Français"),
    (Language::Pt, "pt", "Português (Brasil)"),
    (Language::Tr, "tr", "Türkçe"),
    (Language::Ru, "ru", "Русский"),
    (Language::Zh, "zh", "简体中文"),
    (Language::Ja, "ja", "日本語"),
];

macro_rules! speech {
    ($code:literal, $day:literal, $weekday:literal, $year:literal, $months:literal, $days:literal, $comma:literal, $thousands:literal, $percent:literal, $units:expr) => {
        Speech {
            code: $code, strings: include_str!(concat!("../assets/strings/", $code, ".strings")), day: $day, weekday: $weekday, year: $year,
            months: $months, days: $days, comma: $comma, thousands: $thousands, percent: $percent, units: $units,
        }
    };
}

const BYTES: (&str, &str) = ("MB", "GB");
static SPEECHES: [Speech; 10] = [
    Speech {
        code: "en", strings: "", day: "{m} {d}", weekday: "{w}, {m} {d}", year: "{m} {d}, {y}",
        months: "January|February|March|April|May|June|July|August|September|October|November|December",
        days: "Monday|Tuesday|Wednesday|Thursday|Friday|Saturday|Sunday", comma: ".", thousands: ",", percent: "{}%", units: BYTES,
    },
    speech!("ru", "{d} {m}", "{w}, {d} {m}", "{d} {m} {y}",
        "января|февраля|марта|апреля|мая|июня|июля|августа|сентября|октября|ноября|декабря",
        "понедельник|вторник|среда|четверг|пятница|суббота|воскресенье", ",", "\u{a0}", "{} %", ("МБ", "ГБ")),
    speech!("az", "{d} {m}", "{d} {m}, {w}", "{d} {m} {y}",
        "yanvar|fevral|mart|aprel|may|iyun|iyul|avqust|sentyabr|oktyabr|noyabr|dekabr",
        "bazar ertəsi|çərşənbə axşamı|çərşənbə|cümə axşamı|cümə|şənbə|bazar", ",", ".", "{}%", BYTES),
    speech!("de", "{d}. {m}", "{w}, {d}. {m}", "{d}. {m} {y}",
        "Januar|Februar|März|April|Mai|Juni|Juli|August|September|Oktober|November|Dezember",
        "Montag|Dienstag|Mittwoch|Donnerstag|Freitag|Samstag|Sonntag", ",", ".", "{} %", BYTES),
    speech!("es", "{d} de {m}", "{w}, {d} de {m}", "{d} de {m} de {y}",
        "enero|febrero|marzo|abril|mayo|junio|julio|agosto|septiembre|octubre|noviembre|diciembre",
        "lunes|martes|miércoles|jueves|viernes|sábado|domingo", ",", ".", "{} %", BYTES),
    speech!("fr", "{d} {m}", "{w} {d} {m}", "{d} {m} {y}",
        "janvier|février|mars|avril|mai|juin|juillet|août|septembre|octobre|novembre|décembre",
        "lundi|mardi|mercredi|jeudi|vendredi|samedi|dimanche", ",", "\u{202f}", "{} %", ("Mo", "Go")),
    speech!("ja", "{m}{d}日", "{m}{d}日 {w}", "{y}年{m}{d}日", "1月|2月|3月|4月|5月|6月|7月|8月|9月|10月|11月|12月",
        "月曜日|火曜日|水曜日|木曜日|金曜日|土曜日|日曜日", ".", ",", "{}%", BYTES),
    speech!("pt", "{d} de {m}", "{w}, {d} de {m}", "{d} de {m} de {y}",
        "janeiro|fevereiro|março|abril|maio|junho|julho|agosto|setembro|outubro|novembro|dezembro",
        "segunda-feira|terça-feira|quarta-feira|quinta-feira|sexta-feira|sábado|domingo", ",", ".", "{}%", BYTES),
    speech!("tr", "{d} {m}", "{d} {m} {w}", "{d} {m} {y}",
        "Ocak|Şubat|Mart|Nisan|Mayıs|Haziran|Temmuz|Ağustos|Eylül|Ekim|Kasım|Aralık",
        "Pazartesi|Salı|Çarşamba|Perşembe|Cuma|Cumartesi|Pazar", ",", ".", "%{}", BYTES),
    speech!("zh", "{m}{d}日", "{m}{d}日 {w}", "{y}年{m}{d}日", "1月|2月|3月|4月|5月|6月|7月|8月|9月|10月|11月|12月",
        "星期一|星期二|星期三|星期四|星期五|星期六|星期日", ".", ",", "{}%", BYTES),
];

static CHOSEN: OnceLock<&Speech> = OnceLock::new();

/// Settles the language for this run.
pub fn choose(language: Language) {
    let code = match INTERFACES.iter().find(|(l, ..)| *l == language) {
        Some((_, code, _)) => code.to_string(),
        // The first of the user's languages that is known here.
        None => sys::languages().into_iter().find(|l| SPEECHES.iter().any(|s| s.code == l)).unwrap_or_default(),
    };
    let _ = CHOSEN.set(SPEECHES.iter().find(|s| s.code == code).unwrap_or(&SPEECHES[0]));
}

fn speech() -> &'static Speech {
    CHOSEN.get().copied().unwrap_or(&SPEECHES[0])
}
pub fn code() -> &'static str {
    speech().code
}

static STRINGS: LazyLock<HashMap<String, String>> = LazyLock::new(|| read(speech().strings));

/// Lines of `"English" = "Translation";`, the format that translators' tools know.
fn read(strings: &str) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for line in strings.lines() {
        let mut parts = vec![];
        let mut open: Option<String> = None;
        let mut letters = line.chars();
        while let Some(letter) = letters.next() {
            match (&mut open, letter) {
                (None, '"') => open = Some(String::new()),
                (Some(_), '"') => parts.extend(open.take()),
                (Some(text), '\\') => text.push(match letters.next() {
                    Some('n') => '\n',
                    Some(other) => other,
                    None => '\\',
                }),
                (Some(text), letter) => text.push(letter),
                _ => (),
            }
        }
        if let [key, value] = &parts[..] {
            found.insert(key.clone(), value.clone());
        }
    }
    found
}

pub fn t(text: &str) -> String {
    STRINGS.get(text).cloned().unwrap_or_else(|| text.into())
}

/// `t` with its `%@` filled in, in order.
pub fn tf(text: &str, values: &[&dyn std::fmt::Display]) -> String {
    let mut result = String::new();
    let template = t(text);
    let mut parts = template.split("%@");
    result.push_str(parts.next().unwrap_or_default());
    for (i, part) in parts.enumerate() {
        if let Some(value) = values.get(i) {
            result.push_str(&value.to_string());
        }
        result.push_str(part);
    }
    result
}

/// Languages' names: a line for each, a column for each language of the interface.
static LANGUAGES: LazyLock<HashMap<&str, (&str, &str)>> = LazyLock::new(|| {
    let mut lines = include_str!("../assets/languages.tsv").lines();
    let own = lines.next().and_then(|heads| heads.split('\t').position(|h| h == speech().code)).unwrap_or(1);
    lines
        .filter_map(|line| {
            let names: Vec<_> = line.split('\t').collect();
            Some((*names.first()?, (*names.get(1)?, *names.get(own)?)))
        })
        .collect()
});

pub fn language(code: &str) -> String {
    LANGUAGES.get(code).map_or_else(|| code.to_uppercase(), |(_, own)| own.to_string())
}

pub fn language_in_english(code: &str) -> String {
    LANGUAGES.get(code).map_or_else(|| code.to_uppercase(), |(english, _)| english.to_string())
}

fn date(date: &DateTime<Local>, pattern: &str) -> String {
    let nth = |names: &'static str, i: u32| names.split('|').nth(i as usize).unwrap_or_default();
    pattern
        .replace("{d}", &date.day().to_string())
        .replace("{m}", nth(speech().months, date.month0()))
        .replace("{w}", nth(speech().days, date.weekday().num_days_from_monday()))
        .replace("{y}", &date.year().to_string())
}

pub fn time(at: DateTime<Utc>) -> String {
    let at = at.with_timezone(&Local);
    format!("{}:{:02}", at.hour(), at.minute())
}

pub fn date_and_time(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    let pattern = if local.year() == Local::now().year() { speech().day } else { speech().year };
    format!("{}, {}", date(&local, pattern), time(at))
}

/// The day's name for a heading.
pub fn day(at: DateTime<Utc>) -> String {
    let at = at.with_timezone(&Local);
    let today = Local::now().date_naive();
    match (today - at.date_naive()).num_days() {
        0 => t("Today"),
        1 => t("Yesterday"),
        _ => date(&at, if at.year() == today.year() { speech().weekday } else { speech().year }),
    }
}

/// For names of files: sorts well, and no system minds it.
pub fn stamp() -> String {
    Local::now().format("%Y-%m-%d %H.%M.%S").to_string()
}

pub fn from_system(time: std::time::SystemTime) -> DateTime<Utc> {
    let seconds = time.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    Utc.timestamp_opt(seconds as i64, 0).single().unwrap_or_default()
}

/// A number without needless zeros after the point.
pub fn decimal(value: f64, places: usize) -> String {
    let text = format!("{value:.places$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    text.replace('.', speech().comma)
}

pub fn percent(share: f64) -> String {
    speech().percent.replace("{}", &format!("{:.0}", share * 100.0))
}

pub fn size(megabytes: u64) -> String {
    let (mb, gb) = speech().units;
    match megabytes {
        0 => format!("< 1 {mb}"),
        1..1000 => format!("{megabytes} {mb}"),
        _ => format!("{} {gb}", decimal(megabytes as f64 / 1000.0, 2)),
    }
}

/// With thin spaces, so that long counts can be read.
pub fn count(number: usize) -> String {
    let digits = number.to_string();
    let mut result = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            result.push_str(speech().thousands);
        }
        result.push(digit);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_are_complete_and_keep_their_places() {
        let russian = read(SPEECHES[1].strings);
        assert!(russian.len() > 500);
        for speech in &SPEECHES[1..] {
            let own = read(speech.strings);
            for (english, text) in &russian {
                let text_here = own.get(english).unwrap_or_else(|| panic!("{}: {english}", speech.code));
                assert_eq!(english.matches("%@").count(), text_here.matches("%@").count(), "{}: {english}", speech.code);
                assert!(!text_here.is_empty() || text.is_empty(), "{}: {english}", speech.code);
            }
            assert_eq!(own.len(), russian.len(), "{}", speech.code);
        }
    }

    #[test]
    fn every_language_has_its_dates_and_names() {
        let table = include_str!("../assets/languages.tsv");
        assert!(table.lines().all(|l| l.split('\t').count() == 11 && !l.contains("\t\t")));
        for speech in &SPEECHES {
            assert_eq!((speech.months.split('|').count(), speech.days.split('|').count()), (12, 7), "{}", speech.code);
            assert!(table.lines().next().unwrap().split('\t').any(|c| c == speech.code));
            assert!(INTERFACES.iter().any(|(_, code, _)| *code == speech.code));
        }
    }
}
