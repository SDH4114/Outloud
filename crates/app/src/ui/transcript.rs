//! One transcript, to read, copy and export.

use super::{
    library::{CopyButton, export_items, has_original, original_items, reveal_label},
    parts::{IconButton, MenuButton, Page},
};
use crate::{
    app::app,
    words::{self, count, t, tf},
};
use dioxus::prelude::*;
use outloud_core::{Entry, Kind, subtitles};

#[component]
pub fn Transcript(entry: Entry) -> Element {
    let is_file = entry.kind == Kind::File;
    let mut shows_times = use_signal(|| is_file);
    let title = entry.title.clone().unwrap_or_else(|| {
        if is_file { entry.source.clone().unwrap_or_else(|| t("File")) } else { words::date_and_time(entry.date) }
    });
    let text = entry.text();
    let plain = entry.output.clone().unwrap_or_else(|| subtitles::paragraphs(&entry.transcript));
    let mut details = vec![subtitles::clock(entry.duration)];
    details.extend(entry.transcript.language.as_deref().map(words::language));
    details.push(tf("%@ words", &[&count(text.split_whitespace().count())]));
    let details = details.join("  ·  ");
    let id = entry.id;
    let (named, exported, original) = (entry.clone(), entry.clone(), entry.clone());
    let tools = rsx! {
        if has_original(&entry) { MenuButton { icon: "folder", label: reveal_label(), items: move |()| original_items(&original) } }
        if is_file {
            IconButton { icon: "clock", label: t("Times"), class: if shows_times() { "on" } else { "" }, onclick: move |_| shows_times.toggle() }
        }
        IconButton { icon: "pencil", label: t("Rename…"), onclick: move |_| app().ask_to_rename(&named) }
        MenuButton { icon: "share", label: t("Export"), items: move |()| export_items(&exported) }
        IconButton { icon: "trash-2", label: t("Delete"), onclick: move |_| app().delete(id) }
        CopyButton { text: plain.clone(), label: t("Copy all") }
    };
    rsx! {
        Page { title: title.clone(), tools, back: move |()| app().view(|v| v.open = None),
            div { class: if shows_times() { "transcript timed" } else { "transcript" },
                h1 { "{title}" }
                p { class: "details", "{details}" }
                if text.is_empty() {
                    p { class: "details", {t("Nobody speaks in this file.")} }
                } else if shows_times() {
                    for (i, segment) in entry.transcript.segments.iter().enumerate() {
                        div { key: "{i}", class: "line", time { {subtitles::clock(segment.start)} } p { class: "said", "{segment.text}" } }
                    }
                } else {
                    for (i, text) in plain.split("\n\n").enumerate() { p { key: "{i}", class: "said", "{text}" } }
                }
            }
        }
    }
}
