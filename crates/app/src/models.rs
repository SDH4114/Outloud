//! The speech models: which are here, which are on their way, and which is used.

use crate::{
    app::{Topic, app, changed, go},
    dialogs::{Button, Question},
    prefs::OwnModel,
    words::{size, t, tf},
};
use parking_lot::Mutex;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};
use outloud_engine::{Cancel, Error, store, store::SpeechModel};

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Unknown,
    Missing,
    /// The share that is here.
    Downloading(f64),
    Ready(PathBuf),
    Failed(String),
}

#[derive(Default)]
struct Shelf {
    states: HashMap<String, State>,
    /// Models that other tools left in the Hugging Face cache.
    found: Vec<OwnModel>,
    /// The model to switch to once it's downloaded.
    wanted: Option<String>,
    is_adding: bool,
    downloads: HashMap<String, Cancel>,
}

#[derive(Default)]
pub struct Models(Mutex<Shelf>);

/// What went wrong, in the interface's language.
pub fn describe(error: &Error) -> String {
    match error {
        Error::ModelIncomplete(name) => tf("“%@” isn’t complete. Download it again.", &[name]),
        Error::UnsupportedModel(name) => tf("“%@” isn’t a speech model that Outloud can run.", &[name]),
        Error::MlxElsewhere(name) => tf("“%@” is an MLX model, which only runs on a Mac. Choose a GGUF one.", &[name]),
        Error::NotOnHub(name) => tf("There’s no “%@” on Hugging Face.", &[name]),
        Error::Offline => t("Hugging Face can’t be reached. Check the connection."),
        Error::NotLoaded => t("Download a speech model first"),
        Error::NoAudio => t("This file has no sound."),
        Error::UnreadableWithoutFfmpeg(name) => tf("“%@” can’t be read. Install ffmpeg to open more kinds of files.", &[name]),
        Error::Unreadable(name) => tf("“%@” can’t be read.", &[name]),
        Error::NotSaved(name) => tf("“%@” couldn’t be saved.", &[name]),
        Error::Cancelled => t("Cancelled"),
        Error::Failed(why) => tf("The model failed: %@", &[why]),
    }
}

impl Models {
    fn change<T>(&self, change: impl FnOnce(&mut Shelf) -> T) -> T {
        let result = change(&mut self.0.lock());
        changed(Topic::Models);
        result
    }

    pub fn state(&self, id: &str) -> State {
        self.0.lock().states.get(id).cloned().unwrap_or(State::Unknown)
    }
    pub fn path(&self, id: &str) -> Option<PathBuf> {
        if let State::Ready(path) = self.state(id) { Some(path) } else { None }
    }
    pub fn is_wanted(&self, id: &str) -> bool {
        self.0.lock().wanted.as_deref() == Some(id)
    }
    pub fn is_adding(&self) -> bool {
        self.0.lock().is_adding
    }
    pub fn fail(&self, id: &str, why: String) {
        self.change(|s| s.states.insert(id.into(), State::Failed(why)));
    }

    /// Why this model can't be used yet.
    pub fn problem(&self, id: &str) -> Option<String> {
        match self.state(id) {
            State::Ready(_) => None,
            State::Downloading(share) => Some(tf("The speech model is %@% downloaded", &[&((share * 100.0) as u32)])),
            _ => Some(t("Download a speech model first")),
        }
    }

    /// Everything on offer: the catalogue, and the user's own.
    pub fn all(&self) -> Vec<SpeechModel> {
        let own = app().prefer(|p| p.own_models.clone());
        let found = self.0.lock().found.clone();
        let mut all = store::all();
        all.extend(own.into_iter().chain(found).map(|own| SpeechModel {
            detail: shorten(&own.id),
            id: own.id,
            name: own.name,
            megabytes: own.megabytes,
            errors: None,
            speed: 0.0,
        }));
        all
    }
}

/// A path with `~` for the user's own folder.
pub fn shorten(path: &str) -> String {
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    match path.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => path.into(),
    }
}

/// What a model from Hugging Face is called: its file, or its repository.
fn short_name(id: &str) -> String {
    let name = id.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(id);
    name.trim_end_matches(".gguf").trim_end_matches(".bin").into()
}

