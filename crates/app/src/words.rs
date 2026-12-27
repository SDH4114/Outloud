//! The interface's own words: English in the code, Russian beside it, and the names and dates that go with each.

use crate::{prefs::Language, sys};
use chrono::{DateTime, Datelike, Local, TimeZone, Timelike, Utc};
use std::{
    collections::HashMap,
    sync::{LazyLock, OnceLock},
};

static IS_RUSSIAN: OnceLock<bool> = OnceLock::new();

/// Settles the language for this run.
pub fn choose(language: Language) {
    let russian = match language {
        Language::System => sys::languages().first().is_some_and(|l| l == "ru"),
        chosen => chosen == Language::Ru,
    };
    let _ = IS_RUSSIAN.set(russian);
}

pub fn is_russian() -> bool {
    *IS_RUSSIAN.get().unwrap_or(&false)
}

/// Lines of `"English" = "Russian";`, the format that translators' tools know.
static RUSSIAN: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let mut found = HashMap::new();
    for line in include_str!("../assets/ru.strings").lines() {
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
});

pub fn t(text: &str) -> String {
    if !is_russian() {
        return text.into();
    }
    RUSSIAN.get(text).cloned().unwrap_or_else(|| text.into())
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

/// Languages' names: code, English, Russian.
static LANGUAGES: LazyLock<HashMap<&str, (&str, &str)>> = LazyLock::new(|| {
    include_str!("../assets/languages.tsv")
        .lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            Some((parts.next()?, (parts.next()?, parts.next()?)))
        })
        .collect()
});

pub fn language(code: &str) -> String {
    LANGUAGES.get(code).map_or_else(|| code.to_uppercase(), |(en, ru)| if is_russian() { ru.to_string() } else { en.to_string() })
}

pub fn language_in_english(code: &str) -> String {
    LANGUAGES.get(code).map_or_else(|| code.to_uppercase(), |(en, _)| en.to_string())
}

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const MONTHS_RU: [&str; 12] =
    ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];
const DAYS_RU: [&str; 7] = ["понедельник", "вторник", "среда", "четверг", "пятница", "суббота", "воскресенье"];

fn date(date: &DateTime<Local>) -> String {
    let month = date.month0() as usize;
    if is_russian() { format!("{} {}", date.day(), MONTHS_RU[month]) } else { format!("{} {}", MONTHS[month], date.day()) }
}

pub fn time(at: DateTime<Utc>) -> String {
    let at = at.with_timezone(&Local);
    format!("{}:{:02}", at.hour(), at.minute())
}

pub fn date_and_time(at: DateTime<Utc>) -> String {
    let local = at.with_timezone(&Local);
    let year = if local.year() == Local::now().year() { String::new() } else { format!(" {}", local.year()) };
    format!("{}{year}, {}", date(&local), time(at))
}

/// The day's name for a heading.
pub fn day(at: DateTime<Utc>) -> String {
    let at = at.with_timezone(&Local);
    let today = Local::now().date_naive();
    match (today - at.date_naive()).num_days() {
        0 => t("Today"),
        1 => t("Yesterday"),
        _ => {
            let weekday = at.weekday().num_days_from_monday() as usize;
            let year = if at.year() == today.year() { String::new() } else { format!(" {}", at.year()) };
            if is_russian() { format!("{}, {}{year}", DAYS_RU[weekday], date(&at)) } else { format!("{}, {}{year}", DAYS[weekday], date(&at)) }
        }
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
    if is_russian() { text.replace('.', ",") } else { text.into() }
}

pub fn percent(share: f64) -> String {
    format!("{:.0}{}", share * 100.0, if is_russian() { " %" } else { "%" })
}

pub fn size(megabytes: u64) -> String {
    let (mb, gb) = if is_russian() { ("МБ", "ГБ") } else { ("MB", "GB") };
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
            result.push(if is_russian() { '\u{a0}' } else { ',' });
        }
        result.push(digit);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_is_complete_and_keeps_its_places() {
        assert!(RUSSIAN.len() > 300);
        for (english, russian) in RUSSIAN.iter() {
            assert_eq!(english.matches("%@").count(), russian.matches("%@").count(), "{english}");
        }
    }
}
