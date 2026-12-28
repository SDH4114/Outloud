//! Looks on GitHub for a newer version, asks, and puts it in this one's place.

use crate::{
    app::{Topic, app, changed, go},
    dialogs::{Button, Question},
    sys, trial,
    words::{t, tf},
};
use parking_lot::Mutex;
use serde::Deserialize;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    thread::sleep,
    time::{Duration, Instant},
};
use outloud_core::version;
use outloud_engine::{Cancel, Error, store};

/// Where releases are published. Each needs the files that scripts/mac.sh and scripts/windows.sh make.
const REPOSITORY: &str = "SDH4114/Outloud";
const OWN: &str = env!("CARGO_PKG_VERSION");
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    #[default]
    Unknown,
    Checking,
    /// There is nothing newer.
    Latest,
    /// This version is out.
    Found(String),
    Downloading(f64),
    /// Nothing could be found out.
    Failed,
}

#[derive(Default)]
struct State {
    status: Status,
    found: Option<Release>,
    /// The user wants to hear of it later.
    postponed: Option<(String, Instant)>,
    is_asking: bool,
}

static STATE: Mutex<State> = Mutex::new(State { status: Status::Unknown, found: None, postponed: None, is_asking: false });

fn change<T>(make: impl FnOnce(&mut State) -> T) -> T {
    let result = make(&mut STATE.lock());
    changed(Topic::View);
    result
}
pub fn status() -> Status {
    STATE.lock().status.clone()
}

#[derive(Clone, Debug, Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug, Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// `sha256:` and the hash, worked out by GitHub.
    #[serde(default)]
    digest: Option<String>,
}

impl Release {
    fn version(&self) -> &str {
        self.tag_name.trim_start_matches(['v', 'V'])
    }
    /// The file for this system, and its hash.
    fn file(&self) -> Option<(&Asset, &str)> {
        let ending = if cfg!(windows) { "windows.zip" } else { "mac.zip" };
        let asset = self.assets.iter().find(|a| a.name.to_lowercase().ends_with(ending))?;
        Some((asset, asset.digest.as_deref()?.strip_prefix("sha256:")?))
    }
}

/// In a trial, only an address given for it is asked.
fn address() -> Option<String> {
    if trial::name().is_some() {
        return std::env::var("OUTLOUD_UPDATES").ok().filter(|_| cfg!(feature = "trial"));
    }
    Some(format!("https://api.github.com/repos/{REPOSITORY}/releases/latest"))
}

/// The newest release if it's newer than this one. No release at all is no error.
fn find(address: &str) -> Result<Option<Release>, ()> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).build().into();
    let release: Release = match agent.get(address).header("Accept", "application/vnd.github+json").call() {
        Ok(mut response) => response.body_mut().read_json().map_err(drop)?,
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        Err(_) => return Err(()),
    };
    Ok(Some(release).filter(|r| version::is_newer(&r.tag_name, OWN)))
}

/// Looks now and then, for as long as the app runs.
pub fn watch() {
    tidy();
    sleep(Duration::from_secs(if trial::name().is_some() { 1 } else { 10 }));
    loop {
        if app().prefer(|p| p.looks_for_updates) {
            check(false);
        }
        sleep(DAY / 4);
    }
}

/// `is_wanted` when the user asked for it: then even one that was put off comes up again.
pub fn check(is_wanted: bool) {
    let Some(address) = address() else { return };
    let is_free = change(|s| {
        let is_free = !matches!(s.status, Status::Checking | Status::Downloading(_));
        if is_free {
            s.status = Status::Checking;
        }
        is_free
    });
    if !is_free {
        return;
    }
    let found = find(&address);
    let asks = change(|s| {
        s.status = match &found {
            Ok(Some(release)) => Status::Found(release.version().into()),
            Ok(None) => Status::Latest,
            Err(()) => Status::Failed,
        };
        s.found = found.ok().flatten();
        let is_postponed = matches!((&s.postponed, &s.found), (Some((v, at)), Some(r)) if v == r.version() && at.elapsed() < DAY);
        s.found.is_some() && (is_wanted || !is_postponed)
    });
    if asks {
        ask();
    }
}

