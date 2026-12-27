//! The tracks as a picture to work on. A clip is moved by its name bar, cut shorter and pulled longer by its sides, and
//! faded by the dots in its upper corners. Below the bar, drag to select time and click to go there. Scroll to move, pinch
//! or ⌘-scroll to zoom.

use super::{
    Item, open_menu,
    parts::{IconButton, MenuButton},
    sound::{item, perform},
    use_topic,
};
use crate::{
    app::{Topic, app},
    commands::Command,
    desk::{Phase, decibels, track_name},
    words::{t, tf},
};
use dioxus::{html::geometry::WheelDelta, html::input_data::MouseButton, prelude::*};
use std::{fmt::Write, ops::Range, time::Duration};
use outloud_core::{
    Loudness, Mix, SoundSource,
    mix::{Clip, Edge},
    sound_edit::{clock, gain, ruler_step},
};

/// A track is never lower than this; if they don't all fit, they scroll.
const LOWEST: f64 = 92.0;
/// The bar with a clip's name, to hold it by.
const BAR: f64 = 18.0;
/// How near the pointer has to be to an edge, and to what a dragged thing snaps to.
const NEAR: f64 = 6.0;
const SNAP: f64 = 9.0;

/// What is being dragged, for the line under the picture.
pub static HINT: GlobalSignal<Option<String>> = Signal::global(|| None);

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
    width: f64,
}

impl Scale {
    fn x(&self, frame: usize) -> f64 {
        (frame as f64 - self.visible.start as f64) / self.visible.len() as f64 * self.width
    }
    fn frame(&self, x: f64) -> usize {
        (self.visible.start as f64 + self.frames(x)).max(0.0) as usize
    }
    /// How much sound fits in this many points.
    fn frames(&self, points: f64) -> f64 {
        points / self.width.max(1.0) * self.visible.len() as f64
    }
    fn reach(&self) -> usize {
        self.frames(SNAP) as usize
    }
    /// Close up, the wave itself is drawn: to cut exactly where it's quiet.
    fn is_close(&self) -> bool {
        self.frames(1.0) < 12.0
    }
}

/// Paths of bars: ordinary ones, selected ones, and those too loud. `loudness` is asked about frames in `range`, which
/// starts at `x`; `phase` keeps bars in place while the sound is cut and scrolled, so that nothing shimmers.
struct Bars<'a> {
    range: Range<usize>,
    x: f64,
    phase: usize,
    per_point: f64,
    height: f64,
    bar: f64,
    gap: f64,
    selection: Option<Range<usize>>,
    loudness: &'a dyn Fn(Range<usize>) -> Loudness,
}

impl Bars<'_> {
    fn draw(self) -> [String; 3] {
        let mut paths = [String::new(), String::new(), String::new()];
        let step = ((self.per_point * (self.bar + self.gap)) as usize).max(1);
        let mut from = self.range.start;
        while from < self.range.end {
            let to = (from + step - (from + self.phase) % step).min(self.range.end);
            let found = (self.loudness)(from..to);
            // Between the peak and the average, as peaks alone make all speech look equally loud; and bent, so that quiet
            // sound can be seen too.
            let level = (0.55 * found.peak + 0.9 * found.level()).min(1.0).powf(0.6);
            let tall = (f64::from(level) * self.height).max(self.bar);
            let is_chosen = self.selection.as_ref().is_some_and(|s| s.start < to && from < s.end);
            let path = &mut paths[if found.peak > 1.0 { 2 } else { usize::from(is_chosen) }];
            // Drawn as lines with round ends, which are part of the height.
            let x = self.x + (from - self.range.start) as f64 / self.per_point + self.bar / 2.0;
            let _ = write!(path, "M{x:.1} {:.1}v{:.1}", (self.height - tall + self.bar) / 2.0, tall - self.bar + 0.01);
            from = to;
        }
        paths
    }
}

/// The wave of a clip between two of its frames.
fn line(clip: &Clip, range: Range<usize>, x: f64, per_point: f64, height: f64) -> String {
    let mut samples = vec![0.0; range.len() * 2];
    clip.render(range.start, &mut samples);
    let mut path = String::with_capacity(range.len() * 12);
    for (i, frame) in samples.chunks_exact(2).enumerate() {
        let value = f64::from((frame[0] + frame[1]) / 2.0).clamp(-1.0, 1.0);
        let _ = write!(path, "{}{:.2} {:.1}", if i == 0 { 'M' } else { 'L' }, x + i as f64 / per_point, (1.0 - value) * height / 2.0);
    }
    path
}

/// Marks and their names.
fn marks(scale: &Scale) -> Vec<(f64, String)> {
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

/// What lies under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    /// An end of the selection; the other one stays.
    Selection { fixed: usize },
    Side(u64, Edge),
    Fade(u64, Edge),
    Bar(u64),
    /// Anywhere else on a track.
    Lane,
}

