//! Finds, downloads and deletes models, in the cache that Hugging Face tools share.
//!
//! A model goes by its id: `owner/repository` for an MLX model, `owner/repository/file.gguf` for a ggml one, of which
//! a repository usually has several, or the path of the user's own file or folder.

use crate::{Cancel, Error, Result};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use serde_json::Value;
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use transcribe_cpp as cpp;

/// A speech model on offer.
#[derive(Clone, Debug, PartialEq)]
pub struct SpeechModel {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub megabytes: u64,
    /// Share of words written wrong, in percent, over the languages measured that it knows (docs/benchmarks.md).
    /// `None` when never measured.
    pub errors: Option<f64>,
    /// Seconds of speech written per second on an M3 Pro; zero when never measured.
    pub speed: f64,
}

impl SpeechModel {
    pub fn is_own_file(&self) -> bool {
        Path::new(&self.id).is_absolute()
    }
    pub fn is_ggml(&self) -> bool {
        is_ggml(&self.id)
    }
    /// Only Whisper can be told what to expect: the user's words and their languages.
    pub fn takes_hints(&self) -> bool {
        let name = self.name.to_lowercase();
        ["whisper", "turbo", "ggml-"].iter().any(|w| name.contains(w)) || self.id.to_lowercase().contains("whisper")
    }
}

/// How a model on disk is stored.
#[derive(Clone, Debug, PartialEq)]
pub enum Format {
    /// A `.gguf` or `.bin` file.
    Ggml(PathBuf),
    /// A folder with `config.json` and `.safetensors`.
    Mlx,
    /// A folder with TinyASR's files.
    Tiny,
}

/// Many small models that go as one: which of its files are downloaded depends on the languages someone speaks.
pub const TINY: &str = "TelegramMessenger/TinyASR";
/// Tells speech from silence, and one language from another.
const TINY_ALWAYS: [&str; 2] = ["silero_vad.onnx.gz", "tinylid.bin.gz"];
/// The languages of each model, which are its file's name too.
const TINY_MODELS: [&str; 38] = [
    "am", "ar", "be", "bg-sr-hr-bs-sl-mk", "bn", "el", "en-es-it-pt", "en-fa", "en-km", "en-ru-uk", "fa", "fr-de", "gu-bn-pa-si-or-as",
    "he", "hi-mr-ur", "hu-fi-et", "id-ms", "ja", "ka-hy", "kk-ky", "ko", "ku", "lt-lv", "mn", "my", "nl-sv-no-da-is-af", "pl-cs-sk",
    "ro-sq", "ta-te-kn-ml", "tg", "th-lo", "tk", "tr-az", "tt-ba", "uz", "vi", "yue", "zh",
];

/// The files TinyASR needs for these languages: as few as will do. English when it knows none of them.
fn tiny_files(languages: &[String]) -> Vec<String> {
    let knows = |model: &str, language: &str| model.split('-').any(|l| l == language);
    let mut left: Vec<&str> = languages.iter().map(String::as_str).filter(|l| TINY_MODELS.iter().any(|m| knows(m, l))).collect();
    if left.is_empty() {
        left.push("en");
    }
    let mut files: Vec<String> = TINY_ALWAYS.iter().map(|f| format!("models/{f}")).collect();
    while !left.is_empty() {
        let count = |model: &str| left.iter().filter(|l| knows(model, l)).count();
        // The first of the best, so that it's always the same one.
        let best = TINY_MODELS.iter().rev().max_by_key(|m| count(m)).expect("there are models");
        left.retain(|l| !knows(best, l));
        files.push(format!("models/{best}.tzf.gz"));
    }
    files
}

/// TinyASR's files in a folder, of whatever languages.
fn tiny_in(folder: &Path) -> Vec<String> {
    let mut names = contents(&folder.join("models"));
    names.retain(|n| (n.ends_with(".tzf.gz") || TINY_ALWAYS.contains(&n.as_str())) && folder.join("models").join(n).is_file());
    names.into_iter().map(|n| format!("models/{n}")).collect()
}

fn is_tiny(folder: &Path) -> bool {
    let files = tiny_in(folder);
    TINY_ALWAYS.iter().all(|f| files.contains(&format!("models/{f}"))) && files.len() > TINY_ALWAYS.len()
}

/// Whether the model is here, but not for all of these languages.
pub fn lacks(id: &str, languages: &[String]) -> bool {
    id == TINY && local(id).is_some_and(|folder| tiny_files(languages).iter().any(|f| !folder.join(f).is_file()))
}

