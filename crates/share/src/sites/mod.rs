//! Posting to X, TikTok, Instagram and YouTube (and a guest's upload to Streamable) through each site's own page, in Rune's own
//! locked browser windows. One sign-in profile in the local data folder; Rune never sees a password. The browser (Edge WebView2)
//! runs only while a window or a look at the sign-ins needs it: each window has its own thread, gone with it.
pub mod accounts;
mod com;
mod page;
pub mod recipe;
mod window;

use crate::job::{Job, Result, ShareError};
use accounts::{SITES, SignInWatch, SignedIn};
use rune_core::settings::SharePlatform;
use rune_core::{info, paths, text};
use page::{Failed, Page};
use recipe::{Flow, Kind, State};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use window::{Stopped, Win};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// How a post ended.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// False: a step did not happen, and the site's window stays up for the user to finish there (`reveal`).
    pub posted: bool,
    /// The new post's address, when the site shows it.
    pub address: Option<String>,
    /// The step that did not happen.
    pub step: Option<&'static str>,
    /// X: whether the account has Premium, as its page showed; keep it in the settings (`share.xPremium`).
    pub premium: Option<bool>,
}

/// Something to post.
#[derive(Clone, Debug)]
pub struct Post { pub site: SharePlatform, pub file: PathBuf, pub caption: String }

// ---------------------------------------------------------------- the windows that are open

struct Open { site: SharePlatform, id: u64, hwnd: isize }
#[derive(Default)]
struct Shelf { windows: Vec<Open>, looks: usize, signing_out: bool, stale: SignedIn, wake: Option<Arc<dyn Fn() + Send + Sync>> }
static SHELF: Mutex<Shelf> = Mutex::new(Shelf { windows: vec![], looks: 0, signing_out: false, stale: SignedIn::NONE, wake: None });
static FREE: Condvar = Condvar::new();
fn shelf() -> MutexGuard<'static, Shelf> { SHELF.lock().unwrap_or_else(|e| e.into_inner()) }
fn changed() {
    let w = shelf().wake.clone();
    FREE.notify_all();
    if let Some(w) = w { w(); }
}
fn tell(hwnd: isize, message: u32) { if hwnd != 0 { unsafe { let _ = PostMessageW(Some(HWND(hwnd as _)), message, WPARAM(0), LPARAM(0)); } } }

/// A site's window on the shelf while its thread lives.
struct Place(u64);
impl Place {
    /// The site's one window: an older one is closed.
    fn take(site: SharePlatform) -> Place {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let old: Vec<isize> = {
            let mut s = shelf();
            let old = s.windows.iter().filter(|w| w.site == site).map(|w| w.hwnd).collect();
            s.windows.retain(|w| w.site != site);
            s.windows.push(Open { site, id, hwnd: 0 });
            old
        };
        for h in old { tell(h, window::CLOSE); }
        changed();
        Place(id)
    }
    /// Its window is made; false when a newer one took the place meanwhile.
    fn hold(&self, hwnd: HWND) -> bool {
        let mut s = shelf();
        s.windows.iter_mut().find(|w| w.id == self.0).map(|w| w.hwnd = hwnd.0 as isize).is_some()
    }
    fn alone(&self) -> bool { let s = shelf(); s.windows.iter().all(|w| w.id == self.0) && s.looks == 0 }
}
impl Drop for Place { fn drop(&mut self) { shelf().windows.retain(|w| w.id != self.0); changed(); } }
/// An invisible look at the profile.
struct Look;
impl Look { fn take() -> Look { shelf().looks += 1; Look } }
impl Drop for Look { fn drop(&mut self) { shelf().looks -= 1; FREE.notify_all(); } }