impl Spot {
    fn cursor(self) -> &'static str {
        match self {
            Spot::Selection { .. } | Spot::Side(..) => "ew-resize",
            Spot::Fade(..) => "col-resize",
            Spot::Bar(_) => "grab",
            Spot::Lane => "text",
        }
    }
    fn clip(self) -> Option<u64> {
        match self {
            Spot::Side(clip, _) | Spot::Fade(clip, _) | Spot::Bar(clip) => Some(clip),
            _ => None,
        }
    }
}

/// Where a clip's dot for fading is: at the end of the fade, and inside the clip even without one.
fn dot(from: f64, to: f64, fade: f64, edge: Edge) -> f64 {
    let inset = fade.max(9.0).min((to - from) / 2.0);
    if edge == Edge::Start { from + inset } else { to - inset }
}

/// Everything needed to tell what a place on the picture means.
#[derive(Clone)]
struct Plan {
    scale: Scale,
    mix: Mix,
    selection: Option<Range<usize>>,
    lanes: Vec<u64>,
    row: f64,
}

impl Plan {
    fn lane(&self, y: f64) -> usize {
        ((y / self.row).max(0.0) as usize).min(self.mix.tracks.len().saturating_sub(1))
    }
    fn track(&self, y: f64) -> u64 {
        self.mix.tracks.get(self.lane(y)).map_or(0, |t| t.id)
    }
    /// The tracks between two places.
    fn between(&self, a: f64, b: f64) -> Vec<u64> {
        let (first, last) = (self.lane(a.min(b)), self.lane(a.max(b)));
        self.mix.tracks[first..=last].iter().map(|t| t.id).collect()
    }
    fn spot(&self, x: f64, y: f64) -> Spot {
        let Some(track) = self.mix.tracks.get(self.lane(y)) else { return Spot::Lane };
        let depth = y - self.lane(y) as f64 * self.row;
        if let Some(s) = &self.selection
            && depth > BAR
            && self.lanes.contains(&track.id)
        {
            let (from, to) = ((self.scale.x(s.start) - x).abs(), (self.scale.x(s.end) - x).abs());
            if from.min(to) < NEAR {
                return Spot::Selection { fixed: if from < to { s.end } else { s.start } };
            }
        }
        let mut nearest: Option<(f64, Spot)> = None;
        for clip in track.clips() {
            let (from, to) = (self.scale.x(clip.at), self.scale.x(clip.end()));
            if x < from - NEAR || x > to + NEAR {
                continue;
            }
            let is_inside = (from..=to).contains(&x);
            if depth <= BAR {
                if !is_inside {
                    continue;
                }
                if to - from > 40.0 {
                    for (edge, fade) in [(Edge::Start, clip.fade_in), (Edge::End, clip.fade_out)] {
                        let fade = fade as f64 / self.scale.frames(1.0);
                        if (dot(from, to, fade, edge) - x).abs() < NEAR {
                            return Spot::Fade(clip.id, edge);
                        }
                    }
                }
                return Spot::Bar(clip.id);
            }
            // Where two clips meet, each is held from its own side.
            for (edge, place) in [(Edge::Start, from), (Edge::End, to)] {
                let away = (place - x).abs() + if is_inside { 0.0 } else { NEAR };
                let near = NEAR.min((to - from) / 4.0);
                if (place - x).abs() < near && nearest.is_none_or(|(best, _)| away < best) {
                    nearest = Some((away, Spot::Side(clip.id, edge)));
                }
            }
        }
        nearest.map_or(Spot::Lane, |(_, spot)| spot)
    }
}

/// Something held by the pointer.
#[derive(Clone, Copy, PartialEq)]
struct Drag {
    what: Spot,
    /// Where it began, on screen and in the sound, and the height of a track then.
    x: f64,
    y: f64,
    frame: usize,
    row: f64,
    /// Whether it has gone far enough not to be a click.
    moves: bool,
    copies: bool,
    /// Whether the clip was picked before.
    was_chosen: bool,
}

