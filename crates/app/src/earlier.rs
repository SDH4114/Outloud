//! The app was called Talky up to 0.7. The first start under the new name takes everything over from it.

use serde_json::Value;
use std::{fs, io, path::Path};

/// Copies what the app had under its old name, unless this one already has something of its own. Returns whether it did.
/// The old folder stays as it is: nobody loses anything, and the old app goes on working.
/// After an error there is still no new folder, so that the next start can try again.
pub fn bring_over(old: &Path, new: &Path) -> io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    // Half a copy must not pass for a whole one after a crash, so it gets its name at the end.
    let part = new.with_extension("part");
    let _ = fs::remove_dir_all(&part);
    let done = copy(old, &part).and_then(|()| {
        for name in ["history.json", "preferences.json"] {
            readdress(&part.join(name), old, new)?;
        }
        fs::rename(&part, new)
    });
    if done.is_err() {
        let _ = fs::remove_dir_all(&part);
    }
    done.map(|()| true)
}

/// On a Mac's disk a copy shares its bytes with the original, so hours of recordings take no time and no room.
fn copy(from: &Path, to: &Path) -> io::Result<()> {
    fs::create_dir_all(to)?;
    for file in fs::read_dir(from)? {
        let file = file?;
        // What the web view keeps for itself is made anew.
        if file.file_name() == "WebView" {
            continue;
        }
        let to = to.join(file.file_name());
        // A link is followed, as someone may keep long recordings elsewhere. One that leads nowhere has nothing to copy.
        let kind = match fs::metadata(file.path()) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            kind => kind?,
        };
        if kind.is_dir() {
            copy(&file.path(), &to)?;
        } else if kind.is_file() {
            fs::copy(file.path(), to)?;
        }
    }
    Ok(())
}

/// The history says where recordings are; it should mean the copies.
fn readdress(file: &Path, old: &Path, new: &Path) -> io::Result<()> {
    let text = match fs::read_to_string(file) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        // Not text: the reader sets such a file aside itself.
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Ok(()),
        Err(error) => return Err(error),
    };
    let Ok(mut all) = serde_json::from_str::<Value>(&text) else { return Ok(()) };
    let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
    // The Swift app wrote its addresses as links.
    let link = |path: &str| format!("file://{}", path.replace(' ', "%20"));
    let is_changed = move_paths(&mut all, &[(old.to_string(), new.to_string()), (link(&old), link(&new))]);
    if is_changed { fs::write(file, serde_json::to_vec(&all)?) } else { Ok(()) }
}

/// Changes what is a path into the old folder as a whole. What people said or wrote stays word for word.
fn move_paths(value: &mut Value, moves: &[(String, String)]) -> bool {
    const WORDS: [&str; 6] = ["text", "output", "title", "words", "snippets", "instructions"];
    match value {
        Value::String(text) => {
            let moved = moves.iter().find_map(|(old, new)| {
                let rest = text.strip_prefix(old.as_str())?;
                rest.starts_with(['/', '\\']).then(|| format!("{new}{rest}"))
            });
            moved.map(|moved| *text = moved).is_some()
        }
        // `|`, not `||`: all of them are to be changed.
        Value::Array(items) => items.iter_mut().fold(false, |any, item| move_paths(item, moves) | any),
        Value::Object(fields) => {
            let paths = fields.iter_mut().filter(|(name, _)| !WORDS.contains(&name.as_str()));
            paths.fold(false, |any, (_, item)| move_paths(item, moves) | any)
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_everything_over_once_and_leaves_the_old_alone() {
        let home = tempfile::tempdir().unwrap();
        let (old, new) = (home.path().join("App Support/Talky"), home.path().join("App Support/Outloud"));
        assert!(!bring_over(&old, &new).unwrap(), "there is nothing to take over");
        fs::create_dir_all(old.join("Recordings")).unwrap();
        fs::create_dir_all(old.join("WebView")).unwrap();
        fs::write(old.join("Recordings/a.wav"), "sound").unwrap();
        let quoted = |path: &Path| serde_json::to_string(&path.to_string_lossy()).unwrap();
        let before = format!("[{},\"file://{}/Recordings/a.wav\",\"Talky/ stays\"]", quoted(&old.join("Recordings").join("a.wav")), old.to_string_lossy().replace('\\', "\\\\").replace(' ', "%20"));
        fs::write(old.join("history.json"), &before).unwrap();

        assert!(bring_over(&old, &new).unwrap());
        assert_eq!(fs::read_to_string(new.join("Recordings/a.wav")).unwrap(), "sound");
        assert!(!new.join("WebView").exists() && !new.with_extension("part").exists());
        let after = fs::read_to_string(new.join("history.json")).unwrap();
        let said = old.join("notes").to_string_lossy().into_owned();
        let mut entry = serde_json::json!({ "path": said, "transcript": { "segments": [{ "text": said }] } });
        assert!(move_paths(&mut entry, &[(old.to_string_lossy().into(), "/new".into())]));
        assert_eq!(entry["transcript"]["segments"][0]["text"], serde_json::json!(said));
        assert!(entry["path"].as_str().unwrap().starts_with("/new"));
        assert!(after.contains(&quoted(&new.join("Recordings").join("a.wav"))) && after.contains("Outloud/Recordings/a.wav"));
        assert!(after.contains("Talky/ stays") && after.matches("Talky").count() == 1, "{after}");
        assert_eq!(fs::read_to_string(old.join("history.json")).unwrap(), before);

        fs::write(new.join("history.json"), "mine").unwrap();
        assert!(!bring_over(&old, &new).unwrap());
        assert_eq!(fs::read_to_string(new.join("history.json")).unwrap(), "mine");
    }

    #[cfg(unix)]
    #[test]
    fn follows_links_and_tries_again_after_an_error() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let home = tempfile::tempdir().unwrap();
        let (old, new, away) = (home.path().join("Talky"), home.path().join("Outloud"), home.path().join("away"));
        fs::create_dir_all(&old).unwrap();
        fs::create_dir_all(&away).unwrap();
        fs::write(away.join("a.wav"), "sound").unwrap();
        symlink(&away, old.join("Recordings")).unwrap();
        symlink(home.path().join("nowhere"), old.join("broken")).unwrap();
        let history = old.join("history.json");
        fs::write(&history, "[]").unwrap();
        fs::set_permissions(&history, fs::Permissions::from_mode(0o0)).unwrap();
        assert!(bring_over(&old, &new).is_err());
        assert!(!new.exists() && !new.with_extension("part").exists());
        fs::set_permissions(&history, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(bring_over(&old, &new).unwrap());
        assert_eq!(fs::read_to_string(new.join("Recordings/a.wav")).unwrap(), "sound");
        fs::remove_file(new.join("Recordings/a.wav")).unwrap();
        assert!(away.join("a.wav").exists(), "the copy is its own");
    }
}
