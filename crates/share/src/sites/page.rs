//! A window with a site's page in it, driven from its own thread: loading, asking, clicking and typing as a person does, and the
//! limits every page of ours has.
use super::accounts::{self, Cookie, SignedIn};
use super::com::{self, CookieItem, Core, Environment, NewWindowArgs};
use super::recipe;
use super::title as window_title;
use super::window::{Stopped, Win};
use rune_core::settings::SharePlatform;
use rune_core::text;
use rune_win::http::Cancel;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::Duration;
use windows::core::Result;

/// The one sign-in profile, on this PC only.
pub fn profile() -> PathBuf { rune_core::paths::local().join("WebView") }

const ANSWER: Duration = Duration::from_secs(20);

pub struct Page { pub win: Rc<Win>, pub core: Core, pub cancel: Cancel, pub site: Option<SharePlatform>, _wake: rune_win::http::OnCancel }

/// What stopped the browser from opening.
pub enum Failed { Stopped, Error(String) }
impl From<Stopped> for Failed { fn from(_: Stopped) -> Failed { Failed::Stopped } }

/// Waits for a result a callback puts in its cell.
fn settle<T>(win: &Win, cancel: &Cancel, time: Duration, cell: &RefCell<Option<T>>) -> std::result::Result<Option<T>, Stopped> {
    win.wait(cancel, time, || cell.borrow().is_some())?;
    Ok(cell.borrow_mut().take())
}
fn slot<T: 'static>() -> (Rc<RefCell<Option<T>>>, impl FnMut(T) + 'static) {
    let cell = Rc::new(RefCell::new(None));
    let c = cell.clone();
    (cell, move |v| *c.borrow_mut() = Some(v))
}

impl Page {
    /// Starts the browser in `win`, locked; `shown`: the page is there to be seen (off screen counts), not only its cookies.
    pub fn open(win: Rc<Win>, site: Option<SharePlatform>, cancel: &Cancel, shown: bool) -> std::result::Result<Page, Failed> {
        let wake = win.wakes(cancel);
        let mut last = String::new();
        // Its profile can be held a moment by a browser that is just closing.
        for _ in 0..3 {
            let (env, done) = slot();
            if let Err(e) = com::create_environment(&profile(), done) { return Err(Failed::Error(e.to_string())); }
            let env = match settle(&win, cancel, ANSWER, &env)? { Some(Ok(e)) => e, Some(Err(e)) => { last = e.to_string(); win.wait(cancel, Duration::from_millis(700), || false)?; continue } None => { last = "no answer".into(); continue } };
            let (made, done) = slot();
            if let Err(e) = env.controller(win.hwnd, done) { last = e.to_string(); continue; }
            let k = match settle(&win, cancel, ANSWER, &made)? { Some(Ok(k)) => k, Some(Err(e)) => { last = e.to_string(); win.wait(cancel, Duration::from_millis(700), || false)?; continue } None => { last = "no answer".into(); continue } };
            let core = k.core().map_err(|e| Failed::Error(e.to_string()))?;
            if let Err(e) = furnish(&core, &win, site) { k.close(); return Err(Failed::Error(format!("the browser is too old: {e}"))); }
            k.visible(shown);
            *win.controller.borrow_mut() = Some(k);
            win.layout();
            // Led off the site (a link in its feed), the title says whose page it is now: a password is typed only where the user sees that.
            if let Some(s) = site {
                let (w, own) = (Rc::downgrade(&win), window_title(s));
                let _ = core.on_source_changed(move || if let Some(w) = w.upgrade() && let Some(c) = page_of(&w) {
                    w.title(&accounts::https_parts(&c.source()).filter(|(h, _)| !accounts::owns(s, h)).map_or(own.clone(), |(h, _)| format!("{} – {h}", text::t("app"))));
                });
            }
            return Ok(Page { win, core, cancel: cancel.clone(), site, _wake: wake });
        }
        Err(Failed::Error(last))
    }

    pub fn wait(&self, time: Duration) -> std::result::Result<(), Stopped> { self.win.wait(&self.cancel, time, || false).map(|_| ()) }

