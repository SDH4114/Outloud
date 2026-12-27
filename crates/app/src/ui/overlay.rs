//! Floats over everything while recording, without ever taking the keyboard from the app in front.

use super::{
    parts::{Icon, Waveform},
    use_topic,
};
use crate::{
    app::{Topic, app},
    dictation::Phase,
    shell,
    prefs::{OverlayPosition, OverlayStyle},
    words::t,
};
use dioxus::prelude::*;

#[component]
pub fn Overlay() -> Element {
    use_hook(|| crate::trial::add_page(dioxus::desktop::window()));
    // Once this is drawn for the first time, the window gets hidden like the main one.
    use_future(|| async { shell::show_overlay() });
    use_topic(Topic::Dictation);
    use_topic(Topic::Voice);
    use_topic(Topic::Preferences);
    let shown = app().dictation.shown();
    let (style, position) = app().prefer(|p| (p.overlay, p.overlay_position));
    let is_shown = match shown.phase {
        // Something going wrong is worth showing even to those who want no overlay.
        Phase::Notice(_) => true,
        _ if style == OverlayStyle::Off => false,
        Phase::Listening => shown.is_settled,
        Phase::Idle => false,
        Phase::Finishing => true,
    };
    // What was there stays while it fades out.
    let mut last = use_signal(|| shown.clone());
    if is_shown {
        last.set(shown);
    }
    let shown = last.peek().clone();
    let badge = {
        let title = if shown.phase == Phase::Finishing {
            t(if shown.is_edit { "Editing" } else { "Finishing" })
        } else {
            let what = t(if shown.is_edit { "What to change?" } else if shown.is_inbox { "To inbox" } else { "Listening" });
            if shown.is_hands_free { what + &t(" · press again to finish") } else { what }
        };
        rsx! { span { class: "badge", i { class: if shown.phase == Phase::Finishing { "busy" } } "{title}" } }
    };
    // In letters; Chinese and Japanese ones take the room of two. The card grows from one line to four, then scrolls.
    let width: usize = shown.text.chars().map(|c| if c >= '\u{2E80}' { 2 } else { 1 }).sum();
    let lines = width.div_ceil(56).max(1);
    rsx! {
        div { class: if position == OverlayPosition::Top { "stage top" } else { "stage" },
            div { class: if is_shown { "bubble shown" } else { "bubble" }, role: "status",
                if let Phase::Notice(message) = &shown.phase {
                    div { class: "notice", Icon { name: "circle-alert" } "{message}" }
                } else if shown.text.is_empty() {
                    div { class: "short", {badge} Waveform { levels: shown.levels.to_vec() } }
                } else {
                    div { class: "long",
                        div { class: if lines > 4 { "said faded" } else { "said" }, style: "height:{lines.min(4) * 25}px", p { "{shown.text}" } }
                        div { class: "foot", {badge} Waveform { levels: shown.levels.to_vec() } }
                    }
                }
            }
        }
    }
}
