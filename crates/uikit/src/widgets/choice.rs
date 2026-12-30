use crate::geom::*;
use crate::input::{Mods, vk};
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, Ui};

/// A pill that glides under the chosen one of a group: drawn first, where that one stood.
fn glide(ui: &mut Ui, group: Id, chosen: Option<Id>, radius: f32, c: Color) {
    let Some(chosen) = chosen else { return };
    let (Some(g), Some(r)) = (ui.rect_of(group), ui.rect_of(chosen)) else { return };
    let r = r.offset(Vec2::ZERO - g.pos());
    let s = |ui: &mut Ui, n: u8, v: f32| ui.spring(group.with(("glide", n)), v);
    let at = rect(s(ui, 0, r.x), s(ui, 1, r.y), s(ui, 2, r.w), s(ui, 3, r.h));
    ui.canvas_id(group.with("piece"), lay().over(), Sense::NONE, |p, _| p.fill(at, radius, c));
}

impl Ui {
    /// An on/off switch.
    #[track_caller]
    pub fn toggle(&mut self, on: &mut bool) -> Response { let id = self.id(); self.toggle_id(id, on) }
    pub(crate) fn toggle_id(&mut self, id: Id, on: &mut bool) -> Response {
        let sense = Sense::CLICK | Sense::FOCUS;
        let mut r = self.respond(id, sense);
        if r.clicked { *on = !*on; r.changed = true; }
        let k = self.anim(id.with("on"), *on as u8 as f32, 190.0);
        let held = self.anim(id.with("held"), r.down as u8 as f32, 120.0);
        let h = self.fade(id.with("h"), r.hovered);
        let t = &self.theme;
        let track = t.stroke_strong.mix(t.control_stroke, h * 0.35).mix(t.accent.mix(t.accent_hover, h), k);
        let knob = if t.light { Color::WHITE } else { t.text2 }.mix(t.on_accent, k);
        self.canvas_id(id, lay().size(44.0, 26.0).radius(13.0), sense, |p, _| {
            p.fill(p.rect(), 13.0, track);
            // It stretches while it slides and while it is held.
            let w = 20.0 + 5.0 * (4.0 * k * (1.0 - k)).max(held);
            let x = 3.0 + (44.0 - 6.0 - w) * k;
            let r = p.flip(rect(x, 3.0, w, 20.0));
            p.fill(r, 10.0, knob);
        });
        self.name(id, "", Role::Toggle);
        r
    }

    /// A box to tick, with its words.
    #[track_caller]
    pub fn checkbox(&mut self, on: &mut bool, label: &str) -> Response {
        let id = self.id();
        let mut r = self.respond(id, Sense::CLICK | Sense::FOCUS);
        if r.clicked { *on = !*on; r.changed = true; }
        let (k, h) = (self.anim(id.with("on"), *on as u8 as f32, 140.0), self.fade(id.with("h"), r.hovered));
        let t = &self.theme;
        let (line, fill, tick) = (t.control_stroke.mix(t.text2, h).mix(t.accent, k), t.field.mix(t.accent, k), t.on_accent);
        self.labelled(id, label, move |p| {
            p.fill(p.rect(), 6.0, fill);
            p.stroke(p.rect(), 6.0, 1.5, line);
            if k > 0.0 { let c = p.rect().center(); p.zoom(0.6 + 0.4 * k, c, |p| p.icon("check", Rect::around(c, 14.0, 14.0), tick.fade(k))); }
        });
        r
    }
    /// One of several: chosen when `value` is `this`.
    #[track_caller]
    pub fn radio<T: PartialEq>(&mut self, value: &mut T, this: T, label: &str) -> Response {
        let id = self.id();
        let mut r = self.respond(id, Sense::CLICK | Sense::FOCUS);
        let mut on = *value == this;
        if r.clicked && !on { *value = this; on = true; r.changed = true; }
        self.radio_draw(id, r, on, label)
    }
    fn radio_draw(&mut self, id: Id, r: Response, on: bool, label: &str) -> Response {
        let (k, h) = (self.anim(id.with("on"), on as u8 as f32, 140.0), self.fade(id.with("h"), r.hovered));
        let t = &self.theme;
        let (line, fill, dot) = (t.control_stroke.mix(t.text2, h).mix(t.accent, k), t.field.mix(t.accent, k), t.on_accent);
        self.labelled(id, label, move |p| {
            p.fill(p.rect(), 10.0, fill);
            p.stroke(p.rect(), 10.0, 1.5, line);
            if k > 0.0 { p.circle(p.rect().center(), 4.0 * k, dot); }
        });
        r
    }
    fn labelled(&mut self, id: Id, label: &str, mark: impl FnOnce(&mut crate::paint::Painter)) {
        self.boxed(id, Kind::Row, lay().fit().gap(9.0).min_h(28.0).radius(6.0), Sense::CLICK | Sense::FOCUS, |ui| {
            let me = ui.me();
            (me.cursor, me.role, me.name) = (Some(Cursor::Hand), Role::Choice, Some(label.into()));
            ui.canvas(lay().size(20.0, 20.0), Sense::NONE, |p, _| mark(p));
            if !label.is_empty() { ui.text(Text::new(label).lines(2)); }
        });
    }

