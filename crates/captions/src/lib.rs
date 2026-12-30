//! Auto captions: what is said in a clip's voice tracks, each heard alone, as timed lines. The engine and its models are downloaded once,
//! after the user agreed (`files`); the listening runs in a process of its own (`worker`), started and stopped by a `Job`.
mod files;
mod native;
mod worker;

pub use files::{Part, clean_up, download, missing};
pub use worker::worker;

use rune_core::captions::{self, Caption, Source};
use rune_core::{info, paths, warn};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// The argument that makes `RuneStudio.exe` the worker: its `main` then only calls `worker()`.
pub const WORKER: &str = "--captions-worker";

// Keys of the language files: what the user can do about it.
const FAILED: &str = "editor.captions.failed";
const FILES: &str = "editor.captions.errFiles";
const DRIVER: &str = "editor.captions.errDriver";
const CLIP: &str = "editor.captions.errClip";
/// For a download that did not finish.
pub const DOWNLOAD: &str = "editor.captions.errDownload";

/// Why it did not work: the words to show (a key), and what goes to the log.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure { pub key: &'static str, pub text: String }
impl Failure {
    fn files(text: impl Into<String>) -> Failure { Failure { key: FILES, text: text.into() } }
    fn driver(text: impl Into<String>) -> Failure { Failure { key: DRIVER, text: text.into() } }
    fn clip(text: impl Into<String>) -> Failure { Failure { key: CLIP, text: text.into() } }
    fn other(text: impl Into<String>) -> Failure { Failure { key: FAILED, text: text.into() } }
}

/// What to listen to.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ask {
    pub clip: PathBuf,
    /// Of `captions::sources`: the tracks the user wants heard.
    pub sources: Vec<Source>,
    /// `captions::AUTO`, or one of `captions::LANGUAGES`.
    pub language: String,
    /// Rune's own language ("ar", "pt-BR").
    pub ui: String,
}

/// What the worker writes, a line each.
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "kebab-case")]
enum Say {
    Progress { at: f64 },
    Lines { lines: Vec<Caption> },
    /// For the log: a piece's track, time and language, never what was said.
    Note { text: String },
    Error { key: String, text: String },
    Done,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// 0..1.
    Progress(f64),
    /// Lines of one more piece of speech, in the clip's seconds. Pieces come in no order: put each in its place by its start.
    Lines(Vec<Caption>),
    /// Everything was heard (no lines at all: nobody spoke).
    Done,
    /// The lines that came until then are good.
    Failed(Failure),
}

struct Running { child: Child, input: Option<ChildStdin>, stopped: bool }
/// A run of the worker. Dropping it stops it; after `cancel` no event comes any more.
pub struct Job(Arc<Mutex<Option<Running>>>);

fn lock(m: &Mutex<Option<Running>>) -> MutexGuard<'_, Option<Running>> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Job {
    /// Starts listening; `on` is called on a thread of its own. Ask `missing` first.
    pub fn start(ask: &Ask, on: impl FnMut(Event) + Send + 'static) -> Job {
        match std::env::current_exe() { Ok(exe) => Self::with(Command::new(exe).arg(WORKER), ask, on), Err(e) => Self::failed(e, on) }
    }
    fn failed(e: std::io::Error, mut on: impl FnMut(Event)) -> Job {
        on(Event::Failed(Failure::other(format!("the worker did not start ({e})"))));
        Job(Arc::new(Mutex::new(None)))
    }
    fn with(command: &mut Command, ask: &Ask, mut on: impl FnMut(Event) + Send + 'static) -> Job {
        use std::os::windows::process::CommandExt;
        let mut child = match command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0).spawn() {
            Ok(c) => c,
            Err(e) => return Self::failed(e, on),
        };
        let mut input = child.stdin.take();
        if let Some(i) = &mut input {
            // Its input stays open as long as we live: the worker ends with us.
            let mut line = serde_json::to_vec(ask).unwrap_or_default();
            line.push(b'\n');
            let _ = i.write_all(&line).and_then(|_| i.flush());
        }
        let out = child.stdout.take();
        let running = Arc::new(Mutex::new(Some(Running { child, input, stopped: false })));
        let mine = running.clone();
        std::thread::spawn(move || {
            let stopped = || lock(&mine).as_ref().is_none_or(|r| r.stopped);
            let mut last = None;
            for line in out.into_iter().flat_map(|o| BufReader::new(o).split(b'\n')).map_while(Result::ok) {
                // The engine's libraries may write a line of their own.
                let Ok(say) = serde_json::from_slice::<Say>(&line) else { continue };
                if stopped() { break; }
                match say {
                    Say::Progress { at } => on(Event::Progress(at.clamp(0.0, 1.0))),
                    Say::Lines { lines } => on(Event::Lines(lines)),
                    Say::Note { text } => info!("captions: {text}"),
                    Say::Error { key, text } => {
                        let key = [FILES, DRIVER, CLIP].into_iter().find(|k| *k == key).unwrap_or(FAILED);
                        last = Some(Event::Failed(Failure { key, text }));
                    }
                    Say::Done => last = Some(Event::Done),
                }
            }
            let was = stopped();
            let ended = lock(&mine).take();
            let code = ended.and_then(|mut r| { r.input = None; if was || last.is_some() { let _ = r.child.kill(); } r.child.wait().ok() }).and_then(|s| s.code());
            if was { return; }
            let last = last.unwrap_or_else(|| Event::Failed(Failure::other(format!("the worker ended by itself ({})", code.unwrap_or(-1)))));
            if let Event::Failed(f) = &last { warn!("captions: {}", f.text); }
            on(last);
        });
        Job(running)
    }
    /// Stops at once: the worker is ended, and the graphics card's memory is free again.
    pub fn cancel(&self) {
        if let Some(r) = lock(&self.0).as_mut() { r.stopped = true; let _ = r.child.kill(); }
    }
}
impl Drop for Job { fn drop(&mut self) { self.cancel(); } }

