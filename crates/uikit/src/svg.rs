//! SVG path data into plain segments (lines and cubic curves; arcs and quadratic curves become cubics).
use crate::geom::{Vec2, vec2};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg { Move(Vec2), Line(Vec2), Cubic(Vec2, Vec2, Vec2), Close }

struct Nums<'a> { b: &'a [u8], i: usize }
impl Nums<'_> {
    fn skip(&mut self) { while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b',' | b'\n' | b'\r' | b'\t') { self.i += 1; } }
    fn more(&mut self) -> bool { self.skip(); self.i < self.b.len() && matches!(self.b[self.i], b'0'..=b'9' | b'-' | b'+' | b'.') }
    fn num(&mut self) -> Option<f32> {
        if !self.more() { return None; }
        let s = self.i;
        let (mut dot, mut exp) = (false, false);
        self.i += 1;
        if self.b[s] == b'.' { dot = true; }
        while let Some(&c) = self.b.get(self.i) {
            match c {
                b'0'..=b'9' => {}
                b'.' if !dot && !exp => dot = true,
                b'e' | b'E' if !exp => exp = true,
                b'-' | b'+' if matches!(self.b[self.i - 1], b'e' | b'E') => {}
                _ => break,
            }
            self.i += 1;
        }
        std::str::from_utf8(&self.b[s..self.i]).ok()?.parse().ok()
    }
    /// An arc's flag: one digit, which may touch the next number.
    fn flag(&mut self) -> Option<bool> {
        self.skip();
        let c = *self.b.get(self.i)?;
        self.i += 1;
        match c { b'0' => Some(false), b'1' => Some(true), _ => None }
    }
}

/// What can be read of it; a broken end is left out.
pub fn parse(d: &str) -> Vec<Seg> {
    let mut out = vec![];
    let _ = read(d, &mut out);
    out
}
fn read(d: &str, out: &mut Vec<Seg>) -> Option<()> {
    let mut n = Nums { b: d.as_bytes(), i: 0 };
    let (mut p, mut start, mut ctrl) = (Vec2::ZERO, Vec2::ZERO, None::<(u8, Vec2)>);
    loop {
        n.skip();
        let mut c = *n.b.get(n.i)?;
        if !c.is_ascii_alphabetic() { return None; }
        n.i += 1;
        let mut first = true;
        while first || n.more() {
            let rel = c.is_ascii_lowercase();
            let o = if rel { p } else { Vec2::ZERO };
            let kind = c.to_ascii_uppercase();
            let mut pt = || Some(vec2(n.num()? + o.x, n.num()? + o.y));
            let mut next = None;
            match kind {
                b'Z' => { out.push(Seg::Close); p = start; }
                b'M' => { p = pt()?; start = p; out.push(Seg::Move(p)); c = if rel { b'l' } else { b'L' }; }
                b'L' => { p = pt()?; out.push(Seg::Line(p)); }
                b'H' => { p.x = n.num()? + o.x; out.push(Seg::Line(p)); }
                b'V' => { p.y = n.num()? + o.y; out.push(Seg::Line(p)); }
                b'C' | b'S' => {
                    let a = if kind == b'C' { pt()? } else { match ctrl { Some((b'C', q)) => p * 2.0 - q, _ => p } };
                    let (b, e) = (pt()?, pt()?);
                    out.push(Seg::Cubic(a, b, e));
                    next = Some((b'C', b));
                    p = e;
                }
                b'Q' | b'T' => {
                    let q = if kind == b'Q' { pt()? } else { match ctrl { Some((b'Q', q)) => p * 2.0 - q, _ => p } };
                    let e = pt()?;
                    out.push(Seg::Cubic(p + (q - p) * (2.0 / 3.0), e + (q - e) * (2.0 / 3.0), e));
                    next = Some((b'Q', q));
                    p = e;
                }
                b'A' => {
                    let (rx, ry, turn) = (n.num()?, n.num()?, n.num()?);
                    let (large, sweep) = (n.flag()?, n.flag()?);
                    let e = vec2(n.num()? + o.x, n.num()? + o.y);
                    arc(p, rx, ry, turn, large, sweep, e, out);
                    p = e;
                }
                _ => return None,
            }
            ctrl = next;
            first = false;
            if kind == b'Z' { break; }
        }
    }
}

