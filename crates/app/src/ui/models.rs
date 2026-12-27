//! The speech models as one table: on this computer first, then those to download.

use super::{
    Item, open_menu,
    parts::{Icon, IconButton, Info, MenuButton, Page, Progress, TextField, pick_folder},
    use_topic,
};
use crate::{
    app::{Topic, app, go},
    dialogs,
    models::State,
    words::{self, count, percent, size, t, tf},
};
use dioxus::prelude::*;
use outloud_engine::{store, store::SpeechModel};

#[derive(Clone, Copy, PartialEq)]
enum Order {
    /// As the catalogue lists them, then the user's own.
    Best,
    Accuracy,
    Speed,
    Size,
}

/// One to five; the more the better.
fn accuracy_level(model: &SpeechModel) -> Option<usize> {
    model.errors.map(|errors| 1 + [45.0, 35.0, 22.0, 15.0].iter().filter(|limit| errors <= **limit).count())
}
fn speed_level(model: &SpeechModel) -> Option<usize> {
    (model.speed > 0.0).then(|| 1 + [9.0, 20.0, 45.0, 60.0].iter().filter(|limit| model.speed >= **limit).count())
}

#[component]
pub fn Models() -> Element {
    use_topic(Topic::Models);
    use_topic(Topic::Preferences);
    use_topic(Topic::Files);
    use_topic(Topic::Dictation);
    let mut query = use_signal(String::new);
    let mut order = use_signal(|| Order::Best);
    // Another tool may have downloaded or deleted some.
    use_hook(|| go(|| app().find_models()));
    let wanted = query().trim().to_lowercase();
    let mut models: Vec<_> = app().models.all().into_iter().filter(|m| m.name.to_lowercase().contains(&wanted)).collect();
    // Smaller comes first. What was never measured goes last.
    let rank = |m: &SpeechModel| match order() {
        Order::Best => 0.0,
        Order::Accuracy => m.errors.unwrap_or(f64::MAX),
        Order::Speed => if m.speed > 0.0 { -m.speed } else { f64::MAX },
        Order::Size => m.megabytes as f64,
    };
    models.sort_by(|a, b| rank(a).total_cmp(&rank(b)));
    let (here, others): (Vec<_>, Vec<_>) = models.into_iter().partition(|m| app().models.path(&m.id).is_some());
    let head = move |name: &str, column: Order, class: &'static str| {
        rsx! {
            // Once more goes back to the best first.
            button { class: if order() == column { "plain {class} on" } else { "plain {class}" }, onclick: move |_| order.set(if order() == column { Order::Best } else { column }), {t(name)} }
        }
    };
    let add = move |()| {
        let mut items = vec![Item::new(t("From a file…"), "file-plus", || go(|| if let Some(file) = dialogs::pick_model() { app().add_model_at(file) }))];
        if cfg!(target_os = "macos") {
            items.push(Item::new(t("From a folder…"), "folder", || pick_folder(EventHandler::new(|f: Option<_>| if let Some(f) = f { app().add_model_at(f) }))));
        }
        items.push(Item::new(t("From Hugging Face…"), "download", || app().ask_for_repository()));
        items
    };
    let hint = if cfg!(target_os = "macos") {
        "Drop a GGUF or whisper.cpp file here to add it, or a folder with an MLX model of the Whisper or Parakeet kind."
    } else {
        "Drop a GGUF or whisper.cpp file here to add it."
    };
    rsx! {
        Page { title: t("Models"),
            Spoken {}
            div { class: "table",
                div { class: "top",
                    Icon { name: "search" }
                    TextField { label: t("Search models"), hint: t("Search models"), value: query(), set: move |text| query.set(text) }
                    if app().models.is_adding() { i { class: "busy" } }
                    MenuButton { icon: "plus", label: t("Add your own"), shows_label: true, items: add }
                }
                div { class: "heads",
                    span { {t(if cfg!(target_os = "macos") { "On this Mac" } else { "On this computer" })} }
                    {head("Accuracy", Order::Accuracy, "bars")}
                    {head("Speed", Order::Speed, "bars")}
                    {head("Size", Order::Size, "size")}
                    Info {
                        text: t("Accuracy: how few mistakes a model makes in recordings in several languages. Every model does better in widely spoken ones; for rarer ones take a more accurate model. One that knows only some languages is judged by those. Speed was measured on a MacBook Pro M3 Pro on battery. A dash means it was never measured."),
                    }
                }
                if here.is_empty() { p { class: "none", {t(if wanted.is_empty() { "Nothing yet. Download one below." } else { "Nothing matches" })} } }
                for model in here { ModelRow { key: "{model.id}", id: model.id.clone() } }
                if !others.is_empty() {
                    div { class: "heads second", span { {t("To download")} } }
                    for model in others { ModelRow { key: "{model.id}", id: model.id.clone() } }
                }
            }
            p { class: "footer", {t(hint)} }
        }
    }
}

