//! What was edited, by days, the newest first. A press on one makes it big, with everything that was done to it, and the others
//! gather beside it; from there the editor goes on with it. Nothing opens by itself.
use crate::clips;
use crate::shell::{Ctx, Page, PageId, TOP, Task};
use rune_core::edit::{Did, Drafts, Kept};
use rune_core::library::{Item, Kind};
use rune_core::text::{count, ltr, t, tf};
use rune_uikit::*;
use std::rc::Rc;

/// The toast's button that brings a deleted edit back.
pub const UNDO: u64 = 77;
pub fn undo(ctx: &mut Ctx) { if ctx.edit_aside.take().is_some_and(|f| ctx.demo() || Drafts::back(&f)) { ctx.edited += 1; } }

struct Row { item: Item, kept: Kept }
impl Row {
    fn at(&self) -> rune_core::names::Stamp { clips::local(self.kept.time) }
    fn clock(&self) -> String { let a = self.at(); ltr(&format!("{}:{:02}", a.hour, a.minute)) }
    fn times(&self) -> u32 { self.kept.did.iter().map(|d| d.1).sum() }
    fn line(&self) -> String { format!("{} · {}", self.clock(), count("count.edits", self.times().max(1) as u64)) }
    /// "Today · 1/1/2027", "Tuesday · 29/12/2026".
    fn day(&self) -> String {
        let (a, now) = (self.at(), now());
        let recent = a.date() == clips::local(now).date() || a.date() == clips::local(now - 86_400_000).date();
        format!("{} · {}", if recent { super::library::day_words(a.date()) } else { super::library::day_as(a.date(), "dddd") }, ltr(&format!("{}/{}/{}", a.day, a.month, a.year)))
    }
}
fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64) }

/// The big one: where it grew from, and which opening this is (names its movement).
struct Open { row: Rc<Row>, from: Rect, turn: u32 }
#[derive(Default)]
struct Here { list: Vec<Rc<Row>>, ready: bool, loading: Task<Vec<Row>>, seen: u64, open: Option<Open>, /** The one that was open before, while it goes. */ gone: Option<Open>, turns: u32 }
pub fn page() -> Box<dyn Page> { Box::<Here>::default() }

/// The first movement of the page and of what is on it.
const MOVE: f32 = 460.0;
const HEAD: f32 = 62.0;
fn mix(a: f32, b: f32, k: f32) -> f32 { a + (b - a) * k }

