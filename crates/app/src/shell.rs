//! The window's frame: the bar on top, the settings' list, the pages, and what lies over them (player, picture viewer, editor, sharing, welcome).
//! `Ctx` is all a page gets besides `Ui`.
use crate::clips::Clips;
use crate::engine_link::EngineLink;
use crate::{pages, share};
use rune_core::settings::Settings;
use rune_core::text::{self, t};
use rune_core::{info, paths, warn};
use rune_uikit::*;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{SIZE_MINIMIZED, WM_SIZE};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageId { Status, Library, Capture, Quality, Audio, Gaming, Hotkeys, SmartSave, Accounts, General, About }
/// Every page: its id on the command line, its icon, its name's key.
pub const PAGES: [(PageId, &str, &str, &str); 11] = [
    (PageId::Status, "status", "gauge", "nav.home"), (PageId::Library, "library", "film-strip", "nav.clips"), (PageId::Capture, "capture", "monitor-play", "nav.capture"),
    (PageId::Quality, "quality", "hd", "nav.quality"), (PageId::Audio, "audio", "speaker-high", "nav.audio"), (PageId::Gaming, "gaming", "game-controller", "nav.looks"),
    (PageId::Hotkeys, "hotkeys", "keyboard", "nav.hotkeys"), (PageId::SmartSave, "smart-save", "microphone", "nav.voice"), (PageId::Accounts, "accounts", "user-circle", "nav.connections"),
    (PageId::General, "general", "gear-six", "nav.general"), (PageId::About, "about", "info", "nav.about"),
];
/// The settings, in their list's order.
const SETTINGS: [PageId; 9] = [PageId::Quality, PageId::Capture, PageId::Audio, PageId::Hotkeys, PageId::SmartSave, PageId::Gaming, PageId::Accounts, PageId::General, PageId::About];
/// How high the bar on top is.
pub const TOP: f32 = 64.0;
impl PageId {
    pub fn parse(s: &str) -> Option<PageId> { PAGES.iter().find(|p| p.1.eq_ignore_ascii_case(s)).map(|p| p.0) }
    pub fn name(self) -> String { t(PAGES[self as usize].3) }
}

/// One page. It is made when the window opens and lives as long as it; it is written only while it shows.
pub trait Page {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx);
    fn opened(&mut self, _ctx: &mut Ctx) {}
    fn closed(&mut self, _ctx: &mut Ctx) {}
    /// It lies under the bar on top and is dark there, whatever the theme.
    fn dark(&self) -> bool { false }
}
/// Something over the pages.
pub trait Overlay {
    /// One frame of it; false: it is closed and dropped. `ctx.front` is false while another lies over it.
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool;
    /// It fills the window (the page under it is not written then); false: a dialog.
    fn covers(&self) -> bool { true }
    /// The window is asked to close; false keeps it, and the next frames ask the user.
    fn closing(&mut self, _ui: &mut Ui, _ctx: &mut Ctx) -> bool { true }
    /// The window was minimised: nothing goes on (a player pauses).
    fn hidden(&mut self) {}
}

/// What the program was started with, or another start of it handed over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args { pub page: Option<PageId>, pub edit: Option<PathBuf>, pub share: Vec<PathBuf>, pub play: Option<PathBuf>, /** Record the desktop too, not only while a game runs. */ pub desktop_too: bool }
impl Args {
    pub fn parse(args: &[String]) -> Args {
        let mut a = Args::default();
        let mut i = args.iter().peekable();
        while let Some(arg) = i.next() {
            let mut next = || i.next_if(|n| !n.starts_with("--")).cloned();
            match arg.as_str() {
                "--page" => a.page = next().and_then(|p| PageId::parse(&p)),
                "--edit" => a.edit = next().map(PathBuf::from),
                "--share" => while let Some(f) = next() { a.share.push(f.into()); },
                "--desktop-too" => a.desktop_too = true,
                "--play" => a.play = next().map(PathBuf::from),
                // A file opened with Rune.
                f if !f.starts_with("--") && rune_core::library::kind_of(Path::new(f)).is_some() => a.play = Some(f.into()),
                _ => {}
            }
        }
        a
    }
}

