//! The files' pictures for the compositor: a decoder a lane, each on a thread of its own that works a few frames ahead and
//! sleeps when it is far enough. The export waits for the exact picture; the player takes the newest there is.
use crate::render::{Frame, Frames, Lane};
use rune_core::packet::SECOND;
use rune_media::{Gpu, ReadOptions, VideoInfo, VideoReader};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Result;

/// Frames decoded ahead when the time goes forward.
const AHEAD: usize = 5;
/// What the frames of a stretch played backwards may take on the card.
const BACK_BYTES: u64 = 96 << 20;

/// A picture as the decoder has it: its own memory, given back when `_kept` goes.
pub(crate) struct Raw { texture: ID3D11Texture2D, subresource: u32, pts: i64, duration: i64, _kept: Option<rune_media::Frame> }
/// What decodes a file: Media Foundation's reader (or a test's).
pub(crate) trait Reads {
    fn info(&self) -> &VideoInfo;
    /// The next picture `next` gives is the one shown at `t`.
    fn seek(&mut self, t: i64) -> Result<()>;
    fn next(&mut self) -> Result<Option<Raw>>;
}
impl Reads for VideoReader {
    fn info(&self) -> &VideoInfo { VideoReader::info(self) }
    fn seek(&mut self, t: i64) -> Result<()> { VideoReader::seek(self, t) }
    fn next(&mut self) -> Result<Option<Raw>> {
        Ok(VideoReader::next(self)?.map(|f| Raw { texture: f.texture.clone(), subresource: f.subresource, pts: f.pts, duration: f.duration, _kept: Some(f) }))
    }
}
/// Opens a file; the flag: as upright SDR BGRA.
pub(crate) type Open = Arc<dyn Fn(&Arc<Gpu>, &Path, bool) -> Result<Box<dyn Reads>> + Send + Sync>;

