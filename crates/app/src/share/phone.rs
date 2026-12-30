//! "Send to phone": the card with a code to scan, and what the phone did with it. The small server lives only while the card shows.
use super::model;
use crate::shell::{Ctx, Overlay, Task};
use rune_core::library::{self, Kind};
use rune_core::text::{count, duration, ltr, t, tf};
use rune_share::phone::{LIFE, PhoneFile, PhoneServer, Qr, Step, qr};
use rune_share::prepare::{self, Make, Prepared};
use rune_share::{Job, ShareError, link};
use rune_uikit::*;
use std::path::{Path, PathBuf};
use std::time::Instant;

enum At {
    /// One clip's part is made, or everything a phone cannot play.
    Part(Job<Prepared>),
    Files(Job<Vec<PhoneFile>>),
    Starting(Task<Result<(PhoneServer, u64), ShareError>>),
    On { server: PhoneServer, since: Instant },
    /// Everything is on the phone, or the time is up: a new code can be had.
    Over(Step),
    Trouble(&'static str),
    LinkPart(Job<Prepared>),
    LinkUp(Job<String>),
    LinkReady,
    LinkFailed,
}
pub struct Phone {
    title: String,
    paths: Vec<PathBuf>,
    files: Vec<PhoneFile>,
    bytes: u64,
    at: At,
    code: Option<Qr>,
    /// What a link is made from instead, when one can be.
    link: Option<Make>,
    kept: Option<link::Link>,
    /// Only in a picture of the card: what the phone did.
    demo: Option<Step>,
}

fn name_of(p: &Path) -> String { p.file_stem().unwrap_or_default().to_string_lossy().into_owned() }
/// The server's end may have to knock on its own door: not on the window's thread.
fn end(server: PhoneServer) { let _ = std::thread::Builder::new().name("phone end".into()).spawn(move || drop(server)); }

impl Phone {
    /// Clips and screenshots, whole.
    pub fn many(paths: Vec<PathBuf>, waker: &Waker) -> Phone {
        let job = prepare::for_phone(paths.clone());
        wake(&job, waker);
        Phone::new(paths, At::Files(job))
    }
    /// One clip, as the panel has it cut. `part`: what is made of it (None: it goes whole); `link`: what a link would be made from.
    pub fn one(path: PathBuf, part: Option<Make>, link: Option<Make>, waker: &Waker) -> Phone {
        let mut p = match part {
            Some(m) => { let job = prepare::make(m); wake(&job, waker); Phone::new(vec![path], At::Part(job)) }
            None => Phone::many(vec![path], waker),
        };
        p.link = link;
        p
    }
    fn new(paths: Vec<PathBuf>, at: At) -> Phone {
        let title = if paths.len() > 1 { tf("share.phone.many", &[&count("count.files", paths.len() as u64)]) } else { t("share.phone") };
        Phone { title, paths, files: vec![], bytes: 0, at, code: None, link: None, kept: None, demo: None }
    }
    /// The card in one of its states, without a server.
    #[cfg(debug_assertions)]
    pub fn pretend(paths: Vec<PathBuf>, state: &str) -> Phone {
        let mut p = Phone::new(paths, At::Trouble("share.phone.noNetwork"));
        p.bytes = 412 << 20;
        p.code = qr("http://192.168.1.2:50000/00000000000000000000000000000000");
        match state { "phone-saved" => p.at = At::Over(Step::Saved), "phone-expired" => p.at = At::Over(Step::Expired), "phone-link" => { p.at = At::LinkReady; p.code = qr("https://streamable.com/abc123"); } "phone-none" => p.code = None, "phone-saving" => p.demo = Some(Step::Saving { share: 0.42, files: 2 }), "phone-opened" => p.demo = Some(Step::Opened), _ => p.demo = Some(Step::Waiting) }
        p
    }
    #[cfg(debug_assertions)]
    pub fn offer(&mut self, link: Option<Make>) { self.link = link; }
    /// The link made here, once: the panel offers it again.
    pub fn link(&mut self) -> Option<link::Link> { self.kept.take() }
    pub fn busy(&self) -> bool { matches!(self.at, At::Part(_) | At::Files(_) | At::LinkPart(_) | At::LinkUp(_)) || matches!(&self.at, At::On { server, .. } if matches!(server.step(), Step::Saving { .. })) }

