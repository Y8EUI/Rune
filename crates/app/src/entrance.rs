//! The way in: the window opens on a night sky, the ring of light is born in it with the page waiting inside, and one goes
//! through. The page itself is there and at work from the first frame; any press skips the rest.
use rune_uikit::*;

const END: f32 = 2.55;
/// From here on nothing lies over the page any more.
const THROUGH: f32 = 1.96;
const NIGHT: [(f32, Color); 3] = [(0.0, Color::rgb(0x0B131F)), (0.55, Color::rgb(0x111E2D)), (1.0, Color::rgb(0x1A2839))];

pub struct Entrance { t: f32, last: Option<f64>, still: bool }
impl Entrance {
    /// None where Windows shows no animations.
    pub fn new() -> Option<Entrance> { rune_win::animations().then_some(Entrance { t: 0.0, last: None, still: false }) }
    /// Standing at one moment, for a picture.
    #[cfg(debug_assertions)]
    pub fn at(t: f32) -> Entrance { Entrance { t, last: None, still: true } }
    /// A frame further; None when it is over. One that came late (the first ones do) does not jump.
    pub fn step(&mut self, ui: &mut Ui) -> Option<f32> {
        let now = ui.time();
        if !self.still { self.t += (now - self.last.unwrap_or(now)).clamp(0.0, 0.034) as f32; }
        self.last = Some(now);
        if self.t >= END { return None; }
        ui.repaint();
        Some(self.t)
    }
    pub fn skip(&mut self) { self.t = self.t.max(THROUGH); }
}
/// How much of something that begins at `at` and takes `long` seconds is done.
fn part(t: f32, at: f32, long: f32) -> f32 { ((t - at) / long).clamp(0.0, 1.0) }
fn out(k: f32) -> f32 { 1.0 - (1.0 - k).powi(3) }
fn both(k: f32) -> f32 { if k < 0.5 { 4.0 * k * k * k } else { 1.0 - (2.0 - 2.0 * k).powi(3) / 2.0 } }
fn mix(a: f32, b: f32, k: f32) -> f32 { a + (b - a) * k }
/// A little past its end, and back.
fn over(k: f32) -> f32 { 1.0 + 2.2 * (k - 1.0).powi(3) + 1.2 * (k - 1.0).powi(2) }

/// How far a piece of the page that comes at `at` is there: its strength, eased.
pub fn there(t: Option<f32>, at: f32) -> f32 { t.map_or(1.0, |t| out(part(t, at, 0.42))) }
/// How big the save ring is as it comes.
pub fn ring_zoom(t: Option<f32>) -> f32 { t.map_or(1.0, |t| mix(0.55, 1.0, over(part(t, 1.6, 0.45)))) }

fn hole(t: f32, size: Vec2) -> f32 {
    let unit = size.x.min(size.y) / 800.0;
    mix(118.0 * unit * over(part(t, 0.1, 0.55)), size.x.hypot(size.y) / 2.0 + 60.0, part(t, 0.95, 0.9).powi(3)).max(0.1)
}
/// The whole page's size: small inside the ring, then as it is. Its edge never shows.
pub fn page_zoom(t: Option<f32>, size: Vec2) -> f32 {
    let Some(t) = t else { return 1.0 };
    let least = hole(t, size) * 2.04 / size.x.min(size.y).max(1.0);
    mix(0.34, 1.0, out(part(t, 0.9, 1.1))).max(least).min(1.0)
}

