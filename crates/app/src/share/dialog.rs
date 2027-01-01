//! Sharing: the clip with its cut in the middle, its words and choices beside it, the places on the sun's path under it, what happens at the foot.
use super::emoji::{self, Emoji};
use super::model::{Share, logo, name};
use super::phone::{self, Phone};
use super::preview::{Preview, facts};
use super::send::{End, Now, Row};
use super::{Hub, clips, logo_mark, with};
use crate::shell::{Ctx, Overlay, Task};
use rune_core::settings::SharePlatform as Site;
use rune_core::share_plan as rules;
use rune_core::text::{duration, ltr, t, tf};
use rune_share::prepare::{self, GIF_SECONDS, Prepared, To};
use rune_share::sites::{self, accounts};
use rune_share::{Job, files};
use rune_uikit::*;
use std::path::PathBuf;

/// Discord's mark (24 by 24) and its colour.
const DISCORD: &str = "M20.317 4.3698a19.7913 19.7913 0 00-4.8851-1.5152.0741.0741 0 00-.0785.0371c-.211.3753-.4447.8648-.6083 1.2495-1.8447-.2762-3.68-.2762-5.4868 0-.1636-.3933-.4058-.8742-.6177-1.2495a.077.077 0 00-.0785-.037 19.7363 19.7363 0 00-4.8852 1.515.0699.0699 0 00-.0321.0277C.5334 9.0458-.319 13.5799.0992 18.0578a.0824.0824 0 00.0312.0561c2.0528 1.5076 4.0413 2.4228 5.9929 3.0294a.0777.0777 0 00.0842-.0276c.4616-.6304.8731-1.2952 1.226-1.9942a.076.076 0 00-.0416-.1057c-.6528-.2476-1.2743-.5495-1.8722-.8923a.077.077 0 01-.0076-.1277c.1258-.0943.2517-.1923.3718-.2914a.0743.0743 0 01.0776-.0105c3.9278 1.7933 8.18 1.7933 12.0614 0a.0739.0739 0 01.0785.0095c.1202.099.246.1981.3728.2924a.077.077 0 01-.0066.1276 12.2986 12.2986 0 01-1.873.8914.0766.0766 0 00-.0407.1067c.3604.698.7719 1.3628 1.225 1.9932a.076.076 0 00.0842.0286c1.961-.6067 3.9495-1.5219 6.0023-3.0294a.077.077 0 00.0313-.0552c.5004-5.177-.8382-9.6739-3.5485-13.6604a.061.061 0 00-.0312-.0286zM8.02 15.3312c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9555-2.4189 2.157-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.9555 2.4189-2.1569 2.4189zm7.9748 0c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9554-2.4189 2.1569-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.946 2.4189-2.1568 2.4189Z";
const BLURPLE: Color = Color(0xFF5865F2);
/// How long "Copied" stays.
const COPIED: f64 = 1.8;

/// What went on the clipboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What { Clip, Gif, Link, Words, File }
/// A copy's size and cut: the one made last is taken again while they are the same.
type Cut = (u32, f64, f64, Vec<usize>);

/// The panel's own: gone when it closes.
#[derive(Default)]
pub struct Panel {
    preview: Option<Preview>,
    phone: Option<Phone>,
    phone_shut: bool,
    copy: Option<(What, Job<Prepared>, Cut)>,
    /// The clipboard can be held by another app for a moment: asked on a thread.
    putting: Task<(What, bool)>,
    copied: Option<(What, f64)>,
    ready: Option<(Cut, PathBuf)>,
    sizes: bool,
    /// A size was chosen here: only then does a cut too long for it say so.
    sized: bool,
    emoji: Emoji,
    /// The caption had the keyboard: an emoji goes where its caret is, else to the end.
    written: bool,
    discord: Option<Path>,
    /// The editor lies over it: the clip may come back changed.
    away: bool,
}
impl Drop for Panel { fn drop(&mut self) { if let Some((_, j, _)) = &self.copy { j.cancel(); } } }
impl Panel {
    pub fn busy(&self) -> bool { self.copy.is_some() || self.phone.as_ref().is_some_and(Phone::busy) }
    pub fn put(&mut self, waker: &Waker, what: What, f: impl FnOnce() -> bool + Send + 'static) { self.putting = Task::run(waker, move || (what, f())); }
    #[cfg(debug_assertions)]
    pub fn pretend(&mut self, s: &Share, ctx: &Ctx) {
        let mut p = Preview::new(s, &ctx.waker, true);
        let pic = |max| crate::demo::picture(&s.path, max).and_then(|i| Image::from_bgra(i.w, i.h, i.bgra));
        if let (Some(b), Some(i)) = (pic(1280), pic(192)) { p.pretend(b, vec![i; 10]); }
        self.preview = Some(p);
    }
    #[cfg(debug_assertions)]
    pub fn pretend_phone(&mut self, s: &Share, state: &str) { let mut p = Phone::pretend(vec![s.path.clone()], state); p.offer(s.link_make()); self.phone = Some(p); }

    /// What the threads brought.
    fn poll(&mut self, ui: &mut Ui, waker: &Waker) {
        if let Some((what, ok)) = self.putting.take() && ok { self.copied = Some((what, ui.time() + COPIED)); }
        if let Some((_, until)) = self.copied { let left = until - ui.time(); if left <= 0.0 { self.copied = None; } else { ui.repaint_after((left * 1000.0) as u32 + 5); } }
        let Some(r) = self.copy.as_ref().and_then(|c| c.1.result()) else { return };
        let Some((what, _, cut)) = self.copy.take() else { return };
        match r {
            Ok(p) => {
                if what == What::Clip { self.ready = Some((cut, p.path.clone())); }
                self.put(waker, what, move || files::copy_files(&[p.path]));
            }
            Err(e) if e.is_cancelled() => {}
            Err(e) => ui.toast(Toast::bad(t(e.key))),
        }
    }
    fn is(&self, what: What) -> bool { self.copied.is_some_and(|c| c.0 == what) }
    fn progress(&self, what: What) -> Option<f32> { self.copy.as_ref().filter(|c| c.0 == what).map(|c| c.1.progress()) }
}
fn cut_of(s: &Share, mb: u32) -> Cut { (mb, s.start, s.end, s.sound.clone()) }

pub struct Dialog { turn: u64, shut: bool }
impl Dialog { pub fn new(turn: u64) -> Dialog { Dialog { turn, shut: false } } }
impl Overlay for Dialog {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        with(ctx, |hub, ctx| {
            // A newer panel took over.
            if hub.turn != self.turn { return false; }
            hub.open = true;
            hub.frame(ui, ctx);
            let on = super::closing_dialog(&mut self.shut, ui, |ui, open, shut| hub.panel(ui, ctx, open, shut));
            if !on { hub.close(ctx); }
            on
        })
    }
    fn left(&mut self, ctx: &mut Ctx) { with(ctx, |hub, ctx| if hub.turn == self.turn { hub.close(ctx); }); }
}

