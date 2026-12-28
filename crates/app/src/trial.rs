//! Drives a build with the `trial` feature from outside, for checking it without a microphone, permissions or anyone's
//! real data. Run with OUTLOUD_TRIAL=<name> and send commands to its standard input; `scripts/try.sh` does.

use std::path::PathBuf;

/// The trial's name; `None` when this is the real thing.
pub fn name() -> Option<&'static str> {
    #[cfg(feature = "trial")]
    {
        static NAME: std::sync::LazyLock<Option<String>> = std::sync::LazyLock::new(|| std::env::var("OUTLOUD_TRIAL").ok());
        NAME.as_deref()
    }
    #[cfg(not(feature = "trial"))]
    None
}

/// Throwaway data.
pub fn folder() -> Option<PathBuf> {
    name().map(|name| std::env::temp_dir().join(format!("outloud-{name}")))
}

/// A sound file that stands in for the microphone.
pub fn microphone() -> Option<PathBuf> {
    name().and_then(|_| std::env::var_os("OUTLOUD_FAKE_MIC")).map(PathBuf::from)
}

#[cfg(not(feature = "trial"))]
pub fn listen() {}
#[cfg(not(feature = "trial"))]
pub fn add_page(_: dioxus::desktop::DesktopContext) {}
#[cfg(feature = "trial")]
pub use driver::{add_page, listen};

#[cfg(feature = "trial")]
mod driver {
    use crate::{
        app::{Place, app},
        dialogs,
        dictation::Purpose,
        shell,
        shortcut::{self, MAC_CODES},
        sys, words,
    };
    use dioxus::desktop::DesktopContext;
    use std::{cell::RefCell, fs, path::Path, time::Duration};
    use outloud_core::{SoundSource, instructions::AppStyle, press::Action, snippets::Snippet, subtitles};
    use outloud_engine::writer::Format;

    const RATE: f64 = SoundSource::RATE as f64;

    thread_local! {
        /// The main window, then the overlay.
        static PAGES: RefCell<Vec<DesktopContext>> = const { RefCell::new(vec![]) };
    }

    pub fn add_page(page: DesktopContext) {
        PAGES.with_borrow_mut(|pages| pages.push(page));
    }

    pub fn listen() {
        if super::name().is_some() {
            std::thread::spawn(|| {
                for line in std::io::stdin().lines().map_while(Result::ok) {
                    // One after another, on the main thread as most of the real things.
                    let (done, wait) = std::sync::mpsc::channel::<()>();
                    sys::on_main(move || {
                        run(&line);
                        drop(done);
                    });
                    let _ = wait.recv();
                    println!("ok");
                }
            });
        }
    }

    fn purpose(name: &str) -> Purpose {
        match name {
            "inbox" => Purpose::Inbox,
            "edit" => Purpose::Edit,
            _ => Purpose::Dictate,
        }
    }

