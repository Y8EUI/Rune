//! The three small models behind Smart Save, written out by hand for their fixed shapes: Silero VAD (is someone talking?) and
//! openWakeWord's mel front end with Google's speech embedding (96 numbers for every 80 ms, steady across noise and voices).
//! They read their weights from the shipped ONNX files and give ONNX Runtime's numbers, without a runtime, at a fraction of the work:
//! only the steps whose results are used are worked out, and overlapping windows share theirs.
use crate::math::{Dense, L, Spectra, fast, ln, sigmoid, tanh};
use crate::measure::{Measure, Word};
use crate::onnx::Tensors;
use std::io::Result;
use std::path::Path;

pub const RATE: usize = 16_000;
/// What the detector hears at once: 32 ms.
pub const CHUNK: usize = 512;
/// Numbers in one embedding.
pub const SIZE: usize = 96;

const BINS: usize = 129;
/// Silero VAD's model for 16 kHz.
pub struct Vad {
    spectra: Spectra,
    smooth: Vec<f32>,
    /// The first layer's depthwise part, tap by tap, then its bias.
    first: Vec<f32>,
    first_bias: Vec<f32>,
    first_mix: Dense,
    halve: [Dense; 3],
    deep: [Vec<f32>; 3],
    deep_bias: [Vec<f32>; 3],
    point: [Dense; 3],
    skip: [Option<Dense>; 2],
    last: Dense,
    lstm: [Dense; 2],
    out: Vec<f32>,
    out_bias: f32,
    // Room for the work.
    padded: Vec<f32>,
    x: Vec<f32>,
    mix: Vec<f32>,
}
/// One stream's memory between chunks.
#[derive(Clone)]
pub struct VadState { h: [[f32; 64]; 2], c: [[f32; 64]; 2] }
impl Default for VadState { fn default() -> Self { VadState { h: [[0.0; 64]; 2], c: [[0.0; 64]; 2] } } }

/// ONNX depthwise weights (channel × tap) as tap × channel.
fn by_tap(w: &[f32], channels: usize) -> Vec<f32> {
    let taps = w.len() / channels;
    (0..taps).flat_map(|t| (0..channels).map(move |c| w[c * taps + t])).collect()
}

impl Vad {
    pub fn load(models: &Path) -> Result<Vad> { Self::of(Tensors::read(&models.join("silero_vad.onnx"))?) }
    #[cfg(test)]
    pub fn from(bytes: Vec<u8>) -> Result<Vad> { Self::of(Tensors::parse(bytes)?) }

    fn of(t: Tensors) -> Result<Vad> {
        let dense = |w: &str, b: &str, i: usize, o: usize| -> Result<Dense> { Ok(Dense::new(i, o, 1, o / 8, &t.get(w, i * o)?, t.get(b, o)?)) };
        let basis = t.get("model.feature_extractor.forward_basis_buffer", 258 * 256)?;
        let (pw, proj) = (t.get("model.first_layer.0.pw_conv.0.weight", 16 * 258)?, t.get("model.first_layer.0.proj.weight", 16 * 258)?);
        // The first layer's two branches as one matrix over both their inputs.
        let both: Vec<f32> = (0..16).flat_map(|o| pw[o * 258..][..258].iter().chain(&proj[o * 258..][..258]).copied()).collect();
        let both_bias = t.get("model.first_layer.0.pw_conv.0.bias", 16)?.iter().zip(t.get("model.first_layer.0.proj.bias", 16)?).map(|(a, b)| a + b).collect();
        // An LSTM's gates as one matrix over its input and its last answer; ONNX's order: input, output, forget, cell.
        let lstm = |w: &str, r: &str, b: &str| -> Result<Dense> {
            let (w, r, b) = (t.get(w, 256 * 64)?, t.get(r, 256 * 64)?, t.get(b, 512)?);
            let m: Vec<f32> = (0..256).flat_map(|o| w[o * 64..][..64].iter().chain(&r[o * 64..][..64]).copied()).collect();
            Ok(Dense::new(128, 256, 1, 8, &m, (0..256).map(|i| b[i] + b[256 + i]).collect()))
        };
        let deep = |n: &str, c: usize| -> Result<(Vec<f32>, Vec<f32>)> {
            Ok((by_tap(&t.get(&format!("model.encoder.{n}.0.dw_conv.0.weight"), c * 5)?, c), t.get(&format!("model.encoder.{n}.0.dw_conv.0.bias"), c)?))
        };
        let enc = |n: &str, part: &str, i: usize, o: usize| dense(&format!("model.encoder.{n}.0.{part}.weight"), &format!("model.encoder.{n}.0.{part}.bias"), i, o);
        let (d3, d7, d11) = (deep("3", 16)?, deep("7", 32)?, deep("11", 32)?);
        Ok(Vad {
            spectra: Spectra::new(basis[..256].to_vec()),
            smooth: t.get("model.adaptive_normalization.filter_", 7)?,
            first: by_tap(&t.get("model.first_layer.0.dw_conv.0.weight", 258 * 5)?, 258),
            first_bias: t.get("model.first_layer.0.dw_conv.0.bias", 258)?,
            first_mix: Dense::new(516, 16, 1, 2, &both, both_bias),
            halve: [dense("1110", "1111", 16, 16)?, dense("1113", "1114", 32, 32)?, dense("1116", "1117", 32, 32)?],
            deep: [d3.0, d7.0, d11.0],
            deep_bias: [d3.1, d7.1, d11.1],
            point: [enc("3", "pw_conv.0", 16, 32)?, enc("7", "pw_conv.0", 32, 32)?, enc("11", "pw_conv.0", 32, 64)?],
            skip: [Some(enc("3", "proj", 16, 32)?), Some(enc("11", "proj", 32, 64)?)],
            last: dense("1119", "1120", 64, 64)?,
            lstm: [lstm("343", "345", "347")?, lstm("415", "417", "419")?],
            out: t.get("model.decoder.decoder.1.weight", 64)?,
            out_bias: t.get("model.decoder.decoder.1.bias", 1)?[0],
            padded: vec![0.0; CHUNK + 192],
            x: vec![0.0; 8 * 258],
            mix: vec![0.0; 4 * 516],
        })
    }