impl Hub {
    fn close(&mut self, ctx: &mut Ctx) {
        self.open = false;
        self.panel = Panel::default();
        if let Some(s) = &self.share { remember(s, ctx); if !s.busy() { self.share = None; } }
    }
    fn panel(&mut self, ui: &mut Ui, ctx: &mut Ctx, open: &mut bool, shut: &mut bool) {
        let Hub { share: Some(s), panel: p, .. } = self else { *shut = true; return };
        if p.away && ctx.front { p.away = false; s.look_again(&ctx.waker); }
        if s.poll() { p.preview = s.ready().then(|| Preview::new(s, &ctx.waker, ctx.demo())); }
        if p.preview.is_none() && s.ready() && !ctx.demo() { p.preview = Some(Preview::new(s, &ctx.waker, false)); }
        p.poll(ui, &ctx.waker);
        if let Some(l) = p.phone.as_mut().and_then(Phone::link) { s.link = Some(l); }
        let was = (s.site, s.start, s.end);
        let _ = open;
        let window = ui.size();
        let sky = ui.theme.window_fill();
        ui.col(lay().fill().bg(sky), |ui| {
            let full = ui.window().fullscreen;
            ui.stack(lay().h(56.0).wide().drag_window(), |ui| {
                ui.row(lay().over().center(), |ui| { ui.text(Text::new(t(if s.picture { "share.titlePicture" } else { "share.where" })).size(20.0).bold()); });
                ui.row(lay().over().pads(18.0, 0.0, 0.0, 0.0), |ui| {
                    *shut |= ui.icon_button("arrow-left", &t("share.close")).clicked;
                    ui.spacer();
                    if !full { ui.caption_buttons(); }
                });
            });
            let free = !s.busy();
            // The clip in the middle with its words and choices beside it, as far as there is room; the places on the sun's path under it.
            let beside = window.x >= 860.0;
            let arc = orbit(window, s.picture);
            let tall = window.y - 56.0 - FOOT;
            let clip = ((tall - arc.tall - 122.0) * 16.0 / 9.0).clamp(190.0, 620.0).min(if beside { window.x - 580.0 } else { window.x - 80.0 });
            ui.scroll_id(Id::new("share body"), lay().grow().wide(), |ui| ui.col(lay().wide().min_h(tall).justify(Justify::Center), |ui| {
                ui.row(lay().wide().justify(Justify::Center).align(Align::Start).pad_xy(28.0, 0.0).gap(28.0), |ui| {
                    if beside { ui.col(lay().weight(1.0).min_w(0.0), |ui| if s.ready() { ui.enabled(free, |ui| words(ui, ctx, s, p)) }); }
                    ui.col(lay().w(clip.max(300.0)), |ui| the_clip(ui, ctx, s, p, free, clip));
                    if beside { ui.col(lay().weight(1.0).min_w(0.0), |ui| if s.ready() { ui.enabled(free, |ui| choices(ui, ctx, s)) }); }
                });
                if s.ready() {
                    ui.enabled(free, |ui| places(ui, ctx, s, p, &arc));
                    if !beside { ui.row(lay().wide().justify(Justify::Center), |ui| ui.col(lay().w((window.x - 56.0).min(560.0)), |ui| ui.enabled(free, |ui| { words(ui, ctx, s, p); choices(ui, ctx, s); ui.space(12.0); }))); }
                }
            }));
            ui.row(lay().h(FOOT).wide().justify(Justify::Center), |ui| ui.row(lay().w((window.x - 56.0).min(760.0)).gap(16.0), |ui| foot(ui, ctx, s, p)));
        });
        // Another place, or a shorter cut: the picture follows.
        if (s.site, s.start, s.end) != was && was.0 != s.site && let Some(v) = &mut p.preview { v.follow(ui, s); }
        self.phone_card(ui, ctx);
        if !ctx.front || self.panel.phone.is_some() { return; }
        if ui.take_key(vk::ESCAPE, Mods::NONE) { *shut = true; }
        if let (Some(s), Some(v)) = (&self.share, &mut self.panel.preview) && !s.busy() && ui.shortcut(vk::SPACE, Mods::NONE) { v.space(ui, s, &ctx.waker); }
    }
    fn phone_card(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let p = &mut self.panel;
        let mut shut = p.phone_shut;
        let on = super::closing_dialog(&mut shut, ui, |ui, open, shut| {
            *open &= p.phone.is_some();
            let Some(card) = &mut p.phone else { ui.modal(&mut false, phone::OPTIONS, |_| {}); return };
            ui.modal(open, phone::OPTIONS, |ui| *shut |= card.show(ui, &ctx.waker));
            *shut |= ctx.front && ui.take_key(vk::ESCAPE, Mods::NONE);
        });
        p.phone_shut = shut && p.phone.is_some();
        if !on { p.phone = None; p.phone_shut = false; }
    }
}
/// The choices stay for the next clip.
fn remember(s: &Share, ctx: &mut Ctx) { if ctx.settings.share != s.prefs { ctx.settings.share = s.prefs.clone(); ctx.saved(); } }

