//! Points, rectangles and colours, in DIPs (1/96 inch).

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 { pub x: f32, pub y: f32 }
pub const fn vec2(x: f32, y: f32) -> Vec2 { Vec2 { x, y } }
impl Vec2 {
    pub const ZERO: Vec2 = vec2(0.0, 0.0);
    pub fn len(self) -> f32 { self.x.hypot(self.y) }
}
impl std::ops::Add for Vec2 { type Output = Vec2; fn add(self, o: Vec2) -> Vec2 { vec2(self.x + o.x, self.y + o.y) } }
impl std::ops::Sub for Vec2 { type Output = Vec2; fn sub(self, o: Vec2) -> Vec2 { vec2(self.x - o.x, self.y - o.y) } }
impl std::ops::Mul<f32> for Vec2 { type Output = Vec2; fn mul(self, k: f32) -> Vec2 { vec2(self.x * k, self.y * k) } }

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
pub const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
impl Rect {
    pub const ZERO: Rect = rect(0.0, 0.0, 0.0, 0.0);
    pub fn of_size(s: Vec2) -> Rect { rect(0.0, 0.0, s.x, s.y) }
    pub fn from_ends(a: Vec2, b: Vec2) -> Rect { rect(a.x.min(b.x), a.y.min(b.y), (a.x - b.x).abs(), (a.y - b.y).abs()) }
    pub fn around(c: Vec2, w: f32, h: f32) -> Rect { rect(c.x - w / 2.0, c.y - h / 2.0, w, h) }
    pub fn right(self) -> f32 { self.x + self.w }
    pub fn bottom(self) -> f32 { self.y + self.h }
    pub fn pos(self) -> Vec2 { vec2(self.x, self.y) }
    pub fn size(self) -> Vec2 { vec2(self.w, self.h) }
    pub fn center(self) -> Vec2 { vec2(self.x + self.w / 2.0, self.y + self.h / 2.0) }
    pub fn is_empty(self) -> bool { self.w <= 0.0 || self.h <= 0.0 }
    pub fn contains(self, p: Vec2) -> bool { p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom() }
    pub fn shrink(self, d: f32) -> Rect { self.shrink_xy(d, d) }
    pub fn shrink_xy(self, dx: f32, dy: f32) -> Rect { rect(self.x + dx, self.y + dy, (self.w - 2.0 * dx).max(0.0), (self.h - 2.0 * dy).max(0.0)) }
    pub fn grow(self, d: f32) -> Rect { rect(self.x - d, self.y - d, self.w + 2.0 * d, self.h + 2.0 * d) }
    pub fn offset(self, d: Vec2) -> Rect { rect(self.x + d.x, self.y + d.y, self.w, self.h) }
    pub fn intersect(self, o: Rect) -> Rect {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        rect(x, y, (self.right().min(o.right()) - x).max(0.0), (self.bottom().min(o.bottom()) - y).max(0.0))
    }
    pub fn union(self, o: Rect) -> Rect {
        if self.is_empty() { return o; }
        if o.is_empty() { return self; }
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        rect(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
    pub fn lerp(self, o: Rect, t: f32) -> Rect { let l = |a: f32, b: f32| a + (b - a) * t; rect(l(self.x, o.x), l(self.y, o.y), l(self.w, o.w), l(self.h, o.h)) }
    /// The biggest centred rectangle of this shape (w / h) inside; `cover`: the smallest that covers instead.
    pub fn fit(self, aspect: f32, cover: bool) -> Rect {
        if self.is_empty() || aspect <= 0.0 { return self; }
        let by_w = (self.w / self.h > aspect) == cover;
        let (w, h) = if by_w { (self.w, self.w / aspect) } else { (self.h * aspect, self.h) };
        Rect::around(self.center(), w, h)
    }
    pub(crate) fn near(self, o: Rect) -> bool { [self.x - o.x, self.y - o.y, self.w - o.w, self.h - o.h].iter().all(|d| d.abs() < 0.3) }
}

/// 0xAARRGGBB, straight alpha.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Color(pub u32);
impl Color {
    pub const CLEAR: Color = Color(0);
    pub const WHITE: Color = Color(0xFFFF_FFFF);
    pub const BLACK: Color = Color(0xFF00_0000);
    pub const fn rgb(rgb: u32) -> Color { Color(rgb | 0xFF00_0000) }
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Color { Color((a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32) }
    pub const fn a(self) -> u8 { (self.0 >> 24) as u8 }
    pub const fn r(self) -> u8 { (self.0 >> 16) as u8 }
    pub const fn g(self) -> u8 { (self.0 >> 8) as u8 }
    pub const fn b(self) -> u8 { self.0 as u8 }
    /// Its own alpha times `k`.
    pub fn fade(self, k: f32) -> Color { Color(self.0 & 0xFF_FFFF | ((self.a() as f32 * k.clamp(0.0, 1.0)).round() as u32) << 24) }
    pub fn opaque(self) -> Color { Color(self.0 | 0xFF00_0000) }
    /// From this colour (0) to the other (1), alpha too.
    pub fn mix(self, to: Color, t: f32) -> Color {
        if t <= 0.0 { return self; }
        if t >= 1.0 { return to; }
        // Through premultiplied colours, so a fade from clear never goes through the clear one's own shade.
        let (a0, a1) = (self.a() as f32, to.a() as f32);
        let a = a0 + (a1 - a0) * t;
        if a <= 0.0 { return Color::CLEAR; }
        let ch = |x: u8, y: u8| ((x as f32 * a0 * (1.0 - t) + y as f32 * a1 * t) / a).round() as u8;
        Color::new(ch(self.r(), to.r()), ch(self.g(), to.g()), ch(self.b(), to.b()), a.round() as u8)
    }
    /// The opaque colour it shows over `bg`.
    pub fn over(self, bg: Color) -> Color { bg.opaque().mix(self.opaque(), self.a() as f32 / 255.0) }
    /// WCAG relative luminance (alpha ignored).
    pub fn luminance(self) -> f64 { crate::theme::luminance(self.0) }
    pub fn contrast(self, o: Color) -> f64 { crate::theme::contrast(self.0, o.0) }
    pub fn is_light(self) -> bool { self.luminance() > 0.35 }
    /// "#RGB", "#RRGGBB" or "#AARRGGBB", with or without the "#".
    pub fn parse(s: &str) -> Option<Color> {
        let s = s.trim().trim_start_matches('#');
        if !s.is_ascii() { return None; }
        let v = u32::from_str_radix(s, 16).ok()?;
        match s.len() {
            3 => Some(Color::rgb((v >> 8 & 15) * 0x11_0000 | (v >> 4 & 15) * 0x1100 | (v & 15) * 0x11)),
            6 => Some(Color::rgb(v)),
            8 => Some(Color(v)),
            _ => None,
        }
    }
    /// "#F48BA4".
    pub fn hex(self) -> String { format!("#{:06X}", self.0 & 0xFF_FFFF) }
    /// Hue 0..360, saturation and value 0..1.
    pub fn hsv(self) -> (f32, f32, f32) {
        let (r, g, b) = (self.r() as f32 / 255.0, self.g() as f32 / 255.0, self.b() as f32 / 255.0);
        let (mx, mn) = (r.max(g).max(b), r.min(g).min(b));
        let d = mx - mn;
        let h = if d == 0.0 { 0.0 } else if mx == r { ((g - b) / d).rem_euclid(6.0) } else if mx == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
        (h * 60.0, if mx == 0.0 { 0.0 } else { d / mx }, mx)
    }
    pub fn from_hsv(h: f32, s: f32, v: f32) -> Color {
        let f = |n: f32| { let k = (n + h / 60.0).rem_euclid(6.0); ((v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)) * 255.0).round() as u8 };
        Color::new(f(5.0), f(3.0), f(1.0), 255)
    }
}
impl From<u32> for Color { fn from(v: u32) -> Color { Color::rgb(v) } }

/// What a shape is filled with. Gradient ends are shares of the shape's box (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Solid(Color),
    /// `hold`: how far along the first colour stays before it starts to change.
    Linear { from: Vec2, to: Vec2, a: Color, b: Color, hold: f32 },
    /// From the centre out; `radius` is a share of the box's width and height.
    Radial { center: Vec2, radius: f32, a: Color, b: Color },
    Stops { from: Vec2, to: Vec2, stops: &'static [(f32, Color)] },
}
impl Fill {
    pub fn down(a: Color, b: Color) -> Fill { Fill::Linear { from: vec2(0.0, 0.0), to: vec2(0.0, 1.0), a, b, hold: 0.0 } }
    pub fn across(a: Color, b: Color) -> Fill { Fill::Linear { from: vec2(0.0, 0.0), to: vec2(1.0, 0.0), a, b, hold: 0.0 } }
}
impl From<Color> for Fill { fn from(c: Color) -> Fill { Fill::Solid(c) } }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn colours() {
        assert_eq!(Color::parse("#f48ba4"), Some(Color(0xFFF48BA4)));
        assert_eq!(Color::parse("fff"), Some(Color::WHITE));
        assert_eq!(Color::parse("é1"), None);
        for c in [0xF48BA4u32, 0x102030, 0xFFFFFF, 0, 0x00FF80] { let (h, s, v) = Color::rgb(c).hsv(); assert_eq!(Color::from_hsv(h, s, v), Color::rgb(c)); }
        assert_eq!(Color(0x80FFFFFF).over(Color::BLACK), Color(0xFF808080));
    }
    #[test]
    fn fit_and_cover() {
        let r = rect(0.0, 0.0, 200.0, 100.0);
        assert_eq!(r.fit(1.0, false), rect(50.0, 0.0, 100.0, 100.0));
        assert_eq!(r.fit(1.0, true), rect(0.0, -50.0, 200.0, 200.0));
    }
}