impl Here {
    fn load(&mut self, ctx: &Ctx) {
        self.seen = ctx.edited;
        #[cfg(debug_assertions)]
        if ctx.demo() { self.list = crate::demo::edits(ctx).into_iter().map(|(item, kept)| Rc::new(Row { item, kept })).collect(); self.ready = true; return; }
        let aside = ctx.edit_aside.clone();
        self.loading = Task::run(&ctx.waker, move || { let d = Drafts::standard(); d.clear(aside.as_deref()); d.all().into_iter().filter_map(|kept| Some(Row { item: clips::item_of(&kept.clip)?, kept })).collect() });
    }
    /// The edit goes, its clip stays; the toast brings it back.
    fn delete(&mut self, ui: &mut Ui, ctx: &mut Ctx, r: &Rc<Row>) {
        match if ctx.demo() { Ok(r.kept.clip.clone()) } else { Drafts::standard().put_aside(&r.kept.clip) } {
            Ok(f) => {
                ctx.edit_aside = Some(f);
                if self.open.as_ref().is_some_and(|o| o.row.kept.clip == r.kept.clip) { self.pick(None); }
                self.list.retain(|x| x.kept.clip != r.kept.clip);
                ui.toast(Toast::new(t("edits.deleted")).action(t("editor.undo"), UNDO));
            }
            Err(e) => { rune_core::warn!("the edit was not deleted: {e}"); ui.toast(Toast::bad(t("clips.deleteFailed"))); }
        }
        ui.repaint();
    }
    fn pick(&mut self, to: Option<(Rc<Row>, Rect)>) {
        self.turns += 1;
        self.gone = self.open.take().map(|o| Open { turn: self.turns, ..o });
        self.open = to.map(|(row, from)| Open { row, from, turn: self.turns });
    }
}
impl Page for Here {
    fn opened(&mut self, ctx: &mut Ctx) { (self.open, self.gone) = (None, None); self.load(ctx); }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if self.seen != ctx.edited { self.load(ctx); }
        if let Some(all) = self.loading.take() {
            self.list = all.into_iter().map(Rc::new).collect();
            self.ready = true;
            // What is open stays open, as it is now.
            if let Some(o) = &mut self.open { match self.list.iter().find(|r| r.kept.clip == o.row.kept.clip) { Some(r) => o.row = r.clone(), None => self.open = None } }
        }
        if !self.ready { let c = ui.theme.text2; ui.col(lay().grow().center(), |ui| { ui.spinner(28.0, c); }); return; }
        let mut another = false;
        if self.list.is_empty() {
            ui.empty("pencil-simple", &t("edits.empty"), "", |ui| another = Button::new(&t("nav.clips")).primary().icon("film-strip").show(ui).clicked);
        } else { another = self.edits(ui, ctx); }
        if another { ctx.choosing = true; ctx.go(PageId::Library); }
    }
}
impl Here {
    fn edits(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let (mut another, mut back) = (false, false);
        let m = ui.anim(Id::new("edits-shape"), self.open.is_some() as u8 as f32, MOVE);
        ui.row(lay().h(HEAD).gap(12.0).pads(0.0, 2.0, 12.0, 8.0), |ui| {
            if m > 0.01 { ui.row(lay().w(36.0 * m).fade(m).clip(), |ui| back = ui.icon_button("arrow-left", &t("editor.back")).clicked); }
            ui.text(Text::new(t("edits.title")).size(28.0).bold());
            ui.text_in(Text::new(count(if self.list.iter().all(|r| r.item.kind == Kind::Video) { "count.clips" } else { "count.items" }, self.list.len() as u64)).size(14.0).muted(), lay().grow().shift(0.0, 4.0));
            let r = Button::new(&t("edits.another")).primary().icon("plus").show(ui);
            ui.mark(r.id, "#another");
            another = r.clicked;
        });
        if ctx.front && self.open.is_some() && ui.shortcut(vk::ESCAPE, Mods::NONE) { back = true; }

        let (w, h) = ((ui.size().x - 56.0).max(300.0), (ui.size().y - TOP - HEAD).max(200.0));
        let wide = (w * 0.42).clamp(300.0, 452.0);
        let body = Id::new("edits-body");
        let mut press: Option<(Rc<Row>, Rect)> = None;
        let mut delete: Option<Rc<Row>> = None;
        ui.stack(lay().grow(), |ui| ui.col_as(body, lay().over(), |ui| {
            let scroll = Id::new("edits");
            let (left, across) = ((wide + 22.0) * m, w - (wide + 22.0) * m);
            ui.scroll_id(scroll, lay().w(across + 12.0).tall().float(Align::Start, Align::Start).shift(left, 0.0).pads(0.0, 0.0, 12.0, 0.0), |ui| {
                let (top, high, gap) = (mix(38.0, 32.0, m), mix(92.0, 76.0, m), mix(10.0, 8.0, m));
                let open = self.open.as_ref().map(|o| o.row.kept.clip.clone());
                let rows: Vec<&Rc<Row>> = self.list.iter().filter(|r| Some(&r.kept.clip) != open.as_ref()).collect();
                let mut days = vec![];
                let mut at = vec![];
                let mut y = 2.0;
                for (n, r) in rows.iter().enumerate() {
                    if n == 0 || rows[n - 1].at().date() != r.at().date() { if n > 0 { y += 12.0; } days.push((y, n)); y += top; }
                    at.push(y);
                    y += high + gap;
                }
                let off = ui.scroll_offset(scroll);
                let tall = h;
                let shows = |y: f32, h: f32| y + h > off - 200.0 && y < off + tall + 200.0;
                ui.stack(lay().wide().h(y + 20.0), |ui| {
                    let (line, dot) = (ui.theme.accent, ui.theme.accent);
                    let drop = ui.anim_from(Id::new("edits-line"), 0.0, 1.0, 800.0);
                    // The days hang on a line of light; it goes when the page is in two.
                    if m < 1.0 && let (Some(a), Some(b)) = (days.first(), at.last()) {
                        let (a, b) = (a.0 + 14.0, b + high);
                        ui.canvas(lay().size(16.0, b).float(Align::Start, Align::Start).fade((1.0 - m * 2.0).max(0.0)), Sense::NONE, |p, _| {
                            p.fill(rect(7.0, a, 2.0, (b - a) * drop), 1.0, Fill::Linear { from: vec2(0.5, 0.0), to: vec2(0.5, 1.0), a: line, b: line.fade(0.12), hold: 0.0 });
                            for d in &days { let c = vec2(8.0, d.0 + 14.0); p.circle(c, 15.0, Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: dot.fade(0.5), b: dot.fade(0.0) }); p.circle(c, 7.0, dot); }
                        });
                    }
                    for (y, n) in &days {
                        if !shows(*y, top) { continue; }
                        let c = ui.theme.text.mix(ui.theme.accent_text, m);
                        ui.key(("day", rows[*n].at().date()), |ui| ui.row(lay().fit().h(28.0).float(Align::Start, Align::Start).shift(mix(30.0, 2.0, m), *y), |ui| { ui.text(Text::new(rows[*n].day()).size(mix(16.0, 13.0, m)).semi().color(c)); }));
                    }
                    for (n, r) in rows.iter().enumerate() {
                        let (x, to) = (mix(30.0, 0.0, m), at[n]);
                        if !shows(to, high) { continue; }
                        ui.key(&r.kept.clip, |ui| {
                            let y = ui.anim(Id::new(("edit-y", &r.kept.clip)), to, 380.0);
                            let come = ui.anim_from(Id::new(("edit-in", &r.kept.clip)), 0.0, 1.0, 320.0 + 70.0 * (n.min(7) as f32));
                            let l = lay().size(across - x, high).radius(18.0).float(Align::Start, Align::Start).shift(x, y + 18.0 * (1.0 - come)).fade(come);
                            let (got, gone) = row(ui, r, l, m);
                            if gone { delete = Some((*r).clone()); }
                            if n == 0 { ui.mark(got.id, "#edit"); }
                            if got.clicked && let (Some(a), Some(b)) = (ui.rect_of(got.id), ui.rect_of(body)) {
                                press = Some(((*r).clone(), rect(if ui.rtl() { b.right() - a.right() } else { a.x - b.x }, a.y - b.y, a.w, a.h)));
                            }
                        });
                    }
                });
            });
            let place = rect(0.0, 2.0, wide, (h - 22.0).min(wide * 0.5625 + 340.0));
            if let Some(o) = &self.gone {
                let k = ui.anim_from(Id::new(("edit-gone", o.turn)), 0.0, 1.0, 240.0);
                if k < 1.0 { ui.key(("gone", o.turn), |ui| { big(ui, ctx, &o.row, Rect { x: place.x - 34.0 * k, ..place }, 1.0, 1.0 - k, false); }); }
            }
            if let Some(o) = &self.open {
                let k = ui.anim_from(Id::new(("edit-open", o.turn)), 0.0, 1.0, MOVE);
                let (a, b) = (o.from, place);
                let r = rect(mix(a.x, b.x, k), mix(a.y, b.y, k), mix(a.w, b.w, k), mix(a.h, b.h, k));
                ui.key(("open", o.turn), |ui| if big(ui, ctx, &o.row, r, k, 1.0, true) { delete = Some(o.row.clone()); });
            }
        }));
        if let Some(r) = delete { self.delete(ui, ctx, &r); }
        else if let Some(p) = press { self.pick(Some(p)); ui.repaint(); } else if back { self.pick(None); ui.repaint(); }
        another
    }
}