/// Offers the version that was found. With the window closed, it waits there.
pub fn ask() {
    let found = change(|s| {
        let found = s.found.clone().filter(|_| !s.is_asking);
        s.is_asking |= found.is_some();
        found
    });
    let Some(release) = found else { return };
    let mut text = tf("You have %@. Outloud restarts by itself; your history and settings stay.", &[&OWN]);
    if let Some(notes) = release.body.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        let short: String = notes.chars().take(600).collect();
        text += &format!("\n\n{short}{}", if short.len() < notes.len() { "…" } else { "" });
    }
    let mut later = Button::cancel();
    later.label = t("Later");
    let title = tf("Outloud %@ is out", &[&release.version()]);
    Question::new(title, text, vec![Button::main(t("Update and restart")), later]).ask(move |answer| {
        change(|s| {
            s.is_asking = false;
            if answer.button != 0 {
                s.postponed = Some((release.version().into(), Instant::now()));
            }
        });
        if answer.button == 0 {
            update(&release);
        }
    });
}

fn update(release: &Release) {
    let version = release.version().to_string();
    change(|s| s.status = Status::Downloading(0.0));
    if let Err(why) = install(release) {
        change(|s| s.status = Status::Found(version));
        let page = release.html_url.clone();
        let text = format!("{why} {}", t("You can also download it from its page."));
        Question::new(t("Outloud wasn’t updated"), text, vec![Button::main(t("Open the page")), Button::cancel()]).ask(move |answer| {
            // Only ever a page, whatever the answer from the server says.
            if answer.button == 0 && page.starts_with("https://github.com/") {
                sys::open_page(&page);
            }
        });
    }
}

/// Doesn't come back when all goes well.
fn install(release: &Release) -> Result<(), String> {
    let broken = || t("The download is damaged or incomplete.");
    let (asset, sha) = release.file().ok_or_else(|| t("This version has no file for this computer."))?;
    let place = sys::own_place().ok_or_else(|| t("Outloud can’t replace itself where it is now. Move it to another folder first."))?;
    let around = if cfg!(windows) { place.as_path() } else { place.parent().unwrap_or(&place) };
    // Beside the app, as only on the same disk one can take the other's place in a single step.
    let folder = tempfile::Builder::new()
        .prefix(".outloud-update-")
        .tempdir_in(around)
        .map_err(|_| t("Outloud can’t replace itself where it is now. Move it to another folder first."))?;
    let archive = folder.path().join("new.zip");
    store::fetch_file(&asset.browser_download_url, &archive, asset.size, sha, &Cancel::default(), &mut |bytes| {
        let share = Status::Downloading((bytes as f64 / asset.size.max(1) as f64 * 100.0).floor() / 100.0);
        if status() != share {
            change(|s| s.status = share);
        }
    })
    .map_err(|error| if matches!(error, Error::ModelIncomplete(_)) { broken() } else { t("The download didn’t work. Check the connection.") })?;
    let new = folder.path().join("new");
    fs::create_dir(&new).and_then(|()| unpack(&archive, &new)).map_err(|_| broken())?;
    let new = if cfg!(windows) { new } else { new.join("Outloud.app") };
    if !sys::is_ours(&new) {
        return Err(broken());
    }
    // Restarting would lose what is being said, and the files that still wait.
    let is_busy = || app().dictation.busy_with().is_some() || app().files.is_running();
    loop {
        while is_busy() {
            sleep(Duration::from_secs(1));
        }
        if !app().desk.settle() {
            return Err(t("The open sound has changes."));
        }
        // The question may have been open for long.
        if !is_busy() {
            break;
        }
    }
    let swapped = if cfg!(windows) { swap_files(&new, &place) } else { swap(&new, &place, &folder.path().join("old.app")) };
    swapped.map_err(|e| tf("The new version couldn’t be put in place: %@", &[&e]))?;
    app().end();
    let _ = folder.close();
    sys::on_main(|| {
        // It would open without the trial's name, on the user's own data.
        if trial::name().is_some() {
            println!("updated");
        } else {
            sys::restart();
        }
        crate::app::leave();
    });
    Ok(())
}