enum Ask { Go(PageId), Play(PathBuf), Edit(PathBuf), Share(Vec<PathBuf>), Over(Box<dyn Overlay>) }

pub struct Ctx {
    /// Changed in place; call `saved()` after a change.
    pub settings: Settings,
    pub engine: EngineLink,
    /// The clips folder's content, kept up to date while something shows it.
    pub clips: Clips,
    pub waker: Waker,
    /// The window opened for the first time on this PC.
    pub first_run: bool,
    /// False: something else lies over what is written now (keys are not for it).
    pub front: bool,
    /// See `demo()`.
    #[cfg(debug_assertions)]
    demo: bool,
    asks: Vec<Ask>,
    dirty: bool,
    save_at: Option<f64>,
    first_frame: bool,
    /// How far the way in is, while it shows (`entrance`).
    entering: Option<f32>,
    bag: HashMap<TypeId, Box<dyn Any>>,
}
impl Ctx {
    pub fn new(settings: Settings, first_run: bool, waker: Waker, demo: bool) -> Ctx {
        Ctx { engine: EngineLink::new(waker.clone(), demo), clips: Clips::new(waker.clone(), demo), settings, waker, first_run, front: true, #[cfg(debug_assertions)] demo, asks: vec![], dirty: false, save_at: None, first_frame: !demo, entering: None, bag: HashMap::new() }
    }
    /// Made-up data for a picture of the page: no engine, no files, no threads. Never so in a release: the compiler leaves all of it out.
    pub fn demo(&self) -> bool { #[cfg(debug_assertions)] { self.demo } #[cfg(not(debug_assertions))] { false } }
    /// The settings were changed: they are written, and the engine told, once nothing changed for 300 ms.
    pub fn saved(&mut self) { self.dirty = true; self.save_at = None; }
    /// Volumes and mutes while a slider moves; nothing is written.
    pub fn live(&mut self, rows: Vec<rune_core::ipc::LiveRow>) { self.engine.send(rune_core::ipc::Request::Live { rows }); }
    /// How far a piece of a page that comes at this second of the way in is there; 1 at any other time.
    pub fn there(&self, at: f32) -> f32 { crate::entrance::there(self.entering, at) }
    pub fn entering(&self) -> Option<f32> { self.entering }
    pub fn go(&mut self, page: PageId) { self.asks.push(Ask::Go(page)); }
    /// A clip in the player, a screenshot in the picture viewer.
    pub fn open_player(&mut self, path: impl Into<PathBuf>) { self.asks.push(Ask::Play(path.into())); }
    pub fn open_editor(&mut self, path: impl Into<PathBuf>) { self.asks.push(Ask::Edit(path.into())); }
    pub fn open_share(&mut self, paths: Vec<PathBuf>) { if !paths.is_empty() { self.asks.push(Ask::Share(paths)); } }
    /// Anything else over the pages.
    pub fn open(&mut self, o: Box<dyn Overlay>) { self.asks.push(Ask::Over(o)); }
    /// Something of the program's own kept between pages (one of each type): take it, use it, `put` it back.
    pub fn take<T: Default + 'static>(&mut self) -> T { self.bag.remove(&TypeId::of::<T>()).and_then(|b| b.downcast().ok()).map(|b| *b).unwrap_or_default() }
    pub fn put<T: 'static>(&mut self, v: T) { self.bag.insert(TypeId::of::<T>(), Box::new(v)); }

    /// Writes what waits now.
    fn flush(&mut self) {
        self.save_at = None;
        if !std::mem::take(&mut self.dirty) || self.demo() { return; }
        self.settings.normalize();
        self.engine.save(&self.settings);
    }
    fn quiet(&mut self, ui: &mut Ui) {
        if !self.dirty { return; }
        let at = *self.save_at.get_or_insert(ui.time() + 0.3);
        let left = at - ui.time();
        if left <= 0.0 { self.flush(); } else { ui.repaint_after((left * 1000.0) as u32 + 5); }
    }
}

/// Work on a thread of its own whose result a page takes when it is there.
pub struct Task<T>(Option<Arc<Mutex<Option<T>>>>);
impl<T> Default for Task<T> { fn default() -> Self { Task(None) } }
impl<T: Send + 'static> Task<T> {
    pub fn run(waker: &Waker, f: impl FnOnce() -> T + Send + 'static) -> Task<T> {
        let slot = Arc::new(Mutex::new(None));
        let (s, w) = (slot.clone(), waker.clone());
        let work = move || {
            rune_win::com(true);
            let v = f();
            *s.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
            drop(s);
            w.wake();
        };
        let started = std::thread::Builder::new().name("task".into()).spawn(work).is_ok();
        Task(started.then_some(slot))
    }
    pub fn busy(&self) -> bool { self.0.is_some() }
    /// The result, once. A thread that failed gives nothing and is not busy any more.
    pub fn take(&mut self) -> Option<T> {
        let slot = self.0.as_ref()?;
        let gone = Arc::strong_count(slot) == 1;
        let v = slot.lock().unwrap_or_else(|e| e.into_inner()).take();
        if v.is_some() || gone { self.0 = None; }
        v
    }
}

/// The room of the window's own buttons, at the end of the bar on top (or of a player's).
pub const CAPTION: f32 = 146.0;
/// The usual settings page: its name, then groups of rows, in a column that scrolls. The quality page's sentence is its name.
pub fn page_body(ui: &mut Ui, page: PageId, f: impl FnOnce(&mut Ui)) {
    ui.scroll_id(Id::new(("page", page)), lay().grow().align(Align::Center).pads(4.0, 10.0, 12.0, 64.0), |ui| ui.col(lay().wide().max_w(900.0).gap(24.0), |ui| {
        if page != PageId::Quality { ui.text(Text::new(page.name()).size(28.0).bold()); }
        f(ui)
    }));
}
/// "34 MB", "1.2 GB".
pub fn size_words(bytes: u64) -> String {
    const GB: f64 = (1u64 << 30) as f64;
    if bytes as f64 >= GB { format!("{:.1} {}", bytes as f64 / GB, t("unit.gb")) } else if bytes >= 1 << 20 { format!("{} {}", bytes >> 20, t("unit.mb")) } else { format!("{} {}", bytes.div_ceil(1024), t("unit.kb")) }
}

pub struct Shell { pub ctx: Ctx, pub entrance: Option<crate::entrance::Entrance>, pages: Vec<Box<dyn Page>>, page: PageId, overlays: Vec<Box<dyn Overlay>>, /** The settings page shown last. */ set: PageId, look: rune_core::settings::Appearance, started: bool }

impl Shell {
    pub fn new(ui: &mut Ui, ctx: Ctx, args: Args, page: PageId) -> Shell {
        let look = ctx.settings.appearance.clone();
        ui.theme = Theme::from(&look);
        // Asked for a clip or a page, the window goes straight there.
        let plain = args.play.is_none() && args.edit.is_none() && args.share.is_empty() && args.page.is_none();
        let entrance = (plain && !ctx.demo() && !ctx.first_run).then(crate::entrance::Entrance::new).flatten();
        let mut s = Shell { ctx, entrance, pages: PAGES.iter().map(|p| pages::make(p.0)).collect(), page, overlays: vec![], set: if SETTINGS.contains(&page) { page } else { PageId::Quality }, look, started: false };
        if s.ctx.first_run { s.overlays.push(crate::welcome::open()); }
        // The page is the one it was made with: going there would shut the welcome.
        share::greet(&mut s.ctx);
        s.told(Args { page: None, ..args });
        s
    }
    /// Does what a command line asks.
    pub fn told(&mut self, a: Args) {
        if a.desktop_too { self.ctx.settings.general.only_when_gaming = false; self.ctx.saved(); self.ctx.go(PageId::Capture); }
        if let Some(p) = a.page { self.ctx.go(p); }
        if let Some(f) = a.play { self.ctx.open_player(f); }
        if !a.share.is_empty() { self.ctx.open_share(a.share); }
        if let Some(f) = a.edit { self.ctx.open_editor(f); }
    }

