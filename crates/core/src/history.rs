use crate::{Transcript, text};
use chrono::{DateTime, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Dictation,
    Inbox,
    Edit,
    File,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: Uuid,
    pub date: DateTime<Utc>,
    pub kind: Kind,
    pub transcript: Transcript,
    /// The text as it was typed, when that differs from what was heard.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    /// The app it was typed into, or the file it came from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The user's own name for it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Where the original file was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    /// On the Mac, finds the original file again, even renamed or moved. In base 64.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bookmark: Option<String>,
    /// Length of the audio, in seconds.
    pub duration: f64,
}

impl Entry {
    pub fn new(kind: Kind, transcript: Transcript, duration: f64) -> Self {
        Self {
            id: Uuid::new_v4(),
            // The file keeps whole seconds.
            date: Utc::now().trunc_subsecs(0),
            kind,
            transcript,
            output: None,
            source: None,
            title: None,
            path: None,
            bookmark: None,
            duration,
        }
    }

    pub fn text(&self) -> String {
        self.output.clone().unwrap_or_else(|| self.transcript.text())
    }
}

/// Everything transcribed, newest first, kept in one JSON file.
#[derive(Clone, Debug)]
pub struct History {
    entries: Vec<Entry>,
    path: PathBuf,
    /// There is a history that could be neither read nor set aside, so nothing may be written over it.
    is_locked: bool,
}

impl History {
    /// Opens the history at `path`. A file that can't be read is set aside, never overwritten.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let set_aside = || fs::rename(&path, path.with_extension(format!("json.unreadable-{}", Utc::now().timestamp())));
        let (entries, is_locked) = match fs::read(&path) {
            Ok(data) => serde_json::from_slice(&data).map_or_else(|_| (vec![], set_aside().is_err()), |entries| (entries, false)),
            // It may well be whole, and readable the next time.
            Err(error) => (vec![], error.kind() != io::ErrorKind::NotFound),
        };
        Self { entries, path, is_locked }
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Adds `entry` and forgets the oldest ones beyond `limit`; `None` keeps everything.
    pub fn add(&mut self, entry: Entry, limit: Option<usize>) -> io::Result<()> {
        self.entries.insert(0, entry);
        let old = self.excess(limit);
        self.remove(&old)
    }

    /// Puts deleted entries back where they were.
    pub fn restore(&mut self, deleted: &[Entry]) -> io::Result<()> {
        for entry in deleted {
            if !self.entries.iter().any(|e| e.id == entry.id) {
                self.entries.push(entry.clone());
            }
        }
        self.entries.sort_by_key(|e| std::cmp::Reverse(e.date));
        self.save()
    }

    /// The entries beyond the newest `limit`. What was said and transcripts of files are counted apart,
    /// so that ten short dictations don't push out a lecture.
    pub fn excess(&self, limit: Option<usize>) -> HashSet<Uuid> {
        let Some(limit) = limit else { return HashSet::new() };
        let (files, said): (Vec<_>, Vec<_>) = self.entries.iter().partition(|e| e.kind == Kind::File);
        files.iter().skip(limit).chain(said.iter().skip(limit)).map(|e| e.id).collect()
    }

    /// Gives an entry a name; `None` takes it away.
    pub fn rename(&mut self, id: Uuid, title: Option<String>) -> io::Result<()> {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else { return Ok(()) };
        entry.title = title;
        self.save()
    }

    pub fn remove(&mut self, ids: &HashSet<Uuid>) -> io::Result<()> {
        self.entries.retain(|e| !ids.contains(&e.id));
        self.save()
    }

    /// Entries with every word of `query` somewhere in their text, name or source.
    pub fn search(&self, query: &str) -> Vec<&Entry> {
        let query = text::fold(query);
        let words: Vec<_> = query.split_whitespace().collect();
        self.entries
            .iter()
            .filter(|e| {
                if words.is_empty() {
                    return true;
                }
                let all = text::fold(&[Some(e.text().as_str()), e.source.as_deref(), e.title.as_deref()].map(Option::unwrap_or_default).join("\n"));
                words.iter().all(|w| all.contains(w))
            })
            .collect()
    }

