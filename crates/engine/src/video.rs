//! The picture thread: once per output picture it takes the newest the source has, scales and converts it on the card, draws
//! the pointer and the camera on it and hands it to the encoder. The rate is exact: a moment with nothing new sends the last
//! picture again, and one that was missed is made up for, so a file has its seconds times its rate in pictures. The size is
//! the chosen one whatever the source turns into.
use crate::black::{self, Do, Watch};
use crate::camera::{self, Camera};
use crate::capture::{self, Look, Shown, Source};
use crate::displays::{self, Screen};
use crate::paint::{CameraLook, Painter};
use crate::perf;
use crate::preview::Preview;
use crate::shot;
use rune_core::packet::{Packet, SECOND, Ticks, TrackInfo};
use rune_core::settings::{self, CameraLayout, CameraShape};
use rune_core::{info, warn};
use rune_media::{Colour, Converter, EncoderConfig, Gpu, How, PoolTexture, TexturePool, VideoEncoder};
use rune_win::now;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::Win32::System::Threading::*;
use windows::core::{Error, Result};

pub struct Config {
    pub screen: Screen,
    /// A window instead of the screen.
    pub window: Option<isize>,
    /// The screen hangs on another card than this session's.
    pub elsewhere: bool,
    pub cursor: bool,
    pub colours: f32,
    pub camera: settings::Camera,
    /// The same encoding asked for in different words, the best first; the first that starts is used.
    pub encoders: Vec<EncoderConfig>,
    /// The chosen encoder speed: NVENC's p1 to p5.
    pub preset: u8,
    /// The camera's own file, when it is asked for: its size comes with its first picture.
    pub camera_file: Option<EncoderConfig>,
}
pub type Out = Box<dyn FnMut(Packet) + Send>;
/// Makes the way for an encoder's packets; asked again for each encoder that is tried.
pub type MakeOut = Box<dyn Fn(Track, Which) -> Out + Send>;
/// Reads an encoder's track, known in full with its first packet.
pub type Track = Box<dyn Fn() -> TrackInfo + Send>;
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Which { Main, Camera }

pub enum Cmd {
    Window(Option<isize>),
    Screen(Box<Screen>),
    Camera(settings::Camera),
    Cursor(bool),
    /// Stronger colours in the recording, 0 to 1.
    Colours(f32),
    Key,
    /// How much to hold back (`lag::Ease`).
    Ease(u8),
    Shot(mpsc::Sender<Result<shot::Raw>>),
    /// The window looks at what is recorded.
    Preview,
    /// The other way to copy the screen, or the usual one (the self-test's).
    Other(bool),
    Stop,
}
/// Counted since the start.
#[derive(Default)]
pub struct Stats {
    /// Pictures there should have been, and those given to the encoder.
    pub due: AtomicU64, pub sent: AtomicU64,
    /// Moments that got a repeat because this thread or the encoder came late, and those given up (seconds behind).
    pub late: AtomicU64, pub lost: AtomicU64,
    /// Of those sent, the ones that showed something new.
    pub fresh: AtomicU64,
    pub picture: AtomicBool,
    pub camera_silent: AtomicBool,
    /// The window asked for gives no picture: the screen shows instead.
    pub window_gone: AtomicBool,
    pub fps_milli: AtomicU32,
    pub preview: Mutex<Option<rune_core::ipc::Preview>>,
    /// How often the thread woke.
    pub wakes: AtomicU64,
}
struct Shared { wake: HANDLE, cmds: Mutex<Vec<Cmd>>, stats: Stats }
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}
impl Drop for Shared { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.wake); } } }

#[derive(Clone, Debug)]
pub struct Started {
    pub encoder: String,
    /// Which way to it, and how it works.
    pub detail: String,
    pub config: EncoderConfig,
}