fn is_ggml(name: &str) -> bool {
    let name = name.to_lowercase();
    name.ends_with(".gguf") || name.ends_with(".bin")
}

pub fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

pub fn format(path: &Path) -> Result<Format> {
    if path.is_file() {
        return if is_ggml(&name(path)) { Ok(Format::Ggml(path.to_path_buf())) } else { Err(Error::UnsupportedModel(name(path))) };
    }
    if is_tiny(path) {
        return Ok(Format::Tiny);
    }
    let config = fs::read(path.join("config.json")).map_err(|_| Error::ModelIncomplete(name(path)))?;
    if !is_mlx_speech(&config) {
        return Err(Error::UnsupportedModel(name(path)));
    }
    if is_complete(path) { Ok(Format::Mlx) } else { Err(Error::ModelIncomplete(name(path))) }
}

/// Whether `config.json` is that of a multilingual Whisper or a Parakeet TDT, which the MLX side can run.
fn is_mlx_speech(config: &[u8]) -> bool {
    let Ok(config) = serde_json::from_slice::<Value>(config) else { return false };
    let vocabulary = config.get("n_vocab").or(config.get("vocab_size")).and_then(Value::as_u64);
    let is_whisper = config.get("n_audio_state").is_some() || config.get("encoder_attention_heads").is_some();
    is_whisper && matches!(vocabulary, Some(51_865 | 51_866)) || is_parakeet(&config)
}

/// The family has other members: streaming ones, and ones that don't say how long a token lasts.
pub(crate) fn is_parakeet(config: &Value) -> bool {
    let encoder = &config["encoder"];
    config["model_defaults"]["tdt_durations"].as_array().is_some_and(|d| !d.is_empty())
        && config["joint"]["vocabulary"].as_array().is_some_and(|v| !v.is_empty())
        && encoder["subsampling"] == "dw_striding"
        && encoder["causal_downsampling"] != true
        && encoder["self_attention_model"] == "rel_pos"
        && encoder["conv_norm_type"] == "batch_norm"
}

pub fn folder() -> PathBuf {
    let from = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    from("HF_HUB_CACHE").or_else(|| from("HF_HOME").map(|h| h.join("hub"))).unwrap_or_else(|| {
        let home = from(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
        home.join(".cache").join("huggingface").join("hub")
    })
}

/// `owner/repository` and, for a ggml model, the file in it.
fn split(id: &str) -> Option<(String, Option<&str>)> {
    let mut parts = id.splitn(3, '/');
    let (owner, repository, file) = (parts.next()?, parts.next()?, parts.next());
    let is_plain = |s: &str| !s.is_empty() && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    let is_safe = file.is_none_or(|f| f.split('/').all(is_plain));
    (is_plain(owner) && is_plain(repository) && is_safe).then(|| (format!("{owner}/{repository}"), file))
}

fn repository_folder(repository: &str) -> PathBuf {
    folder().join(format!("models--{}", repository.replace('/', "--")))
}

/// Every downloaded revision of a repository, the current one first. Files that a newer one didn't need stay in older ones.
fn snapshots(whole: &Path) -> Vec<PathBuf> {
    let current = fs::read_to_string(whole.join("refs").join("main")).unwrap_or_default();
    let mut names = contents(&whole.join("snapshots"));
    names.sort_by_key(|name| (name != current.trim(), name.clone()));
    names.into_iter().map(|name| whole.join("snapshots").join(name)).filter(|s| s.is_dir()).collect()
}

fn find(whole: &Path, file: Option<&str>) -> Option<PathBuf> {
    snapshots(whole).into_iter().find_map(|snapshot| match file {
        Some(file) => Some(snapshot.join(file)).filter(|f| f.is_file()),
        None => (is_complete(&snapshot) || is_tiny(&snapshot)).then_some(snapshot),
    })
}

/// Where the model is on disk; `None` if it isn't, or only partly.
pub fn local(id: &str) -> Option<PathBuf> {
    if Path::new(id).is_absolute() {
        let path = PathBuf::from(id);
        return format(&path).is_ok().then_some(path);
    }
    let (repository, file) = split(id)?;
    find(&repository_folder(&repository), file)
}

fn is_complete(folder: &Path) -> bool {
    let names = contents(folder);
    let weights: Vec<_> = names.iter().filter(|n| n.ends_with(".safetensors")).collect();
    // A model in parts says in their names how many there are.
    let parts = weights.iter().find_map(|n| n.strip_suffix(".safetensors")?.rsplit_once("-of-")?.1.parse::<usize>().ok());
    names.iter().any(|n| n == "config.json") && weights.len() >= parts.unwrap_or(1) && weights.iter().all(|n| folder.join(n).is_file())
}

fn contents(folder: &Path) -> Vec<String> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect()
}