// ---------------------------------------------------------------- the clip

fn the_clip(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel, free: bool, wide: f32) {
    let Some(v) = &mut p.preview else {
        // Read soon, brought down from the cloud, or not to be read at all.
        let (back, ink) = (ui.theme.tile, ui.theme.on_video.fade(0.3));
        let broken = s.broken.is_some();
        ui.stack(lay().wide().aspect(16.0 / 9.0).max_h(400.0).radius(16.0).bg(back), |ui| {
            ui.canvas(lay().size(40.0, 40.0).float(Align::Center, Align::Center), Sense::NONE, |p, _| { let r = p.rect(); p.icon(if broken { "warning" } else { "video" }, r, ink); });
        });
        ui.space(14.0);
        return;
    };
    if ui.row(lay().wide().justify(Justify::Center), |ui| ui.col(lay().w(wide), |ui| v.picture(ui, s, free, &ctx.waker, ctx.demo()))) {
        // The file is let go of, so that it can be replaced by its edit.
        p.away = true;
        p.preview = None;
        ctx.open_editor(&s.path);
        return;
    }
    if s.picture { ui.space(14.0); return; }
    ui.space(10.0);
    v.trim(ui, s, free);
    ui.space(10.0);
    facts(ui, s);
    ui.space(14.0);
}
/// Beside the clip: how it stands and what is heard.
fn choices(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share) {
    if s.names.len() > 1 { sound(ui, s); ui.space(18.0); }
    if !s.picture { upright(ui, s); }
    premium(ui, ctx, s);
}
/// The words that go with it, and what a copy or a link has to say.
fn words(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel) {
    if s.site == Some(Site::All) { label(ui, &t("share.all")); ui.space(8.0); picks(ui, s); }
    if s.site == Some(Site::Streamable) { ui.caption(&t("share.link.note")); }
    if !s.picture { kept_link(ui, ctx, s, p); }
    too_long(ui, s, p);
    caption(ui, ctx, s, p);
}
fn upright(ui: &mut Ui, s: &mut Share) {
    if s.site.is_none_or(|x| x == Site::Streamable) { return; }
    {
        let mut on = s.vertical();
        let words = t("share.vertical");
        ui.row(lay().min_h(34.0).gap(12.0), |ui| {
            ui.text_in(Text::new(words.as_str()).semi(), lay().grow());
            let r = ui.toggle(&mut on);
            ui.name(r.id, &words, Role::Toggle);
            if r.changed { s.set_vertical(on); }
        });
        if on {
            ui.space(8.0);
            ui.grid(2, lay().gap(8.0), |ui| for (back, icon, words) in [(false, "crop", "share.vertical.crop"), (true, "drop-half", "share.vertical.blur")] {
                let chosen = s.prefs.vertical_background == back;
                let r = ui.key(words, |ui| tile(ui, chosen, lay().h(42.0).pad_xy(10.0, 0.0), true, |ui, _| {
                    let c = if chosen { ui.theme.accent_text } else { ui.theme.text2 };
                    ui.icon(icon, 18.0, c);
                    ui.text(Text::new(t(words)).size(12.5).medium());
                }));
                if words == "share.vertical.crop" { ui.tip(&r, t("share.verticalTip")); }
                if r.clicked { s.prefs.vertical_background = back; s.edited(); }
            });
        }
    }
}