    /// Loads the address; goes on after half a minute even when it still loads.
    pub fn load(&self, url: &str) -> std::result::Result<(), Stopped> {
        let done = Rc::new(Cell::new(false));
        let d = done.clone();
        // One small listener stays for each load; a post has two at most.
        let _ = self.core.on_navigated(move || d.set(true));
        if self.core.navigate(url).is_err() { return Ok(()); }
        self.win.wait(&self.cancel, Duration::from_secs(30), || done.get()).map(|_| ())
    }
    /// An expression's value, with the helpers in scope; null while the page is between loads.
    pub fn eval(&self, js: &str) -> std::result::Result<Value, Stopped> {
        let (cell, mut done) = slot();
        if self.core.execute(&recipe::wrap(js), move |r| done(r.ok())).is_err() { return Ok(Value::Null); }
        let v = settle(&self.win, &self.cancel, ANSWER, &cell)?;
        Ok(v.flatten().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null))
    }
    pub fn is(&self, js: &str) -> std::result::Result<bool, Stopped> { Ok(self.eval(js)? == Value::Bool(true)) }
    /// A DevTools protocol call; None when it failed.
    pub fn protocol(&self, method: &str, args: Value) -> std::result::Result<Option<Value>, Stopped> {
        let (cell, mut done) = slot();
        if self.core.protocol(method, &args.to_string(), move |r| done(r.ok())).is_err() { return Ok(None); }
        Ok(settle(&self.win, &self.cancel, ANSWER, &cell)?.flatten().and_then(|s| serde_json::from_str(&s).ok()))
    }

    /// Clicks an element with the mouse, on its middle; one that is covered there gets the click from a script. False: missing or disabled.
    pub fn click(&self, element: &str) -> std::result::Result<bool, Stopped> {
        let at = self.eval(&format!("(() => {{ const el = {element}; if (!el || !K.enabled(el)) return null; el.scrollIntoView({{ block: 'center', inline: 'center' }}); \
            const r = el.getBoundingClientRect(), x = r.x + r.width / 2, y = r.y + r.height / 2, hit = document.elementFromPoint(x, y); \
            if (!hit || (hit !== el && !el.contains(hit))) {{ K.fire(el); return 'fired'; }} return {{ x, y }}; }})()"))?;
        if at == "fired" { return Ok(true); }
        let (Some(x), Some(y)) = (at["x"].as_f64(), at["y"].as_f64()) else { return Ok(false) };
        for (kind, button, buttons) in [("mouseMoved", "none", 0), ("mousePressed", "left", 1), ("mouseReleased", "left", 0)] {
            let args = json!({ "type": kind, "x": x, "y": y, "button": button, "buttons": buttons, "clickCount": (kind != "mouseMoved") as u8 });
            if self.protocol("Input.dispatchMouseEvent", args)?.is_none() { return Ok(false); }
        }
        Ok(true)
    }
    /// An https page of the site itself.
    fn on_site(&self) -> bool { self.site.is_some_and(|s| accounts::post_address(s, &self.core.source()).is_some()) }
    /// Gives the site's upload box the file: only on an https page of the site itself, never one it went on to with a box of the same shape.
    pub fn attach(&self, selector: &str, file: &str) -> std::result::Result<bool, Stopped> {
        if !self.on_site() { return Ok(false); }
        let Some(doc) = self.protocol("DOM.getDocument", json!({ "depth": 0 }))? else { return Ok(false) };
        let Some(found) = self.protocol("DOM.querySelector", json!({ "nodeId": doc["root"]["nodeId"], "selector": selector }))? else { return Ok(false) };
        match found["nodeId"].as_i64() {
            Some(n) if n != 0 => Ok(self.protocol("DOM.setFileInputFiles", json!({ "files": [file], "nodeId": n }))?.is_some()),
            _ => Ok(false),
        }
    }
    /// Types into an element as a keyboard does (the sites' editors ignore text set by a script), then leaves it: Instagram keeps the
    /// caption only when its box loses the focus.
    pub fn write(&self, element: &str, words: &str, replace: bool) -> std::result::Result<bool, Stopped> {
        if !self.on_site() { return Ok(false); }
        let all = if replace { "document.execCommand('selectAll');" } else { "" };
        if !self.is(&format!("(() => {{ const e = {element}; if (!e) return false; e.scrollIntoView({{ block: 'center' }}); e.focus(); {all} return true; }})()"))? { return Ok(false); }
        let typed = self.protocol("Input.insertText", json!({ "text": words }))?.is_some();
        self.eval(&format!("(() => {{ const e = {element}; if (e) e.blur(); return true; }})()"))?;
        Ok(typed)
    }

    pub fn cookies(&self) -> std::result::Result<Vec<(Cookie, CookieItem)>, Stopped> {
        let (cell, done) = slot();
        if self.core.cookies().and_then(|c| c.all(done)).is_err() { return Ok(vec![]); }
        Ok(settle(&self.win, &self.cancel, ANSWER, &cell)?.unwrap_or_default())
    }
    pub fn signed_in(&self) -> std::result::Result<SignedIn, Stopped> { Ok(SignedIn::of(&self.cookies()?.into_iter().map(|c| c.0).collect::<Vec<_>>())) }
    /// Deletes the cookies whose domain `goes`, and what the origins' pages stored.
    pub fn forget(&self, goes: impl Fn(&str) -> bool, origins: &[&str]) -> std::result::Result<(), Stopped> {
        let all = self.cookies()?;
        if let Ok(jar) = self.core.cookies() { for (c, item) in &all { if goes(&c.domain) { jar.delete(item); } } }
        for o in origins { self.protocol("Storage.clearDataForOrigin", json!({ "origin": o, "storageTypes": "all" }))?; }
        Ok(())
    }
    /// Once a site is signed in, the service used for it ("Continue with Google") is forgotten.
    pub fn forget_services(&self) -> std::result::Result<(), Stopped> {
        let on = self.signed_in()?;
        self.forget(|d| accounts::forgets(d, on), &accounts::SERVICE_ORIGINS)
    }
    pub fn clear_caches(&self) -> std::result::Result<(), Stopped> {
        let (cell, mut done) = slot();
        if self.core.clear_caches(move || done(())).is_ok() { settle(&self.win, &self.cancel, ANSWER, &cell)?; }
        Ok(())
    }
}