    /// How likely it is (0..1) that these 32 ms of 16 kHz sound are speech.
    pub fn hear(&mut self, state: &mut VadState, chunk: &[f32; CHUNK]) -> f32 {
        // Mirrored at both ends, then eight frames of 16 ms every 4 ms.
        for i in 0..96 { self.padded[i] = chunk[96 - i]; self.padded[96 + CHUNK + i] = chunk[CHUNK - 2 - i]; }
        self.padded[96..96 + CHUNK].copy_from_slice(chunk);
        self.spectra.run(&self.padded, 64, 8);
        features(&self.spectra.power, &self.smooth, &mut self.x);
        // Every other step only: the next layer takes no more.
        for (n, out) in self.mix.chunks_exact_mut(516).enumerate() {
            let (deep, own) = out.split_at_mut(258);
            around::<258>(&self.x, 8, n * 2, &self.first, &self.first_bias, deep);
            own.copy_from_slice(&self.x[n * 2 * 258..][..258]);
        }
        let mut a = [0f32; 4 * 64];
        let mut b = [0f32; 4 * 64];
        let mut d = [0f32; 2 * 32];
        self.first_mix.run(&self.mix, &[0], 516, 4, &mut a);
        relu(&mut a);
        self.halve[0].run(&a, &[0], 16, 4, &mut b);
        relu(&mut b);
        // 16 channels, 4 steps; two are kept.
        for n in 0..2 { around::<16>(&b, 4, n * 2, &self.deep[0], &self.deep_bias[0], &mut d[n * 16..][..16]); }
        self.point[0].run(&d, &[0], 16, 2, &mut a);
        if let Some(s) = &self.skip[0] { let mut r = [0f32; 64]; s.run(&b, &[0], 32, 2, &mut r); for (a, r) in a.iter_mut().zip(r) { *a += r; } }
        relu(&mut a);
        self.halve[1].run(&a, &[0], 32, 2, &mut b);
        relu(&mut b);
        // 32 channels, 2 steps; one is kept.
        around::<32>(&b, 2, 0, &self.deep[1], &self.deep_bias[1], &mut d);
        self.point[1].run(&d, &[0], 32, 1, &mut a);
        for i in 0..32 { a[i] += b[i]; }
        relu(&mut a);
        self.halve[2].run(&a, &[0], 32, 1, &mut b);
        relu(&mut b);
        around::<32>(&b, 1, 0, &self.deep[2], &self.deep_bias[2], &mut d);
        self.point[2].run(&d, &[0], 32, 1, &mut a);
        if let Some(s) = &self.skip[1] { let mut r = [0f32; 64]; s.run(&b, &[0], 32, 1, &mut r); for (a, r) in a.iter_mut().zip(r) { *a += r; } }
        relu(&mut a);
        self.last.run(&a, &[0], 64, 1, &mut b);
        relu(&mut b);
        let mut x = [0f32; 128];
        x[..64].copy_from_slice(&b[..64]);
        for n in 0..2 {
            x[64..].copy_from_slice(&state.h[n]);
            let mut gates = [0f32; 256];
            self.lstm[n].run(&x, &[0], 128, 1, &mut gates);
            remember(&gates, &mut state.h[n], &mut state.c[n]);
            x[..64].copy_from_slice(&state.h[n]);
        }
        let sum: f32 = x[..64].iter().zip(&self.out).map(|(x, w)| x.max(0.0) * w).sum();
        sigmoid(sum + self.out_bias)
    }
}