pub struct Video { shared: Arc<Shared>, thread: Option<JoinHandle<()>> }
impl Video {
    /// `ended` is called when the thread ends by itself: the device is lost or the encoder failed.
    pub fn start(gpu: Arc<Gpu>, config: Config, out: MakeOut, ended: Box<dyn FnOnce(Error) + Send>) -> Result<(Video, Started)> {
        let shared = Arc::new(Shared { wake: unsafe { CreateEventW(None, false, false, None)? }, cmds: Mutex::default(), stats: Stats::default() });
        let (tx, rx) = mpsc::channel();
        let s = shared.clone();
        // A whole stack: the driver sets its encoder up on this thread.
        let thread = std::thread::Builder::new().name("Picture".into()).spawn(move || {
            rune_win::com(true);
            // Without it Windows refuses DuplicateOutput1.
            unsafe { windows::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
            let done = match Stage::new(gpu, config, out, s) {
                // Ahead of the game only now: the start takes its time.
                Ok((mut stage, started)) => { perf::video_thread(); let _ = tx.send(Ok(started)); stage.run() }
                Err(e) => { let _ = tx.send(Err(e)); Ok(()) }
            };
            if let Err(e) = done { warn!("picture: ended: {e}"); ended(e); }
            unsafe { windows::Win32::System::Com::CoUninitialize(); }
        }).map_err(|_| Error::from_thread())?;
        let started = rx.recv().unwrap_or_else(|_| Err(E_FAIL.into()))?;
        Ok((Video { shared, thread: Some(thread) }, started))
    }
    pub fn send(&self, c: Cmd) {
        if let Ok(mut v) = self.shared.cmds.lock() { v.push(c); }
        unsafe { let _ = SetEvent(self.shared.wake); }
    }
    pub fn stats(&self) -> &Stats { &self.shared.stats }
}
impl Drop for Video {
    fn drop(&mut self) {
        self.send(Cmd::Stop);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

/// What a converter was made for.
#[derive(Clone, PartialEq, Debug)]
struct Shape { size: (u32, u32), part: Option<(i32, i32, i32, i32)>, format: DXGI_FORMAT, colour: Colour, turn: u32 }

/// An encoder this far behind (100 ns) is not caught up with.
const BEHIND: Ticks = 2 * SECOND;
/// A session runs steadily after this long.
const SETTLED: Ticks = 8 * SECOND;

struct Stage {
    gpu: Arc<Gpu>, shared: Arc<Shared>, screen: Screen, window: Option<isize>, cursor: bool, colours: f32, look: settings::Camera,
    size: (u32, u32), hdr: bool, format: DXGI_FORMAT, interval: f64, gop: u64,
    source: Option<Source>, retry: Ticks, wait: Ticks, window_check: Ticks, white: f32,
    converter: Option<(Shape, Converter)>, painter: Option<Painter>, pool: TexturePool, last: Option<PoolTexture>,
    /// The encoder has had `last` already.
    given: bool,
    /// The source holds a picture that was looked at for a screenshot only.
    again: bool,
    /// When the loss of a source was written down last.
    lost_told: Ticks,
    /// With a camera: the picture without it, for a camera that moves over a still screen.
    base: Option<ID3D11Texture2D>, base_pool: Option<TexturePool>,
    camera: Option<Camera>, encoder: Encoder, out: MakeOut, camera_file: Option<EncoderConfig>, camera_encoder: Option<(Encoder, TexturePool)>, camera_failed: bool, /** Asked for then: a picture from before would not do. */ key_due: Option<Ticks>, ease: u8,
    timer: HANDLE, told: bool, any: bool,
    /// The screen is copied the way windows are: now, usually, and because there is no other.
    through: bool, usual: bool, elsewhere: bool,
    /// Whether it is black: when to look, the look under way, and a picture came since the copy began.
    watch: Watch, looking: Option<black::Copy>, came: bool,
    preview: Option<Preview>,
}
/// The way that showed the screen when the usual one stayed black, for this run.
static THROUGH: AtomicBool = AtomicBool::new(false);
impl Drop for Stage { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.timer); } } }