/// A choice: darker than the panel, ringed in the accent when chosen. The closure gets its fill.
fn tile(ui: &mut Ui, chosen: bool, l: Lay, across: bool, f: impl FnOnce(&mut Ui, Color)) -> Response {
    let sense = Sense::CLICK | Sense::FOCUS | Sense::DRAG;
    let write = |ui: &mut Ui, r: &Response| {
        let (h, on, p) = (ui.fade(r.id.with("h"), r.hovered), ui.fade(r.id.with("on"), chosen), ui.anim(r.id.with("p"), (r.down && r.hovered) as u8 as f32, 90.0));
        let th = &ui.theme;
        let fill = th.field.mix(th.card_hover, h * (1.0 - p)).mix(th.timeline_chosen, on);
        let line = th.stroke.mix(th.accent_text, on);
        ui.under(|p| { let b = p.rect(); p.fill(b, 16.0, fill); p.stroke(b, 16.0, 1.5, line); });
        f(ui, fill);
    };
    let l = l.radius(16.0).center();
    if across { ui.sensed_row(l.gap(12.0), sense, write) } else { ui.sensed_col(l.gap(8.0), sense, write) }
}
/// A choice of several that go together: a small pill.
fn pill(ui: &mut Ui, on: bool, words: &str, mark: impl FnOnce(&mut Ui, Color)) -> Response {
    let r = ui.sensed_row(lay().fit().h(32.0).pad_xy(11.0, 0.0).gap(8.0).radius(16.0).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let (h, k) = (ui.fade(r.id.with("h"), r.hovered), ui.fade(r.id.with("on"), on));
        let th = &ui.theme;
        let (fill, line, ink) = (th.field.mix(th.card_hover, h).mix(th.timeline_chosen, k), th.stroke.mix(th.control_stroke, k), th.text2.mix(th.text, h.max(k)));
        ui.under(|p| { let b = p.rect(); p.fill(b, 16.0, fill); p.stroke(b, 16.0, 1.0, line); });
        mark(ui, ink);
        if !words.is_empty() { ui.text(Text::new(words).size(12.5).medium().color(ink)); }
    });
    ui.name(r.id, words, Role::Choice);
    r
}
fn label(ui: &mut Ui, words: &str) { ui.text(Text::new(words).semi().muted()); }

// ---------------------------------------------------------------- the places

/// How low the foot is.
const FOOT: f32 = 84.0;
fn orbit(window: Vec2, picture: bool) -> Orbit {
    Orbit::new((window.x - 24.0).min(1240.0), if picture { 6 } else { 9 }, 118.0, if window.y < 580.0 { 18.0 } else { 66.0 }, if window.y < 580.0 { (42.0, 54.0) } else { (54.0, 72.0) }, 34.0)
}
/// A round mark with a sign on it; a ring while something is made, a tick when it is there.
fn mark(ui: &mut Ui, size: f32, sign: &str, k: Option<f32>, done: bool) {
    if let Some(k) = k { ui.progress_ring(k, size); return; }
    let th = &ui.theme;
    let (disc, ink) = if done { (th.success, th.panel_solid.opaque()) } else { (th.flyout_raised, th.text) };
    ui.canvas(lay().size(size, size), Sense::NONE, |p, _| {
        let r = p.rect();
        p.circle(r.center(), size / 2.0, disc);
        if !done && sign == "GIF" { p.text(r, Text::new("GIF").size(size * 0.28).bold().center().ltr().color(ink)); } else { p.icon(if done { "check" } else { sign }, Rect::around(r.center(), size * 0.44, size * 0.44), ink); }
    });
}
fn places(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel, o: &Orbit) {
    let sites: &[Site] = if s.picture { &[Site::Instagram, Site::TikTok, Site::X] } else { &[Site::YouTube, Site::Instagram, Site::TikTok, Site::X] };
    let (mut to, mut n) = (None, 0);
    ui.row(lay().wide().justify(Justify::Center), |ui| o.show(ui, |ui| {
        for &site in sites {
            let words = name(site);
            if o.one(ui, n, &words, &words, 12.5, s.site == Some(site), |ui, z, _| if let Some(l) = logo(site) { logo_mark(ui, l, z); }).clicked { to = Some(site); }
            n += 1;
        }
        let words = t("share.all");
        let r = o.one(ui, n, &words, &words, 12.5, s.site == Some(Site::All), |ui, z, _| {
            let marks = [Site::X, Site::TikTok, Site::Instagram].map(|x| logo(x).and_then(|l| ui.asset(l, 128)));
            let (disc, small) = (ui.theme.flyout_raised, z * 0.44);
            ui.canvas(lay().size(z, z), Sense::NONE, |q, _| {
                let c = q.rect().center();
                q.circle(c, z / 2.0, disc);
                for (n, (x, y)) in [(0.0, -0.2), (-0.2, 0.14), (0.2, 0.14)].into_iter().enumerate() { if let Some(i) = &marks[n] { q.image(i, Rect::around(c + vec2(x * z, y * z), small, small), 0.0, 1.0); } }
            });
        });
        if r.clicked { to = Some(Site::All); }
        n += 1;
        if !s.picture {
            // Some languages say how long it lasts in brackets: there is no room for that under it.
            let words = t("share.link");
            let short = words.split(['(', '（']).next().unwrap_or(&words).trim();
            let r = o.one(ui, n, &words, short, 12.5, s.site == Some(Site::Streamable), |ui, z, _| { ui.canvas(lay().size(z, z), Sense::NONE, |q, _| {
                if p.discord.is_none() { p.discord = q.svg(DISCORD); }
                q.circle(q.rect().center(), z / 2.0, BLURPLE);
                if let Some(d) = &p.discord { q.path(d, vec2(z * 0.23, z * 0.23), z * 0.54 / 24.0, Color::WHITE); }
            }); });
            if r.clicked { to = Some(Site::Streamable); }
            n += 1;
        }
        let words = t("share.phone");
        if o.one(ui, n, &words, &words, 12.5, false, |ui, z, _| mark(ui, z, "device-mobile", None, false)).clicked { send_to_phone(ctx, s, p); }
        copy_place(ui, ctx, s, p, o, n + 1);
        if !s.picture { gif_place(ui, ctx, s, p, o, n + 2); }
    }));
    if let Some(site) = to { s.choose(site); }
}
/// Everywhere: which sites.
fn picks(ui: &mut Ui, s: &mut Share) {
    let mut hit = None;
    ui.wrap(lay().gap(6.0).align(Align::Center), |ui| for (n, site) in rules::EVERYWHERE.into_iter().enumerate() {
        let on = s.picks[n];
        if ui.key(n, |ui| pill(ui, on, &name(site), |ui, c| { ui.canvas(lay().size(14.0, 14.0), Sense::NONE, |p, _| { let r = p.rect(); if on { p.icon("check", r, c); } else { p.ring(r.center(), 6.0, 1.5, c.fade(0.6)); } }); })).clicked { hit = Some(n); }
    });
    if let Some(n) = hit { s.picks[n] = !s.picks[n]; s.fit(); s.edited(); }
}
/// The clip's live link, made before: to copy again.
fn kept_link(ui: &mut Ui, ctx: &Ctx, s: &Share, p: &mut Panel) {
    let Some(l) = &s.link else { return };
    let days = l.expires.saturating_sub(now()) as f64 / 86400.0;
    let at = crate::clips::local(l.expires as i64 * 1000);
    let until = if days < 0.6 { format!("{}:{:02}", at.hour, at.minute) } else { format!("{}/{} {}:{:02}", at.day, at.month, at.hour, at.minute) };
    ui.space(6.0);
    ui.row(lay().gap(10.0).pads(4.0, 0.0, 0.0, 0.0), |ui| {
        let part = ltr(&format!("{}–{}", duration(l.start as u64), duration(l.end as u64)));
        ui.text_in(Text::new(tf("share.link.saved", &[&part, &ltr(&until)])).size(12.0).muted().wrap(), lay().grow());
        if ui.icon_toggle(if p.is(What::Link) { "check" } else { "copy" }, &t("share.copyLink"), 32.0, p.is(What::Link)).clicked { let url = l.url.clone(); p.put(&ctx.waker, What::Link, move || files::copy_text(&url)); }
    });
}
fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

