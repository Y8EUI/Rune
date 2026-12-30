//! `Painter`: drawing inside one box, for what the widgets do not have. It writes the drawing down; Direct2D does it
//! after the layout. `0,0` is the box's left top corner whatever the language: ask `rtl` and `flip` to mirror.
use crate::geom::*;
use crate::gpu::{Op, Raw, Stroke, Texture};
use crate::image::Image;
use crate::text::{Laid, Text, TextAlign};
use crate::theme::Theme;
use crate::ui::Ui;
use std::rc::Rc;
use windows::Win32::Graphics::Direct2D::ID2D1PathGeometry1;
use windows_numerics::{Matrix3x2, Vector2};

/// An outline made once and drawn many times (keep it in your page or in `ui.state`).
#[derive(Clone)]
pub struct Path(ID2D1PathGeometry1);

pub struct Painter<'a> { ui: &'a mut Ui, size: Vec2 }
impl<'a> Painter<'a> {
    pub(crate) fn new(ui: &'a mut Ui, size: Vec2) -> Painter<'a> { Painter { ui, size } }
    pub fn size(&self) -> Vec2 { self.size }
    pub fn rect(&self) -> Rect { Rect::of_size(self.size) }
    pub fn theme(&self) -> &Theme { &self.ui.theme }
    pub fn rtl(&self) -> bool { self.ui.rtl }
    /// Pixels in a DIP; `1.0 / scale` is a hairline.
    pub fn scale(&self) -> f32 { self.ui.scale }
    /// A place given from the start edge, as it stands in this language.
    pub fn flip(&self, r: Rect) -> Rect { if self.ui.rtl { rect(self.size.x - r.right(), r.y, r.w, r.h) } else { r } }
    pub fn flip_x(&self, x: f32) -> f32 { if self.ui.rtl { self.size.x - x } else { x } }

    pub fn fill(&mut self, r: Rect, radius: f32, fill: impl Into<Fill>) { self.ui.push(Op::Rect { r, rad: radius, fill: fill.into() }); }
    /// Inside the rectangle's edge.
    pub fn stroke(&mut self, r: Rect, radius: f32, width: f32, c: Color) { self.ui.push(Op::Border { r, rad: radius, w: width, c }); }
    pub fn circle(&mut self, center: Vec2, radius: f32, fill: impl Into<Fill>) { self.ui.push(Op::Ellipse { r: Rect::around(center, radius * 2.0, radius * 2.0), fill: fill.into(), w: Stroke::Fill }); }
    pub fn ring(&mut self, center: Vec2, radius: f32, width: f32, c: Color) { self.ui.push(Op::Ellipse { r: Rect::around(center, radius * 2.0, radius * 2.0), fill: c.into(), w: Stroke::Line(width) }); }
    /// Round ends.
    pub fn line(&mut self, a: Vec2, b: Vec2, width: f32, c: Color) { self.ui.push(Op::Line { a, b, w: width, c }); }
    /// Part of a circle, from the top clockwise, in turns (0..1).
    pub fn arc(&mut self, center: Vec2, radius: f32, from: f32, turns: f32, width: f32, c: Color) {
        if turns.abs() < 0.001 { return; }
        let turns = turns.clamp(-0.9999, 0.9999);
        let at = |t: f32| { let (s, k) = (t * std::f32::consts::TAU).sin_cos(); (center.x + radius * s, center.y - radius * k) };
        let sweep = (turns > 0.0) as u8;
        // In short pieces: a long one comes out uneven where the stroke is worked out roughly (Wine).
        let parts = (turns.abs() * 12.0).ceil() as u32;
        let (x, y) = at(from);
        let mut d = format!("M{x},{y}");
        for n in 1..=parts { let (x, y) = at(from + turns * n as f32 / parts as f32); d.push_str(&format!(" A{radius},{radius} 0 0 {sweep} {x},{y}")); }
        if let Some(p) = self.svg(&d) { self.path_stroke(&p, Vec2::ZERO, 1.0, width, c); }
    }
    /// The mark: a ring of light (`radius` to the middle of its line) with the sun showing at its upper right.
    pub fn sun(&mut self, c: Vec2, radius: f32) {
        self.light(c, radius, radius * 0.32);
        self.flare(crate::vec2(c.x + radius * 0.707, c.y - radius * 0.707), radius * 0.62);
    }
    /// Its ring alone.
    pub fn light(&mut self, c: Vec2, radius: f32, width: f32) {
        const LIGHT: [(f32, Color); 3] = [(0.1, Color::rgb(0xFFB045)), (0.55, Color::rgb(0xFFE2B4)), (1.0, Color::rgb(0xF6B27C))];
        self.band(c, radius - width / 2.0, radius + width / 2.0, Fill::Stops { from: crate::vec2(1.0, 0.0), to: crate::vec2(0.1, 1.0), stops: &LIGHT });
    }
    /// A circle as path data, in short pieces (a long one comes out uneven where it is worked out roughly, as Wine does).
    pub fn round(c: Vec2, r: f32, clockwise: bool) -> String {
        let at = |n: u32| { let (s, k) = (n as f32 / 12.0 * std::f32::consts::TAU).sin_cos(); (c.x + r * k, if clockwise { c.y + r * s } else { c.y - r * s }) };
        let mut d = format!("M{},{}", c.x + r, c.y);
        for n in 1..=12 { let (x, y) = at(n); d.push_str(&format!("A{r},{r} 0 0 {} {x},{y}", clockwise as u8)); }
        d + "Z"
    }
    /// What lies between two circles.
    pub fn band(&mut self, c: Vec2, inner: f32, outer: f32, fill: impl Into<Fill>) {
        let d = Painter::round(Vec2::ZERO, outer, true) + &Painter::round(Vec2::ZERO, inner, false);
        if let Some(g) = self.svg(&d) { self.path(&g, c, 1.0, fill); }
    }
    /// A point of light with its glow, `radius` wide.
    pub fn flare(&mut self, at: Vec2, radius: f32) {
        self.circle(at, radius, Fill::Radial { center: crate::vec2(0.5, 0.5), radius: 0.5, a: Color::rgb(0xFFF1D6), b: Color(0x00FFB45C) });
        self.circle(at, radius * 0.34, Color::WHITE);
    }
    pub fn shadow(&mut self, r: Rect, radius: f32, blur: f32, opacity: f32) { self.ui.push(Op::Shadow { r, rad: radius, blur, a: opacity }); }

    /// SVG path data as an outline (its numbers are DIPs when drawn at `zoom` 1).
    pub fn svg(&mut self, d: &str) -> Option<Path> { crate::icons::geometry(&self.ui.f, &crate::svg::parse(d), true).ok().map(Path) }
    /// Straight lines through the points; `closed` for a shape to fill.
    pub fn polygon(&mut self, points: &[Vec2], closed: bool) -> Option<Path> {
        use crate::svg::Seg;
        let mut s: Vec<Seg> = points.iter().enumerate().map(|(i, &p)| if i == 0 { Seg::Move(p) } else { Seg::Line(p) }).collect();
        if closed { s.push(Seg::Close); }
        crate::icons::geometry(&self.ui.f, &s, closed).ok().map(Path)
    }
    pub fn path(&mut self, p: &Path, at: Vec2, zoom: f32, fill: impl Into<Fill>) { self.ui.push(Op::Path { g: p.0.clone(), xf: zoomed(at, zoom), fill: fill.into(), w: Stroke::Fill }); }
    pub fn path_stroke(&mut self, p: &Path, at: Vec2, zoom: f32, width: f32, c: Color) { self.ui.push(Op::Path { g: p.0.clone(), xf: zoomed(at, zoom), fill: c.into(), w: Stroke::Line(width / zoom) }); }

    /// One of `icons::names()`, filling the biggest square in `r`. One that points turns round in a right-to-left layout.
    pub fn icon(&mut self, name: &str, r: Rect, c: Color) { self.icon_as(name, r, c, false) }
    /// `duo`: with its 20 % layer underneath.
    pub fn icon_as(&mut self, name: &str, r: Rect, c: Color, duo: bool) {
        let Some(g) = self.ui.glyph(name) else { return };
        let r = r.fit(1.0, false);
        let k = r.w / 256.0;
        let mut m = Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: r.x, m32: r.y };
        if self.ui.rtl && crate::icons::points(name) { m = Matrix3x2 { m11: -k, m31: r.right(), ..m }; }
        if g.turn != 0.0 { m = Matrix3x2::rotation_around(g.turn, Vector2 { x: 128.0, y: 128.0 }) * m; }
        if duo && let Some(b) = g.back { self.ui.push(Op::Path { g: b, xf: m, fill: c.fade(0.2).into(), w: Stroke::Fill }); }
        self.ui.push(Op::Path { g: g.shape, xf: m, fill: c.into(), w: if g.lines { Stroke::Round(16.0) } else { Stroke::Fill } });
    }

