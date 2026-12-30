//! How to post on each site through its own web page, step by step, and where a post stands (`Flow`). No page access here.
//! The selectors come from the live pages (2026-10): X's data-testid, TikTok's data-e2e, Instagram's labels (its page asked in English).
use rune_core::settings::SharePlatform::{self, *};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Wait until the expression is true.
    WaitFor,
    /// Give the file to the upload box matching the CSS selector.
    Attach,
    /// Type the caption into the element.
    Type,
    /// The same over everything already in it (a site fills it with the file's name).
    Replace,
    /// Click the element once it is there and enabled.
    Click,
    /// Click it every moment until the second expression is true.
    Repeat(&'static str),
    /// The post went out when the expression is true.
    Done,
}
#[derive(Clone, Debug)]
pub struct Step {
    pub name: &'static str,
    pub kind: Kind,
    pub js: String,
    pub time: Duration,
    pub optional: bool,
    pub status: &'static str,
    /// The user does this one in the site's window (X's Post): it comes up when the step starts.
    pub reveal: bool,
}
pub struct Recipe {
    pub site: SharePlatform,
    pub start: String,
    pub steps: Vec<Step>,
    /// Elements clicked whenever they show up (tips, "post now?").
    pub interrupts: &'static [&'static str],
    /// The new post's address once posted, or null.
    pub address: &'static str,
    /// X: true for a Premium account, false for none, null when the page cannot tell.
    pub premium: Option<&'static str>,
}

const SHORT: Duration = Duration::from_secs(20);
const PAGE: Duration = Duration::from_secs(60);
/// Uploading a long clip on a slow line.
const UPLOAD: Duration = Duration::from_secs(15 * 60);
/// The user finishing in the site's window; then it stays theirs.
const USER: Duration = Duration::from_secs(30 * 60);

const HELPERS: &str = include_str!("helpers.js");
/// An expression as the page runs it, with the helpers (K) in scope.
pub fn wrap(js: &str) -> String { format!("(() => {{ {HELPERS} return ({js}); }})()") }

/// A sign-in page shows instead of the site. By the path only: X's page carries the caption in its address, and a tag like
/// "#challenge" must not read as a check. YouTube's sign-in is Google's.
pub const LOGIN: &str = r"!!document.querySelector('input[type=password]') || /\/login|\/i\/flow\/|\/i\/jf\/|onboarding|accounts\/login|two_step|challenge|checkpoint|recaptcha/.test(location.pathname) || location.hostname === 'accounts.google.com'";
/// A check that the user is a person shows: one 70 px tall at least (the invisible one's badge is 60), in view and not hidden.
pub const CHECK: &str = r#"[...document.querySelectorAll("iframe[src*=captcha]:not([src*='size=invisible']), iframe[src*=arkoselabs], iframe[src*=funcaptcha], #captcha-verify-container-main-page, .captcha-verify-container, [class*=captcha_verify], [id*=secsdk-captcha]")].some(e => { const r = e.getBoundingClientRect(); return r.height >= 70 && r.width > 0 && r.bottom > 0 && r.right > 0 && r.top < innerHeight && r.left < innerWidth && getComputedStyle(e).visibility !== 'hidden'; })"#;
/// The site's own page: neither.
pub fn site_page() -> String { format!("!({LOGIN}) && !({CHECK})") }

