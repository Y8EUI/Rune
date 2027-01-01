//! The explanation: the page goes dark, and a light walks from one thing to the next with a card beside it that says what it is.
//! By the button on the bar it explains the page that shows; after the first start it walks through the pages that matter most.
use crate::shell::{Ctx, Overlay, PageId};
use rune_core::text::{count, duration, ltr, t, tf};
use rune_uikit::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What { Page(PageId), Editor }
/// What is pointed at (its name on the page: a mark, or the key of its words), what it is called, what is said of it.
type Step = (&'static str, &'static str, &'static str);
fn steps(w: What) -> &'static [Step] {
    use PageId::*;
    match w {
        What::Page(Status) => &[
            ("#save", "status.saveNow", "welcome.text"), ("status.record", "status.record", "tour.record"), ("status.shot", "status.shot", "tour.shot"), ("home.pause", "home.pause", "tour.pause"),
            ("capture.length", "capture.length", "tour.length"), ("#nav.clips", "nav.clips", "tour.library"), ("#nav.editor", "nav.editor", "tour.editor"), ("#nav.settings", "nav.settings", "tour.settings"),
            ("#explain", "tour.explain", "tour.button"),
        ],
        What::Page(Library) => &[("#kinds", "nav.clips", "tour.kinds"), ("#find", "picker.search", "tour.find"), ("#clip", "clips.play", "tour.clip")],
        What::Page(Quality) => &[
            ("#sentence", "nav.quality", "tour.sentence"), ("#result", "quality.result", "tour.cost"), ("quality.onCpu", "quality.onCpu", "quality.onCpuTip"), ("quality.bitrate", "quality.bitrate", "quality.bitrateTip"),
            ("quality.ease", "quality.ease", "quality.easeTip"), ("quality.hdr", "quality.hdr", "quality.hdrTip"), ("quality.encoderPreset", "quality.encoderPreset", "quality.encoderPresetTip"),
        ],
        What::Page(Capture) => &[
            ("#what", "capture.cardWhat", "tour.what"), ("capture.monitor", "capture.monitor", "tour.monitor"), ("capture.everyScreen", "capture.everyScreen", "capture.everyScreenTip"),
            ("general.onlyGames", "general.onlyGames", "welcome.onlyGamesTip"), ("capture.cursor", "capture.cursor", "tour.cursor"), ("capture.camera", "capture.camera", "tour.camera"),
        ],
        What::Page(Replay) => &[
            ("capture.replay", "capture.replay", "tour.replay"), ("#length", "capture.length", "tour.length"), ("capture.onDisk", "capture.onDisk", "capture.onDiskTip"), ("capture.quick", "capture.quick", "capture.quickTip"),
            ("capture.fresh", "capture.fresh", "tour.fresh"),
        ],
        What::Page(Audio) => &[
            ("#apart", "nav.audio", "tour.apart"), ("#source", "audio.cardSources", "tour.source"), ("#add", "audio.add", "tour.add"), ("audio.noise", "audio.noise", "audio.noiseTip"),
            ("audio.separate", "audio.separate", "audio.separateTip"), ("audio.bitrate", "audio.bitrate", "audio.bitrateTip"),
        ],
        What::Page(Hotkeys) => &[
            ("hotkeys.save", "hotkeys.save", "hotkeys.how"), ("hotkeys.quick", "hotkeys.quick", "capture.quickTip"), ("#lengths", "hotkeys.addLength", "tour.lengths"), ("hotkeys.toggle", "home.pause", "tour.pause"),
            ("hotkeys.mark", "hotkeys.mark", "hotkeys.markTip"), ("hotkeys.record", "hotkeys.record", "tour.record"), ("hotkeys.screenshot", "hotkeys.screenshot", "tour.shot"),
        ],
        What::Page(SmartSave) => &[("voice.enable", "voice.enable", "tour.voice"), ("voice.phrase", "voice.phrase", "tour.phrase"), ("voice.sensitivity", "voice.sensitivity", "voice.sensitivityTip")],
        What::Page(Storage) => &[
            ("#folder", "saving.folder", "tour.folder"), ("general.cloud", "general.cloud", "general.cloudTip"), ("general.freeLocal", "general.freeLocal", "general.freeLocalTip"),
            ("saving.perApp", "saving.perApp", "tour.sorted"), ("saving.limit", "saving.limit", "saving.limitTip"), ("general.sound", "general.sound", "tour.sound"), ("general.toast", "general.toast", "tour.card"),
        ],
        What::Page(Accounts) => &[("#sites", "nav.connections", "accounts.subtitle"), ("accounts.clear", "accounts.clear", "accounts.clearAbout")],
        What::Page(General) => &[
            ("general.cardTheme", "general.cardTheme", "general.themeTip"), ("general.startup", "general.startup", "general.startupTip"), ("status.report", "status.report", "general.reportTip"),
            ("general.reset", "general.reset", "general.resetTip"),
        ],
        What::Page(Edits) => &[("#edit", "edits.title", "tour.edits"), ("#another", "edits.another", "tour.editor"), ("#goOn", "edits.goOn", "tour.edits")],
        What::Page(About) => &[("general.checkUpdates", "general.checkUpdates", "update.about")],
        What::Editor => &[
            ("#tools", "nav.editor", "tour.tools"), ("#line", "keys.timeline", "tour.line"), ("#mode", "editor.look.simple", "tour.mode"), ("#export", "export.button", "tour.export"),
        ],
    }
}
fn said(ctx: &Ctx, key: &str) -> String {
    let (h, s) = (&ctx.settings.hotkeys, ctx.settings.replay.seconds as u64);
    if key == "tour.mode" { return tf(key, &[&t("editor.look.simple"), &t("editor.look.advanced")]); }
    if key != "welcome.text" { return t(key); }
    if h.save.is_empty() { return t("welcome.textNoKey"); }
    tf(key, &[&ltr(&h.save), &if s >= 60 && s.is_multiple_of(60) { count("count.minutes", s / 60) } else { ltr(&duration(s)) }])
}

