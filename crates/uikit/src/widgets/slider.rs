use crate::geom::*;
use crate::input::{Mods, vk};
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, Ui};
use std::ops::RangeInclusive;

/// Any number a slider or a number field can hold.
pub trait Num: Copy { fn get(self) -> f64; fn of(v: f64) -> Self; const WHOLE: bool; }
macro_rules! num { ($($t:ty: $w:expr),*) => { $(impl Num for $t {
    fn get(self) -> f64 { self as f64 }
    fn of(v: f64) -> $t { if $w { v.round() as $t } else { v as $t } }
    const WHOLE: bool = $w;
})* } }
num!(f32: false, f64: false, u8: true, u16: true, u32: true, i32: true, i64: true, u64: true, usize: true);

type Shown<'a> = Option<&'a dyn Fn(f64) -> String>;
/// A slider from start to end. Double click: back to the default.
pub struct Slider<'a, T: Num> { v: &'a mut T, from: f64, to: f64, step: f64, ticks: u32, default: Option<f64>, show: Shown<'a>, w: Option<f32>, bubble: bool, from_zero: bool }
impl<'a, T: Num> Slider<'a, T> {
    pub fn new(v: &'a mut T, range: RangeInclusive<T>) -> Slider<'a, T> {
        Slider { v, from: range.start().get(), to: range.end().get(), step: if T::WHOLE { 1.0 } else { 0.0 }, ticks: 0, default: None, show: None, w: None, bubble: true, from_zero: false }
    }
    pub fn step(mut self, s: f64) -> Self { self.step = s; self }
    /// So many marks under it, the ends among them.
    pub fn ticks(mut self, n: u32) -> Self { self.ticks = n; self }
    pub fn default(mut self, v: T) -> Self { self.default = Some(v.get()); self }
    /// The words of the bubble over the handle.
    pub fn show_as(mut self, f: &'a dyn Fn(f64) -> String) -> Self { self.show = Some(f); self }
    pub fn no_bubble(mut self) -> Self { self.bubble = false; self }
    /// The filled part starts at zero, not at the start (a -100 to 100 slider).
    pub fn from_zero(mut self) -> Self { self.from_zero = true; self }
    pub fn width(mut self, px: f32) -> Self { self.w = Some(px); self }
    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response {
        let id = ui.id();
        let sense = Sense::CLICK | Sense::DRAG | Sense::FOCUS;
        let mut r = ui.respond(id, sense);
        let (from, to) = (self.from, self.to);
        let span = (to - from).max(f64::MIN_POSITIVE);
        let snap = |v: f64| { let v = if self.step > 0.0 { from + ((v - from) / self.step).round() * self.step } else { v }; v.clamp(from.min(to), to.max(from)) };
        let before = self.v.get();
        let mut v = before;
        const HALF: f32 = 9.0;
        let rtl = ui.rtl;
        if (r.pressed || r.down || r.drag_ended) && r.rect.w > 2.0 * HALF {
            let x = (r.pointer.x - r.rect.x - HALF) / (r.rect.w - 2.0 * HALF);
            v = snap(from + span * (if rtl { 1.0 - x } else { x }).clamp(0.0, 1.0) as f64);
        }
        if r.double_clicked && let Some(d) = self.default { v = d; }
        if r.focused {
            let big = if self.step > 0.0 { self.step } else { span / 100.0 };
            let (l, rt) = (ui.take_key(vk::LEFT, Mods::NONE), ui.take_key(vk::RIGHT, Mods::NONE));
            let (on, back) = if rtl { (l, rt) } else { (rt, l) };
            if on || ui.take_key(vk::UP, Mods::NONE) { v = snap(v + big); }
            if back || ui.take_key(vk::DOWN, Mods::NONE) { v = snap(v - big); }
            if ui.take_key(vk::PRIOR, Mods::NONE) { v = snap(v + span / 10.0); }
            if ui.take_key(vk::NEXT, Mods::NONE) { v = snap(v - span / 10.0); }
            if ui.take_key(vk::HOME, Mods::NONE) { v = from; }
            if ui.take_key(vk::END, Mods::NONE) { v = to; }
        }
        if v != before { *self.v = T::of(v); r.changed = self.v.get() != before; }
        let (h, held) = (ui.fade(id.with("h"), r.hovered || r.down), ui.fade(id.with("held"), r.down));
        let k = ((self.v.get() - from) / span).clamp(0.0, 1.0) as f32;
        let t = &ui.theme;
        let (track, fill, tick) = (t.stroke_strong.mix(t.control_stroke, h * 0.4), t.accent_text.mix(t.accent_hover, held), t.stroke_strong);
        let (paper, words, edge) = (t.flyout, t.text, t.flyout_stroke);
        let label = (self.bubble && (held > 0.0 || r.down)).then(|| match self.show { Some(f) => f(self.v.get()), None => if T::WHOLE { format!("{}", self.v.get()) } else { format!("{:.2}", self.v.get()) } });
        let l = lay().h(if self.ticks > 1 { 30.0 } else { 26.0 }).radius(8.0);
        let l = match self.w { Some(w) => l.w(w), None => l.wide().min_w(80.0) };
        ui.canvas_id(id, l, sense, |p, _| {
            let s = p.size();
            let (y, long) = (13.0, s.x - 2.0 * HALF);
            let at = |k: f32| HALF + long * k;
            let line = p.flip(rect(HALF, y - 2.0, long, 4.0));
            p.fill(line, 2.0, track);
            let zero = if self.from_zero { ((0.0 - from) / span).clamp(0.0, 1.0) as f32 } else { 0.0 };
            let (a, b) = (at(zero.min(k)), at(zero.max(k)));
            let done = p.flip(rect(a, y - 2.0, b - a, 4.0));
            p.fill(done, 2.0, fill);
            for i in 0..self.ticks { let x = p.flip_x(at(i as f32 / (self.ticks - 1).max(1) as f32)); p.fill(rect(x - 0.75, 23.0, 1.5, 4.0), 0.75, tick); }
            let c = vec2(p.flip_x(at(k)), y);
            if held > 0.0 { p.circle(c, 9.0 + 4.0 * held, fill.fade(0.22 * held)); }
            p.circle(c, 7.0 + h, fill);
            if let Some(words_) = &label {
                let t = Text::new(words_.as_str()).size(12.0).semi().color(words.fade(held));
                let w = (p.measure(t.clone()).x + 16.0).max(34.0);
                let b = Rect::around(vec2(c.x.clamp(w / 2.0 - 6.0, s.x - w / 2.0 + 6.0), y - 27.0 + 4.0 * (1.0 - held)), w, 24.0);
                p.shadow(b, 12.0, 8.0, 0.35 * held);
                p.fill(b, 12.0, paper.fade(held));
                p.stroke(b, 12.0, 1.0, edge.fade(held));
                p.text(b, t.center());
            }
        });
        ui.name(id, "", Role::Slider);
        r
    }
}

/// A number in a small box: drag it sideways, turn the arrow keys, or click and type.
pub struct NumberField<'a, T: Num> { v: &'a mut T, from: f64, to: f64, step: f64, decimals: usize, unit: &'a str, w: f32, default: Option<f64>, label: &'a str }
impl<'a, T: Num> NumberField<'a, T> {
    pub fn new(v: &'a mut T, range: RangeInclusive<T>) -> Self {
        NumberField { v, from: range.start().get(), to: range.end().get(), step: 1.0, decimals: 0, unit: "", w: 84.0, default: None, label: "" }
    }
    /// What an arrow key or a DIP of dragging adds.
    pub fn step(mut self, s: f64) -> Self { self.step = s; self }
    pub fn decimals(mut self, n: usize) -> Self { self.decimals = n; self }
    /// Shown after the number ("px", "%", "°").
    pub fn unit(mut self, u: &'a str) -> Self { self.unit = u; self }
    /// A quiet letter before the number ("X").
    pub fn label(mut self, l: &'a str) -> Self { self.label = l; self }
    pub fn width(mut self, px: f32) -> Self { self.w = px; self }
    pub fn default(mut self, v: T) -> Self { self.default = Some(v.get()); self }
    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response {
        let id = ui.id();
        let edit = id.with("edit");
        #[derive(Default)]
        struct State { typing: Option<String>, carry: f64 }
        let mut s: State = ui.take(id);
        let hold = |v: f64| { let p = 10f64.powi(self.decimals as i32); (v.clamp(self.from, self.to) * p).round() / p };
        let before = self.v.get();
        let mut v = before;
        let l = lay().size(self.w, 32.0).radius(10.0);
        let r = if let Some(mut words) = s.typing.take() {
            let mut r = crate::TextField::new(&mut words).number().width(self.w).height(32.0).show_id(ui, edit);
            let over = r.entered || !r.focused;
            // The first frame has not given it the keyboard yet.
            if over && s.carry == 0.0 {
                // An Arabic keyboard's digits and marks count too.
                let plain: String = words.chars().filter_map(|c| match c { '٠'..='٩' => char::from_digit(c as u32 - 0x660, 10), '٫' | ',' => Some('.'), '−' => Some('-'), _ if c.is_ascii_digit() || matches!(c, '.' | '-') => Some(c), _ => None }).collect();
                if let Ok(n) = plain.parse::<f64>() { v = hold(n); }
                if r.entered { ui.unfocus(); }
            } else { s.carry = 0.0; s.typing = Some(words); }
            r.id = id;
            r.changed = false;
            r
        } else {
            let sense = Sense::CLICK | Sense::DRAG | Sense::FOCUS;
            let r = ui.respond(id, sense);
            if r.dragged || r.drag_ended {
                // Always rightwards for more, as the numbers themselves run.
                s.carry += r.delta.x as f64 * self.step * if ui.mods().shift { 0.1 } else { 1.0 };
                let to = hold(v + s.carry);
                if to != v { s.carry -= to - v; v = to; }
                if r.drag_ended { s.carry = 0.0; }
            }
            if r.focused {
                let big = if ui.mods().shift { 10.0 } else { 1.0 } * self.step;
                for m in [Mods::NONE, Mods::SHIFT] {
                    if ui.take_key(vk::UP, m) { v = hold(v + big); }
                    if ui.take_key(vk::DOWN, m) { v = hold(v - big); }
                }
            }
            if r.double_clicked && let Some(d) = self.default { v = d; } else if r.clicked {
                s.typing = Some(format!("{:.*}", self.decimals, v));
                s.carry = 1.0;
                ui.focus(edit);
                let all = s.typing.as_ref().map_or(0, |t| t.len());
                super::field::select(ui, edit, 0, all);
            }
            let h = ui.fade(id.with("h"), r.hovered || r.down);
            let t = &ui.theme;
            let (bg, line) = (t.number_field.mix(t.field_hover, h), t.stroke.mix(t.control_stroke, h));
            let words = format!("{:.*}{}", self.decimals, v, self.unit);
            ui.canvas_id(id, l.bg(bg).stroke(line, 1.0), sense, |p, _| {
                let b = p.rect().shrink_xy(9.0, 0.0);
                if self.label.is_empty() { p.text(b, Text::new(words).center().ltr()); } else {
                    let q = p.flip(rect(9.0, 0.0, 20.0, b.h));
                    p.text(q, Text::new(self.label).size(12.0).muted());
                    p.text(b, Text::new(words).align(crate::TextAlign::End).ltr());
                }
            });
            if let Some(n) = ui.tree.nodes.last_mut() { n.cursor = Some(Cursor::SizeX); n.role = Role::Field; }
            r
        };
        ui.keep(id, s);
        let mut r = r;
        if v != before { *self.v = T::of(v); r.changed = true; }
        r
    }
}