    fn colour(&self, t: &Text) -> Color { t.color.unwrap_or(if t.muted { self.ui.theme.text2 } else { self.ui.theme.text }) }
    /// Words in a box: at its start (or as they are aligned), centred in its height, cut with "…" when they do not fit.
    /// Gives the box they take.
    pub fn text<'t>(&mut self, r: Rect, t: impl Into<Text<'t>>) -> Rect {
        let t = t.into();
        let c = self.colour(&t);
        let rtl = self.ui.rtl;
        let one = self.ui.fonts.lay(&t, f32::INFINITY, rtl);
        let fits = one.size.x <= r.w + 0.5 && !t.s.contains('\n');
        let l = if fits { one } else { self.ui.fonts.lay(&t, r.w, rtl) };
        let y = r.y + (r.h - l.size.y) / 2.0;
        let x = if fits { match t.align { TextAlign::Center => r.x + (r.w - l.size.x) / 2.0, TextAlign::Start if rtl => r.right() - l.size.x, TextAlign::End if !rtl => r.right() - l.size.x, _ => r.x } } else { r.x };
        let k = self.ui.scale;
        let at = vec2((x * k).round() / k, (y * k).round() / k);
        let took = rect(at.x, at.y, if fits { l.size.x } else { r.w }, l.size.y);
        self.ui.push(Op::Text { l, at, c });
        took
    }
    /// How big words are on one line.
    pub fn measure<'t>(&mut self, t: impl Into<Text<'t>>) -> Vec2 { self.ui.measure(t) }
    pub(crate) fn laid(&mut self, l: Rc<Laid>, at: Vec2, c: Color) { self.ui.push(Op::Text { l, at, c }); }

    /// The whole picture into `r` (use `Rect::fit` to keep its shape, `covered` to fill).
    pub fn image(&mut self, i: &Image, r: Rect, radius: f32, opacity: f32) { self.ui.push(Op::Image { i: i.clone(), src: None, dst: r, rad: radius, a: opacity, blur: 0.0 }); }
    /// The picture's middle, filling `r`.
    pub fn covered(&mut self, i: &Image, r: Rect, radius: f32, opacity: f32) {
        self.ui.push(Op::Image { i: i.clone(), src: Some(Rect::of_size(i.size()).fit(r.w / r.h.max(1.0), false)), dst: r, rad: radius, a: opacity, blur: 0.0 });
    }
    /// A part of the picture (`src` in its pixels) into `r`.
    pub fn image_part(&mut self, i: &Image, src: Rect, r: Rect, radius: f32, opacity: f32) { self.ui.push(Op::Image { i: i.clone(), src: Some(src), dst: r, rad: radius, a: opacity, blur: 0.0 }); }
    /// Filling `r`, out of focus: a background under words (lay a veil over it).
    pub fn blurred(&mut self, i: &Image, r: Rect, radius: f32, blur: f32) {
        self.ui.push(Op::Image { i: i.clone(), src: Some(Rect::of_size(i.size()).fit(r.w / r.h.max(1.0), false)), dst: r, rad: radius, a: 1.0, blur });
    }
    /// A texture of the window's device (`ui.d3d()`): BGRA, NV12 or P010; `src` in its pixels. Not copied through memory.
    pub fn video(&mut self, t: &Texture, src: Option<Rect>, r: Rect, radius: f32) { self.ui.push(Op::Video { t: t.clone(), src, dst: r, rad: radius, a: 1.0 }); }
    /// Direct2D or Direct3D of your own, at this place in the drawing.
    pub fn raw(&mut self, r: Rect, f: impl Fn(&Raw) + 'static) { self.ui.push(Op::Raw(Rc::new(f), r)); }

    /// What `f` draws is always the same for one `id` and size: drawn once, then kept as a picture while it shows. One at a time.
    pub fn kept(&mut self, id: u64, r: Rect, f: impl FnOnce(&mut Painter)) {
        let from = self.ui.tree.ops.len();
        f(self);
        let ops = Rc::new(self.ui.tree.ops.split_off(from));
        self.ui.push(Op::Kept { id, r, ops });
    }

    /// Nothing `f` draws shows outside `r`.
    pub fn clip<R>(&mut self, r: Rect, radius: f32, f: impl FnOnce(&mut Painter) -> R) -> R { self.within(Op::Clip { r, rad: radius }, f) }
    pub fn fade<R>(&mut self, opacity: f32, f: impl FnOnce(&mut Painter) -> R) -> R { self.within(Op::Fade(opacity), f) }
    /// Degrees, clockwise.
    pub fn turn<R>(&mut self, degrees: f32, around: Vec2, f: impl FnOnce(&mut Painter) -> R) -> R { self.within(Op::Turn(Matrix3x2::rotation_around(degrees, Vector2 { x: around.x, y: around.y })), f) }
    pub fn zoom<R>(&mut self, k: f32, around: Vec2, f: impl FnOnce(&mut Painter) -> R) -> R { self.within(Op::Turn(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: around.x * (1.0 - k), m32: around.y * (1.0 - k) }), f) }
    pub fn moved<R>(&mut self, by: Vec2, f: impl FnOnce(&mut Painter) -> R) -> R { self.within(Op::Turn(Matrix3x2::translation(by.x, by.y)), f) }
    fn within<R>(&mut self, op: Op, f: impl FnOnce(&mut Painter) -> R) -> R { self.ui.push(op); let r = f(self); self.ui.push(Op::Pop); r }

    pub fn anim(&mut self, id: crate::layout::Id, to: f32, ms: f32) -> f32 { self.ui.anim(id, to, ms) }
}
fn zoomed(at: Vec2, k: f32) -> Matrix3x2 { Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: at.x, m32: at.y } }