/// The button on the bar. Whether it was pressed.
pub fn button(ui: &mut Ui) -> bool {
    let words = t("tour.explain");
    let r = ui.icon_toggle("question", &words, 34.0, false).tip(ui, words).marked(ui, "#explain");
    r.clicked
}
pub fn open(w: What) -> Box<dyn Overlay> { Box::new(Tour { left: vec![], ..Tour::of(w) }) }
/// After the first start.
pub fn first() -> Box<dyn Overlay> { Box::new(Tour { first: true, left: vec![PageId::Replay, PageId::Quality], ..Tour::of(What::Page(PageId::Status)) }) }

struct Tour { what: What, /** The pages that come after, the next one last. */ left: Vec<PageId>, first: bool, at: usize, /** Counts the walks of the light: names their animations. */ walk: u32, from: Option<Rect>, light: Rect, round: f32, was_round: f32, brought: u32 }
impl Tour {
    fn of(what: What) -> Tour { Tour { what, left: vec![], first: false, at: 0, walk: 1, from: None, light: Rect::ZERO, round: 0.0, was_round: 0.0, brought: 0 } }
    fn walk_to(&mut self, at: usize) { (self.at, self.walk, self.from, self.was_round) = (at, self.walk + 1, Some(self.light), self.round); }
    /// On to the next page; false when there is none.
    fn turn(&mut self, ctx: &mut Ctx) -> bool {
        let Some(p) = self.left.pop() else { return false };
        self.what = What::Page(p);
        self.walk_to(0);
        ctx.under(p);
        true
    }
}
/// How long one walk takes, the light's rounds at its end with it.
const WALK: f32 = 3200.0;
/// Where a point `k` (0..1) of the way round a rounded box is, from the middle of its upper edge.
fn round_at(r: Rect, rad: f32, k: f32) -> Vec2 {
    let (w, h, q) = (r.w - 2.0 * rad, r.h - 2.0 * rad, rad * std::f32::consts::FRAC_PI_2);
    let mut d = (k.fract() * (2.0 * (w + h) + 4.0 * q) + w / 2.0) % (2.0 * (w + h) + 4.0 * q).max(1.0);
    // Edge, corner, edge, corner: each corner's middle and the angle it starts at.
    for (len, a, to, c, turn) in [
        (w, vec2(r.x + rad, r.y), vec2(1.0, 0.0), vec2(r.right() - rad, r.y + rad), -1.0), (h, vec2(r.right(), r.y + rad), vec2(0.0, 1.0), vec2(r.right() - rad, r.bottom() - rad), 0.0),
        (w, vec2(r.right() - rad, r.bottom()), vec2(-1.0, 0.0), vec2(r.x + rad, r.bottom() - rad), 1.0), (h, vec2(r.x, r.bottom() - rad), vec2(0.0, -1.0), vec2(r.x + rad, r.y + rad), 2.0),
    ] {
        if d <= len { return a + to * d; }
        d -= len;
        if d <= q { let (s, k) = ((turn + d / q.max(0.01)) * std::f32::consts::FRAC_PI_2).sin_cos(); return c + vec2(k, s) * rad; }
        d -= q;
    }
    vec2(r.x + r.w / 2.0, r.y)
}
/// A rounded box as path data, against the clock: a hole in what goes with it.
fn hole(r: Rect, rad: f32) -> String {
    let (x, y, x2, y2, q) = (r.x, r.y, r.right(), r.bottom(), rad.max(0.1));
    format!("M{},{y}A{q},{q} 0 0 0 {x},{}L{x},{}A{q},{q} 0 0 0 {},{y2}L{},{y2}A{q},{q} 0 0 0 {x2},{}L{x2},{}A{q},{q} 0 0 0 {},{y}Z", x + q, y + q, y2 - q, x + q, x2 - q, y2 - q, y + q, x2 - q)
}
fn between(a: Rect, b: Rect, k: f32) -> Rect { let m = |a: f32, b: f32| a + (b - a) * k; rect(m(a.x, b.x), m(a.y, b.y), m(a.w, b.w), m(a.h, b.h)) }

