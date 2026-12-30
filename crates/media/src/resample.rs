/// How raw sound is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SampleFormat { U8, I16, I24, I32, F32, F64 }
impl SampleFormat {
    pub fn bytes(self) -> usize { match self { Self::U8 => 1, Self::I16 => 2, Self::I24 => 3, Self::I32 | Self::F32 => 4, Self::F64 => 8 } }
    fn read(self, b: &[u8]) -> f32 {
        match (self, b) {
            (Self::U8, [a, ..]) => (*a as f32 - 128.0) / 128.0,
            (Self::I16, [a, b, ..]) => i16::from_le_bytes([*a, *b]) as f32 / 32768.0,
            (Self::I24, [a, b, c, ..]) => (i32::from_le_bytes([0, *a, *b, *c]) >> 8) as f32 / 8_388_608.0,
            (Self::I32, [a, b, c, d, ..]) => i32::from_le_bytes([*a, *b, *c, *d]) as f32 / 2_147_483_648.0,
            (Self::F32, [a, b, c, d, ..]) => f32::from_le_bytes([*a, *b, *c, *d]),
            (Self::F64, b) => b.first_chunk().map_or(0.0, |b| f64::from_le_bytes(*b) as f32),
            _ => 0.0,
        }
    }
}

/// Any PCM, rate and channel count to 48 kHz stereo f32, as a stream. The filter's delay is taken out: sample 0 stays sample 0.
pub struct Resampler {
    format: SampleFormat,
    channels: usize,
    /// How much of each channel goes left and right (more than two channels).
    mix: Vec<[f32; 2]>,
    filter: Option<Filter>,
    /// One or two channels, before the filter.
    plain: Vec<f32>,
}

impl Resampler {
    pub fn new(format: SampleFormat, rate: u32, channels: u16) -> Resampler {
        let channels = channels.max(1) as usize;
        let filter = (rate != crate::RATE && rate > 0).then(|| Filter::new(rate, crate::RATE, channels.min(2)));
        Resampler { format, channels, mix: mix(channels), filter, plain: vec![] }
    }
    /// Adds `input`'s sound (whole frames) to `out`.
    pub fn push(&mut self, input: &[u8], out: &mut Vec<f32>) {
        let (format, size) = (self.format, self.format.bytes());
        self.take(input.chunks_exact(size * self.channels).map(|f| f.chunks_exact(size)), |b| format.read(b), out);
    }
    /// The same for f32 at the source's channel count.
    pub fn push_f32(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.take(input.chunks_exact(self.channels).map(|f| f.iter()), |v| *v, out);
    }
    /// Adds `frames` of silence at the source's rate (WASAPI's silent packets).
    pub fn push_silence(&mut self, frames: usize, out: &mut Vec<f32>) {
        match &mut self.filter {
            None => out.resize(out.len() + frames * 2, 0.0),
            Some(f) => { self.plain.clear(); self.plain.resize(frames * f.channels, 0.0); f.push(&self.plain, out); }
        }
    }
    /// What the filter still holds, at the end.
    pub fn flush(&mut self, out: &mut Vec<f32>) { if let Some(f) = &mut self.filter { f.flush(out); } }
    /// Forgets what came before (after a seek).
    pub fn reset(&mut self) { if let Some(f) = &mut self.filter { f.reset(); } }

    fn take<T, F: Iterator<Item = T>>(&mut self, frames: impl ExactSizeIterator<Item = F>, read: impl Fn(T) -> f32, out: &mut Vec<f32>) {
        // Not a number, or far beyond full: a broken driver's, and the filter would spread it.
        let read = |v: T| { let v = read(v); if v.abs() <= 16.0 { v } else { 0.0 } };
        let direct = self.filter.is_none();
        self.plain.clear();
        let to = if direct { &mut *out } else { &mut self.plain };
        to.reserve(frames.len() * 2);
        match self.channels {
            1 if direct => for mut f in frames { let v = f.next().map_or(0.0, &read); to.extend([v, v]); },
            1 | 2 => for f in frames { to.extend(f.map(&read)); },
            _ => for f in frames {
                let (mut l, mut r) = (0.0, 0.0);
                for (v, m) in f.zip(&self.mix) { let v = read(v); l += v * m[0]; r += v * m[1]; }
                to.extend([l, r]);
            },
        }
        if let Some(f) = &mut self.filter { f.push(&self.plain, out); }
    }
}