/// The SVG standard's end-point arc, a cubic for each quarter turn.
#[allow(clippy::too_many_arguments)]
fn arc(a: Vec2, rx: f32, ry: f32, turn: f32, large: bool, sweep: bool, b: Vec2, out: &mut Vec<Seg>) {
    let (mut rx, mut ry) = (rx.abs() as f64, ry.abs() as f64);
    if a == b { return; }
    if rx == 0.0 || ry == 0.0 { out.push(Seg::Line(b)); return; }
    let (sin, cos) = (turn as f64).to_radians().sin_cos();
    let (hx, hy) = ((a.x - b.x) as f64 / 2.0, (a.y - b.y) as f64 / 2.0);
    let (x, y) = (cos * hx + sin * hy, -sin * hx + cos * hy);
    let grow = (x * x / (rx * rx) + y * y / (ry * ry)).sqrt();
    if grow > 1.0 { rx *= grow; ry *= grow; }
    let (rx2, ry2) = (rx * rx, ry * ry);
    let k = ((rx2 * ry2 - rx2 * y * y - ry2 * x * x) / (rx2 * y * y + ry2 * x * x)).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (k * rx * y / ry, -k * ry * x / rx);
    let mid = ((a.x + b.x) as f64 / 2.0, (a.y + b.y) as f64 / 2.0);
    let (ox, oy) = (cos * cx - sin * cy + mid.0, sin * cx + cos * cy + mid.1);
    let from = ((y - cy) / ry).atan2((x - cx) / rx);
    let mut by = ((-y - cy) / ry).atan2((-x - cx) / rx) - from;
    if sweep && by < 0.0 { by += std::f64::consts::TAU; }
    if !sweep && by > 0.0 { by -= std::f64::consts::TAU; }
    let steps = (by.abs() / std::f64::consts::FRAC_PI_2 - 1e-6).ceil().max(1.0) as u32;
    let step = by / steps as f64;
    let t = 4.0 / 3.0 * (step / 4.0).tan();
    let at = |ux: f64, uy: f64| vec2((ox + cos * rx * ux - sin * ry * uy) as f32, (oy + sin * rx * ux + cos * ry * uy) as f32);
    for i in 0..steps {
        let ((s0, c0), (s1, c1)) = ((from + step * i as f64).sin_cos(), (from + step * (i + 1) as f64).sin_cos());
        let end = if i + 1 == steps { b } else { at(c1, s1) };
        out.push(Seg::Cubic(at(c0 - t * s0, s0 + t * c0), at(c1 + t * s1, s1 - t * c1), end));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_compact_data() {
        let s = parse("M224,128a8,8,0,0,1-8,8H59.31l58.35,58.34a8,8,0,0,1-11.32,11.32Z");
        assert_eq!(s[0], Seg::Move(vec2(224.0, 128.0)));
        assert!(matches!(s[1], Seg::Cubic(_, _, e) if e == vec2(216.0, 136.0)));
        assert_eq!(s[2], Seg::Line(vec2(59.31, 136.0)));
        assert_eq!(*s.last().unwrap(), Seg::Close);
        // Flags run into the next number, numbers into each other.
        assert_eq!(parse("M0 0a1 1 0 011-1").len(), 2);
        assert_eq!(parse("M.5.5L-1-2")[1], Seg::Line(vec2(-1.0, -2.0)));
    }
    #[test]
    fn nonsense_stops_quietly() { for d in ["", "M", "5 5", "M1,2 L", "M0,0 A1,1 0 2 1 3,3", "Mé", "Z Z Z"] { parse(d); } }
    #[test]
    fn every_icon_parses() {
        for l in include_str!("../../../assets/icons.txt").lines() { for d in l.split('\t').skip(1) { let s = parse(d); assert!(s.len() > 1 && s.last() == Some(&Seg::Close), "{l:.20}"); } }
    }
}
