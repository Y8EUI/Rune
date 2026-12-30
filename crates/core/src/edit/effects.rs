//! Effects on the clip's picture: everything that moves is a function of the source's time alone, so every run is the same.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectKind { Shake, Flash, ZoomPunch, Glitch, RgbSplit, Vignette, MotionBlur, OldFilm, Glow, Vhs }
impl EffectKind {
    pub const ALL: [EffectKind; 10] = [EffectKind::Shake, EffectKind::Flash, EffectKind::ZoomPunch, EffectKind::Glitch, EffectKind::RgbSplit,
        EffectKind::Vignette, EffectKind::MotionBlur, EffectKind::OldFilm, EffectKind::Glow, EffectKind::Vhs];
    /// It moves the area the picture shows and changes no pixel.
    pub fn moves(self) -> bool { matches!(self, EffectKind::Shake | EffectKind::ZoomPunch) }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    pub kind: EffectKind,
    /// 0..2; 1: as made.
    pub strength: f64,
    /// 0.25..4: how fast what moves in it moves.
    pub speed: f64,
}

/// One effect on one picture, what moves already worked out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// Added light, 0..1.
    Flash(f64),
    /// Red's and blue's shift to the right, shares of the width.
    Split(f64, f64),
    /// The angle whose cosine darkens the corners.
    Vignette(f64),
    /// Grain, 0..1.
    Noise(f64),
    /// A brown tint, this much of it.
    Sepia(f64),
    /// The newest picture's share of the trail.
    Trail(f64),
    /// A soft copy screened on: its sigma as a share of the height, and how much of it.
    Glow(f64, f64),
    /// Dark lines: how dark.
    Lines(f64),
}

/// A number 0..1 that looks random and is always the same for the same `n`.
fn roll(n: u32) -> f64 {
    let mut x = n.wrapping_mul(2654435761);
    x ^= x >> 15;
    x = x.wrapping_mul(2246822519);
    x ^= x >> 13;
    (x & 0xFFFFFF) as f64 / 0x1000000 as f64
}

impl Item {
    fn effect_on(&self, source: f64) -> Option<(&Effect, f64, f64, f64)> {
        let e = self.effect()?;
        let strength = lim(e.strength, 0., 2.);
        if source < self.start || source > self.end || self.end <= self.start || strength <= 0. { return None; }
        Some((e, strength, lim(e.speed, 0.25, 4.), (source - self.start) / (self.end - self.start)))
    }
    /// The area of the picture a shake or a zoom punch shows (the whole of it for the rest).
    pub fn effect_area(&self, source: f64) -> Rect {
        let Some((e, strength, speed, along)) = self.effect_on(source) else { return Rect::FULL };
        match e.kind {
            EffectKind::Shake => {
                // It comes in and goes out, so the picture does not jump at its ends.
                let edge = 0.12f64.min(self.length() / 2.);
                let reach = 0.012 * strength * lim((source - self.start).min(self.end - source) / edge, 0., 1.);
                let turn = (source - self.start) * speed * std::f64::consts::TAU;
                // Two waves each way that never line up: a hand's shake.
                let x = reach * ((7.3 * turn).sin() + 0.6 * (12.1 * turn + 1.7).sin()) / 1.6;
                let y = reach * ((8.9 * turn + 0.9).sin() + 0.6 * (13.7 * turn + 2.3).sin()) / 1.6;
                Rect::new(reach + x, reach + y, 1. - 2. * reach, 1. - 2. * reach)
            }
            EffectKind::ZoomPunch => {
                // All the way in by a fifth of its time, then smoothly back.
                let punch = if along < 0.2 { 1. - (1. - along / 0.2).powi(2) } else { 1. - smooth((along - 0.2) / 0.8) };
                let side = 1. / (1. + 0.35 * strength * punch);
                Rect::new((1. - side) / 2., (1. - side) / 2., side, side)
            }
            _ => Rect::FULL,
        }
    }
    /// What it does to the pixels, in order.
    pub fn effect_steps(&self, source: f64, out: &mut Vec<Step>) {
        let Some((e, s, speed, along)) = self.effect_on(source) else { return };
        match e.kind {
            EffectKind::Shake | EffectKind::ZoomPunch => {}
            EffectKind::Flash => out.push(Step::Flash((0.8 * s * (1. - along).powi(2)).min(1.))),
            EffectKind::RgbSplit => out.push(Step::Split(0.006 * s, -0.006 * s)),
            EffectKind::Glitch => {
                // Each jump is held for a twelfth of a second; often there is none.
                let step = ((source - self.start) * 12. * speed) as u32;
                let r = roll(step);
                if r >= 0.45 {
                    let reach = 0.03 * s * (r - 0.45) / 0.55 * if roll(step.wrapping_add(7919)) < 0.5 { -1. } else { 1. };
                    out.push(Step::Split(reach, -reach * 0.7));
                }
            }
            EffectKind::Vignette => out.push(Step::Vignette(0.35 + 0.4 * s)),
            EffectKind::MotionBlur => {
                // The weight the newest of n pictures has when each older one is a step weaker.
                let n = lim((1. + 2. * s).round(), 2., 6.);
                out.push(Step::Trail(2. / (n + 1.)));
            }
            EffectKind::OldFilm => out.extend([Step::Noise(lim((8. * s).round(), 1., 40.) / 255.), Step::Sepia((0.8 * s).min(1.)), Step::Vignette(0.5)]),
            EffectKind::Glow => out.push(Step::Glow(0.014, (0.5 * s).min(1.))),
            EffectKind::Vhs => out.extend([Step::Split(0.004 * s, -0.004 * s), Step::Noise(lim((10. * s).round(), 1., 40.) / 255.), Step::Lines((0.3 * s).min(0.6))]),
        }
    }
}
/// An old film's tint as a colour matrix (red's, green's, blue's rows), mixed in by `mix`.
pub fn sepia(mix: f64) -> [[f64; 3]; 3] {
    let brown = [[0.393, 0.769, 0.189], [0.349, 0.686, 0.168], [0.272, 0.534, 0.131]];
    std::array::from_fn(|r| std::array::from_fn(|c| if r == c { 1. - mix } else { 0. } + brown[r][c] * mix))
}
