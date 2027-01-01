//! Pictures in memory, read with Windows's own codecs, and thumbnails read in the background.
use crate::geom::{Vec2, vec2};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Foundation::GENERIC_WRITE;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::core::{Interface, PCWSTR, Result};

pub(crate) struct Inner { pub id: u64, pub w: u32, pub h: u32, px: Mutex<Option<Vec<u8>>>, once: bool }
/// A picture; a clone is the same picture. It is on the graphics card only while something draws it.
#[derive(Clone)]
pub struct Image(pub(crate) Arc<Inner>);
static NEXT: AtomicU64 = AtomicU64::new(1);

impl Image {
    /// Premultiplied BGRA, `w * h * 4` bytes (None: the sizes do not match).
    pub fn from_bgra(w: u32, h: u32, pixels: Vec<u8>) -> Option<Image> { Image::make(w, h, pixels, false) }
    /// `once`: the pixels are dropped as soon as the graphics card has them (a thumbnail, which can be read again).
    fn make(w: u32, h: u32, px: Vec<u8>, once: bool) -> Option<Image> {
        (w > 0 && h > 0 && px.len() as u64 == w as u64 * h as u64 * 4).then(|| Image(Arc::new(Inner { id: NEXT.fetch_add(1, Ordering::Relaxed), w, h, px: Mutex::new(Some(px)), once })))
    }
    pub fn size(&self) -> Vec2 { vec2(self.0.w as f32, self.0.h as f32) }
    pub fn aspect(&self) -> f32 { self.0.w as f32 / self.0.h as f32 }
    /// PNG, JPEG, WebP, BMP, GIF (its first picture)...; no wider than `max_w` pixels (0: as it is).
    pub fn load(path: impl AsRef<Path>, max_w: u32) -> Option<Image> {
        let Pixels { w, h, bgra } = decode(path.as_ref(), max_w).inspect_err(|e| rune_core::warn!("picture {}: {e}", path.as_ref().display())).ok()?;
        Image::from_bgra(w, h, bgra)
    }
    /// The same picture with every pixel (B, G, R, A, premultiplied) put through `f`.
    pub fn map(&self, f: impl Fn([u8; 4]) -> [u8; 4]) -> Option<Image> {
        let px = self.with_pixels(|px| px.as_chunks::<4>().0.iter().flat_map(|p| f(*p)).collect())?;
        Image::from_bgra(self.0.w, self.0.h, px)
    }
    /// The same out of focus, `by` pixels each way: a small picture made so and drawn large is only its light.
    pub fn soft(&self, by: usize) -> Option<Image> {
        let (w, h) = (self.0.w as usize, self.0.h as usize);
        let mut px: Vec<f32> = self.with_pixels(|px| px.iter().map(|p| *p as f32).collect())?;
        // A mean over a line, three times each way: as good as a bell.
        let line = |px: &mut [f32], from: usize, step: usize, n: usize| {
            let old: Vec<f32> = (0..n).map(|i| px[from + i * step]).collect();
            let at = |i: isize| old[i.clamp(0, n as isize - 1) as usize];
            let r = by as isize;
            let mut sum: f32 = (-r..=r).map(at).sum();
            for i in 0..n as isize { px[from + i as usize * step] = sum / (2 * r + 1) as f32; sum += at(i + r + 1) - at(i - r); }
        };
        for _ in 0..3 { for c in 0..4 {
            for y in 0..h { line(&mut px, y * w * 4 + c, 4, w); }
            for x in 0..w { line(&mut px, x * 4 + c, w * 4, h); }
        } }
        Image::from_bgra(self.0.w, self.0.h, px.into_iter().map(|p| p.round().clamp(0.0, 255.0) as u8).collect())
    }
    pub(crate) fn with_pixels<R>(&self, f: impl FnOnce(&[u8]) -> R) -> Option<R> { self.0.px.lock().unwrap().as_deref().map(f) }
    pub(crate) fn uploaded(&self) { if self.0.once { *self.0.px.lock().unwrap() = None; } }
}
impl Inner { pub fn has_pixels(&self) -> bool { self.px.lock().unwrap().is_some() } }

/// A picture's pixels, premultiplied BGRA: what a thumbnail's loader gives.
pub struct Pixels { pub w: u32, pub h: u32, pub bgra: Vec<u8> }

