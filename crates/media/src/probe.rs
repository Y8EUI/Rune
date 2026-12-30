//! Whether an encoder keeps up with the chosen size and frame rate. It is tried for a fifth of a second, once for each card,
//! driver, codec, size and speed; what came out is kept in `encoders.txt`, one "key<tab>value" a line. What is too slow gets a
//! faster preset: size, frame rate, codec and quality stay as they were chosen.
//!
//! The same file remembers a trial under way: one that took the program with it is not made again.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::encoder::{Backend, EncoderConfig, How, Out, VideoEncoder, lock};
use crate::nvenc::{self, Direct, Rung};
use crate::{Gpu, TexturePool};
use rune_core::packet::SECOND;
use rune_core::{info, warn};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::{Interface, Result};

/// How much faster than the clock an encoder must be: a game wants the card at the same time.
const SPARE: f64 = 1.25;
/// Every encoder since 2015 does this much at any speed (1080p at 60).
const EASY: u64 = 1920 * 1080 * 60;
const TRY: Duration = Duration::from_millis(180);
/// In place of a number: the trial has begun.
const BEGUN: &str = "?";
const FINE: &str = "ok";

static FILE: Mutex<()> = Mutex::new(());
fn path() -> std::path::PathBuf { rune_core::paths::local().join("encoders.txt") }
fn read() -> Vec<(String, String)> { std::fs::read_to_string(path()).unwrap_or_default().lines().filter_map(|l| l.split_once('\t')).map(|(k, v)| (k.into(), v.into())).collect() }
fn get(key: &str) -> Option<String> { let _one = lock(&FILE); read().into_iter().find(|l| l.0 == key).map(|l| l.1) }
/// None: forgotten.
fn put(key: &str, value: Option<&str>) {
    let _one = lock(&FILE);
    let mut all = read();
    all.retain(|l| l.0 != key);
    if let Some(v) = value { all.push((key.into(), v.into())); }
    // Older drivers' and sizes' go in time.
    let text: String = all.iter().skip(all.len().saturating_sub(200)).map(|(k, v)| format!("{k}\t{v}\n")).collect();
    let (to, part) = (path(), path().with_extension("part"));
    if let Some(d) = to.parent() { let _ = std::fs::create_dir_all(d); }
    if let Err(e) = std::fs::write(&part, text).and_then(|_| std::fs::rename(&part, &to)) { info!("encoder: {} not written: {e}", to.display()); }
}
/// The card and its driver, by name and version.
fn card(gpu: &Gpu) -> String {
    let v = gpu.device.cast::<IDXGIDevice>().and_then(|d| unsafe { d.GetAdapter()?.CheckInterfaceSupport(&IDXGIDevice::IID) }).unwrap_or(0) as u64;
    format!("{} {}.{}.{}.{}", gpu.name, v >> 48, v >> 32 & 0xFFFF, v >> 16 & 0xFFFF, v & 0xFFFF)
}

/// The first use of NVIDIA's own interface with this driver. Dropped before `passed`: it was refused in an orderly way.
pub(crate) struct Trial { key: String, before: Option<String> }
impl Trial {
    /// None: it is known to work.
    pub fn begin(gpu: &Gpu) -> Option<Trial> {
        let key = format!("direct|{}", card(gpu));
        let before = get(&key);
        if before.as_deref() == Some(FINE) { return None; }
        let n = before.as_deref().and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        put(&key, Some(&(n + 1).to_string()));
        Some(Trial { key, before })
    }
    pub fn passed(mut self) { self.before = Some(FINE.into()); }
}
impl Drop for Trial { fn drop(&mut self) { put(&self.key, self.before.as_deref()); } }
/// How often the program ended in the middle of such a trial.
pub(crate) fn deaths(gpu: &Gpu) -> u32 { get(&format!("direct|{}", card(gpu))).and_then(|v| v.parse().ok()).unwrap_or(0) }