/// Checks that `path` holds a model that runs here, and returns its size in megabytes.
pub fn inspect(path: &Path) -> Result<u64> {
    let size = |file: &Path| fs::metadata(file).map_or(0, |m| m.len());
    match format(path)? {
        Format::Ggml(file) => {
            check_ggml(&file)?;
            Ok(size(&file) / 1_000_000)
        }
        Format::Tiny => Ok(tiny_in(path).iter().map(|n| size(&path.join(n))).sum::<u64>() / 1_000_000),
        Format::Mlx if cfg!(target_os = "macos") => Ok(contents(path).iter().map(|n| size(&path.join(n))).sum::<u64>() / 1_000_000),
        Format::Mlx => Err(Error::MlxElsewhere(name(path))),
    }
}

/// Reads only the beginning of the file: enough to know that it isn't, say, a language model.
fn check_ggml(file: &Path) -> Result<()> {
    let unsupported = || Error::UnsupportedModel(name(file));
    let mut magic = [0; 4];
    File::open(file).and_then(|mut f| f.read_exact(&mut magic)).map_err(|_| unsupported())?;
    match &magic {
        // whisper.cpp's own format holds nothing but Whisper.
        b"lmgg" => Ok(()),
        b"GGUF" => {
            crate::ggml::prepare();
            let options = cpp::ModelOptions { metadata_only: true, ..Default::default() };
            let model = cpp::Model::load_with(file, &options).map_err(|_| unsupported())?;
            if model.roles().contains(cpp::Role::Asr) { Ok(()) } else { Err(unsupported()) }
        }
        _ => Err(unsupported()),
    }
}

/// Speech models that other tools left in the shared cache.
pub fn others(known: &HashSet<String>) -> Vec<(String, u64)> {
    let mut found = vec![];
    for name in contents(&folder()) {
        let Some(repository) = name.strip_prefix("models--").map(|n| n.replacen("--", "/", 1)) else { continue };
        let whole = folder().join(&name);
        if cfg!(target_os = "macos")
            && !known.contains(&repository)
            && let Some(Ok(megabytes)) = find(&whole, None).map(|snapshot| inspect(&snapshot))
        {
            found.push((repository.clone(), megabytes));
        }
        let files: HashSet<_> = snapshots(&whole).iter().flat_map(|s| contents(s)).filter(|f| is_ggml(f)).collect();
        for file in files {
            let id = format!("{repository}/{file}");
            if !known.contains(&id)
                && let Some(Ok(megabytes)) = find(&whole, Some(&file)).map(|file| inspect(&file))
            {
                found.push((id, megabytes));
            }
        }
    }
    found.sort();
    found
}

/// Whether there is a model in a folder or in those inside it, or something else worth keeping.
fn has_models(folder: &Path) -> bool {
    files_in(folder).iter().any(|f| {
        let is_big = || fs::metadata(f).is_ok_and(|m| m.len() > 5_000_000);
        is_ggml(&name(f)) || f.extension().is_some_and(|e| e == "safetensors") || is_big()
    })
}

fn files_in(folder: &Path) -> Vec<PathBuf> {
    let all = contents(folder).into_iter().map(|name| folder.join(name));
    all.flat_map(|path| if path.is_dir() { files_in(&path) } else { vec![path] }).collect()
}

/// Deletes a downloaded model from the shared cache. A file or folder the user brought along is theirs to delete.
pub fn delete(id: &str) -> std::io::Result<()> {
    if Path::new(id).is_absolute() {
        return Ok(());
    }
    let Some((repository, file)) = split(id) else { return Ok(()) };
    let whole = repository_folder(&repository);
    if whole.exists() { delete_from(&whole, file) } else { Ok(()) }
}

/// Takes one model out of a repository's folder, which may hold others: more files, or other revisions.
fn delete_from(whole: &Path, file: Option<&str>) -> std::io::Result<()> {
    let mut freed = HashSet::new();
    for snapshot in snapshots(whole) {
        let names = file.map_or_else(|| contents(&snapshot).into_iter().filter(|n| is_wanted(n)).chain(tiny_in(&snapshot)).collect(), |f| vec![f.to_string()]);
        for link in names.iter().map(|name| snapshot.join(name)) {
            // The cache holds links to the real files.
            freed.extend(fs::canonicalize(&link));
            if fs::symlink_metadata(&link).is_ok() {
                fs::remove_file(&link)?;
            }
        }
    }
    let left = whole.join("snapshots");
    if !has_models(&left) {
        return fs::remove_dir_all(whole);
    }
    let used: HashSet<_> = files_in(&left).iter().filter_map(|f| fs::canonicalize(f).ok()).collect();
    let own = fs::canonicalize(whole)?;
    freed.difference(&used).filter(|f| f.starts_with(&own) && f.exists()).try_for_each(fs::remove_file)
}

