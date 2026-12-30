//! The user's recorded phrases: their samples, how they are told from everything else, and their files.
use crate::measure::{Judge, Word, distance};
use crate::models::{CHUNK, Embedder, RATE};
use crate::segment::{HANGOVER, PRE_ROLL, Segmenter};
use std::io::{Error, ErrorKind, Result};
use std::path::{Path, PathBuf};

/// What a phrase does when it is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action { Clip, Shot }
impl Action {
    pub fn other(self) -> Action { if self == Action::Clip { Action::Shot } else { Action::Clip } }
}

/// Samples asked for, each in another tone; phrases recorded before had three, and go on working.
pub const SAMPLES: usize = 5;
const LEAST: usize = 3;
const MIN_SECONDS: f64 = 0.4;
const MAX_SECONDS: f64 = 2.5;
/// Said once more, a word is seldom further from its other samples than this, in whatever tone; another word nearly always is.
const DIFFERENT: f64 = 0.21;
/// A sample further than this from the rest is asked again up to `LOOSE_RETRIES` times, then kept with a warning.
pub const TIGHT: f64 = 0.18;
pub const LOOSE_RETRIES: u32 = 2;
/// Other ways of saying the phrase, made from its samples.
const VARIED: usize = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict { Keep, SayAgain, KeepLoose }
pub fn verdict(spread: f64, retries: u32) -> Verdict {
    if spread > DIFFERENT { Verdict::SayAgain }
    else if spread <= TIGHT { Verdict::Keep }
    else if retries < LOOSE_RETRIES { Verdict::SayAgain }
    else { Verdict::KeepLoose }
}

/// 0..1 to show: 0.6 at the line, full four points over it, nothing six under it.
pub fn strength(points: f64, line: f64) -> f64 { (0.6 + (points - line) * 0.1).clamp(0.0, 1.0) }

/// A sample taken for a phrase, and what it is compared by.
pub struct Sample { pub sound: Vec<f32>, word: Word }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem { Short, Long, Different }

/// Whether what was said can join the samples before it: the right length, and the same words as one of them.
pub fn check(e: &mut Embedder, said: &[f32], before: &[Sample]) -> std::result::Result<Sample, Problem> {
    let sound = trim(said);
    let seconds = sound.len() as f64 / RATE as f64;
    let power = sound.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / sound.len().max(1) as f64;
    if seconds < MIN_SECONDS || power.sqrt() < 0.003 { return Err(Problem::Short); }
    if seconds > MAX_SECONDS { return Err(Problem::Long); }
    let word = e.word(sound);
    if !before.is_empty() && before.iter().map(|b| distance([&b.word].into_iter(), &word, usize::MAX)).fold(f64::INFINITY, f64::min) > DIFFERENT { return Err(Problem::Different); }
    Ok(Sample { sound: sound.to_vec(), word })
}