impl Stage {
    fn new(gpu: Arc<Gpu>, c: Config, out: MakeOut, shared: Arc<Shared>) -> Result<(Stage, Started)> {
        let mut last = Error::from(E_FAIL);
        let mut found = None;
        for e in &c.encoders {
            match Encoder::start(&gpu, e, Some(c.preset), &out, Which::Main) {
                Ok(v) => { found = Some((Started { encoder: v.name(), detail: v.detail(), config: e.clone() }, v)); break; }
                Err(err) => { warn!("encoder: {:?}{} {}x{} did not start at speed {}: {err}", e.codec, if e.hdr { " HDR" } else { "" }, e.width, e.height, e.speed); last = err; }
            }
        }
        let Some((started, encoder)) = found else { return Err(last) };
        let e = &started.config;
        // Wine makes no video textures.
        let format = if crate::fake() { DXGI_FORMAT_B8G8R8A8_UNORM } else if e.hdr { DXGI_FORMAT_P010 } else { DXGI_FORMAT_NV12 };
        let size = (e.width, e.height);
        let interval = SECOND as f64 * e.fps.1 as f64 / e.fps.0.max(1) as f64;
        let camera = c.camera.enabled.then(|| Camera::open(&gpu, &c.camera.device, e.fps.0 / e.fps.1.max(1)));
        let base_pool = c.camera.enabled.then(|| TexturePool::new(&gpu, size.0, size.1, format, 1));
        let through = c.elsewhere || THROUGH.load(Relaxed);
        let timer = unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).or_else(|_| CreateWaitableTimerExW(None, None, 0, TIMER_ALL_ACCESS.0))? };
        let stage = Stage {
            pool: TexturePool::new(&gpu, size.0, size.1, format, 16), gpu, shared, white: c.screen.white, screen: c.screen, window: c.window, cursor: c.cursor, colours: c.colours, look: c.camera, size, hdr: e.hdr, format, interval, gop: e.gop_frames.max(1) as u64,
            source: None, retry: 0, wait: 0, window_check: 0, converter: None, painter: None, last: None, given: false, again: false, lost_told: 0, base: None, base_pool, camera, encoder, out,
            camera_file: c.camera_file, camera_encoder: None, camera_failed: false, key_due: None, ease: 0, timer, told: false, any: false,
            through, usual: through, elsewhere: c.elsewhere, watch: Watch::new(now()), looking: None, came: false, preview: None,
        };
        Ok((stage, started))
    }

    fn run(&mut self) -> Result<()> {
        // The clock starts with the first picture. `next`: the picture to send next; `from_key`: how many since a key one.
        let (mut start, mut next, mut from_key) = (now(), 0u64, 0u64);
        let (mut second, mut sent_then) = (start, 0u64);
        // What the start needed and the work does not goes back to the game once.
        let mut settled = Some(start + SETTLED);
        let interval = self.interval;
        let at = |start: Ticks, n: u64| start + (n as f64 * interval).round() as i64;
        loop {
            // The first moment that has not come yet, unless the next one is still ahead.
            let t = now();
            let tick = next.max(((t - start).max(0) as f64 / interval).ceil() as u64);
            if self.sleep(at(start, tick) - t)? { return Ok(()); }
            self.shared.stats.wakes.fetch_add(1, Relaxed);
            if now() < at(start, tick) { continue; } // a command woke it
            let due = at(start, tick);
            // Every other picture stays as it was: nothing is copied for it, and the file's rate stays what it is.
            let skip = self.ease >= 2 && self.interval < (SECOND / 35) as f64 && tick % 2 == 1 && self.last.is_some();
            let fresh = !skip && self.picture(due)?;
            let shared = self.shared.clone();
            let stats = |f: fn(&Stats) -> &AtomicU64, n: u64| { f(&shared.stats).fetch_add(n, Relaxed); };
            if self.last.is_none() { (start, next, second) = (now() + interval as i64, 0, now()); continue; }
            if tick - next > (BEHIND as f64 / interval) as u64 {
                let lost = tick - next;
                stats(|s| &s.lost, lost);
                stats(|s| &s.due, lost);
                from_key += lost;
                next = tick;
            }
            while next <= tick {
                // A little later than asked: the encoder's own grid may round the picture's time down.
                if self.key_due.is_some_and(|t| at(start, next) >= t + SECOND / 1000) || from_key >= self.gop {
                    if next > 0 { self.encoder.request_key(); }
                    if let Some(c) = &self.camera_encoder { c.0.request_key(); }
                    if self.key_due.is_some_and(|t| at(start, next) >= t + SECOND / 1000) { self.key_due = None; }
                    from_key = 0;
                }
                if self.given { self.renew()?; }
                let Some(last) = &self.last else { break };
                let pts = at(start, next);
                if !self.encoder.submit(last, pts, at(start, next + 1) - pts)? {
                    // Full: a moment's patience, then these are made up for at the next one.
                    if !self.encoder.wait_room(Duration::from_micros(interval as u64 / 40))? { break; }
                    continue;
                }
                self.given = true;
                stats(|s| &s.sent, 1);
                stats(|s| &s.due, 1);
                if next < tick { stats(|s| &s.late, 1); }
                next += 1;
                from_key += 1;
            }
            if fresh { stats(|s| &s.fresh, 1); }
            self.show(fresh, due);
            self.shared.stats.picture.store(true, Relaxed);
            if due - second >= SECOND {
                let sent = self.shared.stats.sent.load(Relaxed);
                self.shared.stats.fps_milli.store(((sent - sent_then) as f64 * SECOND as f64 * 1000.0 / (due - second) as f64) as u32, Relaxed);
                (second, sent_then) = (due, sent);
                self.gpu.check()?;
                if settled.is_some_and(|t| due >= t) { settled = None; perf::trim_aside(); }
                self.look_for_black(due);
                self.end_preview(due);
                self.shared.stats.camera_silent.store(self.camera.as_ref().is_some_and(Camera::silent), Relaxed);
            }
        }
    }
    /// A picture that goes to the encoder once more while it still reads it goes as a copy, where the encoder cannot take it twice.
    fn renew(&mut self) -> Result<()> {
        if !self.encoder.takes_again() && let Some(last) = &self.last && last.in_use() && let Some(to) = self.pool.get()? {
            unsafe { self.gpu.context.CopyResource(&*to, &**last); }
            self.last = Some(to);
        }
        Ok(())
    }
    /// Until it is time, or a command comes; true: stop.
    fn sleep(&mut self, time: Ticks) -> Result<bool> {
        unsafe {
            if time > 0 {
                SetWaitableTimer(self.timer, &-time, 0, None, None, false)?;
                if WaitForMultipleObjects(&[self.shared.wake, self.timer], false, INFINITE) != WAIT_OBJECT_0 { return Ok(false); }
            } else if WaitForSingleObject(self.shared.wake, 0) != WAIT_OBJECT_0 { return Ok(false); }
        }
        let cmds = std::mem::take(&mut *self.shared.cmds.lock().unwrap_or_else(|e| e.into_inner()));
        for c in cmds {
            match c {
                Cmd::Stop => return Ok(true),
                Cmd::Key => self.key_due = Some(now()),
                Cmd::Ease(n) => { if (n > 0) != (self.ease > 0) { self.encoder.lighten(n > 0); } self.ease = n; }
                Cmd::Cursor(on) => { self.cursor = on; if self.window.is_some() || self.through { self.reopen(); } }
                Cmd::Camera(c) => self.look = c,
                Cmd::Colours(k) => self.colours = k,
                Cmd::Window(w) => if w != self.window { self.window = w; self.shared.stats.window_gone.store(false, Relaxed); self.reopen(); },
                Cmd::Screen(s) => if *s != self.screen { self.white = s.white; self.screen = *s; if self.source.as_ref().is_none_or(|s| !s.is_window()) { self.reopen(); } },
                Cmd::Shot(to) => { let _ = to.send(self.shot()); }
                Cmd::Preview => self.preview(),
                Cmd::Other(on) => self.go(on),
            }
        }
        Ok(false)
    }
    /// The converter goes with its source: it keeps hold of its textures.
    fn close(&mut self) { self.converter = None; self.source = None; self.again = false; self.came = false; }
    fn reopen(&mut self) { self.close(); self.retry = 0; self.wait = 0; }

    fn open(&mut self, t: Ticks) {
        if self.source.is_some() || t < self.retry { return; }
        // The mode, the HDR switch or the screen itself may have changed.
        if self.wait > 0 && let Some(s) = displays::all().into_iter().find(|s| s.device == self.screen.device) { self.white = s.white; self.screen = s; }
        let window = self.window.filter(|&h| !self.shared.stats.window_gone.load(Relaxed) && capture::shows(h));
        match capture::open(&self.gpu, &self.screen, window, self.cursor, self.interval as i64, self.through) {
            Ok(mut s) => {
                if let Source::Screen(d) = &mut s { d.any = std::mem::take(&mut self.any); }
                self.shared.stats.window_gone.store(self.window.is_some() && !s.is_window(), Relaxed);
                self.source = Some(s);
                (self.wait, self.told, self.window_check) = (0, false, t);
            }
            Err(e) => {
                if !std::mem::replace(&mut self.told, true) { info!("picture: the screen cannot be copied now: {e}"); }
                self.wait = (self.wait * 2).clamp(SECOND / 20, SECOND);
                self.retry = t + self.wait;
            }
        }
    }
    /// Copies the screen the other way than usual, or the usual way, from the beginning.
    fn go(&mut self, other: bool) {
        self.through = self.usual != other;
        if self.source.as_ref().is_none_or(|s| !s.is_window()) { self.reopen(); }
    }
    /// Once a second: a look at the picture when one is due.
    fn look_for_black(&mut self, t: Ticks) {
        if self.elsewhere || self.source.as_ref().is_none_or(Source::is_window) { self.looking = None; return; }
        let Some(copy) = &self.looking else {
            if !self.watch.due(t) { return; }
            // No picture at all since the copy began is as black as one.
            if self.came { self.looking = self.base.as_ref().or(self.last.as_deref()).and_then(|p| black::Copy::of(&self.gpu, p)); } else { self.seen(true, t); }
            return;
        };
        match copy.black(&self.gpu) { Ok(None) => {} Ok(Some(black)) => { self.looking = None; self.seen(black, t); } Err(_) => self.looking = None }
    }
    fn seen(&mut self, black: bool, t: Ticks) {
        let way = |through| if through { "Windows Graphics Capture" } else { "desktop duplication" };
        match self.watch.seen(black, t) {
            Do::Nothing => {}
            Do::Other => { info!("picture: black with {}: tried with {}", way(self.usual), way(!self.usual)); self.go(true); }
            Do::Usual => self.go(false),
            Do::Change { always } => {
                self.usual = !self.usual;
                info!("picture: {} shows the screen", way(self.usual));
                if always { THROUGH.store(self.usual, Relaxed); }
                self.go(false);
            }
        }
    }

    fn preview(&mut self) {
        let t = now();
        if let Some(p) = &mut self.preview { return p.asked(t); }
        if self.last.is_none() || crate::fake() { return; }
        match Preview::new(&self.gpu, self.size, self.format, self.hdr, t) {
            Ok(p) => {
                let told = p.told;
                self.preview = Some(p);
                // A still screen shows at once.
                self.show(true, t);
                self.tell_preview(Some(told));
            }
            Err(e) => info!("preview: {e}"),
        }
    }
    fn tell_preview(&self, p: Option<rune_core::ipc::Preview>) { *self.shared.stats.preview.lock().unwrap_or_else(|e| e.into_inner()) = p; }
    fn show(&mut self, new: bool, t: Ticks) {
        if let (Some(p), Some(last)) = (&mut self.preview, &self.last) && let Err(e) = p.draw(last, new, t) { info!("preview: {e}"); self.preview = None; self.tell_preview(None); }
    }
    fn end_preview(&mut self, t: Ticks) { if self.preview.as_ref().is_some_and(|p| p.over(t)) { self.preview = None; self.tell_preview(None); } }

    /// The window that is recorded, closed or minimized: the screen shows until it is back.
    fn watch_window(&mut self, t: Ticks) {
        let Some(h) = self.window else { return };
        if t - self.window_check < SECOND { return; }
        self.window_check = t;
        let gone = !capture::shows(h);
        if gone != self.shared.stats.window_gone.swap(gone, Relaxed) { self.reopen(); }
    }

    /// Makes `self.last` the picture to send; true: it shows something new.
    fn picture(&mut self, t: Ticks) -> Result<bool> {
        let new = self.newest(t);
        if matches!(new, Ok(true)) {
            self.given = false;
            // On its way to the card now: the source gives its texture back, and the encoder waits less.
            unsafe { self.gpu.context.Flush(); }
        }
        if !self.again && let Some(s) = &mut self.source { s.done(); }
        new
    }
    fn newest(&mut self, t: Ticks) -> Result<bool> {
        self.watch_window(t);
        self.open(t);
        let wait = (self.interval as i64 / 2 / 10_000).clamp(1, 8) as u32;
        let again = std::mem::take(&mut self.again) && self.source.as_ref().and_then(Source::picture).is_some();
        let looked = match if again { Some(Ok(Look::New)) } else { self.source.as_mut().map(|s| s.look(wait)) } {
            Some(Ok(l)) => l,
            Some(Err(e)) => {
                self.gpu.check()?;
                if t - self.lost_told > 5 * SECOND || self.lost_told == 0 { self.lost_told = t; if capture::passes(&e) { info!("picture: the source is gone for now: {e}"); } else { warn!("picture: the source failed: {e}"); } }
                self.close();
                self.wait = SECOND / 20;
                self.retry = t + self.wait;
                Look::Same
            }
            None => Look::Same,
        };
        // A still screen may begin with a picture Windows does not call one: taken as it is after a moment.
        if let Some(Source::Screen(d)) = &self.source && d.blank() { self.reopen(); self.any = true; }
        let camera = self.camera.as_mut().is_some_and(Camera::look);
        if camera { self.camera_file_picture(t); }
        let shown = if looked == Look::New || looked == Look::Moved && self.cursor { self.source.as_ref().and_then(Source::picture) } else { None };
        if shown.is_none() && !(camera && self.base.is_some()) { return Ok(false); }
        // Every texture still in the encoder: it is behind, and this picture is the last one again.
        let Some(to) = self.pool.get()? else { self.shared.stats.late.fetch_add(1, Relaxed); self.again = shown.is_some(); return Ok(false) };
        if let Some(pool) = &self.base_pool {
            if let Some(shown) = &shown {
                if self.base.is_none() { self.base = pool.get()?.map(|t| (*t).clone()); }
                let Some(base) = self.base.clone() else { return Ok(false) };
                self.convert(shown, &base)?;
            }
            let Some(base) = &self.base else { return Ok(false) };
            unsafe { self.gpu.context.CopyResource(&*to, base); }
            self.draw_camera(&to);
        } else if let Some(shown) = &shown { self.convert(shown, &to)?; }
        if let Some(shown) = &shown { self.draw_pointer(&to, shown); }
        self.last = Some(to);
        self.came |= shown.is_some();
        Ok(true)
    }

    /// Scales and converts one picture. The straight way: from Windows's own texture to the encoder's.
    fn convert(&mut self, s: &Shown, to: &ID3D11Texture2D) -> Result<()> {
        if crate::fake() { return Ok(()); }
        let shape = Shape { size: s.size, part: s.part.map(|r| (r.left, r.top, r.right, r.bottom)), format: s.format, colour: s.colour, turn: s.turn };
        if self.converter.as_ref().is_none_or(|c| c.0 != shape) {
            let mut c = Converter::new(&self.gpu, s.size.0, s.size.1, s.format, s.colour, self.size.0, self.size.1, self.format, if self.hdr { Colour::VideoHdr } else { Colour::Video })?;
            c.rotate(s.turn);
            c.sdr_white(self.white);
            c.dest(fit(s, self.seen_as(s), self.size, self.vertical()).1);
            info!("picture: {}x{} format {} -> {}x{} by the {}", s.upright().0, s.upright().1, s.format.0, self.size.0, self.size.1, c.how());
            self.converter = Some((shape, c));
        }
        let part = fit(s, self.seen_as(s), self.size, self.vertical()).0;
        let Some((_, c)) = &mut self.converter else { return Ok(()) };
        c.convert(&s.texture, part, to)?;
        let k = self.colours;
        if k > 0.0 && let Some(p) = self.painter() && let Err(e) = p.saturate(to, k) { warn!("picture: colours stay as they are: {e}"); self.colours = 0.0; }
        Ok(())
    }
    /// The size a picture is seen at: wider than it is while the panel stretches it.
    fn seen_as(&self, s: &Shown) -> (u32, u32) { if s.upright() == self.screen.size() { self.screen.shown() } else { s.upright() } }
    fn vertical(&self) -> bool { self.look.enabled && self.look.layout == CameraLayout::Vertical }
    fn painter(&mut self) -> Option<&mut Painter> {
        if self.painter.is_none() {
            match Painter::new(&self.gpu, self.size, self.hdr, self.white) {
                Ok(p) => self.painter = Some(p),
                Err(e) => {
                    warn!("picture: nothing can be drawn over it: {e}");
                    (self.cursor, self.colours) = (false, 0.0);
                    return None;
                }
            }
        }
        self.painter.as_mut()
    }
    fn draw_pointer(&mut self, to: &ID3D11Texture2D, shown: &Shown) {
        if !self.cursor { return; }
        let (size, vertical) = (self.size, self.vertical());
        let Some(p) = self.source.as_ref().and_then(Source::pointer).filter(|p| p.visible) else { return };
        let Some(image) = p.image.clone() else { return };
        let (at, version) = (p.at, p.version);
        let place = pointer_place(shown, self.seen_as(shown), size, vertical, at, (image.width, image.height));
        if let Some(p) = self.painter() && let Err(e) = p.pointer(to, &image, version, place) { warn!("picture: pointer not drawn: {e}"); self.cursor = false; }
    }
    fn draw_camera(&mut self, to: &ID3D11Texture2D) {
        let Some(c) = self.camera.as_ref().and_then(Camera::picture) else { return };
        let (views, camera) = (c.views.clone(), c.size);
        let (place, from) = camera::place(&self.look, self.size, camera);
        let look = CameraLook { round: self.look.shape == CameraShape::Round && self.look.layout == CameraLayout::Corner, key: self.look.green_screen.then_some(self.look.key_color) };
        if let Some(p) = self.painter() && let Err(e) = p.camera(to, &views, from, place, look) { warn!("picture: camera not drawn: {e}"); self.camera = None; }
    }
    /// The camera's own file: its picture as it comes.
    fn camera_file_picture(&mut self, t: Ticks) {
        let (Some(want), Some(c)) = (&self.camera_file, self.camera.as_ref().and_then(Camera::picture)) else { return };
        if self.camera_failed { return; }
        if self.camera_encoder.is_none() {
            let e = EncoderConfig { width: c.size.0, height: c.size.1, ..want.clone() };
            match Encoder::start(&self.gpu, &e, None, &self.out, Which::Camera) {
                Ok(v) => self.camera_encoder = Some((v, TexturePool::new(&self.gpu, c.size.0, c.size.1, DXGI_FORMAT_NV12, 12))),
                Err(e) => { warn!("camera file: no encoder: {e}"); self.camera_failed = true; return; }
            }
        }
        let Some((encoder, pool)) = &self.camera_encoder else { return };
        let Ok(Some(to)) = pool.get() else { return };
        unsafe { self.gpu.context.CopyResource(&*to, &c.texture); }
        let fps = want.fps;
        if encoder.submit(&to, t, SECOND * fps.1 as i64 / fps.0.max(1) as i64).is_err() { self.camera_failed = true; self.camera_encoder = None; }
    }

    /// The source's picture as it is, for a file.
    fn shot(&mut self) -> Result<shot::Raw> {
        let t = now();
        let there = |s: &Option<Source>| s.as_ref().and_then(Source::picture).is_some();
        // A moving screen's next picture is there in a moment.
        for _ in 0..4 { if there(&self.source) { break; } if let Some(s) = &mut self.source { let _ = s.look(10); } if !there(&self.source) { unsafe { Sleep(5); } } }
        if !there(&self.source) {
            // A still screen's picture is not kept: a new copy starts with one.
            self.reopen();
            for i in 0..40 {
                if i == 15 { self.reopen(); self.any = true; }
                self.open(now());
                if let Some(Ok(Look::New)) = self.source.as_mut().map(|s| s.look(20)) && there(&self.source) { break; }
                if now() - t > SECOND / 2 { break; }
                unsafe { Sleep(5); }
            }
        }
        // The recording has not had it yet.
        self.again = there(&self.source);
        let s = self.source.as_ref().and_then(Source::picture).ok_or_else(|| Error::from(E_FAIL))?;
        shot::Raw::copy(&self.gpu, &s, self.white, self.seen_as(&s))
    }
}
/// The card's encoder, or a development run's stand-in.
enum Encoder {
    Card(VideoEncoder),
    #[cfg(debug_assertions)]
    Fake(crate::fake::Video),
}
impl Encoder {
    /// Nothing comes out before the first picture is given, so the way out is there in time.
    fn start(gpu: &Arc<Gpu>, e: &EncoderConfig, preset: Option<u8>, out: &MakeOut, which: Which) -> Result<Encoder> {
        #[cfg(debug_assertions)]
        if crate::fake() { let c = e.clone(); return Ok(Encoder::Fake(crate::fake::Video::new(e, out(Box::new(move || crate::fake::Video::track(&c)), which)))); }
        let way: Arc<Mutex<Option<Out>>> = Arc::default();
        let w = way.clone();
        let v = VideoEncoder::start_with(gpu, e, How { preset, ..Default::default() }, Box::new(move |p| if let Some(w) = w.lock().unwrap_or_else(|e| e.into_inner()).as_mut() { w(p) }))?;
        let track = v.track_handle();
        *way.lock().unwrap_or_else(|e| e.into_inner()) = Some(out(Box::new(move || track.get()), which));
        for n in v.notes() { info!("encoder: {n}"); }
        Ok(Encoder::Card(v))
    }
    fn submit(&self, picture: &PoolTexture, pts: Ticks, duration: Ticks) -> Result<bool> {
        match self {
            Encoder::Card(v) => v.submit(picture, pts, duration),
            #[cfg(debug_assertions)]
            Encoder::Fake(v) => Ok(v.submit(pts, duration)),
        }
    }
    fn lighten(&self, on: bool) {
        match self {
            Encoder::Card(v) => v.lighten(on),
            #[cfg(debug_assertions)]
            Encoder::Fake(_) => {}
        }
    }
    fn wait_room(&self, time: Duration) -> Result<bool> {
        match self {
            Encoder::Card(v) => v.wait_room(time),
            #[cfg(debug_assertions)]
            Encoder::Fake(_) => Ok(true),
        }
    }
    fn request_key(&self) {
        match self {
            Encoder::Card(v) => v.request_key(),
            #[cfg(debug_assertions)]
            Encoder::Fake(v) => v.request_key(),
        }
    }
    fn name(&self) -> String {
        match self {
            Encoder::Card(v) => v.name(),
            #[cfg(debug_assertions)]
            Encoder::Fake(_) => "Stand-in".into(),
        }
    }
    fn detail(&self) -> String {
        match self {
            Encoder::Card(v) => v.detail(),
            #[cfg(debug_assertions)]
            Encoder::Fake(_) => String::new(),
        }
    }
    fn takes_again(&self) -> bool {
        match self {
            Encoder::Card(v) => v.takes_again(),
            #[cfg(debug_assertions)]
            Encoder::Fake(_) => true,
        }
    }
}

