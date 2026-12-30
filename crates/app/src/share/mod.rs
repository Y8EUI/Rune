//! Sharing: the panel for a clip or a screenshot, the phone's card, the cards on the Status page, the pills in the bar on top.
//! What is being sent goes on when the panel closes; a pill shows it then.
mod dialog;
mod emoji;
mod model;
mod phone;
mod preview;
mod send;
mod updates;

use crate::shell::{Ctx, Overlay};
use rune_core::settings::SharePlatform as Site;
#[cfg(debug_assertions)]
use rune_core::share_plan as rules;
use rune_core::text::{t, tf};
use rune_share::{files, prepare, sites, update};
use rune_uikit::*;
use model::Share;
use send::{End, Now};
use std::path::PathBuf;

/// All of sharing that outlives its panel; kept in `Ctx`.
#[derive(Default)]
struct Hub {
    share: Option<Share>,
    /// Counts the panels: an older one still lying below closes.
    turn: u64,
    panel: dialog::Panel,
    /// The panel shows (a finished link may go on the clipboard).
    open: bool,
    /// A link made while the panel was closed waits to be copied.
    link_waits: bool,
    /// The end of what went on without the panel was told.
    told: bool,
    updates: updates::Updates,
    started: bool,
    /// The user wants the window closed whatever is being sent.
    leave: bool,
}
/// Works on the hub with the rest of `ctx` free.
fn with<R>(ctx: &mut Ctx, f: impl FnOnce(&mut Hub, &mut Ctx) -> R) -> R {
    let mut hub: Hub = ctx.take();
    let r = f(&mut hub, ctx);
    ctx.put(hub);
    r
}
/// A dialog that closes itself: gone one frame after it was told to, so that the keyboard goes back to where it was.
fn closing_dialog(shut: &mut bool, ui: &mut Ui, f: impl FnOnce(&mut Ui, &mut bool, &mut bool)) -> bool {
    let was = *shut;
    let mut open = !was;
    f(ui, &mut open, shut);
    *shut |= !open;
    if *shut && !was { ui.repaint(); }
    !was
}

impl Hub {
    fn busy(&self) -> bool { self.share.as_ref().is_some_and(Share::busy) || self.panel.busy() }
    fn frame(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if !self.started && !ctx.demo() {
            self.started = true;
            let w = ctx.waker.clone();
            sites::on_windows_changed(move || w.wake());
            let _ = std::thread::Builder::new().name("share clean".into()).spawn(prepare::clean);
            self.updates.start(ctx);
        }
        let Some(s) = &mut self.share else { return };
        for r in &s.rows {
            if let Some(p) = r.premium() && s.prefs.x_premium != Some(p) { s.prefs.x_premium = Some(p); ctx.settings.share.x_premium = Some(p); ctx.saved(); }
            if let Some(l) = r.link() {
                // What they came for: on the clipboard at once, but never behind their back.
                if self.open { let url = l.url.clone(); self.panel.put(&ctx.waker, dialog::What::Link, move || files::copy_text(&url)); } else { self.link_waits = true; }
                s.link = Some(l);
            }
        }
        if !self.open && !s.rows.is_empty() && !s.busy() && !self.told {
            self.told = true;
            if let Some((words, good)) = self.line() { ui.toast(if good { Toast::good(words) } else { Toast::warning(words) }); }
        }
    }
    /// What goes on, or how it ended, in one line; false: it did not go well.
    fn line(&self) -> Option<(String, bool)> {
        let s = self.share.as_ref()?;
        let (row, now) = s.front()?;
        if s.rows.len() > 1 {
            let done = s.rows.iter().filter(|r| matches!(r.now(), Now::Ended(End::Posted(_)))).count();
            return Some(if s.busy() { (t("share.line.postingAll"), true) } else { (tf("share.line.allDone", &[&done.to_string(), &s.rows.len().to_string()]), done == s.rows.len()) });
        }
        let name = model::name(row.order.site);
        Some(match now {
            Now::Making(k) => (tf("share.preparing", &[&((k * 100.0) as u32).to_string()]), true),
            Now::Posting { status, .. } => (t(if status.is_empty() { "share.pub.opening" } else { status }), true),
            Now::Ended(End::Posted(_)) if row.order.site == Site::Streamable && !self.link_waits => (t("share.link.copied"), true),
            Now::Ended(End::Posted(_)) => (tf("share.posted", &[&name]), true),
            Now::Ended(End::Needs) => (t("share.needsUser"), false),
            Now::Ended(End::Browser) => (t("share.own.title"), true),
            Now::Ended(End::Failed { posting, .. }) => (t(if posting { "share.failedPost" } else { "share.failed" }), false),
            Now::Ended(End::Cancelled) => (t("share.job.cancelled"), false),
        })
    }
}