    /// A few choices side by side in one pill, the chosen one in the accent colour. An empty icon or label is left out.
    #[track_caller]
    pub fn segmented_icons<T: PartialEq + Clone>(&mut self, value: &mut T, items: &[(T, &str, &str)]) -> Response { let id = self.id(); self.segments(id, value, items, false) }
    #[track_caller]
    pub fn segmented<T: PartialEq + Clone>(&mut self, value: &mut T, items: &[(T, &str)]) -> Response {
        let id = self.id();
        let all: Vec<(T, &str, &str)> = items.iter().map(|(v, l)| (v.clone(), "", *l)).collect();
        self.segments(id, value, &all, false)
    }
    /// The same as wide as its place, every choice as wide as the others.
    #[track_caller]
    pub fn segmented_wide<T: PartialEq + Clone>(&mut self, value: &mut T, items: &[(T, &str, &str)]) -> Response { let id = self.id(); self.segments(id, value, items, true) }

    fn segments<T: PartialEq + Clone>(&mut self, id: Id, value: &mut T, items: &[(T, &str, &str)], wide: bool) -> Response {
        let mut r = self.respond(id, Sense::FOCUS);
        self.arrows(&mut r, value, items.iter().map(|i| &i.0), !self.rtl);
        for (n, it) in items.iter().enumerate() { let c = self.respond(id.with(n), Sense::CLICK); if c.clicked { if *value != it.0 { *value = it.0.clone(); r.changed = true; } r.clicked = true; } }
        let chosen = items.iter().position(|i| i.0 == *value).map(|n| id.with(n));
        let (track, accent) = (self.theme.field, self.theme.accent);
        let l = lay().h(38.0).pad(3.0).gap(2.0).radius(19.0).bg(track);
        self.boxed(id, Kind::Row, if wide { l.wide() } else { l.fit_w() }, Sense::FOCUS, |ui| {
            glide(ui, id, chosen, 16.0, accent);
            for (n, (_, icon, label)) in items.iter().enumerate() {
                let me = id.with(n);
                let c = ui.respond(me, Sense::CLICK);
                let (h, on) = (ui.fade(me.with("h"), c.hovered), ui.anim(me.with("on"), (chosen == Some(me)) as u8 as f32, 160.0));
                let ink = ui.theme.text2.mix(ui.theme.text, h).mix(ui.theme.on_accent, on);
                let l = lay().h(32.0).gap(7.0).pad_xy(14.0, 0.0).center().radius(16.0).min_w(44.0);
                ui.boxed(me, Kind::Row, if wide { l.grow() } else { l.fit_w().h(32.0) }, Sense::CLICK, |ui| {
                    let m = ui.me();
                    (m.cursor, m.role, m.name) = (Some(Cursor::Hand), Role::Choice, Some((*label).into()));
                    if !icon.is_empty() { ui.icon(icon, 17.0, ink); }
                    if !label.is_empty() { ui.text(Text::new(*label).medium().color(ink)); }
                });
            }
        });
        r
    }
    /// The arrow keys go through a group's choices. `ahead`: the right arrow goes on.
    fn arrows<'a, T: PartialEq + Clone + 'a>(&mut self, r: &mut Response, value: &mut T, all: impl Iterator<Item = &'a T>, ahead: bool) {
        if !r.focused { return; }
        let (l, rt) = (self.take_key(vk::LEFT, Mods::NONE), self.take_key(vk::RIGHT, Mods::NONE));
        let by = (self.take_key(vk::DOWN, Mods::NONE) || if ahead { rt } else { l }) as i32 - (self.take_key(vk::UP, Mods::NONE) || if ahead { l } else { rt }) as i32;
        if by == 0 { return; }
        let all: Vec<&T> = all.collect();
        let at = all.iter().position(|v| **v == *value).unwrap_or(0) as i32;
        let to = (at + by).clamp(0, all.len() as i32 - 1) as usize;
        if let Some(v) = all.get(to) && **v != *value { *value = (*v).clone(); r.changed = true; }
    }

