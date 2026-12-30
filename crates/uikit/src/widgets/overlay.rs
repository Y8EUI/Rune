use crate::geom::*;
use crate::input::{Mods, vk};
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, ToastKind, Ui};

#[derive(Clone, Copy, Debug)]
pub struct PopupOptions { pub side: Side, pub gap: f32, pub pad: f32, /** At least as wide as what it opens from. */ pub match_width: bool }
impl Default for PopupOptions { fn default() -> Self { PopupOptions { side: Side::Below, gap: 6.0, pad: 6.0, match_width: false } } }

#[derive(Clone, Copy, Debug)]
pub struct ModalOptions { pub width: f32, /** Esc and a press beside it close it. */ pub closes: bool, pub pad: f32, /** Darker behind (over a video). */ pub deep: bool }
impl Default for ModalOptions { fn default() -> Self { ModalOptions { width: 440.0, closes: true, pad: 22.0, deep: false } } }

/// A yes-or-no dialog for `Ui::ask`.
#[derive(Clone, Copy, Debug)]
pub struct Question<'a> { pub title: &'a str, pub text: &'a str, pub yes: &'a str, pub no: &'a str, pub danger: bool }

/// The lines of an open menu.
pub struct Menu<'a> { ui: &'a mut Ui, id: Id, n: u32, picked: bool, at: usize, icons: bool }
#[derive(Default)]
struct MenuState { at: Option<usize>, count: usize, icons: bool }
#[derive(Default)]
struct ContextState { open: Option<Vec2> }

impl Menu<'_> {
    /// A line with an icon ("" for none); true when it is chosen. The menu closes by itself.
    #[track_caller]
    pub fn item(&mut self, icon: &str, label: &str) -> bool { self.line_of(icon, label, "", true, false, false) }
    /// With its hotkey at the end, and greyed out when not `on`.
    #[track_caller]
    pub fn item_keys(&mut self, icon: &str, label: &str, keys: &str, on: bool) -> bool { self.line_of(icon, label, keys, on, false, false) }
    #[track_caller]
    pub fn danger(&mut self, icon: &str, label: &str) -> bool { self.line_of(icon, label, "", true, false, true) }
    /// With a tick when `on`.
    #[track_caller]
    pub fn check(&mut self, label: &str, on: bool) -> bool { self.line_of(if on { "check" } else { "" }, label, "", true, on, false) }
    pub fn line(&mut self) { let c = self.ui.theme.flyout_stroke; self.n += 1; let id = self.id.with(("line", self.n)); self.ui.boxed(id, Kind::Row, lay().h(9.0).pad_xy(8.0, 4.0), Sense::NONE, |ui| { ui.col(lay().grow().h(1.0).bg(c), |_| {}); }); }
    /// Quiet words over a group of lines.
    #[track_caller]
    pub fn heading(&mut self, words: &str) { let l = lay().pads(10.0, 6.0, 10.0, 2.0); self.ui.row(l, |ui| { ui.text(Text::new(words).size(11.0).semi().muted()); }); }
    /// Anything else among the lines.
    pub fn ui(&mut self) -> &mut Ui { self.ui }
    pub fn close(&mut self) { self.picked = true; }
    fn line_of(&mut self, icon: &str, label: &str, keys: &str, on: bool, lit: bool, danger: bool) -> bool {
        let n = self.at;
        self.at += 1;
        let id = self.id.with(("item", n));
        self.icons |= !icon.is_empty();
        let ui = &mut *self.ui;
        let room = ui.state::<MenuState>(self.id).icons;
        let r = ui.respond(id, Sense::CLICK);
        let mut hit = r.clicked && on;
        let me = self.id;
        if r.hovered && ui.mouse_moved() { ui.state::<MenuState>(me).at = Some(n); }
        let chosen = ui.state::<MenuState>(me).at == Some(n);
        if chosen && on && (ui.take_key(vk::RETURN, Mods::NONE) || ui.take_key(vk::SPACE, Mods::NONE)) { hit = true; }
        let t = &ui.theme;
        let ink = if danger { t.danger } else { t.text };
        let bg = if chosen && on { if danger { t.danger.fade(0.14) } else { t.ghost_hover } } else { Color::CLEAR };
        let (quiet, accent) = (t.text2, t.accent_text);
        ui.boxed(id, Kind::Row, lay().h(34.0).pad_xy(10.0, 0.0).gap(10.0).radius(10.0).bg(bg).min_w(170.0).fade(if on { 1.0 } else { 0.42 }), Sense::CLICK, |ui| {
            let m = ui.me();
            (m.role, m.name) = (Role::Button, Some(label.into()));
            if !icon.is_empty() { ui.icon(icon, 17.0, if danger { ink } else if lit { accent } else { quiet }); } else if room { ui.space(17.0); }
            ui.text_in(Text::new(label).color(ink), lay().grow());
            if !keys.is_empty() { ui.space(12.0); ui.text(Text::new(keys).size(11.0).muted().ltr()); }
        });
        self.picked |= hit;
        hit
    }
}