impl crate::app::App {
    pub fn chosen_model(&self) -> Option<SpeechModel> {
        let id = self.prefer(|p| p.model.clone());
        self.models.all().into_iter().find(|m| m.id == id)
    }

    pub fn find_models(&'static self) {
        let known: HashSet<_> = store::all().into_iter().map(|m| m.id).chain(self.prefer(|p| p.own_models.clone()).into_iter().map(|m| m.id)).collect();
        // The chosen model first: dictation may be waiting for it.
        let chosen = self.prefer(|p| p.model.clone());
        let look = |id: &str| {
            let state = store::local(id).map_or(State::Missing, State::Ready);
            self.models.0.lock().states.entry(id.into()).and_modify(|old| if !matches!(old, State::Downloading(_)) { *old = state.clone() }).or_insert(state);
        };
        look(&chosen);
        changed(Topic::Models);
        let found = store::others(&known).into_iter().map(|(id, megabytes)| OwnModel { name: short_name(&id), id, megabytes }).collect();
        self.models.0.lock().found = found;
        self.models.all().iter().for_each(|m| look(&m.id));
        changed(Topic::Models);
        // One that is no longer offered, or whose folder is gone.
        let is_gone = Path::new(&chosen).is_absolute() && self.models.state(&chosen) == State::Missing;
        if self.chosen_model().is_none() || is_gone {
            self.set(|p| p.model = store::standard().id);
        }
        self.warm_up();
    }

    /// Takes a model's folder or file, and switches to it.
    pub fn add_model_at(&'static self, path: PathBuf) {
        let id = path.to_string_lossy().trim_end_matches(['/', '\\']).to_string();
        if self.models.all().iter().any(|m| m.id == id) {
            return self.use_model(&id);
        }
        self.models.change(|s| s.is_adding = true);
        go(move || {
            match store::inspect(&path) {
                Ok(megabytes) => app().add_own(id, megabytes, Some(path)),
                Err(error) => app().alert(describe(&error)),
            }
            app().models.change(|s| s.is_adding = false);
        });
    }

    fn add_own(&'static self, id: String, megabytes: u64, path: Option<PathBuf>) {
        if !self.models.all().iter().any(|m| m.id == id) {
            let own = OwnModel { name: short_name(&id), id: id.clone(), megabytes };
            self.set(|p| p.own_models.push(own));
        }
        let state = path.or_else(|| store::local(&id)).map_or(State::Missing, State::Ready);
        // It may be on its way already.
        self.models.change(|s| if !s.downloads.contains_key(&id) { drop(s.states.insert(id.clone(), state)) });
        self.use_model(&id);
    }

    /// Takes a repository or a file on Hugging Face, by name or address, downloads it and switches to it.
    pub fn add_model_named(&'static self, text: String) {
        if text.trim().is_empty() {
            return;
        }
        self.models.change(|s| s.is_adding = true);
        go(move || {
            let offers = store::offers(&text);
            app().models.change(|s| s.is_adding = false);
            match offers {
                Err(error) => app().alert(describe(&error)),
                Ok(offers) if offers.len() == 1 => app().add_own(offers[0].0.clone(), offers[0].1, None),
                Ok(offers) => {
                    // The same model packed in several ways.
                    let shown: Vec<_> = offers.into_iter().take(12).collect();
                    let mut buttons: Vec<_> = shown.iter().map(|(id, mb)| Button::row(short_name(id), size(*mb))).collect();
                    buttons.push(Button::cancel());
                    let text = t("Bigger files are more accurate and slower. Q8 and Q5 lose almost nothing.");
                    Question::new(t("Which file?"), text, buttons).ask(move |answer| {
                        if let Some((id, megabytes)) = shown.get(answer.button) {
                            app().add_own(id.clone(), *megabytes, None);
                        }
                    });
                }
            }
        });
    }

    pub fn ask_for_repository(&'static self) {
        let mut question = Question::field(t("Add a model from Hugging Face"), String::new());
        question.text = t(if cfg!(target_os = "macos") {
            "Its name or address. GGUF and whisper.cpp files work, and MLX repositories with Whisper or Parakeet TDT."
        } else {
            "Its name or address. GGUF and whisper.cpp files work."
        });
        question.hint = "ggerganov/whisper.cpp".into();
        question.buttons[0].label = t("Add");
        question.ask(|answer| if answer.button == 0 { app().add_model_named(answer.text) });
    }