    /// Words side by side with a line under the chosen one: the parts of a page.
    #[track_caller]
    pub fn tabs<T: PartialEq + Clone>(&mut self, value: &mut T, items: &[(T, &str)]) -> Response {
        let id = self.id();
        let mut r = self.respond(id, Sense::FOCUS);
        self.arrows(&mut r, value, items.iter().map(|i| &i.0), !self.rtl);
        for (n, it) in items.iter().enumerate() { if self.respond(id.with(n), Sense::CLICK).clicked && *value != it.0 { *value = it.0.clone(); r.changed = true; } }
        let chosen = items.iter().position(|i| i.0 == *value).map(|n| id.with(n));
        let (accent, line) = (self.theme.accent_text, self.theme.stroke);
        self.boxed(id, Kind::Row, lay().h(40.0).gap(22.0).radius(8.0), Sense::FOCUS, |ui| {
            ui.canvas_id(id.with("line"), lay().over(), Sense::NONE, |p, _| { let s = p.size(); p.fill(rect(0.0, s.y - 1.0, s.x, 1.0), 0.0, line); });
            if let Some(c) = chosen && let (Some(g), Some(b)) = (ui.rect_of(id), ui.rect_of(c)) {
                let (x, w) = (ui.spring(id.with("x"), b.x - g.x), ui.spring(id.with("w"), b.w));
                ui.canvas_id(id.with("mark"), lay().over(), Sense::NONE, |p, _| { let y = p.size().y - 2.5; p.fill(rect(x, y, w, 2.5), 1.25, accent); });
            }
            for (n, (_, label)) in items.iter().enumerate() {
                let me = id.with(n);
                let c = ui.respond(me, Sense::CLICK);
                let h = ui.fade(me.with("h"), c.hovered || chosen == Some(me));
                let ink = ui.theme.text2.mix(ui.theme.text, h);
                ui.boxed(me, Kind::Row, lay().tall(), Sense::CLICK, |ui| { let m = ui.me(); (m.cursor, m.role) = (Some(Cursor::Hand), Role::Choice); ui.text(Text::new(*label).size(14.0).medium().color(ink)); });
            }
        });
        r
    }

    /// The side bar's pages: an icon and a name each, a pill gliding to the chosen one. (value, icon, label)
    #[track_caller]
    pub fn nav<T: PartialEq + Clone>(&mut self, value: &mut T, items: &[(T, &str, &str)]) -> Response {
        let id = self.id();
        let mut r = self.respond(id, Sense::FOCUS);
        self.arrows(&mut r, value, items.iter().map(|i| &i.0), true);
        for (n, it) in items.iter().enumerate() { let c = self.respond(id.with(n), Sense::CLICK); if c.clicked { r.clicked = true; if *value != it.0 { *value = it.0.clone(); r.changed = true; } } }
        let chosen = items.iter().position(|i| i.0 == *value).map(|n| id.with(n));
        let accent = self.theme.accent;
        self.boxed(id, Kind::Col, lay().gap(4.0).radius(18.0), Sense::FOCUS, |ui| {
            glide(ui, id, chosen, 18.0, accent);
            for (n, (_, icon, label)) in items.iter().enumerate() {
                let me = id.with(n);
                let c = ui.respond(me, Sense::CLICK);
                let (h, on) = (ui.fade(me.with("h"), c.hovered), ui.anim(me.with("on"), (chosen == Some(me)) as u8 as f32, 160.0));
                let ink = ui.theme.text2.mix(ui.theme.text, h).mix(ui.theme.on_accent, on);
                let bg = Color::CLEAR.mix(ui.theme.hover_fill, h * (1.0 - on));
                ui.boxed(me, Kind::Row, lay().h(36.0).pad_xy(13.0, 0.0).gap(11.0).radius(18.0).bg(bg), Sense::CLICK, |ui| {
                    let m = ui.me();
                    (m.cursor, m.role, m.name) = (Some(Cursor::Hand), Role::Choice, Some((*label).into()));
                    ui.icon(icon, 19.0, ink);
                    ui.text(Text::new(*label).medium().color(ink));
                });
            }
        });
        r
    }

    /// A card that is one of several choices; put into it what you like.
    #[track_caller]
    pub fn choice_card(&mut self, chosen: bool, l: Lay, f: impl FnOnce(&mut Ui)) -> Response {
        let id = self.id();
        let sense = Sense::CLICK | Sense::FOCUS;
        let r = self.respond(id, sense);
        let (h, on, p) = (self.fade(id.with("h"), r.hovered), self.fade(id.with("on"), chosen), self.anim(id.with("p"), (r.down && r.hovered) as u8 as f32, 90.0));
        let t = &self.theme;
        let bg = t.choice_fill.mix(t.hover_fill, h).mix(t.accent_soft, on);
        let line = Color::CLEAR.mix(t.stroke_strong, h).mix(t.accent, on);
        let l = Lay { radius: if l.radius > 0.0 { l.radius } else { 16.0 }, pad: if l.pad == [0.0; 4] { [14.0, 12.0, 14.0, 12.0] } else { l.pad }, ..l };
        self.boxed(id, Kind::Col, l.bg(bg).stroke(line, 1.5).zoom(1.0 - 0.012 * p), sense, |ui| { let m = ui.me(); (m.cursor, m.role) = (Some(Cursor::Hand), Role::Choice); f(ui) });
        r
    }
}