// Downloading

const HUB: &str = "https://huggingface.co";

#[derive(Deserialize)]
struct Listing {
    sha: String,
    siblings: Vec<Remote>,
}

#[derive(Deserialize)]
struct Remote {
    rfilename: String,
    #[serde(default)]
    size: u64,
    #[serde(rename = "blobId")]
    blob: Option<String>,
    lfs: Option<Lfs>,
}

#[derive(Deserialize)]
struct Lfs {
    sha256: String,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        // A server gone silent counts as cut off; a slow one doesn't.
        .timeout_per_read(Some(Duration::from_secs(30)))
        .build()
        .into()
}

fn on_hub(id: &str) -> impl Fn(ureq::Error) -> Error {
    let id = id.to_string();
    move |error| match error {
        // Too many requests: that passes.
        ureq::Error::StatusCode(429) => Error::Offline,
        ureq::Error::StatusCode(400..=499) => Error::NotOnHub(id.clone()),
        _ => Error::Offline,
    }
}

fn list(repository: &str) -> Result<Listing> {
    let url = format!("{HUB}/api/models/{repository}/revision/main?blobs=true");
    let mut response = agent().get(&url).call().map_err(on_hub(repository))?;
    response.body_mut().read_json().map_err(on_hub(repository))
}

/// What the user typed: an id, or the address of a page.
pub fn clean_id(text: &str) -> String {
    let text = text.trim().trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("huggingface.co/");
    let text = text.split(['?', '#']).next().unwrap_or_default().trim_matches('/');
    text.replacen("/blob/main", "", 1).replacen("/resolve/main", "", 1).replacen("/tree/main", "", 1)
}

/// The models in a repository that run here, with their sizes in megabytes, before downloading gigabytes.
pub fn offers(text: &str) -> Result<Vec<(String, u64)>> {
    let id = clean_id(text);
    let (repository, file) = split(&id).ok_or_else(|| Error::NotOnHub(id.clone()))?;
    if repository == TINY {
        return Ok(all().into_iter().filter(|m| m.id == TINY).map(|m| (m.id, m.megabytes)).collect());
    }
    let listing = list(&repository)?;
    let mut found: Vec<_> = listing
        .siblings
        .iter()
        .filter(|f| is_ggml(&f.rfilename) && file.is_none_or(|wanted| wanted == f.rfilename))
        // PyTorch's weights are .bin files too.
        .filter(|f| !f.rfilename.contains("pytorch_model") && !f.rfilename.contains("training_args"))
        .map(|f| (format!("{repository}/{}", f.rfilename), f.size / 1_000_000))
        .collect();
    found.sort_by_key(|(_, size)| *size);
    if file.is_some() || !found.is_empty() {
        return if found.is_empty() { Err(Error::NotOnHub(id)) } else { Ok(found) };
    }
    let weights: u64 = listing.siblings.iter().filter(|f| f.rfilename.ends_with(".safetensors")).map(|f| f.size).sum();
    let url = format!("{HUB}/{repository}/resolve/{}/config.json", listing.sha);
    let config = agent().get(&url).call().and_then(|mut r| r.body_mut().read_to_vec()).map_err(|_| Error::UnsupportedModel(id.clone()))?;
    if weights == 0 || !is_mlx_speech(&config) {
        return Err(Error::UnsupportedModel(id));
    }
    if cfg!(target_os = "macos") { Ok(vec![(repository, weights / 1_000_000)]) } else { Err(Error::MlxElsewhere(id)) }
}

fn is_wanted(name: &str) -> bool {
    ["generation_config.json", "tokenizer.json", "tokenizer_config.json", "config.json"].contains(&name)
        || name.ends_with(".safetensors") && !name.contains('/')
}