/// X shows a mark beside a Premium account's name, and a sign-up link only to the others.
const X_PREMIUM: &str = r#"(() => { const sw = document.querySelector('[data-testid=SideNav_AccountSwitcher_Button]'); if (!sw) return null; if (sw.querySelector('[data-testid=icon-verified]')) return true; return !document.querySelector('a[href="/i/premium_sign_up"]'); })()"#;
/// The dialog Studio shows once the video is out (the details already show its link before, so a link alone is not enough).
macro_rules! youtube_done { () => { r"[...document.querySelectorAll('ytcp-video-share-dialog, ytcp-dialog, tp-yt-paper-dialog, [role=dialog]')].find(x => K.visible(x) && /\b(Video|Short) (published|saved)\b/i.test(x.innerText))" } }
/// A guest's clips are listed newest first: the first link is the one going up.
macro_rules! streamable_link { () => { r"((document.body.innerText.match(/https:\/\/streamable\.com\/[a-z0-9]{4,}/i) || [])[0] || '')" } }
/// What opens a new post on Instagram: "Post" in the menu that Create opened, else Create. The search never reaches a box holding feed posts,
/// whose own "Post" buttons are for comments.
const INSTAGRAM_CREATE: &str = r"(() => { const entry = [...document.querySelectorAll('svg[aria-label]')].find(s => ['New post','Create','منشور جديد','إنشاء'].includes(s.getAttribute('aria-label'))); if (!entry) return null; const words = ['Post','منشور']; let box = entry; for (let i = 0; i < 8 && box && !box.querySelector('article'); i++, box = box.parentElement) { const span = [...box.querySelectorAll('span')].find(s => s.childElementCount === 0 && words.includes(s.textContent.trim()) && K.visible(s)); const item = span && span.closest('a,[role=link],[role=button]'); if (item && box.contains(item) && item.querySelector('svg') && !item.contains(entry)) return item; } return entry.closest('a,[role=link],[role=button]') || entry; })()";
const YOUTUBE_FILE: &str = "ytcp-uploads-file-picker input[type=file], input[type=file][name=Filedata]";

fn step(name: &'static str, kind: Kind, js: impl Into<String>, time: Duration, status: &'static str) -> Step {
    Step { name, kind, js: js.into(), time, optional: false, status, reveal: false }
}