impl Hub {
    /// The same in a word or two, and how far it is where that is known.
    fn short(&self) -> Option<(String, Option<f32>)> {
        let s = self.share.as_ref()?;
        let all: Vec<Now> = s.rows.iter().map(send::Row::now).collect();
        let far = |n: &Now| match n { Now::Making(k) => 0.5 * k, Now::Posting { done, .. } => 0.5 + 0.5 * done, Now::Ended(_) => 1.0 };
        let [now] = &all[..] else {
            let over = all.iter().filter(|n| matches!(n, Now::Ended(_))).count();
            return (!all.is_empty()).then(|| (rune_core::text::ltr(&format!("{over} / {}", all.len())), s.busy().then(|| all.iter().map(far).sum::<f32>() / all.len() as f32)));
        };
        Some(match now {
            Now::Making(k) => (tf("share.job.preparing", &[&((k * 100.0) as u32).to_string()]), Some(*k)),
            Now::Posting { status: "share.pub.pressPost", .. } => (t("share.job.pressPost"), None),
            Now::Posting { status, done } => (t(if status.is_empty() { "share.pub.opening" } else { status }), (*done > 0.0).then_some(*done)),
            Now::Ended(End::Posted(_)) => (t("share.job.posted"), None),
            Now::Ended(End::Needs | End::Browser) => (t("share.job.needsUser"), None),
            Now::Ended(End::Failed { .. }) => (t("share.job.failed"), None),
            Now::Ended(End::Cancelled) => (t("share.job.cancelled"), None),
        })
    }
}

/// The sharing panel for a clip or a screenshot; for several of them, the phone's card.
pub fn open(files: Vec<PathBuf>, ctx: &mut Ctx) -> Box<dyn Overlay> {
    if files.len() != 1 { return phone(files, ctx); }
    let path = files.into_iter().next().unwrap_or_default();
    Box::new(with(ctx, |hub, ctx| {
        hub.turn += 1;
        // One share at a time: the panel shows the one that still goes on, whichever clip was asked for.
        if !hub.share.as_ref().is_some_and(Share::busy) {
            hub.panel = dialog::Panel::default();
            hub.share = Some(share_of(path, ctx));
            #[cfg(debug_assertions)]
            if ctx.demo() { hub.pretend(ctx); }
        }
        (hub.told, hub.leave, hub.open) = (false, false, true);
        dialog::Dialog::new(hub.turn)
    }))
}
fn share_of(path: PathBuf, ctx: &Ctx) -> Share {
    #[cfg(debug_assertions)]
    if ctx.demo() {
        use rune_core::packet::Codec;
        let c = rules::Clip { seconds: 300.0, width: 2560, height: 1440, fps: 60.0, video: Some(Codec::H264), hdr: false, tracks: 4, aac: true, audio_bps: 192_000, bytes: 1_100_000_000 };
        // The newest of the made-up clips is a screenshot: a state is one of a clip's.
        let path = if state().is_empty() || state().contains("shot") { path } else { PathBuf::from(r"C:\demo\1.mp4") };
        let picture = rune_core::library::kind_of(&path) == Some(rune_core::library::Kind::Picture);
        let mut s = Share::of(&path.to_string_lossy(), (!picture).then_some(c), &ctx.settings.share);
        if !picture { s.names = ["Mix", "Game", "Discord", "Microphone"].map(String::from).to_vec(); }
        s.game = "VALORANT".into();
        s.caption = rules::caption(&s.game, &s.prefs.tags);
        return s;
    }
    Share::open(path, &ctx.settings.share, &ctx.waker)
}
/// Sends these to the phone.
pub fn phone(files: Vec<PathBuf>, ctx: &mut Ctx) -> Box<dyn Overlay> {
    #[cfg(debug_assertions)]
    if ctx.demo() { return Box::new(phone::Card::new(phone::Phone::pretend(files, &state()))); }
    Box::new(phone::Card::new(phone::Phone::many(files, &ctx.waker)))
}
/// The user looked for an update and there is one: its card shows, also when it was closed before.
pub fn show_update(ctx: &mut Ctx, u: update::Update) { with(ctx, |hub, _| hub.updates.show(u)); }

