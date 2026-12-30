//! Whether recording keeps up, and when it goes easier on a game that needs the whole card: what the user chose is what is
//! recorded, but for the time of the pressure.
use rune_core::packet::{SECOND, Ticks};
use std::collections::VecDeque;

/// Pictures that came late or not at all out of those due, over the last twenty seconds.
#[derive(Default)]
pub struct Guard { looks: VecDeque<(Ticks, u64, u64)>, since: Option<Ticks> }
impl Guard {
    /// A tenth lost: the clip stutters.
    const MUCH: f64 = 0.10;
    const WINDOW: Ticks = 20 * SECOND;
    pub fn look(&mut self, t: Ticks, lost: u64, due: u64) {
        // Another pipeline counts from zero; after a long gap (sleep) the numbers say nothing.
        if self.looks.back().is_some_and(|l| due < l.2 || t - l.0 > 15 * SECOND) { self.reset(); }
        self.looks.push_back((t, lost, due));
        while self.looks.len() > 1 && t - self.looks[1].0 >= Self::WINDOW { self.looks.pop_front(); }
        let behind = self.share().is_some_and(|s| s > Self::MUCH);
        self.since = if behind { self.since.or(Some(t)) } else { None };
    }
    /// None: too little seen.
    pub fn share(&self) -> Option<f64> {
        let (a, b) = (self.looks.front()?, self.looks.back()?);
        (b.0 - a.0 >= Self::WINDOW && b.2 > a.2).then(|| (b.1 - a.1.min(b.1)) as f64 / (b.2 - a.2) as f64)
    }
    pub fn behind_for(&self, t: Ticks, span: Ticks) -> bool { self.since.is_some_and(|s| t - s >= span) }
    pub fn reset(&mut self) { *self = Guard::default(); }
}

/// How much Rune holds back: 0 nothing; 1 the encoder takes its fastest way (the same size, rate and quality number); 2 the
/// screen is looked at for every other picture only. One look every five seconds.
#[derive(Default)]
pub struct Ease { step: u8, full: u32, calm: u32, since: Ticks, back: Option<Ticks>, wait: u32, blind: bool }
impl Ease {
    /// Percent of the card's time.
    const FULL: u32 = 88;
    const FREE: u32 = 80;
    /// Looks in a row until it goes easier, and until it goes back.
    const DOWN: u32 = 3;
    const UP: u32 = 4;
    pub fn step(&self) -> u8 { self.step }
    /// True once: the card's number is missing.
    pub fn blind(&mut self) -> bool { !std::mem::replace(&mut self.blind, true) }
    /// `lost`: the share of pictures late or lost of late (None: not known yet); `card`: how busy the card is. Some: the new step.
    pub fn look(&mut self, t: Ticks, lost: Option<f64>, card: Option<u32>) -> Option<u8> {
        let losing = lost.is_some_and(|l| l > 0.05);
        self.full = if card.is_some_and(|c| c >= Self::FULL) { self.full + 1 } else { self.full.saturating_sub(1) };
        let calm = !losing && card.is_none_or(|c| c < Self::FREE);
        self.calm = if calm { self.calm + 1 } else { 0 };
        let to = match self.step {
            0 if losing || self.full >= Self::DOWN => 1,
            1 if losing && t - self.since >= 20 * SECOND => 2,
            1 if self.calm >= self.up() => 0,
            // At half the pictures nothing is lost even on a full card: whether the step before does as well is tried now and then.
            2 if !losing && (self.calm >= self.up() || t - self.since >= (60 << self.wait.min(4)) * SECOND) => 1,
            _ => return None,
        };
        if to > self.step {
            // The pressure came back soon: the next way back takes longer.
            self.wait = if self.back.is_some_and(|b| t - b < 120 * SECOND) { self.wait + 1 } else { 0 };
        } else { self.back = Some(t); }
        (self.step, self.since, self.full, self.calm) = (to, t, 0, 0);
        Some(to)
    }
    fn up(&self) -> u32 { Self::UP << self.wait.min(4) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn goes_easier_only_under_pressure_and_back() {
        let mut e = Ease::default();
        let mut t = 0;
        let mut look = |e: &mut Ease, n: usize, lost: f64, card: u32| { for _ in 0..n { t += 5 * SECOND; e.look(t, Some(lost), Some(card)); } e.step() };
        assert_eq!(look(&mut e, 50, 0.0, 86), 0, "a busy card is no full one");
        assert_eq!(look(&mut e, 2, 0.0, 99), 0);
        assert_eq!(look(&mut e, 1, 0.0, 99), 1);
        assert_eq!(look(&mut e, 50, 0.0, 99), 1, "half the pictures only when some are lost");
        assert_eq!(look(&mut e, 5, 0.2, 99), 2);
        assert_eq!(look(&mut e, 4, 0.0, 50), 1);
        assert_eq!(look(&mut e, 4, 0.0, 50), 0);
        // The game is left.
        look(&mut e, 3, 0.0, 99);
        assert_eq!(look(&mut e, 8, 0.0, 5), 0);
        // It comes and goes: the way back takes longer each time.
        let mut ups = vec![];
        for _ in 0..3 { look(&mut e, 3, 0.0, 99); let mut n = 0; while look(&mut e, 1, 0.0, 10) > 0 { n += 1; } ups.push(n + 1); }
        assert!(ups[0] < ups[1] && ups[1] < ups[2], "{ups:?}");
        // Without a number for the card only lost pictures count.
        let mut e = Ease::default();
        for i in 1..20 { assert_eq!(e.look(i * 5 * SECOND, None, None), None); }
        assert_eq!(e.look(100 * SECOND, Some(0.3), None), Some(1));
    }
    #[test]
    fn behind_after_twenty_seconds() {
        let mut g = Guard::default();
        for i in 0..5 { g.look(i * 5 * SECOND, i as u64 * 60, i as u64 * 300); }
        assert!(g.behind_for(20 * SECOND, 0));
        for i in 5..10 { g.look(i * 5 * SECOND, 300, i as u64 * 300); }
        assert!(!g.behind_for(45 * SECOND, 0));
        g.look(60 * SECOND, 0, 10);
        assert_eq!(g.share(), None);
    }
}