/// What every page of ours gets, popups too: the limits, popups in windows of ours, and Rune's hint when Google refuses the sign-in.
fn furnish(core: &Core, win: &Rc<Win>, site: Option<SharePlatform>) -> Result<()> {
    core.lock()?;
    let env = core.environment()?;
    let owner = Rc::downgrade(win);
    core.on_new_window(move |a| if let Some(o) = owner.upgrade() { popup(&o, &env, a, site) } else { a.answer(None) })?;
    let w = Rc::downgrade(win);
    core.on_failed(move |a| if a.fatal() && let Some(w) = w.upgrade() { w.broken.set(true); w.close(); })?;
    let w = Rc::downgrade(win);
    core.on_navigated(move || watch_google(&w, site))
}
fn page_of(w: &Win) -> Option<Core> { w.controller.borrow().as_ref()?.core().ok() }

fn watch_google(w: &Weak<Win>, site: Option<SharePlatform>) {
    let Some(core) = w.upgrade().and_then(|w| page_of(&w)) else { return };
    let url = core.source();
    if !accounts::is_google_sign_in(&url) { return; }
    let w = w.clone();
    let _ = core.execute("document.body ? document.body.innerText.slice(0, 4000) : ''", move |r| {
        let words = r.ok().and_then(|s| serde_json::from_str::<String>(&s).ok()).unwrap_or_default();
        if accounts::google_refused(&url, &words) && let Some(w) = w.upgrade() {
            // YouTube has no other way in than Google: posting there from the user's own browser, with the file dragged in.
            w.say(if site == Some(SharePlatform::YouTube) { "share.site.googleBlockedYouTube" } else { "share.site.googleBlocked" });
        }
    });
}

fn popup(owner: &Rc<Win>, env: &Environment, args: NewWindowArgs, site: Option<SharePlatform>) {
    let asked = args.size().map_or((520, 680), |(w, h)| (w.clamp(420, 1000) as i32, h.clamp(520, 900) as i32));
    let (Ok(wait), Ok(win)) = (args.defer(), Win::new(&text::t("app"), asked, Some(owner))) else { return args.answer(None) };
    if owner.on_screen() { win.reveal(); }
    let (w, a, d) = (win.clone(), args.clone(), wait.clone());
    let made = env.controller(win.hwnd, move |k| {
        let core = k.as_ref().ok().and_then(|k| k.core().ok()).filter(|c| !w.closed() && furnish(c, &w, site).is_ok());
        match (k, &core) {
            (Ok(k), Some(c)) => {
                let (weak, gone) = (Rc::downgrade(&w), Rc::downgrade(&w));
                // The title is the page's real address: a sign-in is typed only where the user sees whose page it is.
                let _ = c.on_source_changed(move || if let Some(w) = weak.upgrade() && let Some(c) = page_of(&w) {
                    let url = c.source();
                    w.title(&accounts::https_parts(&url).map_or(text::t("app"), |(host, _)| format!("{} – {host}", text::t("app"))));
                });
                let _ = c.on_close(move || if let Some(w) = gone.upgrade() { w.close() });
                k.visible(true);
                *w.controller.borrow_mut() = Some(k);
                w.layout();
            }
            // No popup at all rather than one without its limits.
            (k, _) => { if let Ok(k) = k { k.close(); } w.close(); }
        }
        a.answer(core.as_ref());
        d.complete();
    });
    if made.is_err() { win.close(); args.answer(None); wait.complete(); }
}
