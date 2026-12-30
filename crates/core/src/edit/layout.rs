//! How the clip's picture sits in the frame: mirrored and turned, cropped, in a 9:16 (or any) frame, zoomed.
use super::*;
use serde::{Deserialize, Serialize};

/// The picture mirrored as it is stored, then turned clockwise by 0, 90, 180 or 270 degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn { pub flip_h: bool, pub flip_v: bool, pub degrees: u16 }
impl Turn {
    /// Width and height change places.
    pub fn quarter(&self) -> bool { matches!(self.degrees, 90 | 270) }
    /// Nothing is done to the picture (half round with both flips is the picture as it was).
    pub fn is_plain(&self) -> bool { !self.quarter() && self.flip_h == (self.degrees == 180) && self.flip_v == (self.degrees == 180) }
    /// Where a point of the shown picture is in the stored one.
    pub fn stored(&self, p: Point) -> Point {
        let (x, y) = match self.degrees { 90 => (p.y, 1. - p.x), 180 => (1. - p.x, 1. - p.y), 270 => (1. - p.y, p.x), _ => (p.x, p.y) };
        Point { x: if self.flip_h { 1. - x } else { x }, y: if self.flip_v { 1. - y } else { y } }
    }
    /// Where a point of the stored picture is shown.
    pub fn shown(&self, p: Point) -> Point {
        let (x, y) = (if self.flip_h { 1. - p.x } else { p.x }, if self.flip_v { 1. - p.y } else { p.y });
        let (x, y) = match self.degrees { 90 => (1. - y, x), 180 => (1. - x, 1. - y), 270 => (y, 1. - x), _ => (x, y) };
        Point { x, y }
    }
    /// Mirrored as it is shown: under a quarter turn that is the stored picture's other flip.
    pub fn mirrored(mut self, across: bool) -> Turn {
        if across != self.quarter() { self.flip_h = !self.flip_h } else { self.flip_v = !self.flip_v }
        self
    }
    pub fn by(mut self, degrees: i32) -> Turn { self.degrees = ((self.degrees as i32 + degrees).rem_euclid(360) / 90 * 90) as u16; self }
}

/// How a clip fills a frame of another shape: a window cut out of it, the whole picture over a blurred copy, the camera on top.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FrameKind { #[default] Fill, Blur, Camera }

/// The frame an edit is written as. Everything drawn is in 0..1 of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub kind: FrameKind,
    /// Width / height: 9/16, 1, 4/5, 16/9...
    pub aspect: f64,
    /// Where the window sits across the clip (0 left, 1 right).
    #[serde(default = "half")]
    pub position: f64,
    /// The clip's camera file, `camera_offset` seconds ahead of the clip (Camera only; found again when the clip opens).
    #[serde(skip)]
    pub camera: Option<String>,
    #[serde(default)]
    pub camera_offset: f64,
}
fn half() -> f64 { 0.5 }
impl Frame {
    pub const VERTICAL: f64 = 9. / 16.;
    /// The share of the height the camera band takes, as the recorder's own 9:16 clips have it.
    pub const CAMERA: f64 = 0.35;
    pub fn new(kind: FrameKind, aspect: f64) -> Frame { Frame { kind, aspect, position: 0.5, camera: None, camera_offset: 0. } }
    pub fn vertical(kind: FrameKind) -> Frame { Frame::new(kind, Self::VERTICAL) }

    /// Where the clip's picture (its shape: `source`) is in the frame.
    pub fn picture_box(&self, source: f64) -> Rect {
        match self.kind {
            FrameKind::Blur => Rect::FULL.fit(source, self.aspect),
            FrameKind::Camera => Rect::new(0., Self::CAMERA, 1., 1. - Self::CAMERA),
            FrameKind::Fill => Rect::FULL,
        }
    }
    /// The part of the clip its box shows.
    pub fn window(&self, source: f64) -> Rect {
        if self.kind == FrameKind::Blur { return Rect::FULL; }
        let b = self.picture_box(source);
        cover(b.w / b.h * self.aspect, source, self.position)
    }
}
/// The window of a picture shaped `source` that fills a box shaped `to`, slid across by `position` (a taller picture: its middle).
pub fn cover(to: f64, source: f64, position: f64) -> Rect {
    let a = source.max(0.01);
    if to <= a { let w = to / a; Rect::new((1. - w) * lim(position, 0., 1.), 0., w, 1.) }
    else { let h = a / to; Rect::new(0., (1. - h) / 2., 1., h) }
}

/// The picture's own zoom (not the timeline's).
pub mod zoom {
    use super::*;
    /// How long a zoom takes to go in or out, as seen.
    pub const EASE_SECONDS: f64 = 0.3;
    pub const MIN: f64 = 0.1;
    pub fn ease(seconds_from_edge: f64) -> f64 { smooth(seconds_from_edge / EASE_SECONDS) }
    /// A drawn box as a zoom: the frame's shape, as wide as the wider side, about the box's middle, inside the picture.
    pub fn fit(drawn: Rect) -> Rect {
        let side = lim(drawn.w.max(drawn.h), MIN, 1.);
        about(drawn.middle(), side, side)
    }
    pub fn about(m: Point, w: f64, h: f64) -> Rect { Rect::new(lim(m.x - w / 2., 0., 1. - w), lim(m.y - h / 2., 0., 1. - h), w, h) }
}