/// The ruler, the tracks with their controls, and the playhead over them.
#[component]
pub fn Tracks() -> Element {
    use_topic(Topic::Sound);
    let mut width = use_signal(|| 0.0f64);
    let mut height = use_signal(|| 0.0f64);
    let mut drag = use_signal(|| None::<Drag>);
    let mut goes = use_signal(|| false);
    let mut under = use_signal(|| Spot::Lane);
    let mut guide = use_signal(|| None::<usize>);
    let (now, visible, phase, take) = app().desk.look(|s| (s.now.clone(), s.visible.clone(), s.phase.clone(), s.take.clone()));
    let is_ready = phase == Phase::Ready;
    let scale = Scale { visible, width: width() };
    let count = now.mix.tracks.len().max(1);
    let row = (height() / count as f64).floor().max(LOWEST);
    let fits = row * count as f64 <= height() + 1.0;
    let plan = Plan { scale: scale.clone(), mix: now.mix.clone(), selection: now.selection.clone(), lanes: now.lanes.clone(), row };

    let going = scale.clone();
    let go = move |x: f64| app().desk.seek(going.frame(x));
    let slide = go.clone();

    let (down_plan, down_chosen) = (plan.clone(), now.chosen.clone());
    let down = move |e: PointerEvent| {
        if e.trigger_button() != Some(MouseButton::Primary) || !is_ready {
            return;
        }
        let place = e.element_coordinates();
        let plan = &down_plan;
        let held = e.modifiers();
        let frame = plan.scale.frame(place.x);
        let mut what = plan.spot(place.x, place.y);
        let mut was_chosen = false;
        if let Spot::Bar(clip) = what {
            was_chosen = down_chosen.contains(&clip);
            if held.intersects(Modifiers::SHIFT | Modifiers::META | Modifiers::CONTROL) {
                return app().desk.choose(clip, true);
            }
            if !was_chosen {
                app().desk.choose(clip, false);
            }
        } else if what == Spot::Lane && held.contains(Modifiers::SHIFT) {
            // From the farther end of the selection, or from the playhead.
            let fixed = plan.selection.as_ref().map_or_else(|| app().desk.look(|s| s.head()), |s| if frame < s.start.midpoint(s.end) { s.end } else { s.start });
            app().desk.select_between(fixed, frame, None);
            what = Spot::Selection { fixed };
        }
        let copies = held.contains(Modifiers::ALT);
        drag.set(Some(Drag { what, x: place.x, y: place.y, frame, row: plan.row, moves: false, copies, was_chosen }));
    };

    let move_plan = plan.clone();
    let moved = move |e: PointerEvent| {
        let place = e.element_coordinates();
        let plan = &move_plan;
        let Some(mut held) = drag() else {
            let new = if is_ready { plan.spot(place.x, place.y) } else { Spot::Lane };
            if *under.peek() != new {
                under.set(new);
            }
            return;
        };
        let desk = &app().desk;
        if !held.moves {
            if (place.x - held.x).abs().max((place.y - held.y).abs()) <= 3.0 {
                return;
            }
            held.moves = true;
            drag.set(Some(held));
            if held.what.clip().is_some() {
                desk.grab();
            }
        } else if held.what.clip().is_some() && !desk.holds() {
            // Escape let go of it.
            return;
        }
        // Past the side, the sound moves along.
        let beyond = if place.x < 0.0 { place.x } else { (place.x - plan.scale.width).max(0.0) };
        if beyond != 0.0 {
            desk.scroll((plan.scale.frames(beyond) * 0.3) as isize);
        }
        let (frame, reach) = (plan.scale.frame(place.x), plan.scale.reach());
        match held.what {
            Spot::Lane => {
                let from = desk.snapped(held.frame, reach);
                desk.select_between(from, desk.snapped(frame, reach), Some(plan.between(held.y, place.y)));
            }
            Spot::Selection { fixed } => desk.select_between(fixed, desk.snapped(frame, reach), None),
            Spot::Bar(clip) => {
                let lanes = (place.y / held.row).floor() - (held.y / held.row).floor();
                // Not farther down than the first place under the last track.
                let lanes = (lanes as isize).min(count as isize);
                let by = (plan.scale.visible.start as f64 + plan.scale.frames(place.x)) as isize - held.frame as isize;
                guide.set(desk.drag_clips(by, lanes, held.copies, reach));
                let at = desk.look(|s| s.now.mix.clip(clip).map(|(_, c)| c.at).or_else(|| Some(s.now.mix.span(&s.now.chosen)?.start)));
                *HINT.write() = at.map(|at| tf("Starts at %@", &[&clock(at, 2)]));
            }
            Spot::Side(clip, edge) => {
                guide.set(desk.drag_edge(clip, edge, frame, reach));
                let length = desk.look(|s| s.now.mix.clip(clip).map(|(_, c)| c.len()));
                *HINT.write() = length.map(|l| tf("%@ long", &[&clock(l, 2)]));
            }
            Spot::Fade(clip, edge) => {
                let length = desk.look(|s| {
                    let place = s.now.mix.clip(clip)?.1.place();
                    Some(if edge == Edge::Start { frame.saturating_sub(place.start) } else { place.end.saturating_sub(frame) })
                });
                // Back at the corner there is none.
                let length = length.filter(|l| plan.scale.frames(12.0) < *l as f64).unwrap_or(0);
                desk.drag_fade(clip, edge, length);
                *HINT.write() = Some(tf("Fades for %@", &[&clock(length, 2)]));
            }
        }
    };

    let up_plan = plan.clone();
    let mut let_go = move || {
        guide.set(None);
        *HINT.write() = None;
        drag.take()
    };
    let up = move |e: PointerEvent| {
        let Some(held) = let_go() else { return };
        let desk = &app().desk;
        match held.what {
            Spot::Bar(clip) if !held.moves => {
                if held.was_chosen {
                    desk.choose(clip, false);
                }
            }
            what if what.clip().is_some() && held.moves => desk.release(),
            // It never moved: a click.
            _ if !held.moves && !e.modifiers().contains(Modifiers::SHIFT) => {
                desk.go_to(held.frame, Some(up_plan.track(held.y)));
            }
            // A repeat keeps to the new selection from now on.
            Spot::Lane | Spot::Selection { .. } if desk.look(|s| s.loops && s.is_playing()) => desk.play(),
            _ => (),
        }
    };
    let cancelled = move |_: PointerEvent| {
        if let_go().is_some() {
            app().desk.give_up();
        }
    };

    let double_plan = plan.clone();
    let double = move |e: MouseEvent| {
        let place = e.element_coordinates();
        if is_ready && double_plan.spot(place.x, place.y) == Spot::Lane {
            app().desk.select_phrase(double_plan.track(place.y), double_plan.scale.frame(place.x));
        }
    };
    let menu_plan = plan.clone();
    let chosen = now.chosen.clone();
    let context = move |e: MouseEvent| {
        if !is_ready {
            return e.prevent_default();
        }
        let place = e.element_coordinates();
        let (frame, track) = (menu_plan.scale.frame(place.x), menu_plan.track(place.y));
        let is_selected = menu_plan.selection.as_ref().is_some_and(|s| s.contains(&frame)) && menu_plan.lanes.contains(&track);
        let clip = menu_plan.mix.track(track).and_then(|t| t.clip_at(frame)).map(|c| c.id);
        let items = if is_selected {
            time_menu()
        } else if let Some(clip) = clip {
            if !chosen.contains(&clip) {
                app().desk.choose(clip, false);
            }
            clip_menu(frame)
        } else {
            app().desk.go_to(frame, Some(track));
            [Command::Paste, Command::Record, Command::AddFile, Command::CloseGap, Command::NewTrack].into_iter().filter_map(item).collect()
        };
        open_menu(&e, items);
    };
    let wheel_scale = scale.clone();
    let wheel = move |e: WheelEvent| {
        let (x, y) = match e.delta() {
            WheelDelta::Pixels(d) => (d.x, d.y),
            WheelDelta::Lines(d) => (d.x * 12.0, d.y * 12.0),
            WheelDelta::Pages(d) => (d.x * 400.0, d.y * 400.0),
        };
        let held = e.modifiers();
        if held.intersects(Modifiers::CONTROL | Modifiers::META | Modifiers::ALT) {
            e.prevent_default();
            app().desk.zoom((y * 0.01).exp(), wheel_scale.frame(e.element_coordinates().x));
        } else if x.abs() > y.abs() || held.contains(Modifiers::SHIFT) || fits {
            // Up and down moves along the sound too, unless there are tracks to scroll to.
            e.prevent_default();
            let points = if x.abs() > y.abs() { x } else { y };
            app().desk.scroll(wheel_scale.frames(points) as isize);
        }
    };

    let cursor = match drag() {
        Some(Drag { what: Spot::Bar(_), copies: true, .. }) => "copy",
        Some(Drag { what: Spot::Bar(_), .. }) => "grabbing",
        Some(held) => held.what.cursor(),
        None => under().cursor(),
    };
    let hot = drag().map_or_else(|| under().clip(), |d| d.what.clip());
    let shade = now.selection.clone().map(|s| (scale.x(s.start).max(-9.0), scale.x(s.end).min(scale.width + 9.0))).filter(|(a, b)| b > a);
    let has_width = scale.width > 0.0;
    let additions = move |()| {
        [Command::NewTrack, Command::AddFileOnTop, Command::RecordOnTop].into_iter().filter_map(item).collect::<Vec<_>>()
    };
    rsx! {
        div { class: if is_ready { "sheet" } else { "sheet locked" },
            div { class: "above",
                div { class: "corner", MenuButton { icon: "plus", label: t("Track"), shows_label: true, items: additions } }
                div {
                    class: "ruler", "data-grab": "",
                    onpointerdown: move |e| if e.trigger_button() == Some(MouseButton::Primary) && is_ready {
                        goes.set(true);
                        go(e.element_coordinates().x);
                    },
                    onpointermove: move |e| if goes() { slide(e.element_coordinates().x) },
                    onpointerup: move |_| goes.set(false), onpointercancel: move |_| goes.set(false),
                    if has_width {
                        for (i, (x, name)) in marks(&scale).into_iter().enumerate() { span { key: "{i}", class: "tick", style: "transform:translateX({x:.1}px)", "{name}" } }
                    }
                }
            }
            div {
                class: "tracks",
                onresize: move |e| if let Ok(new) = e.get_content_box_size() { height.set(new.height) },
                div { class: "heads-of-tracks",
                    for track in &now.mix.tracks { TrackHead { key: "{track.id}", id: track.id, height: row } }
                }
                div {
                    class: "lanes", "data-grab": "", style: "cursor:{cursor};height:{row * count as f64}px",
                    onresize: move |e| {
                        // Or the box around it would take this for its own size.
                        e.stop_propagation();
                        if let Ok(new) = e.get_content_box_size() { width.set(new.width) }
                    },
                    onpointerdown: down, onpointermove: moved, onpointerup: up, onpointercancel: cancelled,
                    onpointerleave: move |_| if drag.peek().is_none() { under.set(Spot::Lane) },
                    ondoubleclick: double, oncontextmenu: context, onwheel: wheel,
                    if has_width {
                        for (i, track) in now.mix.tracks.iter().enumerate() {
                            div {
                                key: "{track.id}", style: "top:{i as f64 * row}px;height:{row}px",
                                class: if track.id == now.focus { "lane focused" } else { "lane" }, class: if !now.mix.is_audible(track) { "silent" },
                                if track.clips().is_empty() && is_ready { p { {t("Drop a file or record")} } }
                                for clip in track.clips().iter().filter(|c| c.at < scale.visible.end && c.end() > scale.visible.start) {
                                    ClipView {
                                        key: "{clip.id}", clip: clip.clone(), scale: scale.clone(), height: row,
                                        is_chosen: now.chosen.contains(&clip.id), is_hot: hot == Some(clip.id),
                                        selection: now.selection.clone().filter(|_| now.lanes.contains(&track.id)),
                                    }
                                }
                                if let Some((from, to)) = shade && now.lanes.contains(&track.id) {
                                    div { class: "shade", style: "left:{from:.1}px;width:{to - from:.1}px", i {} i {} }
                                }
                                if let Some(take) = take.clone().filter(|k| k.track == track.id) { Live { at: take.at, scale: scale.clone(), height: row } }
                            }
                        }
                    }
                }
            }
            if has_width {
                div { class: "over",
                    if let Some(place) = guide() { div { class: "guide", style: "transform:translateX({scale.x(place):.1}px)" } }
                    Head { scale: scale.clone(), is_dragged: drag().is_some() || goes() }
                }
            }
        }
    }
}

