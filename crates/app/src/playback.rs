//! A clip playing: one thread decodes pictures a few ahead, one the sound, and the sound device's clock is the time.
//! The window asks which picture is due. Paused, both threads sleep and the device is closed.
use rune_core::edit::dsp::Tempo;
use rune_core::packet::{SECOND, Ticks};
use rune_core::{info, warn};
use rune_media::{AudioOut, AudioReader, Frame, Gpu, RATE, ReadOptions, VideoInfo, VideoReader};
use rune_uikit::{Texture, Waker};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11VideoDevice};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Interface, Result};

/// Pictures decoded ahead: the decoder has only a few of its own.
const AHEAD: usize = 4;
/// Sound made ahead, in frames.
const SOUND_AHEAD: usize = RATE as usize / 4;

/// What gives the pictures and the sound of a file: Media Foundation's readers, or a test's own.
trait Film { type Pic: Pic; fn info(&self) -> VideoInfo; fn seek(&mut self, t: Ticks) -> Result<()>; fn next(&mut self) -> Result<Option<Self::Pic>>; }
trait Pic: Send + 'static { fn pts(&self) -> Ticks; fn long(&self) -> Ticks; }
trait Sound { fn seek(&mut self, t: Ticks) -> Result<()>; fn read(&mut self, out: &mut Vec<f32>) -> Result<bool>; }
impl Pic for Frame { fn pts(&self) -> Ticks { self.pts } fn long(&self) -> Ticks { self.duration } }
impl Film for VideoReader {
    type Pic = Frame;
    fn info(&self) -> VideoInfo {
        let mut i = VideoReader::info(self).clone();
        // The reader's own BGRA pictures are upright and SDR already.
        if i.format == DXGI_FORMAT_B8G8R8A8_UNORM {
            if i.rotation % 180 != 0 { (i.width, i.height) = (i.height, i.width); }
            (i.rotation, i.hdr) = (0, false);
        }
        i
    }
    fn seek(&mut self, t: Ticks) -> Result<()> { VideoReader::seek(self, t) }
    fn next(&mut self) -> Result<Option<Frame>> { VideoReader::next(self) }
}
impl Sound for AudioReader {
    fn seek(&mut self, t: Ticks) -> Result<()> { AudioReader::seek(self, t) }
    fn read(&mut self, out: &mut Vec<f32>) -> Result<bool> { AudioReader::read(self, out) }
}

struct State<P> {
    quit: bool,
    playing: bool,
    speed: f64,
    /// Where the time was last counted from; `turn` counts that, `cut` the jumps of the pictures: nothing from before one is
    /// used after it. Going on after a pause, another speed or track start the sound anew, not the pictures.
    from: Ticks,
    turn: u64,
    cut: u64,
    frames: VecDeque<P>,
    pictures_done: bool,
    info: Option<VideoInfo>,
    failed: bool,
    /// Which sound track; None: the first is not opened (a file without sound).
    track: usize,
}
struct Shared<P> { s: Mutex<State<P>>, stir: Condvar, sound: Mutex<VecDeque<f32>>, waker: Waker }
impl<P> Shared<P> {
    fn state(&self) -> MutexGuard<'_, State<P>> { self.s.lock().unwrap_or_else(|e| e.into_inner()) }
    fn sound(&self) -> MutexGuard<'_, VecDeque<f32>> { self.sound.lock().unwrap_or_else(|e| e.into_inner()) }
    fn change<R>(&self, f: impl FnOnce(&mut State<P>) -> R) -> R { let r = f(&mut self.state()); self.stir.notify_all(); r }
}

