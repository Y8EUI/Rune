//! A newer Rune: found once a day at most (only when the settings allow it), told on the Status page and in the bar on top,
//! downloaded and installed only when the user presses Update, and never while something records or is being sent.
use crate::shell::{Ctx, Overlay, Task};
use rune_core::text::{t, tf};
use rune_core::warn;
use rune_share::update::{self, Notes, Ready, Update};
use rune_share::{Job, ShareError};
use rune_uikit::*;

#[derive(Default)]
enum At {
    #[default] Rest,
    Loading(Job<Ready>),
    /// Asked for and on this PC; `waits`: what it waits for.
    Ready(Ready),
    Installing(Ready, Task<Result<(), ShareError>>),
    Failed,
    /// The installer runs: the program closes.
    Gone,
}
#[derive(Default)]
pub struct Updates {
    found: Option<Update>,
    /// Its card was closed: only the pill in the bar on top stays.
    dismissed: bool,
    first: Task<(Option<Update>, bool, bool)>,
    look: Option<Job<Option<Update>>>,
    at: At,
    /// The last frame the card's page was written.
    seen: f64,
    /// The last one did not start here, and the version before it came back.
    back: bool,
    demo: bool,
}
impl Updates {
    /// Once at the program's start: what an earlier look found, then today's look.
    pub fn start(&mut self, ctx: &Ctx) { self.read(ctx); }
    fn read(&mut self, ctx: &Ctx) {
        if self.demo || self.first.busy() { return; }
        let allowed = ctx.settings.general.check_updates;
        self.first = Task::run(&ctx.waker, move || { let u = update::known(); let d = u.as_ref().is_some_and(|u| u.dismissed()); (u, d, allowed && update::due()) });
    }
    #[cfg(debug_assertions)]
    pub fn pretend(&mut self, state: &str) {
        (self.found, self.demo) = (Some(Update::pretend()), true);
        if state == "update-failed" { self.at = At::Failed; }
    }
    /// The user looked for one himself: its card shows again.
    pub fn show(&mut self, u: Update) { self.found = Some(u); self.dismissed = false; }

    /// Every frame. `busy`: a share goes on.
    pub fn frame(&mut self, ui: &mut Ui, ctx: &mut Ctx, busy: bool) {
        if let Some((u, d, due)) = self.first.take() {
            if u.as_ref().map(|u| &u.version) != self.found.as_ref().map(|u| &u.version) { (self.found, self.dismissed) = (u, d); }
            if due && self.look.is_none() {
                let j = update::check();
                let w = ctx.waker.clone();
                j.on_change(move || w.wake());
                self.look = Some(j);
            }
        }
        if let Some(r) = self.look.as_ref().and_then(|j| j.result()) {
            self.look = None;
            match r {
                Ok(Some(u)) if self.found.as_ref().is_none_or(|f| f.version != u.version) => { self.dismissed = u.dismissed(); self.found = Some(u); }
                Ok(_) => {}
                // Tried again tomorrow.
                Err(e) => rune_core::info!("update: {e}"),
            }
        }
        self.at = match std::mem::take(&mut self.at) {
            At::Loading(j) => match j.result() {
                Some(Ok(r)) => At::Ready(r),
                Some(Err(e)) => if e.is_cancelled() { At::Rest } else { At::Failed },
                None => At::Loading(j),
            },
            At::Ready(r) => if update::waits(ctx.engine.status(), busy).is_some() { At::Ready(r) } else {
                let ready = r.clone();
                At::Installing(r, Task::run(&ctx.waker, move || update::install(&ready, false)))
            },
            At::Installing(r, mut task) => match task.take() {
                Some(Ok(())) => { ui.command(Cmd::Close); At::Gone }
                // A recording began meanwhile: once it ended.
                Some(Err(e)) if e.key == "update.waiting" => { ui.repaint_after(1000); At::Ready(r) }
                Some(Err(e)) => { warn!("update: {e}"); At::Failed }
                None if task.busy() => At::Installing(r, task),
                None => At::Failed,
            },
            at => at,
        };
    }
    /// The window may close without a question: the installer waits for it.
    pub fn gone(&self) -> bool { matches!(self.at, At::Gone) }
    fn go(&mut self, ctx: &Ctx) {
        let Some(u) = &self.found else { return };
        if self.demo { return; }
        let j = update::download(u);
        let w = ctx.waker.clone();
        j.on_change(move || w.wake());
        self.at = At::Loading(j);
    }
    fn dismiss(&mut self) {
        self.dismissed = true;
        if let Some(u) = self.found.clone().filter(|_| !self.demo) { let _ = std::thread::Builder::new().name("update".into()).spawn(move || u.dismiss()); }
    }