fn send_to_phone(ctx: &Ctx, s: &Share, p: &mut Panel) {
    if ctx.demo() { return; }
    if let Some(v) = &mut p.preview { v.pause(); }
    // Whole and playable: the file itself.
    let part = if s.picture || s.is_the_copy(0) { None } else { s.copy(0, To::Phone) };
    p.phone = Some(Phone::one(s.path.clone(), part, s.link_make(), &ctx.waker));
}

fn copy_words(rest: &str, k: Option<f32>, done: bool) -> String { match k { Some(k) => format!("{} {}", t("share.cancel"), ltr(&format!("{}%", (k * 100.0) as u32))), None if done => t("share.copied"), None => rest.into() } }

fn copy_place(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel, o: &Orbit, n: usize) {
    let (k, done) = (p.progress(What::Clip), p.is(What::Clip));
    let r = o.one(ui, n, &t("share.copy"), &copy_words(&t("share.copy"), k, done), 12.5, false, |ui, z, _| mark(ui, z, "copy", k, done));
    if !p.sizes { ui.tip(&r, t("share.copyTip")); }
    if r.drag_started { drag_out(ui, ctx, s, p); }
    if r.clicked {
        if k.is_some() { if let Some((_, j, _)) = &p.copy { j.cancel(); } }
        else if s.picture { let f = s.path.clone(); p.put(&ctx.waker, What::Clip, move || files::copy_picture(&f)); }
        else { p.sizes = !p.sizes; }
    }
    let mut size = None;
    ui.menu(&r, &mut p.sizes, Side::AboveCenter, |m| for (mb, what) in rules::COPY_SIZES {
        let words = if mb == 0 { t("share.copyOriginal") } else { ltr(&tf("share.copyMb", &[&mb.to_string()])) };
        if m.item_keys("", &words, what, true) { size = Some(mb); }
    });
    if let Some(mb) = size {
        (p.sized, s.prefs.copy_mb) = (true, mb);
        ctx.settings.share.copy_mb = mb;
        ctx.saved();
        copy(ctx, s, p);
    }
}
/// The cut on the clipboard at the size chosen; one too long for it waits for a shorter cut.
fn copy(ctx: &Ctx, s: &Share, p: &mut Panel) {
    let mb = s.prefs.copy_mb;
    if ctx.demo() || p.copy.is_some() || s.too_long(mb).is_some() { return; }
    if s.is_the_copy(mb) { let f = s.path.clone(); p.put(&ctx.waker, What::Clip, move || files::copy_files(&[f])); return; }
    let Some(m) = s.copy(mb, To::Shared { clips: clips(ctx), mb }) else { return };
    make(ctx, p, What::Clip, prepare::make(m), cut_of(s, mb));
}
fn make(ctx: &Ctx, p: &mut Panel, what: What, job: Job<Prepared>, cut: Cut) {
    let w = ctx.waker.clone();
    job.on_change(move || w.wake());
    p.copy = Some((what, job, cut));
}
/// Into Discord, a chat, a folder: the copy made last while it is still this cut, else the clip; one that plays nowhere else is
/// made first, for the next drag.
fn drag_out(ui: &mut Ui, ctx: &Ctx, s: &Share, p: &mut Panel) {
    let cut = cut_of(s, s.prefs.copy_mb);
    match &p.ready {
        Some((c, f)) if *c == cut => ui.drag_files_out(vec![f.clone()]),
        _ if s.drags_as_it_is() => ui.drag_files_out(vec![s.path.clone()]),
        _ => copy(ctx, s, p),
    }
}
fn gif_place(ui: &mut Ui, ctx: &Ctx, s: &Share, p: &mut Panel, o: &Orbit, n: usize) {
    let (k, done) = (p.progress(What::Gif), p.is(What::Gif));
    let free = p.copy.is_none() || k.is_some();
    let r = ui.enabled(free, |ui| o.one(ui, n, "GIF", &copy_words("GIF", k, done), 12.5, false, |ui, z, _| mark(ui, z, "GIF", k, done)));
    ui.tip(&r, tf("share.gifTip", &[&(GIF_SECONDS as u32).to_string()]));
    if !r.clicked || ctx.demo() { return; }
    if k.is_some() { if let Some((_, j, _)) = &p.copy { j.cancel(); } return; }
    make(ctx, p, What::Gif, prepare::gif(&s.path, s.start, s.end, &clips(ctx)), cut_of(s, 0));
}
fn too_long(ui: &mut Ui, s: &mut Share, p: &Panel) {
    let mb = s.prefs.copy_mb;
    let Some(most) = s.too_long(mb).filter(|_| p.sized) else { return };
    ui.space(8.0);
    let size = ltr(&tf("share.copyMb", &[&mb.to_string()]));
    let c = ui.theme.warning;
    ui.row(lay().gap(10.0).pads(4.0, 0.0, 0.0, 0.0), |ui| {
        ui.icon("warning", 16.0, c);
        ui.text_in(Text::new(tf("share.copyTooLong", &[&(most as u64).to_string(), &size])).size(12.0).wrap(), lay().grow());
        if Button::new(&t("share.trimToFit")).small().show(ui).clicked { s.trim_to(most); }
    });
}

