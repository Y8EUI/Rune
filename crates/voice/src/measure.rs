//! How alike two things said are: a small layer learned from many people saying the same words in other tones, a time alignment, and for
//! each phrase a line drawn between its samples (said faster, higher, further off...) and a bank of other words. Numbers only.
use crate::math::{Dense, dot, fast};
use crate::models::SIZE;
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// Numbers for each 80 ms of what was said.
pub const WIDE: usize = 32;
const HIDDEN: usize = 64;

/// Something said, step by step: `WIDE` numbers of length 1, and how much the step counts when it is a phrase's.
#[derive(Clone, Default)]
pub struct Word { steps: Vec<f32>, weight: Vec<f32> }
impl Word {
    pub fn len(&self) -> usize { self.weight.len() }
    fn at(&self, i: usize) -> &[f32] { &self.steps[i * WIDE..][..WIDE] }
    #[cfg(test)]
    pub fn of(mut steps: Vec<f32>) -> Word {
        for s in steps.chunks_exact_mut(WIDE) { unit(s); }
        Word { weight: vec![1.0; steps.len() / WIDE], steps }
    }
}
fn unit(x: &mut [f32]) { let k = 1.0 / (dot(x, x) + 1e-9).sqrt(); for v in x { *v *= k; } }

/// The learned layer, and where the bank of other words is.
pub struct Measure { near: Dense, out: Dense, gate: Vec<f32>, gate_bias: f32, file: PathBuf }

fn bad() -> Error { Error::new(ErrorKind::InvalidData, "a damaged model file") }
/// The file: "RVP1", three counts (hidden, wide, words in the bank), the layer's weights, then each word's steps as bytes.
const HEAD: usize = 16;
const WEIGHTS: usize = SIZE * 3 * HIDDEN + HIDDEN + HIDDEN * WIDE + SIZE * WIDE + HIDDEN + 1;

impl Measure {
    pub fn load(models: &Path) -> Result<Measure> {
        let file = models.join("phrase.bin");
        let b = std::fs::read(&file)?;
        let count = |i: usize| b.get(i * 4..i * 4 + 4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize);
        if b.get(..4) != Some(b"RVP1") || count(1) != Some(HIDDEN) || count(2) != Some(WIDE) { return Err(bad()); }
        let all: Vec<f32> = b.get(HEAD..HEAD + WEIGHTS * 4).ok_or_else(bad)?.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
        let mut rest = &all[..];
        let mut take = |n: usize| { let (a, b) = rest.split_at(n); rest = b; a };
        let (w1, b1, w2, own, gate) = (take(SIZE * 3 * HIDDEN), take(HIDDEN), take(HIDDEN * WIDE), take(SIZE * WIDE), take(HIDDEN));
        let near: Vec<f32> = (0..HIDDEN).flat_map(|o| (0..SIZE * 3).map(move |i| w1[i * HIDDEN + o])).collect();
        let out: Vec<f32> = (0..WIDE).flat_map(|o| (0..HIDDEN).map(move |i| w2[i * WIDE + o]).chain((0..SIZE).map(move |i| own[i * WIDE + o]))).collect();
        Ok(Measure { near: Dense::new(SIZE * 3, HIDDEN, 1, 4, &near, b1.to_vec()), out: Dense::new(HIDDEN + SIZE, WIDE, 1, 4, &out, vec![0.0; WIDE]), gate: gate.to_vec(), gate_bias: all[WEIGHTS - 1], file })
    }