    fn go(&mut self, to: PageId) {
        if self.started && to == self.page { return; }
        if self.started { self.pages[self.page as usize].closed(&mut self.ctx); }
        self.started = true;
        self.page = to;
        if SETTINGS.contains(&to) { self.set = to; }
        self.pages[to as usize].opened(&mut self.ctx);
    }
    fn answer_asks(&mut self, ui: &mut Ui) {
        while !self.ctx.asks.is_empty() {
            for a in std::mem::take(&mut self.ctx.asks) {
                match a {
                    Ask::Go(p) => { self.overlays.retain(|o| !o.covers()); self.go(p); }
                    Ask::Play(f) => {
                        let o = if rune_core::library::kind_of(&f) == Some(rune_core::library::Kind::Picture) { crate::picture::open(f) } else { crate::player::open(f) };
                        self.overlays.push(o);
                    }
                    Ask::Edit(f) => match crate::editor::open(f, &self.ctx) { Some(o) => self.overlays.push(o), None => ui.toast(Toast::bad(t("error.generic"))) },
                    Ask::Share(files) => { let o = share::open(files, &mut self.ctx); self.overlays.push(o); }
                    Ask::Over(o) => self.overlays.push(o),
                }
            }
        }
    }
    fn look(&mut self, ui: &mut Ui) {
        if self.ctx.settings.appearance != self.look { self.look = self.ctx.settings.appearance.clone(); ui.theme = Theme::from(&self.look); ui.repaint(); }
        if self.ctx.settings.general.language != text::language() { text::set_language(&self.ctx.settings.general.language); ui.language_changed(); }
    }
    fn keys(&mut self, ui: &mut Ui) {
        for (n, p) in PAGES.iter().enumerate().take(9) { if ui.take_key(b'1' as u16 + n as u16, Mods::CTRL) { self.go(p.0); } }
        let by = ui.take_key(vk::TAB, Mods::CTRL) as i32 - ui.take_key(vk::TAB, Mods::CTRL_SHIFT) as i32;
        if by != 0 { self.go(PAGES[(self.page as i32 + by).rem_euclid(PAGES.len() as i32) as usize].0); }
        if ui.take_key(b'W' as u16, Mods::CTRL) { ui.command(Cmd::Close); }
    }