/// The slowest speed from `wish` down that keeps up, and what to say when it is not `wish` itself.
pub(crate) fn rung(gpu: &Arc<Gpu>, c: &EncoderConfig, wish: u8, start: impl Fn(Rung, Out) -> Result<Direct>) -> (Rung, Option<String>) {
    let rungs: Vec<Rung> = nvenc::ladder(wish).collect();
    let (i, note) = choose(gpu, c, "nvenc", rungs.len(), |i| rungs[i].to_string(), |i, out| start(rungs[i], out).map(VideoEncoder::direct));
    (rungs[i], note)
}
/// The same for Media Foundation's three speeds.
pub(crate) fn speed(gpu: &Arc<Gpu>, c: &EncoderConfig) -> (u8, Option<String>) {
    let wish = c.speed.min(2);
    let of = |i: usize| wish - i as u8;
    let (i, note) = choose(gpu, c, "mf", wish as usize + 1, |i| format!("speed {}", of(i)), |i, out| VideoEncoder::start_with(gpu, &EncoderConfig { speed: of(i), ..c.clone() }, How { backend: Some(Backend::Foundation), leisure: true, ..Default::default() }, out));
    (of(i), note)
}
/// The first of `count` ways, the best first, that is fast enough; the last when none is.
fn choose(gpu: &Arc<Gpu>, c: &EncoderConfig, way: &str, count: usize, name: impl Fn(usize) -> String, start: impl Fn(usize, Out) -> Result<VideoEncoder>) -> (usize, Option<String>) {
    let fps = c.fps.0 as f64 / c.fps.1.max(1) as f64;
    let need = fps * SPARE;
    if c.width as u64 * c.height as u64 * c.fps.0 as u64 / c.fps.1.max(1) as u64 <= EASY { return (0, None); }
    let mut pictures = None;
    let mut slowest = String::new();
    for i in 0..count {
        let key = format!("{way}|{}|{:?}{} {}x{} {} B|{}", card(gpu), c.codec, if c.hdr { " HDR" } else { "" }, c.width, c.height, c.b_frames, name(i));
        let rate = match get(&key) {
            // Its trial took the program with it: no second one, and no judgement.
            Some(v) if v == BEGUN => { info!("encoder: {} was never measured to the end", name(i)); return (i, None); }
            Some(v) => v.parse().unwrap_or(0.0),
            None => {
                put(&key, Some(BEGUN));
                if pictures.is_none() { pictures = moving(gpu, c).inspect_err(|e| info!("encoder: nothing to measure with: {e}")).ok(); }
                let once = || pictures.as_ref().ok_or_else(|| E_FAIL.into()).and_then(|p| measure(c, p, |out| start(i, out)));
                let begun = Instant::now();
                // A card that slept runs slower for its first tenths of a second: too slow is said twice.
                let rate = once().and_then(|r| if r >= need { Ok(r) } else { Ok(once()?.max(r)) });
                match rate {
                    Ok(r) => { info!("encoder: {way} {} at {:?} {}x{}: {r:.0} pictures a second, measured in {} ms", name(i), c.codec, c.width, c.height, begun.elapsed().as_millis()); put(&key, Some(&format!("{r:.0}"))); r }
                    // The real start says why, and what comes instead.
                    Err(e) => { info!("encoder: {way} {} not measured: {e}", name(i)); put(&key, None); return (i, None); }
                }
            }
        };
        if rate >= need { return (i, (i > 0).then(|| format!("{} instead of {} for {fps:.0} pictures a second: {slowest}", name(i), name(0)))); }
        if !slowest.is_empty() { slowest.push_str(", "); }
        slowest.push_str(&format!("{} does {rate:.0}", name(i)));
    }
    warn!("encoder: {way} is too slow for {:?} {}x{} at {fps:.0} pictures a second with room to spare at any speed: {slowest}", c.codec, c.width, c.height);
    (count.saturating_sub(1), Some(format!("no speed has room to spare at {fps:.0} pictures a second: {slowest}")))
}