    /// The words not to be taken for a phrase; read only while one is built.
    fn bank(&self) -> Result<Vec<Word>> {
        let b = std::fs::read(&self.file)?;
        let n = b.get(12..16).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize).ok_or_else(bad)?;
        let mut at = HEAD + WEIGHTS * 4;
        (0..n.min(4096)).map(|_| {
            let long = *b.get(at).ok_or_else(bad)? as usize;
            let steps = b.get(at + 1..at + 1 + long * WIDE).ok_or_else(bad)?.iter().map(|v| *v as i8 as f32 / 127.0).collect();
            at += 1 + long * WIDE;
            Ok(Word { steps, weight: vec![1.0; long] })
        }).collect()
    }

    /// The model's embeddings, one after another, as this measure sees them.
    pub fn word(&self, mut x: Vec<f32>) -> Word {
        for e in x.chunks_exact_mut(SIZE) { let k = 1.0 / (dot(e, e).sqrt() + 1e-6); for v in e { *v *= k; } }
        let n = x.len() / SIZE;
        let at = |i: usize| &x[i * SIZE..][..SIZE];
        let mut w = Word { steps: vec![0.0; n * WIDE], weight: Vec::with_capacity(n) };
        let (mut three, mut both) = ([0f32; SIZE * 3], [0f32; HIDDEN + SIZE]);
        for i in 0..n {
            // Each step sees its neighbours.
            for (k, j) in [i.saturating_sub(1), i, (i + 1).min(n - 1)].into_iter().enumerate() { three[k * SIZE..][..SIZE].copy_from_slice(at(j)); }
            self.near.run(&three, &[0], SIZE * 3, 1, &mut both);
            for v in &mut both[..HIDDEN] { *v = v.max(0.0); }
            both[HIDDEN..].copy_from_slice(at(i));
            let out = &mut w.steps[i * WIDE..][..WIDE];
            self.out.run(&both, &[0], HIDDEN + SIZE, 1, out);
            unit(out);
            w.weight.push(crate::math::sigmoid(dot(&both[..HIDDEN], &self.gate) + self.gate_bias) + 0.05);
        }
        w
    }
}

/// The cheapest way to lay the whole of `phrase` along any stretch of `heard` (up to twice as fast or slow) that starts within its
/// first `start` steps: the mean distance, and the step of `heard` under each of the phrase's (when `path` wants them).
fn lay(phrase: &Word, heard: &Word, start: usize, path: Option<&mut Vec<usize>>) -> f64 {
    let (n, m) = (phrase.len(), heard.len());
    if n == 0 || m == 0 || m < n / 2 { return f64::INFINITY; }
    let far = |i: usize, j: usize| ((1.0 - dot(phrase.at(i), heard.at(j))) * phrase.weight[i]) as f64;
    let mut all = vec![f64::INFINITY; n * m];
    let mut from = vec![0u8; n * m];
    for (j, v) in all[..m.min(start)].iter_mut().enumerate() { *v = far(0, j); }
    for i in 1..n {
        for j in 1..m {
            // One step each; two of what was heard; two of the phrase's.
            let mut best = (all[(i - 1) * m + j - 1], 1);
            if j >= 2 && all[(i - 1) * m + j - 2] < best.0 { best = (all[(i - 1) * m + j - 2], 2); }
            if i >= 2 && all[(i - 2) * m + j - 1] < best.0 { best = (all[(i - 2) * m + j - 1], 3); }
            if best.0.is_finite() { all[i * m + j] = best.0 + far(i, j); from[i * m + j] = best.1; }
        }
    }
    let (mut j, cost) = all[(n - 1) * m..].iter().copied().enumerate().fold((0, f64::INFINITY), |a, b| if b.1 < a.1 { b } else { a });
    if let Some(p) = path.filter(|_| cost.is_finite()) {
        p.clear();
        p.resize(n, 0);
        let mut i = n - 1;
        loop {
            p[i] = j;
            match from[i * m + j] {
                1 => { i -= 1; j -= 1; }
                2 => { i -= 1; j -= 2; }
                3 => { p[i - 1] = j; i -= 2; j -= 1; }
                _ => break,
            }
        }
    }
    cost / phrase.weight.iter().map(|w| *w as f64).sum::<f64>()
}
/// How far what was heard is from the two samples it fits best.
pub fn distance<'a>(samples: impl Iterator<Item = &'a Word>, heard: &Word, start: usize) -> f64 {
    let (mut first, mut second) = (f64::INFINITY, f64::INFINITY);
    for s in samples {
        let c = lay(s, heard, start, None);
        if c < first { second = first; first = c; } else if c < second { second = c; }
    }
    if second.is_finite() { (first + second) / 2.0 } else { first }
}