/// Which state a picture of the program shows (RUNE_SHARE).
#[cfg(debug_assertions)]
fn state() -> String { std::env::var("RUNE_SHARE").unwrap_or_default() }
#[cfg(debug_assertions)]
impl Hub {
    fn pretend(&mut self, ctx: &mut Ctx) {
        let Some(s) = &mut self.share else { return };
        for step in state().split(',') {
            let posting = |status| Now::Posting { status, done: 0.0 };
            let site = match step { "x" | "making" | "posting" | "done" | "failed" => Some(Site::X), "tiktok" => Some(Site::TikTok), "youtube" => Some(Site::YouTube), "all" | "sending" | "sent" => Some(Site::All), "link" | "linked" => Some(Site::Streamable), "needs" => Some(Site::Instagram), _ => None };
            if let Some(p) = site { s.choose(p); }
            s.rows = match step {
                "making" => vec![send::Row::pretend(Site::X, Now::Making(0.42))],
                "posting" => vec![send::Row::pretend(Site::X, posting("share.pub.uploading"))],
                "done" => vec![send::Row::pretend(Site::X, Now::Ended(End::Posted(Some(String::new()))))],
                "linked" => vec![send::Row::pretend(Site::Streamable, Now::Ended(End::Posted(Some("https://streamable.com/abc123".into()))))],
                "needs" => vec![send::Row::pretend(Site::Instagram, Now::Ended(End::Needs))],
                "failed" => vec![send::Row::pretend(Site::X, Now::Ended(End::Failed { key: "share.err.offline", posting: false }))],
                "sending" => vec![send::Row::pretend(Site::X, posting("share.pub.pressPost")), send::Row::pretend(Site::TikTok, posting("share.pub.uploading")), send::Row::pretend(Site::Instagram, Now::Making(0.0))],
                "sent" => vec![send::Row::pretend(Site::X, Now::Ended(End::Posted(None))), send::Row::pretend(Site::TikTok, Now::Ended(End::Needs)), send::Row::pretend(Site::Instagram, Now::Ended(End::Failed { key: "share.err.offline", posting: true }))],
                _ => std::mem::take(&mut s.rows),
            };
            match step { "crop" => s.prefs.vertical_background = false, "cut" => { s.start = 210.0; s.end = 290.0; s.moved = true; } _ => {} }
            if step.starts_with("phone") { self.panel.pretend_phone(s, step); }
        }
        self.panel.pretend(s, ctx);
    }
}