impl Overlay for Tour {
    fn covers(&self) -> bool { false }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let win = ui.size();
        let marks = ui.marks().to_vec();
        // The same name more than once: all of them together.
        let of = |ui: &mut Ui, name: &str| {
            let words = if name.starts_with('#') { name.to_string() } else { t(name) };
            let ids: Vec<Id> = marks.iter().filter(|m| m.0 == words).map(|m| m.1).take(if name.starts_with('#') && name != "#clip" { 9 } else { 1 }).collect();
            let r = ids.iter().filter_map(|&i| ui.rect_of(i)).filter(|r| r.w > 1.0 && r.h > 1.0).reduce(|a, b| { let (x, y) = (a.x.min(b.x), a.y.min(b.y)); rect(x, y, a.right().max(b.right()) - x, a.bottom().max(b.bottom()) - y) })?;
            Some((ids[0], r))
        };
        let there: Vec<(Step, Id, Rect)> = steps(self.what).iter().filter_map(|s| of(ui, s.0).map(|(i, r)| (*s, i, r))).collect();
        let dim = Color(0xC4070D16);
        if there.is_empty() {
            // The page is not there yet, or has nothing to tell.
            if self.brought == self.walk && !self.turn(ctx) { return false; }
            self.brought = self.walk;
            ui.repaint();
            ui.sensed_col(lay().over().bg(dim), Sense::BLOCK, |_, _| {});
            return true;
        }
        self.at = self.at.min(there.len() - 1);
        let (step, id, r) = there[self.at];
        if self.brought != self.walk { self.brought = self.walk; ui.bring(id); }