/// Draws a laid out frame.
pub(crate) fn draw(ui: &mut Ui, g: &mut crate::gpu::Gfx) {
    let layers: Vec<u32> = ui.prev.layers.iter().map(|l| l.0).collect();
    for i in layers { node(ui, g, i); }
    g.origin(Vec2::ZERO);
}
fn node(ui: &Ui, g: &mut crate::gpu::Gfx, i: u32) {
    let n = &ui.prev.nodes[i as usize];
    let l = &n.lay;
    // Shadows and rings reach a little outside.
    if n.rect.grow(32.0).intersect(n.clip).is_empty() || l.fade <= 0.0 { return; }
    let mut pops = 0;
    if l.fade < 1.0 { g.push_fade(l.fade); pops += 1; }
    if l.zoom != 1.0 {
        let c = n.rect.center();
        let k = l.zoom;
        g.push_turn(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: c.x * (1.0 - k), m32: c.y * (1.0 - k) });
        pops += 1;
    }
    g.origin(Vec2::ZERO);
    let light = if ui.theme.light { 0.55 } else { 1.0 };
    if l.shadow > 0.0 { g.op(&Op::Shadow { r: n.rect.offset(vec2(0.0, l.shadow * 0.25)), rad: l.radius, blur: l.shadow, a: 0.42 * light }); }
    if let Some(f) = &l.bg { g.rect(n.rect, l.radius, f); }
    if let Some((c, w)) = l.stroke { g.border(n.rect, l.radius, w, c); }
    let cut = l.clip || n.scroll.is_some();
    if cut { g.push_clip(n.rect, if l.clip { l.radius } else { 0.0 }); }
    if g.hidden() { g.pop(); for _ in 0..pops { g.pop(); } return; }
    if !n.ops.is_empty() {
        g.origin(n.rect.pos());
        for op in &ui.prev.ops[n.ops.start as usize..n.ops.end as usize] { g.op(op); }
        g.origin(Vec2::ZERO);
    }
    if let Some(t) = &n.text { words(ui, g, n, &t.0, t.1); }
    for k in ui.prev.kids(i) { node(ui, g, k); }
    if cut { g.origin(Vec2::ZERO); g.pop(); }
    if ui.focus_shown && ui.focus == Some(n.id) && n.sense.has(crate::layout::Sense::FOCUS) && !n.sense.has(crate::layout::Sense::TEXT) {
        g.origin(Vec2::ZERO);
        g.border(n.rect.grow(3.0), if l.radius > 0.0 { l.radius + 3.0 } else { 6.0 }, 1.5, ui.theme.focus_ring);
    }
    for _ in 0..pops { g.pop(); }
}
fn words(ui: &Ui, g: &mut crate::gpu::Gfx, n: &crate::layout::Node, t: &Text, c: Color) {
    let (pad, r) = (n.lay.pad, n.rect);
    let r = rect(r.x + if n.rtl { pad[2] } else { pad[0] }, r.y + pad[1], r.w - pad[0] - pad[2], r.h - pad[1] - pad[3]);
    let Some(l) = n.laid.clone() else { return };
    let fits = l.one;
    let x = if fits { match t.align { TextAlign::Center => r.x + (r.w - l.size.x) / 2.0, TextAlign::Start if n.rtl => r.right() - l.size.x, TextAlign::End if !n.rtl => r.right() - l.size.x, _ => r.x } } else { r.x };
    let k = ui.scale;
    let at = vec2((x * k).round() / k, ((r.y + (r.h - l.size.y) / 2.0) * k).round() / k);
    g.op(&Op::Text { l, at, c });
}