impl Ui {
    pub(crate) fn mouse_moved(&mut self) -> bool { let p = self.pos; let s = self.state::<Vec2>(Id::new("menu-mouse")); let moved = *s != p; if moved { *s = p; } moved }

    fn floating<R>(&mut self, id: Id, place: Place, kind: Kind, l: Lay, sense: Sense, modal: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
        let k = self.anim_from(id.with("in"), 0.0, 1.0, 130.0);
        let t = &self.theme;
        let l = l.bg(t.flyout).stroke(t.flyout_stroke, 1.0).shadow(22.0).fade(k).zoom(0.97 + 0.03 * k).shift(0.0, -4.0 * (1.0 - k));
        self.layer(id, place, modal, kind, l, sense, f)
    }

    /// Writes a menu or popup: while one is open, the page under it has no tooltips and no Escape.
    fn float<R>(&mut self, id: Id, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.floats.1 = Some(id);
        self.in_float += 1;
        let r = f(self);
        self.in_float -= 1;
        r
    }
    /// A box floating beside a widget while `open`; a press elsewhere or Esc closes it. Write it right after the widget.
    pub fn popup<R>(&mut self, by: &Response, open: &mut bool, o: PopupOptions, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        if !*open { return None; }
        let id = by.id.with("popup");
        let anchor = self.rect_of(by.id).unwrap_or(by.rect);
        if (self.pressed_below(id) && !self.pressed_on(by.id)) || anchor.is_empty() { *open = false; return None; }
        let place = Place::Beside { anchor, side: o.side, gap: o.gap, match_w: o.match_width };
        let r = self.float(id, |ui| ui.floating(id, place, Kind::Col, lay().pad(o.pad).radius(16.0), Sense::BLOCK, false, f));
        if self.take_key_first(vk::ESCAPE, Mods::NONE) { *open = false; }
        Some(r)
    }

