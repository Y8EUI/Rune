use crate::geom::*;
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, Ui};
use crate::window::Cmd;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    /// The one thing to do on a screen.
    Primary,
    /// A quiet pill.
    #[default] Soft,
    /// The quiet pill with words in the accent colour.
    Accent,
    /// Nothing until it is pointed at.
    Ghost,
    /// Only an outline.
    Outline,
    Danger,
    /// In Discord's own blue.
    Discord,
}

/// A button with choices. `ui.button("..")`, `ui.primary("..")` and the like are the short ways.
#[derive(Clone, Copy, Debug)]
pub struct Button<'a> { label: &'a str, icon: Option<&'a str>, end_icon: Option<&'a str>, keys: Option<&'a str>, kind: Kind, h: f32, size: f32, wide: bool, on: bool, busy: bool, grow: bool }
impl<'a> Button<'a> {
    pub fn new(label: &'a str) -> Button<'a> { Button { label, icon: None, end_icon: None, keys: None, kind: Kind::Soft, h: 36.0, size: 13.0, wide: false, on: true, busy: false, grow: false } }
    pub fn icon(mut self, name: &'a str) -> Self { self.icon = Some(name); self }
    pub fn end_icon(mut self, name: &'a str) -> Self { self.end_icon = Some(name); self }
    /// A hotkey shown after the words.
    pub fn keys(mut self, k: &'a str) -> Self { self.keys = (!k.is_empty()).then_some(k); self }
    pub fn kind(mut self, k: Kind) -> Self { self.kind = k; self }
    pub fn primary(self) -> Self { self.kind(Kind::Primary) }
    pub fn ghost(self) -> Self { self.kind(Kind::Ghost) }
    pub fn danger(self) -> Self { self.kind(Kind::Danger) }
    pub fn large(mut self) -> Self { self.h = 40.0; self.size = 14.0; self }
    pub fn small(mut self) -> Self { self.h = 28.0; self.size = 12.0; self }
    /// As wide as its place.
    pub fn wide(mut self) -> Self { self.wide = true; self }
    /// Shares what is left of a row.
    pub fn grow(mut self) -> Self { self.grow = true; self }
    pub fn enabled(mut self, on: bool) -> Self { self.on = on; self }
    /// A turning ring instead of its icon, and deaf meanwhile.
    pub fn busy(mut self, busy: bool) -> Self { self.busy = busy; self }
    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response {
        let id = ui.id();
        let on = self.on && !self.busy;
        ui.enabled(on, |ui| self.draw(ui, id))
    }
    fn draw(self, ui: &mut Ui, id: Id) -> Response {
        let sense = Sense::CLICK | Sense::FOCUS;
        let r = ui.respond(id, sense);
        let hover = ui.fade(id.with("h"), r.hovered);
        let press = ui.anim(id.with("p"), (r.down && r.hovered) as u8 as f32, 90.0);
        let t = &ui.theme;
        let (rest, over, held, mut ink) = match self.kind {
            Kind::Primary => (t.accent, t.accent_hover, t.accent_pressed, t.on_accent),
            Kind::Soft => (t.hover_fill, t.ghost_hover, t.press_fill, t.text),
            Kind::Accent => (t.hover_fill, t.ghost_hover, t.press_fill, t.accent_text),
            Kind::Ghost | Kind::Outline => (Color::CLEAR, t.hover_fill, t.press_fill, t.text),
            Kind::Discord => (Color::rgb(0x5865F2), Color::rgb(0x4752C4), Color::rgb(0x3C45A5), Color::rgb(0xFFFFFF)),
            Kind::Danger => (t.danger.fade(0.14), t.danger.fade(0.24), t.danger.fade(0.1), t.danger),
        };
        if self.kind == Kind::Ghost { ink = t.text2.mix(t.text, hover); }
        let stroke = t.control_stroke;
        let bg = rest.mix(over, hover).mix(held, press);
        let bare = self.label.is_empty();
        let side = if bare { 0.0 } else { (self.h * 0.45).round() };
        let mut l = lay().fit().h(self.h).gap(8.0).pads(if self.icon.is_some() && !bare { side - 3.0 } else { side }, 0.0, side, 0.0).center().radius(self.h / 2.0).bg(bg).zoom(1.0 - 0.025 * press);
        if bare { l = l.w(self.h); }
        if self.kind == Kind::Outline { l = l.stroke(stroke, 1.0); }
        if self.wide { l = l.wide(); }
        if self.grow { l = l.grow(); }
        ui.boxed(id, crate::layout::Kind::Row, l, sense, |ui| {
            let me = ui.me();
            me.cursor = Some(Cursor::Hand);
            me.role = Role::Button;
            me.name = Some(self.label.into());
            let ic = if self.size > 13.0 { 20.0 } else { (self.size + 5.0).round() };
            if self.busy { ui.spinner(ic, ink); } else if let Some(i) = self.icon { ui.icon(i, ic, ink); }
            if !bare { ui.text(Text::new(self.label).size(self.size).weight(if matches!(self.kind, Kind::Primary | Kind::Discord) { crate::Weight::Semi } else { crate::Weight::Medium }).color(ink)); }
            if let Some(k) = self.keys { ui.key_caps(k, Some(ink)); }
            if let Some(i) = self.end_icon { ui.icon(i, ic - 4.0, ink.fade(0.8)); }
        });
        r
    }
}

impl Ui {
    #[track_caller]
    pub fn button(&mut self, label: &str) -> Response { Button::new(label).show(self) }
    #[track_caller]
    pub fn primary(&mut self, label: &str) -> Response { Button::new(label).primary().show(self) }
    #[track_caller]
    pub fn ghost(&mut self, label: &str) -> Response { Button::new(label).ghost().show(self) }
    #[track_caller]
    pub fn danger(&mut self, label: &str) -> Response { Button::new(label).danger().show(self) }

    /// A round button of 36 with only an icon; `name` is its tooltip.
    #[track_caller]
    pub fn icon_button(&mut self, icon: &str, name: &str) -> Response { let id = self.id(); self.icon_button_id(id, icon, name, 36.0, false) }
    /// Any size, and `on` lights it in the accent colour (a tool that is chosen).
    #[track_caller]
    pub fn icon_toggle(&mut self, icon: &str, name: &str, size: f32, on: bool) -> Response { let id = self.id(); self.icon_button_id(id, icon, name, size, on) }
    pub(crate) fn icon_button_id(&mut self, id: Id, icon: &str, name: &str, size: f32, on: bool) -> Response {
        let sense = Sense::CLICK | Sense::FOCUS;
        let r = self.respond(id, sense);
        let (h, p, lit) = (self.fade(id.with("h"), r.hovered), self.anim(id.with("p"), (r.down && r.hovered) as u8 as f32, 90.0), self.fade(id.with("on"), on));
        let t = &self.theme;
        let bg = Color::CLEAR.mix(t.icon_hover, h).mix(t.press_fill, p).mix(t.accent_chosen, lit);
        let ink = t.text2.mix(t.text, h).mix(t.accent_text, lit);
        self.canvas_id(id, lay().size(size, size).radius(size / 2.0).bg(bg).zoom(1.0 - 0.04 * p), sense, |c, _| {
            let s = if size >= 32.0 { 18.0 } else { (size * 0.58).round() };
            c.icon(icon, Rect::around(c.rect().center(), s, s), ink);
        });
        self.name(id, name, Role::Button);
        if !name.is_empty() { self.tip(&r, name); }
        r
    }

    /// Words that take you elsewhere.
    #[track_caller]
    pub fn link(&mut self, label: &str) -> Response {
        let id = self.id();
        let sense = Sense::CLICK | Sense::FOCUS;
        let r = self.respond(id, sense);
        let c = if r.hovered && !r.down { self.theme.accent_text.mix(self.theme.text, 0.25) } else { self.theme.accent_text };
        let t = Text::new(label).size(12.0).medium().color(c);
        let t = if r.hovered { t.underline() } else { t };
        self.text_id(id, t, lay().fit().radius(4.0));
        let n = self.tree.nodes.last_mut().expect("just added");
        (n.sense, n.cursor, n.role) = (sense, Some(Cursor::Hand), Role::Link);
        r
    }

    /// Key caps for a hotkey ("Alt+F8"), always left to right.
    #[track_caller]
    pub fn key_caps(&mut self, keys: &str, ink: Option<Color>) {
        let id = self.id();
        let (c, fill, line) = match ink { Some(c) => (c, c.fade(0.12), c.fade(0.18)), None => (self.theme.text, self.theme.box_fill, self.theme.stroke) };
        self.boxed(id, crate::layout::Kind::Row, lay().fit().gap(3.0), Sense::NONE, |ui| {
            ui.direction(false, |ui| for k in keys.split('+') {
                ui.row(lay().fit().h(20.0).min_w(20.0).pad_xy(6.0, 0.0).center().radius(6.0).bg(fill).stroke(line, 1.0), |ui| { ui.text(Text::new(k).size(11.0).medium().ltr().color(c)); });
            });
            ui.me().rtl = false;
        });
    }

    /// Minimise, maximise, close: at the end of the strip they are written in.
    #[track_caller]
    pub fn caption_buttons(&mut self) {
        let id = self.id();
        if self.above > 0.0 { return; }
        let (max, full) = (self.win.maximized, self.win.fullscreen);
        self.boxed(id, crate::layout::Kind::Row, lay().fit(), Sense::NONE, |ui| {
            for (n, what) in [Caption::Min, Caption::Max, Caption::Close].into_iter().enumerate() {
                if full && what == Caption::Max { continue; }
                let id = id.with(n);
                let r = ui.respond(id, Sense::CLICK);
                let h = ui.anim(id.with("h"), r.hovered as u8 as f32, 100.0);
                let t = &ui.theme;
                let close = what == Caption::Close;
                let over = if close { Color::rgb(0xE5484D) } else { t.icon_hover };
                let ink = t.text2.mix(if close { Color::WHITE } else { t.text }, h);
                let bg = Color::CLEAR.mix(if r.down { over.fade(0.7) } else { over }, h);
                ui.canvas_id(id, lay().size(46.0, 34.0), Sense::CLICK, |p, _| {
                    p.fill(p.rect(), 0.0, bg);
                    // Hairlines on whole pixels.
                    let k = p.scale();
                    let w = (k.round() / k).max(1.0 / k);
                    let snap = |v: f32| (v * k).round() / k;
                    let c = p.rect().center();
                    let b = rect(snap(c.x - 5.0), snap(c.y - 5.0), snap(10.0), snap(10.0));
                    match what {
                        Caption::Min => p.fill(rect(b.x, snap(c.y), b.w, w), 0.0, ink),
                        Caption::Max if max => {
                            p.stroke(rect(b.x, b.y + 2.0, b.w - 2.0, b.h - 2.0), 1.5, w, ink);
                            p.fill(rect(b.x + 3.0, b.y, b.w - 4.0, w), 0.0, ink);
                            p.fill(rect(b.right() - w, b.y + 1.0, w, b.h - 4.0), 0.0, ink);
                        }
                        Caption::Max => p.stroke(b, 1.5, w, ink),
                        _ => { p.line(b.pos(), vec2(b.right(), b.bottom()), 1.1, ink); p.line(vec2(b.right(), b.y), vec2(b.x, b.bottom()), 1.1, ink); }
                    }
                });
                let node = ui.tree.nodes.last_mut().expect("just added");
                (node.caption, node.cursor) = (Some(what), None);
                if r.clicked { ui.command(match what { Caption::Min => Cmd::Minimize, Caption::Max => Cmd::ToggleMaximize, _ => Cmd::Close }); }
            }
        });
    }
}