    /// Switches to a model, downloading it first if need be. The current one works until then.
    pub fn use_model(&'static self, id: &str) {
        match self.models.state(id) {
            State::Ready(_) => {
                self.models.change(|s| s.wanted = None);
                self.set(|p| p.model = id.into());
            }
            State::Downloading(_) => self.models.change(|s| s.wanted = Some(id.into())),
            _ => {
                self.models.change(|s| s.wanted = Some(id.into()));
                self.download_model(id);
            }
        }
    }

    pub fn download_model(&'static self, id: &str) {
        let (id, cancel) = (id.to_string(), Cancel::default());
        let is_new = self.models.change(|s| {
            let is_new = !s.downloads.contains_key(&id);
            if is_new {
                s.states.insert(id.clone(), State::Downloading(0.0));
                s.downloads.insert(id.clone(), cancel.clone());
            }
            is_new
        });
        // Two would write to the same file.
        if !is_new {
            return;
        }
        go(move || {
            // It may be here already, and only have failed to load: a file of the user's own can't be downloaded at all.
            let languages = app().languages();
            let here = store::local(&id).filter(|_| !store::lacks(&id, &languages));
            let result = here.map_or_else(|| store::download(&id, &languages, &cancel, &mut |share| {
                // Reported many times a second; only whole percents show.
                let share = State::Downloading((share * 100.0).floor() / 100.0);
                if !cancel.is_cancelled() && app().models.state(&id) != share {
                    app().models.change(|s| s.states.insert(id.clone(), share));
                }
            }), Ok);
            // Cancelled ones were tidied up already, and may have been started again since.
            if cancel.is_cancelled() {
                return;
            }
            let state = match &result {
                Ok(path) => State::Ready(path.clone()),
                // Without the new languages it still knows the old ones.
                Err(error) => store::local(&id).map_or_else(|| State::Failed(describe(error)), State::Ready),
            };
            if let (Err(error), State::Ready(_)) = (&result, &state) {
                app().alert(describe(error));
            }
            app().models.change(|s| {
                s.downloads.remove(&id);
                s.states.insert(id.clone(), state);
            });
            if result.is_ok() {
                if app().prefer(|p| p.model == id) {
                    app().warm_up();
                } else if app().models.is_wanted(&id) {
                    app().use_model(&id);
                }
            }
        });
    }

    /// The model in use may need more files for the languages spoken now.
    pub fn fetch_languages(&'static self) {
        let id = self.prefer(|p| p.model.clone());
        if store::lacks(&id, &self.languages()) {
            self.download_model(&id);
        }
    }

    pub fn cancel_download(&self, id: &str) {
        self.models.change(|s| {
            if let Some(cancel) = s.downloads.remove(id) {
                cancel.cancel();
            }
            s.states.insert(id.into(), store::local(id).map_or(State::Missing, State::Ready));
            s.wanted.take_if(|w| w == id);
        });
    }

    pub fn ask_to_delete_model(&'static self, model: &SpeechModel) {
        let (text, label) = if model.is_own_file() {
            (t("The file itself stays where it is."), t("Remove from the list"))
        } else {
            (tf("This frees %@. Other apps that share the Hugging Face cache lose it too.", &[&size(model.megabytes)]), t("Delete"))
        };
        let id = model.id.clone();
        Question::new(tf("Delete “%@”?", &[&model.name]), text, vec![Button::danger(label), Button::cancel()])
            .ask(move |answer| if answer.button == 0 { app().delete_model(&id) });
    }

    pub fn delete_model(&'static self, id: &str) {
        if self.prefer(|p| p.model == id) {
            return;
        }
        if let Err(error) = store::delete(id) {
            return self.alert(tf("The model couldn’t be deleted: %@", &[&error]));
        }
        self.models.change(|s| {
            s.states.insert(id.into(), State::Missing);
            s.found.retain(|m| m.id != id);
        });
        self.set(|p| p.own_models.retain(|m| m.id != id));
    }
}