    /// The card on the Status page.
    pub fn card(&mut self, ui: &mut Ui, ctx: &mut Ctx, busy: bool) {
        // The page came up again: a look from General may have found something meanwhile.
        if ui.time() - self.seen > 5.0 && self.seen > 0.0 { self.read(ctx); }
        self.seen = ui.time();
        if self.back { ui.notice(ToastKind::Warning, &t("update.back")); }
        if self.found.is_none() || self.dismissed && matches!(self.at, At::Rest) { return; }
        let (line, bg) = (ui.theme.flyout_stroke, ui.theme.flyout);
        let mut shut = false;
        ui.col(lay().bg(bg).radius(22.0).stroke(line, 1.0).pads(18.0, 14.0, 12.0, 16.0), |ui| shut = self.inside(ui, ctx, busy));
        if shut { self.dismiss(); }
    }
    /// What the card and the dialog show. True: closed.
    fn inside(&mut self, ui: &mut Ui, ctx: &mut Ctx, busy: bool) -> bool {
        let Some(u) = self.found.clone() else { return true };
        let mut shut = false;
        let mut go = false;
        let title = tf(if matches!(self.at, At::Ready(_)) { "update.ready" } else { "update.available" }, &[&u.version]);
        ui.row(lay().gap(14.0).align(Align::Start), |ui| {
            let (disc, ink) = (ui.theme.choice_fill, ui.theme.accent_text);
            ui.canvas(lay().size(38.0, 38.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 19.0, disc); p.icon("download-simple", Rect::around(c, 20.0, 20.0), ink); });
            ui.col(lay().grow().gap(6.0).pads(0.0, 2.0, 0.0, 0.0), |ui| {
                ui.row(lay().min_h(34.0).gap(10.0), |ui| {
                    ui.text(Text::new(title.as_str()).size(16.0).semi().wrap());
                });
                let lines = u.summary();
                for (n, l) in lines.iter().enumerate() { let dot = ui.theme.text2; ui.key(n, |ui| ui.row(lay().gap(9.0).align(Align::Start), |ui| {
                    ui.canvas(lay().size(5.0, 19.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 2.5, dot); });
                    ui.text_in(Text::new(l.as_str()).muted().wrap(), lay().grow());
                })); }
                ui.space(4.0);
                match &self.at {
                    At::Loading(j) => {
                        let k = j.progress();
                        let mut stop = false;
                        ui.row(lay().gap(14.0), |ui| {
                            ui.col(lay().grow().gap(7.0), |ui| { ui.text(Text::new(tf("update.downloading", &[&((k * 100.0) as u32).to_string()])).muted()); ui.progress(k); });
                            stop = ui.button(&t("share.cancel")).clicked;
                        });
                        if stop { j.cancel(); }
                    }
                    At::Ready(_) => { let k = update::waits(ctx.engine.status(), busy).unwrap_or("update.restarting"); let c = ui.theme.text2; ui.row(lay().gap(8.0).min_h(36.0), |ui| { ui.icon("clock-counter-clockwise", 17.0, c); ui.text_in(Text::new(t(k)).muted().wrap(), lay().grow()); }); }
                    At::Installing(..) | At::Gone => { let c = ui.theme.accent; ui.row(lay().gap(10.0).min_h(36.0), |ui| { ui.spinner(18.0, c); ui.text(Text::new(t("update.restarting")).muted()); }); }
                    at => {
                        let failed = matches!(at, At::Failed);
                        if failed { let c = ui.theme.warning; ui.row(lay().gap(8.0), |ui| { ui.icon("warning", 17.0, c); ui.text_in(Text::new(t("update.failed")).color(c).wrap(), lay().grow()); }); }
                        ui.wrap(lay().gap(8.0), |ui| {
                            go = Button::new(&t(if failed { "update.retry" } else { "update.now" })).primary().show(ui).clicked;
                            shut |= ui.button(&t("update.later")).clicked;
                            if ui.button(&t("update.notes")).clicked { ctx.open(news(&u.version, u.notes.clone())); }
                        });
                        ui.caption(&t("update.about"));
                    }
                }
            });
            shut |= ui.icon_toggle("x", &t("share.close"), 32.0, false).clicked;
        });
        if go { self.go(ctx); }
        shut
    }
    /// The pill in the bar on top; true: pressed.
    pub fn foot(&mut self, ui: &mut Ui, icons_only: bool) -> bool {
        let Some(u) = &self.found else { return false };
        let k = match &self.at { At::Loading(j) => Some(j.progress()), _ => None };
        let words = if let Some(k) = k { ltr_percent(k) } else { t("update.now") };
        let r = super::pill(ui, "update", icons_only, &words, |ui| {
            let c = ui.theme.accent_text;
            if let Some(k) = k { ui.progress_ring(k, 18.0); } else { ui.icon("download-simple", 18.0, c); }
        });
        ui.tip(&r, tf("update.available", &[&u.version]));
        r.clicked
    }
}
fn ltr_percent(k: f32) -> String { rune_core::text::ltr(&format!("{}%", (k * 100.0) as u32)) }