/// The part of the source to take and where it goes on the output (None: all of it). Bars round a picture of another
/// shape than the output (`seen`: the size it is seen at); in the 9:16 layout it fills the band under the camera instead, its middle kept.
fn fit(s: &Shown, seen: (u32, u32), (ow, oh): (u32, u32), vertical: bool) -> (Option<RECT>, Option<RECT>) {
    let whole = s.part.unwrap_or(RECT { left: 0, top: 0, right: s.size.0 as i32, bottom: s.size.1 as i32 });
    let (w, h) = (seen.0.max(1) as f64, seen.1.max(1) as f64);
    if vertical {
        let top = camera::band(oh);
        let (bw, bh) = (ow as f64, (oh - top) as f64);
        let k = (w / bw).min(h / bh);
        // In the picture's own pixels.
        let (kx, ky) = (s.upright().0 as f64 / w, s.upright().1 as f64 / h);
        let (cut_w, cut_h) = (((w - bw * k) / 2.0 * kx) as i32, ((h - bh * k) / 2.0 * ky) as i32);
        // The cut is in the picture as it stands; the texture may lie on its side.
        let (x, y) = if s.turn % 180 == 0 { (cut_w, cut_h) } else { (cut_h, cut_w) };
        return (Some(RECT { left: whole.left + x, top: whole.top + y, right: whole.right - x, bottom: whole.bottom - y }), Some(RECT { left: 0, top: top as i32, right: ow as i32, bottom: oh as i32 }));
    }
    let k = (ow as f64 / w).min(oh as f64 / h);
    let (dw, dh) = (((w * k).round() as i32 + 1) & !1, ((h * k).round() as i32 + 1) & !1);
    let (bar_x, bar_y) = ((ow as i32 - dw) / 2 & !1, (oh as i32 - dh) / 2 & !1);
    // A few lines of another shape are no bars.
    let to = (bar_x > 2 || bar_y > 2).then_some(RECT { left: bar_x.max(0), top: bar_y.max(0), right: (bar_x.max(0) + dw).min(ow as i32), bottom: (bar_y.max(0) + dh).min(oh as i32) });
    (s.part, to)
}
/// Where the pointer (at `at` on the upright source) goes on the output.
fn pointer_place(s: &Shown, seen: (u32, u32), out: (u32, u32), vertical: bool, at: (i32, i32), size: (u32, u32)) -> (f32, f32, f32, f32) {
    let (part, to) = fit(s, seen, out, vertical);
    let (w, h) = s.upright();
    let (px, py, pw, ph) = match part {
        Some(r) if s.turn % 180 == 0 => (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32),
        Some(r) => (r.top as f32, r.left as f32, (r.bottom - r.top) as f32, (r.right - r.left) as f32),
        None => (0.0, 0.0, w as f32, h as f32),
    };
    let to = to.unwrap_or(RECT { left: 0, top: 0, right: out.0 as i32, bottom: out.1 as i32 });
    let (kx, ky) = ((to.right - to.left) as f32 / pw.max(1.0), (to.bottom - to.top) as f32 / ph.max(1.0));
    (to.left as f32 + (at.0 as f32 - px) * kx, to.top as f32 + (at.1 as f32 - py) * ky, size.0 as f32 * kx, size.1 as f32 * ky)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn at(r: Option<RECT>) -> Option<(i32, i32, i32, i32)> { r.map(|r| (r.left, r.top, r.right, r.bottom)) }
    /// The numbers `fit` and `pointer_place` need, without a texture.
    fn shown(size: (u32, u32), turn: u32, part: Option<RECT>) -> std::mem::ManuallyDrop<Shown> {
        std::mem::ManuallyDrop::new(Shown { texture: unsafe { std::mem::transmute::<usize, ID3D11Texture2D>(8) }, part, size, format: DXGI_FORMAT_NV12, colour: Colour::Srgb, turn })
    }
    #[test]
    fn pictures_fit_the_output() {
        assert_eq!(at(fit(&shown((2560, 1440), 0, None), (2560, 1440), (1920, 1080), false).1), None);
        assert_eq!(at(fit(&shown((1280, 960), 0, None), (1280, 960), (1920, 1080), false).1), Some((240, 0, 1680, 1080)));
        assert_eq!(at(fit(&shown((1920, 1080), 90, None), (1080, 1920), (1920, 1080), false).1), Some((656, 0, 1264, 1080)));
        assert_eq!(at(fit(&shown((1280, 960), 0, None), (1706, 960), (1920, 1080), false).1), None, "a stretched mode fills the clip as it fills the panel");
        assert_eq!(at(fit(&shown((1440, 1080), 0, None), (1920, 1080), (1080, 1920), true).0), Some((369, 0, 1071, 1080)));
        let (part, to) = fit(&shown((1920, 1080), 0, None), (1920, 1080), (1080, 1920), true);
        assert_eq!((at(part), at(to)), (Some((492, 0, 1428, 1080)), Some((0, 672, 1080, 1920))));
    }
    #[test]
    fn the_pointer_follows() {
        assert_eq!(pointer_place(&shown((2560, 1440), 0, None), (2560, 1440), (1280, 720), false, (100, 200), (32, 32)), (50.0, 100.0, 16.0, 16.0));
        assert_eq!(pointer_place(&shown((1440, 1080), 0, None), (1920, 1080), (1920, 1080), false, (720, 540), (30, 30)), (960.0, 540.0, 40.0, 30.0));
        assert_eq!(pointer_place(&shown((1280, 960), 0, None), (1280, 960), (1920, 1080), false, (0, 0), (8, 8)).0, 240.0);
    }
}