fn time_menu() -> Vec<Item> {
    use Command::*;
    let mut items: Vec<_> = [Keep, Split, Cut, Copy, Duplicate, Silence].into_iter().filter_map(item).collect();
    items.push(Item::new(t("Re-record"), Record.icon(), || perform(Record)).detail(Record.key()).line());
    items.push(Item::new(t("Export the selection…"), Export.icon(), || perform(Export)).detail(Export.key()));
    items.extend(item(Transcribe));
    items.push(Item::new(t("Delete, leaving a gap"), "", || perform(DeleteOther)).detail(DeleteOther.key()).line());
    items.push(Item::new(Delete.title(), Delete.icon(), || perform(Delete)).detail(Delete.key()));
    items
}

fn clip_menu(frame: usize) -> Vec<Item> {
    use Command::*;
    let split = Item::new(t("Split here"), Split.icon(), move || {
        app().desk.seek(frame);
        perform(Split);
    });
    let mut items = vec![split];
    items.extend([Cut, Copy, Duplicate].into_iter().filter_map(item));
    items.extend(item(FadeIn).map(Item::line));
    items.extend([FadeOut, Normalise, ShortenPauses].into_iter().filter_map(item));
    items.extend(item(MoveUp).map(Item::line));
    items.extend(item(MoveDown));
    items.push(Item::new(t("Delete and close the gap"), "", || perform(DeleteOther)).detail(DeleteOther.key()).line());
    items.push(Item::new(Delete.title(), Delete.icon(), || perform(Delete)).detail(Delete.key()));
    items
}

