//! The sound as a picture to work on. Drag to select, click to go there, double-click for a phrase, scroll to move, pinch
//! or ⌘-scroll to zoom.

use super::use_topic;
use crate::app::{Topic, app};
use dioxus::{html::geometry::WheelDelta, html::input_data::MouseButton, prelude::*};
use std::{fmt::Write, ops::Range, time::Duration};
use talky_core::{
    SoundEdit, SoundSource,
    sound_edit::{clock, ruler_step},
};

const RULER: f64 = 26.0;

/// The frame being heard, for every frame on screen while playing.
pub fn use_head() -> Signal<usize> {
    let mut head = use_signal(|| app().desk.look(|s| s.head()));
    use_future(move || async move {
        let mut changes = crate::app::watch(Topic::Sound);
        loop {
            let (now, is_playing) = app().desk.look(|s| (s.head(), s.is_playing()));
            if now != *head.peek() {
                head.set(now);
            }
            if is_playing {
                tokio::time::sleep(Duration::from_millis(16)).await;
            } else if changes.changed().await.is_err() {
                return;
            }
        }
    });
    head
}

/// Where frames are on screen.
#[derive(Clone, PartialEq)]
struct Scale {
    visible: Range<usize>,
    count: usize,
    width: f64,
}

impl Scale {
    fn x(&self, frame: usize) -> f64 {
        (frame as f64 - self.visible.start as f64) / self.visible.len() as f64 * self.width
    }
    fn frame(&self, x: f64) -> usize {
        ((self.visible.start as f64 + x / self.width.max(1.0) * self.visible.len() as f64).max(0.0) as usize).min(self.count)
    }
}

/// Paths of bars that keep their place in the sound while it scrolls, so that nothing shimmers: ordinary ones, selected
/// ones, and those too loud.
fn bars(edit: &SoundEdit, scale: &Scale, selection: &Option<Range<usize>>, height: f64, bar: f64, gap: f64) -> [String; 3] {
    let mut paths = [String::new(), String::new(), String::new()];
    let step = ((scale.visible.len() as f64 / scale.width.max(1.0) * (bar + gap)) as usize).max(1);
    for index in scale.visible.start / step..=scale.visible.end / step {
        let from = index * step;
        if from >= edit.count() {
            break;
        }
        let found = edit.loudness(from..(from + step).min(edit.count()));
        // Between the peak and the average, as peaks alone make all speech look equally loud; and bent, so that quiet
        // sound can be seen too.
        let level = (0.55 * found.peak + 0.9 * found.level()).min(1.0).powf(0.6);
        let tall = (f64::from(level) * height).max(bar);
        let is_chosen = selection.as_ref().is_some_and(|s| s.start < from + step && from < s.end);
        let path = &mut paths[if found.peak > 1.0 { 2 } else { usize::from(is_chosen) }];
        // Drawn as lines with round ends, which are part of the height.
        let _ = write!(path, "M{:.1} {:.1}v{:.1}", scale.x(from) + bar / 2.0, (height - tall + bar) / 2.0, tall - bar + 0.01);
    }
    paths
}

/// Close up, the wave itself: to cut exactly where it's quiet.
fn line(edit: &SoundEdit, scale: &Scale, height: f64) -> String {
    let range = scale.visible.start..scale.visible.end.min(edit.count());
    let mut samples = vec![0.0; range.len() * 2];
    edit.render(range.start, &mut samples);
    let mut path = String::with_capacity(range.len() * 12);
    for (i, frame) in samples.chunks_exact(2).enumerate() {
        let value = f64::from((frame[0] + frame[1]) / 2.0).clamp(-1.0, 1.0);
        let _ = write!(path, "{}{:.2} {:.1}", if i == 0 { 'M' } else { 'L' }, scale.x(range.start + i), (1.0 - value) * height / 2.0);
    }
    path
}