    /// A menu that opens from a widget while `open`.
    pub fn menu(&mut self, by: &Response, open: &mut bool, side: Side, f: impl FnOnce(&mut Menu)) {
        if !*open { self.close_menu(by.id.with("popup")); return; }
        let id = by.id.with("popup");
        let picked = self.popup(by, open, PopupOptions { side, ..Default::default() }, |ui| ui.menu_body(id, f));
        if picked == Some(true) { *open = false; }
    }
    /// The menu of a right click (or the menu key) on a widget.
    pub fn context_menu(&mut self, on: &Response, f: impl FnOnce(&mut Menu)) {
        let id = on.id.with("context");
        if on.right_clicked { let at = if on.over { on.pointer } else { on.rect.center() }; self.state::<ContextState>(id).open = Some(at); self.close_menu(id); }
        if !self.has::<ContextState>(id) { return; }
        let Some(at) = self.state::<ContextState>(id).open else { return };
        if self.pressed_below(id) { self.state::<ContextState>(id).open = None; return; }
        let picked = self.float(id, |ui| ui.floating(id, Place::At(at), Kind::Col, lay().pad(6.0).radius(16.0), Sense::BLOCK, false, |ui| ui.menu_body(id, f)));
        if picked || self.take_key_first(vk::ESCAPE, Mods::NONE) { self.state::<ContextState>(id).open = None; }
    }
    pub(crate) fn has_menu(&mut self, on: Id) -> bool { let id = on.with("context"); self.has::<ContextState>(id) && self.state::<ContextState>(id).open.is_some() }
    fn close_menu(&mut self, id: Id) { if self.has::<MenuState>(id) { self.state::<MenuState>(id).at = None; } }
    fn menu_body(&mut self, id: Id, f: impl FnOnce(&mut Menu)) -> bool {
        let count = self.state::<MenuState>(id).count;
        let by = self.take_key(vk::DOWN, Mods::NONE) as i32 - self.take_key(vk::UP, Mods::NONE) as i32;
        if by != 0 && count > 0 { let s = self.state::<MenuState>(id); s.at = Some(match s.at { None => if by > 0 { 0 } else { count - 1 }, Some(i) => (i as i32 + by).rem_euclid(count as i32) as usize }); }
        if self.state::<MenuState>(id).at.is_some() { self.menu_lit = Some(self.frame_no()); }
        let mut m = Menu { ui: self, id, n: 0, picked: false, at: 0, icons: false };
        f(&mut m);
        let (picked, count, icons) = (m.picked, m.at, m.icons);
        let s = self.state::<MenuState>(id);
        let new = s.icons != icons;
        (s.count, s.icons) = (count, icons);
        if new { self.unsettled(); }
        picked
    }

    /// A dialog over a veil, while `open`. The keyboard stays inside.
    #[track_caller]
    pub fn modal<R>(&mut self, open: &mut bool, o: ModalOptions, f: impl FnOnce(&mut Ui) -> R) -> Option<R> {
        let id = self.id();
        #[derive(Default)]
        struct Before(Option<Id>, bool);
        if !*open {
            if self.has::<Before>(id) { let b: Before = self.take(id); if b.1 { self.focus = b.0; } }
            return None;
        }
        if !self.state::<Before>(id).1 { let was = self.focus.take(); *self.state::<Before>(id) = Before(was, true); }
        let k = self.anim_from(id.with("veil"), 0.0, 1.0, 160.0);
        let veil = if o.deep { self.theme.scrim_deep } else { self.theme.scrim };
        let card = id.with("card");
        let r = self.layer(id, Place::Window, true, Kind::Col, lay().bg(veil.fade(k)).center().pad(24.0), Sense::BLOCK, |ui| {
            let t = &ui.theme;
            let l = lay().fit().w(o.width.min(ui.size.x - 48.0)).max_h(ui.size.y - 48.0).pad(o.pad).gap(14.0).radius(24.0).bg(t.flyout).stroke(t.flyout_stroke, 1.0).shadow(36.0).fade(k).zoom(0.96 + 0.04 * k);
            ui.boxed(card, Kind::Col, l, Sense::BLOCK, |ui| { ui.me().role = Role::Dialog; f(ui) })
        });
        if o.closes && (self.take_key(vk::ESCAPE, Mods::NONE) || (self.acts.pressed == id && !self.pressed_on(card))) { *open = false; }
        Some(r)
    }
    /// Asks before something is done; true once, when the answer is yes.
    #[track_caller]
    pub fn ask(&mut self, open: &mut bool, q: Question) -> bool {
        let mut yes = false;
        let mut shut = false;
        self.modal(open, ModalOptions { width: 400.0, ..Default::default() }, |ui| {
            ui.text(Text::new(q.title).size(17.0).semi().wrap());
            if !q.text.is_empty() { ui.text(Text::new(q.text).muted().wrap()); }
            ui.row(lay().gap(10.0).justify(Justify::End).pads(0.0, 6.0, 0.0, 0.0), |ui| {
                shut = ui.button(q.no).clicked;
                let b = crate::Button::new(q.yes);
                yes = if q.danger { b.danger() } else { b.primary() }.show(ui).clicked || ui.take_key(vk::RETURN, Mods::NONE);
            });
        });
        if yes || shut { *open = false; }
        yes
    }