    fn start(&mut self, waker: &Waker) {
        self.code = None;
        if let At::On { server, .. } = std::mem::replace(&mut self.at, At::Trouble("")) { end(server); }
        let (files, title) = (self.files.clone(), if self.paths.len() > 1 { self.title.clone() } else { name_of(&self.paths[0]) });
        self.at = At::Starting(Task::run(waker, move || {
            let bytes = files.iter().filter_map(|f| std::fs::metadata(&f.path).ok()).map(|m| m.len()).sum();
            PhoneServer::start(files, &title).map(|s| (s, bytes))
        }));
    }
    /// From one step to the next.
    fn go_on(&mut self, waker: &Waker) {
        let failed = |e: ShareError| if e.is_cancelled() { At::Over(Step::Expired) } else { At::Trouble(e.key) };
        let next = match &mut self.at {
            At::Part(j) => match j.result() {
                Some(Ok(p)) => { self.files = vec![PhoneFile { path: p.path, name: name_of(&self.paths[0]) }]; None }
                Some(Err(e)) => Some(failed(e)),
                None => return,
            },
            At::Files(j) => match j.result() { Some(Ok(f)) => { self.files = f; None } Some(Err(e)) => Some(failed(e)), None => return },
            At::Starting(task) => match task.take() {
                Some(Ok((server, bytes))) => {
                    (self.bytes, self.code) = (bytes, server.qr());
                    let w = waker.clone();
                    server.on_change(move || w.wake());
                    Some(At::On { server, since: Instant::now() })
                }
                Some(Err(e)) => Some(failed(e)),
                None if task.busy() => return,
                None => Some(At::Trouble("share.err.failed")),
            },
            At::On { server, .. } => match server.step() { s @ (Step::Saved | Step::Expired) => { self.code = None; Some(At::Over(s)) } _ => return },
            At::LinkPart(j) => match j.result() {
                Some(Ok(p)) => { let j = link::upload(&p.path); wake(&j, waker); Some(At::LinkUp(j)) }
                Some(Err(_)) => Some(At::LinkFailed),
                None => return,
            },
            At::LinkUp(j) => match j.result() {
                Some(Ok(url)) => {
                    if let Some(m) = &self.link { self.kept = Some(link::remember(&m.clip, m.plan.start, m.plan.start + m.plan.seconds, &url)); }
                    self.code = qr(&url);
                    Some(At::LinkReady)
                }
                Some(Err(_)) => Some(At::LinkFailed),
                None => return,
            },
            _ => return,
        };
        match next { None => self.start(waker), Some(at) => if let At::On { server, .. } = std::mem::replace(&mut self.at, at) { end(server); } }
    }
    fn by_link(&mut self, waker: &Waker) {
        let Some(m) = self.link.clone() else { return };
        let job = prepare::make(m);
        wake(&job, waker);
        self.code = None;
        if let At::On { server, .. } = std::mem::replace(&mut self.at, At::LinkPart(job)) { end(server); }
    }

    /// What is said under the code.
    fn words(&self) -> String {
        let pc = |k: f32| ((k * 100.0) as u32).to_string();
        let many = self.paths.len();
        match &self.at {
            At::Part(j) => tf("share.phone.preparing", &[&pc(j.progress())]),
            At::Files(j) => {
                let k = j.progress();
                if many < 2 { return tf("share.phone.preparing", &[&pc(k)]); }
                let at = k * many as f32;
                tf("share.phone.preparingMany", &[&(at as usize + 1).min(many).to_string(), &many.to_string(), &pc(if k >= 1.0 { 1.0 } else { at.fract() })])
            }
            At::Starting(_) => String::new(),
            At::On { server, .. } => step_words(server.step(), many),
            At::Over(s) => step_words(*s, many),
            At::Trouble(k) => t(k),
            At::LinkPart(j) => tf("share.phone.linkPreparing", &[&pc(j.progress())]),
            At::LinkUp(j) => if j.progress() > 0.0 { format!("{} {}", t("share.pub.uploading"), ltr(&format!("{}%", pc(j.progress())))) } else { t("share.pub.uploading") },
            At::LinkReady => t("share.phone.linkReady"),
            At::LinkFailed => t("share.phone.linkFailed"),
        }
    }

