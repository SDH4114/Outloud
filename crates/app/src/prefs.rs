//! What the user has chosen. Saved as a whole on every change.

use crate::{shortcut::Shortcut, sys};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};
use outloud_core::{history::write_atomically, instructions::AppStyle, language_use::Count, press::Mode, snippets::Snippet};
use outloud_engine::store;

macro_rules! choice {
    ($name:ident { $first:ident $(, $other:ident)* }) => {
        #[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
        #[serde(rename_all = "camelCase")]
        pub enum $name { #[default] $first $(, $other)* }
    };
}
choice!(Assistant { Off, Apple, Server });
choice!(OverlayStyle { Live, Waveform, Off });
choice!(OverlayPosition { Bottom, Top });
choice!(Output { Typing, Pasting, HistoryOnly });
choice!(Submit { Off, Enter, CommandEnter });
choice!(Theme { System, Light, Dark });
choice!(Language { System, En, Ru, Az, De, Es, Fr, Ja, Pt, Tr, Zh });

/// A model the user brought along: a file or folder on this computer, or one from Hugging Face.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OwnModel {
    pub id: String,
    pub name: String,
    pub megabytes: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preferences {
    pub version: u32,

    // Speech
    pub model: String,
    pub own_models: Vec<OwnModel>,
    /// Languages to expect; empty means any.
    pub languages: Vec<String>,
    /// The language to put everything into; `None` types it as spoken.
    pub translate_to: Option<String>,
    pub removes_hesitations: bool,
    /// Names and terms to expect.
    pub words: Vec<String>,
    pub uses_project_words: bool,
    /// The project whose names to expect when the front window doesn't say.
    #[serde(deserialize_with = "path")]
    pub project: Option<PathBuf>,
    pub snippets: Vec<Snippet>,

    // Shortcuts
    pub dictate: Option<Shortcut>,
    pub inbox: Option<Shortcut>,
    pub edit: Option<Shortcut>,
    pub cancel: Option<Shortcut>,
    pub press_mode: Mode,

    // Sound. Devices are kept by the identifier the system gives them; `None` follows the system.
    pub microphone: Option<String>,
    pub mutes_while_recording: bool,
    pub plays_sounds: bool,
    pub sound_device: Option<String>,
    pub sound_volume: f32,

    // Output
    pub output: Output,
    pub also_copies: bool,
    pub submit: Submit,
    pub adds_space: bool,
    #[serde(deserialize_with = "path")]
    pub inbox_folder: Option<PathBuf>,

    // App
    pub language: Language,
    pub starts_hidden: bool,
    pub shows_menu_bar_icon: bool,
    pub overlay: OverlayStyle,
    pub overlay_position: OverlayPosition,
    /// Minutes without use after which the model leaves memory; `None` keeps it.
    pub unloads_after: Option<u64>,
    /// Off where the graphics card's driver spoils the text.
    pub uses_graphics: bool,
    pub theme: Theme,
    /// How many dictations, and how many transcripts of files, the history keeps; `None` is all of them.
    pub keeps_last: Option<usize>,
    /// Words dictated in each language, for the marks on the Models page.
    pub heard: HashMap<String, Count>,

    // Assistant
    pub assistant: Assistant,
    #[serde(rename = "serverURL")]
    pub server_url: String,
    pub server_model: String,
    pub styles: Vec<AppStyle>,

    pub looks_for_updates: bool,
    pub finished_setup: bool,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 3,
            model: store::standard().id,
            own_models: vec![],
            languages: vec![],
            translate_to: None,
            removes_hesitations: true,
            words: vec![],
            uses_project_words: true,
            project: None,
            snippets: vec![],
            dictate: Some(Shortcut::DICTATE),
            inbox: Some(Shortcut::INBOX),
            edit: Some(Shortcut::EDIT),
            cancel: Some(Shortcut::CANCEL),
            press_mode: Mode::Automatic,
            microphone: None,
            mutes_while_recording: false,
            plays_sounds: true,
            sound_device: None,
            sound_volume: 0.5,
            output: Output::Typing,
            also_copies: false,
            submit: Submit::Off,
            adds_space: false,
            inbox_folder: None,
            language: Language::System,
            starts_hidden: false,
            shows_menu_bar_icon: true,
            overlay: OverlayStyle::Live,
            overlay_position: OverlayPosition::Bottom,
            unloads_after: Some(5),
            uses_graphics: true,
            theme: Theme::System,
            keeps_last: Some(10),
            heard: HashMap::new(),
            assistant: Assistant::Off,
            server_url: "http://localhost:11434/v1".into(),
            server_model: String::new(),
            styles: vec![],
            looks_for_updates: true,
            finished_setup: false,
        }
    }
}

/// A path, or the `file://` address that the Swift app saved.
fn path<'de, D: Deserializer<'de>>(from: D) -> Result<Option<PathBuf>, D::Error> {
    Ok(Option::<String>::deserialize(from)?.map(|text| match text.strip_prefix("file://") {
        Some(address) => {
            let mut bytes = vec![];
            let mut rest = address.trim_end_matches('/').bytes();
            while let Some(byte) = rest.next() {
                let hex = (byte == b'%').then(|| [rest.next(), rest.next()]);
                match hex {
                    Some([Some(a), Some(b)]) => bytes.extend(u8::from_str_radix(&String::from_utf8_lossy(&[a, b]), 16)),
                    _ => bytes.push(byte),
                }
            }
            PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
        }
        None => PathBuf::from(text),
    }))
}