/// A clip, drawn again only when something about it changes.
#[component]
fn ClipView(clip: Clip, scale: Scale, height: f64, is_chosen: bool, is_hot: bool, selection: Option<Range<usize>>) -> Element {
    // Only the part on screen, and a little past it to hide its ends.
    let margin = 12.0;
    let (from, to) = (scale.x(clip.at), scale.x(clip.end()));
    let (left, right) = (from.max(-margin), to.min(scale.width + margin));
    let wide = (right - left).max(2.0);
    let per_point = scale.frames(1.0).max(f64::MIN_POSITIVE);
    let first = (((left - from) * per_point) as usize).min(clip.len());
    let last = (((right - from) * per_point).ceil() as usize).clamp(first, clip.len());
    let room = (height - BAR - 14.0).max(1.0);
    let selection = selection.map(|s| s.start.saturating_sub(clip.at)..s.end.saturating_sub(clip.at));
    let (rise, fall) = (clip.fade_in as f64 / per_point, clip.fade_out as f64 / per_point);
    let is_close = scale.is_close();
    let bars = (!is_close && last > first).then(|| {
        let loudness = |range: Range<usize>| clip.loudness(range);
        Bars { range: first..last, x: 0.0, phase: clip.hidden().0, per_point, height: room, bar: 2.0, gap: 1.5, selection, loudness: &loudness }.draw()
    });
    let volume = if (clip.gain - 1.0).abs() > 0.01 { decibels(clip.gain) } else { String::new() };
    let class = match (is_chosen, is_hot) {
        (true, _) => "clip chosen",
        (_, true) => "clip hot",
        _ => "clip",
    };
    let has_dots = (is_hot || is_chosen) && to - from > 40.0;
    // The name starts where the clip does, or stays on screen.
    let indent = if has_dots { 20.0 } else { 7.0 } + (left - from).min(margin);
    rsx! {
        div { class, style: "left:{left:.1}px;width:{wide:.1}px",
            div { class: "bar", style: "padding-left:{indent}px", span { "{clip.name}" } if !volume.is_empty() { small { "{volume}" } } }
            svg { width: "{wide}", height: "{room}",
                if let Some(bars) = bars {
                    for (class, d) in ["", "picked", "loud"].into_iter().zip(bars) { path { key: "{class}", class: "{class}", d } }
                } else if last > first {
                    path { class: "close", d: line(&clip, first..last, 0.0, per_point, room) }
                }
            }
            if clip.fade_in > 0 || clip.fade_out > 0 {
                svg { class: "fades", width: "{wide}", height: "{room + 14.0}",
                    if clip.fade_in > 0 { path { d: "M{from - left:.1} {room + 14.0}L{from - left + rise:.1} 0L{from - left:.1} 0Z" } }
                    if clip.fade_out > 0 { path { d: "M{to - left:.1} {room + 14.0}L{to - left - fall:.1} 0L{to - left:.1} 0Z" } }
                }
            }
            if has_dots {
                i { class: "dot", style: "left:{dot(from, to, rise, Edge::Start) - left:.1}px" }
                i { class: "dot", style: "left:{dot(from, to, fall, Edge::End) - left:.1}px" }
            }
        }
    }
}