/// Marks and their names.
fn ruler(scale: &Scale) -> Vec<(f64, String)> {
    let second = SoundSource::RATE as f64;
    let step = ruler_step(scale.visible.len() as f64 / second / (scale.width / 90.0).max(1.0));
    let decimals = if step < 0.1 { 2 } else { usize::from(step < 1.0) };
    // Counted, not added up, so that they don't drift.
    let first = (scale.visible.start as f64 / second / step) as usize;
    let last = (scale.visible.end as f64 / second / step) as usize + 1;
    (first..=last)
        .map(|mark| (mark as f64 * step * second).round() as usize)
        .map(|frame| (scale.x(frame), clock(frame, decimals)))
        .filter(|(x, _)| *x > -60.0 && *x < scale.width)
        .collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Drag {
    /// From the end that stays.
    Selecting { from: usize, is_edge: bool },
    Going,
}

#[component]
pub fn Wave() -> Element {
    use_topic(Topic::Sound);
    let mut size = use_signal(|| (0.0f64, 0.0f64));
    let mut drag = use_signal(|| None::<(Drag, f64)>);
    let mut cursor = use_signal(|| "text");
    let (edit, visible, selection) = app().desk.look(|s| (s.edit.clone(), s.visible.clone(), s.selection.clone()));
    let (width, height) = size();
    let scale = Scale { visible, count: edit.count(), width };
    let room = (height - RULER - 20.0).max(1.0);

    let edges = selection.clone().map(|s| (scale.x(s.start), scale.x(s.end)));
    // The end of the selection near the pointer, and the one that stays when it's dragged.
    let edge = {
        let selection = selection.clone();
        move |x: f64, y: f64| {
            let ((start, end), selection) = (edges?, selection.clone()?);
            let (from, to) = ((start - x).abs(), (end - x).abs());
            (y > RULER && from.min(to) < 6.0).then_some(if from < to { selection.end } else { selection.start })
        }
    };
    let (edge_down, edge_move) = (edge.clone(), edge);
    let (down_scale, move_scale, wheel_scale) = (scale.clone(), scale.clone(), scale.clone());
    let chosen = selection.clone();
    let down = move |e: PointerEvent| {
        if e.trigger_button() != Some(MouseButton::Primary) {
            return;
        }
        let place = e.element_coordinates();
        let frame = down_scale.frame(place.x);
        if place.y < RULER {
            drag.set(Some((Drag::Going, place.x)));
            app().desk.seek(frame);
        } else if let Some(from) = edge_down(place.x, place.y) {
            drag.set(Some((Drag::Selecting { from, is_edge: true }, place.x)));
        } else if e.modifiers().contains(Modifiers::SHIFT) {
            // From the farther end of the selection, or from the playhead.
            let from = chosen.as_ref().map_or_else(|| app().desk.look(|s| s.head()), |s| if frame < s.start.midpoint(s.end) { s.end } else { s.start });
            drag.set(Some((Drag::Selecting { from, is_edge: true }, place.x)));
            app().desk.select_between(from, frame);
        } else {
            drag.set(Some((Drag::Selecting { from: frame, is_edge: false }, place.x)));
        }
    };
    let moved = move |e: PointerEvent| {
        let place = e.element_coordinates();
        let Some((now, start)) = drag() else {
            let wanted = if place.y < RULER { "pointer" } else if edge_move(place.x, place.y).is_some() { "ew-resize" } else { "text" };
            if *cursor.peek() != wanted {
                cursor.set(wanted);
            }
            return;
        };
        // Past the side, the sound moves along.
        let beyond = if place.x < 0.0 { place.x } else { (place.x - move_scale.width).max(0.0) };
        if beyond != 0.0 {
            app().desk.scroll((beyond / move_scale.width * move_scale.visible.len() as f64 * 0.3) as isize);
        }
        let frame = move_scale.frame(place.x);
        match now {
            Drag::Going => app().desk.seek(frame),
            Drag::Selecting { from, is_edge } => {
                if is_edge || (place.x - start).abs() > 3.0 {
                    drag.set(Some((Drag::Selecting { from, is_edge: true }, start)));
                    app().desk.select_between(from, frame);
                }
            }
        }
    };
    let up = move |_: PointerEvent| {
        match drag.take() {
            // It never moved: a click.
            Some((Drag::Selecting { from, is_edge: false }, _)) => app().desk.go_to(from),
            // A repeat keeps to the new selection from now on.
            Some((Drag::Selecting { .. }, _)) if app().desk.look(|s| s.loops && s.is_playing()) => app().desk.play(),
            _ => (),
        }
    };
    let double = { let scale = scale.clone(); move |e: MouseEvent| app().desk.select_phrase(scale.frame(e.element_coordinates().x)) };
    let wheel = move |e: WheelEvent| {
        let (x, y) = match e.delta() {
            WheelDelta::Pixels(d) => (d.x, d.y),
            WheelDelta::Lines(d) => (d.x * 12.0, d.y * 12.0),
            WheelDelta::Pages(d) => (d.x * 400.0, d.y * 400.0),
        };
        let held = e.modifiers();
        if held.intersects(Modifiers::CONTROL | Modifiers::META | Modifiers::ALT) {
            app().desk.zoom((y * 0.01).exp(), wheel_scale.frame(e.element_coordinates().x));
        } else {
            let points = if x.abs() > y.abs() { x } else { y };
            app().desk.scroll((points / wheel_scale.width.max(1.0) * wheel_scale.visible.len() as f64) as isize);
        }
    };
    let is_close = (scale.visible.len() as f64) / width.max(1.0) < 12.0;
    let shade = edges.map(|(from, to)| (from.max(0.0), to.min(width))).filter(|(from, to)| to > from);
    let handles: Vec<f64> = edges.map(|(a, b)| vec![a, b]).unwrap_or_default().into_iter().filter(|x| (-1.0..=width + 1.0).contains(x)).collect();
    rsx! {
        div {
            class: "wave", "data-grab": "", style: "cursor:{cursor}",
            onresize: move |e| if let Ok(new) = e.get_content_box_size() { size.set((new.width, new.height)) },
            onpointerdown: down, onpointermove: moved, onpointerup: up, onpointercancel: move |_| drag.set(None), ondoubleclick: double, onwheel: wheel,
            if edit.count() > 0 && width > 0.0 {
                for (i, (x, name)) in ruler(&scale).into_iter().enumerate() { span { key: "{i}", class: "tick", style: "transform:translateX({x:.1}px)", "{name}" } }
                if let Some((from, to)) = shade { div { class: "shade", style: "left:{from:.1}px;width:{to - from:.1}px" } }
                svg { style: "top:{RULER + 10.0}px", width: "{width}", height: "{room}",
                    if is_close {
                        path { class: if selection.is_some() { "close chosen" } else { "close" }, d: line(&edit, &scale, room) }
                    } else {
                        for (class, d) in ["", "chosen", "loud"].into_iter().zip(bars(&edit, &scale, &selection, room, 2.0, 1.5)) { path { key: "{class}", class: "{class}", d } }
                    }
                }
                for (i, x) in handles.into_iter().enumerate() { div { key: "h{i}", class: "handle", style: "left:{x:.1}px" } }
                Head { scale: scale.clone(), is_dragged: drag().is_some() }
            }
        }
    }
}

#[component]
fn Head(scale: Scale, is_dragged: bool) -> Element {
    let head = use_head();
    let x = scale.x(head());
    use_effect(use_reactive!(|is_dragged| {
        // Reading it runs this again as it moves.
        head();
        if !is_dragged {
            app().desk.follow();
        }
    }));
    rsx! { if (-1.0..=scale.width + 1.0).contains(&x) { div { class: "head", style: "transform:translateX({x:.1}px)" } } }
}

/// The whole sound, small, with a frame around what the big picture shows. Drag the frame to move.
#[component]
pub fn Overview() -> Element {
    use_topic(Topic::Sound);
    let mut width = use_signal(|| 0.0f64);
    let mut grabbed = use_signal(|| None::<f64>);
    let (edit, visible, selection) = app().desk.look(|s| (s.edit.clone(), s.visible.clone(), s.selection.clone()));
    let all = edit.count().max(1);
    let scale = Scale { visible: 0..all, count: edit.count(), width: width() };
    let from = scale.x(visible.start);
    let length = (visible.len() as f64 / all as f64 * width()).max(8.0);
    let shown = visible.start;
    let go = { let scale = scale.clone(); move |x: f64, hold: f64| {
        let wanted = (x - hold) / scale.width.max(1.0) * all as f64;
        app().desk.scroll(wanted as isize - shown as isize);
    } };
    let slide = go.clone();
    rsx! {
        div {
            class: "overview", "data-grab": "", aria_hidden: "true",
            onresize: move |e| if let Ok(new) = e.get_content_box_size() { width.set(new.width) },
            onpointerdown: move |e| {
                // Held by where it was grabbed; a click elsewhere centres it there.
                let x = e.element_coordinates().x;
                let hold = if (from..=from + length).contains(&x) { x - from } else { length / 2.0 };
                grabbed.set(Some(hold));
                go(x, hold);
            },
            onpointermove: move |e| if let Some(hold) = grabbed() { slide(e.element_coordinates().x, hold) },
            onpointerup: move |_| grabbed.set(None), onpointercancel: move |_| grabbed.set(None),
            Whole { edit: edit.clone(), selection, width: width() }
            div { class: "frame", style: "left:{from.min(width() - length).max(0.0):.1}px;width:{length:.1}px" }
            Head { scale, is_dragged: true }
        }
    }
}

/// Apart from the frame, which moves all the time, so that it's drawn only when the sound changes.
#[component]
fn Whole(edit: SoundEdit, selection: Option<Range<usize>>, width: f64) -> Element {
    let scale = Scale { visible: 0..edit.count().max(1), count: edit.count(), width };
    rsx! {
        svg { width: "{width}", height: "32", style: "top:4px",
            if width > 0.0 {
                for (class, d) in ["", "chosen", "loud"].into_iter().zip(bars(&edit, &scale, &selection, 32.0, 1.0, 1.0)) { path { key: "{class}", class: "{class} fine", d } }
            }
        }
    }
}