/// A site's window is open (a post, one left for the user to finish, a sign-in): wait before closing the program.
pub fn has_windows() -> bool { !shelf().windows.is_empty() }
/// Called (on any thread) whenever a site's window opened or closed.
pub fn on_windows_changed(f: impl Fn() + Send + Sync + 'static) { shelf().wake = Some(Arc::new(f)); }
/// Brings the site's window up: to watch a post, sign in, or finish one left for the user. False: it has none.
pub fn reveal(site: SharePlatform) -> bool {
    let h = shelf().windows.iter().find(|w| w.site == site).map_or(0, |w| w.hwnd);
    if h != 0 {
        // This process was just clicked: it may give the focus away.
        unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(std::process::id()); }
        tell(h, window::REVEAL);
    }
    h != 0
}
/// Closes the site's window (a post there is given up).
pub fn close(site: SharePlatform) {
    let all: Vec<isize> = shelf().windows.iter().filter(|w| w.site == site).map(|w| w.hwnd).collect();
    for h in all { tell(h, window::CLOSE); }
}

// ---------------------------------------------------------------- the sign-ins

/// The Edge WebView2 runtime is installed (part of Windows 11); without it open the site in the user's own browser (`own_browser`).
pub fn available() -> bool { com::version().is_some() }
/// The address to open in the user's own browser instead: the post page, with the caption where the site takes one.
pub fn own_browser(site: SharePlatform, caption: &str) -> Option<String> { recipe::recipe(site, caption, false).map(|r| r.start) }

fn known_file() -> PathBuf { paths::local().join("signed-in.txt") }
/// What the last look found, at once; `check` looks again.
pub fn last_known() -> SignedIn {
    if !page::profile().is_dir() { return SignedIn::default(); }
    std::fs::read_to_string(known_file()).ok().and_then(|t| SignedIn::parse(&t)).unwrap_or_default()
}
fn remember(s: SignedIn) {
    let _ = std::fs::create_dir_all(paths::local());
    let _ = std::fs::write(known_file(), s.format());
}
/// The site's page asked to sign in again during a post and it was not done since (in this run): its kept sign-in no longer works.
pub fn asks_again(site: SharePlatform) -> bool { shelf().stale.has(site) }
fn stale(site: SharePlatform, on: bool) { shelf().stale.set(site, on); }

/// The sites of a post everywhere that the user signed into.
pub fn everywhere() -> Vec<SharePlatform> { let s = last_known(); rune_core::share_plan::EVERYWHERE.into_iter().filter(|&p| s.has(p)).collect() }

/// A thread's OLE (windows, the browser and drags need it), until it ends.
struct Ole;
impl Ole { fn new() -> Ole { unsafe { let _ = OleInitialize(None); } Ole } }
impl Drop for Ole { fn drop(&mut self) { unsafe { OleUninitialize() } } }

fn missing() -> ShareError { ShareError::new("accounts.unavailable", "no WebView2 runtime") }
fn open_failed(f: Failed, key: &'static str) -> ShareError { match f { Failed::Stopped => ShareError::cancelled(), Failed::Error(e) => ShareError::new(key, e) } }
impl From<Stopped> for ShareError { fn from(_: Stopped) -> ShareError { ShareError::cancelled() } }

/// Waits while every sign-in is being deleted.
fn settled<T: Clone + Send + 'static>(job: &Job<T>) -> Result<()> {
    let mut s = shelf();
    while s.signing_out {
        s = FREE.wait_timeout(s, Duration::from_millis(250)).unwrap_or_else(|e| e.into_inner()).0;
        job.check()?;
    }
    Ok(())
}
/// An invisible browser on the profile, for its cookies. None: there is no profile, so nobody is signed in.
fn with_profile<T: Clone + Send + 'static, R>(job: &Job<T>, work: impl FnOnce(&Page) -> Result<R>) -> Result<Option<R>> {
    settled(job)?;
    if !page::profile().is_dir() { return Ok(None); }
    let (_look, _ole) = (Look::take(), Ole::new());
    if !available() { return Err(missing()); }
    let win = Win::new(info::NAME, (320, 200), None)?;
    let page = Page::open(win.clone(), None, job.switch(), false).map_err(|f| open_failed(f, "share.err.failed"))?;
    let r = work(&page);
    win.close();
    r.map(Some)
}