// ---------------------------------------------------------------- the words, the sound

fn sound(ui: &mut Ui, s: &mut Share) {
    label(ui, &t("viewer.sound"));
    ui.space(8.0);
    let mut hit = None;
    ui.wrap(lay().gap(6.0), |ui| {
        for n in 0..s.names.len() {
            let on = s.sound.contains(&n);
            let icon = match s.names[n].as_str() { _ if n == 0 => "speaker-high", "Game" => "game-controller", "Microphone" => "microphone", "Discord" => "chats-circle", _ => "waveform" };
            let words = s.track_name(n);
            if ui.key(n, |ui| pill(ui, on, &words, |ui, c| { ui.icon(icon, 15.0, c); })).clicked { hit = Some(n); }
        }
        let r = ui.key("none", |ui| pill(ui, s.sound.is_empty(), "", |ui, c| { ui.icon("speaker-slash", 15.0, c); }));
        let words = t("share.noSound");
        ui.name(r.id, &words, Role::Choice);
        ui.tip(&r, words);
        if r.clicked { s.sound.clear(); s.edited(); }
    });
    if let Some(n) = hit { s.press_track(n); }
}
/// Only where it changes something: a clip or a text longer than X takes without it.
fn premium(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share) {
    let x = s.site == Some(Site::X) || s.site == Some(Site::All) && s.picks[0];
    if !x || !(s.premium() || s.seconds() > rules::spec(Site::X, false).seconds || rules::caption_fit(Site::X, false, &s.caption).is_some_and(|f| !f.fits())) { return; }
    ui.space(12.0);
    let words = t("share.premium");
    let mut on = s.premium();
    let r = ui.row(lay().min_h(34.0).gap(12.0), |ui| { ui.text_in(Text::new(words.as_str()).semi(), lay().grow()); ui.toggle(&mut on) });
    ui.name(r.id, &words, Role::Toggle);
    ui.tip(&r, t("share.premiumTip"));
    if r.changed { s.prefs.x_premium = Some(on); ctx.settings.share.x_premium = Some(on); ctx.saved(); s.fit(); s.edited(); }
}
fn caption(ui: &mut Ui, ctx: &Ctx, s: &mut Share, p: &mut Panel) {
    if !s.has_caption() { return; }
    ui.row(lay().gap(10.0), |ui| {
        label(ui, &t("share.caption"));
        ui.spacer();
        if let Some((_, f)) = s.caption_fit() && f.used * 10 >= f.most * 6 { let c = if f.used > f.most { ui.theme.warning } else { ui.theme.text2 }; ui.text(Text::new(format!("{} / {}", f.used, f.most)).size(12.0).mono().ltr().color(c)); }
    });
    ui.space(8.0);
    ui.row(lay().gap(8.0).align(Align::Start), |ui| {
        let line = Id::new("share caption line");
        let lit = *ui.state::<bool>(line);
        let k = ui.fade(line.with("f"), lit);
        let (bg, stroke) = (ui.theme.field, ui.theme.stroke_strong.mix(ui.theme.accent_text, k));
        let (mut field, mut smiley) = (Response::default(), Response::default());
        ui.row(lay().grow().radius(14.0).bg(bg).stroke(stroke, 1.0 + 0.5 * k).pads(13.0, 0.0, 4.0, 0.0).gap(4.0).min_h(40.0), |ui| {
            ui.col(lay().grow().pads(0.0, 10.0, 0.0, 10.0), |ui| field = TextField::new(&mut s.caption).bare().rows(1, 4).name(&t("share.caption")).show(ui));
            smiley = ui.icon_toggle("smiley", &t("share.emoji"), 32.0, p.emoji.open);
        });
        if field.focused != lit { *ui.state::<bool>(line) = field.focused; ui.repaint(); }
        p.written |= field.focused;
        if field.changed { s.edited(); }
        if smiley.clicked { p.emoji.open = !p.emoji.open; }
        if let Some(e) = p.emoji.show(ui, &smiley) {
            if p.written && !ctx.demo() { ui.focus(field.id); emoji::type_into(ui.window(), e); } else { s.caption.push_str(e); }
            s.edited();
        }
        let done = p.is(What::Words);
        if ui.icon_toggle(if done { "check" } else { "copy" }, &t("share.copyCaption"), 40.0, done).clicked { let w = s.caption.clone(); p.put(&ctx.waker, What::Words, move || files::copy_text(&w)); }
    });
}

