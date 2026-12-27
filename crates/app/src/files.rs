//! Transcribes files one after another, giving way whenever someone dictates.

use crate::{
    app::{Topic, app, changed, go},
    models::describe,
    sys,
};
use parking_lot::Mutex;
use std::{fs, path::PathBuf, thread, time::Duration};
use outloud_core::{Entry, Kind, SPEECH_RATE};
use outloud_engine::{Cancel, DecodeOptions, Error, Urgency, media, store};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub enum State {
    Waiting,
    Reading,
    Transcribing(f64),
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: Uuid,
    pub path: PathBuf,
    /// Made for transcribing only, in a folder of its own; both go when the job does.
    is_temporary: bool,
    pub state: State,
    /// The last words so far.
    pub text: String,
    cancel: Cancel,
}

impl Job {
    pub fn name(&self) -> String {
        store::name(&self.path)
    }
}

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    is_running: bool,
}

#[derive(Default)]
pub struct Files(Mutex<Queue>, Mutex<Option<PathBuf>>);

impl Files {
    pub fn jobs(&self) -> Vec<Job> {
        self.0.lock().jobs.clone()
    }
    pub fn is_running(&self) -> bool {
        self.0.lock().is_running
    }

    pub fn add(&self, paths: Vec<PathBuf>, is_temporary: bool) {
        let starts = {
            let mut queue = self.0.lock();
            queue.jobs.extend(paths.into_iter().map(|path| Job {
                id: Uuid::new_v4(),
                path,
                is_temporary,
                state: State::Waiting,
                text: String::new(),
                cancel: Cancel::default(),
            }));
            !std::mem::replace(&mut queue.is_running, true)
        };
        changed(Topic::Files);
        if starts {
            go(|| app().files.run());
        }
    }

    pub fn remove(&self, id: Uuid) {
        let gone = {
            let mut queue = self.0.lock();
            queue.jobs.iter().position(|j| j.id == id).map(|i| queue.jobs.remove(i))
        };
        if let Some(job) = gone {
            job.cancel.cancel();
            if job.is_temporary
                && let Some(folder) = job.path.parent()
            {
                let _ = fs::remove_dir_all(folder);
            }
        }
        changed(Topic::Files);
    }

    fn update(&self, id: Uuid, change: impl FnOnce(&mut Job)) {
        if let Some(job) = self.0.lock().jobs.iter_mut().find(|j| j.id == id) {
            change(job);
        }
        changed(Topic::Files);
    }

    fn run(&self) {
        loop {
            let next = {
                let mut queue = self.0.lock();
                let next = queue.jobs.iter().find(|j| j.state == State::Waiting).cloned();
                queue.is_running = next.is_some();
                next
            };
            let Some(job) = next else { break };
            match self.transcribe(&job) {
                Ok(()) | Err(Error::Cancelled) => self.remove(job.id),
                Err(error) => self.update(job.id, |j| j.state = State::Failed(describe(&error))),
            }
        }
        changed(Topic::Files);
        app().catch_up();
    }

    fn transcribe(&self, job: &Job) -> Result<(), Error> {
        self.update(job.id, |j| j.state = State::Reading);
        let samples = media::samples(&job.path, &job.cancel)?;
        let duration = samples.len() as f64 / SPEECH_RATE as f64;
        self.update(job.id, |j| j.state = State::Transcribing(0.0));
        app().engine_is_needed();
        if !app().load_engine() {
            return Err(Error::NotLoaded);
        }
        *self.1.lock() = app().speech.loaded();
        let result = self.read(job, samples, duration);
        *self.1.lock() = None;
        result
    }

    /// The model a file is being read with, until its end.
    pub fn model(&self) -> Option<PathBuf> {
        self.1.lock().clone()
    }

    fn read(&self, job: &Job, samples: Vec<f32>, duration: f64) -> Result<(), Error> {
        let options = app().prefer(|p| DecodeOptions {
            languages: p.languages.clone(),
            prompt: p.words.join(", "),
            timestamps: true,
            ..Default::default()
        });
        let give_way = || {
            while app().dictation.busy_with().is_some() && !job.cancel.is_cancelled() {
                thread::sleep(Duration::from_millis(150));
            }
        };
        let transcript = app().speech.transcribe(samples.into(), &options, Urgency::Later, &job.cancel, give_way, |share, partial| {
            let last = partial.segments.len().saturating_sub(3);
            let text = partial.segments[last..].iter().map(|s| s.text.as_str()).collect::<Vec<_>>().join(" ");
            self.update(job.id, |j| (j.state, j.text) = (State::Transcribing(share), text));
        })?;
        if job.cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let mut entry = Entry::new(Kind::File, transcript, duration);
        entry.source = Some(job.name());
        if !job.is_temporary {
            entry.path = Some(job.path.clone());
            entry.bookmark = sys::bookmark(&job.path);
        }
        app().record(entry);
        Ok(())
    }
}