    pub(crate) fn show_tip(&mut self, id: Id, by: Rect, words: &str) {
        let id = id.with("tip");
        let k = self.anim_from(id.with("in"), 0.0, 1.0, 110.0);
        let t = &self.theme;
        let l = lay().pad_xy(10.0, 5.0).radius(10.0).bg(t.flyout_raised).stroke(t.flyout_stroke, 1.0).shadow(12.0).max_w(320.0).fade(k);
        self.layer(id, Place::Beside { anchor: by, side: Side::BelowCenter, gap: 6.0, match_w: false }, false, Kind::Col, l, Sense::NONE, |ui| { ui.text(Text::new(words).size(12.0).wrap()); });
    }
    pub(crate) fn show_dragged(&mut self) {
        let Some(d) = &self.drag else { return };
        let (words, at) = (d.label.clone(), self.pos + vec2(if self.rtl { -12.0 } else { 12.0 }, 12.0));
        let t = &self.theme;
        let l = lay().pad_xy(12.0, 6.0).gap(8.0).radius(14.0).bg(t.flyout_raised).stroke(t.accent, 1.0).shadow(16.0).fade(0.94);
        self.layer(Id::new("dragged"), Place::At(at), false, Kind::Row, l, Sense::NONE, |ui| { if !words.is_empty() { ui.text(Text::new(words).medium()); } });
    }
    pub(crate) fn show_toasts(&mut self) {
        if self.toasts.is_empty() { return; }
        let id = Id::new("toasts");
        let now = self.now;
        // The pointer on one holds them all.
        let held = self.toasts.iter().any(|t| self.hot.contains(&id.with(t.2)));
        if held { for t in &mut self.toasts { t.1 = t.1.max(now - t.0.ms as f64 / 1000.0 + 1.0); } }
        self.toasts.retain(|t| (now - t.1) * 1000.0 < t.0.ms as f64 + 180.0);
        let all: Vec<_> = self.toasts.iter().map(|t| (t.0.clone(), t.1, t.2)).collect();
        if all.is_empty() { return; }
        let mut shut = None;
        self.layer(id, Place::Window, false, Kind::Col, lay().justify(Justify::End).align(Align::Center).gap(8.0).pads(24.0, 0.0, 24.0, 24.0), Sense::NONE, |ui| {
            for (t, since, n) in all {
                let left = t.ms as f64 / 1000.0 - (now - since);
                let me = id.with(n);
                let k = ui.anim_from(me.with("in"), 0.0, if left > 0.0 { 1.0 } else { 0.0 }, 180.0);
                if left > 0.0 { ui.repaint_after((left * 1000.0) as u32 + 10); }
                let th = &ui.theme;
                let (icon, ink) = match t.kind { ToastKind::Info => ("info", th.text2), ToastKind::Good => ("check", th.success), ToastKind::Warning => ("warning", th.warning), ToastKind::Bad => ("warning-circle", th.danger) };
                let l = lay().fit().min_h(44.0).max_w(560.0).pads(14.0, 6.0, if t.action.is_some() { 6.0 } else { 18.0 }, 6.0).gap(10.0).radius(22.0).bg(th.flyout_raised).stroke(th.flyout_stroke, 1.0).shadow(22.0).fade(k).shift(0.0, 14.0 * (1.0 - k));
                ui.boxed(me, Kind::Row, l, Sense::HOVER | Sense::BLOCK, |ui| {
                    ui.icon(icon, 19.0, ink);
                    ui.text(Text::new(t.words.as_str()).medium().lines(3));
                    if let Some((label, code)) = &t.action && crate::Button::new(label).small().kind(super::Kind::Accent).show(ui).clicked { shut = Some((n, *code)); }
                });
            }
        });
        if let Some((n, code)) = shut { self.toast_hit = Some(code); self.toasts.retain(|t| t.2 != n); self.again = true; }
    }
}
