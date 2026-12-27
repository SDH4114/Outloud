//! Names to expect, and phrases that type something longer.

use super::{
    parts::{Card, Chips, FolderRow, Icon, IconButton, Page, TextArea, TextField, ToggleRow},
    use_topic,
};
use crate::{
    app::{Topic, app},
    words::t,
};
use dioxus::prelude::*;
use outloud_core::snippets::Snippet;

#[component]
pub fn Words() -> Element {
    use_topic(Topic::Models);
    use_topic(Topic::Preferences);
    let mut word = use_signal(String::new);
    let p = app().preferences();
    let takes_hints = app().chosen_model().is_none_or(|m| m.takes_hints());
    let mut add = move || {
        app().add_word(&word());
        word.set(String::new());
    };
    let advice = if takes_hints {
        "Spell them the way they should be typed. Recognition will lean towards them."
    } else {
        "The model in use can’t be given words. They work with Whisper models."
    };
    rsx! {
        Page { title: t("Words"),
            div { class: "cards",
                Card { title: "Your words", footer: advice,
                    div { class: "row stretch",
                        TextField { label: t("Word"), hint: t("A name or a term"), value: word(), set: move |text| word.set(text), enter: move |()| add() }
                        button { disabled: word.read().trim().is_empty(), onclick: move |_| add(), {t("Add")} }
                    }
                    if !p.words.is_empty() {
                        div { class: "row",
                            Chips {
                                items: p.words.iter().map(|w| (w.clone(), w.clone())).collect::<Vec<_>>(),
                                remove: move |word: String| app().set(|p| p.words.retain(|w| *w != word)),
                            }
                        }
                    }
                }
                Card {
                    title: "Project",
                    footer: "File, type and function names are read from the code on this computer. The front window’s project is used when the app tells which one it is; otherwise the one chosen here.",
                    ToggleRow { title: "Expect names from the project I’m in", info: "", on: p.uses_project_words, set: move |on| app().set(|p| p.uses_project_words = on) }
                    FolderRow {
                        title: "Project", none: "Only the front window’s", folder: p.project.clone(), disabled: !p.uses_project_words,
                        set: move |folder: Option<std::path::PathBuf>| {
                            // Read now, so that the names are there for the next dictation.
                            folder.iter().for_each(|f| drop(app().words_of(f)));
                            app().set(|p| p.project = folder);
                        },
                    }
                }
                Card { title: "Snippets", footer: "Say the phrase on the left, alone or in a sentence, to type the text on the right.",
                    for (i, snippet) in p.snippets.iter().cloned().enumerate() {
                        div { key: "{i}", class: "row snippet",
                            TextField { label: t("Say"), hint: t("my address"), value: snippet.trigger, set: move |text| app().set(|p| p.snippets[i].trigger = text) }
                            Icon { name: "arrow-right" }
                            TextArea { label: t("Type"), hint: t("What to type"), value: snippet.text, set: move |text| app().set(|p| p.snippets[i].text = text) }
                            IconButton { icon: "trash-2", label: t("Delete"), onclick: move |_| app().set(|p| drop(p.snippets.remove(i))) }
                        }
                    }
                    div { class: "row",
                        button { onclick: move |_| app().set(|p| p.snippets.push(Snippet::new("", ""))), Icon { name: "plus", size: 14 } {t("Add a snippet")} }
                    }
                }
            }
        }
    }
}