/// Downloads a model; stopped or cut off, the next try goes on where it was. Only TinyASR asks for the languages.
pub fn download(id: &str, languages: &[String], cancel: &Cancel, progress: &mut dyn FnMut(f64)) -> Result<PathBuf> {
    let (repository, file) = split(id).ok_or_else(|| Error::NotOnHub(id.into()))?;
    let listing = list(&repository)?;
    let tiny = if id == TINY { tiny_files(languages) } else { vec![] };
    let is_wanted = |name: &str| if id == TINY { tiny.iter().any(|f| f == name) } else { file.map_or_else(|| is_wanted(name), |w| w == name) };
    let wanted: Vec<_> = listing.siblings.iter().filter(|f| is_wanted(&f.rfilename)).collect();
    if wanted.is_empty() {
        return Err(Error::NotOnHub(id.into()));
    }
    let total = wanted.iter().map(|f| f.size).sum::<u64>().max(1) as f64;
    let folder = repository_folder(&repository);
    let snapshot = folder.join("snapshots").join(&listing.sha);
    let mut done = 0;
    for file in &wanted {
        let blob = file.lfs.as_ref().map(|l| &l.sha256).or(file.blob.as_ref()).ok_or_else(|| Error::NotOnHub(id.into()))?;
        if !blob.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(Error::NotOnHub(id.into()));
        }
        let blob = folder.join("blobs").join(blob);
        let target = snapshot.join(&file.rfilename);
        if !target.exists() {
            let url = format!("{HUB}/{repository}/resolve/{}/{}", listing.sha, file.rfilename);
            if !blob.exists() {
                let sha = file.lfs.as_ref().map(|l| l.sha256.as_str());
                fetch(&url, &blob, (file.size, sha), id, cancel, &mut |bytes| progress((done + bytes) as f64 / total))?;
            }
            place(&blob, &target).map_err(|_| Error::NotSaved(name(&target)))?;
        }
        done += file.size;
        progress(done as f64 / total);
    }
    let refs = folder.join("refs");
    fs::create_dir_all(&refs).and_then(|()| fs::write(refs.join("main"), &listing.sha)).map_err(|_| Error::NotSaved(id.into()))?;
    local(id).ok_or_else(|| Error::ModelIncomplete(id.into()))
}

/// Whether the file at `path` is the one with this hash.
fn is_whole(path: &Path, sha: &str) -> std::io::Result<bool> {
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()).eq_ignore_ascii_case(sha))
}

fn fetch(url: &str, blob: &Path, (size, sha): (u64, Option<&str>), id: &str, cancel: &Cancel, progress: &mut dyn FnMut(u64)) -> Result<()> {
    let unsaved = |_| Error::NotSaved(id.into());
    let part = blob.with_extension("outloud-incomplete");
    fs::create_dir_all(blob.parent().unwrap_or(Path::new("."))).map_err(unsaved)?;
    let mut tries = 0;
    loop {
        cancel.check()?;
        let mut have = fs::metadata(&part).map_or(0, |m| m.len());
        if have > size {
            File::create(&part).map_err(unsaved)?;
            have = 0;
        }
        if have == size && part.exists() {
            break;
        }
        let mut request = agent().get(url);
        if have > 0 {
            request = request.header("Range", format!("bytes={have}-"));
        }
        let result = request.call().map_err(on_hub(id)).and_then(|response| {
            let resumes = response.status().as_u16() == 206;
            let mut file = OpenOptions::new().create(true).write(true).append(resumes).truncate(!resumes).open(&part).map_err(unsaved)?;
            let mut have = if resumes { have } else { 0 };
            let mut body = response.into_body().into_with_config().limit(u64::MAX).reader();
            let mut buffer = vec![0; 1 << 18];
            loop {
                cancel.check()?;
                let count = body.read(&mut buffer).map_err(|_| Error::Offline)?;
                // It may have been a long wait, and another download of this file have begun since.
                cancel.check()?;
                if count == 0 {
                    return Ok(());
                }
                file.write_all(&buffer[..count]).map_err(unsaved)?;
                have += count as u64;
                progress(have.min(size));
            }
        });
        match result {
            Ok(()) if size == 0 => break,
            // Cut off, perhaps without an error: go on from there, but not for ever.
            Ok(()) | Err(Error::Offline) if tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(300 * tries));
            }
            Ok(()) => return Err(Error::Offline),
            Err(error) => return Err(error),
        }
    }
    if let Some(sha) = sha
        && !is_whole(&part, sha).map_err(unsaved)?
    {
        // Going on from here would never make it right.
        let _ = fs::remove_file(&part);
        return Err(Error::ModelIncomplete(id.into()));
    }
    fs::rename(&part, blob).map_err(unsaved)
}

/// Downloads any file, checked against its hash. What is missing after a break is asked for again.
pub fn fetch_file(url: &str, to: &Path, size: u64, sha: &str, cancel: &Cancel, progress: &mut dyn FnMut(u64)) -> Result<()> {
    fetch(url, to, (size, Some(sha)), url, cancel, progress)
}

