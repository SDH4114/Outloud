//! The names in a code project, for the recogniser to expect.

use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};

const SOURCES: &[&str] =
    &["swift", "rs", "py", "ts", "tsx", "js", "jsx", "go", "c", "h", "cc", "cpp", "hpp", "java", "kt", "rb", "lua", "zig", "cs"];
const SKIPPED: &[&str] = &["node_modules", "target", "build", "dist", "vendor", "venv", "__pycache__", "Pods", "DerivedData"];
static DECLARATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(?:class|struct|enum|protocol|trait|interface|type|actor|func|fn|def|function)\s+([A-Za-z_]\w{3,40})").expect("a valid pattern")
});

/// The project's folder: the closest one at or above `path` that is a git repository.
pub fn root(path: &Path) -> Option<PathBuf> {
    path.ancestors().find(|folder| folder.join(".git").exists()).map(Path::to_path_buf)
}

/// Up to 40 names, the most telling first: names of files and of what is declared in several
/// places, and only those a recogniser would get wrong (`snake_case`, `CamelCase`).
pub fn terms(root: &Path) -> Vec<String> {
    let mut scores: HashMap<String, usize> = HashMap::new();
    let mut files = 0;
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for item in fs::read_dir(folder).into_iter().flatten().flatten() {
            let (path, name) = (item.path(), item.file_name().to_string_lossy().into_owned());
            // Links aren't followed: they may lead round in a circle.
            let Ok(info) = item.metadata() else { continue };
            if name.starts_with('.') || files >= 1500 {
                continue;
            }
            if info.is_dir() {
                if !SKIPPED.contains(&name.as_str()) {
                    folders.push(path);
                }
                continue;
            }
            let is_source = path.extension().and_then(|e| e.to_str()).is_some_and(|e| SOURCES.contains(&e));
            if !is_source || !info.is_file() || info.len() >= 400_000 {
                continue;
            }
            files += 1;
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()).filter(|s| is_distinctive(s)) {
                *scores.entry(stem.to_string()).or_default() += 3;
            }
            let Ok(source) = fs::read_to_string(&path) else { continue };
            let declared: HashSet<_> = DECLARATION.captures_iter(&source).map(|c| c.extract::<1>().1[0]).filter(|t| is_distinctive(t)).collect();
            for term in declared {
                *scores.entry(term.to_string()).or_default() += 1;
            }
        }
    }
    let mut found: Vec<_> = scores.into_iter().filter(|(name, _)| !name.to_lowercase().contains("test")).collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    found.into_iter().take(40).map(|(name, _)| name).collect()
}

fn is_distinctive(name: &str) -> bool {
    let trimmed = name.trim_matches('_');
    (5..=32).contains(&name.chars().count()) && (trimmed.contains('_') || trimmed.chars().skip(1).any(char::is_uppercase))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_projects_names() {
        let folder = tempfile::tempdir().unwrap();
        for sub in [".git", "src/deep", "node_modules"] {
            fs::create_dir_all(folder.path().join(sub)).unwrap();
        }
        fs::write(folder.path().join("src/deep/engine_supervisor.rs"), "struct EngineSupervisor {}\nfn load_model() {}\nfn main() {}").unwrap();
        fs::write(folder.path().join("node_modules/x.js"), "class HiddenThing {}").unwrap();
        assert_eq!(root(&folder.path().join("src/deep")).as_deref(), Some(folder.path()));
        assert_eq!(terms(folder.path()), ["engine_supervisor", "EngineSupervisor", "load_model"]);
    }
}