/// Looks which sites are signed in; also clears the sites' caches while nothing else uses the browser.
pub fn check() -> Job<SignedIn> {
    Job::start("site sign-ins", |job| {
        let now = with_profile(job, |p| {
            let now = p.signed_in()?;
            let alone = { let s = shelf(); s.windows.is_empty() && s.looks == 1 };
            if alone { p.clear_caches()?; p.forget_services()?; }
            Ok(now)
        })?.unwrap_or_default();
        remember(now);
        Ok(now)
    })
}
/// Signs out of one site; the others stay signed in.
pub fn sign_out(site: SharePlatform) -> Job<SignedIn> {
    close(site);
    Job::start("site sign-out", move |job| {
        let now = with_profile(job, |p| {
            p.forget(|d| accounts::sign_out_removes(site, d), accounts::origins(site))?;
            Ok(p.signed_in()?)
        })?.unwrap_or_default();
        stale(site, false);
        remember(now);
        Ok(now)
    })
}
/// Closes every site window and deletes the whole profile.
pub fn sign_out_all() -> Job<()> {
    let open: Vec<isize> = { let mut s = shelf(); s.signing_out = true; s.windows.iter().map(|w| w.hwnd).collect() };
    for h in open { tell(h, window::CLOSE); }
    Job::start("site sign-outs", |job| {
        struct Done;
        impl Drop for Done { fn drop(&mut self) { shelf().signing_out = false; changed(); } }
        let _done = Done;
        remember(SignedIn::default());
        let folder = page::profile();
        let start = Instant::now();
        // The browser lets go of its files a moment after its last window.
        loop {
            let busy = { let s = shelf(); !s.windows.is_empty() || s.looks > 0 };
            if !busy {
                match std::fs::remove_dir_all(&folder) {
                    Ok(()) => break,
                    Err(_) if !folder.exists() => break,
                    Err(e) if start.elapsed() > Duration::from_secs(15) => return Err(e.into()),
                    Err(_) => {}
                }
            } else if start.elapsed() > Duration::from_secs(30) { return Err(ShareError::new("share.err.failed", "a site window did not close")); }
            if !job.switch().sleep(Duration::from_millis(250)) { return Err(ShareError::cancelled()); }
        }
        shelf().stale = SignedIn::default();
        Ok(())
    })
}

fn title(site: SharePlatform) -> String {
    let name = match site { SharePlatform::X => "X", SharePlatform::TikTok => "TikTok", SharePlatform::Instagram => "Instagram", SharePlatform::YouTube => "YouTube", _ => "Streamable" };
    format!("{} – {name}", text::t("app"))
}

/// Shows the site's sign-in page in a window; true once signed in, false when the user closed it first. A post still running in
/// the site's window is shown instead, never closed for it.
pub fn sign_in(site: SharePlatform) -> Job<bool> {
    Job::start("site sign-in", move |job| {
        let Some(url) = accounts::sign_in_url(site) else { return Ok(false) };
        if reveal(site) { return Ok(false); }
        settled(job)?;
        let _ole = Ole::new();
        if !available() { return Err(missing()); }
        let place = Place::take(site);
        let win = Win::new(&title(site), (1180, 880), None)?;
        if !place.hold(win.hwnd) { win.close(); return Ok(false); }
        win.say("accounts.signInHint");
        win.reveal();
        let r = Page::open(win.clone(), Some(site), job.switch(), true).map_err(|f| open_failed(f, "share.err.failed")).and_then(|p| sign_in_on(&p, site, url));
        win.close();
        match r { Err(e) if e.is_cancelled() => Ok(false), r => r }
    })
}
fn sign_in_on(p: &Page, site: SharePlatform, url: &str) -> Result<bool> {
    let session = |p: &Page| -> Result<Option<String>> { Ok(accounts::session(site, &p.cookies()?.into_iter().map(|c| c.0).collect::<Vec<_>>()).map(String::from)) };
    let mut watch = SignInWatch::new(session(p)?.as_deref());
    p.load(url)?;
    loop {
        p.wait(Duration::from_millis(1500))?;
        let now = session(p)?;
        let on_site = now.is_some() && accounts::post_address(site, &p.core.source()).is_some() && p.is(&recipe::site_page())?;
        if watch.signed_in(now.as_deref(), on_site) {
            p.win.say("accounts.signedIn");
            stale(site, false);
            remember(p.signed_in()?);
            // A moment for the site to finish its own redirects before the window goes.
            p.wait(Duration::from_millis(1200))?;
            p.forget_services()?;
            return Ok(true);
        }
    }
}