fast! { fn relu(x: &mut [f32]) { for v in x { *v = v.max(0.0); } } }
fast! { /// The spectrum's sizes, and their logarithms less the chunk's smoothed mean, step by step.
fn features(power: &[L], smooth: &[f32], x: &mut [f32]) {
    let mut mean = [0f32; 8];
    for (k, p) in power[..BINS].iter().enumerate() {
        let (mut size, mut log) = ([0f32; 8], [0f32; 8]);
        for l in 0..8 { size[l] = p[l].sqrt(); }
        for l in 0..8 { log[l] = ln(1.0 + size[l] * 1_048_576.0); }
        for l in 0..8 { mean[l] += log[l]; x[l * 258 + k] = size[l]; x[l * 258 + BINS + k] = log[l]; }
    }
    // Seven steps' weighted mean, the steps mirrored past both ends, then the mean of those.
    let at = |i: i32| mean[(if i < 0 { -i } else if i > 7 { 14 - i } else { i }) as usize] / BINS as f32;
    let all = (0..8).map(|t| (0..7).map(|k| smooth[k as usize] * at(t + k - 3)).sum::<f32>()).sum::<f32>() / 8.0;
    for step in x.chunks_exact_mut(258) { for v in &mut step[BINS..] { *v -= all; } }
} }
/// A depthwise convolution over five steps around `t` of `steps`, `C` channels each, then what is under zero cut.
#[inline(always)]
fn around<const C: usize>(x: &[f32], steps: usize, t: usize, w: &[f32], bias: &[f32], out: &mut [f32]) {
    let (from, to) = (t.saturating_sub(2), (t + 3).min(steps));
    around_all(x, from, to, from + 2 - t, C, w, bias, out);
}
fast! { fn around_all(x: &[f32], from: usize, to: usize, tap: usize, c: usize, w: &[f32], bias: &[f32], out: &mut [f32]) {
    let out = &mut out[..c];
    out.copy_from_slice(&bias[..c]);
    for (k, s) in (from..to).enumerate() {
        let (x, w) = (&x[s * c..][..c], &w[(tap + k) * c..][..c]);
        for i in 0..c { out[i] += x[i] * w[i]; }
    }
    for v in out { *v = v.max(0.0); }
} }
fast! { /// An LSTM's step from its four gates (input, output, forget, cell).
fn remember(g: &[f32; 256], h: &mut [f32; 64], c: &mut [f32; 64]) {
    for i in 0..64 {
        let now = sigmoid(g[128 + i]) * c[i] + sigmoid(g[i]) * tanh(g[192 + i]);
        c[i] = now;
        h[i] = sigmoid(g[64 + i]) * tanh(now);
    }
} }

const BANDS: usize = 32;
/// Mel frames in one embedding; the next one starts eight frames on.
const WINDOW: usize = 76;
const HOP: usize = 160;
/// Silence put before and after what is embedded.
const PAD: usize = RATE * 2 / 5;

/// Kinds of the embedding's layers, on rows of bands × channels.
enum Kind {
    /// 3 frames × 3 bands: the first.
    Square(Dense),
    /// 3 neighbouring bands of one frame.
    Bands(Dense),
    /// One band of 3 frames.
    Frames(Dense),
    /// The larger of two bands; `true`: and of two frames.
    Pool(bool),
}
struct Layer { kind: Kind, bands: usize, channels: usize, rows: Vec<f32>, seen: usize, last: bool }

/// The mel front end and the speech embedding.
pub struct Embedder {
    spectra: Spectra,
    /// Each mel band's first bin and weights.
    mel: Vec<(usize, Vec<f32>)>,
    layers: Vec<Layer>,
    out: Vec<f32>,
    pub measure: Measure,
}

