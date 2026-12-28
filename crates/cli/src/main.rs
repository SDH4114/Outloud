//! outloud-cli get <model>...
//! outloud-cli offers <repository>                 the models in a Hugging Face repository that run here
//! outloud-cli bench <refs.json> <model>... [--languages ru,en] [--short] [--timestamps] [--verbose] [--prompt text] [--familiar ru,en]
//! outloud-cli live <refs.json> <model> [same flags]     what is shown while someone talks
//! outloud-cli transcribe <file> <model> [same flags] [--batch n]
//!
//! A model is an id as in the store, or the path of a file or folder.

use serde::Deserialize;
use std::{
    collections::BTreeMap,
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::exit,
    sync::Arc,
    time::{Duration, Instant},
};
use outloud_core::{LiveText, foreign};
use outloud_engine::{Cancel, DecodeOptions, Speech, Urgency, media, store};

type Outcome<T> = Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Clip {
    file: String,
    #[serde(default)]
    lang: String,
    text: String,
}

struct Arguments(Vec<String>);

impl Arguments {
    fn flag(&mut self, name: &str) -> bool {
        self.0.iter().position(|a| a == name).map(|i| self.0.remove(i)).is_some()
    }
    fn value(&mut self, name: &str) -> Option<String> {
        let i = self.0.iter().position(|a| a == name).filter(|i| i + 1 < self.0.len())?;
        self.0.remove(i);
        Some(self.0.remove(i))
    }
    fn list(&mut self, name: &str) -> Vec<String> {
        self.value(name).map(|v| v.split(',').map(String::from).collect()).unwrap_or_default()
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().replace('ё', "е").split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// Wrong words, and how many there were to get right.
fn errors(heard: &str, said: &str) -> (usize, usize) {
    let (heard, said) = (words(heard), words(said));
    (foreign::distance(&said, &heard), said.len())
}

fn percent((wrong, all): (usize, usize)) -> f64 {
    100.0 * wrong as f64 / all.max(1) as f64
}

fn model(id: &str, languages: &[String]) -> Outcome<PathBuf> {
    // A path from here looks just like the name of a repository.
    if Path::new(id).exists() {
        let path = std::path::absolute(id)?;
        store::format(&path)?;
        return Ok(path);
    }
    match store::local(id).filter(|_| !store::lacks(id, languages)) {
        Some(path) => Ok(path),
        None => Ok(store::download(id, languages, &Cancel::default(), &mut |_| ())?),
    }
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    (work(), start.elapsed())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        exit(1);
    }
}

fn run() -> Outcome<()> {
    let mut arguments = Arguments(std::env::args().skip(1).collect());
    let mut options = DecodeOptions { short_window: arguments.flag("--short"), timestamps: arguments.flag("--timestamps"), ..Default::default() };
    let verbose = arguments.flag("--verbose");
    options.languages = arguments.list("--languages");
    options.familiar = arguments.list("--familiar");
    options.prompt = arguments.value("--prompt").unwrap_or_default();
    if let Some(foreign) = arguments.value("--foreign") {
        options.foreign = foreign.parse()?;
    }
    if let Some(batch) = arguments.value("--batch") {
        options.batch = batch.parse()?;
    }
    let mut rest = arguments.0.into_iter();
    let command = rest.next().unwrap_or_default();
    let rest: Vec<String> = rest.collect();
    match (command.as_str(), &rest[..]) {
        ("get", ids) => {
            for id in ids {
                let (path, time) = timed(|| model(id, &options.languages));
                println!("{} | {} ms", path?.display(), time.as_millis());
            }
        }
        ("offers", [repository]) => {
            for (id, megabytes) in store::offers(repository)? {
                println!("{megabytes:>6} MB  {id}");
            }
        }
        ("bench", [list, ids @ ..]) if !ids.is_empty() => {
            let clips = clips(Path::new(list))?;
            for id in ids {
                bench(id, &clips, &options, verbose)?;
            }
        }
        ("live", [list, id]) => live(id, &clips(Path::new(list))?, &options, verbose)?,
        ("transcribe", [file, id]) => {
            let speech = Speech::default();
            speech.load(&model(id, &options.languages)?)?;
            let (samples, reading) = timed(|| media::samples(Path::new(file), &Cancel::default()));
            let samples: Arc<[f32]> = samples?.into();
            let seconds = samples.len() / 16_000;
            let (transcript, time) =
                timed(|| speech.transcribe(samples, &options, Urgency::Later, &Cancel::default(), || (), |_, _| ()));
            let transcript = transcript?;
            for s in &transcript.segments {
                println!("[{:6.2} – {:6.2}] {}", s.start, s.end, s.text);
            }
            let language = transcript.language.as_deref().unwrap_or("?");
            println!("-- {language}, {} ms for {seconds} s, and {} ms to read the file", time.as_millis(), reading.as_millis());
        }
        _ => return Err("usage: outloud-cli get|offers|bench|live|transcribe …; see the top of crates/cli/src/main.rs".into()),
    }
    Ok(())
}

fn clips(list: &Path) -> Outcome<Vec<(Clip, Arc<[f32]>)>> {
    let folder = list.parent().unwrap_or(Path::new("."));
    let clips: Vec<Clip> = serde_json::from_slice(&fs::read(list)?)?;
    if clips.is_empty() {
        return Err(format!("{} lists no clips", list.display()).into());
    }
    clips
        .into_iter()
        .map(|clip| {
            let samples = media::samples(&folder.join(&clip.file), &Cancel::default())?;
            Ok((clip, samples.into()))
        })
        .collect()
}

fn bench(id: &str, clips: &[(Clip, Arc<[f32]>)], options: &DecodeOptions, verbose: bool) -> Outcome<()> {
    let path = model(id, &options.languages)?;
    let speech = Speech::default();
    let (loaded, load) = timed(|| speech.load(&path));
    loaded?;
    let mut times = vec![];
    let mut scores: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut wrong_language = 0;
    for (clip, samples) in clips {
        let (heard, time) = timed(|| speech.hear(samples.clone(), options, &Cancel::default()));
        let heard = heard?;
        times.push(time.as_millis());
        let (wrong, all) = errors(&heard.text(), &clip.text);
        let score = scores.entry(&clip.lang).or_default();
        *score = (score.0 + wrong, score.1 + all);
        let language = heard.language.as_deref().unwrap_or("?");
        wrong_language += (language != clip.lang) as usize;
        if verbose && wrong > 0 {
            println!("{} [{language}] {wrong}/{all}\n  got  {}\n  want {}", clip.file, heard.text(), clip.text);
        }
    }
    let seconds = clips.iter().map(|(_, s)| s.len()).sum::<usize>() as f64 / 16_000.0;
    let speed = seconds * 1000.0 / times.iter().sum::<u128>().max(1) as f64;
    times.sort();
    let wer: Vec<_> = scores.iter().map(|(language, score)| format!("{language} {:.1}%", percent(*score))).collect();
    println!(
        "{id} | load {} ms | median {} ms, max {} ms | {speed:.1}x | WER {} | wrong language {wrong_language}/{}",
        load.as_millis(), times[times.len() / 2], times[times.len() - 1], wer.join(", "), clips.len()
    );
    Ok(())
}

/// Speech arrives as fast as it was spoken, and decoding takes as long as it takes, as in the app.
fn live(id: &str, clips: &[(Clip, Arc<[f32]>)], options: &DecodeOptions, verbose: bool) -> Outcome<()> {
    let speech = Speech::default();
    speech.load(&model(id, &options.languages)?)?;
    let quick = DecodeOptions { short_window: true, ..options.clone() };
    let (mut shown, mut changed, mut firsts) = (0, 0, vec![]);
    let (mut plain, mut kept) = ((0, 0), (0, 0));
    for (clip, samples) in clips {
        let (mut live, mut now, mut first, mut before) = (LiveText::default(), LiveText::FIRST_GUESS, None, vec![]);
        if verbose {
            println!("== {}", clip.text);
        }
        while now * 16_000.0 < samples.len() as f64 {
            let heard: Arc<[f32]> = samples[..(now * 16_000.0) as usize].into();
            let (guess, time) = timed(|| speech.hear(heard, &quick, &Cancel::default()));
            now += time.as_secs_f64().max(0.3);
            live.update(&guess?.text());
            let words = words(&live.full());
            if !words.is_empty() {
                first.get_or_insert(now);
            }
            // Words that were on screen and are no longer what they were.
            let same = before.iter().zip(&words).take_while(|(a, b)| a == b).count();
            shown += words.len() - same;
            changed += before.len() - same;
            before = words;
            if verbose {
                println!("{now:5.2}  {}", live.full());
            }
        }
        firsts.push(first.unwrap_or(now));
        let last = speech.hear(samples.clone(), options, &Cancel::default())?.text();
        for (score, text) in [(&mut plain, last.clone()), (&mut kept, foreign::keep(&live.words(), &last))] {
            let (wrong, all) = errors(&text, &clip.text);
            *score = (score.0 + wrong, score.1 + all);
        }
    }
    firsts.sort_by(f64::total_cmp);
    println!(
        "rewritten {:.0}% of {shown} words shown; words wrong in the end {:.0}%, with foreign words kept {:.0}%; first text after {:.1} s",
        percent((changed, shown)), percent(plain), percent(kept), firsts[firsts.len() / 2]
    );
    Ok(())
}