/// Windows's channel orders by count: the middle and the sides at 0.707, the bass left out, as loud as stereo on the whole.
fn mix(channels: usize) -> Vec<[f32; 2]> {
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let (l, r, c, none, sl, sr) = ([1.0, 0.0], [0.0, 1.0], [H, H], [0.0, 0.0], [H, 0.0], [0.0, H]);
    let mut m = match channels {
        1 | 2 => return vec![],
        3 => vec![l, r, c],
        4 => vec![l, r, sl, sr],
        5 => vec![l, r, c, sl, sr],
        6 => vec![l, r, c, none, sl, sr],
        7 => vec![l, r, c, none, c, sl, sr],
        _ => vec![l, r, c, none, sl, sr, sl, sr],
    };
    let power: f32 = m.iter().map(|m| m[0] * m[0]).sum::<f32>().sqrt();
    for v in m.iter_mut().flatten() { *v /= power; }
    m.resize(channels, none);
    m
}

/// A windowed-sinc polyphase filter: output n is the input at n * down / up.
struct Filter { up: u64, down: u64, taps: usize, phases: usize, table: Vec<f32>, channels: usize, held: Vec<f32>, at: usize, part: u64, given: u64, taken: u64 }
impl Filter {
    fn new(from: u32, to: u32, channels: usize) -> Filter {
        let g = gcd(from, to);
        let (up, down) = ((to / g) as u64, (from / g) as u64);
        // Rare rates share the nearest of 1024 phases.
        let phases = up.min(1024) as usize;
        let scale = (to as f64 / from as f64).min(1.0);
        let taps = ((48.0 / scale).ceil() as usize).next_multiple_of(8).min(1024);
        let cut = scale * 0.93;
        let half = taps as f64 / 2.0;
        let mut table = Vec::with_capacity(phases * taps);
        for p in 0..phases {
            let shift = p as f64 / phases as f64;
            let row: Vec<f64> = (0..taps).map(|k| {
                let x = k as f64 - (half - 1.0) - shift;
                let sinc = if x.abs() < 1e-9 { cut } else { (std::f64::consts::PI * x * cut).sin() / (std::f64::consts::PI * x) };
                let w = 1.0 - (x / half).powi(2);
                sinc * if w > 0.0 { bessel(8.0 * w.sqrt()) } else { 0.0 }
            }).collect();
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|v| (v / sum) as f32));
        }
        let mut f = Filter { up, down, taps, phases, table, channels, held: vec![], at: 0, part: 0, given: 0, taken: 0 };
        f.reset();
        f
    }
    fn reset(&mut self) {
        self.held.clear();
        self.held.resize((self.taps / 2 - 1) * self.channels, 0.0);
        (self.at, self.part, self.given, self.taken) = (0, 0, 0, 0);
    }
    fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        self.taken += (input.len() / self.channels) as u64;
        self.held.extend_from_slice(input);
        self.run(out, u64::MAX);
        // Drop what no output needs any more.
        let gone = self.at.min(self.held.len() / self.channels);
        self.held.drain(..gone * self.channels);
        self.at -= gone;
    }
    fn run(&mut self, out: &mut Vec<f32>, most: u64) {
        let have = self.held.len() / self.channels;
        while self.at + self.taps <= have && self.given < most {
            let phase = if self.phases as u64 == self.up { self.part as usize } else { (self.part * self.phases as u64 / self.up) as usize };
            let row = &self.table[phase * self.taps..][..self.taps];
            let window = &self.held[self.at * self.channels..][..self.taps * self.channels];
            // In lanes of eight, so the compiler makes vectors of it.
            if self.channels == 1 {
                let mut sum = [0f32; 8];
                for (w, c) in window.chunks_exact(8).zip(row.chunks_exact(8)) { for i in 0..8 { sum[i] += w[i] * c[i]; } }
                let v: f32 = sum.iter().sum();
                out.extend([v, v]);
            } else {
                let mut sum = [[0f32; 4]; 2];
                for (w, c) in window.chunks_exact(8).zip(row.chunks_exact(4)) { for i in 0..4 { sum[0][i] += w[i * 2] * c[i]; sum[1][i] += w[i * 2 + 1] * c[i]; } }
                out.extend([sum[0].iter().sum::<f32>(), sum[1].iter().sum()]);
            }
            self.given += 1;
            self.part += self.down;
            self.at += (self.part / self.up) as usize;
            self.part %= self.up;
        }
    }
    fn flush(&mut self, out: &mut Vec<f32>) {
        let all = (self.taken * self.up).div_ceil(self.down);
        self.held.resize(self.held.len() + self.taps * self.channels, 0.0);
        self.run(out, all);
        self.reset();
    }
}
fn gcd(a: u32, b: u32) -> u32 { if b == 0 { a } else { gcd(b, a % b) } }
/// The Kaiser window's I0.
fn bessel(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > sum * 1e-12 { term *= (x / (2.0 * k)).powi(2); sum += term; k += 1.0; }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tone(rate: u32, hz: f64, n: usize) -> Vec<f32> { (0..n).flat_map(|i| { let v = (std::f64::consts::TAU * hz * i as f64 / rate as f64).sin() as f32 * 0.5; [v, -v] }).collect() }

    #[test]
    fn keeps_a_tone_at_every_rate() {
        for rate in [8000, 16000, 22050, 32000, 44100, 88200, 96000, 192000, 44101] {
            let mut r = Resampler::new(SampleFormat::F32, rate, 2);
            let input = tone(rate, 1000.0, rate as usize / 2);
            let mut out = vec![];
            for piece in input.chunks(962) { r.push_f32(piece, &mut out); }
            r.flush(&mut out);
            assert!((out.len() as i64 / 2 - 24000).abs() <= 1, "{rate}: {}", out.len());
            let want = tone(48000, 1000.0, 24000);
            // The ends ring; within, it is the same tone at the same place.
            let worst = (1000..46000).map(|i| (out[i] - want[i]).abs()).fold(0.0, f32::max);
            assert!(worst < if rate == 44101 { 0.003 } else { 0.0005 }, "{rate}: {worst}");
        }
    }
    #[test]
    fn nothing_folds_back() {
        let mut r = Resampler::new(SampleFormat::F32, 96000, 2);
        let mut out = vec![];
        r.push_f32(&tone(96000, 30000.0, 48000), &mut out);
        assert!(out[2000..40000].iter().all(|v| v.abs() < 0.0005));
    }
    #[test]
    fn formats_and_channels() {
        let mut out = vec![];
        Resampler::new(SampleFormat::I16, 48000, 1).push(&[0, 0x40, 0, 0xc0], &mut out);
        assert_eq!(out, [0.5, 0.5, -0.5, -0.5]);
        out.clear();
        Resampler::new(SampleFormat::I24, 48000, 2).push(&[0, 0, 0x40, 0, 0, 0xc0], &mut out);
        assert_eq!(out, [0.5, -0.5]);
        out.clear();
        // 5.1 with only the middle: the same on both sides; half a frame is left.
        Resampler::new(SampleFormat::F32, 48000, 6).push_f32(&[0.0, 0.0, 0.5, 1.0, 0.0, 0.0, 9.0], &mut out);
        assert!(out.len() == 2 && out[0] == out[1] && out[0] > 0.2 && out[0] < 0.36);
        out.clear();
        Resampler::new(SampleFormat::F32, 48000, 2).push_f32(&[f32::NAN, f32::INFINITY], &mut out);
        assert_eq!(out, [0.0, 0.0]);
        out.clear();
        let mut r = Resampler::new(SampleFormat::U8, 44100, 1);
        r.push(&[128; 441], &mut out);
        r.push_silence(441, &mut out);
        r.flush(&mut out);
        assert_eq!(out.len(), 960 * 2);
    }
}