    fn run(line: &str) {
        let app = app();
        let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
        let numbers: Vec<f64> = argument.split(' ').filter_map(|n| n.parse().ok()).collect();
        let first = || app.latest();
        match command {
            "press" => app.act(purpose(argument), Action::Start),
            "release" => app.act(purpose(argument), Action::Finish),
            "check-shortcut" => app.check_shortcut(),
            "shortcut" => shell::press_shortcut(),
            "cancel" => app.dictation.discard(),
            "toggle" => app.toggle_dictation(purpose(argument)),
            "file" => app.files.add(vec![argument.into()], false),
            "download" => app.download_model(argument),
            "use" => app.use_model(argument),
            "delete-model" => app.delete_model(argument),
            "place" => app.go_to(Place::named(argument).unwrap_or(Place::All)),
            "open" => {
                let id = first().map(|e| e.id);
                app.view(|v| v.open = id);
            }
            "look" => sys::set_dark(Some(argument == "dark")),
            // Any settings, as JSON.
            "set" => match serde_json::from_str(argument) {
                Ok(new) => app.set(|p| *p = p.changed(&new)),
                Err(error) => println!("can't read {argument}: {error}"),
            },
            "style" => {
                let front = sys::front_app(false);
                let style = AppStyle {
                    id: uuid::Uuid::new_v4(),
                    app: front.id.unwrap_or_default(),
                    app_name: front.name.unwrap_or_default(),
                    instructions: argument.into(),
                };
                app.set(|p| p.styles = vec![style]);
            }
            "snippet" => {
                if let Some((say, text)) = argument.split_once('=') {
                    app.set(|p| p.snippets = vec![Snippet::new(say, text)]);
                }
            }
            "translate" => {
                let target = argument.to_string();
                crate::app::go(move || {
                    let text = "Привет! Встретимся завтра в шесть у входа в парк.";
                    println!("status {:?}", sys::pair("ru", &target));
                    println!("translated {:?}", crate::assistant::translate(text, Some("ru"), &target, &app.preferences()));
                });
            }
            "add-model" => app.add_model_at(argument.into()),
            "add-repo" => app.add_model_named(argument.into()),
            "show" => app.show(Place::named(argument)),
            "close" => {
                if let Some(window) = shell::main_window() {
                    window.set_visible(false);
                }
                shell::window_closed();
            }
            "size" => {
                if let (Some(window), [width, height]) = (shell::main_window(), &numbers[..]) {
                    window.set_inner_size(dioxus::desktop::LogicalSize::new(*width, *height));
                }
            }
            "sound" => {
                app.show(Some(Place::Sound));
                app.desk.open(argument.into(), false);
            }
            "key" => argument.split(' ').for_each(press),
            "select" => {
                if let [from, to] = numbers[..] {
                    app.desk.select_between((from * RATE) as usize, (to * RATE) as usize, None);
                }
            }
            "seek" => app.desk.seek((numbers.first().copied().unwrap_or(0.0) * RATE) as usize),
            "add" => app.desk.add(argument.into(), crate::desk::Spot::End),
            "layer" => app.desk.add(argument.into(), crate::desk::Spot::NewTrack),
            "export" => {
                let path = std::path::PathBuf::from(argument);
                let ending = path.extension().unwrap_or_default().to_string_lossy().into_owned();
                let format = Format::available().into_iter().find(|f| f.extension() == ending).unwrap_or(Format::Wav);
                crate::app::go(move || println!("exported {}", app.desk.export_to(&path, format, false)));
            }
            "delete-first" => drop(first().map(|e| app.delete(e.id))),
            "rename-first" => drop(first().map(|e| app.rename(e.id, argument))),
            "undelete" => app.undelete(),
            "rename-recording" => {
                if let Some(recording) = app.desk.look(|s| s.recordings.first().cloned()) {
                    app.desk.rename(&recording, argument);
                }
            }
            // The button's number, then what goes in the field.
            "answer" => {
                let (button, text) = argument.split_once(' ').unwrap_or((argument, ""));
                dialogs::answer(button.parse().unwrap_or(0), text.into());
            }
            "text" => println!("text {:?}", first().map(|e| e.text())),
            "times" => println!("{}", first().map(|e| subtitles::render(&e.transcript, subtitles::Format::Timestamped)).unwrap_or_default()),
            "state" => println!(
                "window {:?} model {} {:?} loaded {:?} phase {:?} entries {} jobs {:?} spoken {:?} questions {:?} place {:?} interface {}",
                shell::main_window().map(|w| w.is_visible()),
                app.prefer(|p| p.model.clone()),
                app.models.state(&app.prefer(|p| p.model.clone())),
                app.speech.loaded(),
                app.dictation.shown().phase,
                app.entries("").len(),
                app.files.jobs().iter().map(|j| (j.name(), j.state.clone())).collect::<Vec<_>>(),
                app.spoken().iter().map(|l| l.code.clone()).collect::<Vec<_>>(),
                app.look(|v| v.questions.iter().map(|q| format!("{}: {}", q.title, q.text)).collect::<Vec<_>>()),
                app.look(|v| v.place),
                words::code(),
            ),
            "live" => println!("live {:?}", app.dictation.shown().text),
            "sound-state" => app.desk.look(|s| {
                println!(
                    "sound {:?} {:?} length {:.2} head {:.2} selection {:?} playing {} speed {} notice {:?} recordings {:?} visible {:.2} help {}",
                    s.phase,
                    s.name,
                    s.count() as f64 / RATE,
                    s.head() as f64 / RATE,
                    s.now.selection.clone().map(|r| (r.start as f64 / RATE, r.end as f64 / RATE)),
                    s.is_playing(),
                    s.speed,
                    s.notice,
                    s.recordings.iter().map(|r| r.name()).collect::<Vec<_>>(),
                    s.visible.len() as f64 / RATE,
                    s.shows_help,
                );
                for track in &s.now.mix.tracks {
                    let clips = track.clips().iter().map(|c| {
                        let [at, end, rise, fall] = [c.at, c.end(), c.fade_in, c.fade_out].map(|f| f as f64 / RATE);
                        let mark = if s.now.chosen.contains(&c.id) { "*" } else { "" };
                        format!("{mark}{at:.2}-{end:.2} fades {rise:.2} {fall:.2} x{:.2}", c.gain)
                    });
                    let focus = if track.id == s.now.focus { ">" } else { " " };
                    println!("{focus} track x{:.2} pan {:.2} mute {} solo {}: {:?}", track.gain, track.pan, track.is_muted, track.is_solo, clips.collect::<Vec<_>>());
                }
            }),
            "shot" => {
                let folder = Path::new(argument);
                let _ = fs::create_dir_all(folder);
                for (title, picture) in sys::pictures() {
                    let _ = fs::write(folder.join(format!("{}.png", if title.is_empty() { "window" } else { &title })), picture);
                }
            }
            // Runs a script in the main window, or in the overlay with "overlay" in front, and prints what it gives.
            "js" => {
                let (page, script) = argument.strip_prefix("overlay ").map_or((0, argument), |script| (1, script));
                PAGES.with_borrow(|pages| {
                    if let Some(page) = pages.get(page) {
                        let _ = page.webview.evaluate_script_with_callback(script, |result| println!("js {result}"));
                    }
                });
            }
            "wait" => std::thread::sleep(Duration::from_millis(numbers.first().copied().unwrap_or(0.0) as u64)),
            "ask-quit" => app.quit(),
            #[cfg(target_os = "macos")]
            "dock-quit" => sys::on_main(sys::end_from_outside),
            "quit" => {
                app.end();
                crate::app::leave();
            }
            _ => println!("Unknown command: {command}"),
        }
    }

    /// Presses a key in the main window, like `⌘Z` or `Space`: the real way in, through the event queue.
    fn press(name: &str) {
        let modifiers = "⌃⌥⇧⌘".chars().enumerate().filter(|(_, sign)| name.contains(*sign)).map(|(i, _)| 1 << i).sum();
        let key: String = name.chars().filter(|c| !"⌃⌥⇧⌘".contains(*c)).collect();
        match (MAC_CODES.iter().find(|(code, _)| shortcut::name(code) == key), shell::main_window()) {
            (Some((code, _)), Some(window)) => sys::press_in_window(&window, code, modifiers),
            _ => println!("No such key: {name}"),
        }
    }
}
