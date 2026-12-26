//! Adds spoken thoughts to a daily Markdown note.

use chrono::NaiveDateTime;
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

/// Adds `- 14:05 text` to the end of the day's note, creating it if need be: `2026-12-24.md`, the name
/// Obsidian's daily notes use by default. Nothing already in the note is rewritten.
pub fn append(text: &str, folder: &Path, at: NaiveDateTime) -> io::Result<PathBuf> {
    let entry = format!("- {} {}\n", at.format("%H:%M"), text.lines().filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n  "));
    let path = folder.join(at.format("%Y-%m-%d.md").to_string());
    fs::create_dir_all(folder)?;
    let mut file = OpenOptions::new().read(true).append(true).create(true).open(&path)?;
    let mut needs_newline = false;
    if file.seek(SeekFrom::End(0))? > 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        needs_newline = last != *b"\n";
    }
    file.write_all(format!("{}{entry}", if needs_newline { "\n" } else { "" }).as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_appends() {
        let folder = tempfile::tempdir().unwrap();
        let at = "2026-12-24T14:05:00".parse().unwrap();
        let note = append("Первая", folder.path(), at).unwrap();
        assert!(note.ends_with("2026-12-24.md"));
        assert_eq!(fs::read_to_string(&note).unwrap(), "- 14:05 Первая\n");
        fs::write(&note, "# Day\nno newline at end").unwrap();
        append("Вторая\nстрока", folder.path(), at).unwrap();
        assert_eq!(fs::read_to_string(&note).unwrap(), "# Day\nno newline at end\n- 14:05 Вторая\n  строка\n");
    }
}