impl Embedder {
    pub fn load(models: &Path) -> Result<Embedder> {
        let m = Tensors::read(&models.join("melspectrogram.onnx"))?;
        let window = m.get("0.stft.conv_real.weight", 257 * 512)?[..512].to_vec();
        let w = m.get("1.melW", 257 * BANDS)?;
        drop(m);
        let mel = (0..BANDS).map(|b| {
            let used = |k: &usize| w[k * BANDS + b] != 0.0;
            let (first, last) = ((0..257).find(used).unwrap_or(0), (0..257).rev().find(used).unwrap_or(0));
            (first, (first..=last).map(|k| w[k * BANDS + b]).collect())
        }).collect();

        let t = Tensors::read(&models.join("embedding_model.onnx"))?;
        let mut layers = vec![];
        let (mut bands, mut from) = (BANDS, 1);
        let layer = |kind, bands: usize, channels: usize| {
            let rows = match kind { Kind::Bands(_) => 1, Kind::Pool(two) => 1 + two as usize, _ => 3 };
            // A column of nothing at both ends, for the layers that look at a band's neighbours.
            Layer { kind, bands, channels, rows: vec![0.0; rows * (bands + 2) * channels], seen: 0, last: false }
        };
        for n in 0..20 {
            let to = match n { 0..=2 => 24, 3..=6 => 48, 7..=10 => 72, _ => 96 };
            let name = if n == 0 { "model/conv2d/Conv2D".into() } else { format!("model/conv2d_{n}/Conv2D") };
            let taps = if n == 0 { 9 } else { 3 };
            let count = from * to * taps;
            let (w, b) = if n == 19 { (t.get(&format!("{name}/ReadVariableOp:0"), count)?, vec![0.0; to]) }
                else { (t.get(&format!("{name}_weights_fused_bn"), count)?, t.get(&format!("{name}_bias_fused_bn"), to)?) };
            let d = Dense::new(from, to, taps, 3, &w, b);
            layers.push(layer(match n { 0 => Kind::Square(d), _ if n % 2 == 1 && n < 19 => Kind::Bands(d), _ => Kind::Frames(d) }, bands, from));
            from = to;
            if let Some(two) = match n { 2 | 10 | 18 => Some(true), 6 | 14 => Some(false), _ => None } {
                layers.push(layer(Kind::Pool(two), bands, from));
                bands /= 2;
            }
        }
        if let Some(l) = layers.last_mut() { l.last = true; }
        Ok(Embedder { spectra: Spectra::new(window), mel, layers, out: vec![], measure: Measure::load(models)? })
    }

    /// One embedding for every 80 ms of 16 kHz sound, with 0.4 s of silence on each side.
    pub fn embed(&mut self, sound: &[f32]) -> Vec<f32> {
        let total = sound.len() + 2 * PAD;
        let frames = (total - CHUNK) / HOP + 1;
        let mut mel = vec![-100f32; frames.max(WINDOW) * BANDS];
        // Frames wholly in the added silence stay at its level.
        let (first, last) = ((PAD + 1).saturating_sub(CHUNK).div_ceil(HOP), ((PAD + sound.len()).saturating_sub(1) / HOP).min(frames - 1));
        let mut x = [0f32; CHUNK + 7 * HOP];
        let mut at = first;
        while !sound.is_empty() && at <= last {
            let lanes = (last - at + 1).min(8);
            for (i, x) in x[..CHUNK + (lanes - 1) * HOP].iter_mut().enumerate() {
                *x = (at * HOP + i).checked_sub(PAD).and_then(|i| sound.get(i)).map_or(0.0, |v| v * 32767.0);
            }
            self.spectra.run(&x, HOP, lanes);
            for (b, (from, w)) in self.mel.iter().enumerate() {
                let mut sum = [0f32; 8];
                for (p, w) in self.spectra.power[*from..].iter().zip(w) { for l in 0..8 { sum[l] += p[l] * w; } }
                for l in 0..lanes { mel[(at + l) * BANDS + b] = 10.0 / std::f32::consts::LN_10 * ln(sum[l].max(1e-10)); }
            }
            at += lanes;
        }
        // No quieter than 80 dB under the loudest, in the model's own scale.
        let (mut top, mut low) = (f32::MIN, f32::MAX);
        for v in &mel[..frames * BANDS] { top = top.max(*v); }
        for v in &mut mel[..frames * BANDS] { *v = v.max(top - 80.0) / 10.0 + 2.0; low = low.min(*v); }
        for v in &mut mel[frames * BANDS..] { *v = low; }

        for l in &mut self.layers { l.seen = 0; }
        self.out.clear();
        // Only whole windows: later frames change nothing.
        let used = (frames.max(WINDOW) - WINDOW) / 8 * 8 + WINDOW;
        for row in mel[..used * BANDS].chunks_exact(BANDS) { self.push(row); }
        std::mem::take(&mut self.out)
    }

    /// What was said, ready to be compared.
    pub fn word(&mut self, sound: &[f32]) -> Word { let x = self.embed(sound); self.measure.word(x) }