fn language_file() -> PathBuf { paths::local().join("captions").join("language.txt") }
/// The spoken language chosen last (`captions::AUTO` when none was).
pub fn language() -> &'static str { captions::language(std::fs::read_to_string(language_file()).unwrap_or_default().trim()) }
pub fn remember_language(code: &str) {
    let f = language_file();
    if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); }
    let _ = std::fs::write(f, captions::language(code));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
    use std::time::Duration;

    fn ask() -> Ask { Ask { clip: "C:\\no such clip.mp4".into(), sources: captions::sources(&[]), language: "auto".into(), ui: "ar".into() } }
    /// A worker made of a cmd script.
    fn script(lines: &str) -> (Job, Receiver<Event>) {
        let (tx, rx) = channel();
        let file = std::env::temp_dir().join(format!("rune-worker-{}-{}.cmd", std::process::id(), lines.len()));
        std::fs::write(&file, format!("@echo off\r\n{lines}")).unwrap();
        (Job::with(Command::new("cmd").arg("/c").arg(file), &ask(), move |e| { let _ = tx.send(e); }), rx)
    }
    fn next(rx: &Receiver<Event>) -> Event { rx.recv_timeout(Duration::from_secs(30)).unwrap() }

    #[test]
    fn a_workers_lines_become_events() {
        let (_job, rx) = script("echo ggml_vulkan: 1 device\r\necho {\"is\":\"progress\",\"at\":0.5}\r\necho {\"is\":\"lines\",\"lines\":[{\"start\":1.0,\"end\":2.0,\"text\":\"gg\",\"source\":\"Game\"}]}\r\necho {\"is\":\"done\"}\r\n");
        assert_eq!(next(&rx), Event::Progress(0.5));
        assert!(matches!(next(&rx), Event::Lines(l) if l[0].text == "gg" && l[0].source.as_deref() == Some("Game")));
        assert_eq!(next(&rx), Event::Done);
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)), Err(RecvTimeoutError::Disconnected));
    }
    #[test]
    fn a_failure_keeps_its_key_and_a_silent_end_is_one() {
        let (_job, rx) = script("echo {\"is\":\"error\",\"key\":\"editor.captions.errDriver\",\"text\":\"no Vulkan\"}\r\n");
        assert_eq!(next(&rx), Event::Failed(Failure { key: DRIVER, text: "no Vulkan".into() }));
        let (_job, rx) = script("exit 5\r\n");
        assert!(matches!(next(&rx), Event::Failed(f) if f.key == FAILED && f.text.contains('5')));
    }
    #[test]
    fn a_cancelled_run_says_nothing_more() {
        let (job, rx) = script("echo {\"is\":\"progress\",\"at\":0.1}\r\n:again\r\nset /p x=\r\ngoto again\r\n");
        assert_eq!(next(&rx), Event::Progress(0.1));
        job.cancel();
        assert_eq!(rx.recv_timeout(Duration::from_secs(30)), Err(RecvTimeoutError::Disconnected));
    }
    #[test]
    fn the_spoken_language_is_remembered() {
        remember_language("ar");
        assert_eq!(language(), "ar");
        remember_language("junk");
        assert_eq!(language(), captions::AUTO);
    }
    /// The worker itself is this test program, when it is started with this in its environment.
    #[test]
    fn the_worker_says_what_is_wrong_with_a_clip() {
        if std::env::var_os("RUNE_TEST_WORKER").is_some() { worker(); }
        let (tx, rx) = channel();
        let mut c = Command::new(std::env::current_exe().unwrap());
        c.args(["--exact", "tests::the_worker_says_what_is_wrong_with_a_clip", "--nocapture"]).env("RUNE_TEST_WORKER", "1");
        let _job = Job::with(&mut c, &ask(), move |e| { let _ = tx.send(e); });
        assert!(matches!(next(&rx), Event::Failed(f) if f.key == CLIP));
    }
}