    fn save(&self) -> io::Result<()> {
        if self.is_locked {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        write_atomically(&self.path, &serde_json::to_vec(&self.entries)?)
    }
}

/// Writes a file so that it's never seen half-written.
pub fn write_atomically(path: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".new");
    let new = path.with_file_name(name);
    let mut file = fs::File::create(&new)?;
    file.write_all(data)?;
    // Or a power cut after renaming could leave an empty file in place of the good one.
    file.sync_all()?;
    drop(file);
    fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Segment;

    fn entry(text: &str, source: Option<&str>) -> Entry {
        let transcript = Transcript { segments: vec![Segment::new(0.0, 1.0, text)], language: None };
        Entry { source: source.map(String::from), ..Entry::new(Kind::Dictation, transcript, 1.0) }
    }
    fn texts(history: &History) -> Vec<String> {
        history.entries.iter().map(Entry::text).collect()
    }

    #[test]
    fn survives_reopening() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("deep/history.json");
        let mut history = History::open(&path);
        let named = entry("первая", None);
        history.add(named.clone(), None).unwrap();
        history.add(entry("second", Some("Zed")), None).unwrap();
        history.rename(named.id, Some("Идея для песни".into())).unwrap();
        let mut history = History::open(&path);
        assert_eq!(texts(&history), ["second", "первая"]);
        assert_eq!(history.search("ПЕРВ").len(), 1);
        assert_eq!(history.search("sec zed").len(), 1);
        assert!(history.search("sec none").is_empty());
        assert_eq!(history.search("песни")[0].id, named.id);
        history.rename(named.id, None).unwrap();
        history.remove(&HashSet::from([history.entries[0].id])).unwrap();
        assert_eq!(texts(&History::open(&path)), ["первая"]);
        assert_eq!(History::open(&path).entries[0].title, None);
    }

    #[test]
    fn reads_what_the_swift_app_wrote() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.json");
        fs::write(&path, r#"[{"duration":2.5,"date":"2026-12-25T09:37:12Z","kind":"file","bookmark":"Ym9vaw==","source":"Лекция.mp4",
            "id":"3F2504E0-4F89-41D3-9A0C-0305E82C3301","transcript":{"language":"ru","segments":[{"start":0,"end":1.5,"text":"Они"}]}}]"#).unwrap();
        let history = History::open(&path);
        assert_eq!(texts(&history), ["Они"]);
        assert_eq!(history.entries[0].bookmark.as_deref(), Some("Ym9vaw=="));
    }

    #[test]
    fn only_the_newest_are_kept() {
        let folder = tempfile::tempdir().unwrap();
        let mut history = History::open(folder.path().join("history.json"));
        history.add(Entry::new(Kind::File, Transcript::default(), 60.0), Some(3)).unwrap();
        for i in 1..=5 {
            history.add(entry(&i.to_string(), None), Some(3)).unwrap();
        }
        assert_eq!(texts(&history), ["5", "4", "3", ""], "the file is counted apart");
        assert_eq!([history.excess(Some(1)).len(), history.excess(None).len(), history.excess(Some(0)).len()], [2, 0, 4]);
    }

    #[test]
    fn deleted_ones_come_back_in_place() {
        let folder = tempfile::tempdir().unwrap();
        let mut history = History::open(folder.path().join("history.json"));
        for i in 1..=3 {
            let date = DateTime::from_timestamp(i * 100, 0).unwrap();
            history.add(Entry { date, ..entry(&i.to_string(), None) }, None).unwrap();
        }
        let middle = history.entries[1].clone();
        history.remove(&HashSet::from([middle.id])).unwrap();
        history.restore(&[middle.clone()]).unwrap();
        history.restore(&[middle]).unwrap();
        assert_eq!(texts(&history), ["3", "2", "1"]);
    }

    #[test]
    fn what_cannot_be_read_is_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        // A folder in its place can't be read as a file, whoever asks.
        let path = folder.path().join("history.json");
        fs::create_dir(&path).unwrap();
        assert!(History::open(&path).add(entry("new", None), None).is_err());
        assert!(path.is_dir());
    }

    #[test]
    fn a_damaged_file_is_set_aside() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("history.json");
        fs::write(&path, "{broken").unwrap();
        History::open(&path).add(entry("new", None), None).unwrap();
        let kept = fs::read_dir(folder.path()).unwrap().filter(|f| f.as_ref().unwrap().file_name().to_string_lossy().contains("unreadable"));
        assert_eq!(kept.count(), 1);
    }
}
