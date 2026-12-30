//! What the export page asks for, and what the file is then written as.
use super::*;
use crate::packet::Codec;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Format { #[default] H264, Hevc, Av1, Gif }
impl Format {
    pub fn codec(self) -> Option<Codec> { match self { Format::H264 => Some(Codec::H264), Format::Hevc => Some(Codec::Hevc), Format::Av1 => Some(Codec::Av1), Format::Gif => None } }
    pub fn extension(self) -> &'static str { if self == Format::Gif { "gif" } else { "mp4" } }
    /// The rate it needs for the look H.264 has at 1.
    fn share(self) -> f64 { match self { Format::Av1 => 0.65, Format::Hevc => 0.75, _ => 1. } }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Quality { #[default] AsRecorded, High, Balanced, Small, Custom }

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportChoice {
    pub name: String,
    pub folder: PathBuf,
    pub format: Format,
    /// The picture's shorter side (a 9:16 clip's 1080 is its width); 0: the edit's own.
    pub short_side: u32,
    /// 0: the clip's own.
    pub fps: u32,
    pub quality: Quality,
    /// Custom's rate.
    pub mbps: u32,
    /// The most megabytes the file may take; 0: no limit.
    pub max_mb: u32,
    /// Only the end of the edit this long; 0: all of it.
    pub last_seconds: f64,
    /// Writes over a file of that name (else " (2)" is added).
    pub replace: bool,
    /// The picture at this edit second saved beside the clip.
    pub cover: Option<f64>,
}

/// How the file is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExportPlan {
    pub width: u32,
    pub height: u32,
    pub fps: (u32, u32),
    pub avg_kbps: u32,
    pub max_kbps: u32,
    /// The encoder's constant quality (AV1 1-63, others 1-51); none: a steady rate, for a size that must be met.
    pub cq: Option<u32>,
    pub audio_kbps: u32,
    /// Edit seconds written.
    pub seconds: f64,
}

pub const GIF_SECONDS: f64 = 20.;
const GIF_FPS: u32 = 30;
const GIF_SHORT: u32 = 480;

/// The recorder's cap in kbit/s and its AV1 quality for a level, from 2560×1440 at 60 a second.
fn level(q: Quality, format: Format, pixels_a_second: f64) -> (f64, u32) {
    let (cq, kbps) = match q { Quality::AsRecorded | Quality::Custom => (24, 50_000.), Quality::High => (26, 40_000.), Quality::Balanced => (30, 25_000.), Quality::Small => (34, 15_000.) };
    let scale = (pixels_a_second / (2560. * 1440. * 60.)).powf(0.75);
    let codec = match format { Format::Av1 => 1., Format::Hevc => 1.15, _ => 1.5 };
    (lim(kbps * scale * codec, 2000., 300_000.), if format == Format::Av1 { cq } else { cq * 51 / 63 })
}

/// A frame rate as a fraction ("59.94" is 60000/1001).
pub fn fraction(fps: f64) -> (u32, u32) {
    let whole = fps.round().max(1.);
    if (fps - whole * 1000. / 1001.).abs() < 0.004 * whole / 24. && (fps - whole).abs() > 0.004 { return (whole as u32 * 1000, 1001); }
    if (fps - whole).abs() < 0.01 { return (whole as u32, 1); }
    ((fps * 1000.).round().max(1.) as u32, 1000)
}

impl Project {
    /// The frame rate of the clip (the fastest of its files).
    pub fn fps(&self) -> f64 { let f = self.sources.iter().filter(|s| !s.still).map(|s| s.fps).fold(0., f64::max); if f > 1. { lim(f, 1., 480.) } else { 60. } }

    /// `source_kbps`: the whole rate of the clip's file, 0 when not known.
    pub fn export_plan(&self, c: &ExportChoice, source_kbps: u32) -> ExportPlan {
        let gif = c.format == Format::Gif;
        let (w, h) = self.size();
        let short = w.min(h);
        let to = match (c.short_side, gif) { (0, true) => GIF_SHORT, (0, false) => short, (s, true) => s.min(GIF_SHORT), (s, false) => s }.clamp(64, 4320).min(short);
        let even = |v: u32| ((v as f64 * to as f64 / short as f64 / 2.).round() as u32 * 2).max(2);
        let (width, height) = if to == short { (w, h) } else { (even(w), even(h)) };
        let own = self.fps();
        let fps = match (c.fps, gif) { (0, false) => own, (0, true) => own.min(GIF_FPS as f64), (f, g) => own.min(f as f64).min(if g { GIF_FPS as f64 } else { 480. }) };
        let mut seconds = self.output();
        if c.last_seconds > 0. { seconds = seconds.min(c.last_seconds); }
        if gif { seconds = seconds.min(GIF_SECONDS); }

        let (cap, cq) = level(c.quality, c.format, width as f64 * height as f64 * fps);
        let (mut avg, mut max, mut cq) = (cap * 0.5, cap, Some(cq));
        if c.quality == Quality::AsRecorded && source_kbps > 0 {
            // Written again it needs a little more than it had, to look the same.
            let pixels = width as f64 * height as f64 / (w as f64 * h as f64).max(1.);
            avg = avg.max(source_kbps as f64 * 1.15 * pixels.sqrt() * fps / own * c.format.share()).min(cap * 1.5);
            max = max.max(avg * 1.5);
        }
        if c.quality == Quality::Custom && c.mbps > 0 { (avg, max, cq) = (c.mbps.min(500) as f64 * 1000., c.mbps.min(500) as f64 * 1500., None); }
        let mut audio = 192.;
        if c.max_mb > 0 {
            // Two hundredths left for what the encoder misses by and the file's index.
            let all = c.max_mb as f64 * 8000. * 0.97 / seconds.max(0.1);
            audio = [192., 128., 96., 64.].into_iter().find(|a| *a <= all * 0.12).unwrap_or(64.);
            let left = (all - audio).max(100.);
            if left < avg || cq.is_some() { avg = avg.min(left); max = avg * 1.1; cq = None; }
        }
        ExportPlan { width, height, fps: fraction(fps), avg_kbps: avg as u32, max_kbps: max as u32, cq, audio_kbps: audio as u32, seconds }
    }
    /// The mean rate to expect: at constant quality a calm clip needs far less than the encoder may take, as its own file shows.
    pub fn export_kbps(&self, c: &ExportChoice, source_kbps: u32) -> u32 {
        let p = self.export_plan(c, source_kbps);
        if p.cq.is_none() || source_kbps == 0 { return p.avg_kbps; }
        let (w, h) = self.size();
        let less = match c.quality { Quality::High => 0.75, Quality::Balanced => 0.5, Quality::Small => 0.3, _ => 1. };
        let pixels = (p.width as f64 * p.height as f64 / (w as f64 * h as f64).max(1.)).sqrt() * (p.fps.0 as f64 / p.fps.1.max(1) as f64 / self.fps()).min(1.);
        p.avg_kbps.min((source_kbps as f64 * 1.15 * less * pixels * c.format.share()).max(100.) as u32)
    }
    /// A rough size in bytes, for the page.
    pub fn export_bytes(&self, c: &ExportChoice, source_kbps: u32) -> u64 {
        let p = self.export_plan(c, source_kbps);
        if c.format == Format::Gif { return (p.seconds * 1_500_000. * (p.width * p.height) as f64 / (854. * 480.)) as u64; }
        let bytes = ((self.export_kbps(c, source_kbps) + p.audio_kbps) as f64 * 125. * p.seconds) as u64;
        if c.max_mb > 0 { bytes.min(c.max_mb as u64 * 1_000_000) } else { bytes }
    }
    /// Shorter sides to offer (0: the edit's own), then the usual ones under it.
    pub fn export_sizes(&self) -> Vec<u32> { let (w, h) = self.size(); [0, 2160, 1440, 1080, 720, 480].into_iter().filter(|s| *s < w.min(h)).collect() }
    pub fn export_rates(&self) -> Vec<u32> { [0, 120, 60, 30].into_iter().filter(|f| (*f as f64) + 1. < self.fps()).collect() }
    /// The stretch to copy as it is (file, from, to), when nothing asks for a new picture.
    pub fn copies(&self, c: &ExportChoice, source: Codec) -> Option<(usize, f64, f64)> {
        let kept = c.short_side == 0 && c.fps == 0 && c.max_mb == 0 && c.last_seconds == 0. && c.quality == Quality::AsRecorded && c.format.codec() == Some(source);
        if kept { self.plain_cut() } else { None }
    }
}

impl ExportChoice {
    /// The file it goes to: the name made safe for Windows, a number added where one of that name is and must stay.
    pub fn target(&self, fallback: &str) -> PathBuf {
        let clean: String = self.name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).collect();
        let clean = clean.trim().trim_end_matches(['.', ' ']);
        let stem = clean.split('.').next().unwrap_or("").to_ascii_uppercase();
        let device = matches!(&stem[..], "CON" | "PRN" | "AUX" | "NUL") || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
        let name: String = if clean.is_empty() || device { fallback.into() } else { clean.chars().take(150).collect() };
        let file = |n: u32| self.folder.join(if n < 2 { format!("{name}.{}", self.format.extension()) } else { format!("{name} ({n}).{}", self.format.extension()) });
        if self.replace { file(1) } else { (1..10_000).map(file).find(|f| !f.exists()).unwrap_or_else(|| file(1)) }
    }
}
