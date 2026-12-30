//! Points and boxes as shares (0..1) of the picture, and where a drawn item is at a moment.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "(f64, f64)", into = "(f64, f64)")]
pub struct Point { pub x: f64, pub y: f64 }
impl From<(f64, f64)> for Point { fn from((x, y): (f64, f64)) -> Self { Point { x, y } } }
impl From<Point> for (f64, f64) { fn from(p: Point) -> Self { (p.x, p.y) } }

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "[f64; 4]", into = "[f64; 4]")]
pub struct Rect { pub x: f64, pub y: f64, pub w: f64, pub h: f64 }
impl From<[f64; 4]> for Rect { fn from([x, y, w, h]: [f64; 4]) -> Self { Rect { x, y, w: w.max(0.), h: h.max(0.) } } }
impl From<Rect> for [f64; 4] { fn from(r: Rect) -> Self { [r.x, r.y, r.w, r.h] } }
impl Rect {
    pub const FULL: Rect = Rect { x: 0., y: 0., w: 1., h: 1. };
    pub fn new(x: f64, y: f64, w: f64, h: f64) -> Rect { Rect { x, y, w, h } }
    /// The box two opposite corners make.
    pub fn of(a: Point, b: Point) -> Rect { Rect { x: a.x.min(b.x), y: a.y.min(b.y), w: (a.x - b.x).abs(), h: (a.y - b.y).abs() } }
    pub fn right(&self) -> f64 { self.x + self.w }
    pub fn bottom(&self) -> f64 { self.y + self.h }
    pub fn middle(&self) -> Point { Point { x: self.x + self.w / 2., y: self.y + self.h / 2. } }
    pub fn grown(&self, by: f64) -> Rect { Rect { x: self.x - by, y: self.y - by, w: self.w + 2. * by, h: self.h + 2. * by } }
    pub fn holds(&self, p: Point) -> bool { p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom() }
    pub fn lerp(self, to: Rect, u: f64) -> Rect {
        let l = |a: f64, b: f64| a + (b - a) * u;
        Rect { x: l(self.x, to.x), y: l(self.y, to.y), w: l(self.w, to.w), h: l(self.h, to.h) }
    }
    /// `inner` is 0..1 of this box; the answer is 0..1 of the frame.
    pub fn within(self, inner: Rect) -> Rect {
        Rect { x: self.x + inner.x * self.w, y: self.y + inner.y * self.h, w: inner.w * self.w, h: inner.h * self.h }
    }
    pub fn meet(self, o: Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (w, h) = (self.right().min(o.right()) - x, self.bottom().min(o.bottom()) - y);
        (w > 1e-9 && h > 1e-9).then_some(Rect { x, y, w, h })
    }
    /// The biggest box of shape `aspect` (width / height in pixels) in the middle of this one, on a picture of shape `frame`.
    pub fn fit(self, aspect: f64, frame: f64) -> Rect {
        let (a, own) = (aspect.max(0.01), self.w * frame / self.h.max(1e-9));
        let (w, h) = if a > own { (self.w, self.w * frame / a) } else { (self.h * a / frame.max(1e-9), self.h) };
        Rect { x: self.x + (self.w - w) / 2., y: self.y + (self.h - h) / 2., w, h }
    }
}

/// The smallest side a box is dragged to.
pub const MIN_SIDE: f64 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner { TopLeft, TopRight, BottomLeft, BottomRight }

/// `box_` with one corner dragged to `to`, inside the picture.
pub fn resize(b: Rect, corner: Corner, to: Point) -> Rect {
    let (x, y) = (lim(to.x, 0., 1.), lim(to.y, 0., 1.));
    let (mut l, mut t, mut r, mut d) = (b.x, b.y, b.right(), b.bottom());
    if matches!(corner, Corner::TopLeft | Corner::BottomLeft) { l = x.min(r - MIN_SIDE) } else { r = x.max(l + MIN_SIDE) }
    if matches!(corner, Corner::TopLeft | Corner::TopRight) { t = y.min(d - MIN_SIDE) } else { d = y.max(t + MIN_SIDE) }
    (l, t, r, d) = (l.max(0.), t.max(0.), r.min(1.), d.min(1.));
    Rect { x: l, y: t, w: (r - l).max(MIN_SIDE), h: (d - t).max(MIN_SIDE) }
}

/// An item's pose as a matrix on pixels: `x' = m[0]x + m[1]y + m[4]`, `y' = m[2]x + m[3]y + m[5]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Matrix(pub [f64; 6]);
impl Matrix {
    /// Sized and turned about `middle` (pixels), then moved.
    pub fn pose(pose: &Pose, middle: Point, w: f64, h: f64) -> Matrix {
        let (s, c) = pose.rotation.to_radians().sin_cos();
        let (a, b) = (pose.scale * c, pose.scale * s);
        let (mx, my) = (middle.x * w, middle.y * h);
        Matrix([a, -b, b, a, mx - a * mx + b * my + pose.dx * w, my - b * mx - a * my + pose.dy * h])
    }
    pub fn on(&self, p: Point) -> Point {
        let m = &self.0;
        Point { x: m[0] * p.x + m[1] * p.y + m[4], y: m[2] * p.x + m[3] * p.y + m[5] }
    }
    pub fn inverse(&self) -> Option<Matrix> {
        let [a, b, c, d, e, f] = self.0;
        let k = a * d - b * c;
        if !k.is_finite() || k.abs() < 1e-12 { return None; }
        Some(Matrix([d / k, -b / k, -c / k, a / k, (b * f - d * e) / k, (c * e - a * f) / k]))
    }
}