/// What the user speaks, learned from their dictations.
#[component]
fn Spoken() -> Element {
    use_topic(Topic::History);
    let spoken = app().spoken();
    if spoken.is_empty() {
        return rsx! { p { class: "footer", {t("The languages you speak will appear here once you’ve dictated a few times.")} } };
    }
    rsx! {
        div { class: "spoken",
            div { class: "names",
                for (_i, language) in spoken.iter().take(4).enumerate() {
                    div { key: "{language.code}",
                        strong { {words::language(&language.code)} }
                        small { {tf("%@ · %@ words", &[&percent(language.share), &count(language.words)])} }
                    }
                }
            }
            div { class: "shares", aria_hidden: "true",
                for (i, language) in spoken.iter().take(4).enumerate() {
                    i { key: "{language.code}", style: "flex:{language.share} 0 5px;opacity:{1.0 - i as f64 * 0.28}" }
                }
            }
        }
    }
}

#[component]
fn ModelRow(id: String) -> Element {
    use_topic(Topic::Models);
    use_topic(Topic::Preferences);
    let Some(model) = app().models.all().into_iter().find(|m| m.id == id) else { return rsx! {} };
    let state = app().models.state(&id);
    let is_used = app().prefer(|p| p.model == id);
    // Files being transcribed keep the model they started with.
    let is_locked = app().files.is_running() || app().dictation.busy_with().is_some();
    let is_ready = matches!(state, State::Ready(_));
    let press = {
        let (id, state) = (id.clone(), state.clone());
        move || match state {
            State::Ready(_) if !is_used && !is_locked => app().use_model(&id),
            State::Missing | State::Failed(_) => app().use_model(&id),
            _ => (),
        }
    };
    let mark = match &state {
        State::Ready(_) if is_used => rsx! { span { class: "mark used", Icon { name: "check", size: 13 } } },
        State::Ready(_) => rsx! { span { class: "mark", Icon { name: "circle", size: 19 } } },
        State::Downloading(share) => rsx! { span { class: "ring", style: "--share:{share}" } },
        State::Unknown => rsx! { i { class: "busy" } },
        State::Missing => rsx! { span { class: "mark get", Icon { name: "circle-arrow-down", size: 19 } } },
        State::Failed(_) => rsx! { span { class: "mark bad", Icon { name: "refresh-cw", size: 17 } } },
    };
    let line = match &state {
        State::Downloading(share) => {
            tf(if app().models.is_wanted(&id) { "%@ downloaded, then it’s used" } else { "%@ downloaded" }, &[&percent(*share)])
        }
        State::Failed(reason) => reason.clone(),
        _ => t(&model.detail),
    };
    let is_standard = model.id == store::standard().id;
    let (delete, cancel, menu, named) = (model.clone(), id.clone(), model.clone(), press.clone());
    rsx! {
        div {
            class: if is_used { "model on" } else { "model" }, role: "button", tabindex: "0", aria_pressed: is_used,
            onclick: { let press = press.clone(); move |_| press() },
            onkeydown: move |e| if e.key() == Key::Enter { e.stop_propagation(); named() },
            oncontextmenu: move |event| if is_ready && !is_used && !is_locked {
                let (press, model) = (press.clone(), menu.clone());
                open_menu(&event, vec![
                    Item::new(t("Use"), "check", press),
                    Item::new(t("Delete"), "trash-2", move || app().ask_to_delete_model(&model)).danger(),
                ]);
            },
            {mark}
            div { class: "body",
                div { strong { "{model.name}" } if is_standard { span { class: "tag", {t("Recommended")} } } }
                small { class: if matches!(state, State::Failed(_)) { "bad" }, title: "{line}", "{line}" }
            }
            Bars { level: accuracy_level(&model) }
            Bars { level: speed_level(&model) }
            span { class: "size", {if model.megabytes == 0 { "—".into() } else { size(model.megabytes) }} }
            div { class: "action",
                if is_ready && !is_used {
                    IconButton { icon: "trash-2", label: t("Delete"), disabled: is_locked, onclick: move |_| app().ask_to_delete_model(&delete) }
                }
                if matches!(state, State::Downloading(_)) {
                    IconButton { icon: "x", label: t("Cancel"), onclick: move |_| app().cancel_download(&cancel) }
                }
            }
        }
    }
}

#[component]
fn Bars(level: Option<usize>) -> Element {
    match level {
        Some(level) => {
            let label = tf("%@ of 5", &[&level]);
            rsx! {
                span { class: "bars", role: "img", title: "{label}", aria_label: "{label}",
                    for i in 1..=5 { i { key: "{i}", class: if i <= level { "on" }, style: "height:{3.0 + i as f32 * 2.8}px" } }
                }
            }
        }
        None => rsx! { span { class: "bars", title: t("Not measured"), "—" } },
    }
}

/// Where a model stands, with the button that moves it along. For the first run.
#[component]
pub fn Status(id: String) -> Element {
    use_topic(Topic::Models);
    let get = { let id = id.clone(); move |_| app().download_model(&id) };
    match app().models.state(&id) {
        State::Unknown => rsx! { i { class: "busy" } },
        State::Ready(_) => rsx! { span { class: "good", Icon { name: "circle-check" } {t("Ready")} } },
        State::Missing => rsx! { button { class: "main", onclick: get, {t("Download")} } },
        State::Downloading(share) => rsx! { div { class: "downloading", Progress { share } span { {percent(share)} } } },
        State::Failed(reason) => rsx! { div { class: "failed", small { class: "bad", "{reason}" } button { onclick: get, {t("Try again")} } } },
    }
}