/// What lies over the page. True: it was pressed.
pub fn show(ui: &mut Ui, t: f32) -> bool {
    if t >= THROUGH { return false; }
    let r = ui.canvas(lay().over(), Sense::CLICK, |p, _| draw(p, t));
    r.clicked || r.down
}
fn draw(p: &mut Painter, t: f32) {
    let (w, h) = (p.size().x, p.size().y);
    let c = vec2(w / 2.0, h / 2.0);
    let unit = w.min(h) / 800.0;
    let r = hole(t, p.size());
    let z = part(t, 0.95, 0.9).powi(3);
    // The page waits in the dark.
    let dark = 0.75 * (1.0 - out(part(t, 0.3, 1.0)));
    if dark > 0.0 { p.circle(c, r, Color::rgb(0x090F18).fade(dark)); }
    // The night round the ring.
    let d = format!("M0,0H{w}V{h}H0Z") + &Painter::round(c, r, false);
    if let Some(g) = p.svg(&d) { p.path(&g, Vec2::ZERO, 1.0, Fill::Stops { from: vec2(0.0, 0.0), to: vec2(0.0, 1.0), stops: &NIGHT }); }
    let mut seed = 7u32;
    let mut some = || { seed = seed.wrapping_mul(48271) % 0x7FFF_FFFF; seed as f32 / 0x7FFF_FFFF as f32 };
    for _ in 0..110 {
        let (at, s, turn) = (vec2(some() * w, some() * h) - c, 0.5 + some(), some() * 6.3);
        let at = at * (1.0 + 3.0 * z);
        if at.x.hypot(at.y) > r + 4.0 && at.x.abs() < w / 2.0 && at.y.abs() < h / 2.0 { p.circle(c + at, s, Color::rgb(0xDFE9F5).fade((0.35 + 0.35 * (t * 2.2 + turn).sin()) * (1.0 - z))); }
    }
    let tone = Color::rgb(0xFFB060);
    let gone = 1.0 - part(t, 1.7, 0.22);
    p.fade(gone, |p| {
        p.band(c, r, r * 2.2, Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: tone.fade(0.8), b: tone.fade(0.0) });
        p.light(c, r, mix(9.0, 56.0, z) * unit);
        let turn = (both(part(t, 0.1, 1.75)) - 0.125) * std::f32::consts::TAU;
        let at = c + vec2(turn.cos(), turn.sin()) * r;
        // A star's four rays, at their longest as the ring stands still.
        let ray = part(t, 0.45, 0.3) * (1.0 - part(t, 1.05, 0.4)) * 190.0 * unit;
        if ray > 1.0 {
            for (x, y) in [(ray, 1.7), (1.7, ray * 0.55)] {
                let b = Rect::around(at, x * 2.0, y * 2.0);
                p.fill(b, x.min(y), Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: Color::rgb(0xFFF6E4).fade(0.95), b: Color(0x00FFC882) });
            }
        }
        p.flare(at, mix(22.0, 96.0, z) * unit);
    });
    // The name under it, letter by letter, left behind on the way through.
    let k = 0.95 * (1.0 + 7.0 * z) * unit;
    let left = 1.0 - part(t, 1.15, 0.45);
    if left > 0.0 { p.name(vec2(c.x - NAME_WIDTH * k / 2.0, c.y + (190.0 + 1000.0 * z) * unit), k, |n| Color::rgb(0xEEF3F6).fade(out(part(t, 0.35 + n as f32 * 0.07, 0.42)) * left)); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_pages_edge_never_shows_and_all_is_there_at_the_end() {
        for size in [vec2(720.0, 520.0), vec2(1280.0, 800.0), vec2(2560.0, 1300.0)] {
            for n in 0..=255 {
                let t = n as f32 / 100.0;
                assert!(page_zoom(Some(t), size) >= 1.0 || page_zoom(Some(t), size) * size.x.min(size.y) >= 2.0 * hole(t, size), "{t}");
            }
            assert!(hole(THROUGH, size) > size.x.hypot(size.y) / 2.0 && page_zoom(Some(THROUGH), size) > 0.98);
        }
        assert_eq!((page_zoom(None, vec2(9.0, 9.0)), there(None, 1.0), ring_zoom(None)), (1.0, 1.0, 1.0));
        assert!((ring_zoom(Some(END)) - 1.0).abs() < 1e-4 && there(Some(END), 2.0) == 1.0);
    }
}