/// Whether the edit is in a finished file as it is now.
fn state(ui: &mut Ui, r: &Row, in_words: bool) {
    let made = r.kept.made.is_some();
    let c = if made { ui.theme.success } else { ui.theme.accent_text };
    let words = t(match (made, r.item.kind) { (false, _) => "edits.notYet", (_, Kind::Video) => "edits.made", _ => "edits.madePicture" });
    ui.row(lay().fit().gap(6.0), |ui| { ui.icon(if made { "check" } else { "pencil-simple" }, 15.0, c); if in_words { ui.text(Text::new(words).size(12.5).color(c)); } });
}
fn chip(ui: &mut Ui, (did, n): (Did, u32)) {
    let (bg, ink) = (ui.theme.choice_fill, ui.theme.text2);
    let words = if n > 1 { format!("{} {}", t(did.name()), ltr(&format!("×{n}"))) } else { t(did.name()) };
    ui.key(did, |ui| ui.row(lay().fit().h(24.0).pad_xy(9.0, 0.0).radius(9.0).bg(bg), |ui| { ui.text(Text::new(words).size(12.0).color(ink)); }));
}
fn thumb(ui: &mut Ui, i: &Item, l: Lay, radius: f32) {
    let item = i.clone();
    Thumb::new(("thumb", &i.path, i.time, i.size)).lay(l).radius(radius).icon(if i.kind == Kind::Video { "film-strip" } else { "image" }).show(ui, move || clips::thumb(&item));
}
/// One in the list. `m`: how far the page is in two. True: its edit is to go.
fn row(ui: &mut Ui, r: &Row, l: Lay, m: f32) -> (Response, bool) {
    let mut gone = false;
    let got = ui.sensed_row(l.pad_xy(mix(12.0, 9.0, m), 0.0).gap(mix(18.0, 14.0, m)), Sense::CLICK | Sense::FOCUS, |ui, got| {
        let h = ui.fade(got.id.with("h"), got.over);
        let (bg, line) = (ui.theme.surface.mix(ui.theme.card_hover, h), ui.theme.stroke.mix(ui.theme.accent, h));
        ui.under(|p| { let b = p.rect(); p.fill(b, 18.0, bg); p.stroke(b, 18.0, 1.0, line); });
        thumb(ui, &r.item, lay().size(mix(120.0, 100.0, m), mix(68.0, 58.0, m)), 12.0);
        ui.col(lay().grow().gap(mix(8.0, 4.0, m)), |ui| {
            ui.text(Text::new(&r.item.title).size(mix(16.0, 15.0, m)).semi());
            ui.stack(lay().h(mix(24.0, 20.0, m)), |ui| {
                // As many as there is room for: a press shows them all.
                if m < 0.5 { ui.row(lay().over().gap(6.0).fade(1.0 - m * 2.0).clip(), |ui| for d in r.kept.did.iter().take(if ui.size().x < 1000.0 { 3 } else { 5 }) { chip(ui, *d); }); }
                else { ui.row(lay().over().fade(m * 2.0 - 1.0), |ui| { ui.text(Text::new(r.line()).size(12.5).muted()); }); }
            });
        });
        ui.col(lay().fit_w().gap(6.0).align(Align::End), |ui| {
            if m < 0.5 { ui.text_in(Text::new(r.line()).size(13.0).muted(), lay().fade(1.0 - m * 2.0)); }
            // Beside the big one there may be room for its mark only.
            state(ui, r, m < 0.5 || ui.size().x >= 1000.0);
        });
        gone = trash(ui, 32.0);
        if m < 0.5 { let c = ui.theme.text2; ui.row(lay().fit().fade(1.0 - m * 2.0), |ui| ui.icon("caret-right", 16.0, c)); }
    });
    ui.name(got.id, &r.item.title, Role::Button);
    (got, gone)
}
/// Deletes the edit it stands beside.
fn trash(ui: &mut Ui, size: f32) -> bool {
    let words = t("editor.delete");
    ui.icon_toggle("trash", &words, size, false).tip(ui, words).clicked
}
/// The big one at `b`, `k` of the way there from its place in the list.
fn big(ui: &mut Ui, ctx: &mut Ctx, r: &Row, b: Rect, k: f32, fade: f32, live: bool) -> bool {
    let mut gone = false;
    let (bg, line) = (ui.theme.flyout, ui.theme.flyout_stroke);
    let (w, pad) = (b.w, mix(12.0, 11.0, k));
    // The picture is ahead of its card.
    let q = (k * 1.9).min(1.0);
    let high = mix(68.0, ((w - 22.0) * 0.5625).min(b.h - 2.0 * pad - 250.0 * ((k - 0.5) * 2.0).max(0.0)).max(68.0), q);
    // What is said comes once there is room for it.
    let said = ((k - 0.82) / 0.18).clamp(0.0, 1.0);
    ui.col(lay().size(w, b.h).float(Align::Start, Align::Start).shift(b.x, b.y).radius(mix(18.0, 24.0, k)).bg(bg).stroke(line, 1.0).shadow(30.0 * k).clip().fade(fade), |ui| {
        ui.stack(lay().h(high + pad).pads(pad, pad, pad, 0.0), |ui| {
            thumb(ui, &r.item, lay().size(mix(120.0, w - 2.0 * pad, q), high).float(Align::Start, Align::Start).shift(pad, pad), mix(12.0, 15.0, k));
            if live && said > 0.0 {
                let hit = ui.row(lay().over().center().fade(said).shift(0.0, pad / 2.0), |ui| {
                    let (veil, ink) = (ui.theme.seek_tip, ui.theme.on_video);
                    let id = ui.id();
                    let hit = ui.canvas_id(id, lay().size(56.0, 56.0).radius(28.0), Sense::CLICK | Sense::FOCUS, |p, g| {
                        let (c, h) = (p.rect().center(), p.anim(id.with("h"), g.hovered as u8 as f32, 140.0));
                        p.circle(c, 28.0, veil.mix(ink.fade(0.9), h * 0.25));
                        p.icon(if r.item.kind == Kind::Video { "play" } else { "image" }, Rect::around(c, 24.0, 24.0), ink);
                    });
                    ui.name(id, &t("clips.play"), Role::Button);
                    hit
                });
                if hit.clicked { ctx.open_player(r.kept.made.clone().filter(|f| f.is_file()).unwrap_or_else(|| r.kept.clip.clone())); }
            }
        });
        if said <= 0.0 { return; }
        ui.col(lay().grow().pads(16.0, 14.0, 16.0, 14.0).fade(said).shift(0.0, 12.0 * (1.0 - said)), |ui| {
            ui.row(lay().gap(12.0), |ui| { ui.text_in(Text::new(&r.item.title).size(20.0).bold().lines(2), lay().grow()); state(ui, r, true); });
            ui.space(4.0);
            ui.text(Text::new(tf("edits.last", &[&format!("{} · {}", r.day(), r.clock())])).muted().wrap());
            ui.space(14.0);
            let c = ui.theme.accent_text;
            ui.text(Text::new(count("count.edits", r.times().max(1) as u64)).semi().color(c));
            ui.space(9.0);
            ui.scroll(lay().grow(), |ui| ui.wrap(lay().gaps(8.0, 8.0), |ui| for d in &r.kept.did { chip(ui, *d); }));
            ui.space(10.0);
            let go = ui.row(lay().gap(8.0), |ui| {
                let go = ui.col(lay().grow(), |ui| Button::new(&t("edits.goOn")).primary().large().icon("pencil-simple").wide().show(ui));
                gone = trash(ui, 40.0);
                go
            });
            ui.mark(go.id, "#goOn");
            if live && (go.clicked || ctx.front && ui.shortcut(vk::RETURN, Mods::NONE)) { ctx.go_on(r.kept.clip.clone()); }
            gone |= ctx.front && ui.shortcut(vk::DELETE, Mods::NONE);
        });
    });
    gone && live
}