#[derive(Default)]
struct Queue {
    /// In the file's order. The one to show is the last that starts at or before `want`.
    frames: VecDeque<(Arc<Frame>, f64)>,
    want: f64,
    /// Seconds of the file from one drawn picture to the next; under 0: backwards.
    step: f64,
    /// While playing, pictures between two that will be drawn are not kept.
    thin: bool,
    /// Goes up when `want` jumped somewhere the queue does not lead.
    jumps: u64,
    /// The file has no picture after the queue's last.
    ended: bool,
    failed: bool,
    closing: bool,
}
struct Stream {
    lane: Lane,
    file: String,
    shared: Arc<(Mutex<Queue>, Condvar, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
    used: u64,
}
impl Drop for Stream {
    fn drop(&mut self) {
        lock(&self.shared.0).closing = true;
        self.shared.1.notify_all();
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// A number that goes up at every new request: a wait for an older one is given up.
pub type Turn = Arc<AtomicU64>;

pub struct Decoders {
    gpu: Arc<Gpu>,
    open: Open,
    streams: Vec<Stream>,
    round: u64,
    /// Wait for the exact picture.
    pub exact: bool,
    /// Edit seconds between drawn pictures, and how fast the part shown plays: how far apart its pictures are asked for.
    pub step: f64,
    /// Give up waiting when this moves on.
    turn: Option<(Turn, u64)>,
}

/// How many decoders stay open: two parts crossing, four videos, a camera, and the next part getting ready.
const MOST: usize = 8;

impl Decoders {
    pub fn new(gpu: &Arc<Gpu>, exact: bool) -> Decoders {
        Decoders::with(gpu, exact, Arc::new(|gpu, path, bgra| Ok(Box::new(VideoReader::open_with(gpu, path, &ReadOptions { bgra, ..Default::default() })?))))
    }
    pub(crate) fn with(gpu: &Arc<Gpu>, exact: bool, open: Open) -> Decoders { Decoders { gpu: gpu.clone(), open, streams: vec![], round: 0, exact, step: 1. / 60., turn: None } }
    /// Before each picture: `turn` as it is now; when it changes, waiting stops.
    pub fn begin(&mut self, turn: Option<(Turn, u64)>) {
        self.round += 1;
        self.turn = turn;
        let round = self.round;
        self.streams.retain(|s| round - s.used < 600);
        while self.streams.len() > MOST {
            let Some(old) = self.streams.iter().enumerate().filter(|(_, s)| round - s.used > 2).min_by_key(|(_, s)| s.used).map(|(i, _)| i) else { break };
            self.streams.swap_remove(old);
        }
    }
    pub fn close(&mut self) { self.streams.clear(); }

    /// Gets a lane ready to give `at` soon.
    pub fn prepare(&mut self, lane: Lane, file: &str, at: f64) {
        let known = self.streams.iter().any(|s| s.lane == lane && s.file == file);
        // The one that reads up to there goes on itself.
        if !known && self.streams.iter().any(|s| s.file == file && leads(&s.shared.0, at)) { return; }
        if known || self.streams.len() < MOST { let i = self.stream(lane, file, at, false); self.want(i, at); }
    }
    fn stream(&mut self, lane: Lane, file: &str, at: f64, take: bool) -> usize {
        if let Some(i) = self.streams.iter().position(|s| s.lane == lane && s.file == file) { return i; }
        // The same file read on from there, or one nobody uses now: no need to open it again.
        let round = self.round;
        let idle = |s: &Stream| s.file == file && s.used + if take { 1 } else { 3 } <= round;
        let found = self.streams.iter().position(|s| idle(s) && take && leads(&s.shared.0, at)).or_else(|| self.streams.iter().position(|s| idle(s) && s.used + 3 <= round));
        if let Some(i) = found { self.streams[i].lane = lane; self.streams[i].used = round; return i; }
        let shared = Arc::new((Mutex::new(Queue { want: at, step: self.step, ..Queue::default() }), Condvar::new(), Condvar::new()));
        let (gpu, open, path, s) = (self.gpu.clone(), self.open.clone(), PathBuf::from(file), shared.clone());
        let thread = std::thread::Builder::new().name("decode".into()).stack_size(512 << 10).spawn(move || {
            rune_win::com(true);
            // Where a shader cannot read a decoder's kind of picture, the reader makes it BGRA.
            let made = run(&gpu, &open, &path, &s, false).or_else(|e| { rune_core::info!("a video of the edit is read as BGRA: {e}"); run(&gpu, &open, &path, &s, true) });
            if let Err(e) = made { rune_core::warn!("a video of the edit could not be read: {e}"); }
            let mut q = lock(&s.0);
            q.failed = true;
            s.2.notify_all();
        }).ok();
        if thread.is_none() { lock(&shared.0).failed = true; }
        self.streams.push(Stream { lane, file: file.into(), shared, thread, used: round });
        self.streams.len() - 1
    }
    fn want(&mut self, i: usize, at: f64) {
        let s = &mut self.streams[i];
        s.used = self.round;
        let mut q = lock(&s.shared.0);
        let turned = (q.step < 0.) != (self.step < 0.); // the reader stands elsewhere
        q.step = self.step;
        q.thin = !self.exact && self.turn.is_none();
        if q.want != at || turned {
            // Somewhere the queue does not lead: the thread seeks.
            let first = q.frames.front().map(|f| f.0.at);
            let last = q.frames.back().map(|f| f.0.at + f.1);
            let reach = 0.35f64.max(self.step.abs() * AHEAD as f64 * 2.);
            let leads = match (first, last) { (Some(a), Some(b)) => at >= a - 1e-4 && (at < b + reach || q.ended) || (q.step < 0. && at < b && at > a - 0.5), _ => (at - q.want).abs() < 0.05 };
            if !leads || turned { q.jumps += 1; q.frames.clear(); q.ended = false; }
            q.want = at;
            s.shared.1.notify_all();
        }
    }
}
/// The stream's next frames are the ones at `at`.
fn leads(q: &Mutex<Queue>, at: f64) -> bool {
    let q = lock(q);
    !q.failed && q.step > 0. && at >= q.want - 1e-3 && at < q.want + 0.35
}

impl Frames for Decoders {
    fn soon(&mut self, lane: Lane, file: &str, at: f64) { let i = self.stream(lane, file, at, true); self.want(i, at); }
    fn frame(&mut self, lane: Lane, file: &str, at: f64) -> Option<Arc<Frame>> {
        let i = self.stream(lane, file, at, true);
        self.want(i, at);
        let shared = self.streams[i].shared.clone();
        let mut q = lock(&shared.0);
        let until = Instant::now() + Duration::from_secs(if self.exact { 10 } else { 4 });
        let live = !self.exact && self.turn.is_none();
        loop {
            // The last one that starts by then; before the file's first picture, the first.
            let n = q.frames.partition_point(|f| f.0.at <= at + 1e-4);
            let found = if n > 0 { q.frames.get(n - 1) } else { q.frames.front().filter(|_| q.step > 0.) };
            if let Some((f, length)) = found && (live || q.ended || n < q.frames.len() || at < f.at + length) { return Some(f.clone()); }
            if q.failed || (q.ended && q.frames.is_empty()) { return None; }
            // Playing: the first picture is worth a short wait, a late one is not.
            let left = if live { Duration::from_millis(if q.frames.is_empty() { 250 } else { 8 }) } else { until.saturating_duration_since(Instant::now()) };
            if left.is_zero() || self.turn.as_ref().is_some_and(|(t, now)| t.load(Ordering::Acquire) != *now) { return q.frames.back().map(|f| f.0.clone()); }
            let (next, timeout) = shared.2.wait_timeout(q, left.min(Duration::from_millis(if live { 250 } else { 20 }))).unwrap_or_else(|e| e.into_inner());
            q = next;
            if live && timeout.timed_out() { return q.frames.back().map(|f| f.0.clone()); }
        }
    }
}

/// Textures of one kind a shader may read, used again when nobody holds their frame.
struct Pool { gpu: Arc<Gpu>, desc: D3D11_TEXTURE2D_DESC, all: Vec<(ID3D11Texture2D, std::sync::Weak<Frame>)> }
impl Pool {
    fn copy(&mut self, f: &Raw, size: (u32, u32), hdr: bool, rotation: u32) -> Result<Arc<Frame>> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { f.texture.GetDesc(&mut desc); }
        if (desc.Width, desc.Height, desc.Format) != (self.desc.Width, self.desc.Height, self.desc.Format) { self.all.clear(); self.desc = desc; }
        let free = self.all.iter().position(|(_, held)| held.strong_count() == 0);
        let texture = match free {
            Some(i) => self.all.swap_remove(i).0,
            None => {
                let desc = D3D11_TEXTURE2D_DESC { MipLevels: 1, ArraySize: 1, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, CPUAccessFlags: 0, MiscFlags: 0, ..desc };
                let mut t = None;
                unsafe { self.gpu.device.CreateTexture2D(&desc, None, Some(&mut t))?; }
                t.ok_or(E_FAIL)?
            }
        };
        unsafe { self.gpu.context.CopySubresourceRegion(&texture, 0, 0, 0, 0, &f.texture, f.subresource, None); }
        let made = Arc::new(Frame::new(&self.gpu, &texture, size, hdr, rotation, f.pts as f64 / SECOND as f64)?);
        self.all.push((texture, Arc::downgrade(&made)));
        Ok(made)
    }
}

fn run(gpu: &Arc<Gpu>, open: &Open, path: &Path, shared: &(Mutex<Queue>, Condvar, Condvar), bgra: bool) -> Result<()> {
    let mut reader = open(gpu, path, bgra)?;
    let mut info = reader.info().clone();
    if bgra {
        // Upright and SDR already.
        if info.rotation % 180 == 90 { (info.width, info.height) = (info.height, info.width); }
        (info.rotation, info.hdr) = (0, false);
    }
    let length = info.fps.1 as f64 / info.fps.0.max(1) as f64;
    let length = if length > 0. && length < 1. { length } else { 1. / 60. };
    let mut pool = Pool { gpu: gpu.clone(), desc: D3D11_TEXTURE2D_DESC::default(), all: vec![] };
    let back = (BACK_BYTES / (info.width as u64 * info.height as u64 * 3 / 2).max(1)).clamp(6, 30) as usize;
    let ticks = |s: f64| (s.max(0.) * SECOND as f64).round() as i64;
    let mut jumps = u64::MAX; // which jump the reader followed
    loop {
        // What is there to do?
        let (seek, limit, step) = {
            let mut q = lock(&shared.0);
            loop {
                if q.closing { return Ok(()); }
                let forward = q.step >= 0.;
                let (want, step) = (q.want, q.step);
                if q.jumps != jumps {
                    jumps = q.jumps;
                    break (Some(if forward { want } else { (want - back as f64 * length).max(0.) }), want + 1e-4, step);
                }
                if forward {
                    // What was shown goes, but the one that is still on.
                    while q.frames.len() > 1 && q.frames[1].0.at <= want + 1e-4 { q.frames.pop_front(); }
                    let waiting = q.frames.iter().filter(|f| f.0.at > want + 1e-4).count();
                    if waiting < AHEAD && !q.ended { break (None, 0., step); }
                } else {
                    while q.frames.len() > 1 && q.frames.back().is_some_and(|f| f.0.at > want + 2. * length) { q.frames.pop_back(); }
                    let first = q.frames.front().map_or(want, |f| f.0.at);
                    // The stretch before is read while this one still shows.
                    if first > length / 2. && q.frames.len() < back / 2 { break (Some((first - back as f64 * length).max(0.)), first - 1e-4, step); }
                }
                q = shared.1.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        if step < 0. {
            // Backwards: a stretch at a time, read forward up to what is there and put before it.
            reader.seek(ticks(seek.unwrap_or(0.)))?;
            let mut stretch = VecDeque::new();
            while let Some(f) = reader.next()? {
                if f.pts as f64 / SECOND as f64 >= limit || lock(&shared.0).jumps != jumps { break; }
                stretch.push_back((pool.copy(&f, (info.width, info.height), info.hdr, info.rotation)?, length));
                if stretch.len() > back + 2 { stretch.pop_front(); }
            }
            let mut q = lock(&shared.0);
            if q.jumps == jumps {
                while let Some(f) = stretch.pop_back() { q.frames.push_front(f); }
            }
            shared.2.notify_all();
            continue;
        }
        if let Some(to) = seek { reader.seek(ticks(to))?; }
        let Some(f) = reader.next()? else {
            let mut q = lock(&shared.0);
            if q.jumps == jumps { q.ended = true; }
            shared.2.notify_all();
            continue;
        };
        let (at, lasts) = (f.pts as f64 / SECOND as f64, if f.duration > 0 { f.duration as f64 / SECOND as f64 } else { length });
        // Late already, or between two that will be drawn: passed over without a copy.
        let (now, thin) = { let q = lock(&shared.0); (q.want, q.thin) };
        if at + lasts <= now - 1e-4 && seek.is_none() && now - at < 2. { continue; }
        if thin && step > 1.5 * length && at > now && now + ((at - now) / step).ceil() * step >= at + lasts { continue; }
        let made = pool.copy(&f, (info.width, info.height), info.hdr, info.rotation)?;
        drop(f);
        let mut q = lock(&shared.0);
        if q.jumps == jumps { q.frames.push_back((made, lasts)); }
        shared.2.notify_all();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::render::{Compositor, tests::at};
    use rune_core::edit::{Item, Project, Source, Transition, What};
    use rune_core::packet::Ticks;

    /// Six seconds, 60 a second, the n-th picture grey 40 + n mod 160: what the ffmpeg clip of the ignored test holds, made here.
    struct Fake { gpu: Arc<Gpu>, info: VideoInfo, next: i64, slow: Duration }
    const COUNT: i64 = 360;
    fn pts(n: i64) -> Ticks { n * SECOND / 60 }
    impl Reads for Fake {
        fn info(&self) -> &VideoInfo { &self.info }
        fn seek(&mut self, t: i64) -> Result<()> { std::thread::sleep(self.slow * 5); self.next = (0..COUNT).rev().find(|n| pts(*n) <= t).unwrap_or(0); Ok(()) }
        fn next(&mut self) -> Result<Option<Raw>> {
            std::thread::sleep(self.slow);
            if self.next >= COUNT { return Ok(None); }
            let n = self.next;
            self.next += 1;
            let grey = (40 + n % 160) as u8;
            let data = [grey, grey, grey, 255].repeat(16 * 16);
            let desc = D3D11_TEXTURE2D_DESC { Width: 16, Height: 16, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
            let mut t = None;
            unsafe { self.gpu.device.CreateTexture2D(&desc, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as _, SysMemPitch: 64, SysMemSlicePitch: 0 }), Some(&mut t))?; }
            Ok(Some(Raw { texture: t.ok_or(E_FAIL)?, subresource: 0, pts: pts(n), duration: SECOND / 60, _kept: None }))
        }
    }
    pub fn fake(slow_us: u64) -> Open {
        Arc::new(move |gpu, path, _| {
            if path.to_string_lossy().contains("missing") { return Err(E_FAIL.into()); }
            let info = VideoInfo { width: 16, height: 16, rotation: 0, fps: (60, 1), duration: pts(COUNT), hdr: false, format: DXGI_FORMAT_B8G8R8A8_UNORM };
            Ok(Box::new(Fake { gpu: gpu.clone(), info, next: 0, slow: Duration::from_micros(slow_us) }))
        })
    }
    pub fn clip(file: &str) -> Project { Project::new(vec![Source { file: file.into(), seconds: 6., width: 640, height: 360, fps: 60., ..Source::default() }]) }
    pub fn gpu() -> Option<Arc<Gpu>> {
        rune_win::com(true);
        rune_core::log::init("editor-test");
        let _ = rune_media::startup();
        Gpu::new(None).ok()
    }

    /// Steps, jumps, backwards, four times as fast, over cuts: always the picture of the moment, by `grey(n)`.
    fn right_everywhere(gpu: &Arc<Gpu>, p: &Project, mut d: Decoders, off: i32, grey: impl Fn(i64) -> i32) {
        let mut c = Compositor::new(gpu).unwrap();
        let mut look = |p: &Project, d: &mut Decoders, t: f64, step: f64, n: i64| {
            d.begin(None);
            d.step = step;
            let v = at(&c.draw(p, t + 0.004, (64, 36), d).unwrap().pixels(gpu).unwrap(), 64, 0.5, 0.5)[1];
            assert!((v - grey(n)).abs() <= off, "picture {n} at {t}: {v}, not {}", grey(n));
        };
        let s = 1. / 60.;
        for n in 0..100 { look(p, &mut d, n as f64 * s, s, n); }
        for n in [200, 10, 11, 250, 249, 59, 60, 61, 0, 350, 300] { look(p, &mut d, n as f64 * s, s, n); }
        let back = p.with_parts(&[0], |k| k.reversed = true);
        for i in 0..359 { look(&back, &mut d, i as f64 * s, -s, 359 - i); }
        let fast = p.with_parts(&[0], |k| k.speed = 4.);
        for i in 0..80 { look(&fast, &mut d, i as f64 * s, 4. * s, 4 * i); }
        let cut = p.split_at(2.).unwrap().split_at(4.).unwrap().without_parts(&[1], false).unwrap();
        for i in 60..200 { look(&cut, &mut d, i as f64 * s, s, if i < 120 { i } else { i + 120 }); }
    }
    #[test]
    fn the_queue_never_shows_a_wrong_picture() {
        let Some(gpu) = gpu() else { return };
        for slow in [0, 700] { right_everywhere(&gpu, &clip("clip.mp4"), Decoders::with(&gpu, true, fake(slow)), 0, |n| (40 + n % 160) as i32); }
    }
    #[test]
    fn a_missing_file_is_black_and_the_rest_goes_on() {
        let Some(gpu) = gpu() else { return };
        let mut d = Decoders::with(&gpu, true, fake(0));
        let mut c = Compositor::new(&gpu).unwrap();
        let from = Instant::now();
        d.begin(None);
        assert_eq!(at(&c.draw(&clip("missing.mp4"), 1., (64, 36), &mut d).unwrap().pixels(&gpu).unwrap(), 64, 0.5, 0.5), [0; 3]);
        assert!(from.elapsed() < Duration::from_secs(3), "a file that cannot be read is not waited for");
        // Two shots of one file at once, and a video of the same file over them.
        let p = clip("clip.mp4").split_at(2.).unwrap().split_at(4.).unwrap().without_parts(&[1], false).unwrap().with_transition(None, Transition::Wipe);
        let v = rune_core::edit::Video { file: "clip.mp4".into(), from: 1., rect: rune_core::edit::Rect::new(0.4, 0.4, 0.2, 0.2), cut: Default::default(), level: 1., muted: false, fade_in: 0., fade_out: 0., file_seconds: 6., has_sound: false };
        let p = p.with(Item::new(0., 6., What::Video(v)));
        d.begin(None);
        let px = c.draw(&p, 2.104, (640, 360), &mut d).unwrap().pixels(&gpu).unwrap();
        // The cut is at 2 s, six frames ago: on the left picture 126 of the file, on the right 246, in the middle 60 + 246.
        assert!((at(&px, 640, 0.02, 0.5)[0] - (40 + 126)).abs() < 3 && (at(&px, 640, 0.98, 0.5)[0] - (40 + 86)).abs() < 3 && (at(&px, 640, 0.5, 0.5)[0] - (40 + 306 % 160)).abs() < 3, "{:?} {:?} {:?}", at(&px, 640, 0.02, 0.5), at(&px, 640, 0.98, 0.5), at(&px, 640, 0.5, 0.5));
    }
    #[test]
    #[ignore = "needs RUNE_TEST_CLIP (640x360, 60 fps, 6 s, geq=lum='40+mod(N,160)' by ffmpeg) and a Media Foundation that decodes H.264"]
    fn a_real_file_is_right_everywhere() {
        let Ok(file) = std::env::var("RUNE_TEST_CLIP") else { return };
        let Some(gpu) = gpu() else { return };
        right_everywhere(&gpu, &clip(&file), Decoders::new(&gpu, true), 1, |n| ((40 + n % 160 - 16) as f64 * 255. / 219.) as i32);
    }
}