/// A phrase: what tells it from everything else.
pub struct Phrase {
    judge: Judge,
    /// How far each sample is from the others (the worst one): the user's own variation.
    pub spread: f64,
    /// The longest sample's seconds.
    pub seconds: f64,
}
/// The sample furthest from the others, and how far.
pub fn furthest(samples: &[Sample]) -> (usize, f64) {
    samples.iter().enumerate().map(|(i, s)| (i, distance(samples.iter().enumerate().filter(|(o, _)| *o != i).map(|(_, o)| &o.word), &s.word, usize::MAX)))
        .fold((0, 0.0), |a, b| if b.1 > a.1 { b } else { a })
}
impl Phrase {
    pub fn build(e: &mut Embedder, samples: &[Sample]) -> Result<Phrase> {
        let seconds = samples.iter().map(|s| s.sound.len()).max().unwrap_or(0) as f64 / RATE as f64;
        let mut templates: Vec<Word> = samples.iter().map(|s| s.word.clone()).collect();
        for rate in [0.9, 1.1] { for s in samples { templates.push(e.word(&stretch(&s.sound, rate))); } }
        let mut any = Any(0x9E37_79B9);
        let (mut right, mut wrong) = (vec![], vec![]);
        for i in 0..VARIED {
            let s = &samples[i % samples.len()].sound;
            // Now and then it is said twice in a row.
            let x = if i % 8 == 7 { [&s[..], &vec![0.0; any.between(0.12, 0.4, RATE)], s].concat() } else { s.clone() };
            right.push(e.word(&any.said(&x, seconds)));
        }
        // A part of the phrase is not the phrase, in this very voice.
        for i in 0..samples.len() * 4 {
            let s = &samples[i % samples.len()].sound;
            let cut = any.between(0.4, 0.62, s.len());
            wrong.push(e.word(&any.said(if i / samples.len() % 2 == 0 { &s[..cut] } else { &s[s.len() - cut..] }, seconds)));
        }
        Ok(Phrase { judge: Judge::new(&e.measure, templates, &right, &wrong)?, spread: furthest(samples).1, seconds })
    }
    /// How surely what was heard (over `seconds`) is the phrase, said within its first `start` seconds; and its distance, for the log.
    pub fn points(&self, heard: &Word, seconds: f64, start: f64) -> (f64, f64) {
        let first = (heard.len() as f64 * start / seconds.max(1e-3)).ceil().max(1.0);
        self.judge.points(heard, if first.is_finite() { first as usize } else { usize::MAX })
    }
    /// So much higher is this phrase's line: a long one is told by more, and words that share most of it are common.
    pub fn stricter(&self) -> f64 { (self.seconds - 0.8).clamp(0.0, 1.0) }
    /// A sample of the other phrase this near could not be told apart from this one.
    pub fn too_close(&self, s: &Sample) -> bool { self.judge.points(&s.word, usize::MAX).0 > -2.0 }
}

/// Chances that are the same every time: a phrase built again is the same phrase.
struct Any(u32);
impl Any {
    /// 0..1.
    fn next(&mut self) -> f64 { self.0 ^= self.0 << 13; self.0 ^= self.0 >> 17; self.0 ^= self.0 << 5; self.0 as f64 / u32::MAX as f64 }
    /// From..to of `of`.
    fn between(&mut self, from: f64, to: f64, of: usize) -> usize { ((from + (to - from) * self.next()) * of as f64) as usize }
    /// The sound as the listener would hear it another time: faster or slower, higher or lower, in a room, over some noise.
    fn said(&mut self, x: &[f32], seconds: f64) -> Vec<f32> {
        let pitch = 2f64.powf((self.next() - 0.5) * 5.0 / 12.0);
        let tempo = 0.82 * (1.22f64 / 0.82).powf(self.next());
        let higher: Vec<f32> = (0..(x.len() as f64 / pitch) as usize).map(|i| { let p = i as f64 * pitch; let (k, f) = (p as usize, p.fract() as f32); x[k] * (1.0 - f) + x[(k + 1).min(x.len() - 1)] * f }).collect();
        let mut y = stretch(&higher, tempo / pitch);
        if self.next() < 0.4 {
            // A few echoes that die away.
            let dry = y.clone();
            for _ in 0..12 { let (late, k) = (self.between(0.004, 0.16, RATE), 0.25 * self.next() as f32 - 0.125); for i in late..y.len() { y[i] += dry[i - late] * k; } }
        }
        let level = (y.iter().map(|v| v * v).sum::<f32>() / y.len().max(1) as f32).sqrt().max(1e-5);
        let gain = 10f64.powf(-2.2 + 1.2 * self.next()) as f32 / level;
        let hiss = if self.next() < 0.7 { gain * level * 10f64.powf(-(7.0 + 20.0 * self.next()) / 20.0) as f32 } else { 3e-4 };
        // Too near the microphone, the loudest parts are cut.
        let top = if self.next() < 0.2 { gain * level * (1.2 + self.next() as f32) } else { 1.0 };
        // Between a hiss and a rumble.
        let dull = 0.95 * self.next() as f32;
        let before = PRE_ROLL * CHUNK;
        let long = (y.len() + HANGOVER * CHUNK).min(Segmenter::head_for(seconds) * CHUNK);
        let mut low = 0.0;
        (0..before + long).map(|i| {
            low = dull * low + (1.0 - dull * dull).sqrt() * (self.next() as f32 - 0.5) * 3.46;
            (i.checked_sub(before).and_then(|i| y.get(i)).copied().unwrap_or(0.0) * gain + low * hiss).clamp(-top, top)
        }).collect()
    }
}