/// With the system's own tools.
fn unpack(archive: &Path, into: &Path) -> io::Result<()> {
    let mut command = if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let mut tar = Command::new(system.join("System32").join("tar.exe"));
        tar.arg("-xf").arg(archive).arg("-C").arg(into);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // No black window for a moment.
            tar.creation_flags(0x0800_0000);
        }
        tar
    } else {
        let mut ditto = Command::new("/usr/bin/ditto");
        ditto.args(["-x", "-k"]).arg(archive).arg(into);
        ditto
    };
    if command.status()?.success() { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
}

/// Puts `new` in the place of `old`, which goes `aside`; back again if that fails.
fn swap(new: &Path, old: &Path, aside: &Path) -> io::Result<()> {
    fs::rename(old, aside)?;
    fs::rename(new, old).inspect_err(|_| _ = fs::rename(aside, old))
}

/// On Windows a program that runs can't be deleted, but renamed.
fn aside(file: &Path) -> PathBuf {
    let mut name = file.as_os_str().to_os_string();
    // A name nobody else gives a file: what has it is deleted.
    name.push(".outloud-old");
    name.into()
}

/// Puts each file of `new` into `folder`. All of them or none.
fn swap_files(new: &Path, folder: &Path) -> io::Result<()> {
    let mut done: Vec<(PathBuf, bool)> = vec![];
    for file in fs::read_dir(new)? {
        let from = file?.path();
        let to = folder.join(from.file_name().unwrap_or_default());
        let _ = fs::remove_file(aside(&to));
        let had_one = to.exists();
        let result = if had_one { swap(&from, &to, &aside(&to)) } else { fs::rename(&from, &to) };
        if let Err(error) = result {
            for (to, had_one) in done.into_iter().rev() {
                let _ = fs::remove_file(&to).or_else(|_| fs::rename(&to, folder.join(".outloud-failed")));
                if had_one {
                    let _ = fs::rename(aside(&to), &to);
                }
            }
            return Err(error);
        }
        done.push((to, had_one));
    }
    Ok(())
}

/// Clears away what the last update left on Windows, where the old program was still running.
fn tidy() {
    if let Some(folder) = sys::own_place().filter(|_| cfg!(windows)) {
        for name in ["Outloud.exe", "outloud-cli.exe", "outloud-tiny.exe", "WebView2Loader.dll"] {
            let _ = fs::remove_file(aside(&folder.join(name)));
        }
    }
}

/// For a button.
pub fn check_now() {
    go(|| check(true));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_file_for_this_system_only_with_its_hash() {
        let read = |digest: &str| -> Release {
            serde_json::from_str(&format!(
                r#"{{"tag_name":"v9.1.0","body":null,"html_url":"https://github.com/a/b","assets":[
                {{"name":"Outloud-9.1.0-mac.zip","browser_download_url":"m","size":5{digest}}},
                {{"name":"Outloud-9.1.0-windows.zip","browser_download_url":"w","size":5{digest}}}]}}"#
            ))
            .unwrap()
        };
        let release = read(r#","digest":"sha256:ab""#);
        let (asset, sha) = release.file().unwrap();
        assert_eq!((asset.browser_download_url.as_str(), sha, release.version()), (if cfg!(windows) { "w" } else { "m" }, "ab", "9.1.0"));
        assert!(read("").file().is_none());
    }

    #[test]
    fn swaps_all_files_or_none() {
        let folder = tempfile::tempdir().unwrap();
        let (new, place) = (folder.path().join("new"), folder.path().join("place"));
        fs::create_dir(&new).unwrap();
        fs::create_dir(&place).unwrap();
        fs::write(new.join("a"), "new").unwrap();
        fs::write(new.join("b"), "new").unwrap();
        fs::write(place.join("a"), "old").unwrap();
        swap_files(&new, &place).unwrap();
        let read = |name: &str| fs::read_to_string(place.join(name)).unwrap();
        assert_eq!((read("a"), read("b"), read("a.outloud-old")), ("new".into(), "new".into(), "old".into()));

        let app = folder.path().join("app");
        fs::write(&app, "old").unwrap();
        assert!(swap(&folder.path().join("missing"), &app, &folder.path().join("aside")).is_err());
        assert_eq!(fs::read_to_string(&app).unwrap(), "old", "the old one is back");
    }
}