pub use updates::{greet, news};
/// Cards on the Status page and in About: a newer Rune.
pub fn cards(ui: &mut Ui, ctx: &mut Ctx) {
    with(ctx, |hub, ctx| {
        #[cfg(debug_assertions)]
        if ctx.demo() && !hub.started { let s = state(); if s.starts_with("update") { hub.started = true; hub.updates.pretend(&s); } }
        let busy = hub.busy() || sites::has_windows();
        hub.updates.card(ui, ctx, busy);
    });
}
/// In the bar on top: what is being sent, a newer Rune. `icons_only`: the bar is narrow.
pub fn foot(ui: &mut Ui, ctx: &mut Ctx, icons_only: bool) {
    let (mut panel, mut news) = (false, false);
    with(ctx, |hub, ctx| {
        hub.frame(ui, ctx);
        let busy = hub.busy() || sites::has_windows();
        hub.updates.frame(ui, ctx, busy);
        news = hub.updates.foot(ui, icons_only);
        if hub.open { return; }
        let (Some((words, good)), Some((short, k))) = (hub.line(), hub.short()) else { return };
        let Some(s) = &hub.share else { return };
        let going = s.busy();
        // The user's own browser is open: the post is theirs to finish.
        let good = good && !s.rows.iter().any(|r| r.now() == Now::Ended(End::Browser));
        let site = s.front().map(|f| f.0.order.site).filter(|_| s.rows.len() == 1);
        let r = pill(ui, "sending", icons_only, &short, |ui| {
            let (c, bad) = (ui.theme.success, ui.theme.warning);
            match (site.and_then(model::logo), k) {
                _ if !going => { ui.icon(if good { "check" } else { "warning" }, 18.0, if good { c } else { bad }); }
                (_, Some(k)) => { ui.progress_ring(k, 18.0); }
                (Some(logo), _) => logo_mark(ui, logo, 18.0),
                _ => { let c = ui.theme.text; ui.icon("share-fat", 18.0, c); }
            }
        });
        // Where it goes, too, and all of what the site waits for.
        ui.tip(&r, match site { Some(x) if going => format!("{} · {words}", model::name(x)), _ => words });
        panel = r.clicked;
    });
    if panel { let d = reopen(ctx); ctx.open(d); }
    if news { ctx.open(Box::new(updates::Dialog::default())); }
}
/// The panel as the share left it.
fn reopen(ctx: &mut Ctx) -> Box<dyn Overlay> {
    Box::new(with(ctx, |hub, ctx| {
        hub.turn += 1;
        (hub.told, hub.leave, hub.open) = (false, false, true);
        if std::mem::take(&mut hub.link_waits) && let Some(l) = hub.share.as_ref().and_then(|s| s.link.as_ref()) { let url = l.url.clone(); hub.panel.put(&ctx.waker, dialog::What::Link, move || files::copy_text(&url)); }
        dialog::Dialog::new(hub.turn)
    }))
}
/// Something that goes on, in the bar on top: its mark and a word, or in a narrow bar the mark alone.
fn pill(ui: &mut Ui, key: &str, icons_only: bool, words: &str, mark: impl FnOnce(&mut Ui)) -> Response {
    let l = lay().h(34.0).radius(17.0).gap(8.0).center();
    let r = ui.key(key, |ui| ui.sensed_row(if icons_only { l.w(34.0) } else { l.fit_w().pads(9.0, 0.0, 14.0, 0.0) }, Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        let (bg, line) = (ui.theme.flyout.mix(ui.theme.flyout_raised, h), ui.theme.flyout_stroke.mix(ui.theme.stroke_strong, h));
        ui.under(|p| { let b = p.rect(); p.fill(b, 17.0, bg); p.stroke(b, 17.0, 1.0, line); });
        mark(ui);
        if !icons_only { ui.text_in(Text::new(words).size(12.5).medium(), lay().max_w(170.0)); }
    }));
    ui.name(r.id, words, Role::Button);
    r
}
/// A site's round logo, never mirrored.
pub fn logo_mark(ui: &mut Ui, asset: &str, size: f32) {
    let i = ui.asset(asset, 128);
    ui.canvas(lay().size(size, size), Sense::NONE, |p, _| if let Some(i) = &i { let r = p.rect(); p.image(i, r, 0.0, 1.0) });
}
pub use model::{logo as site_logo, name as site_name};

/// The window is asked to close: false keeps it while something is being sent, and asks the user.
pub fn closing(ui: &mut Ui, ctx: &mut Ctx) -> bool {
    let (go, open) = with(ctx, |hub, _| {
        let sending = hub.busy();
        if hub.leave || hub.updates.gone() || !sending && !sites::has_windows() { return (true, None); }
        (false, Some(Leave { sending, shut: false }))
    });
    if let Some(l) = open { ctx.open(Box::new(l)); ui.repaint(); ctx.waker.wake(); }
    go
}
/// "Something is still being sent": close anyway?
struct Leave { sending: bool, shut: bool }
impl Overlay for Leave {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut open = !self.shut;
        let (title, text) = (t(if self.sending { "share.leave.title" } else { "share.needsUser" }), t(if self.sending { "share.leave.text" } else { "share.leave.window" }));
        if ui.ask(&mut open, Question { title: &title, text: &text, yes: &t("share.leave.yes"), no: &t("share.leave.no"), danger: true }) {
            with(ctx, |hub, _| {
                hub.leave = true;
                if let Some(s) = &hub.share { for r in &s.rows { r.cancel(); } }
                hub.panel = dialog::Panel::default();
            });
            for s in sites::sites() { sites::close(s); }
            ui.command(Cmd::Close);
        }
        let shown = !self.shut;
        if !open && shown { self.shut = true; ui.repaint(); }
        shown
    }
    fn covers(&self) -> bool { false }
}
/// Where copies are kept.
fn clips(ctx: &Ctx) -> PathBuf { ctx.settings.clips() }