/// Three pictures of slopes with grain in a third of their fields, shifted against each other: something to search and to write.
fn moving(gpu: &Arc<Gpu>, c: &EncoderConfig) -> Result<Vec<crate::PoolTexture>> {
    let (w, h, deep) = (c.width as usize, c.height as usize, c.hdr as usize);
    let format = if c.hdr { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 };
    let pool = TexturePool::new(gpu, c.width, c.height, format, 3);
    let mut seed = 0x2545_F491u32;
    let grain: Vec<u8> = (0..4096).map(|_| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; (seed >> 8 & 31) as u8 }).collect();
    let mut data = vec![0u8; w * h * 3 / 2 << deep];
    let mut all = vec![];
    for n in 0..3usize {
        for (y, row) in data.chunks_exact_mut(w << deep).enumerate() {
            let y = y + n * 6;
            let row_grain = y.wrapping_mul(1597) & 2047;
            // 10 bit samples have their bits at the top: the high byte is enough.
            for (x, v) in row.iter_mut().skip(deep).step_by(1 << deep).enumerate() {
                let x = x + n * 10;
                *v = 64 + ((x + y) >> 6 & 63) as u8 + if (x / 96 + y / 96) % 3 == 0 { grain[row_grain + (x & 2047)] } else { 0 };
            }
        }
        let t = pool.get()?.ok_or(E_FAIL)?;
        let from = gpu.texture(c.width, c.height, format, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_WRITE.0 as u32, Some((&data, (w << deep) as u32)))?;
        unsafe { gpu.context.CopyResource(&*t, &from); }
        all.push(t);
    }
    unsafe { gpu.context.Flush(); }
    Ok(all)
}
/// Pictures a second, by the times they come out once it runs steadily.
fn measure(c: &EncoderConfig, pictures: &[crate::PoolTexture], start: impl FnOnce(Out) -> Result<VideoEncoder>) -> Result<f64> {
    let times = Arc::new(Mutex::new(Vec::with_capacity(512)));
    let to = times.clone();
    let e = start(Box::new(move |_| lock(&to).push(Instant::now())))?;
    let (begun, mut n) = (Instant::now(), 0i64);
    while begun.elapsed() < TRY {
        if !e.wait_room(Duration::from_millis(20))? { continue; }
        // As raw textures: each is read again and again while it is inside, and none is written meanwhile.
        e.submit(&*pictures[n as usize % pictures.len()], n * SECOND * c.fps.1 as i64 / c.fps.0 as i64, 0)?;
        n += 1;
    }
    drop(e);
    let t = lock(&times);
    steady(&t).ok_or_else(|| { info!("encoder: only {} pictures came out", t.len()); E_FAIL.into() })
}
/// The later two thirds, in whole groups of three: P and B pictures take their own time.
fn steady(t: &[Instant]) -> Option<f64> {
    let from = t.len() / 3;
    let all = t.len().checked_sub(from + 1).filter(|n| *n > 0)?;
    let n = if all >= 3 { all / 3 * 3 } else { all };
    Some(n as f64 / t[from + n].duration_since(t[from]).as_secs_f64().max(1e-6))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::packet::Codec;
    #[test]
    fn a_steady_rate_is_read_from_the_times() {
        let t = Instant::now();
        // Slow at first, then a P that takes twice a B's time: 4 units for 3 pictures.
        let mut at = 0;
        let times: Vec<Instant> = (0..60).map(|i| { at += if i < 10 { 20 } else if i % 3 == 0 { 4 } else { 2 }; t + Duration::from_millis(at) }).collect();
        assert!((steady(&times).unwrap() - 375.0).abs() < 1.0, "{:?}", steady(&times));
        assert_eq!((steady(&times[..1]), steady(&[])), (None, None));
    }
    #[test]
    fn what_was_found_is_kept() {
        put("test|a", Some("120"));
        put("test|b", Some(BEGUN));
        assert_eq!((get("test|a").as_deref(), get("test|b").as_deref()), (Some("120"), Some("?")));
        for k in ["test|a", "test|b"] { put(k, None); assert_eq!(get(k), None); }
    }
    #[test]
    fn a_death_in_a_trial_is_remembered() {
        rune_win::com(true);
        crate::startup().unwrap();
        let gpu = Gpu::new(None).unwrap();
        let key = format!("direct|{}", card(&gpu));
        put(&key, None);
        // Refused in an orderly way: nothing stays. A death: the count does. It worked: never tried again.
        drop(Trial::begin(&gpu));
        assert_eq!(deaths(&gpu), 0);
        for n in 1..=2 { std::mem::forget(Trial::begin(&gpu)); assert_eq!(deaths(&gpu), n); }
        Trial::begin(&gpu).unwrap().passed();
        assert!(deaths(&gpu) == 0 && Trial::begin(&gpu).is_none());
        put(&key, None);
    }
    #[test]
    fn the_first_that_keeps_up_is_taken() {
        rune_win::com(true);
        crate::startup().unwrap();
        let gpu = Gpu::new(None).unwrap();
        let c = EncoderConfig { codec: Codec::Hevc, width: 2560, height: 1440, fps: (240, 1), b_frames: 7, ..Default::default() };
        let name = |i: usize| format!("t{i}");
        let key = |i: usize| format!("test|{}|Hevc 2560x1440 7 B|t{i}", card(&gpu));
        let never = |_: usize, _: Out| -> Result<VideoEncoder> { Err(E_FAIL.into()) };
        for (i, v) in ["105", "250", "310"].into_iter().enumerate() { put(&key(i), Some(v)); }
        let (i, note) = choose(&gpu, &c, "test", 3, name, never);
        assert!(i == 2 && note.unwrap().contains("t0 does 105"));
        let (i, note) = choose(&gpu, &EncoderConfig { fps: (60, 1), ..c.clone() }, "test", 3, name, never);
        assert!(i == 0 && note.is_none());
        // Too slow at any speed: the fastest. A trial that never ended: no judgement.
        put(&key(2), Some("200"));
        let (i, note) = choose(&gpu, &c, "test", 3, name, never);
        assert!(i == 2 && note.is_some());
        put(&key(1), Some(BEGUN));
        assert_eq!(choose(&gpu, &c, "test", 3, name, never), (1, None));
        // One that does not start is left to the real start.
        put(&key(0), None);
        assert_eq!(choose(&gpu, &c, "test", 3, name, never), (0, None));
        assert_eq!(get(&key(0)), None);
        for i in 0..3 { put(&key(i), None); }
    }
}