/// The recording as it grows.
#[component]
fn Live(at: usize, scale: Scale, height: f64) -> Element {
    use_topic(Topic::Sound);
    let (levels, end) = app().desk.look(|s| (s.levels.clone(), s.head()));
    let (from, to) = (scale.x(at), scale.x(end.max(at)));
    let (left, right) = (from.max(-12.0), to.min(scale.width + 12.0));
    let wide = (right - left).max(2.0);
    let room = (height - BAR - 14.0).max(1.0);
    let mut path = String::new();
    let length = (to - from).max(1.0);
    let bars = (wide / 3.5) as usize;
    for bar in 0..bars {
        let x = bar as f64 * 3.5;
        let share = (x + left - from) / length;
        let level = levels.get((share * levels.len() as f64) as usize).copied().unwrap_or(0.0);
        let tall = (f64::from(level) * room).max(2.0);
        let _ = write!(path, "M{:.1} {:.1}v{:.1}", x + 1.0, (room - tall + 2.0) / 2.0, tall - 1.99);
    }
    rsx! {
        div { class: "clip live", style: "left:{left:.1}px;width:{wide:.1}px",
            div { class: "bar", span { {t("Recording")} } }
            svg { width: "{wide}", height: "{room}", path { class: "picked", d: path } }
        }
    }
}

/// The volume at the left end of the slider stands for silence.
const SILENT: f32 = -40.0;