/// The sound without the quiet around it (30 dB under its loudest 128 ms).
pub fn trim(x: &[f32]) -> &[f32] {
    const FRAME: usize = 2048;
    const STEP: usize = 512;
    let level: Vec<f64> = (0..x.len() / STEP + 1).map(|f| {
        let part = &x[(f * STEP).saturating_sub(FRAME / 2).min(x.len())..(f * STEP + FRAME / 2).min(x.len())];
        10.0 * (part.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / FRAME as f64 + 1e-12).log10()
    }).collect();
    let floor = level.iter().copied().fold(f64::NEG_INFINITY, f64::max) - 30.0;
    let (Some(first), Some(last)) = (level.iter().position(|l| *l > floor), level.iter().rposition(|l| *l > floor)) else { return x };
    let (from, to) = (first * STEP, ((last + 1) * STEP).min(x.len()));
    if to > from + RATE / 10 { &x[from..to] } else { x }
}

/// The sound `rate` times as fast at the same pitch (waveform-similarity overlap-add).
pub fn stretch(x: &[f32], rate: f64) -> Vec<f32> {
    const FRAME: usize = 512;
    const HOP: usize = 256;
    const REACH: usize = 128;
    let length = (x.len() as f64 / rate) as usize;
    let mut src = x.to_vec();
    src.resize(x.len() + FRAME + 2 * REACH + HOP, 0.0);
    let window: Vec<f32> = (0..FRAME).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / (FRAME - 1) as f64).cos()) as f32).collect();
    let (mut sum, mut weight) = (vec![0f32; length + FRAME], vec![0f32; length + FRAME]);
    let mut before = 0;
    for k in 0..length.div_ceil(HOP) {
        let mut at = 0;
        if k > 0 {
            // The place near the nominal one that best goes on from the last piece.
            let nominal = (k as f64 * HOP as f64 * rate).round() as usize;
            let next = &src[before + HOP..][..FRAME];
            let mut best = f32::NEG_INFINITY;
            for p in nominal.saturating_sub(REACH)..=(nominal + REACH).min(src.len() - FRAME) {
                let c = crate::math::dot(&src[p..p + FRAME], next);
                if c > best { (best, at) = (c, p); }
            }
        }
        for i in 0..FRAME { sum[k * HOP + i] += src[at + i] * window[i]; weight[k * HOP + i] += window[i]; }
        before = at.min(src.len() - FRAME - HOP);
    }
    sum.iter().zip(&weight).take(length).map(|(s, w)| s / w.max(1e-3)).collect()
}

// ---- files: phrase1..5.wav and shot1..5.wav (1..3 of a phrase recorded before), 16 kHz mono 16 bit

pub(crate) fn file(dir: &Path, a: Action, i: usize) -> PathBuf { dir.join(format!("{}{}.wav", if a == Action::Shot { "shot" } else { "phrase" }, i + 1)) }
pub fn saved(dir: &Path, a: Action) -> bool { (0..LEAST).all(|i| file(dir, a, i).is_file()) }
pub fn save(dir: &Path, a: Action, samples: &[Sample]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    for (i, s) in samples.iter().enumerate() { write_wav(&file(dir, a, i), &s.sound)?; }
    Ok(())
}
pub fn delete(dir: &Path, a: Action) {
    for i in 0..SAMPLES { let _ = std::fs::remove_file(file(dir, a, i)); }
}
/// The saved phrase; an `InvalidData` error: a recording that will never load.
pub fn load(dir: &Path, a: Action, e: &mut Embedder) -> Result<Phrase> {
    let mut samples = vec![];
    for i in 0..SAMPLES {
        let path = file(dir, a, i);
        if i >= LEAST && !path.exists() { break; }
        let sound = trim(&read_wav(&path)?).to_vec();
        samples.push(Sample { word: e.word(&sound), sound });
    }
    Phrase::build(e, &samples)
}