/// Puts the file where tools look for it: a link, or the file itself where links need special rights.
fn place(blob: &Path, target: &Path) -> std::io::Result<()> {
    fs::create_dir_all(target.parent().unwrap_or(Path::new(".")))?;
    #[cfg(unix)]
    {
        let depth = target.strip_prefix(blob.parent().and_then(Path::parent).unwrap_or(blob)).map_or(3, |t| t.components().count());
        let up: PathBuf = std::iter::repeat_n("..", depth - 1).collect();
        std::os::unix::fs::symlink(up.join("blobs").join(blob.file_name().unwrap_or_default()), target)
    }
    #[cfg(not(unix))]
    fs::rename(blob, target)
}

// On offer

/// The models on offer here. The figures come from docs/benchmarks.md.
pub fn all() -> Vec<SpeechModel> {
    let model = |id: &str, name: &str, detail: &str, megabytes, errors, speed| SpeechModel {
        id: id.into(),
        name: name.into(),
        detail: detail.into(),
        megabytes,
        errors,
        speed,
    };
    let mut models = vec![];
    if cfg!(target_os = "macos") {
        models.extend([
            model("mlx-community/whisper-large-v3-turbo-asr-4bit", "Whisper Turbo",
                "Accurate and fast: the best choice for most", 466, Some(13.4), 11.9),
            model("transcriber-app/parakeet-tdt-0.6b-v3-mlx-4bit", "Parakeet v3",
                "By NVIDIA. Several times faster than Whisper, for 25 European languages only", 472, Some(6.5), 105.4),
            model("selcukkubur/parakeet-ultra-mlx", "Parakeet Ultra",
                "v3 trained further by Moondream. Better at mixed languages, just as fast", 1254, Some(5.8), 80.8),
            model("transcriber-app/parakeet-tdt-0.6b-v2-mlx-4bit", "Parakeet v2",
                "By NVIDIA. English only, as fast as v3", 466, Some(5.1), 105.4),
            model("mlx-community/parakeet-tdt_ctc-110m", "Parakeet 110M",
                "By NVIDIA. English only, the fastest of all", 459, Some(6.5), 133.7),
            model("mlx-community/whisper-large-v3-turbo-asr-8bit", "Whisper Turbo, precise",
                "Slightly slower, better with less common languages", 867, Some(11.8), 11.3),
            model("mlx-community/whisper-large-v3-asr-8bit", "Whisper Large v3",
                "The biggest. About as accurate as Turbo, and much slower", 1264, Some(11.6), 6.6),
            model("mlx-community/whisper-medium-asr-4bit", "Whisper Medium",
                "An older model. Turbo is more accurate at about the same speed", 438, Some(19.6), 10.4),
            model("mlx-community/whisper-small-asr-8bit", "Whisper Small",
                "Quick and decent in common languages", 261, Some(29.5), 22.0),
            model("mlx-community/whisper-base-asr-8bit", "Whisper Base",
                "Text at once, for simple phrases in common languages", 80, Some(41.3), 50.3),
            model("mlx-community/whisper-tiny-asr-8bit", "Whisper Tiny",
                "The fastest and smallest, for rough notes", 43, Some(50.1), 65.9),
        ]);
    }
    // On a Mac these run faster on MLX.
    if cfg!(not(target_os = "macos")) {
        models.extend([
            model("handy-computer/whisper-large-v3-turbo-gguf/whisper-large-v3-turbo-Q4_K_M.gguf", "Whisper Turbo",
                "Accurate and fast: the best choice for most", 536, Some(13.7), 13.6),
            model("handy-computer/parakeet-tdt-0.6b-v3-gguf/parakeet-tdt-0.6b-v3-Q4_K_M.gguf", "Parakeet v3",
                "By NVIDIA. Several times faster than Whisper, for 25 European languages only", 485, Some(7.2), 83.6),
            model("handy-computer/parakeet-ultra-gguf/parakeet-ultra-Q4_K_M.gguf", "Parakeet Ultra",
                "v3 trained further by Moondream. Better at mixed languages, just as fast", 486, Some(5.8), 61.5),
            model("handy-computer/parakeet-tdt-0.6b-v2-gguf/parakeet-tdt-0.6b-v2-Q4_K_M.gguf", "Parakeet v2",
                "By NVIDIA. English only, as fast as v3", 475, Some(6.0), 68.4),
            model("handy-computer/whisper-large-v3-turbo-gguf/whisper-large-v3-turbo-Q8_0.gguf", "Whisper Turbo, precise",
                "Slightly slower, better with less common languages", 886, Some(11.0), 9.7),
            model("handy-computer/whisper-small-gguf/whisper-small-Q8_0.gguf", "Whisper Small",
                "Quick and decent in common languages", 270, Some(28.4), 34.8),
            model("handy-computer/whisper-base-gguf/whisper-base-Q8_0.gguf", "Whisper Base",
                "Text at once, for simple phrases in common languages", 85, Some(41.1), 83.8),
            model("handy-computer/whisper-tiny-gguf/whisper-tiny-Q8_0.gguf", "Whisper Tiny",
                "The fastest and smallest, for rough notes", 46, Some(52.1), 98.5),
        ]);
    }
    models.extend([
        model(TINY, "TinyASR",
            "By Telegram. 75 languages, about 35 MB for each group you speak", 40, Some(9.3), 60.8),
        model("handy-computer/gigaam-multilingual-v2-e2e-rnnt-gguf/gigaam-multilingual-v2-e2e-rnnt-Q4_K_M.gguf", "GigaAM Multilingual v2",
            "By Sber. Fast and very accurate in 21 languages of Europe, the Caucasus and Central Asia", 465, Some(5.1), 56.3),
        model("handy-computer/gigaam-v4-e2e-rnnt-gguf/gigaam-v4-e2e-rnnt-Q8_0.gguf", "GigaAM v4",
            "By Sber. Russian and English only, small and fast", 255, Some(5.4), 78.6),
        model("handy-computer/cohere-transcribe-2.0-gguf/cohere-transcribe-2.0-Q4_K_M.gguf", "Cohere Transcribe 2.0",
            "By Cohere. The most accurate in English, for 14 big languages only", 1405, Some(3.7), 40.5),
        model("handy-computer/cohere-transcribe-2.0-nano-gguf/cohere-transcribe-2.0-nano-Q8_0.gguf", "Cohere Transcribe 2.0 nano",
            "By Cohere. The same 14 languages, twice as fast", 528, Some(4.6), 77.0),
        model("handy-computer/Qwen3-ASR-0.6B-gguf/Qwen3-ASR-0.6B-Q8_0.gguf", "Qwen3-ASR",
            "By Alibaba. For 30 languages, from Chinese to Russian", 850, Some(8.8), 20.5),
    ]);
    models
}

