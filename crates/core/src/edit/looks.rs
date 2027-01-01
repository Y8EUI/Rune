//! Colours: the sliders and the looks as steps the compositor's shader runs, each value moved from neutral by the strength.
use super::*;
use serde::{Deserialize, Serialize};

/// Each -1..1; 0: as recorded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    pub brightness: f64, pub contrast: f64, pub saturation: f64, pub temperature: f64, pub tint: f64,
    pub highlights: f64, pub shadows: f64, pub sharpness: f64,
}
impl Adjust { pub fn is_plain(&self) -> bool { *self == Adjust::default() } }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Look {
    #[default] None, Dune, Dusk, Epic, Oasis, Moon, Frost, Bright, Ink, Film, Dust, Edge,
    // Those of 1.0: an edit saved with one still looks as it did; they are chosen no more.
    Vivid, Cinematic, Warm, Cool, Sharp, Mono, Teal, Retro, Golden, Night, Pop, Grain,
}
impl Look {
    pub const ALL: [Look; 12] = [Look::None, Look::Dune, Look::Dusk, Look::Epic, Look::Oasis, Look::Moon, Look::Frost, Look::Bright, Look::Ink, Look::Film, Look::Dust, Look::Edge];
}

/// One step on the picture's colours, in order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    /// Added light, contrast about the middle, saturation, on the video's own luma and colour planes.
    Eq { light: f64, contrast: f64, saturation: f64 },
    /// Red, green, blue moved in the shadows, the middle and the highlights.
    Balance([[f64; 3]; 3]),
    /// A curve through (0, a) (¼, b) (½, ½) (¾, c) (1, d).
    Curve([f64; 4]),
    /// Sharpening of the luma.
    Sharpen(f64),
    /// Grain, 0..1, new each picture.
    Noise(f64),
}