/// A track's name and controls.
#[component]
fn TrackHead(id: u64, height: f64) -> Element {
    use_topic(Topic::Sound);
    let desk = &app().desk;
    let found = desk.look(|s| {
        let name = track_name(&s.now.mix, id)?;
        let track = s.now.mix.track(id)?;
        Some((name, track.gain, track.pan, track.is_muted, track.is_solo, s.now.focus == id))
    });
    let Some((name, volume, pan, is_muted, is_solo, is_focused)) = found else { return rsx! {} };
    let level = if volume <= gain(SILENT) { SILENT } else { 20.0 * volume.log10() };
    let volume_label = format!("{}: {}", t("Volume"), if level > SILENT { decibels(volume) } else { t("silent") });
    let pan_label = match (pan * 100.0).round() as i32 {
        0 => t("Centre"),
        p if p < 0 => tf("%@% left", &[&-p]),
        p => tf("%@% right", &[&p]),
    };
    let items = move || {
        let run = |command: Command| {
            move || {
                app().desk.focus(id);
                perform(command);
            }
        };
        let has_others = app().desk.look(|s| s.now.mix.tracks.len() > 1);
        let mut items = vec![
            Item::new(t("Rename…"), "pencil", move || app().desk.ask_to_rename_track(id)),
            Item::new(t("Duplicate the track"), "copy", move || app().desk.duplicate_track(id)),
        ];
        if has_others {
            items.push(Item::new(t("Move up"), "chevron-up", move || app().desk.move_track(id, -1)));
            items.push(Item::new(t("Move down"), "chevron-down", move || app().desk.move_track(id, 1)));
        }
        items.push(Item::new(t("Sound in the centre, usual volume"), "rotate-ccw", move || {
            app().desk.set_gain(id, 1.0);
            app().desk.set_pan(id, 0.0);
        }));
        if has_others {
            items.push(Item::new(Command::DeleteTrack.title(), "trash-2", run(Command::DeleteTrack)).detail(Command::DeleteTrack.key()).danger());
        }
        items
    };
    let context = items;
    rsx! {
        div {
            class: if is_focused { "track focused" } else { "track" }, style: "height:{height}px",
            onpointerdown: move |_| app().desk.focus(id), oncontextmenu: move |e| open_menu(&e, context()),
            div { class: "name",
                strong { title: "{name}", ondoubleclick: move |_| app().desk.ask_to_rename_track(id), "{name}" }
                MenuButton { icon: "ellipsis", label: t("More"), items: move |()| items() }
            }
            div { class: "line",
                IconButton { icon: if is_muted { "volume-x" } else { "volume-2" }, label: Command::Mute.help(), class: if is_muted { "on" } else { "" }, onclick: move |_| app().desk.mute(id) }
                IconButton { icon: "headphones", label: Command::Solo.help(), class: if is_solo { "on" } else { "" }, onclick: move |_| app().desk.solo(id) }
                input {
                    r#type: "range", min: "{SILENT}", max: "12", step: "0.5", value: "{level}", title: "{volume_label}", aria_label: "{volume_label}",
                    onpointerdown: move |_| app().desk.grab(), onpointerup: move |_| app().desk.release(), onpointercancel: move |_| app().desk.release(),
                    ondoubleclick: move |_| app().desk.set_gain(id, 1.0),
                    oninput: move |e| if let Ok(level) = e.value().parse::<f32>() {
                        // Easy to put back to where it was.
                        let level = if level.abs() < 1.0 { 0.0 } else { level };
                        app().desk.set_gain(id, if level <= SILENT { 0.0 } else { gain(level) });
                    },
                }
            }
            div { class: "line pan",
                small { {t("L")} }
                input {
                    r#type: "range", min: "-1", max: "1", step: "0.05", value: "{pan}", title: "{pan_label}", aria_label: "{pan_label}",
                    onpointerdown: move |_| app().desk.grab(), onpointerup: move |_| app().desk.release(), onpointercancel: move |_| app().desk.release(),
                    ondoubleclick: move |_| app().desk.set_pan(id, 0.0),
                    oninput: move |e| if let Ok(pan) = e.value().parse::<f32>() { app().desk.set_pan(id, if pan.abs() < 0.08 { 0.0 } else { pan }) },
                }
                small { {t("R")} }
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

/// Everything, small, with a frame around what the big picture shows. Drag the frame to move.
#[component]
pub fn Overview() -> Element {
    use_topic(Topic::Sound);
    let mut width = use_signal(|| 0.0f64);
    let mut grabbed = use_signal(|| None::<f64>);
    let (mix, visible, selection) = app().desk.look(|s| (s.now.mix.clone(), s.visible.clone(), s.now.selection.clone()));
    let all = mix.count().max(visible.end).max(1);
    let scale = Scale { visible: 0..all, width: width() };
    let from = scale.x(visible.start);
    let length = (visible.len() as f64 / all as f64 * width()).max(8.0);
    let shown = visible.start;
    let go = { let scale = scale.clone(); move |x: f64, hold: f64| app().desk.scroll(scale.frames(x - hold) as isize - shown as isize) };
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
            Whole { mix, selection, scale: scale.clone() }
            div { class: "frame", style: "left:{from.min(width() - length).max(0.0):.1}px;width:{length:.1}px" }
            Head { scale, is_dragged: true }
        }
    }
}

/// Apart from the frame, which moves all the time, so that it's drawn only when the sound changes.
#[component]
fn Whole(mix: Mix, selection: Option<Range<usize>>, scale: Scale) -> Element {
    let bars = (scale.width > 0.0 && mix.count() > 0).then(|| {
        let loudness = |range: Range<usize>| mix.loudness(range);
        Bars { range: 0..mix.count(), x: 0.0, phase: 0, per_point: scale.frames(1.0), height: 26.0, bar: 1.0, gap: 1.0, selection, loudness: &loudness }.draw()
    });
    rsx! {
        svg { width: "{scale.width}", height: "26", style: "top:4px",
            if let Some(bars) = bars {
                for (class, d) in ["", "picked", "loud"].into_iter().zip(bars) { path { key: "{class}", class: "{class} fine", d } }
            }
        }
    }
}

/// How loud it is right now, left and right.
#[component]
pub fn Meter() -> Element {
    let mut levels = use_signal(|| [0.0f32; 2]);
    use_future(move || async move {
        let mut changes = crate::app::watch(Topic::Sound);
        loop {
            let (is_playing, now) = app().desk.look(|s| (s.is_playing(), s.meter()));
            let old = *levels.peek();
            // Up at once, down gently, as the eye can't follow every beat.
            let new = [0, 1].map(|i| now[i].max(old[i] * 0.86)).map(|l| if l < 0.001 { 0.0 } else { l });
            if new != old {
                levels.set(new);
            }
            if is_playing || new != [0.0; 2] {
                tokio::time::sleep(Duration::from_millis(33)).await;
            } else if changes.changed().await.is_err() {
                return;
            }
        }
    });
    // From −50 dB on.
    let shares = levels().map(|l| ((20.0 * l.max(1e-6).log10() + 50.0) / 50.0).clamp(0.0, 1.0) * 100.0);
    rsx! {
        div { class: "meter", aria_hidden: "true", title: t("Loudness now"),
            for (i, share) in shares.into_iter().enumerate() { div { key: "{i}", class: if levels()[i] > 1.0 { "over-loud" }, i { style: "transform:scaleX({share / 100.0:.3})" } } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use outloud_core::SoundEdit;

    /// Two clips of 500 frames, one point each, that meet at 500; and an empty track.
    fn plan() -> Plan {
        let sound = SoundEdit::new(Arc::new(SoundSource::from_samples(vec![0.5; 2000])));
        let mut mix = Mix::new(sound, "a");
        let track = mix.tracks[0].id;
        mix.split(&[track], 500);
        mix.add_track(None);
        Plan { scale: Scale { visible: 0..1000, width: 1000.0 }, mix, selection: None, lanes: vec![], row: 100.0 }
    }

    #[test]
    fn places_mean_what_they_look_like() {
        let mut plan = plan();
        let [first, second] = [0, 1].map(|i| plan.mix.tracks[0].clips()[i].id);
        assert_eq!(plan.spot(250.0, 10.0), Spot::Bar(first));
        assert_eq!(plan.spot(250.0, 60.0), Spot::Lane);
        assert_eq!(plan.spot(497.0, 60.0), Spot::Side(first, Edge::End));
        assert_eq!(plan.spot(503.0, 60.0), Spot::Side(second, Edge::Start));
        assert_eq!(plan.spot(9.0, 10.0), Spot::Fade(first, Edge::Start));
        assert_eq!(plan.spot(250.0, 110.0), Spot::Lane);
        assert_eq!(plan.between(10.0, 150.0).len(), 2);
        (plan.selection, plan.lanes) = (Some(200..300), vec![plan.mix.tracks[0].id]);
        assert_eq!(plan.spot(298.0, 60.0), Spot::Selection { fixed: 200 });
        assert_eq!(plan.spot(298.0, 160.0), Spot::Lane, "on a track that isn't part of the selection");
    }

    #[test]
    fn bars_cover_the_range_once_and_keep_their_place() {
        let asked = std::cell::RefCell::new(vec![]);
        let loudness = |range: Range<usize>| {
            asked.borrow_mut().push(range);
            Loudness::default()
        };
        Bars { range: 30..100, x: 0.0, phase: 7, per_point: 10.0, height: 50.0, bar: 1.0, gap: 1.0, selection: None, loudness: &loudness }.draw();
        let asked = asked.into_inner();
        assert_eq!((asked[0].start, asked.last().unwrap().end), (30, 100));
        assert!(asked.windows(2).all(|w| w[0].end == w[1].start && (w[1].start + 7) % 20 == 0));
    }
}
