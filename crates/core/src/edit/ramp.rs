//! A part whose speed eases from the part before it and to the part after it.
use super::*;

/// Positions are seconds into the part: `x` of the source, `t` of the edit. The speed is a straight line in edit time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ramp { pub before: f64, pub speed: f64, pub after: f64, pub rise: f64, pub fall: f64, pub length: f64 }

impl Ramp {
    /// How long a ramp takes in the edit, at most.
    pub const SECONDS: f64 = 0.5;

    /// `part`'s ramp between the parts beside it. It eases only across a plain cut, to a forward part at another speed; at a
    /// cut between two marked parts only the later one eases, so the speed never jumps.
    pub fn of(part: &Part, before: Option<&Part>, after: Option<&Part>) -> Option<Ramp> {
        let forward = |k: &Part| k.hold == 0. && !k.reversed;
        if !part.ramp || !forward(part) { return None; }
        let v = part.speed;
        let before = before.filter(|b| forward(b) && b.transition == Transition::None && (b.speed - v).abs() > 1e-9);
        let after = after.filter(|a| forward(a) && part.transition == Transition::None && (a.speed - v).abs() > 1e-9 && !a.ramp);
        if before.is_none() && after.is_none() { return None; }
        let (a, b) = (before.map_or(v, |p| p.speed), after.map_or(v, |p| p.speed));
        let longest = Self::SECONDS.min(0.4 * part.length() / v);
        let (mut rise, mut fall) = (if before.is_some() { longest } else { 0. }, if after.is_some() { longest } else { 0. });
        let used = rise * (a + v) / 2. + fall * (v + b) / 2.;
        if used > 0.8 * part.length() {
            let k = 0.8 * part.length() / used;
            (rise, fall) = (rise * k, fall * k);
        }
        Some(Ramp { before: a, speed: v, after: b, rise, fall, length: part.length() })
    }
    fn rise_len(&self) -> f64 { self.rise * (self.before + self.speed) / 2. }
    fn fall_at(&self) -> f64 { self.length - self.fall * (self.speed + self.after) / 2. }
    /// How long the part plays.
    pub fn output(&self) -> f64 { self.rise + self.fall + (self.fall_at() - self.rise_len()) / self.speed }

    pub fn output_at(&self, x: f64) -> f64 {
        // k t² + a t = x: the edit seconds the speed going from a to b in r takes to cover x.
        let solve = |a: f64, b: f64, r: f64, x: f64| {
            let k = (b - a) / (2. * r);
            if k.abs() < 1e-12 { x / a } else { (-a + (a * a + 4. * k * x).max(0.).sqrt()) / (2. * k) }
        };
        let (rise, fall_at) = (self.rise_len(), self.fall_at());
        if x <= 0. { return x / if self.rise > 0. { self.before } else { self.speed }; }
        if x < rise { return solve(self.before, self.speed, self.rise, x); }
        if x <= fall_at { return self.rise + (x - rise) / self.speed; }
        if x < self.length { return self.output() - self.fall + solve(self.speed, self.after, self.fall, x - fall_at); }
        self.output() + (x - self.length) / if self.fall > 0. { self.after } else { self.speed }
    }
    pub fn source_at(&self, t: f64) -> f64 {
        if t <= 0. { return t * if self.rise > 0. { self.before } else { self.speed }; }
        if t < self.rise { return self.before * t + (self.speed - self.before) * t * t / (2. * self.rise); }
        let (end, u) = (self.output(), t - (self.output() - self.fall));
        if u <= 0. { return self.rise_len() + (t - self.rise) * self.speed; }
        if t < end { return self.fall_at() + self.speed * u + (self.after - self.speed) * u * u / (2. * self.fall); }
        self.length + (t - end) * if self.fall > 0. { self.after } else { self.speed }
    }
    /// How fast it plays at edit second `t` into it.
    pub fn rate_at(&self, t: f64) -> f64 {
        let u = t - (self.output() - self.fall);
        if t < self.rise { self.before + (self.speed - self.before) * t.max(0.) / self.rise }
        else if u > 0. && self.fall > 0. { self.speed + (self.after - self.speed) * (u / self.fall).min(1.) }
        else { self.speed }
    }
}
