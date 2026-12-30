//! Work that goes on by itself on its own thread: the window holds the handle, looks at it when woken, and can stop it.
pub use rune_win::http::Cancel;
use std::fmt;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

/// Why something could not be done: `key` is the line for the user (`core::text`), `detail` is for the log.
#[derive(Clone, Debug, PartialEq)]
pub struct ShareError { pub key: &'static str, pub detail: String }
pub type Result<T> = std::result::Result<T, ShareError>;

impl ShareError {
    pub const CANCELLED: &'static str = "share.job.cancelled";
    pub fn new(key: &'static str, detail: impl fmt::Display) -> ShareError { ShareError { key, detail: detail.to_string() } }
    pub fn cancelled() -> ShareError { ShareError::new(Self::CANCELLED, "") }
    pub fn is_cancelled(&self) -> bool { self.key == Self::CANCELLED }
}
impl fmt::Display for ShareError { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}: {}", self.key, self.detail) } }
impl std::error::Error for ShareError {}
impl From<std::io::Error> for ShareError {
    fn from(e: std::io::Error) -> ShareError {
        ShareError::new(if e.kind() == std::io::ErrorKind::NotFound { "share.err.gone" } else { "share.err.failed" }, e)
    }
}
impl From<windows::core::Error> for ShareError { fn from(e: windows::core::Error) -> ShareError { ShareError::new("share.err.failed", e) } }
impl From<rune_win::http::Error> for ShareError {
    fn from(e: rune_win::http::Error) -> ShareError {
        use rune_win::http::Error::*;
        match e {
            Cancelled => ShareError::cancelled(),
            Offline(_) | Timeout | Tls(_) => ShareError::new("share.err.offline", e),
            Io(e) => e.into(),
            _ => ShareError::new("share.err.failed", e),
        }
    }
}

struct Inner<T> {
    cancel: Cancel,
    /// Hundredths of a percent.
    progress: AtomicU32,
    state: Mutex<State<T>>,
    done: Condvar,
}
struct State<T> { status: &'static str, result: Option<Result<T>>, wake: Option<Arc<dyn Fn() + Send + Sync>> }

/// A running (or ended) job. Clones are the same job; dropping them does not stop it.
pub struct Job<T>(Arc<Inner<T>>);
impl<T> Clone for Job<T> { fn clone(&self) -> Self { Job(self.0.clone()) } }

impl<T: Clone + Send + 'static> Job<T> {
    /// Runs `work` on a thread of its own, named `name`.
    pub fn start(name: &str, work: impl FnOnce(&Job<T>) -> Result<T> + Send + 'static) -> Job<T> {
        let job = Job(Arc::new(Inner { cancel: Cancel::new(), progress: AtomicU32::new(0), state: Mutex::new(State { status: "", result: None, wake: None }), done: Condvar::new() }));
        let j = job.clone();
        let started = std::thread::Builder::new().name(name.into()).spawn(move || {
            let result = work(&j);
            j.finish(result);
        });
        if let Err(e) = started { job.finish(Err(e.into())); }
        job
    }
    fn state(&self) -> MutexGuard<'_, State<T>> { self.0.state.lock().unwrap_or_else(|e| e.into_inner()) }
    fn changed(&self) {
        let wake = self.state().wake.clone();
        if let Some(w) = wake { w(); }
    }

    /// Called on the job's thread at every change (a whole percent, a new status, the end), and once now: make the window
    /// look at it again, nothing slow.
    pub fn on_change(&self, wake: impl Fn() + Send + Sync + 'static) {
        self.state().wake = Some(Arc::new(wake));
        self.changed();
    }
    /// 0 to 1.
    pub fn progress(&self) -> f32 { self.0.progress.load(Ordering::Relaxed) as f32 / 10_000.0 }
    /// What it is doing, as a text key ("share.pub.uploading"); empty when only the progress says it.
    pub fn status(&self) -> &'static str { self.state().status }
    pub fn cancel(&self) { self.0.cancel.cancel(); }
    pub fn is_done(&self) -> bool { self.state().result.is_some() }
    /// The result once it ended.
    pub fn result(&self) -> Option<Result<T>> { self.state().result.clone() }
    /// Waits for the end (tests, work threads; never the window's).
    pub fn wait(&self) -> Result<T> {
        let mut s = self.state();
        loop {
            if let Some(r) = &s.result { return r.clone(); }
            s = self.0.done.wait(s).unwrap_or_else(|e| e.into_inner());
        }
    }

    // For the work itself.
    pub(crate) fn switch(&self) -> &Cancel { &self.0.cancel }
    pub(crate) fn check(&self) -> Result<()> { if self.0.cancel.is_cancelled() { Err(ShareError::cancelled()) } else { Ok(()) } }
    pub(crate) fn at(&self, share: f64) {
        let new = (share.clamp(0.0, 1.0) * 10_000.0) as u32;
        let old = self.0.progress.swap(new, Ordering::Relaxed);
        if new / 100 != old / 100 { self.changed(); }
    }
    pub(crate) fn say(&self, status: &'static str) {
        let mut s = self.state();
        if s.status == status { return; }
        s.status = status;
        drop(s);
        self.changed();
    }
    /// Ends it (only the first end counts); the thread may still have something to look after.
    pub(crate) fn finish(&self, result: Result<T>) {
        {
            let mut s = self.state();
            if s.result.is_some() { return; }
            if let Err(e) = &result && !e.is_cancelled() { rune_core::warn!("share: {e}"); }
            if result.is_ok() { self.0.progress.store(10_000, Ordering::Relaxed); }
            s.result = Some(result);
        }
        self.0.done.notify_all();
        self.changed();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_job_reports_and_ends_once() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let job = Job::start("t", move |j| { rx.recv().unwrap(); j.say("share.pub.uploading"); for i in 0..=1000 { j.at(i as f64 / 2000.0); } j.check()?; Ok(5) });
        let n = Arc::new(AtomicU32::new(0));
        let m = n.clone();
        job.on_change(move || { m.fetch_add(1, Ordering::Relaxed); });
        assert!(!job.is_done());
        tx.send(()).unwrap();
        assert_eq!(job.wait(), Ok(5));
        assert_eq!((job.progress(), job.status()), (1.0, "share.pub.uploading"));
        assert!((50..60).contains(&n.load(Ordering::Relaxed)), "once a percent: {}", n.load(Ordering::Relaxed));
    }
    #[test]
    fn a_job_is_cancelled() {
        let job: Job<()> = Job::start("t", |j| { while j.switch().sleep(std::time::Duration::from_secs(5)) {} j.check() });
        job.cancel();
        assert!(job.wait().unwrap_err().is_cancelled());
    }
}