// ---------------------------------------------------------------- posting

/// Posts a file through the site's own page, off screen. The job's status says where it is ("share.pub.uploading"...). The window comes
/// up by itself to sign in, for a check that the user is a person, for X's Post and YouTube's Publish (the user presses those), and
/// stays when a step did not happen. Cancelling closes it.
pub fn publish(post: Post) -> Job<Outcome> {
    Job::start("site post", move |job| {
        job.say("share.pub.opening");
        if !post.file.is_file() { return Err(ShareError::new("share.err.gone", "")); }
        let recipe = recipe::recipe(post.site, &post.caption, is_picture(&post.file)).ok_or_else(|| ShareError::new("share.err.postFailed", "not a site"))?;
        settled(job)?;
        let _ole = Ole::new();
        if !available() { return Err(missing()); }
        let place = Place::take(post.site);
        let win = Win::new(&title(post.site), (1180, 880), None)?;
        if !place.hold(win.hwnd) { win.close(); return Err(ShareError::cancelled()); }
        win.offer_file(Some(post.file.clone()));
        let r = Page::open(win.clone(), Some(post.site), job.switch(), true).map_err(|f| open_failed(f, "share.err.postFailed")).and_then(|p| {
            p.core.quiet_dialogs()?;
            let r = run(&p, recipe, &post, job)?;
            Ok((p, r))
        });
        match r {
            Ok((_page, o)) if !o.posted => {
                // The window is the user's now, until they close it.
                win.reveal();
                job.finish(Ok(o.clone()));
                while win.wait(&Default::default(), Duration::from_secs(3600), || false).is_ok() {}
                Ok(o)
            }
            Ok((page, o)) => {
                job.finish(Ok(o.clone()));
                // The sites' caches go (they grow by hundreds of MB in days), once no other window uses the profile.
                if place.alone() { let _ = page.clear_caches(); }
                win.close();
                Ok(o)
            }
            Err(e) => {
                win.close();
                Err(if win.broken.get() { ShareError::new("share.err.postFailed", "the browser crashed") } else { e })
            }
        }
    })
}
pub fn is_picture(p: &Path) -> bool { p.extension().is_some_and(|e| ["png", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x))) }

