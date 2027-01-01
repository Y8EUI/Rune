//! The sun's path: round things standing on a bow, the chosen one bigger and in a ring of light.
use crate::*;

/// Where they stand, from the start edge, on a bow `wide` across whose middle is `rise` higher than its ends.
pub struct Orbit { at: Vec<f32>, step: f32, wide: f32, rise: f32, /** At rest, and chosen. */ size: (f32, f32), words: f32, pub tall: f32 }
impl Orbit {
    /// `words`: how high the names under them may be, 0 for none.
    pub fn new(wide: f32, n: usize, most: f32, rise: f32, size: (f32, f32), words: f32) -> Orbit {
        let step = ((wide - 40.0) / n.max(1) as f32).min(most);
        let at = (0..n).map(|i| wide / 2.0 + (i as f32 - (n as f32 - 1.0) / 2.0) * step).collect::<Vec<_>>();
        let mut o = Orbit { at, step, wide, rise, size, words, tall: 0.0 };
        o.tall = o.y(o.at.first().copied().unwrap_or(0.0)) + o.room() / 2.0 + words;
        o
    }
    pub fn step(&self) -> f32 { self.step }
    fn room(&self) -> f32 { self.size.1 + 12.0 }
    fn y(&self, x: f32) -> f32 { self.room() / 2.0 + self.rise * ((x - self.wide / 2.0) / (self.wide / 2.0)).powi(2) }
    pub fn show<R>(&self, ui: &mut Ui, f: impl FnOnce(&mut Ui) -> R) -> R {
        ui.stack(lay().size(self.wide, self.tall), |ui| {
            let line = ui.theme.stroke_strong.mix(ui.theme.accent_text, 0.45);
            let (w, e, top) = (self.wide, self.y(0.0), self.y(self.wide / 2.0));
            ui.canvas(lay().over(), Sense::NONE, |p, _| if let Some(path) = p.svg(&format!("M0,{e}Q{},{} {w},{e}", w / 2.0, 2.0 * top - e)) { p.path_stroke(&path, Vec2::ZERO, 1.0, 1.5, line); });
            f(ui)
        })
    }
    /// The `n`th of them; `f` draws it as big as it is told.
    pub fn one(&self, ui: &mut Ui, n: usize, name: &str, words: &str, font: f32, on: bool, f: impl FnOnce(&mut Ui, f32, f32)) -> Response {
        let (x, wide, room) = (self.at[n], self.step.min(116.0), self.room());
        let l = lay().size(wide.max(room), room + self.words).float(Align::Start, Align::Start).shift(x - wide.max(room) / 2.0, self.y(x) - room / 2.0).radius(18.0).align(Align::Center);
        let r = ui.key(("orbit", n), |ui| ui.sensed_col(l, Sense::CLICK | Sense::FOCUS | Sense::DRAG, |ui, r| {
            let k = ui.anim(r.id.with("on"), on as u8 as f32, 200.0);
            let h = ui.fade(r.id.with("h"), r.hovered);
            let (rest, lit) = self.size;
            let size = rest + (lit - rest) * k + 4.0 * h * (1.0 - k);
            let th = &ui.theme;
            let (gold, ink, quiet, shade) = (th.accent, th.accent_text, th.text2.mix(th.text, h), th.bg);
            ui.stack(lay().size(room, room), |ui| {
                ui.canvas(lay().over(), Sense::NONE, |p, _| {
                    let c = p.rect().center();
                    if k > 0.0 { p.circle(c, size * 0.95, Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: gold.fade(0.55 * k), b: gold.fade(0.0) }); }
                    // The path ends at it, not behind it.
                    p.circle(c, size / 2.0 + 3.0, shade);
                    if k > 0.0 { p.ring(c, size / 2.0 + 2.0, 2.0, gold.fade(k)); }
                });
                ui.row(lay().over().center(), |ui| f(ui, size - 5.0 * k, k));
            });
            if self.words > 0.0 { ui.text(Text::new(words).size(font).line_height(font + 3.0).medium().center().lines(2).color(quiet.mix(ink, k))); }
        }));
        ui.name(r.id, name, Role::Button);
        r
    }
}