pub fn tones_of(a: &Adjust, look: Look, strength: f64) -> Vec<Tone> {
    let mut out = vec![];
    if a.brightness != 0. || a.contrast != 0. || a.saturation != 0. {
        out.push(Tone::Eq { light: a.brightness * 0.3, contrast: 1. + a.contrast * 0.5, saturation: 1. + a.saturation });
    }
    if a.temperature != 0. || a.tint != 0. {
        // Warmer: more red, less blue; a tint goes from green to magenta; black stays black.
        let t = [a.temperature * 0.25, -a.tint * 0.2, -a.temperature * 0.25];
        out.push(Tone::Balance([[0.; 3], t, t]));
    }
    if a.shadows != 0. || a.highlights != 0. { out.push(Tone::Curve([0., 0.25 + a.shadows * 0.15, 0.75 + a.highlights * 0.15, 1.])); }
    if a.sharpness != 0. { out.push(Tone::Sharpen(a.sharpness * 1.2)); }

    let k = lim(strength, 0., 1.);
    if k == 0. { return out; }
    let eq = |light: f64, contrast: f64, saturation: f64| Tone::Eq { light: light * k, contrast: 1. + (contrast - 1.) * k, saturation: 1. + (saturation - 1.) * k };
    let balance = |s: [f64; 3], m: [f64; 3], h: [f64; 3]| Tone::Balance([s, m, h].map(|b| b.map(|v| v * k)));
    const O: [f64; 3] = [0.; 3];
    match look {
        Look::None => {}
        // Sand in the sun.
        Look::Dune => out.extend([balance([0.03, 0., -0.04], [0.07, 0.03, -0.07], [0.05, 0.02, -0.05]), eq(0.01, 1.05, 1.06)]),
        // The sky after the sun: violet shadows under orange light.
        Look::Dusk => out.extend([balance([0.04, -0.03, 0.09], [0.06, 0., 0.], [0.12, 0.03, -0.12]), eq(0., 1.07, 1.14)]),
        Look::Epic => out.extend([Tone::Curve([0., 0.25 - 0.05 * k, 0.75 + 0.035 * k, 1.]), balance([-0.02, 0.01, 0.05], O, [0.04, 0.01, -0.03]), eq(0., 1.04, 0.88), Tone::Sharpen(0.25 * k)]),
        Look::Oasis => out.extend([balance([-0.06, 0.05, 0.04], [-0.02, 0.04, 0.01], [0.04, 0.02, -0.05]), eq(0., 1.04, 1.16)]),
        Look::Moon => out.extend([eq(-0.06, 1.12, 0.62), balance([-0.05, -0.01, 0.12], [-0.03, 0., 0.08], [0., 0.01, 0.03])]),
        Look::Frost => out.extend([Tone::Curve([0.03 * k, 0.25 + 0.03 * k, 0.75 + 0.03 * k, 1.]), balance([-0.02, 0.01, 0.05], [-0.04, 0.01, 0.06], O), eq(0.01, 1., 0.9)]),
        Look::Bright => out.extend([Tone::Curve([0., 0.25 + 0.03 * k, 0.75 + 0.045 * k, 1.]), eq(0., 1.06, 1.28)]),
        // Black and white, printed hard.
        Look::Ink => out.extend([eq(0., 1.3, 0.), Tone::Sharpen(0.35 * k)]),
        Look::Film => out.extend([Tone::Curve([0.09 * k, 0.25 + 0.04 * k, 0.75 - 0.02 * k, 1. - 0.05 * k]), balance([0.02, 0., 0.03], [0.03, 0.02, -0.03], O), eq(0., 1., 0.78), Tone::Noise(5. * k / 255.)]),
        Look::Dust => out.extend([Tone::Noise(20. * k / 255.), balance(O, [0.04, 0.02, -0.03], O), eq(0., 0.96, 0.86)]),
        Look::Edge => out.extend([Tone::Sharpen(1.15 * k), eq(0., 1.08, 1.)]),
        Look::Vivid => out.push(eq(0., 1.08, 1.35)),
        Look::Cinematic => out.extend([eq(0., 1.12, 0.85), balance([-0.05, 0., 0.07], O, [0.06, 0., -0.04])]),
        Look::Warm => out.push(balance([0.08, 0.02, -0.08], [0.05, 0., -0.05], O)),
        Look::Cool => out.push(balance([-0.07, 0., 0.08], [0., 0., 0.05], O)),
        Look::Sharp => out.push(Tone::Sharpen(0.9 * k)),
        Look::Mono => out.push(eq(0., 1., 0.)),
        // Shadows toward teal, highlights toward orange: the film grade.
        Look::Teal => out.extend([balance([-0.10, 0.02, 0.14], O, [0.12, 0.04, -0.14]), eq(0., 1., 1.1)]),
        // Lifted blacks, softened whites, faded warm colours.
        Look::Retro => out.extend([Tone::Curve([0.07 * k, 0.25 + 0.0325 * k, 0.75 - 0.0275 * k, 1. - 0.06 * k]), eq(0., 0.95, 0.82), balance(O, [0.05, 0., -0.05], O)]),
        Look::Golden => out.extend([balance(O, [0.10, 0.04, -0.12], [0.08, 0., -0.08]), eq(0.02, 1., 1.1)]),
        Look::Night => out.extend([eq(-0.05, 1.08, 0.9), balance([-0.06, 0., 0.14], [0., 0., 0.06], O)]),
        Look::Pop => out.extend([eq(0., 1.25, 1.5), Tone::Sharpen(0.5 * k)]),
        Look::Grain => out.push(Tone::Noise(16. * k / 255.)),
    }
    out
}

impl Tone {
    /// The spline's second derivatives at its three inner points (equal steps of a quarter).
    pub fn bends(c: &[f64; 4]) -> [f64; 3] {
        let y = [c[0], c[1], 0.5, c[2], c[3]];
        let d = |i: usize| 96. * (y[i - 1] - 2. * y[i] + y[i + 1]);
        let (d1, d2, d3) = (d(1), d(2), d(3));
        let m2 = (4. * d2 - d1 - d3) / 14.;
        [(d1 - m2) / 4., m2, (d3 - m2) / 4.]
    }
    /// The curve's height at `x`: a natural cubic spline through its points (as photo tools draw it).
    pub fn curve_at(c: &[f64; 4], x: f64) -> f64 {
        let y = [c[0], c[1], 0.5, c[2], c[3]];
        let [a, b, d] = Self::bends(c);
        let m = [0., a, b, d, 0.];
        let i = ((lim(x, 0., 1.) * 4.) as usize).min(3);
        let (h, b) = (0.25, lim(x, 0., 1.) * 4. - i as f64);
        let a = 1. - b;
        lim(a * y[i] + b * y[i + 1] + ((a * a * a - a) * m[i] + (b * b * b - b) * m[i + 1]) * h * h / 6., 0., 1.)
    }
}
