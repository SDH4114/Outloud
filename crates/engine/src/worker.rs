//! The one thread that runs models. A long decode never holds up anything else, and dictation goes ahead of files.

use crate::{Cancel, DecodeOptions, Engine, Error, Heard, Result, language, store};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, mpsc},
    thread,
};
use outloud_core::{Transcript, chunker, chunker::Chunker};

/// What goes first when both wait for the model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Urgency {
    /// Someone is waiting for the words.
    Now,
    /// A file: it gives way after every few windows.
    Later,
}

type Job = Box<dyn FnOnce(&mut Option<Engine>) + Send>;

#[derive(Default)]
struct Queue {
    jobs: Mutex<(VecDeque<Job>, VecDeque<Job>, bool)>,
    changed: Condvar,
}

/// A model on its own thread. Its functions wait for the result, so call them off the interface's thread.
#[derive(Clone)]
pub struct Speech(Arc<Handle>);

struct Handle {
    queue: Arc<Queue>,
    loaded: Mutex<Option<PathBuf>>,
    thread: Option<thread::JoinHandle<()>>,
}

/// Waits until the model is gone: ggml aborts the whole program if one is still in memory when it ends.
impl Drop for Handle {
    fn drop(&mut self) {
        self.queue.jobs.lock().expect("jobs run outside the lock").2 = true;
        self.queue.changed.notify_all();
        if let Some(thread) = self.thread.take().filter(|t| t.thread().id() != thread::current().id()) {
            let _ = thread.join();
        }
    }
}

impl Default for Speech {
    fn default() -> Self {
        let queue = Arc::new(Queue::default());
        let own = queue.clone();
        let thread = thread::Builder::new()
            .name("outloud-inference".into())
            .stack_size(16 << 20)
            .spawn(move || run(&own))
            .expect("the system can start a thread");
        Self(Arc::new(Handle { queue, loaded: Mutex::default(), thread: Some(thread) }))
    }
}

fn run(queue: &Queue) {
    let mut engine = None;
    loop {
        let job = {
            let mut jobs = queue.jobs.lock().expect("jobs run outside the lock");
            loop {
                if jobs.2 {
                    return;
                }
                if let Some(job) = jobs.0.pop_front().or_else(|| jobs.1.pop_front()) {
                    break job;
                }
                jobs = queue.changed.wait(jobs).expect("jobs run outside the lock");
            }
        };
        job(&mut engine);
    }
}

impl Speech {
    fn ask<T: Send + 'static>(&self, urgency: Urgency, work: impl FnOnce(&mut Option<Engine>) -> Result<T> + Send + 'static) -> Result<T> {
        let (answer, wait) = mpsc::channel();
        let job: Job = Box::new(move |engine| {
            // The MLX bindings panic on errors in arithmetic. That must cost one request, not the app.
            let result = catch_unwind(AssertUnwindSafe(|| work(engine))).unwrap_or_else(|panic| {
                *engine = None;
                let text = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()));
                Err(Error::Failed(text.unwrap_or_else(|| "it stopped unexpectedly".into())))
            });
            let _ = answer.send(result);
        });
        {
            let mut jobs = self.0.queue.jobs.lock().expect("jobs run outside the lock");
            if urgency == Urgency::Now { jobs.0.push_back(job) } else { jobs.1.push_back(job) }
        }
        self.0.queue.changed.notify_one();
        wait.recv().unwrap_or(Err(Error::Cancelled))
    }

    /// Loads the model at `path`, a folder or a file, unless it is loaded already.
    pub fn load(&self, path: &Path) -> Result<()> {
        let wanted = path.to_path_buf();
        let result = self.ask(Urgency::Now, move |engine| {
            if engine.as_ref().is_some_and(|e| e.path == wanted) {
                return Ok(());
            }
            // The old one goes first: two may not fit in memory.
            *engine = None;
            *engine = Some(Engine::load(&wanted)?);
            Ok(())
        });
        *self.0.loaded.lock().expect("only assigned to") = result.is_ok().then(|| path.to_path_buf());
        result
    }

    pub fn unload(&self) {
        *self.0.loaded.lock().expect("only assigned to") = None;
        let _ = self.ask(Urgency::Now, |engine| {
            *engine = None;
            #[cfg(target_os = "macos")]
            mlx_rs::memory::clear_cache().ok();
            Ok(())
        });
    }

    pub fn loaded(&self) -> Option<PathBuf> {
        self.0.loaded.lock().expect("only assigned to").clone()
    }

    /// Transcribes 16 kHz mono sound of any length. `progress` gets the finished share and the text so far.
    /// `before_batch` runs ahead of each few windows: a file waits there while someone dictates.
    pub fn transcribe(
        &self,
        samples: Arc<[f32]>,
        options: &DecodeOptions,
        urgency: Urgency,
        cancel: &Cancel,
        mut before_batch: impl FnMut(),
        mut progress: impl FnMut(f64, &Transcript),
    ) -> Result<Transcript> {
        let mut result = Transcript::default();
        if !chunker::has_speech(&samples) {
            return Ok(result);
        }
        let windows: Arc<[Range<usize>]> = Chunker::default().chunks(&samples).into();
        let mut languages: HashMap<String, usize> = HashMap::new();
        let mut next = 0;
        let mut model: Option<PathBuf> = None;
        while next < windows.len() {
            before_batch();
            cancel.check()?;
            let (sound, all, options, stop) = (samples.clone(), windows.clone(), options.clone(), cancel.clone());
            let wanted = model.take();
            let (heard, done, path): (Heard, usize, PathBuf) = self.ask(urgency, move |engine| {
                stop.check()?;
                // A long file is read by one model, whatever was loaded or let go in between.
                if let Some(wanted) = wanted.filter(|w| engine.as_ref().is_none_or(|e| e.path != *w)) {
                    *engine = None;
                    *engine = Some(Engine::load(&wanted)?);
                }
                let engine = engine.as_mut().ok_or(Error::NotLoaded)?;
                let end = all.len().min(next + engine.batch(&options));
                Ok((engine.decode(&sound, &all[next..end], &options, &stop)?, end, engine.path.clone()))
            })?;
            (next, model) = (done, Some(path));
            result.segments.extend(heard.segments);
            for (language, count) in heard.languages {
                *languages.entry(language).or_default() += count;
            }
            result.language = languages.iter().max_by_key(|(code, n)| (**n, std::cmp::Reverse(*code))).map(|(code, _)| code.clone());
            progress(windows[next - 1].end as f64 / samples.len() as f64, &result);
        }
        if result.language.is_none() {
            result.language = language::guess(&result.text(), &options.languages).map(|(code, _)| code.to_string());
        }
        Ok(result)
    }

    /// `transcribe` for short recordings, in one go.
    pub fn hear(&self, samples: Arc<[f32]>, options: &DecodeOptions, cancel: &Cancel) -> Result<Transcript> {
        self.transcribe(samples, options, Urgency::Now, cancel, || (), |_, _| ())
    }

    pub fn name(&self) -> Option<String> {
        self.loaded().map(|path| store::name(&path))
    }
}