    /// The bar on top: the mark, the four places, what is being sent or offered, the window's buttons. It moves the window.
    fn top_bar(&mut self, ui: &mut Ui, narrow: bool) {
        let full = ui.window().fullscreen;
        ui.row(lay().h(TOP).wide().gap(if narrow { 14.0 } else { 34.0 }).pads(if narrow { 18.0 } else { 28.0 }, 0.0, if full { 12.0 } else { CAPTION }, 0.0).drag_window(), |ui| {
            let r = ui.sensed_row(lay().fit(), Sense::CLICK, |ui, _| { ui.wordmark(if narrow { 26.0 } else { 30.0 }); });
            if r.clicked { self.go(PageId::Status); }
            let set = self.set;
            let mut edit = false;
            ui.row(lay().fit().gap(if narrow { 0.0 } else { 6.0 }), |ui| {
                for (name, to) in [("nav.home", Some(PageId::Status)), ("nav.clips", Some(PageId::Library)), ("nav.editor", None), ("nav.settings", Some(set))] {
                    let on = to == Some(self.page);
                    let r = ui.key(name, |ui| self.tab(ui, &t(name), on, narrow));
                    if r.clicked { match to { Some(p) => self.go(p), None => edit = true } }
                }
            });
            if edit { self.edit_newest(ui); }
            ui.spacer();
            ui.row(lay().fit().gap(4.0), |ui| share::foot(ui, &mut self.ctx, narrow));
        });
    }
    fn tab(&self, ui: &mut Ui, words: &str, on: bool, narrow: bool) -> Response {
        let r = ui.sensed_row(lay().fit().h(40.0).radius(12.0).pad_xy(if narrow { 8.0 } else { 11.0 }, 0.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered || on);
            let k = ui.anim(r.id.with("on"), on as u8 as f32, 180.0);
            let (ink, line) = (ui.theme.text2.mix(ui.theme.text, h), ui.theme.accent);
            ui.text(Text::new(words).size(if narrow { 13.5 } else { 15.0 }).medium().color(ink));
            // The mark under the place that shows.
            if k > 0.0 { ui.canvas(lay().size(20.0, 3.0).float(Align::Center, Align::End).shift(0.0, -1.0), Sense::NONE, |p, _| { let w = 20.0 * k; p.fill(rect(10.0 - w / 2.0, 0.0, w, 3.0), 1.5, line); }); }
        });
        ui.name(r.id, words, Role::Choice);
        r
    }
    /// The editor works on a clip: the newest one, or the library to choose from when there is none yet.
    fn edit_newest(&mut self, ui: &mut Ui) {
        let folder = self.ctx.settings.clips();
        self.ctx.clips.watch(&folder);
        match self.ctx.clips.items().iter().find(|i| i.kind == rune_core::library::Kind::Video && i.local).map(|i| i.path.clone()) {
            Some(p) => self.ctx.open_editor(p),
            None => { self.go(PageId::Library); ui.repaint(); }
        }
    }
    /// The settings' own list, beside the page.
    fn settings_list(&mut self, ui: &mut Ui, narrow: bool) {
        let mut to = None;
        ui.scroll(lay().w(if narrow { 150.0 } else { 196.0 }).tall().pads(if narrow { 12.0 } else { 22.0 }, 14.0, 0.0, 16.0), |ui| ui.col(lay().wide().gap(2.0), |ui| for id in SETTINGS {
            let words = id.name();
            let on = self.page == id;
            let r = ui.key(id, |ui| ui.sensed_row(lay().h(38.0).wide().radius(12.0).pad_xy(8.0, 0.0).gap(9.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
                let h = ui.fade(r.id.with("h"), r.hovered);
                let k = ui.anim(r.id.with("on"), on as u8 as f32, 180.0);
                let (ink, ring) = (ui.theme.text2.mix(ui.theme.text, h.max(k)), ui.theme.accent);
                if k > 0.0 { ui.canvas(lay().size(11.0 * k, 11.0), Sense::NONE, |p, _| { let m = p.rect().center(); p.ring(m, 4.0 * k, 2.4 * k, ring); }); }
                let words = Text::new(&words).size(if narrow { 13.5 } else { 15.0 }).color(ink);
                ui.text_in(if on { words.semi() } else { words }, lay().grow());
            }));
            ui.name(r.id, &words, Role::Choice);
            if r.clicked { to = Some(id); }
        }));
        match to {
            // The page itself again, from whatever was open in it.
            Some(p) if p == self.page => if p == PageId::Gaming { self.pages[p as usize].closed(&mut self.ctx); self.pages[p as usize].opened(&mut self.ctx); }
            Some(p) => self.go(p),
            None => {}
        }
    }
}