    /// The card's inside; true: close it.
    pub fn show(&mut self, ui: &mut Ui, waker: &Waker) -> bool {
        self.go_on(waker);
        let step = self.demo.or(match &self.at { At::On { server, .. } => Some(server.step()), At::Over(s) => Some(*s), _ => None });
        let since = match &self.at { At::On { since, .. } => Some(since.elapsed()), _ if self.demo.is_some() => Some(std::time::Duration::from_secs(41)), _ => None };
        let many = self.paths.len();
        let (mut shut, mut renew, mut by_link) = (false, false, false);
        ui.col(lay().align(Align::Center).gap(4.0), |ui| {
            ui.text(Text::new(self.title.as_str()).size(16.0).semi().center().wrap());
            if many > 1 {
                let shots = self.paths.iter().filter(|p| library::kind_of(p) == Some(Kind::Picture)).count();
                let mut parts = vec![];
                if many > shots { parts.push(count("count.clips", (many - shots) as u64)); }
                if shots > 0 { parts.push(count("count.shots", shots as u64)); }
                if self.bytes > 0 { parts.push(model::size(self.bytes)); }
                ui.text(Text::new(parts.join(" · ")).size(12.0).muted().center());
            }
        });
        ui.row(lay().justify(Justify::Center).min_h(120.0), |ui| match (&step, &self.at) {
            (Some(Step::Saving { share, .. }), _) => { ui.progress_ring(*share, 116.0); }
            (Some(Step::Saved), _) => { let c = ui.theme.success; mark(ui, "check", c); }
            (Some(Step::Expired), _) => { let c = ui.theme.text2; mark(ui, "clock-counter-clockwise", c); }
            (_, At::Trouble(_) | At::LinkFailed) if self.demo.is_none() => { let c = ui.theme.warning; mark(ui, "warning", c); }
            (_, At::Part(j) | At::LinkPart(j)) => { ui.progress_ring(j.progress(), 116.0); }
            (_, At::Files(j)) => { ui.progress_ring(j.progress(), 116.0); }
            (_, At::LinkUp(j)) => { ui.progress_ring(j.progress(), 116.0); }
            _ => match &self.code {
                Some(q) => code(ui, q, if step == Some(Step::Opened) { 0.35 } else { 1.0 }),
                None => { let c = ui.theme.accent; ui.spinner(36.0, c); }
            },
        });
        let words = self.demo.map_or_else(|| self.words(), |s| step_words(s, many));
        let done = step == Some(Step::Saved);
        if !words.is_empty() { let t = Text::new(words.as_str()).center().wrap(); ui.text(if done { t.semi() } else { t.muted() }); }
        if let (Some(Step::Waiting | Step::Opened), Some(on)) = (step, since) {
            let left = LIFE.saturating_sub(on).as_secs();
            ui.text(Text::new(tf("share.phone.left", &[&ltr(&duration(left))])).size(12.0).muted().center());
            ui.repaint_after(1000);
            // Long enough for a phone to have opened it.
            if step == Some(Step::Waiting) && on.as_secs() >= 25 {
                let (bg, c) = (ui.theme.field, ui.theme.text2);
                ui.row(lay().pad_xy(12.0, 9.0).gap(10.0).radius(14.0).bg(bg).align(Align::Start), |ui| { ui.icon("info", 17.0, c); ui.text_in(Text::new(t("share.phone.firewall")).size(12.0).muted().wrap(), lay().grow()); });
            }
        }
        let linkable = self.link.is_some() && matches!((&step, &self.at), (Some(Step::Waiting | Step::Opened | Step::Expired), _) | (_, At::LinkFailed)) || self.link.is_some() && step.is_none() && matches!(self.at, At::Trouble("share.phone.noNetwork"));
        let again = matches!(step, Some(Step::Saved | Step::Expired));
        if linkable { ui.row(lay().justify(Justify::Center), |ui| by_link = ui.link(&t("share.phone.useLink")).clicked); }
        ui.row(lay().justify(Justify::Center).gap(10.0).pads(0.0, 2.0, 0.0, 0.0), |ui| {
            if again { renew = Button::new(&t("share.phone.renew")).icon("arrow-clockwise").show(ui).clicked; }
            let running = !again && !matches!(self.at, At::Trouble(_) | At::LinkFailed | At::LinkReady) || self.demo.is_some();
            let b = t(if running { "share.phone.stop" } else { "share.close" });
            let b = Button::new(&b);
            shut = if done { b.primary() } else { b }.show(ui).clicked;
        });
        if renew { self.start(waker); }
        if by_link { self.by_link(waker); }
        shut
    }
}
impl Drop for Phone {
    fn drop(&mut self) {
        match std::mem::replace(&mut self.at, At::LinkFailed) { At::On { server, .. } => end(server), At::Part(j) | At::LinkPart(j) => j.cancel(), At::Files(j) => j.cancel(), At::LinkUp(j) => j.cancel(), _ => {} }
    }
}
fn wake<T: Clone + Send + 'static>(j: &Job<T>, w: &Waker) { let w = w.clone(); j.on_change(move || w.wake()); }
fn step_words(s: Step, many: usize) -> String {
    match s {
        Step::Waiting => t("share.phone.help"),
        Step::Opened => t("share.phone.opened"),
        Step::Saving { share, files } => { let pc = ((share * 100.0) as u32).to_string(); if many > 1 { tf("share.phone.savingMany", &[&files.to_string(), &many.to_string(), &pc]) } else { tf("share.phone.saving", &[&pc]) } }
        Step::Saved => t("share.phone.saved"),
        Step::Expired => t("share.phone.expired"),
    }
}

fn mark(ui: &mut Ui, icon: &str, c: Color) {
    ui.canvas(lay().size(96.0, 96.0), Sense::NONE, |p, _| { let m = p.rect().center(); p.circle(m, 48.0, c.fade(0.14)); p.icon(icon, Rect::around(m, 42.0, 42.0), c); });
}
/// Dark squares on white with the four light ones around that a camera looks for, each on whole pixels.
fn code(ui: &mut Ui, q: &Qr, k: f32) {
    let n = q.size + 8;
    let px = ui.scale();
    let cell = ((252.0 * px / n as f32).floor().max(1.0)) / px;
    let size = cell * n as f32;
    let r = ui.canvas(lay().size(size, size).radius(14.0).fade(k), Sense::NONE, |p, _| {
        p.fill(p.rect(), 14.0, Color::WHITE);
        for y in 0..q.size {
            let mut x = 0;
            while x < q.size {
                if !q.dark[y * q.size + x] { x += 1; continue; }
                let from = x;
                while x < q.size && q.dark[y * q.size + x] { x += 1; }
                p.fill(rect((from + 4) as f32 * cell, (y + 4) as f32 * cell, (x - from) as f32 * cell, cell), 0.0, Color::BLACK);
            }
        }
    });
    ui.name(r.id, "QR", Role::Image);
}

/// The card on its own over the pages.
pub struct Card { pub phone: Phone, shut: bool }
impl Card { pub fn new(phone: Phone) -> Card { Card { phone, shut: false } } }
impl Overlay for Card {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        super::closing_dialog(&mut self.shut, ui, |ui, open, shut| {
            ui.modal(open, OPTIONS, |ui| *shut |= self.phone.show(ui, &ctx.waker));
            *shut |= ctx.front && ui.take_key(vk::ESCAPE, Mods::NONE);
        })
    }
    fn covers(&self) -> bool { false }
}
pub const OPTIONS: ModalOptions = ModalOptions { width: 380.0, closes: false, pad: 24.0, deep: true };