const SPLICED: usize = 200;
/// A phrase's own line between it and everything else: over 0 it is the phrase, the higher the surer.
pub struct Judge { samples: Vec<Word>, shape: usize, weights: Vec<f32> }
impl Judge {
    /// `samples`: the phrase as it was recorded, `right`: said in every other way, `wrong`: sounds that are not it.
    pub fn new(m: &Measure, samples: Vec<Word>, right: &[Word], wrong: &[Word]) -> Result<Judge> {
        // The sample nearest to the others gives the shape everything is laid along.
        let far = |s: &Word| samples.iter().map(|o| lay(s, o, usize::MAX, None).min(9.0)).sum::<f64>();
        let shape = (0..samples.len()).min_by(|a, b| far(&samples[*a]).total_cmp(&far(&samples[*b]))).ok_or_else(bad)?;
        let mut j = Judge { samples, shape, weights: vec![] };
        let bank = m.bank()?;
        let mut rows = vec![];
        for (words, right) in [(right, true), (&bank[..], false), (wrong, false)] {
            for w in words { if let Some((x, _)) = j.features(w, usize::MAX) { rows.push((x, right)); } }
        }
        // Every part must fit: the phrase with a stretch of it exchanged for another word's is another phrase.
        let (rights, others) = rows.split_at(rows.iter().filter(|r| r.1).count());
        let steps = j.samples[shape].len();
        let spliced: Vec<_> = others.iter().step_by((others.len() / SPLICED).max(1)).enumerate().filter(|_| !rights.is_empty()).map(|(i, (other, _))| {
            let mut x = rights[i % rights.len()].0.clone();
            // A quarter of it, or two fifths.
            let long = (if i % 2 == 0 { steps / 4 } else { steps * 2 / 5 }).max(1);
            let at = (i * 7 % (steps - long + 1)) * WIDE;
            x[at..at + long * WIDE].copy_from_slice(&other[at..at + long * WIDE]);
            let d = steps * WIDE;
            x[d] += (other[d] - x[d]) * long as f32 / steps as f32;
            (x, false)
        }).collect();
        rows.extend(spliced);
        j.weights = logistic(&rows);
        Ok(j)
    }
    /// What was heard, laid along the phrase; and its distance.
    fn features(&self, heard: &Word, start: usize) -> Option<(Vec<f32>, f64)> {
        let shape = &self.samples[self.shape];
        let mut path = vec![];
        if !lay(shape, heard, start, Some(&mut path)).is_finite() { return None; }
        let d = distance(self.samples.iter(), heard, start);
        let all: f32 = shape.weight.iter().sum();
        let mut x = Vec::with_capacity(path.len() * WIDE + 2);
        for (i, j) in path.into_iter().enumerate() { let k = 4.0 * (shape.weight[i] / all).sqrt(); x.extend(heard.at(j).iter().map(|v| v * k)); }
        x.extend([(d as f32 - 0.15) * 10.0, 1.0]);
        Some((x, d))
    }
    /// How surely this is the phrase, and its distance; the phrase starts within the first `start` steps.
    pub fn points(&self, heard: &Word, start: usize) -> (f64, f64) {
        self.features(heard, start).map_or((f64::NEG_INFINITY, f64::INFINITY), |(x, d)| (dot(&x, &self.weights) as f64, d))
    }
}

fast! { fn add(y: &mut [f32], k: f32, x: &[f32]) { for (y, x) in y.iter_mut().zip(x) { *y += k * x; } } }