pub struct Player<P> {
    shared: Arc<Shared<P>>,
    out: Option<AudioOut>,
    threads: Vec<JoinHandle<()>>,
    shown: Option<P>,
    serial: u64,
    /// The picture asked for by the last seek is not there yet.
    waiting: bool,
}
pub type Playback = Player<Frame>;
impl Playback {
    pub fn open(device: &ID3D11Device, path: &Path, waker: Waker) -> Playback {
        crate::clips::media();
        let (gpu, film, sound) = (Gpu::of(device), path.to_path_buf(), path.to_path_buf());
        // HDR looks right only through Rune's own shader, and a card without a video engine draws no video format.
        let how = ReadOptions { bgra: device.cast::<ID3D11VideoDevice>().is_err(), tone: true, fit: None };
        Player::start(waker, move || VideoReader::open_with(&gpu?, &film, &how), move |track| AudioReader::open(&sound, track))
    }
    /// The picture to show now, and how many milliseconds until the next is due (None: nothing is coming by itself).
    pub fn picture(&mut self) -> (Option<Texture>, Option<f64>) {
        let next = self.advance();
        let hdr = self.info().is_some_and(|i| i.hdr);
        (self.shown.as_ref().map(|f| Texture { texture: f.texture.clone(), slice: f.subresource, serial: self.serial, hdr }), next)
    }
}
#[allow(private_bounds)]
impl<P: Pic> Player<P> {
    fn start<F: Film<Pic = P>, S: Sound>(waker: Waker, film: impl FnOnce() -> Result<F> + Send + 'static, mut track: impl FnMut(usize) -> Result<S> + Send + 'static) -> Player<P> {
        let state = State { quit: false, playing: false, speed: 1.0, from: 0, turn: 0, cut: 0, frames: VecDeque::new(), pictures_done: false, info: None, failed: false, track: 0 };
        let shared = Arc::new(Shared { s: Mutex::new(state), stir: Condvar::new(), sound: Default::default(), waker });
        let mut threads = vec![];
        let mut start = |name: &str, f: Box<dyn FnOnce() + Send>| match std::thread::Builder::new().name(name.into()).spawn(f) { Ok(t) => threads.push(t), Err(e) => warn!("player: {e}") };
        let s = shared.clone();
        start("player pictures", Box::new(move || pictures(&s, film)));
        let s = shared.clone();
        start("player sound", Box::new(move || sound(&s, &mut track)));
        let s = shared.clone();
        // Never waits for a file: what is not there yet is silence, and the clock stands meanwhile.
        let out = AudioOut::open(None, Box::new(move |to: &mut [f32]| {
            let mut q = s.sound();
            let n = q.len().min(to.len()) & !1;
            for (t, v) in to.iter_mut().zip(q.drain(..n)) { *t = v; }
            drop(q);
            if n > 0 { s.stir.notify_all(); }
            n / 2
        })).inspect_err(|e| warn!("player: {e}")).ok();
        Player { shared, out, threads, shown: None, serial: 0, waiting: true }
    }

    pub fn info(&self) -> Option<VideoInfo> { self.shared.state().info.clone() }
    pub fn failed(&self) -> bool { self.shared.state().failed }
    pub fn duration(&self) -> Ticks { self.shared.state().info.as_ref().map_or(0, |i| i.duration) }
    pub fn playing(&self) -> bool { self.shared.state().playing }
    pub fn speed(&self) -> f64 { self.shared.state().speed }
    pub fn track(&self) -> usize { self.shared.state().track }