impl Item {
    /// Its box before its pose; none for what is not seen.
    pub fn bounds(&self) -> Option<Rect> {
        match &self.what {
            What::Text(t) => Some(t.rect),
            What::Blur(b) => Some(b.rect),
            What::Image(i) => Some(i.rect),
            What::Video(v) => Some(v.rect),
            What::Shape(s) => Some(Rect::of(s.from, s.to)),
            What::Stroke(s) => {
                let mut all = s.strokes.iter().flatten();
                let first = *all.next()?;
                let (a, b) = all.fold((first, first), |(a, b), p| (Point { x: a.x.min(p.x), y: a.y.min(p.y) }, Point { x: b.x.max(p.x), y: b.y.max(p.y) }));
                Some(Rect::of(a, b))
            }
            What::Sound(_) | What::Effect(_) => None,
        }
    }
    /// The middle it is sized and turned about.
    pub fn middle(&self) -> Point { self.bounds().map_or(Point { x: 0.5, y: 0.5 }, |b| b.middle()) }

    /// Moved by a share of the picture, kept inside it.
    pub fn moved(&self, dx: f64, dy: f64) -> Item {
        let Some(b) = self.bounds() else { return self.clone() };
        let (dx, dy) = (lim(dx, -b.x, 1. - b.right()), lim(dy, -b.y, 1. - b.bottom()));
        self.mapped(|p| Point { x: p.x + dx, y: p.y + dy }, Rect { x: b.x + dx, y: b.y + dy, ..b })
    }
    /// Stretched to another box (a text's letters grow with its height).
    pub fn with_bounds(&self, to: Rect) -> Item {
        let Some(old) = self.bounds() else { return self.clone() };
        // Each side on its own: a level arrow has no height to scale, only a place.
        let along = |v: f64, from: f64, size: f64, at: f64, len: f64| if size > 0. { at + (v - from) / size * len } else { at + len / 2. };
        let mut item = self.mapped(|p| Point { x: along(p.x, old.x, old.w, to.x, to.w), y: along(p.y, old.y, old.h, to.y, to.h) }, to);
        if let What::Text(t) = &mut item.what && old.h > 0. { t.size *= to.h / old.h; }
        item
    }
    fn mapped(&self, point: impl Fn(Point) -> Point, rect: Rect) -> Item {
        let mut item = self.clone();
        match &mut item.what {
            What::Text(t) => t.rect = rect,
            What::Blur(b) => b.rect = rect,
            What::Image(i) => i.rect = rect,
            What::Video(v) => v.rect = rect,
            What::Shape(s) => (s.from, s.to) = (point(s.from), point(s.to)),
            What::Stroke(s) => s.strokes.iter_mut().flatten().for_each(|p| *p = point(*p)),
            What::Sound(_) | What::Effect(_) => {}
        }
        item
    }
    /// A pose value set at a source moment: a key there when the property has keys, else the item's own value.
    pub fn with_pose(&self, prop: Prop, a: f64, b: f64, source: f64) -> Item {
        if self.keys.iter().any(|k| k.prop == prop) {
            let at = lim(source - self.start, 0., self.length());
            let ease = self.key_near(prop, at).or_else(|| self.key_before(prop, at)).map_or(Ease::Smooth, |k| k.ease);
            return self.with_key(Key { at, prop, a, b, ease });
        }
        if prop == Prop::Position { return self.moved(a, b); }
        let mut item = self.clone();
        match prop {
            Prop::Scale => item.scale = lim(a, 0.05, 20.),
            Prop::Rotation => item.rotation = a,
            Prop::Opacity => item.opacity = lim(a, 0., 1.),
            Prop::Volume => match &mut item.what { What::Sound(s) => s.level = lim(a, 0., MAX_LEVEL), What::Video(v) => v.level = lim(a, 0., MAX_LEVEL), _ => {} },
            Prop::Position => {}
        }
        item
    }
    /// A point of the shown picture as the point of the item under its pose; none when it has no size.
    pub fn unposed(&self, source: f64, at: Point, frame: (f64, f64)) -> Option<Point> {
        let pose = self.pose_at(source);
        if pose.is_rest() { return Some(at); }
        let (w, h) = frame;
        let p = Matrix::pose(&pose, self.middle(), w, h).inverse()?.on(Point { x: at.x * w, y: at.y * h });
        Some(Point { x: p.x / w, y: p.y / h })
    }
}
/// An angle brought to -180..180.
pub fn turned(degrees: f64) -> f64 {
    let d = degrees % 360.;
    if d > 180. { d - 360. } else if d <= -180. { d + 360. } else { d }
}