        // One slow clock, its ease taken out again: everything below reads it.
        let e = if rune_win::animations() { ui.anim_from(Id::new(("tour", self.walk)), 0.0, 1.0, WALK) } else { 1.0 };
        let ms = (1.0 - (1.0 - e).max(0.0).cbrt()) * WALK;
        let part = |from: f32, long: f32| ((ms - from) / long).clamp(0.0, 1.0);
        let glide = { let u = part(0.0, if self.from.is_some() { 620.0 } else { 820.0 }); if u < 0.5 { 4.0 * u * u * u } else { 1.0 - (2.0 - 2.0 * u).powi(3) / 2.0 } };
        let near = if r.h > 90.0 && (r.w - r.h).abs() < 2.0 { 6.0 } else { 8.0 };
        // It stays whole in the window, whatever reaches to its edges.
        let (x, y) = ((r.x - near).max(4.0), (r.y - near).max(4.0));
        let to = rect(x, y, (r.right() + near).min(win.x - 4.0) - x, (r.bottom() + near).min(win.y - 4.0) - y);
        let round = if near == 6.0 { to.w / 2.0 } else { (to.h / 2.0).min(18.0) };
        let (from, was) = self.from.map_or((rect(-win.x * 0.2, -win.y * 0.2, win.x * 1.4, win.y * 1.4), win.y * 0.5), |f| (f, self.was_round));
        let light = between(from, to, glide);
        let rad = (was + (round - was) * glide).min(light.w / 2.0).min(light.h / 2.0);
        (self.light, self.round) = (light, rad);
        let dark = if self.walk == 1 { part(0.0, 420.0) } else { 1.0 };
        let gold = Theme::own().accent;