    pub fn time(&self) -> Ticks {
        let s = self.shared.state();
        if !s.playing { return s.from; }
        let end = s.info.as_ref().map_or(Ticks::MAX, |i| i.duration);
        (s.from + (self.out.as_ref().map_or(0, |o| o.position()) as f64 * s.speed) as Ticks).min(end)
    }
    /// Everything goes on from `t`.
    fn start_at(&mut self, t: Ticks, jump: bool, more: impl FnOnce(&mut State<P>)) {
        self.shared.change(|s| {
            let end = s.info.as_ref().map_or(Ticks::MAX, |i| (i.duration - i.duration.min(SECOND / 30)).max(0));
            s.from = t.clamp(0, end);
            s.turn += 1;
            if jump { s.cut += 1; s.frames.clear(); s.pictures_done = false; }
            more(s);
            // Still under the lock: the sound thread puts nothing new in before what is old is gone.
            self.shared.sound().clear();
            if let Some(o) = &self.out { o.flush(); }
        });
        self.waiting |= jump;
    }
    pub fn seek(&mut self, t: Ticks) { self.start_at(t, true, |_| {}); }
    pub fn play(&mut self) {
        if self.playing() { return; }
        let at = self.time();
        let end = self.duration();
        let over = end > 0 && at >= end - SECOND / 10;
        self.start_at(if over { 0 } else { at }, over, |s| s.playing = true);
        if let Some(o) = &self.out { o.play(); }
    }
    pub fn pause(&mut self) {
        if !self.playing() { return; }
        let at = self.time();
        if let Some(o) = &self.out { o.pause(); }
        // The picture that shows stays; the next ones are those after it.
        self.shared.change(|s| { s.playing = false; s.from = at; });
    }
    /// The next picture or the one before, paused.
    pub fn step(&mut self, on: bool) {
        self.pause();
        let long = self.info().map_or(SECOND / 60, |i| SECOND * i.fps.1.max(1) as i64 / i.fps.0.max(1) as i64);
        let (at, d) = self.shown.as_ref().map_or((self.time(), long), |f| (f.pts(), if f.long() > 0 { f.long() } else { long }));
        // Into the middle of the picture, so rounding never lands beside it.
        self.seek(if on { at + d + d / 2 } else { at - d / 2 });
    }
    pub fn set_speed(&mut self, speed: f64) { let at = self.time(); self.start_at(at, false, |s| s.speed = speed.clamp(0.1, 4.0)); }
    pub fn set_track(&mut self, track: usize) { let at = self.time(); self.start_at(at, false, |s| s.track = track); }
    pub fn set_volume(&self, v: f32) { if let Some(o) = &self.out { o.set_volume(v); } }
    pub fn ended(&self) -> bool { let d = self.duration(); d > 0 && self.playing() && self.time() >= d - SECOND / 200 }

    /// Goes to the picture that is due.
    fn advance(&mut self) -> Option<f64> {
        let now = self.time();
        let mut s = self.shared.state();
        let mut took = false;
        if self.waiting && let Some(f) = s.frames.pop_front() { self.shown = Some(f); self.waiting = false; took = true; }
        if s.playing && !self.waiting { while s.frames.front().is_some_and(|f| f.pts() <= now) { self.shown = s.frames.pop_front(); took = true; } }
        let next = s.playing.then(|| match s.frames.front() { Some(f) => (f.pts() - now) as f64 / 10_000.0 / s.speed, None if s.pictures_done => 30.0, None => 250.0 });
        drop(s);
        if took { self.serial += 1; self.shared.stir.notify_all(); }
        next
    }
    /// The time of the picture that shows.
    pub fn shown_at(&self) -> Option<Ticks> { self.shown.as_ref().map(|f| f.pts()) }
}
impl<P> Drop for Player<P> { fn drop(&mut self) {
        self.shared.change(|s| { s.quit = true; s.frames.clear(); });
        self.out = None;
        for t in self.threads.drain(..) { let _ = t.join(); }
    } }