pub fn standard() -> SpeechModel {
    all().into_iter().next().expect("there is always a model on offer")
}

pub fn named(id: &str) -> Option<SpeechModel> {
    all().into_iter().find(|m| m.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_damaged_download_is_noticed_and_models_in_folders_are_seen() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("a");
        fs::write(&file, "abc").unwrap();
        assert!(is_whole(&file, "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD").unwrap());
        assert!(!is_whole(&file, "00").unwrap());
        assert!(!has_models(folder.path()));
        fs::create_dir(folder.path().join("small")).unwrap();
        fs::write(folder.path().join("small/m.gguf"), "").unwrap();
        assert!(has_models(folder.path()));
    }

    #[test]
    fn what_is_on_offer_runs_here() {
        let all = all();
        assert_eq!(standard().name, "Whisper Turbo");
        assert!(all.iter().all(|m| split(&m.id).is_some_and(|(_, file)| file.is_some() == m.is_ggml())));
        assert!(cfg!(target_os = "macos") || all.iter().all(|m| m.is_ggml() || m.id == TINY));
        assert_eq!(all.iter().map(|m| &m.name).collect::<HashSet<_>>().len(), all.len());
    }

    #[test]
    fn tiny_takes_only_the_files_it_needs() {
        let files = |languages: &[&str]| -> Vec<String> {
            let all = tiny_files(&languages.iter().map(|l| l.to_string()).collect::<Vec<_>>());
            assert!(TINY_ALWAYS.iter().all(|f| all.contains(&format!("models/{f}"))));
            all[TINY_ALWAYS.len()..].iter().map(|f| f.trim_start_matches("models/").trim_end_matches(".tzf.gz").to_string()).collect()
        };
        assert_eq!(files(&["az", "ru", "en"]), ["en-ru-uk", "tr-az"]);
        assert_eq!(files(&["en", "es", "en"]), ["en-es-it-pt"]);
        assert_eq!(files(&["cy"]), files(&["en"]));
        assert_eq!(files(&[]).len(), 1);
    }

    #[test]
    fn tiny_is_whole_with_one_language_and_can_be_deleted() {
        let folder = tempfile::tempdir().unwrap();
        let whole = folder.path().join("repository");
        let snapshot = whole.join("snapshots/1");
        let add = |name: &str| {
            let blob = whole.join("blobs").join(name);
            fs::create_dir_all(blob.parent().unwrap()).unwrap();
            fs::write(&blob, "x").unwrap();
            place(&blob, &snapshot.join("models").join(name)).unwrap();
        };
        TINY_ALWAYS.iter().for_each(|f| add(f));
        assert!(find(&whole, None).is_none());
        add("en-ru-uk.tzf.gz");
        assert_eq!(format(&find(&whole, None).unwrap()), Ok(Format::Tiny));
        delete_from(&whole, None).unwrap();
        assert!(!whole.exists());
    }

    #[test]
    fn ids_are_taken_apart() {
        assert_eq!(split("a/b"), Some(("a/b".into(), None)));
        assert_eq!(split("a/b/c-Q4.gguf"), Some(("a/b".into(), Some("c-Q4.gguf"))));
        for bad in ["", "a", "a/", "../b", "a/b/../../c.gguf", "a b/c"] {
            assert_eq!(split(bad), None, "{bad}");
        }
        assert_eq!(clean_id(" https://huggingface.co/a/b/blob/main/c.gguf?x=1 "), "a/b/c.gguf");
        assert_eq!(clean_id("a/b"), "a/b");
    }

    #[test]
    fn other_files_are_no_models() {
        let folder = tempfile::tempdir().unwrap();
        let bad = folder.path().join("language.gguf");
        fs::write(&bad, b"GGUF nothing of use").unwrap();
        assert_eq!(inspect(&bad), Err(Error::UnsupportedModel("language.gguf".into())));
        assert!(matches!(inspect(folder.path()), Err(Error::ModelIncomplete(_))));
        fs::write(folder.path().join("config.json"), r#"{"model_type":"llama","vocab_size":32000}"#).unwrap();
        assert!(matches!(inspect(folder.path()), Err(Error::UnsupportedModel(_))));
    }

    #[test]
    fn deleting_a_model_leaves_the_others() {
        let folder = tempfile::tempdir().unwrap();
        let whole = folder.path();
        let add = |revision: &str, name: &str, blob: &str| {
            let blob = whole.join("blobs").join(blob);
            fs::create_dir_all(blob.parent().unwrap()).unwrap();
            fs::write(&blob, "x").unwrap();
            place(&blob, &whole.join("snapshots").join(revision).join(name)).unwrap();
        };
        add("old", "a.gguf", "1");
        add("old", "b.gguf", "2");
        add("new", "b.gguf", "2");
        add("new", "config.json", "3");
        add("new", "model.safetensors", "4");
        fs::create_dir(whole.join("refs")).unwrap();
        fs::write(whole.join("refs/main"), "new").unwrap();
        let has = |name| find(whole, Some(name)).is_some();
        assert!(has("a.gguf"), "it's only in the older revision");
        assert!(find(whole, None).unwrap().ends_with("new"));

        delete_from(whole, None).unwrap();
        assert!(find(whole, None).is_none() && has("a.gguf") && has("b.gguf"));
        delete_from(whole, Some("b.gguf")).unwrap();
        assert!(!has("b.gguf") && has("a.gguf"));
        if cfg!(unix) {
            assert_eq!(contents(&whole.join("blobs")), ["1"]);
        }
        delete_from(whole, Some("a.gguf")).unwrap();
        assert!(!whole.exists());
    }

    #[cfg(unix)]
    #[test]
    fn what_another_revision_still_uses_stays() {
        let folder = tempfile::tempdir().unwrap();
        let whole = folder.path();
        let blob = whole.join("blobs/1");
        fs::create_dir_all(whole.join("blobs")).unwrap();
        fs::write(&blob, "x").unwrap();
        place(&blob, &whole.join("snapshots/old/a.gguf")).unwrap();
        place(&blob, &whole.join("snapshots/new/same.gguf")).unwrap();
        delete_from(whole, Some("a.gguf")).unwrap();
        assert_eq!(fs::read_to_string(whole.join("snapshots/new/same.gguf")).unwrap(), "x");
    }

    #[test]
    fn links_lead_to_the_files() {
        let folder = tempfile::tempdir().unwrap();
        let blob = folder.path().join("blobs").join("abc");
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, "x").unwrap();
        let target = folder.path().join("snapshots").join("1").join("deep").join("model.gguf");
        place(&blob, &target).unwrap();
        assert_eq!(fs::read_to_string(target).unwrap(), "x");
    }
}
