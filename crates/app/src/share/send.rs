//! One place a share goes to: its file is made, then posted or uploaded, on a thread of its own. It goes on whatever the window
//! shows, also while it is minimised; the panel only looks at it.
use rune_core::settings::SharePlatform;
use rune_share::prepare::{self, Make, Prepared};
use rune_share::sites::{self, Outcome, Post};
use rune_share::{Job, ShareError, files, link};
use rune_uikit::Waker;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone)]
pub enum Source { Clip(Make), Picture(PathBuf) }
#[derive(Clone)]
pub struct Order {
    pub site: SharePlatform,
    pub from: Source,
    pub caption: String,
    /// Rune's own site windows can open (Edge WebView2 is on this PC); else the user's browser is opened.
    pub windows: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum End {
    /// With the post's (or link's) address when it is known.
    Posted(Option<String>),
    /// The site's window waits for the user.
    Needs,
    /// The user's own browser has the site open, the file is on the clipboard.
    Browser,
    Failed { key: &'static str, posting: bool },
    Cancelled,
}
#[derive(Clone, Debug, PartialEq)]
pub enum Now { Making(f32), Posting { status: &'static str, done: f32 }, Ended(End) }

#[derive(Default)]
struct Inner { make: Option<Job<Prepared>>, post: Option<Job<Outcome>>, link: Option<Job<String>>, stop: bool, end: Option<End>, file: Option<PathBuf>, premium: Option<bool>, kept: Option<link::Link>, pretend: Option<Now> }

pub struct Row { pub order: Order, inner: Arc<Mutex<Inner>> }
fn held(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Row {
    pub fn start(order: Order, waker: &Waker) -> Row {
        let inner = Arc::new(Mutex::new(Inner::default()));
        let (i, o, w) = (inner.clone(), order.clone(), waker.clone());
        let run = move || {
            let end = work(&i, &o, &w).unwrap_or_else(|(e, posting)| if e.is_cancelled() { End::Cancelled } else { End::Failed { key: e.key, posting } });
            held(&i).end = Some(end);
            w.wake();
        };
        if let Err(e) = std::thread::Builder::new().name("share".into()).spawn(run) {
            rune_core::warn!("share: {e}");
            held(&inner).end = Some(End::Failed { key: "share.err.failed", posting: false });
        }
        Row { order, inner }
    }
    /// For a picture of the panel.
    #[cfg(debug_assertions)]
    pub fn pretend(site: SharePlatform, now: Now) -> Row {
        let inner = Inner { pretend: Some(now), file: Some(PathBuf::from("x.mp4")), ..Default::default() };
        Row { order: Order { site, from: Source::Picture(PathBuf::new()), caption: String::new(), windows: true }, inner: Arc::new(Mutex::new(inner)) }
    }
    pub fn now(&self) -> Now {
        let i = held(&self.inner);
        if let Some(p) = &i.pretend { return p.clone(); }
        if let Some(e) = &i.end { return Now::Ended(e.clone()); }
        if let Some(p) = &i.post { return Now::Posting { status: p.status(), done: p.progress() }; }
        if let Some(l) = &i.link { return Now::Posting { status: l.status(), done: l.progress() }; }
        Now::Making(i.make.as_ref().map_or(0.0, |m| m.progress()))
    }
    pub fn busy(&self) -> bool { !matches!(self.now(), Now::Ended(_)) }
    pub fn cancel(&self) {
        let mut i = held(&self.inner);
        i.stop = true;
        let (make, post, link) = (i.make.clone(), i.post.clone(), i.link.clone());
        // Their wakes look at this row again.
        drop(i);
        if let Some(j) = make { j.cancel(); }
        if let Some(j) = post { j.cancel(); }
        if let Some(j) = link { j.cancel(); }
    }
    /// The file that was made for it.
    pub fn file(&self) -> Option<PathBuf> { held(&self.inner).file.clone() }
    /// What X's page said about Premium, once.
    pub fn premium(&self) -> Option<bool> { held(&self.inner).premium.take() }
    /// The link made, already kept with its clip, once.
    pub fn link(&self) -> Option<link::Link> { held(&self.inner).kept.take() }
}

type Step<T> = Result<T, (ShareError, bool)>;
/// Puts the job where the panel sees and stops it, and waits for it.
fn follow<T: Clone + Send + 'static>(inner: &Mutex<Inner>, waker: &Waker, job: Job<T>, place: fn(&mut Inner) -> &mut Option<Job<T>>) -> Result<T, ShareError> {
    {
        let mut i = held(inner);
        // Stopped between two steps.
        if i.stop { job.cancel(); }
        *place(&mut i) = Some(job.clone());
    }
    let w = waker.clone();
    job.on_change(move || w.wake());
    job.wait()
}
fn work(inner: &Mutex<Inner>, o: &Order, waker: &Waker) -> Step<End> {
    let make = match &o.from { Source::Clip(m) => prepare::make(m.clone()), Source::Picture(p) => prepare::picture(p, o.site) };
    let file = follow(inner, waker, make, |i| &mut i.make).map_err(|e| (e, false))?.path;
    held(inner).file = Some(file.clone());
    if o.site == SharePlatform::Streamable {
        let url = follow(inner, waker, link::upload(&file), |i| &mut i.link).map_err(|e| (e, true))?;
        if let Source::Clip(m) = &o.from {
            let kept = link::remember(&m.clip, m.plan.start, m.plan.start + m.plan.seconds, &url);
            held(inner).kept = Some(kept);
        }
        return Ok(End::Posted(Some(url)));
    }
    if held(inner).stop { return Ok(End::Cancelled); }
    if !o.windows {
        let Some(url) = sites::own_browser(o.site, &o.caption) else { return Err((ShareError::new("share.err.postFailed", "no page"), true)) };
        files::copy_files(&[file]);
        rune_win::open(url);
        return Ok(End::Browser);
    }
    let out = follow(inner, waker, sites::publish(Post { site: o.site, file, caption: o.caption.clone() }), |i| &mut i.post).map_err(|e| {
        // Its line says posting, never preparing: the file was ready.
        (if e.key == "share.err.failed" { ShareError { key: "share.err.postFailed", ..e } } else { e }, true)
    })?;
    held(inner).premium = out.premium;
    Ok(if out.posted { End::Posted(out.address) } else { End::Needs })
}