pub fn write_wav(path: &Path, x: &[f32]) -> Result<()> {
    let size = x.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + x.len() * 2);
    b.extend(b"RIFF"); b.extend((36 + size).to_le_bytes()); b.extend(b"WAVEfmt "); b.extend(16u32.to_le_bytes());
    b.extend(1u16.to_le_bytes()); b.extend(1u16.to_le_bytes()); b.extend((RATE as u32).to_le_bytes()); b.extend((RATE as u32 * 2).to_le_bytes());
    b.extend(2u16.to_le_bytes()); b.extend(16u16.to_le_bytes()); b.extend(b"data"); b.extend(size.to_le_bytes());
    for v in x { b.extend(((v * 32767.0).round() as i16).to_le_bytes()); }
    // Beside it, then in its place: never half a recording.
    let part = path.with_extension("wav.part");
    std::fs::write(&part, b)?;
    std::fs::rename(&part, path)
}
pub fn read_wav(path: &Path) -> Result<Vec<f32>> {
    let bad = || Error::new(ErrorKind::InvalidData, "a damaged recording");
    // A sample is a few seconds; anything far bigger is not ours.
    if std::fs::metadata(path)?.len() > 8 << 20 { return Err(bad()); }
    let b = std::fs::read(path)?;
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WAVE" { return Err(bad()); }
    let (mut at, mut channels) = (12, 0);
    while let Some(head) = b.get(at..at + 8) {
        let size = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let body = at.checked_add(8 + size).and_then(|to| b.get(at + 8..to)).ok_or_else(bad)?;
        let word = |i: usize| body.get(i..i + 2).map(|w| u16::from_le_bytes([w[0], w[1]]) as usize);
        match &head[..4] {
            b"fmt " => {
                let rate = body.get(4..8).map(|r| u32::from_le_bytes([r[0], r[1], r[2], r[3]]) as usize);
                channels = word(2).filter(|c| (1..=8).contains(c)).ok_or_else(bad)?;
                if word(0) != Some(1) || word(14) != Some(16) || rate != Some(RATE) { return Err(bad()); }
            }
            b"data" if channels > 0 => {
                return Ok(body.chunks_exact(2 * channels).map(|f| f.chunks_exact(2).map(|s| i16::from_le_bytes([s[0], s[1]]) as f32).sum::<f32>() / (32768.0 * channels as f32)).collect());
            }
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    Err(bad())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{fixture, models, temp};
    use rune_core::settings::Voice;

    fn sample(e: &mut Embedder, name: &str) -> Sample { check(e, &fixture(name), &[]).unwrap() }
    fn enroll(e: &mut Embedder, who: &str) -> Phrase {
        let s: Vec<Sample> = (1..=3).map(|r| sample(e, &format!("pos_{who}_r{r}"))).collect();
        Phrase::build(e, &s).unwrap()
    }
    fn points(p: &Phrase, e: &mut Embedder, x: &[f32]) -> f64 { p.points(&e.word(x), x.len() as f64 / RATE as f64, f64::INFINITY).0 }

    #[test]
    fn stretching_changes_the_length_not_the_pitch() {
        let x: Vec<f32> = (0..16000).map(|i| 0.5 * (std::f32::consts::TAU * 220.0 * i as f32 / 16000.0).sin()).collect();
        for rate in [0.9, 1.1] {
            let y = stretch(&x, rate);
            assert!((y.len() as f64 - 16000.0 / rate).abs() < 2.0);
            let mid = &y[800..y.len() - 800];
            let crossings = mid.windows(2).filter(|w| (w[0] < 0.0) != (w[1] < 0.0)).count();
            assert!((crossings as f64 / 2.0 / (mid.len() as f64 / 16000.0) - 220.0).abs() < 6.0);
        }
        assert!(stretch(&[], 0.9).is_empty() && trim(&[]).is_empty());
    }

    #[test]
    fn a_phrase_is_known_in_other_tones_and_talk_is_not() {
        let e = &mut Embedder::load(&models()).unwrap();
        for who in ["en_v1", "ar_v2"] {
            let p = enroll(e, who);
            assert!(p.spread > 0.0 && p.spread < TIGHT, "{}", p.spread);
            for r in [0, 4] {
                let x = fixture(&format!("pos_{who}_r{r}"));
                let mut any = Any(77);
                let mut ways = vec![x.clone(), x.iter().map(|v| v * 0.1).collect(), x.iter().map(|v| (v * 6.0).clamp(-1.0, 1.0)).collect()];
                for _ in 0..12 { ways.push(any.said(trim(&x), p.seconds)); }
                let all: Vec<f64> = ways.iter().map(|y| points(&p, e, y)).collect();
                eprintln!("{who} r{r}: {all:.2?}");
                let line = Voice::default().threshold() + p.stricter();
                // As it is, quietly and loudly said; and nearly every hard copy (another pitch and speed, echo, noise).
                assert!(all[..3].iter().all(|s| *s > line) && all.iter().filter(|s| **s <= line).count() <= 2, "{who} r{r}: {all:?}");
            }
            for name in ["near_v1_1", "near_v1_2", "near_v1_3", "near_v1_4", "near_v1_5", "near_v1_12", "chat_v1_1", "chat_v1_2", "chat_v2_3"] {
                let s = points(&p, e, &fixture(name));
                eprintln!("{who} {name}: {s:.2}");
                assert!(s < Voice::default().threshold() + p.stricter(), "{who} {name}: {s}");
            }
        }
        let mixed = [sample(e, "pos_en_v1_r1"), sample(e, "pos_en_v1_r2"), sample(e, "pos_ar_v2_r1")];
        let (worst, far) = furthest(&mixed);
        assert!(far > DIFFERENT && worst == 2, "{far}");
    }

    #[test]
    fn samples_are_checked() {
        let e = &mut Embedder::load(&models()).unwrap();
        assert_eq!(check(e, &[0.0; 3000], &[]).err(), Some(Problem::Short));
        assert_eq!(check(e, &[], &[]).err(), Some(Problem::Short));
        assert_eq!(check(e, &[fixture("chat_v1_1"), fixture("chat_v1_2")].concat(), &[]).err(), Some(Problem::Long));
        let first = [sample(e, "pos_en_v1_r1")];
        assert!(check(e, &fixture("pos_en_v1_r2"), &first).is_ok());
        assert_eq!(check(e, &fixture("near_v1_4"), &first).err(), Some(Problem::Different));
    }

    #[test]
    fn loose_samples_are_asked_again_twice_then_kept_with_a_warning() {
        let between = (TIGHT + DIFFERENT) / 2.0;
        assert_eq!(verdict(TIGHT, 0), Verdict::Keep);
        assert_eq!([verdict(between, 0), verdict(between, 1), verdict(DIFFERENT + 0.01, 5)], [Verdict::SayAgain; 3]);
        assert_eq!(verdict(between, 2), Verdict::KeepLoose);
        assert!((strength(1.0, 1.0) - 0.6).abs() < 1e-9 && strength(5.0, 1.0) == 1.0 && strength(f64::NEG_INFINITY, 1.0) == 0.0);
    }

    #[test]
    fn samples_are_saved_apart_and_a_damaged_one_is_refused() {
        let e = &mut Embedder::load(&models()).unwrap();
        let dir = temp("samples");
        let s: Vec<Sample> = (0..5).map(|r| sample(e, &format!("pos_en_v1_r{r}"))).collect();
        save(&dir, Action::Shot, &s).unwrap();
        assert!(saved(&dir, Action::Shot) && !saved(&dir, Action::Clip));
        let again = load(&dir, Action::Shot, e).unwrap();
        assert!((again.spread - Phrase::build(e, &s).unwrap().spread).abs() < 5e-3);
        // A phrase from before, of three samples.
        for i in 3..5 { std::fs::remove_file(file(&dir, Action::Shot, i)).unwrap(); }
        assert!(saved(&dir, Action::Shot) && load(&dir, Action::Shot, e).is_ok());
        let path = file(&dir, Action::Shot, 0);
        let good = std::fs::read(&path).unwrap();
        for (at, v) in [(40usize, 0x7FFF_FFF0u32), (16, 0xFFFF_FFF8), (22, 0)] {
            let mut b = good.clone();
            b[at..at + if at == 22 { 2 } else { 4 }].copy_from_slice(&v.to_le_bytes()[..if at == 22 { 2 } else { 4 }]);
            std::fs::write(&path, b).unwrap();
            assert_eq!(read_wav(&path).unwrap_err().kind(), ErrorKind::InvalidData);
        }
        delete(&dir, Action::Shot);
        assert!(!saved(&dir, Action::Shot));
        let _ = std::fs::remove_dir_all(dir);
    }
}