    /// A mel frame through the layers, as far as it completes something. The layers never pad in time and halve it three times, the step
    /// between two windows: so one pass over all frames gives every window's embedding.
    fn push(&mut self, row: &[f32]) {
        let l = &mut self.layers[0];
        let (width, slot) = (l.bands + 2, l.seen % 3);
        l.rows[slot * width + 1..][..BANDS].copy_from_slice(row);
        for n in 0..self.layers.len() {
            let (now, next) = self.layers.split_at_mut(n + 1);
            let l = &mut now[n];
            l.seen += 1;
            let (c, width) = (l.channels, (l.bands + 2) * l.channels);
            // Rows oldest first: the newest is where `seen - 1` fell.
            let row = |back: usize| (l.seen - 1 - back) % 3 * width;
            let mut end = [0f32; SIZE];
            let out: &mut [f32] = match next.first_mut() {
                Some(t) => {
                    let rows = t.rows.len() / ((t.bands + 2) * t.channels);
                    let (at, long) = (t.seen % rows * (t.bands + 2) * t.channels + t.channels, t.bands * t.channels);
                    &mut t.rows[at..at + long]
                }
                None => &mut end,
            };
            match &l.kind {
                Kind::Bands(d) => d.run(&l.rows, &[0, c, 2 * c], c, l.bands, out),
                Kind::Frames(_) | Kind::Square(_) if l.seen < 3 => return,
                Kind::Frames(d) => d.run(&l.rows, &[row(2) + c, row(1) + c, row(0) + c], c, l.bands, out),
                Kind::Square(d) => {
                    let (a, b, e) = (row(2), row(1), row(0));
                    d.run(&l.rows, &[a, a + 1, a + 2, b, b + 1, b + 2, e, e + 1, e + 2], 1, l.bands, out)
                }
                Kind::Pool(two) => {
                    if *two && l.seen % 2 == 1 { return; }
                    pool(&l.rows, c, width, *two, out);
                }
            }
            if l.last { self.out.extend_from_slice(&end); } else if !matches!(l.kind, Kind::Pool(_)) { bend(out); }
        }
    }
}
fast! { /// The model's activation: a leaky cut that stops at -0.4.
fn bend(x: &mut [f32]) { for v in x { *v = v.max(*v * 0.2).max(-0.4); } } }
fast! { fn pool(rows: &[f32], c: usize, width: usize, two: bool, out: &mut [f32]) {
    for (b, out) in out.chunks_exact_mut(c).enumerate() {
        let at = (1 + 2 * b) * c;
        let (x, y) = (&rows[at..][..c], &rows[at + c..][..c]);
        for i in 0..c { out[i] = x[i].max(y[i]); }
        if two {
            let (x, y) = (&rows[width + at..][..c], &rows[width + at + c..][..c]);
            for i in 0..c { out[i] = out[i].max(x[i]).max(y[i]); }
        }
    }
} }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::dot;
    use crate::tests::{fixture, models, numbers};
    #[test]
    fn embeddings_are_onnx_runtimes() {
        let mut e = Embedder::load(&models()).unwrap();
        for _ in 0..2 {
            let (got, want) = (e.embed(&fixture("pos_en_v1_r2")), numbers("pos_en_v1_r2.embedding"));
            assert_eq!(got.len(), want.len());
            let far = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            let least = got.chunks_exact(SIZE).zip(want.chunks_exact(SIZE)).map(|(a, b)| dot(a, b) / (dot(a, a) * dot(b, b)).sqrt()).fold(1.0, f32::min);
            eprintln!("largest difference {far}, least likeness {least}");
            assert!(far < 0.02 && least > 0.999_99);
        }
        // 1 s + 0.8 s of silence; and sound too short for one window is filled up to it.
        assert!((13..=15).contains(&(e.embed(&[0.0; 16000]).len() / SIZE)));
        assert_eq!(e.embed(&[]).len(), SIZE);
    }
    #[test]
    fn the_detector_is_onnx_runtimes() {
        let mut v = Vad::load(&models()).unwrap();
        let mut s = VadState::default();
        let got: Vec<f32> = fixture("chat_v1_1").chunks_exact(CHUNK).map(|c| v.hear(&mut s, c.try_into().unwrap())).collect();
        let want = numbers("chat_v1_1.vad");
        assert_eq!(got.len(), want.len());
        let far = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        eprintln!("largest difference {far}");
        assert!(far < 1e-3 && got.iter().any(|p| *p > 0.8));
        let mut s = VadState::default();
        assert!((0..31).all(|_| v.hear(&mut s, &[0.0; CHUNK]) < 0.2), "silence");
    }
}