/// Logistic regression (each kind as one, the right ones half as heavy as the wrong), by Nesterov's method. The last column is the constant.
fn logistic(rows: &[(Vec<f32>, bool)]) -> Vec<f32> {
    let Some(wide) = rows.first().map(|r| r.0.len()) else { return vec![] };
    let right = rows.iter().filter(|r| r.1).count().max(1);
    let heavy = |r: bool| if r { 0.5 * (rows.len() - right) as f32 / right as f32 } else { 1.0 };
    // The steepest the slope can change: the largest eigenvalue, by a few turns of the power method.
    let mut v = vec![1f32; wide];
    let mut steep = 1.0;
    for _ in 0..20 {
        let mut next = vec![0f32; wide];
        for (x, r) in rows { add(&mut next, heavy(*r) * dot(x, &v), x); }
        steep = dot(&next, &next).sqrt();
        let k = 1.0 / steep.max(1e-9);
        for (v, n) in v.iter_mut().zip(next) { *v = n * k; }
    }
    let step = 1.0 / (0.25 * 1.1 * steep + 1.0);
    let (mut w, mut ahead, mut t) = (vec![0f32; wide], vec![0f32; wide], 1f32);
    for _ in 0..250 {
        let mut slope = ahead.clone();
        slope[wide - 1] = 0.0;
        for (x, r) in rows { add(&mut slope, heavy(*r) * (crate::math::sigmoid(dot(x, &ahead)) - *r as u8 as f32), x); }
        let next_t = (1.0 + (1.0 + 4.0 * t * t).sqrt()) / 2.0;
        let k = (t - 1.0) / next_t;
        for i in 0..wide { let new = ahead[i] - step * slope[i]; ahead[i] = new + k * (new - w[i]); w[i] = new; }
        t = next_t;
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    const ANY: usize = usize::MAX;
    fn random(n: usize, seed: u32) -> Vec<f32> {
        let mut s = (seed as u64) << 40;
        (0..n * WIDE).map(|_| {
            s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let z = (s ^ (s >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            ((z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB) >> 40) as f32 / (1u32 << 23) as f32 - 1.0
        }).collect()
    }
    fn word(parts: &[Vec<f32>]) -> Word { Word::of(parts.concat()) }

    #[test]
    fn the_matcher_finds_a_phrase_faster_slower_and_where_it_may_start() {
        let cost = |a: &Word, b: &Word, start| lay(a, b, start, None);
        let p = random(16, 1);
        let phrase = Word::of(p.clone());
        assert!(cost(&phrase, &word(&[random(10, 2), p.clone(), random(10, 3)]), ANY).abs() < 1e-5);
        assert!(cost(&phrase, &word(&[random(35, 4)]), ANY) > 0.4);
        assert!(cost(&phrase, &word(&[random(7, 9)]), ANY).is_infinite());
        let later = word(&[random(40, 3), p.clone()]);
        assert!(cost(&phrase, &word(&[p.clone(), random(20, 2)]), 5).abs() < 1e-5);
        assert!(cost(&phrase, &later, 5) > 0.3 && cost(&phrase, &later, ANY).abs() < 1e-5);
        let mut path = vec![];
        lay(&phrase, &later, ANY, Some(&mut path));
        assert_eq!(path, (40..56).collect::<Vec<_>>());
        let steps: Vec<Vec<f32>> = p.chunks(WIDE).map(<[f32]>::to_vec).collect();
        let slower: Vec<Vec<f32>> = steps.iter().enumerate().flat_map(|(i, s)| vec![s.clone(); 2 - i % 2]).collect();
        let faster: Vec<Vec<f32>> = steps.iter().enumerate().filter(|(i, _)| i % 3 != 2).map(|(_, s)| s.clone()).collect();
        assert!(cost(&phrase, &word(&slower), ANY) < 0.01);
        lay(&phrase, &word(&faster), ANY, Some(&mut path));
        assert!(path.windows(2).all(|w| w[0] <= w[1]) && path[15] == faster.len() - 1);
        let (a, b) = (word(&[random(12, 6)]), word(&[random(12, 7)]));
        assert!(distance([&a, &a, &b].into_iter(), &a, ANY).abs() < 1e-5);
        assert!((distance([&a, &b].into_iter(), &a, ANY) - cost(&b, &a, ANY) / 2.0).abs() < 1e-5);
    }
    #[test]
    fn a_line_is_drawn_between_two_kinds() {
        let rows: Vec<(Vec<f32>, bool)> = (0..200).map(|i| { let right = i % 10 == 0; let r = random(1, i + 1); (vec![r[0] + if right { 1.5 } else { -1.5 }, r[1], 1.0], right) }).collect();
        let w = logistic(&rows);
        assert!(rows.iter().all(|(x, r)| (dot(x, &w) > 0.0) == *r), "{w:?}");
        assert!(w[0] > 1.0 && w[1].abs() < 0.5 && logistic(&[]).is_empty());
    }
    #[test]
    fn a_damaged_file_is_refused() {
        let models = crate::tests::models();
        let good = std::fs::read(models.join("phrase.bin")).unwrap();
        assert!(Measure::load(&models).unwrap().bank().unwrap().len() > 100);
        let dir = crate::tests::temp("measure");
        std::fs::create_dir_all(&dir).unwrap();
        for cut in [0, 3, 40, HEAD + WEIGHTS * 4 - 1] { std::fs::write(dir.join("phrase.bin"), &good[..cut]).unwrap(); assert!(Measure::load(&dir).is_err()); }
        std::fs::write(dir.join("phrase.bin"), &good[..good.len() - 5]).unwrap();
        assert!(Measure::load(&dir).unwrap().bank().is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}
