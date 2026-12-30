use crate::geom::*;
use crate::input::{Mods, vk};
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, Ui};
use rune_core::text::t;

/// Choices in a list that opens under a button. Give the value and every choice with its words.
pub struct Dropdown<'a, T: PartialEq + Clone> { v: &'a mut T, items: Vec<(T, &'a str, &'a str)>, w: Option<f32>, search: bool, hint: &'a str, on: bool, h: f32, icon: Option<&'a str>, fit: bool }
#[derive(Default)]
struct State { open: bool, find: String, at: Option<usize>, fresh: bool }
impl<'a, T: PartialEq + Clone> Dropdown<'a, T> {
    pub fn new<S: AsRef<str>>(v: &'a mut T, items: &'a [(T, S)]) -> Dropdown<'a, T> {
        Dropdown { v, items: items.iter().map(|(v, s)| (v.clone(), s.as_ref(), "")).collect(), w: None, search: false, hint: "", on: true, h: 36.0, icon: None, fit: false }
    }
    /// Each choice with a quiet second line.
    pub fn detailed<S: AsRef<str>, D: AsRef<str>>(v: &'a mut T, items: &'a [(T, S, D)]) -> Dropdown<'a, T> {
        Dropdown { v, items: items.iter().map(|(v, s, d)| (v.clone(), s.as_ref(), d.as_ref())).collect(), w: None, search: false, hint: "", on: true, h: 36.0, icon: None, fit: false }
    }
    pub fn width(mut self, px: f32) -> Self { self.w = Some(px); self }
    /// Only as wide as the chosen words.
    pub fn fit(mut self) -> Self { self.fit = true; self }
    /// A field that filters the list.
    pub fn search(mut self) -> Self { self.search = true; self }
    /// Shown when the value is none of the choices.
    pub fn hint(mut self, s: &'a str) -> Self { self.hint = s; self }
    pub fn icon(mut self, name: &'a str) -> Self { self.icon = Some(name); self }
    pub fn enabled(mut self, on: bool) -> Self { self.on = on; self }
    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response { let id = ui.id(); let on = self.on; ui.enabled(on, |ui| self.draw(ui, id)) }
    fn draw(self, ui: &mut Ui, id: Id) -> Response {
        let sense = Sense::CLICK | Sense::FOCUS;
        let mut s: State = ui.take(id);
        // While the list is open these are its own: the focused box under it would only shut it.
        let enter = s.open && !self.search && (ui.take_key(vk::RETURN, Mods::NONE) || ui.take_key(vk::SPACE, Mods::NONE));
        let mut r = ui.respond(id, sense);
        let chosen = self.items.iter().position(|i| i.0 == *self.v);
        if r.focused && !s.open {
            let by = ui.take_key(vk::DOWN, Mods::NONE) as i32 - ui.take_key(vk::UP, Mods::NONE) as i32;
            if by != 0 && !self.items.is_empty() { let to = chosen.map_or(0, |c| (c as i32 + by).clamp(0, self.items.len() as i32 - 1) as usize); if Some(to) != chosen { *self.v = self.items[to].0.clone(); r.changed = true; } }
        }
        if r.clicked { s.open = !s.open; s.find.clear(); s.at = None; s.fresh = s.open; }
        let chosen = self.items.iter().position(|i| i.0 == *self.v);
        let (h, o) = (ui.fade(id.with("h"), r.hovered), ui.fade(id.with("o"), s.open));
        let th = &ui.theme;
        let (bg, line, ink, quiet) = (th.field.mix(th.field_hover, h), th.stroke_strong.mix(th.control_stroke, h).mix(th.accent, o), th.text, th.text2);
        let l = lay().h(self.h).pads(if self.icon.is_some() { 12.0 } else { 15.0 }, 0.0, 12.0, 0.0).gap(9.0).radius(self.h / 2.0).bg(bg).stroke(line, 1.0 + 0.5 * o);
        let l = match self.w { Some(w) => l.w(w), None if self.fit => l.fit_w(), None => l.wide().min_w(90.0) };
        ui.boxed(id, Kind::Row, l, sense, |ui| {
            let m = ui.me();
            (m.cursor, m.role, m.name) = (Some(Cursor::Hand), Role::Choice, Some(chosen.map_or(self.hint, |c| self.items[c].1).into()));
            if let Some(i) = self.icon { ui.icon(i, 17.0, quiet); }
            match chosen { Some(c) => ui.text_in(Text::new(self.items[c].1).color(ink), lay().grow()), None => ui.text_in(Text::new(self.hint).color(quiet), lay().grow()) };
            ui.canvas(lay().size(14.0, 14.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.turn(180.0 * o, c, |p| p.icon("caret-down", Rect::around(c, 14.0, 14.0), quiet)); });
        });
        if s.open {
            let mut open = true;
            let pick = ui.popup(&r, &mut open, crate::PopupOptions { match_width: true, ..Default::default() }, |ui| list(ui, id, &self.items, chosen, &mut s, self.search, enter)).flatten();
            if let Some(i) = pick { if chosen != Some(i) { *self.v = self.items[i].0.clone(); r.changed = true; } open = false; }
            if s.open && !open && self.search { ui.focus(id); }
            s.open = open;
        }
        ui.keep(id, s);
        r
    }
}
fn list<T>(ui: &mut Ui, id: Id, items: &[(T, &str, &str)], chosen: Option<usize>, s: &mut State, search: bool, mut enter: bool) -> Option<usize> {
    if search {
        let f = id.with("find");
        let r = crate::TextField::new(&mut s.find).search().hint(&t("picker.search")).show_id(ui, f);
        if s.fresh { ui.focus(f); }
        if r.changed { s.at = Some(0); }
        // The field takes Enter for itself: here it means the line that is lit.
        enter = r.entered;
        ui.space(6.0);
    }
    let find = s.find.trim().to_lowercase();
    let shown: Vec<usize> = (0..items.len()).filter(|&i| find.is_empty() || items[i].1.to_lowercase().contains(&find) || items[i].2.to_lowercase().contains(&find)).collect();
    let tall = if items.iter().any(|i| !i.2.is_empty()) { 48.0 } else { 34.0 };
    if s.at.is_none() { s.at = chosen.and_then(|c| shown.iter().position(|&i| i == c)); }
    let by = ui.take_key(vk::DOWN, Mods::NONE) as i32 - ui.take_key(vk::UP, Mods::NONE) as i32;
    if by != 0 && !shown.is_empty() { s.at = Some(s.at.map_or(0, |a| (a as i32 + by).rem_euclid(shown.len() as i32) as usize)); }
    let mut pick = None;
    if enter || ui.take_key(vk::RETURN, Mods::NONE) { pick = s.at.and_then(|a| shown.get(a).copied()); }
    if shown.is_empty() { ui.row(lay().h(44.0).center(), |ui| { ui.text(Text::new(t("picker.noResults")).size(12.0).muted()); }); return None; }
    // Wide enough for the widest line, as only the ones in sight are written.
    let wide = shown.iter().take(400).max_by_key(|&&i| items[i].1.chars().count().max(items[i].2.chars().count())).map_or(0.0, |&i| ui.measure(items[i].1).x.max(ui.measure(Text::new(items[i].2).size(11.5)).x));
    let view = (shown.len() as f32 * tall).min(tall * 8.5);
    let scroll = id.with("scroll");
    if s.fresh || by != 0 { let at = s.at.unwrap_or(0) as f32 * tall; let st = ui.scrolls.entry(scroll).or_default(); (st.view, st.content) = (view, shown.len() as f32 * tall); let to = if s.fresh { at - (view - tall) / 2.0 } else { st.to.clamp(at + tall - view, at) }.clamp(0.0, st.most()); st.to = to; if s.fresh { st.at = to; } }
    s.fresh = false;
    let moved = ui.mouse_moved();
    ui.scroll_id(scroll, lay().max_h(view).min_w((wide + 60.0).min(420.0)), |ui| {
        ui.rows(shown.len(), tall, 0.0, |ui, n| {
            let i = shown[n];
            let me = id.with(("item", i));
            let r = ui.respond(me, Sense::CLICK);
            if r.clicked { pick = Some(i); }
            if r.hovered && moved { s.at = Some(n); }
            let on = chosen == Some(i);
            let th = &ui.theme;
            let bg = if s.at == Some(n) { th.ghost_hover } else { Color::CLEAR };
            let (ink, accent) = (if on { th.accent_text } else { th.text }, th.accent_text);
            ui.boxed(me, Kind::Row, lay().tall().pad_xy(10.0, 0.0).gap(10.0).radius(10.0).bg(bg), Sense::CLICK, |ui| {
                let m = ui.me();
                (m.role, m.name) = (Role::Choice, Some(items[i].1.into()));
                ui.col(lay().grow(), |ui| {
                    ui.text(Text::new(items[i].1).weight(if on { crate::Weight::Medium } else { crate::Weight::Regular }).color(ink));
                    if !items[i].2.is_empty() { ui.text(Text::new(items[i].2).size(11.5).muted()); }
                });
                if on { ui.icon("check", 15.0, accent); }
            });
        });
    });
    pick
}