fn pictures<F: Film>(sh: &Shared<F::Pic>, open: impl FnOnce() -> Result<F>) {
    rune_win::com(true);
    let fail = |e: windows::core::Error| { info!("player: {e}"); sh.state().failed = true; sh.waker.wake(); };
    let mut r = match open() { Ok(r) => r, Err(e) => return fail(e) };
    sh.change(|s| s.info = Some(r.info()));
    sh.waker.wake();
    let mut cut = 0;
    let mut errors = 0;
    loop {
        let to = {
            let mut s = sh.state();
            while !s.quit && s.cut == cut && (s.pictures_done || s.frames.len() >= AHEAD) { s = sh.stir.wait(s).unwrap_or_else(|e| e.into_inner()); }
            if s.quit { return; }
            (s.cut != cut).then(|| { cut = s.cut; s.from })
        };
        if let Some(t) = to && let Err(e) = r.seek(t) { info!("player: {e}"); }
        let next = r.next();
        let mut s = sh.state();
        if s.cut != cut { continue; }
        match next {
            Ok(Some(f)) => {
                errors = 0;
                // The window waits for this one: the first after a jump, or one that comes late.
                let awaited = s.frames.is_empty();
                s.frames.push_back(f);
                drop(s);
                if awaited { sh.waker.wake(); }
            }
            Ok(None) => { s.pictures_done = true; drop(s); sh.waker.wake(); }
            Err(e) => {
                s.pictures_done = true;
                drop(s);
                errors += 1;
                // A broken place in the file: it shows what it has. Nothing at all: it cannot be played.
                if errors > 3 { return fail(e); }
                info!("player: {e}");
                sh.waker.wake();
            }
        }
    }
}