/// The recipe on its page: each step tried four times a second, tips dismissed, a stop at every sign-in and check.
fn run(p: &Page, r: recipe::Recipe, post: &Post, job: &Job<Outcome>) -> Result<Outcome> {
    let user_posts = r.steps.iter().any(|s| s.reveal);
    let mut flow = Flow::new(r.steps, &post.caption);
    let clock = Instant::now();
    let file = post.file.to_string_lossy().into_owned();
    let (mut shown, mut up_for_it, mut premium, mut premium_read, mut said) = (false, false, None, r.premium.is_none(), "");
    let mut repeated: Option<(&'static str, Duration)> = None;
    p.load(&r.start)?;
    loop {
        p.wait(Duration::from_millis(250))?;
        let (now, needed) = (clock.elapsed(), flow.needs_window());
        flow.login_seen(p.is(recipe::LOGIN)?);
        flow.check_seen(p.is(recipe::CHECK)?);
        if flow.needs_window() != needed {
            // Up for a sign-in or a check, then back off screen, unless it was up already or the user's own step comes next anyway.
            if !needed { up_for_it = !p.win.on_screen() && !user_posts; p.win.reveal(); } else if std::mem::take(&mut up_for_it) { p.win.hide(); }
        }
        if flow.status() != said {
            let was = std::mem::replace(&mut said, flow.status());
            p.win.say(said);
            job.say(said);
            stale(post.site, said == "share.pub.login");
            if was == "share.pub.login" { p.forget_services()?; remember(p.signed_in()?); }
        }
        if flow.take_restart() { p.load(&r.start)?; continue; }
        if flow.state != State::Running { continue; }
        let Some(step) = flow.current().cloned() else { continue };
        if step.reveal && !std::mem::replace(&mut shown, true) { p.win.reveal(); }
        for tip in r.interrupts { p.click(&format!("(() => {{ const el = {tip}; return el && K.visible(el) ? el : null; }})()"))?; }
        let worked = match step.kind {
            Kind::WaitFor | Kind::Done => p.is(&step.js)?,
            Kind::Attach => p.attach(&step.js, &file)?,
            Kind::Type | Kind::Replace => p.write(&step.js, &post.caption, step.kind == Kind::Replace)?,
            Kind::Click => p.click(&step.js)?,
            Kind::Repeat(until) => {
                // A menu opens in well under a second; a slow one is not clicked shut again.
                if repeated.is_none_or(|(n, t)| n != step.name || now - t >= Duration::from_millis(1500)) { repeated = Some((step.name, now)); p.click(&step.js)?; }
                p.is(until)?
            }
        };
        flow.tried(worked, now);
        if worked && !premium_read && let Some(js) = r.premium { premium_read = true; premium = p.eval(js)?.as_bool(); }
        if matches!(flow.state, State::Posted | State::NeedsUser) {
            p.win.say(flow.status());
            job.say(flow.status());
            let posted = flow.state == State::Posted;
            let address = if posted { p.eval(r.address)?.as_str().and_then(|u| accounts::post_address(post.site, u)).map(String::from) } else { None };
            return Ok(Outcome { posted, address, step: flow.failed, premium });
        }
    }
}

/// The sites' names in the order they are shown.
pub fn sites() -> [SharePlatform; 4] { SITES }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn without_a_browser_it_says_so() {
        if available() { return; }
        let f = std::env::temp_dir().join("rune-share-post.mp4");
        std::fs::write(&f, b"x").unwrap();
        let job = publish(Post { site: SharePlatform::X, file: f.clone(), caption: "#a".into() });
        assert_eq!(job.wait().unwrap_err().key, "accounts.unavailable");
        assert_eq!(publish(Post { site: SharePlatform::X, file: "nothing.mp4".into(), caption: String::new() }).wait().unwrap_err().key, "share.err.gone");
        assert!(!has_windows() && !reveal(SharePlatform::X));
        assert_eq!(own_browser(SharePlatform::X, "a b").unwrap(), "https://x.com/intent/post?text=a%20b");
        std::fs::remove_file(f).unwrap();
    }
    #[test]
    fn a_window_works_off_screen_comes_up_and_closes() {
        let _ole = Ole::new();
        let win = Win::new("t", (800, 600), None).unwrap();
        let child = Win::new("c", (500, 600), Some(&win)).unwrap();
        win.offer_file(Some("C:\\a.mp4".into()));
        win.say("share.pub.uploading");
        assert!(!win.on_screen());
        win.reveal();
        assert!(win.on_screen());
        win.wait(&Default::default(), Duration::from_millis(50), || false).unwrap();
        win.hide();
        tell(win.hwnd.0 as isize, window::CLOSE);
        assert_eq!(win.wait(&Default::default(), Duration::from_secs(5), || false), Err(Stopped));
        assert!(child.closed(), "a popup closes with its window");
    }
}