impl App for Shell {
    fn frame(&mut self, ui: &mut Ui) {
        if !self.started { let p = self.page; self.go(p); }
        if self.ctx.first_frame { self.ctx.first_frame = false; crate::instance::claim(ui.window().handle()); }
        self.ctx.entering = self.entrance.as_mut().and_then(|e| e.step(ui));
        if self.ctx.entering.is_none() { self.entrance = None; }
        self.ctx.engine.frame(ui);
        self.ctx.clips.writing(self.ctx.engine.status().and_then(|s| s.recording_file.as_deref()));
        self.ctx.clips.frame(ui);
        if self.ctx.engine.save_failed() { ui.toast(Toast::bad(t("bar.notSaved"))); }
        if let Some(n) = ui.toast_action().and_then(|c| c.checked_sub(crate::clips::UNDO_CODE)) { self.ctx.clips.undo(n); }
        self.look(ui);
        self.answer_asks(ui);
        let covered = self.overlays.iter().rposition(|o| o.covers());
        if covered.is_none() && !self.overlays.iter().any(|o| !o.covers()) { self.keys(ui); }
        self.ctx.front = self.overlays.is_empty();
        if covered.is_none() {
            let full = ui.window().fullscreen;
            if full { ui.command(Cmd::Fullscreen(false)); }
            let narrow = ui.size().x < 900.0;
            let come = self.ctx.entering;
            ui.stack(lay().fill().zoom(crate::entrance::page_zoom(come, ui.size())), |ui| {
                // The first page lies under the bar too: it is a picture.
                if self.page == PageId::Status { ui.key(self.page, |ui| ui.stack(lay().over(), |ui| self.pages[self.page as usize].show(ui, &mut self.ctx))); }
                else {
                    ui.row(lay().over().align(Align::Stretch).pads(0.0, TOP, 0.0, 0.0).fade(self.ctx.there(1.65)), |ui| {
                        let settings = SETTINGS.contains(&self.page);
                        if settings { self.settings_list(ui, narrow); }
                        ui.key(self.page, |ui| ui.col(lay().grow().pads(if settings { 14.0 } else { 28.0 }, 0.0, 16.0, 0.0), |ui| self.pages[self.page as usize].show(ui, &mut self.ctx)));
                    });
                }
                let own = (ui.theme.light && self.pages[self.page as usize].dark()).then(|| std::mem::replace(&mut ui.theme, Theme::own()));
                let bar = self.ctx.there(1.8);
                ui.row(lay().float(Align::Stretch, Align::Start).fade(bar).shift(0.0, -12.0 * (1.0 - bar)), |ui| self.top_bar(ui, narrow));
                ui.row(lay().float(Align::End, Align::Start).fade(bar), |ui| ui.caption_buttons());
                if let Some(t) = own { ui.theme = t; }
            });
        }
        let mut over = std::mem::take(&mut self.overlays);
        let last = over.len().wrapping_sub(1);
        let mut n = 0;
        over.retain_mut(|o| {
            let (at, shown) = (n, covered.is_none_or(|c| n >= c));
            n += 1;
            self.ctx.front = at == last;
            // One that is covered whole still hears that it is not in front (a player stops).
            if !shown { return true; }
            ui.key(("over", at), |ui| o.show(ui, &mut self.ctx))
        });
        // A player or the editor is gone, and with it most of what the window held.
        if over.len() < n { ui.command(Cmd::GiveBack); }
        // What was opened meanwhile lies on top.
        over.append(&mut self.overlays);
        if over.len() != last.wrapping_add(1) { ui.repaint(); }
        self.overlays = over;
        if !self.ctx.asks.is_empty() { ui.repaint(); }
        if let Some(t) = self.ctx.entering && crate::entrance::show(ui, t) && let Some(e) = &mut self.entrance { e.skip(); }
        self.ctx.quiet(ui);
    }
    fn woken(&mut self, _ui: &mut Ui) { self.ctx.engine.poll(); self.ctx.clips.poll(); }
    fn closing(&mut self, ui: &mut Ui) -> bool {
        for o in self.overlays.iter_mut().rev() { if !o.closing(ui, &mut self.ctx) { return false; } }
        if !share::closing(ui, &mut self.ctx) { return false; }
        self.pages[self.page as usize].closed(&mut self.ctx);
        self.ctx.flush();
        if !self.ctx.demo() { Memory { placement: ui.window().placement }.save(); }
        // Players and threads of theirs end before the window's device does.
        self.overlays.clear();
        true
    }
    fn message(&mut self, _hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if msg == WM_SIZE && w.0 as u32 == SIZE_MINIMIZED { for o in &mut self.overlays { o.hidden(); } }
        let args = crate::instance::received(msg, l)?;
        self.told(Args::parse(&args));
        self.ctx.waker.wake();
        Some(LRESULT(1))
    }
}

/// Where the window stood.
#[derive(Clone, Copy, Debug)]
pub struct Memory { pub placement: Placement }
impl Memory {
    fn file() -> PathBuf { paths::local().join("window.txt") }
    pub fn load() -> Option<Memory> {
        let s = std::fs::read_to_string(Self::file()).ok()?;
        let mut w = s.split_whitespace();
        let mut n = || w.next()?.parse::<i32>().ok();
        let placement = Placement { x: n()?, y: n()?, w: n()?, h: n()?, maximized: n()? != 0 };
        Some(Memory { placement })
    }
    fn save(&self) {
        let p = &self.placement;
        let _ = std::fs::create_dir_all(paths::local());
        if let Err(e) = std::fs::write(Self::file(), format!("{} {} {} {} {}", p.x, p.y, p.w, p.h, p.maximized as u8)) { warn!("window place: {e}"); }
    }
}
/// The window's name in the task bar.
pub const TITLE: &str = info::NAME;
