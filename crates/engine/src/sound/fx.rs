//! What is done to a microphone (one voice from two channels, noise suppression, a gate) and to the mix (a limiter).
use nnnoiseless::DenoiseState;

/// RNNoise's block.
pub const BLOCK: usize = DenoiseState::FRAME_SIZE;

fn energy(s: impl Iterator<Item = f32>) -> f32 { s.map(|x| x * x).sum() }

/// The voice of an interleaved pair of channels: their middle, or the one side that has it (an interface with its
/// microphone on input 1 leaves the other channel empty).
pub fn voice(stereo: &[f32], out: &mut Vec<f32>) {
    let (l, r) = (energy(stereo.iter().step_by(2).copied()), energy(stereo.iter().skip(1).step_by(2).copied()));
    out.clear();
    if l <= r * 1e-4 { out.extend(stereo.chunks_exact(2).map(|s| s[1])) }
    else if r <= l * 1e-4 { out.extend(stereo.chunks_exact(2).map(|s| s[0])) }
    else { out.extend(stereo.chunks_exact(2).map(|s| (s[0] + s[1]) * 0.5)) }
}

pub struct Mic { denoise: Option<Box<DenoiseState<'static>>>, gate: Option<Gate>, scaled: [f32; BLOCK], fresh: bool }
impl Mic {
    pub fn new(noise: bool, gate: bool) -> Option<Mic> {
        (noise || gate).then(|| Mic { denoise: noise.then(DenoiseState::new), gate: gate.then(Gate::default), scaled: [0.0; BLOCK], fresh: true })
    }
    /// Samples the sound comes out late.
    pub fn delay(&self) -> i64 { if self.denoise.is_some() { BLOCK as i64 } else { 0 } }
    pub fn run(&mut self, block: &mut [f32]) {
        if block.len() != BLOCK { return; }
        if let Some(d) = &mut self.denoise {
            for (s, b) in self.scaled.iter_mut().zip(block.iter()) { *s = b * 32768.0; }
            d.process_frame(block, &self.scaled);
            // The first block fades in from nothing: a click.
            if std::mem::take(&mut self.fresh) { block.fill(0.0); }
            for b in block.iter_mut() { *b /= 32768.0; }
        }
        if let Some(g) = &mut self.gate { g.run(block); }
    }
}

/// Opens at -26 dB, closes 200 ms after it falls under -32 dB.
#[derive(Default)]
struct Gate { level: f32, gain: f32, open: bool, held: u32 }
impl Gate {
    fn run(&mut self, block: &mut [f32]) {
        const OPEN: f32 = 0.0501;
        const CLOSE: f32 = 0.0251;
        const UP: f32 = 1.0 / (0.025 * 48_000.0);
        const DOWN: f32 = 1.0 / (0.150 * 48_000.0);
        for s in block {
            self.level = s.abs().max(self.level - self.level * (1.0 / 1200.0));
            if self.level > OPEN { self.open = true; self.held = 0; }
            else if self.level < CLOSE && self.open { self.held += 1; if self.held > 9600 { self.open = false; self.held = 0; } }
            else { self.held = 0; }
            self.gain = if self.open { (self.gain + UP).min(1.0) } else { (self.gain - DOWN).max(0.0) };
            *s *= self.gain;
        }
    }
}

/// Keeps the full mix under full scale: turned down before a peak within the block, back up in 60 ms.
pub struct Limiter { gain: f32 }
impl Default for Limiter { fn default() -> Self { Limiter { gain: 1.0 } } }
impl Limiter {
    const TOP: f32 = 0.95;
    const STEP: usize = 128;
    pub fn run(&mut self, block: &mut [f32]) {
        let peak = |s: &[f32]| s.iter().fold(0f32, |m, x| m.max(x.abs()));
        if self.gain >= 1.0 && peak(block) <= Self::TOP { return; }
        let mut chunks = block.chunks_mut(Self::STEP).peekable();
        while let Some(c) = chunks.next() {
            let need = |p: f32| if p > Self::TOP { Self::TOP / p } else { 1.0 };
            let (now, next) = (need(peak(c)), chunks.peek().map_or(1.0, |n| need(peak(n))));
            let to = now.min(next).min(self.gain + 0.022);
            let from = self.gain.min(now);
            let n = c.len() as f32;
            for (i, s) in c.iter_mut().enumerate() { *s = (*s * (from + (to - from) * i as f32 / n)).clamp(-1.0, 1.0); }
            self.gain = to;
        }
        self.gain = self.gain.min(1.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_sided_microphone() {
        let mut v = vec![];
        voice(&[0.5, 0.0, 0.25, 0.0], &mut v);
        assert_eq!(v, [0.5, 0.25]);
        voice(&[0.5, 0.1, 0.25, 0.25], &mut v);
        assert_eq!(v, [0.3, 0.25]);
    }
    #[test]
    fn the_limiter_holds_and_lets_go() {
        let mut l = Limiter::default();
        let mut loud: Vec<f32> = (0..2048).map(|i| if i < 1000 { 0.1 } else { 2.0 }).collect();
        l.run(&mut loud);
        assert!(loud.iter().all(|s| s.abs() <= 0.96), "{:?}", loud.iter().cloned().fold(0f32, f32::max));
        for _ in 0..40 { let mut q = vec![0.5; 2048]; l.run(&mut q); loud = q; }
        assert_eq!(loud[2047], 0.5);
    }
    #[test]
    fn the_gate_shuts_on_a_murmur() {
        let mut m = Mic::new(false, true).unwrap();
        let mut b = [0.01f32; BLOCK];
        m.run(&mut b);
        assert_eq!(b[BLOCK - 1], 0.0);
        for _ in 0..10 { b = [0.3; BLOCK]; m.run(&mut b); }
        assert!((b[BLOCK - 1] - 0.3).abs() < 1e-3);
    }
}