/// The recipe of a site; `picture`: a screenshot (TikTok takes it on its Photos tab). None: not posted through a page.
pub fn recipe(site: SharePlatform, caption: &str, picture: bool) -> Option<Recipe> {
    use Kind::*;
    const OPENING: &str = "share.pub.opening";
    const UPLOADING: &str = "share.pub.uploading";
    const CAPTION: &str = "share.pub.caption";
    const STEPS: &str = "share.pub.steps";
    const POSTING: &str = "share.pub.posting";
    let r = |start: String, steps, interrupts, address, premium| Some(Recipe { site, start, steps, interrupts, address, premium });
    match site {
        // Rune fills X's composer (the caption comes with the address) and the user presses Post. Two composers exist: the dialog is ours.
        // Only X's own "Your post was sent · View" counts.
        X => r(format!("https://x.com/intent/post?text={}", rune_win::http::encode(caption)), vec![
            step("box", WaitFor, "!!document.querySelector('[role=dialog] input[data-testid=fileInput]')", PAGE, OPENING),
            step("attach", Attach, "[role=dialog] input[data-testid=fileInput]", SHORT, UPLOADING),
            Step { reveal: true, ..step("sent", Done, r#"!!document.querySelector('[data-testid=toast] a[href*="/status/"]')"#, USER, "share.pub.pressPost") },
        ], &[], r#"(document.querySelector('[data-testid=toast] a[href*="/status/"]') || {}).href || null"#, Some(X_PREMIUM)),
        TikTok => {
            let kind = if picture { "image" } else { "video" };
            r(format!("https://www.tiktok.com/tiktokstudio/upload{}", if picture { "?tab=photo" } else { "" }), vec![
                step("box", WaitFor, format!("!!document.querySelector('input[type=file][accept*={kind}]')"), PAGE, OPENING),
                step("attach", Attach, format!("input[type=file][accept*={kind}]"), SHORT, UPLOADING),
                step("editor", WaitFor, "!!document.querySelector('.public-DraftEditor-content')", PAGE, UPLOADING),
                step("caption", Replace, "document.querySelector('.public-DraftEditor-content')", SHORT, CAPTION),
                // Post can be clickable before the upload ends; "Uploaded" says it has the whole file. If that word ever changes, a minute of an enabled button does.
                step("uploaded", WaitFor, r"(() => { const b = document.querySelector('button[data-e2e=post_video_button]'); if (!K.enabled(b)) { window.__runeReady = 0; return false; } window.__runeReady = window.__runeReady || Date.now(); return /\bUploaded\b/.test(document.body.innerText) || Date.now() - window.__runeReady > 60000; })()", UPLOAD, UPLOADING),
                step("post", Click, "document.querySelector('button[data-e2e=post_video_button]')", SHORT, POSTING),
                step("sent", Done, r"location.href.includes('/tiktokstudio/content') || /Your (video|post|photos?) (has been|have been|is being) (uploaded|posted)|Manage your posts/i.test(document.body.innerText)", UPLOAD, POSTING),
            ], &[
                "K.byText(['Got it', 'حسنًا', 'حسناً'])",
                // Posting while TikTok's own checks still run asks to confirm.
                "K.byText(['Post now', 'انشر الآن'], K.dialog())",
                // "Turn on automatic content checks?": the account's setting stays as it is.
                "(() => { const d = [...document.querySelectorAll('[role=dialog]')].find(x => /automatic content checks/i.test(x.innerText)); return d && K.byText(['Cancel', 'إلغاء'], d); })()",
            ], "null", None)
        }
        Instagram => {
            const NEXT: &str = "K.byText(['Next', 'التالي'], K.dialog()) || K.headerAction(K.dialog())";
            const BOX: &str = "document.querySelector('[role=dialog] [contenteditable=true][role=textbox]')";
            r("https://www.instagram.com/".into(), vec![
                step("create", Repeat("!!document.querySelector('[role=dialog] input[type=file]')"), INSTAGRAM_CREATE, PAGE, OPENING),
                step("attach", Attach, "[role=dialog] input[type=file]", SHORT, UPLOADING),
                // The clip's own shape instead of Instagram's square.
                Step { optional: true, ..step("crop", Click, r#"(K.dialog() && K.dialog().querySelector('svg[aria-label="Select crop"]') || {closest: () => null}).closest('[role=button],button')"#, SHORT, STEPS) },
                Step { optional: true, ..step("original", Click, "K.spanButton(['Original', 'الأصلي'], K.dialog()) || K.cropOriginal(K.dialog())", Duration::from_secs(8), STEPS) },
                step("next1", Click, NEXT, SHORT, STEPS),
                step("edit", WaitFor, r#"!K.dialog() || !K.dialog().querySelector('svg[aria-label="Select crop"]')"#, SHORT, STEPS),
                step("next2", Click, NEXT, SHORT, STEPS),
                step("captionBox", WaitFor, format!("!!{BOX}"), SHORT, CAPTION),
                step("caption", Type, BOX, SHORT, CAPTION),
                step("share", Click, "K.byText(['Share', 'مشاركة'], K.dialog()) || K.headerAction(K.dialog())", SHORT, POSTING),
                step("sent", Done, r#"/has been shared|Reel shared|Post shared|تمت مشاركة|تمت المشاركة/.test((K.dialog() || document.body).innerText) || !!document.querySelector('img[alt="Animated checkmark"]')"#, UPLOAD, POSTING),
            ], &[], "null", None)
        }
        // No account: the page shows the link at once while it uploads; the upload stops if the page goes.
        Streamable => r("https://streamable.com/".into(), vec![
            step("page", WaitFor, concat!("!!document.querySelector('input[type=file]') && ((window.__kBefore = ", streamable_link!(), "), true)"), PAGE, OPENING),
            step("file", Attach, "input[type=file]", SHORT, UPLOADING),
            step("uploaded", Done, concat!("(() => { const link = ", streamable_link!(), "; return !!link && link !== window.__kBefore && !document.body.innerText.includes('Uploading...'); })()"), UPLOAD, UPLOADING),
        ], &[], streamable_link!(), None),
        // Studio's upload: Rune gives it the file and the title; the user says who it is for, who sees it, and presses Publish.
        YouTube => r("https://www.youtube.com/upload".into(), vec![
            step("box", WaitFor, format!("!!document.querySelector('{YOUTUBE_FILE}')"), PAGE, OPENING),
            step("attach", Attach, YOUTUBE_FILE, SHORT, UPLOADING),
            step("titleBox", WaitFor, "!!document.querySelector('#title-textarea #textbox')", PAGE, UPLOADING),
            step("title", Replace, "document.querySelector('#title-textarea #textbox')", SHORT, CAPTION),
            Step { reveal: true, ..step("published", Done, concat!("!!(", youtube_done!(), ")"), USER, "share.pub.pressPublish") },
        ], &[], concat!("(() => { const d = ", youtube_done!(), r"; const a = d && [...d.querySelectorAll('a[href]')].find(a => /^https:\/\/(youtu\.be\/|(www\.)?youtube\.com\/(shorts\/|watch\?v=))/.test(a.href)); return a ? a.href : null; })()"), None),
        Copy | All => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State { Running, NeedsLogin, NeedsCheck, Posted, NeedsUser }

/// Where a post stands: the step, its time, and the pauses for a sign-in or a check.
pub struct Flow { steps: Vec<Step>, no_caption: bool, at: usize, since: Option<Duration>, restart: bool, pub state: State, pub failed: Option<&'static str> }

impl Flow {
    pub fn new(steps: Vec<Step>, caption: &str) -> Flow {
        let mut f = Flow { steps, no_caption: caption.is_empty(), at: 0, since: None, restart: false, state: State::Running, failed: None };
        f.skip();
        f
    }
    pub fn current(&self) -> Option<&Step> { self.steps.get(self.at) }
    pub fn status(&self) -> &'static str {
        match self.state {
            State::NeedsLogin => "share.pub.login",
            State::NeedsCheck => "share.pub.check",
            State::NeedsUser => "share.pub.manual",
            State::Posted => "share.pub.posted",
            State::Running => self.current().map_or("share.pub.opening", |s| s.status),
        }
    }
    /// Only the user can get past it, in the window.
    pub fn needs_window(&self) -> bool { matches!(self.state, State::NeedsLogin | State::NeedsCheck) }
    /// The page shows (or no longer shows) a sign-in; after it everything starts again.
    pub fn login_seen(&mut self, showing: bool) {
        match (showing, self.state) {
            (true, State::Running) => self.state = State::NeedsLogin,
            (false, State::NeedsLogin) => {
                (self.state, self.at, self.since, self.restart) = (State::Running, 0, None, true);
                self.skip();
            }
            _ => {}
        }
    }
    /// ...or a check that the user is a person: the step's clock stops, and nothing starts again (an upload going on is kept).
    pub fn check_seen(&mut self, showing: bool) {
        match (showing, self.state) {
            (true, State::Running) => self.state = State::NeedsCheck,
            (false, State::NeedsCheck) => (self.state, self.since) = (State::Running, None),
            _ => {}
        }
    }
    /// True once after a sign-in: the start page is to be loaded again.
    pub fn take_restart(&mut self) -> bool { std::mem::take(&mut self.restart) }
    /// What trying the current step gave.
    pub fn tried(&mut self, worked: bool, now: Duration) {
        if self.state != State::Running { return; }
        let Some(step) = self.current() else { return };
        let (time, optional, name) = (step.time, step.optional, step.name);
        let since = *self.since.get_or_insert(now);
        if worked { return self.advance(); }
        if now.saturating_sub(since) < time { return; }
        if optional { self.advance() } else { (self.failed, self.state) = (Some(name), State::NeedsUser) }
    }
    fn advance(&mut self) {
        if self.current().is_some_and(|s| s.kind == Kind::Done) { self.state = State::Posted; return; }
        self.at += 1;
        self.since = None;
        self.skip();
        if self.current().is_none() { self.state = State::Posted; }
    }
    fn skip(&mut self) { while self.no_caption && self.current().is_some_and(|s| matches!(s.kind, Kind::Type | Kind::Replace)) { self.at += 1; } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(n: u64) -> Duration { Duration::from_secs(n) }
    fn steps(v: &[(&'static str, Kind, u64)]) -> Vec<Step> { v.iter().map(|&(n, k, t)| step(n, k, "x", s(t), "share.pub.steps")).collect() }

    #[test]
    fn steps_in_order_then_posted() {
        let mut f = Flow::new(steps(&[("box", Kind::WaitFor, 30), ("post", Kind::Click, 30), ("sent", Kind::Done, 30)]), "hi");
        f.tried(false, s(1));
        assert_eq!(f.current().unwrap().name, "box");
        for t in 2..5 { f.tried(true, s(t)); }
        assert_eq!(f.state, State::Posted);
    }
    #[test]
    fn a_step_that_never_happens_goes_to_the_user() {
        let mut v = steps(&[("crop", Kind::Click, 10), ("post", Kind::Click, 10)]);
        v[0].optional = true;
        let mut f = Flow::new(v, "hi");
        f.tried(false, s(0));
        f.tried(false, s(11));
        assert_eq!(f.current().unwrap().name, "post");
        f.tried(false, s(12));
        assert_eq!(f.state, State::Running);
        f.tried(false, s(23));
        assert_eq!((f.state, f.failed), (State::NeedsUser, Some("post")));
    }
    #[test]
    fn a_sign_in_starts_over_and_a_check_goes_on() {
        let mut f = Flow::new(steps(&[("box", Kind::WaitFor, 10), ("up", Kind::WaitFor, 900)]), "hi");
        f.tried(true, s(1));
        f.login_seen(true);
        f.check_seen(true);
        assert_eq!((f.state, f.status()), (State::NeedsLogin, "share.pub.login"));
        f.tried(false, s(300));
        f.login_seen(false);
        assert!(f.take_restart() && !f.take_restart());
        assert_eq!(f.current().unwrap().name, "box");
        f.tried(true, s(301));
        f.check_seen(true);
        f.tried(false, s(3000));
        f.login_seen(false);
        assert_eq!(f.state, State::NeedsCheck);
        f.check_seen(false);
        assert!(!f.take_restart() && f.current().unwrap().name == "up");
        f.tried(false, s(3001));
        f.tried(false, s(3800));
        assert_eq!(f.state, State::Running);
        f.tried(false, s(3902));
        assert_eq!(f.state, State::NeedsUser);
    }
    #[test]
    fn no_caption_nothing_to_type() {
        assert_eq!(Flow::new(steps(&[("caption", Kind::Type, 10), ("post", Kind::Click, 10)]), "").current().unwrap().name, "post");
    }
    #[test]
    fn each_sites_recipe() {
        let x = recipe(X, "#EldenRing #gaming", false).unwrap();
        assert_eq!(x.start, "https://x.com/intent/post?text=%23EldenRing%20%23gaming");
        assert!(!x.steps.iter().any(|s| s.kind == Kind::Click), "Rune never presses X's Post");
        for site in [X, TikTok, Instagram, YouTube, Streamable] {
            for picture in [false, true] {
                let r = recipe(site, "x", picture).unwrap();
                assert_eq!(r.steps.last().unwrap().kind, Kind::Done);
                assert_eq!(r.steps.iter().filter(|s| s.kind == Kind::Attach).count(), 1);
                assert_eq!(r.steps.iter().any(|s| s.reveal), matches!(site, X | YouTube), "the user presses Post on X and Publish on YouTube");
                assert!(super::super::accounts::post_address(site, &r.start).is_some());
            }
        }
        assert!(recipe(TikTok, "x", true).unwrap().start.ends_with("?tab=photo"));
        assert!(recipe(Copy, "x", false).is_none() && recipe(All, "x", false).is_none());
    }
}
