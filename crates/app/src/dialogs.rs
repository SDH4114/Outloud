//! Questions: the app's own, drawn in its window, and the system's for choosing files.

use crate::{
    app::app,
    shell, sys,
    words::t,
};
use rfd::{AsyncFileDialog, FileHandle};
use std::{
    path::PathBuf,
    pin::Pin,
    sync::{Arc, mpsc},
    task::{Context, Poll, Wake, Waker},
    thread,
};
use outloud_engine::media;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Look {
    Main,
    Plain,
    Danger,
    /// One of a list to choose from.
    Row,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub detail: String,
    pub look: Look,
}

impl Button {
    fn new(label: String, look: Look) -> Self {
        Self { label, detail: String::new(), look }
    }
    pub fn main(label: String) -> Self {
        Self::new(label, Look::Main)
    }
    pub fn danger(label: String) -> Self {
        Self::new(label, Look::Danger)
    }
    pub fn cancel() -> Self {
        Self::new(t("Cancel"), Look::Plain)
    }
    pub fn row(label: String, detail: String) -> Self {
        Self { label, detail, look: Look::Row }
    }
}

#[derive(Clone, Debug)]
pub struct Answer {
    /// Which button, from the first.
    pub button: usize,
    /// What is in the field.
    pub text: String,
}

type OnAnswer = Arc<dyn Fn(Answer) + Send + Sync>;

#[derive(Clone)]
pub struct Question {
    pub title: String,
    pub text: String,
    /// What the text field starts with, if there is one.
    pub field: Option<String>,
    pub hint: String,
    pub buttons: Vec<Button>,
    pub answer: OnAnswer,
}

impl Question {
    pub fn new(title: String, text: String, buttons: Vec<Button>) -> Self {
        Self { title, text, field: None, hint: String::new(), buttons, answer: Arc::new(|_| ()) }
    }
    /// Asks for a name.
    pub fn field(title: String, value: String) -> Self {
        let mut question = Self::new(title, String::new(), vec![Button::main(t("Rename")), Button::cancel()]);
        question.field = Some(value);
        question
    }
    pub fn ask(mut self, answer: impl Fn(Answer) + Send + Sync + 'static) {
        self.answer = Arc::new(answer);
        app().view(|v| v.questions.push(self));
    }
    /// Waits for the answer; not for the interface's thread.
    pub fn wait(self) -> Answer {
        let (sender, receiver) = mpsc::channel();
        self.ask(move |answer| drop(sender.send(answer)));
        receiver.recv().unwrap_or(Answer { button: usize::MAX, text: String::new() })
    }
}

/// Answers what is on screen now.
pub fn answer(button: usize, text: String) {
    let mut asked = None;
    app().view(|v| asked = (!v.questions.is_empty()).then(|| v.questions.remove(0)));
    if let Some(question) = asked {
        // Off the interface's thread: an answer may lead to work.
        crate::app::go(move || (question.answer)(Answer { button, text }));
    }
}

pub fn tell(title: String, text: String) {
    app().view(|v| {
        if !v.questions.iter().any(|q| q.text == text) {
            v.questions.push(Question::new(title, text, vec![Button::main(t("OK"))]));
        }
    });
}

// The system's

type Choosing<T> = Pin<Box<dyn Future<Output = T> + Send>>;

/// Waits for a dialog that has to be opened on the main thread.
fn wait<T: Send + 'static>(open: impl FnOnce(AsyncFileDialog) -> Choosing<T> + Send + 'static) -> Option<T> {
    struct Unpark(thread::Thread);
    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let (sender, receiver) = mpsc::channel();
    sys::on_main(move || {
        let _ = sender.send(open(shell::dialog()));
    });
    let mut choosing = receiver.recv().ok()?;
    let waker = Waker::from(Arc::new(Unpark(thread::current())));
    loop {
        match choosing.as_mut().poll(&mut Context::from_waker(&waker)) {
            Poll::Ready(chosen) => return Some(chosen),
            Poll::Pending => thread::park(),
        }
    }
}

fn paths(files: Option<Vec<FileHandle>>) -> Vec<PathBuf> {
    files.unwrap_or_default().iter().map(|f| f.path().to_path_buf()).collect()
}

/// Videos and sounds.
pub fn pick_media() -> Vec<PathBuf> {
    wait(|d| Box::pin(d.add_filter(t("Video or audio"), &media::EXTENSIONS).pick_files())).map(paths).unwrap_or_default()
}
pub fn pick_one_media() -> Option<PathBuf> {
    let chosen = wait(|d| Box::pin(d.add_filter(t("Video or audio"), &media::EXTENSIONS).pick_file()));
    chosen.flatten().map(|f| f.path().to_path_buf())
}
pub fn pick_model() -> Option<PathBuf> {
    let chosen = wait(|d| Box::pin(d.add_filter("GGUF, whisper.cpp", &["gguf", "bin"]).pick_file()));
    chosen.flatten().map(|f| f.path().to_path_buf())
}
pub fn pick_folder() -> Option<PathBuf> {
    wait(|d| Box::pin(d.set_can_create_directories(true).pick_folder())).flatten().map(|f| f.path().to_path_buf())
}
/// Where to save a file of that name.
pub fn save(name: &str) -> Option<PathBuf> {
    let name = name.to_string();
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
    let path = wait({
        let ending = ending.clone();
        move |d| {
            let d = if ending.is_empty() { d } else { d.add_filter(ending.to_uppercase(), &[ending.as_str()]) };
            Box::pin(d.set_file_name(name).save_file())
        }
    });
    let path = path.flatten()?.path().to_path_buf();
    // Windows leaves the ending off when the user does.
    Some(if path.extension().is_none() && !ending.is_empty() { path.with_extension(ending) } else { path })
}