/// The decoded sound around the place being played, for the tempo's looks back and ahead.
struct Source<S> { reader: Option<S>, first: i64, data: Vec<f32>, ended: bool }
impl<S: Sound> Source<S> {
    fn read(&mut self, at: i64, to: &mut [f32]) {
        let n = (to.len() / 2) as i64;
        if let Some(r) = &mut self.reader { while !self.ended && self.first + (self.data.len() as i64 / 2) < at + n { match r.read(&mut self.data) { Ok(true) => {} Ok(false) => self.ended = true, Err(e) => { info!("player sound: {e}"); self.ended = true; } } } }
        for (i, f) in to.chunks_exact_mut(2).enumerate() {
            let k = at + i as i64 - self.first;
            let v = if k >= 0 { self.data.get(k as usize * 2..k as usize * 2 + 2) } else { None };
            f.copy_from_slice(v.unwrap_or(&[0.0, 0.0]));
        }
        // What lies well behind is let go, now and then.
        let old = (at - RATE as i64 / 10 - self.first).clamp(0, self.data.len() as i64 / 2);
        if old > RATE as i64 { self.data.drain(..old as usize * 2); self.first += old; }
    }
}
fn sound<P, S: Sound>(sh: &Shared<P>, open: &mut dyn FnMut(usize) -> Result<S>) {
    rune_win::com(true);
    let mut turn = u64::MAX;
    let mut opened = usize::MAX;
    let mut src = Source { reader: None, first: 0, data: vec![], ended: false };
    let mut tempo = Tempo::new();
    let mut out = vec![0f32; Tempo::HOP * 2];
    let mut made = 0u64;
    loop {
        let (from, speed, track, fresh) = {
            let mut s = sh.state();
            loop {
                if s.quit { return; }
                if s.playing && (s.turn != turn || sh.sound().len() < SOUND_AHEAD * 2) { break; }
                s = sh.stir.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            let fresh = s.turn != turn;
            turn = s.turn;
            (s.from, s.speed, s.track, fresh)
        };
        if fresh {
            if track != opened { opened = track; src.reader = open(track).inspect_err(|e| info!("player sound: {e}")).ok(); }
            // From a little before, where the tempo looks back.
            src.first = (from as i128 * RATE as i128 / SECOND as i128) as i64;
            src.data.clear();
            src.ended = src.reader.as_mut().is_some_and(|r| r.seek(from).is_err());
            tempo = Tempo::new();
            made = 0;
        }
        let start = from as f64 * RATE as f64 / SECOND as f64;
        let at = start + made as f64 * speed;
        if speed == 1.0 { src.read(at.round() as i64, &mut out); } else { tempo.hop(at, &mut |a, b| src.read(a, b), &mut out); }
        made += Tempo::HOP as u64;
        // Under the state's lock, so a seek between never gets sound from before it.
        let s = sh.state();
        if s.turn == turn { sh.sound().extend(&out); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// Ten seconds at 50 pictures a second, slow to seek as a real decoder is; its sound says where it is from.
    struct Fake { at: i64 }
    struct Shot(i64);
    const EACH: Ticks = SECOND / 50;
    impl Pic for Shot { fn pts(&self) -> Ticks { self.0 * EACH } fn long(&self) -> Ticks { EACH } }
    impl Film for Fake {
        type Pic = Shot;
        fn info(&self) -> VideoInfo { VideoInfo { width: 16, height: 16, rotation: 0, fps: (50, 1), duration: 10 * SECOND, hdr: false, format: Default::default() } }
        fn seek(&mut self, t: Ticks) -> Result<()> { std::thread::sleep(Duration::from_millis(15)); self.at = t / EACH; Ok(()) }
        fn next(&mut self) -> Result<Option<Shot>> { std::thread::sleep(Duration::from_millis(2)); self.at += 1; Ok((self.at <= 500).then_some(Shot(self.at - 1))) }
    }
    struct Tone(i64);
    impl Sound for Tone {
        fn seek(&mut self, t: Ticks) -> Result<()> { self.0 = t * RATE as i64 / SECOND; Ok(()) }
        fn read(&mut self, out: &mut Vec<f32>) -> Result<bool> { for i in 0..1024 { let v = ((self.0 + i) as f32 * 0.05).sin(); out.extend([v, v]); } self.0 += 1024; Ok(self.0 < 10 * RATE as i64) }
    }
    fn player() -> Player<Shot> {
        let ui = rune_uikit::Stage::new(10.0, 10.0, 1.0, Default::default()).unwrap();
        Player::start(ui.ui.waker(), || Ok(Fake { at: 0 }), |_| Ok(Tone(0)))
    }
    /// Asks for pictures as the window does, for so long; the last one's time in seconds.
    fn watch(p: &mut Player<Shot>, ms: u64) -> f64 {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) { p.advance(); std::thread::sleep(Duration::from_millis(3)); }
        p.shown_at().map_or(-1.0, |t| t as f64 / SECOND as f64)
    }
    #[test]
    fn plays_seeks_steps_and_ends() {
        let mut p = player();
        assert_eq!(watch(&mut p, 200), 0.0, "the first picture shows by itself");
        p.play();
        let a = watch(&mut p, 800);
        assert!((0.3..=0.9).contains(&a), "played to {a}, the clock at {}, {} ahead", p.time(), p.shared.sound().len());
        // Together with the clock.
        assert!((p.time() as f64 / SECOND as f64 - a).abs() < 0.15, "{} {a}", p.time());
        p.pause();
        let b = watch(&mut p, 150);
        assert_eq!(watch(&mut p, 150), b, "stands while paused");
        p.seek(5 * SECOND);
        assert_eq!(watch(&mut p, 150), 5.0);
        p.step(true);
        assert_eq!(watch(&mut p, 120), 5.02);
        p.step(false);
        p.step(false);
        watch(&mut p, 120);
        p.step(false);
        assert_eq!(watch(&mut p, 120), 4.98);
        p.set_speed(2.0);
        p.play();
        let c = watch(&mut p, 900);
        assert!((5.9..=7.0).contains(&c), "twice as fast: {c}");
        // A drag along the bar: many seeks, the last one counts.
        for i in 0..40 { p.seek(i * SECOND / 5); p.advance(); }
        p.pause();
        p.seek(9 * SECOND);
        assert_eq!(watch(&mut p, 200), 9.0);
        p.set_speed(1.0);
        p.seek(97 * SECOND / 10);
        p.play();
        watch(&mut p, 700);
        assert!(p.ended() && p.shown_at() == Some(499 * EACH), "{:?}", p.shown_at());
        p.pause();
        p.play();
        let d = watch(&mut p, 400);
        assert!(d < 0.6, "from the start again: {d}");
        let t = Instant::now();
        drop(p);
        assert!(t.elapsed() < Duration::from_millis(500));
    }
}