// ---------------------------------------------------------------- the foot: what comes out, how far it is, how it ended

fn foot(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel) {
    if let Some(why) = s.broken {
        let (retry, warning) = (t("share.tryAgain"), ui.theme.warning);
        ended(ui, "warning", warning, &t(if s.picture { "share.titlePicture" } else { "share.failed" }), &t(why));
        if ui.button(&retry).clicked { p.preview = None; s.look_again(&ctx.waker); }
        return;
    }
    if !s.ready() {
        let c = ui.theme.accent;
        ui.spinner(20.0, c);
        if s.away() { ui.text_in(Text::new(t("share.opening.cloud")).muted().wrap(), lay().grow()); }
        return;
    }
    if s.rows.len() > 1 { return many(ui, ctx, s); }
    match s.rows.first().map(|r| (r.order.site, r.now())) {
        None => choosing(ui, ctx, s, p),
        Some((_, Now::Making(k))) => {
            ui.col(lay().grow().gap(8.0), |ui| { ui.text(Text::new(tf("share.preparing", &[&((k * 100.0) as u32).to_string()])).muted()); ui.progress(k); });
            if ui.button(&t("share.cancel")).clicked { s.rows[0].cancel(); }
        }
        Some((site, Now::Posting { status, done })) => {
            let c = ui.theme.accent;
            // An upload that says how far it is shows that; a site's own page does not.
            if done > 0.0 { ui.progress_ring(done, 24.0); } else { ui.spinner(22.0, c); }
            ui.text_in(Text::new(t(if status.is_empty() { "share.pub.opening" } else { status })).muted().wrap(), lay().grow());
            if site != Site::Streamable && ui.button(&t("share.showWindow")).clicked { sites::reveal(site); }
            if ui.button(&t("share.cancel")).clicked { s.rows[0].cancel(); }
        }
        // As it was before.
        Some((_, Now::Ended(End::Cancelled))) => { s.rows.clear(); choosing(ui, ctx, s, p); }
        Some((site, Now::Ended(end))) => over(ui, ctx, s, p, site, end),
    }
}
fn choosing(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel) {
    ui.col(lay().grow().gap(3.0), |ui| {
        if let Some(why) = s.trouble() { let c = ui.theme.warning; ui.row(lay().gap(8.0), |ui| { ui.icon("warning", 16.0, c); ui.text_in(Text::new(why).color(c).wrap(), lay().grow()); }); return; }
        if let Some((plan, _)) = s.plan() {
            ui.text(Text::new(format!("{}×{} · {} {}", plan.width, plan.height, plan.fps.round(), t("unit.fps"))).size(12.5).ltr());
        }
        let mut words = s.limits().unwrap_or_default();
        if s.site.is_some_and(|x| x != Site::Streamable) && s.windows && s.targets().iter().any(|&x| !s.signed.has(x)) { if !words.is_empty() { words.push_str(if words.ends_with(['.', '。']) { " " } else { " · " }); } words.push_str(&t("share.signInOnce")); }
        if !words.is_empty() { ui.text(Text::new(words).size(12.0).muted().lines(3)); }
    });
    let words = s.go_label();
    if Button::new(&words).icon("share-fat").primary().large().enabled(s.can_go()).show(ui).clicked && !ctx.demo() {
        if let Some(v) = &mut p.preview { v.pause(); }
        s.go(&ctx.waker);
        remember(s, ctx);
    }
}
/// A round mark, a line and what it means.
fn ended(ui: &mut Ui, icon: &str, c: Color, title: &str, about: &str) {
    ui.canvas(lay().size(34.0, 34.0), Sense::NONE, |p, _| { let m = p.rect().center(); p.circle(m, 17.0, c.fade(0.16)); p.icon(icon, Rect::around(m, 18.0, 18.0), c); });
    ui.col(lay().grow().gap(2.0), |ui| {
        ui.text(Text::new(title).semi().wrap());
        if !about.is_empty() { ui.text(Text::new(about).size(12.0).muted().lines(3)); }
    });
}
fn over(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share, p: &mut Panel, site: Site, end: End) {
    let (good, warning) = (ui.theme.success, ui.theme.warning);
    let link = site == Site::Streamable;
    match &end {
        End::Posted(_) if link => ended(ui, "check", good, &t("share.link.copied"), &t("share.link.hint")),
        End::Posted(_) => ended(ui, "check", good, &tf("share.posted", &[&name(site)]), &t(if site == Site::TikTok { "share.posted.tiktok" } else { "share.posted.hint" })),
        End::Needs => ended(ui, "warning", warning, &t("share.needsUser"), &t("share.pub.manual")),
        End::Browser => ended(ui, "arrow-square-out", good, &t("share.own.title"), &tf("share.own.hint", &[&name(site)])),
        End::Failed { key, posting } => ended(ui, "warning", warning, &t(if *posting { "share.failedPost" } else { "share.failed" }), &t(key)),
        End::Cancelled => {}
    }
    if let End::Failed { key, .. } = end {
        if key == "share.err.tooLong" {
            if ui.button(&t("share.trimToFit")).clicked { let most = s.clip.as_ref().map_or(0.0, |c| rules::seconds_that_fit(&s.spec(), c.width, c.height, s.vertical())); let most = most.min(0.9 * s.length()); s.rows.clear(); s.trim_to(most); }
            return;
        }
        if ui.button(&t("share.retry")).clicked { s.rows.clear(); return; }
        if ui.primary(&t("share.tryAgain")).clicked { s.retry(0, &ctx.waker); }
        return;
    }
    if let Some(f) = s.rows.first().and_then(Row::file) {
        if ui.icon_button("folder-open", &t("share.showFile")).clicked { files::reveal(&f); }
        let done = p.is(What::File);
        if ui.icon_toggle(if done { "check" } else { "copy" }, &t("share.copyFile"), 36.0, done).clicked { p.put(&ctx.waker, What::File, move || files::copy_files(&[f])); }
    }
    match end {
        End::Posted(Some(url)) if link => {
            if ui.icon_button("arrow-square-out", &tf("share.openAgain", &[&name(site)])).clicked { rune_win::open(&url); }
            let done = p.is(What::Link);
            if Button::new(&t(if done { "share.copied" } else { "share.copyLink" })).icon(if done { "check" } else { "copy" }).primary().large().show(ui).clicked { p.put(&ctx.waker, What::Link, move || files::copy_text(&url)); }
        }
        End::Needs => if Button::new(&t("share.showWindow")).icon("app-window").primary().large().show(ui).clicked && !sites::reveal(site) { rune_win::open(accounts::home(site)); },
        End::Posted(url) => {
            let words = if url.is_some() { t("share.openPost") } else { tf("share.openAgain", &[&name(site)]) };
            if Button::new(&words).icon("arrow-square-out").primary().large().show(ui).clicked { rune_win::open(url.as_deref().unwrap_or(accounts::home(site))); }
        }
        _ => {}
    }
}
/// Everywhere: a card for each site, while it goes and after.
fn many(ui: &mut Ui, ctx: &mut Ctx, s: &mut Share) {
    let all: Vec<(Site, Now)> = s.rows.iter().map(|r| (r.order.site, r.now())).collect();
    let mut again = None;
    ui.grid(all.len() as u32, lay().grow().gap(8.0), |ui| for (n, (site, now)) in all.iter().enumerate() { ui.key(n, |ui| {
        let site = *site;
        let th = &ui.theme;
        let (words, dot, act, tip) = match now {
            Now::Making(k) if *k <= 0.0 => (t("share.job.waiting"), th.control_stroke, "", ""),
            Now::Making(k) => (tf("share.job.preparing", &[&((k * 100.0) as u32).to_string()]), th.accent_text, "", ""),
            // X's window is up for its Post and says so itself: the narrow card says it short.
            Now::Posting { status, .. } => (t(match *status { "share.pub.pressPost" => "share.job.pressPost", "" => "share.pub.opening", x => x }), th.accent_text, "share.job.show", ""),
            Now::Ended(End::Posted(_)) => (t("share.job.posted"), th.success, "share.job.open", ""),
            Now::Ended(End::Needs) => (t("share.job.needsUser"), th.warning, "share.job.finish", ""),
            Now::Ended(End::Browser) => (t("share.job.needsUser"), th.warning, "share.job.open", "share.own.title"),
            Now::Ended(End::Failed { key, .. }) => (t("share.job.failed"), th.warning, "share.tryAgain", *key),
            Now::Ended(End::Cancelled) => (t("share.job.cancelled"), th.control_stroke, "", ""),
        };
        let bg = th.field;
        let r = ui.sensed_row(lay().h(52.0).pads(11.0, 0.0, 8.0, 0.0).gap(10.0).radius(16.0).bg(bg), Sense::HOVER, |ui, _| {
            if let Some(l) = logo(site) { logo_mark(ui, l, 28.0); }
            ui.col(lay().grow().gap(1.0), |ui| {
                ui.text(Text::new(name(site)).semi());
                ui.row(lay().gap(6.0), |ui| { ui.canvas(lay().size(7.0, 7.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 3.5, dot); }); ui.text_in(Text::new(words.as_str()).size(12.0).muted(), lay().grow()); });
            });
            if !act.is_empty() && Button::new(&t(act)).small().show(ui).clicked {
                match now {
                    Now::Ended(End::Failed { .. }) => again = Some(n),
                    Now::Ended(End::Posted(url)) => rune_win::open(url.as_deref().unwrap_or(accounts::home(site))),
                    Now::Ended(End::Browser) => rune_win::open(accounts::home(site)),
                    _ => if !sites::reveal(site) && matches!(now, Now::Ended(_)) { rune_win::open(accounts::home(site)); },
                }
            }
        });
        ui.tip(&r, if tip.is_empty() { words } else { t(tip) });
    }) });
    if let Some(n) = again { s.retry(n, &ctx.waker); }
    if s.busy() { if ui.button(&t("share.cancel")).clicked { for r in &s.rows { r.cancel(); } } }
    else if all.iter().all(|x| matches!(x.1, Now::Ended(End::Cancelled))) { s.rows.clear(); }
}