        let mut on = true;
        let card = ui.id();
        let n = there.len();
        let last = self.at + 1 == n;
        ui.sensed_col(lay().over(), Sense::BLOCK, |ui, _| {
            ui.under(|p| {
                let w = p.size();
                if let Some(g) = p.svg(&(format!("M0,0L{},0L{},{}L0,{}Z", w.x, w.x, w.y, w.y) + &hole(light, rad))) { p.path(&g, Vec2::ZERO, 1.0, dim.fade(dark)); }
                p.stroke(light, rad, 2.0, gold.fade(dark));
                // Two soft waves go out from it, and a light runs round it once. Then it stands, and nothing is drawn any more.
                for from in [620.0, 1700.0] {
                    let k = part(from, 1300.0);
                    if k > 0.0 && k < 1.0 { let g = 18.0 * (1.0 - (1.0 - k) * (1.0 - k)); p.stroke(rect(light.x - g, light.y - g, light.w + 2.0 * g, light.h + 2.0 * g), rad + g, 2.0, gold.fade(0.5 * (1.0 - k))); }
                }
                let k = part(500.0, 1900.0);
                if k > 0.0 && k < 1.0 { let at = round_at(light, rad, 1.0 - (1.0 - k) * (1.0 - k)); p.fade((k * 6.0).min((1.0 - k) * 4.0).min(1.0), |p| p.flare(at, 20.0)); }
            });
            let wide = 384.0f32.min(win.x - 32.0);
            let tall = ui.rect_of(card).map_or(210.0, |c| c.h);
            let (gap, edge) = (20.0, 16.0);
            let (cx, cy) = (to.x + to.w / 2.0, to.y + to.h / 2.0);
            let (mid, level) = ((cx - wide / 2.0).clamp(edge, (win.x - wide - edge).max(edge)), (cy - tall / 2.0).clamp(edge, (win.y - tall - edge).max(edge)));
            let (after, before) = ((to.right() + gap, level), (to.x - gap - wide, level));
            let sides = if ui.rtl() { [before, after] } else { [after, before] };
            let fits = |p: (f32, f32)| p.0 >= edge && p.1 >= edge && p.0 + wide <= win.x - edge && p.1 + tall <= win.y - edge;
            let places = [(mid, to.bottom() + gap), (mid, to.y - gap - tall), sides[0], sides[1]];
            // Beside what is tall, under or over what is wide.
            let order = if to.w < to.h * 1.6 { [2, 3, 0, 1] } else { [0, 1, 2, 3] };
            let (x, y) = order.iter().map(|&n| places[n]).find(|&p| fits(p)).unwrap_or((mid, win.y - tall - edge));
            let come = { let u = part(if self.from.is_some() { 420.0 } else { 620.0 }, 380.0); 1.0 - (1.0 - u).powi(3) };
            let x = if ui.rtl() { win.x - x - wide } else { x };
            let th = ui.theme.clone();
            let (face, line) = (th.flyout, th.flyout_stroke);
            let l = lay().w(wide).pads(22.0, 18.0, 22.0, 16.0).gap(0.0).radius(22.0).bg(face).stroke(line, 1.0).shadow(30.0).float(Align::Start, Align::Start).shift(x, y + 12.0 * (1.0 - come)).zoom(0.96 + 0.04 * come).fade(come);
            ui.col_as(card, l, |ui| {
                // What it says comes line by line.
                let line = |n: f32| { let u = part(if self.from.is_some() { 520.0 } else { 720.0 } + 70.0 * n, 360.0); 1.0 - (1.0 - u).powi(3) };
                ui.row(lay().gap(8.0).fade(line(0.0)), |ui| {
                    ui.canvas(lay().size(24.0, 24.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.sun(c, 7.5); });
                    let c = ui.theme.accent_text;
                    ui.text(Text::new(format!("{} / {n}", self.at + 1)).size(12.5).semi().ltr().color(c));
                });
                ui.space(6.0);
                ui.text_in(Text::new(t(step.1)).size(19.0).bold().wrap(), lay().fade(line(1.0)).shift(0.0, 8.0 * (1.0 - line(1.0))));
                ui.space(5.0);
                ui.text_in(Text::new(said(ctx, step.2)).size(14.0).muted().wrap().line_height(23.0), lay().fade(line(2.0)).shift(0.0, 8.0 * (1.0 - line(2.0))));
                ui.space(16.0);
                let done = last && self.left.is_empty();
                let (mut next, mut back) = (false, false);
                ui.row(lay().gap(6.0), |ui| {
                    next = Button::new(&t(if done { "editor.done" } else { "viewer.next" })).primary().show(ui).clicked;
                    if self.at > 0 { back = Button::new(&t("editor.back")).kind(Kind::Ghost).show(ui).clicked; }
                    ui.spacer();
                    if !done && !self.first && Button::new(&t("editor.close")).kind(Kind::Ghost).show(ui).clicked { on = false; }
                });
                // The first time it is long: this page or all of it can be passed over.
                let mut pass = false;
                if self.first && !done {
                    ui.space(12.0);
                    ui.divider();
                    ui.space(8.0);
                    ui.wrap(lay().gaps(6.0, 2.0).justify(Justify::Between), |ui| {
                        if !self.left.is_empty() { pass = Button::new(&t("tour.skip")).kind(Kind::Ghost).small().show(ui).clicked; }
                        if Button::new(&t("tour.skipAll")).kind(Kind::Ghost).small().show(ui).clicked { on = false; }
                    });
                }
                if pass { on = self.turn(ctx); return; }
                if ctx.front {
                    let (fore, aft) = if ui.rtl() { (vk::LEFT, vk::RIGHT) } else { (vk::RIGHT, vk::LEFT) };
                    next |= ui.take_key(vk::RETURN, Mods::NONE) | ui.take_key(fore, Mods::NONE);
                    back |= ui.take_key(aft, Mods::NONE);
                    if ui.take_key(vk::ESCAPE, Mods::NONE) { on = false; }
                }
                if next { if !last { self.walk_to(self.at + 1); } else { on = self.turn(ctx); } ui.repaint(); }
                else if back && self.at > 0 { self.walk_to(self.at - 1); ui.repaint(); }
            });
        });
        on
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn every_page_is_told() {
        for (p, ..) in crate::shell::PAGES { assert!(!steps(What::Page(p)).is_empty(), "{p:?}"); }
        for w in crate::shell::PAGES.iter().map(|p| What::Page(p.0)).chain([What::Editor]) { for s in steps(w) { for k in [s.1, s.2] { assert_ne!(t(k), k, "{k}"); } } }
    }
    #[test]
    fn the_light_goes_round() {
        let r = rect(10.0, 20.0, 200.0, 80.0);
        for (k, want) in [(0.0, vec2(110.0, 20.0)), (0.5, vec2(110.0, 100.0)), (0.999999, vec2(110.0, 20.0))] { let p = round_at(r, 16.0, k); assert!((p.x - want.x).abs() < 0.5 && (p.y - want.y).abs() < 0.5, "{k}: {p:?}"); }
        let c = rect(0.0, 0.0, 100.0, 100.0);
        for n in 0..40 { let p = round_at(c, 50.0, n as f32 / 40.0) - vec2(50.0, 50.0); assert!(((p.x * p.x + p.y * p.y).sqrt() - 50.0).abs() < 0.1); }
    }
}