fn wic() -> Result<IWICImagingFactory> {
    rune_win::com(true); // a thread that has an apartment keeps it
    unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
}
/// Reads a picture file, no wider than `max_w` (0: as it is). Any thread.
pub fn decode(path: &Path, max_w: u32) -> Result<Pixels> {
    unsafe {
        let f = wic()?;
        let d = f.CreateDecoderFromFilename(PCWSTR(rune_win::wide(path).as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let mut s: IWICBitmapSource = d.GetFrame(0)?.cast()?;
        let (mut w, mut h) = (0, 0);
        s.GetSize(&mut w, &mut h)?;
        if max_w > 0 && w > max_w {
            h = ((h as u64 * max_w as u64 / w as u64) as u32).max(1);
            w = max_w;
            let sc = f.CreateBitmapScaler()?;
            sc.Initialize(&s, w, h, WICBitmapInterpolationModeFant)?;
            s = sc.cast()?;
        }
        if w as u64 * h as u64 > 100_000_000 { return Err(windows::Win32::Foundation::E_OUTOFMEMORY.into()); }
        let c = f.CreateFormatConverter()?;
        c.Initialize(&s, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        c.CopyPixels(std::ptr::null(), w * 4, &mut bgra)?;
        Ok(Pixels { w, h, bgra })
    }
}
pub(crate) fn write_png(path: &Path, w: u32, h: u32, bgra: &[u8]) -> Result<()> {
    unsafe {
        let f = wic()?;
        let s = f.CreateStream()?;
        s.InitializeFromFilename(PCWSTR(rune_win::wide(path).as_ptr()), GENERIC_WRITE.0)?;
        let e = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        e.Initialize(&s, WICBitmapEncoderNoCache)?;
        let mut fr = None;
        e.CreateNewFrame(&mut fr, std::ptr::null_mut())?;
        let fr = fr.ok_or(windows::Win32::Foundation::E_FAIL)?;
        fr.Initialize(None)?;
        fr.SetSize(w, h)?;
        let mut fmt = GUID_WICPixelFormat32bppBGRA;
        fr.SetPixelFormat(&mut fmt)?;
        fr.WritePixels(h, w * 4, bgra)?;
        fr.Commit()?;
        e.Commit()
    }
}

type Job = (u64, Box<dyn FnOnce() -> Option<Pixels> + Send>);
#[derive(Default)]
struct Queue { jobs: Vec<Job>, done: Vec<(u64, Option<Pixels>)>, workers: usize, idle: usize }
struct Shared { q: Mutex<Queue>, more: Condvar, wake: crate::window::Waker }
enum Thumb { Loading, Ready(Image), None }
/// Pictures by key, read on two threads that end when there is nothing left to read; the newest asked is read first.
pub(crate) struct Thumbs { all: HashMap<u64, (Thumb, u64)>, shared: Arc<Shared>, tick: u64, budget: usize }

impl Thumbs {
    pub fn new(wake: crate::window::Waker) -> Thumbs {
        Thumbs { all: HashMap::new(), shared: Arc::new(Shared { q: Default::default(), more: Condvar::new(), wake }), tick: 0, budget: 48 << 20 }
    }
    pub fn new_frame(&mut self) {
        self.tick += 1;
        let done = std::mem::take(&mut self.shared.q.lock().unwrap().done);
        for (k, p) in done {
            let t = p.and_then(|p| Image::make(p.w, p.h, p.bgra, true)).map_or(Thumb::None, Thumb::Ready);
            self.all.insert(k, (t, self.tick));
        }
        let weight = |t: &Thumb| if let Thumb::Ready(i) = t { (i.0.w * i.0.h * 4) as usize } else { 0 };
        let mut sum: usize = self.all.values().map(|(t, _)| weight(t)).sum();
        if sum > self.budget {
            let mut old: Vec<_> = self.all.iter().filter(|(_, (t, used))| weight(t) > 0 && *used + 2 < self.tick).map(|(k, (t, used))| (*used, *k, weight(t))).collect();
            old.sort_unstable();
            for (_, k, w) in old { if sum <= self.budget * 3 / 4 { break; } self.all.remove(&k); sum -= w; }
        }
    }
    /// The window is not seen for long: small pictures, which can be read again, give the card their room back.
    pub fn rest(&mut self) { self.device_lost(); }
    /// The device went away: a picture only the card had is read again.
    pub fn device_lost(&mut self) { self.all.retain(|_, (t, _)| !matches!(t, Thumb::Ready(i) if !i.0.has_pixels())); }
    pub fn forget(&mut self, key: u64) { self.all.remove(&key); }
    /// The picture (None while it is read, or when it cannot be: the second value tells it failed).
    pub fn get(&mut self, key: u64, load: impl FnOnce() -> Option<Pixels> + Send + 'static) -> (Option<Image>, bool) {
        if let Some((t, used)) = self.all.get_mut(&key) {
            *used = self.tick;
            return match t { Thumb::Ready(i) => (Some(i.clone()), false), Thumb::Loading => (None, false), Thumb::None => (None, true) };
        }
        self.all.insert(key, (Thumb::Loading, self.tick));
        let mut q = self.shared.q.lock().unwrap();
        q.jobs.push((key, Box::new(load)));
        if q.idle > 0 { self.shared.more.notify_one(); }
        else if q.workers < 2 {
            q.workers += 1;
            let s = self.shared.clone();
            if std::thread::Builder::new().name("thumbs".into()).stack_size(1 << 20).spawn(move || work(&s)).is_err() { q.workers -= 1; }
        }
        (None, false)
    }
    pub fn busy(&self) -> bool { let q = self.shared.q.lock().unwrap(); !q.done.is_empty() || !q.jobs.is_empty() || q.workers > q.idle }
}
fn work(s: &Shared) {
    use windows::Win32::System::Threading::*;
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
    rune_win::com(true);
    let mut q = s.q.lock().unwrap();
    loop {
        if let Some((k, load)) = q.jobs.pop() {
            drop(q);
            let p = std::panic::catch_unwind(std::panic::AssertUnwindSafe(load)).ok().flatten();
            q = s.q.lock().unwrap();
            q.done.push((k, p));
            s.wake.wake();
            continue;
        }
        q.idle += 1;
        let (g, late) = s.more.wait_timeout(q, std::time::Duration::from_secs(5)).unwrap();
        q = g;
        q.idle -= 1;
        if late.timed_out() && q.jobs.is_empty() { q.workers -= 1; break; }
    }
    drop(q);
    unsafe { CoUninitialize(); }
}