impl Preferences {
    /// Reads saved settings over the defaults. One added later, or that no longer reads, keeps its default.
    pub fn read(saved: &[u8]) -> Self {
        let standard = Self::default();
        let Ok(saved) = serde_json::from_slice::<Map<String, Value>>(saved) else { return standard };
        standard.changed(&saved)
    }

    /// These settings with those in `new` put over them, as far as they make sense.
    pub fn changed(&self, new: &Map<String, Value>) -> Self {
        let Ok(Value::Object(mut all)) = serde_json::to_value(self) else { return self.clone() };
        let mut best = self.clone();
        for (key, value) in new {
            let old = all.insert(key.clone(), value.clone());
            match serde_json::from_value(Value::Object(all.clone())) {
                Ok(read) => best = read,
                Err(_) => {
                    // One bad item doesn't cost the others in its list.
                    if let Value::Array(items) = value {
                        let mut good = vec![];
                        for item in items {
                            good.push(item.clone());
                            all.insert(key.clone(), Value::Array(good.clone()));
                            match serde_json::from_value(Value::Object(all.clone())) {
                                Ok(read) => best = read,
                                Err(_) => drop(good.pop()),
                            }
                        }
                        if !good.is_empty() {
                            all.insert(key.clone(), Value::Array(good));
                            continue;
                        }
                    }
                    match old {
                        Some(old) => all.insert(key.clone(), old),
                        None => all.remove(key),
                    };
                }
            }
        }
        best.version = 3;
        best
    }

    /// The saved settings, and whether they could be read. A file that can't be is set aside, never written over.
    pub fn load(folder: &Path) -> (Self, bool) {
        let path = folder.join("preferences.json");
        match std::fs::read(&path) {
            Ok(saved) if serde_json::from_slice::<Map<String, Value>>(&saved).is_ok() => (Self::read(&saved), true),
            // The first start of this version: the settings of the one before.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                (sys::earlier_preferences().map_or_else(Self::default, |saved| Self::read(&saved)), true)
            }
            _ => {
                let _ = std::fs::rename(&path, path.with_extension(format!("json.unreadable-{}", chrono::Utc::now().timestamp())));
                (Self::default(), false)
            }
        }
    }

    pub fn save(&self, folder: &Path) {
        let _ = std::fs::create_dir_all(folder);
        if let Ok(data) = serde_json::to_vec_pretty(self) {
            let _ = write_atomically(&folder.join("preferences.json"), &data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shortcut::{Lone, Modifiers};

    #[test]
    fn a_broken_file_is_kept_and_a_broken_item_costs_only_itself() {
        let folder = std::env::temp_dir().join(format!("outloud-prefs-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("preferences.json"), "{\"words\":[\"Ta").unwrap();
        assert_eq!(Preferences::load(&folder), (Preferences::default(), false));
        let kept = std::fs::read_dir(&folder).unwrap().flatten().next().unwrap().path();
        assert!(kept.to_string_lossy().contains("unreadable") && std::fs::read_to_string(kept).unwrap().contains("Ta"));
        std::fs::remove_dir_all(&folder).unwrap();
        let read = Preferences::read(br#"{"ownModels":[{"id":"a/b","name":"A","megabytes":5},{"id":7}],"words":["x",3,"y"]}"#);
        assert_eq!((read.own_models.len(), read.words), (1, vec!["x".to_string(), "y".into()]));
    }

    #[test]
    fn reads_what_the_swift_app_saved() {
        let saved = r#"{"version":2,"dictate":{"keys":{"modifiers":2,"code":49}},"inbox":{"modifier":{"_0":"rightOption"}},
            "cancel":null,"project":"file:///Users/me/My%20code/","theme":"dark","heard":{"ru":{"recordings":2,"words":30}},
            "unloadsAfter":null,"soundVolume":0.25,"overlayPosition":"sideways","styles":[{"id":"5E0E3D60-0000-4000-8000-000000000000",
            "bundleID":"com.apple.mail","appName":"Mail","instructions":"Polite"}]}"#;
        let read = Preferences::read(saved.as_bytes());
        assert_eq!(read.dictate, Some(Shortcut::keys("Space", Modifiers::OPTION)));
        assert_eq!(read.inbox, Some(Shortcut::Modifier(Lone::RightOption)));
        assert_eq!(read.cancel, None);
        assert_eq!(read.project, Some(PathBuf::from("/Users/me/My code")));
        assert_eq!((read.theme, read.unloads_after, read.sound_volume), (Theme::Dark, None, 0.25));
        assert_eq!(read.overlay_position, OverlayPosition::Bottom);
        assert_eq!((read.heard["ru"].words, read.styles[0].app.as_str()), (30, "com.apple.mail"));
        let again = Preferences::read(&serde_json::to_vec(&read).unwrap());
        assert_eq!(again, read);
    }
}