/// The same as the card, from the pill.
#[derive(Default)]
pub struct Dialog { shut: bool }
impl Overlay for Dialog {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        super::closing_dialog(&mut self.shut, ui, |ui, open, shut| super::with(ctx, |hub, ctx| {
            let busy = hub.busy();
            ui.modal(open, ModalOptions { width: 480.0, pad: 20.0, ..Default::default() }, |ui| *shut |= hub.updates.inside(ui, ctx, busy));
        }))
    }
    fn covers(&self) -> bool { false }
}

/// What a version brings, whole.
struct News { version: String, notes: Notes, shut: bool }
pub fn news(version: &str, notes: Notes) -> Box<dyn Overlay> { Box::new(News { version: version.into(), notes, shut: false }) }
/// This version's own, once after it took another's place; and the word that an update gave way to the version before it.
pub fn greet(ctx: &mut Ctx) {
    if ctx.demo() { return; }
    let (seen, back) = (rune_core::paths::local().join("news.txt"), rune_core::paths::local().join("update-back.txt"));
    if let Ok(v) = std::fs::read_to_string(&back) {
        let _ = std::fs::remove_file(&back);
        // Not offered again by itself: it would only fail again.
        update::dismiss(v.trim());
        super::with(ctx, |hub, _| hub.updates.back = true);
    }
    let v = rune_core::info::VERSION;
    if std::fs::read_to_string(&seen).is_ok_and(|s| s.trim() == v) { return; }
    if let Err(e) = std::fs::write(&seen, v) { warn!("news: {e}"); return; }
    if !ctx.first_run { ctx.open(news(v, Notes::own())); }
}
impl Overlay for News {
    fn show(&mut self, ui: &mut Ui, _ctx: &mut Ctx) -> bool {
        let (version, notes) = (&self.version, &self.notes);
        super::closing_dialog(&mut self.shut, ui, |ui, open, shut| {
            let tall = (ui.size().y - 230.0).clamp(160.0, 430.0);
            ui.modal(open, ModalOptions { width: 540.0, pad: 24.0, ..Default::default() }, |ui| {
                ui.row(lay().gap(14.0), |ui| {
                    ui.canvas(lay().size(46.0, 46.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.sun(c, 16.0); });
                    ui.col(lay().grow().gap(2.0), |ui| {
                        ui.text(Text::new(t("update.notes")).size(20.0).bold());
                        ui.text(Text::new(rune_core::text::ltr(&format!("{} {version}", rune_core::info::NAME))).muted());
                    });
                });
                ui.space(14.0);
                ui.scroll(lay().max_h(tall).pads(0.0, 0.0, 6.0, 0.0).gap(8.0), |ui| for (n, part) in notes.parts().iter().enumerate() { ui.key(n, |ui| {
                    if n > 0 { ui.space(8.0); }
                    let (accent, dot) = (ui.theme.accent_text, ui.theme.text2);
                    ui.row(lay().gap(9.0), |ui| { ui.icon(&part.icon, 18.0, accent); ui.text(Text::new(part.title.as_str()).size(15.0).semi()); });
                    for (k, line) in part.lines.iter().enumerate() { ui.key(k, |ui| ui.row(lay().gap(10.0).align(Align::Start).pads(6.0, 0.0, 6.0, 0.0), |ui| {
                        ui.canvas(lay().size(5.0, 21.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 2.5, dot); });
                        ui.text_in(Text::new(line.as_str()).wrap().line_height(21.0), lay().grow());
                    })); }
                }); });
                ui.space(16.0);
                ui.row(lay().justify(Justify::End), |ui| *shut |= Button::new(&t("share.close")).primary().show(ui).clicked);
            });
        })
    }
    fn covers(&self) -> bool { false }
}
