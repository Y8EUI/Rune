use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use crate::mft::{self, Free, HELD, Hold, Props, told};
use crate::{Gpu, Picture, nvenc, probe};
use rune_core::bits;
use rune_core::packet::{Codec, Packet, SECOND, Ticks, TrackInfo, TrackKind};
use rune_core::{info, warn};
use windows::Win32::Foundation::{E_ABORT, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, S_OK};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_DEVICE_HUNG;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::IAgileObject;
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows::core::{Error, GUID, Interface, Result};

/// How many bits pictures get. The encoder is held to it: what cannot be had exactly is an error, never something near it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RateMode {
    /// One quality whatever the scene costs, kept under `max_kbps`: 1-51 for H.264/HEVC, 1-63 for AV1, lower is better.
    Quality { cq: u32, max_kbps: u32 },
    /// The average lands on `kbps`.
    Bitrate { kbps: u32 },
}
impl RateMode {
    /// The most it writes, for sizing a buffer.
    pub fn max_kbps(self) -> u32 { match self { RateMode::Quality { max_kbps, .. } => max_kbps, RateMode::Bitrate { kbps } => kbps } }
}

#[derive(Clone, Debug, PartialEq)]
pub struct EncoderConfig {
    pub codec: Codec,
    /// Even numbers.
    pub width: u32,
    pub height: u32,
    pub fps: (u32, u32),
    pub rate: RateMode,
    pub gop_frames: u32,
    pub b_frames: u32,
    /// Pictures are P010 in BT.2020 PQ (HEVC and AV1 only).
    pub hdr: bool,
    /// Microsoft's encoder on the CPU instead of the card's. Takes NV12 or BGRA textures.
    pub software: bool,
    /// 0 fastest, 1 balanced, 2 best quality.
    pub speed: u8,
}
impl Default for EncoderConfig {
    fn default() -> Self {
        EncoderConfig { codec: Codec::H264, width: 1920, height: 1080, fps: (60, 1), rate: RateMode::Quality { cq: 23, max_kbps: 40_000 }, gop_frames: 60, b_frames: 0, hdr: false, software: false, speed: 1 }
    }
}

/// The way to the card's encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend { /** The maker's own interface (NVIDIA's NVENC). */ Direct, /** Windows's Media Foundation: every maker, and the CPU. */ Foundation }
impl std::fmt::Display for Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(match self { Backend::Direct => "NVENC directly", Backend::Foundation => "Media Foundation" }) }
}
/// Which way to take, and how hard the encoder may work.
#[derive(Clone, Copy, Debug, Default)]
pub struct How {
    /// None: the best that works, and the other when it does not.
    pub backend: Option<Backend>,
    /// NVENC's p1 (fastest) to p5; None: what `EncoderConfig::speed` comes to.
    pub preset: Option<u8>,
    /// Nothing to keep up with (an export): nobody measures, and nothing is made faster.
    pub leisure: bool,
}
pub(crate) type Out = Box<dyn FnMut(Packet) + Send>;

/// Reads the encoder's track from anywhere, its packet callback too (filled before the first packet comes).
#[derive(Clone)]
pub struct TrackHandle(Arc<Mutex<TrackInfo>>);
impl TrackHandle { pub fn get(&self) -> TrackInfo { lock(&self.0).clone() } }

pub(crate) fn track_of(c: &EncoderConfig) -> TrackHandle {
    let kind = TrackKind::Video { width: c.width, height: c.height, fps: c.fps, hdr: c.hdr };
    TrackHandle(Arc::new(Mutex::new(TrackInfo { codec: c.codec, name: "Video".into(), kind, bitrate: bps(c.rate.max_kbps()), config: vec![] })))
}
/// Fills the track's decoder record from a stream's header or key picture; false: there is none in it. What it says of the
/// pictures is what is recorded: another size or depth than asked for is a failure.
pub(crate) fn take_header(c: &EncoderConfig, track: &TrackHandle, data: &[u8]) -> Result<bool> {
    let Some(config) = bits::config(c.codec, data) else { return Ok(false) };
    if let Some(s) = bits::sequence(c.codec, &config) && ((s.width, s.height) != (c.width, c.height) || (s.depth == 10) != c.hdr) {
        warn!("the encoder writes {}x{} {} bit instead of {}x{} {} bit", s.width, s.height, s.depth, c.width, c.height, if c.hdr { 10 } else { 8 });
        return Err(MF_E_TRANSFORM_STREAM_INVALID_RESOLUTION.into());
    }
    lock(&track.0).config = config;
    Ok(true)
}

/// The codecs this adapter's hardware encodes.
pub fn encoders(gpu: &Gpu) -> Vec<Codec> {
    [Codec::H264, Codec::Hevc, Codec::Av1].into_iter().filter(|&c| !mft::encoders(gpu, c, false).is_empty()).collect()
}

/// Pictures that wait in line beyond what the encoder itself holds.
pub(crate) const WAITING: usize = 4;
/// No sign of life for this long with work to do: the driver hangs.
pub(crate) const STALLED: Duration = Duration::from_secs(4);
/// Our own event in the encoder's queue: something waits in line.
const WAKE: GUID = GUID::from_u128(0x0f1d8a52_7c0b_4be5_a6f3_2d2a7b9c4e10);

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

/// An encoder ready for pictures.
struct Opened {
    mft: IMFTransform,
    /// Asynchronous (hardware): its events. None: a synchronous one, fed from system memory.
    events: Option<IMFMediaEventGenerator>,
    props: Props,
    activate: Option<IMFActivate>,
    name: String,
    provides: bool,
    out_size: u32,
    b_frames: u32,
    notes: Vec<String>,
    /// Constant quality: what QP the config means, and the highest there is.
    qp: Option<(u32, u32)>,
}

enum Source { Card(Picture), Read(ID3D11Texture2D) }
/// A picture for `times` places on the frame grid from `slot` on (more than one: it fills a hole).
struct Job { source: Source, slot: i64, times: u32 }

struct State {
    queue: VecDeque<Job>,
    /// How many pictures the encoder asked for and did not get yet.
    credits: u32,
    /// Times of the pictures inside the encoder, in the order they went in.
    sent: VecDeque<Ticks>,
    /// A picture went in.
    fed: bool,
    draining: bool,
    drain_sent: bool,
    stop: bool,
    /// The WAKE event came through: `submit` leaves all work to the thread.
    wakes: bool,
    grid: Grid,
    light: Option<bool>,
    rate: Option<RateMode>,
    qp: Option<u32>,
    /// The average asked of the encoder, trimmed so that the measured one is right.
    kbps: Option<u32>,
    /// All packets are out, or it failed.
    ended: Option<Result<()>>,
    /// The thread has let go of the encoder.
    gone: bool,
    /// The lowest and highest QP the encoder says it used, when it does.
    used: Option<(u32, u32)>,
    alive: Instant,
}

struct Core {
    config: EncoderConfig,
    gpu: Arc<Gpu>,
    mft: IMFTransform,
    events: Option<IMFMediaEventGenerator>,
    props: Mutex<Free<Props>>,
    provides: bool,
    out_size: u32,
    qp: Option<(u32, u32)>,
    state: Mutex<State>,
    /// Room in the line, the end, or (synchronous) work.
    changed: Condvar,
    /// One feeder at a time: the thread, or `submit` where WAKE does not work.
    feeding: Mutex<()>,
    key: AtomicBool,
    /// How many properties it was said to refuse.
    refused: AtomicUsize,
    readback: Mutex<Vec<ID3D11Texture2D>>,
}
// Media Foundation transforms and event generators are free-threaded.
unsafe impl Send for Core {}
unsafe impl Sync for Core {}

enum Way { Direct(nvenc::Direct), Foundation(Foundation) }
/// An encoder at work: the card's own interface where it has one, else Media Foundation's way to it.
pub struct VideoEncoder { way: Way, notes: Vec<String> }
/// The same call on whichever it is.
macro_rules! either { ($self:ident, $e:ident => $x:expr) => { match &$self.way { Way::Direct($e) => $x, Way::Foundation($e) => $x } } }

impl VideoEncoder {
    /// `on_packet` runs on the encoder's own thread. An error: this codec does not work here exactly as asked. Only B pictures,
    /// helper settings and the encoder's speed are ever given up (`notes`); size, frame rate, codec and quality never.
    pub fn start(gpu: &Arc<Gpu>, config: &EncoderConfig, on_packet: Box<dyn FnMut(Packet) + Send>) -> Result<VideoEncoder> { Self::start_with(gpu, config, How::default(), on_packet) }
    pub fn start_with(gpu: &Arc<Gpu>, config: &EncoderConfig, how: How, on_packet: Box<dyn FnMut(Packet) + Send>) -> Result<VideoEncoder> {
        let mut out = Some(on_packet);
        let own = gpu.vendor == nvenc::VENDOR && !config.software;
        let mut failed = false;
        if how.backend == Some(Backend::Direct) {
            if !own { return Err(E_NOTIMPL.into()); }
            return nvenc::start(gpu, config, &how, &mut out).map(Self::direct);
        }
        if own && how.backend.is_none() && nvenc::may(gpu) {
            match nvenc::start(gpu, config, &how, &mut out) {
                Ok(d) => return Ok(Self::direct(d)),
                Err(e) => { warn!("encoder: NVENC itself does not start: {e}; through Media Foundation"); failed = true; }
            }
        }
        let Some(on_packet) = out else { return Err(E_OUTOFMEMORY.into()) };
        let (mut c, mut note) = (config.clone(), None);
        if how.backend.is_none() && !how.leisure && !c.software {
            // A recording's settings as they are proven on this way: no B pictures.
            c.b_frames = 0;
            (c.speed, note) = probe::speed(gpu, &c);
        }
        let f = Foundation::start(gpu, &c, on_packet)?;
        // This way works where the other did not: it is not tried at every start.
        if failed { nvenc::avoid(); }
        let mut notes = f.notes.clone();
        if let Some(n) = note { info!("encoder: {n}"); notes.push(n); }
        Ok(VideoEncoder { way: Way::Foundation(f), notes })
    }
    /// At exactly this speed, for measuring.
    pub(crate) fn start_at(gpu: &Arc<Gpu>, config: &EncoderConfig, rung: nvenc::Rung, out: Out) -> Result<VideoEncoder> { nvenc::start_at(gpu, config, rung, out).map(Self::direct) }
    pub(crate) fn direct(d: nvenc::Direct) -> VideoEncoder { let notes = d.notes.clone(); VideoEncoder { way: Way::Direct(d), notes } }

    pub fn track(&self) -> TrackInfo { self.track_handle().get() }
    pub fn track_handle(&self) -> TrackHandle { either!(self, e => e.track().clone()) }
    /// "NVIDIA NVENC", "AMD AMF", "Intel Quick Sync", "CPU".
    pub fn name(&self) -> String { match &self.way { Way::Direct(_) => mft::encoder_name(Some(nvenc::VENDOR), "", false), Way::Foundation(f) => f.name.clone() } }
    pub fn backend(&self) -> Backend { match &self.way { Way::Direct(_) => Backend::Direct, Way::Foundation(_) => Backend::Foundation } }
    /// How it works, for the log: "NVENC directly, p5, two passes, 2 B pictures".
    pub fn detail(&self) -> String {
        match &self.way { Way::Direct(d) => format!("{}, {}, {} B pictures", self.backend(), d.rung, d.b_frames()), Way::Foundation(f) => format!("{}, speed {} of 2, {} B pictures", self.backend(), f.core.config.speed, f.b_frames) }
    }
    /// B pictures in a row it was opened with (0: refused, or not asked for).
    pub fn b_frames(&self) -> u32 { match &self.way { Way::Direct(d) => d.b_frames(), Way::Foundation(f) => f.b_frames } }
    /// What was asked for and is done otherwise, or not known to be done.
    pub fn notes(&self) -> Vec<String> { self.notes.clone() }
    /// The lowest and highest QP used so far, on the encoder's own scale; None: it does not say.
    pub fn qp_used(&self) -> Option<(u32, u32)> { either!(self, e => e.qp_used()) }
    /// A texture it still reads may be given again as it is (its picture unchanged); else a copy must be.
    pub fn takes_again(&self) -> bool { self.backend() == Backend::Direct }

    /// Never waits for the encoder. Ok(false): it is full, the picture was skipped. Err: it has failed, start another.
    /// Every picture gets its place on the exact grid of the frame rate, which starts at the first `pts`: one more within the same
    /// place is left out (Ok(true)), and a hole of up to a quarter of a second is filled with this picture.
    pub fn submit(&self, picture: impl Into<Picture>, pts: Ticks, _duration: Ticks) -> Result<bool> { let p = picture.into(); either!(self, e => e.submit(p, pts)) }
    /// Waits until `submit` has room (exports); Ok(false) after `timeout`.
    pub fn wait_room(&self, timeout: Duration) -> Result<bool> { either!(self, e => e.wait_room(timeout)) }
    /// A file made at leisure has a picture in every place, however long the hole.
    pub(crate) fn fill_every_hole(&self) { either!(self, e => e.fill_every_hole()) }
    /// The next picture given is one a file can start with.
    pub fn request_key(&self) { either!(self, e => e.request_key()) }
    /// Other numbers for the same mode, from the next picture on.
    pub fn set_rate(&self, rate: RateMode) { either!(self, e => e.set_rate(rate)) }
    /// From the next picture on the fastest way there is, at the same size, rate and quality number; or the chosen one again.
    pub fn lighten(&self, on: bool) { either!(self, e => e.lighten(on)) }
    /// Encodes what was given, hands out the last packets and stops. Dropping stops at once.
    pub fn finish(self) -> Result<()> { match self.way { Way::Direct(e) => e.finish(), Way::Foundation(e) => e.finish() } }
}

/// The encoder through Media Foundation.
pub(crate) struct Foundation { core: Arc<Core>, track: TrackHandle, name: String, b_frames: u32, notes: Vec<String>, thread: Option<std::thread::JoinHandle<()>> }

impl Foundation {
    fn start(gpu: &Arc<Gpu>, config: &EncoderConfig, on_packet: Out) -> Result<Foundation> {
        let (g, c) = (gpu.clone(), config.clone());
        Self::start_on(gpu, config, on_packet, move || open(&g, &c))
    }
    fn start_on(gpu: &Arc<Gpu>, config: &EncoderConfig, on_packet: Out, make: impl FnOnce() -> Result<Opened> + Send + 'static) -> Result<Foundation> {
        let track = track_of(config);
        let (ready, started) = std::sync::mpsc::sync_channel(1);
        let (t, gpu, config) = (track.clone(), gpu.clone(), config.clone());
        let thread = std::thread::Builder::new().name("encoder".into()).spawn(move || {
            rune_win::com(true);
            let opened = match make() { Ok(o) => o, Err(e) => { let _ = ready.send(Err(e)); return; } };
            let Opened { mft, events, props, activate, name, provides, out_size, b_frames, notes, qp } = opened;
            let (hardware, refused) = (events.is_some(), props.refused().len());
            let core = Arc::new(Core {
                gpu, mft, events, props: Mutex::new(Free(props)), provides, out_size, qp,
                state: Mutex::new(State { queue: VecDeque::with_capacity(WAITING), credits: 0, sent: VecDeque::with_capacity(16), fed: false, draining: false, drain_sent: false, stop: false, wakes: false, grid: Grid::new(config.fps), light: None, rate: None, qp: None, kbps: None, ended: None, gone: false, used: None, alive: Instant::now() }),
                changed: Condvar::new(), feeding: Mutex::new(()), key: AtomicBool::new(false), refused: AtomicUsize::new(refused), readback: Mutex::default(), config,
            });
            let mut sink = Sink::new(core.clone(), t, on_packet, b_frames);
            if let Err(e) = sink.header() { if let Some(a) = activate { unsafe { let _ = a.ShutdownObject(); } } let _ = ready.send(Err(e)); return; }
            if ready.send(Ok((core.clone(), name, b_frames, notes))).is_err() { return; }
            let ended = if hardware {
                // It only passes pictures on, and must do so while a game fills every core.
                unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); }
                core.run_events(&mut sink)
            } else { core.run_calls(&mut sink) };
            // The callback goes first: whoever sees the end knows no packet follows.
            drop(sink);
            let drained;
            {
                let mut s = lock(&core.state);
                if let Err(e) = &ended && !s.stop { warn!("encoder stopped: {e}"); }
                s.queue.clear();
                drained = ended.is_ok() && !s.stop;
                s.ended = Some(ended);
                core.changed.notify_all();
            }
            if hardware {
                // The driver's own threads may still be at the last picture, also just after they said that all is drained: taking the
                // encoder away under them brought the program down (NVIDIA's AV1 encoder, driver 32.0.16.2147).
                if !drained { unsafe { let _ = core.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0); } }
                std::thread::sleep(Duration::from_millis(80));
            }
            unsafe {
                let _ = core.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
                if hardware { let _ = core.mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, 0); }
                if let Ok(s) = core.mft.cast::<IMFShutdown>() { let _ = s.Shutdown(); }
                if let Some(a) = activate { let _ = a.ShutdownObject(); }
            }
            lock(&core.state).gone = true;
            core.changed.notify_all();
        }).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        let (core, name, b_frames, notes) = started.recv().map_err(|_| Error::from(E_ABORT))??;
        Ok(Foundation { core, track, name, b_frames, notes, thread: Some(thread) })
    }

    fn track(&self) -> &TrackHandle { &self.track }
    fn qp_used(&self) -> Option<(u32, u32)> { lock(&self.core.state).used }
    fn submit(&self, picture: Picture, pts: Ticks) -> Result<bool> { self.core.submit(picture, pts) }
    fn wait_room(&self, timeout: Duration) -> Result<bool> {
        let until = Instant::now() + timeout;
        let mut s = lock(&self.core.state);
        loop {
            self.core.failed(&s)?;
            if s.queue.len() < WAITING { return Ok(true); }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(false); }
            s = self.core.changed.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    fn fill_every_hole(&self) { lock(&self.core.state).grid.fill_all(); }
    fn request_key(&self) { self.core.key.store(true, Relaxed); }
    fn lighten(&self, on: bool) { lock(&self.core.state).light = Some(on); }
    fn set_rate(&self, rate: RateMode) {
        if std::mem::discriminant(&rate) == std::mem::discriminant(&self.core.config.rate) { lock(&self.core.state).rate = Some(rate); }
    }

    fn finish(self) -> Result<()> {
        {
            let mut s = lock(&self.core.state);
            // Not every encoder answers a drain when it never saw a picture.
            if !s.fed && s.queue.is_empty() { return Ok(()); }
            s.draining = true;
            s.alive = Instant::now();
        }
        self.core.stir()?;
        let mut s = lock(&self.core.state);
        loop {
            if let Some(end) = &s.ended { return end.clone(); }
            if s.alive.elapsed() > STALLED { return Err(DXGI_ERROR_DEVICE_HUNG.into()); }
            s = self.core.changed.wait_timeout(s, Duration::from_millis(500)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}
impl Drop for Foundation {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else { return };
        let wakes = {
            let mut s = lock(&self.core.state);
            s.stop = true;
            s.queue.clear();
            s.wakes
        };
        self.core.changed.notify_all();
        let ended = lock(&self.core.state).ended.is_some();
        if !ended && let Some(events) = &self.core.events {
            // Out of GetEvent: by our own event, or by the end of all events.
            let woken = wakes && unsafe { events.QueueEvent(MEExtendedType.0 as u32, &WAKE, S_OK, std::ptr::null()).is_ok() };
            if !woken && let Ok(s) = self.core.mft.cast::<IMFShutdown>() { unsafe { let _ = s.Shutdown(); } }
        }
        if thread.thread().id() == std::thread::current().id() { return; }
        let until = Instant::now() + Duration::from_secs(3);
        let mut s = lock(&self.core.state);
        while !s.gone {
            let left = until.saturating_duration_since(Instant::now());
            // A driver that hangs keeps its thread; better one thread lost than Rune.
            if left.is_zero() { warn!("the encoder does not end; left behind"); return; }
            s = self.core.changed.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        drop(s);
        let _ = thread.join();
    }
}

impl Core {
    fn failed(&self, s: &State) -> Result<()> {
        match &s.ended { Some(Err(e)) => Err(e.clone()), Some(Ok(())) => Err(MF_E_SHUTDOWN.into()), None => Ok(()) }
    }
    fn submit(&self, picture: Picture, pts: Ticks) -> Result<bool> {
        {
            let s = lock(&self.state);
            self.failed(&s)?;
            if s.queue.len() >= WAITING {
                if s.alive.elapsed() > STALLED {
                    self.gpu.check()?;
                    return Err(DXGI_ERROR_DEVICE_HUNG.into());
                }
                return Ok(false);
            }
            if s.grid.place(pts).is_none() { return Ok(true); }
        }
        let source = if self.events.is_some() { Source::Card(picture) } else {
            Source::Read(self.read_back(&picture)?)
        };
        {
            let mut s = lock(&self.state);
            // An idle encoder's silence is no stall.
            if s.queue.is_empty() && s.sent.is_empty() { s.alive = Instant::now(); }
            let Some((slot, times)) = s.grid.take(pts) else { return Ok(true) };
            s.queue.push_back(Job { source, slot, times });
        }
        self.stir()?;
        Ok(true)
    }
    /// Gets the line moving.
    fn stir(&self) -> Result<()> {
        let Some(events) = &self.events else { self.changed.notify_all(); return Ok(()); };
        let s = lock(&self.state);
        // With nothing asked for, its next NeedInput wakes the thread anyway.
        if s.wakes && s.credits == 0 && !s.draining { return Ok(()); }
        let wakes = s.wakes;
        drop(s);
        if wakes && unsafe { events.QueueEvent(MEExtendedType.0 as u32, &WAKE, S_OK, std::ptr::null()).is_ok() } { return Ok(()); }
        self.feed()
    }

    #[allow(non_upper_case_globals)]
    /// Hardware: asleep in GetEvent until the encoder or `submit` has something.
    fn run_events(&self, sink: &mut Sink) -> Result<()> {
        let Some(events) = &self.events else { return Err(E_INVALIDARG.into()) };
        unsafe { let _ = events.QueueEvent(MEExtendedType.0 as u32, &WAKE, S_OK, std::ptr::null()); }
        loop {
            let event = unsafe { events.GetEvent(MF_EVENT_FLAG_NONE)? };
            let kind = MF_EVENT_TYPE(unsafe { event.GetType()? } as i32);
            unsafe { event.GetStatus()?.ok().inspect_err(|e| warn!("encoder: its event {} says {e}", kind.0))?; }
            match kind {
                METransformNeedInput => { let mut s = lock(&self.state); s.credits += 1; s.alive = Instant::now(); }
                METransformHaveOutput => {
                    match mft::output_once(&self.mft, self.provides, self.out_size) {
                        Ok(Some(sample)) => sink.take(&sample)?,
                        Ok(None) => {}
                        // Another HaveOutput comes for the same picture once its new type is taken.
                        Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                            told("the output's new type", mft::accept_change(&self.mft))?;
                            if !sink.ready { sink.header()?; }
                        }
                        Err(e) => return told("ProcessOutput", Err(e)),
                    }
                    continue;
                }
                METransformDrainComplete => return Ok(()),
                MEError => return Err(E_ABORT.into()),
                MEExtendedType => lock(&self.state).wakes = true,
                _ => {}
            }
            if lock(&self.state).stop { return Ok(()); }
            self.feed()?;
        }
    }
    /// Gives the encoder what it asked for, then the drain when all is given.
    fn feed(&self) -> Result<()> {
        let _one = lock(&self.feeding);
        loop {
            let (job, drain) = {
                let mut s = lock(&self.state);
                if s.stop || s.ended.is_some() { return Ok(()); }
                if s.queue.is_empty() {
                    if !s.draining || s.drain_sent { return Ok(()); }
                    s.drain_sent = true;
                    (None, true)
                } else if s.credits == 0 { return Ok(()) } else {
                    s.credits -= 1;
                    let Some(j) = s.queue.front_mut() else { return Ok(()) };
                    if j.times > 1 {
                        // Stays in line for its other places.
                        let Source::Card(p) = &j.source else { return Err(E_INVALIDARG.into()) };
                        // A copy: NVENC maps a texture once at a time.
                        let now = Job { source: Source::Card(self.gpu.copy_of(p).map_or_else(|_| p.clone(), Picture::Raw)), slot: j.slot, times: 1 };
                        (j.slot, j.times) = (j.slot + 1, j.times - 1);
                        (Some(now), false)
                    } else { (s.queue.pop_front(), false) }
                }
            };
            if drain { return self.drain(); }
            let Some(job) = job else { return Ok(()) };
            self.before_picture();
            let Source::Card(picture) = &job.source else { return Err(E_INVALIDARG.into()) };
            let sample = told("a sample round the texture", card_sample(picture))?;
            match self.give(&sample, job.slot) {
                // It asked for more than it takes: this one first when it asks again.
                Err(e) if e.code() == MF_E_NOTACCEPTING => { let mut s = lock(&self.state); s.credits = 0; s.queue.push_front(job); return Ok(()); }
                r => r?,
            }
            self.changed.notify_all();
        }
    }
    fn give(&self, sample: &IMFSample, slot: i64) -> Result<()> {
        let (pts, next) = { let s = lock(&self.state); (s.grid.time(slot), s.grid.time(slot + 1)) };
        unsafe {
            sample.SetSampleTime(pts)?;
            sample.SetSampleDuration(next - pts)?;
        }
        // Noted first: its packet may come on another thread before ProcessInput returns.
        { let mut s = lock(&self.state); s.fed = true; s.sent.push_back(pts); }
        let r = unsafe { self.mft.ProcessInput(0, sample, 0) };
        if let Err(e) = &r {
            lock(&self.state).sent.pop_back();
            if e.code() != MF_E_NOTACCEPTING { warn!("encoder: ProcessInput failed: {e}"); }
        }
        r
    }
    fn drain(&self) -> Result<()> {
        unsafe {
            let _ = told("END_OF_STREAM", self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0));
            told("DRAIN", self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0))
        }
    }
    /// What was asked for since the last picture.
    fn before_picture(&self) {
        let (light, rate, qp, kbps) = { let mut s = lock(&self.state); (s.light.take(), s.rate.take(), s.qp.take(), s.kbps.take()) };
        let key = self.key.swap(false, Relaxed);
        if light.is_none() && rate.is_none() && qp.is_none() && kbps.is_none() && !key { return; }
        let mut p = lock(&self.props);
        if let Some(on) = light { p.0.set("QualityVsSpeed", &CODECAPI_AVEncCommonQualityVsSpeed, if on { 100 } else { SPEEDS[self.config.speed.min(2) as usize] }); }
        match rate {
            Some(RateMode::Quality { cq, .. }) => if let Some((_, highest)) = self.qp { set_qp(&mut p.0, scaled_qp(self.config.codec, cq, highest), highest, self.config.codec); },
            Some(RateMode::Bitrate { kbps }) => { p.0.set("MeanBitRate", &CODECAPI_AVEncCommonMeanBitRate, bps(kbps)); }
            None => {}
        }
        if let (Some(qp), Some((_, highest))) = (qp, self.qp) { set_qp(&mut p.0, qp, highest, self.config.codec); }
        if let Some(kbps) = kbps { p.0.set("MeanBitRate", &CODECAPI_AVEncCommonMeanBitRate, bps(kbps)); }
        if key { p.0.set("ForceKeyFrame", &CODECAPI_AVEncVideoForceKeyFrame, 1u32); }
        let refused = p.0.refused().len();
        if refused > self.refused.swap(refused, Relaxed) { warn!("encoder: while running it does not take {}", p.0.refused().join(", ")); }
    }

    /// The CPU's encoder: one picture in, all packets out, asleep while nothing waits.
    fn run_calls(&self, sink: &mut Sink) -> Result<()> {
        loop {
            let job = {
                let mut s = lock(&self.state);
                loop {
                    if s.stop { return Ok(()); }
                    if let Some(j) = s.queue.pop_front() { break Some(j); }
                    if s.draining { break None; }
                    s = self.changed.wait(s).unwrap_or_else(|e| e.into_inner());
                }
            };
            let Some(job) = job else {
                self.drain()?;
                while let Some(sample) = mft::output(&self.mft, self.provides, self.out_size)? { sink.take(&sample)?; }
                return Ok(());
            };
            self.changed.notify_all();
            self.before_picture();
            let Source::Read(texture) = &job.source else { return Err(E_INVALIDARG.into()) };
            for i in 0..job.times as i64 {
                // A sample each: the encoder may keep one with its time.
                let sample = self.system_sample(texture)?;
                if let Err(e) = self.give(&sample, job.slot + i) {
                    if e.code() != MF_E_NOTACCEPTING { return Err(e); }
                    while let Some(s) = mft::output(&self.mft, self.provides, self.out_size)? { sink.take(&s)?; }
                    self.give(&sample, job.slot + i)?;
                }
                while let Some(s) = mft::output(&self.mft, self.provides, self.out_size)? { sink.take(&s)?; }
            }
            lock(&self.readback).push(texture.clone());
        }
    }
    /// Starts the copy to system memory. The line is at most WAITING long, so only a few of these textures are ever made.
    fn read_back(&self, picture: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { picture.GetDesc(&mut desc); }
        let (w, h) = (self.config.width, self.config.height);
        if desc.Width < w || desc.Height < h || !matches!(desc.Format, DXGI_FORMAT_NV12 | DXGI_FORMAT_B8G8R8A8_UNORM) { return Err(E_INVALIDARG.into()); }
        let free = lock(&self.readback).pop();
        let copy = match free {
            Some(t) => t,
            None => self.gpu.texture(w, h, desc.Format, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None)?,
        };
        let part = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
        unsafe {
            self.gpu.context.CopySubresourceRegion(&copy, 0, 0, 0, 0, picture, 0, Some(&part));
            self.gpu.context.Flush();
        }
        Ok(copy)
    }
    fn system_sample(&self, texture: &ID3D11Texture2D) -> Result<IMFSample> {
        let (w, h) = (self.config.width as usize, self.config.height as usize);
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        let mut map = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            texture.GetDesc(&mut desc);
            // Not a waiting Map: that would hold the device, and the capture thread with it.
            loop {
                match self.gpu.context.Map(texture, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut map)) {
                    Ok(()) => break,
                    Err(e) if e.code() == windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING => std::thread::sleep(Duration::from_millis(1)),
                    Err(e) => return Err(e),
                }
            }
            let pitch = map.RowPitch as usize;
            let nv12 = desc.Format == DXGI_FORMAT_NV12;
            let from = std::slice::from_raw_parts(map.pData as *const u8, if nv12 { pitch * (h + h / 2) } else { pitch * h });
            let sample = mft::memory_sample(w * h * 3 / 2, |to| {
                if nv12 {
                    for (row, out) in from.chunks(pitch).zip(to.chunks_exact_mut(w)) { out.copy_from_slice(&row[..w]); }
                } else { crate::convert::bgra_to_nv12(from, pitch, w, h, to); }
            });
            self.gpu.context.Unmap(texture, 0);
            sample
        }
    }
}

/// The picture on the card as a sample; no copy. The sample holds it until the encoder lets go of the sample.
fn card_sample(picture: &Picture) -> Result<IMFSample> {
    let texture: &ID3D11Texture2D = picture;
    unsafe {
        let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, texture, 0, false)?;
        buffer.SetCurrentLength(buffer.cast::<IMF2DBuffer>()?.GetContiguousLength()?)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        if let Picture::Pool(p) = picture {
            let held: IAgileObject = Hold(Picture::Pool(p.clone())).into();
            sample.SetUnknown(&HELD, &held)?;
        }
        Ok(sample)
    }
}

/// Turns the encoder's samples into packets, on its thread.
struct Sink { core: Arc<Core>, track: TrackHandle, on_packet: Out, ready: bool, clock: Clock, meter: Meter, usual: Ticks, capped: bool }
impl Sink {
    fn new(core: Arc<Core>, track: TrackHandle, on_packet: Out, b_frames: u32) -> Sink {
        let c = &core.config;
        let usual = SECOND * c.fps.1.max(1) as i64 / c.fps.0.max(1) as i64;
        let meter = Meter::new(c.rate);
        Sink { track, on_packet, ready: false, clock: Clock::new(b_frames.min(2) as i64 * usual), meter, usual, capped: false, core }
    }
    /// The decoder's configuration, when the encoder knows it before the first picture.
    fn header(&mut self) -> Result<()> {
        let head = unsafe { self.core.mft.GetOutputCurrentType(0) }.ok().and_then(|t| mft::blob(&t, &MF_MT_MPEG_SEQUENCE_HEADER));
        match head { Some(h) => self.configure(&h), None => Ok(()) }
    }
    fn configure(&mut self, data: &[u8]) -> Result<()> { if take_header(&self.core.config, &self.track, data)? { self.ready = true; } Ok(()) }
    fn take(&mut self, sample: &IMFSample) -> Result<()> {
        let codec = self.core.config.codec;
        let (pts, duration, dts, clean, buffer) = unsafe {
            (sample.GetSampleTime()?, sample.GetSampleDuration().unwrap_or(0), sample.GetUINT64(&MFSampleExtension_DecodeTimestamp).ok().map(|v| v as i64),
             sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 0, sample.ConvertToContiguousBuffer()?)
        };
        let qp = unsafe { sample.GetUINT64(&MFSampleExtension_VideoEncodeQP) }.ok().map(|q| (q & 0xFFFF) as u32);
        let went_in = {
            let mut s = lock(&self.core.state);
            s.alive = Instant::now();
            if let Some(q) = qp { s.used = Some(s.used.map_or((q, q), |u| (u.0.min(q), u.1.max(q)))); }
            s.sent.pop_front()
        };
        let (key, data) = mft::with_bytes(&buffer, |raw| {
            let key = clean || bits::is_key(codec, raw);
            if key && !self.ready { self.configure(raw)?; }
            Ok::<_, Error>((key, if raw.is_empty() { vec![] } else { bits::to_sample(codec, raw) }))
        })??;
        // Some keep their header in the output type, and only from the first picture on.
        if key && !self.ready { self.header()?; }
        // Without its header nothing can be played; the first key picture brings it.
        if data.is_empty() || !self.ready { return Ok(()); }
        let duration = if duration > 0 { duration } else { self.usual };
        let dts = self.clock.dts(pts, dts, went_in);
        if let Some(rate) = lock(&self.core.state).rate { self.meter.set(rate); }
        match self.meter.add(dts, data.len()) {
            Some(Turn::Coarser { cq, extra }) => if let Some((_, highest)) = self.core.qp {
                if !std::mem::replace(&mut self.capped, true) { info!("encoder: a scene needs more than the limit of {} kbps at quality {cq}: coarser until it calms down", self.core.config.rate.max_kbps()); }
                lock(&self.core.state).qp = Some((scaled_qp(codec, cq, highest) + (extra * highest).div_ceil(51)).min(highest));
            },
            Some(Turn::Mean(kbps)) => lock(&self.core.state).kbps = Some(kbps),
            None => {}
        }
        (self.on_packet)(Packet { track: 0, pts, dts, duration, key, data: data.into() });
        Ok(())
    }
}

/// Decode times: the encoder's own, or worked out from the order pictures went in; always rising.
pub(crate) struct Clock { last: Option<Ticks>, late: Ticks }
impl Clock {
    /// `late`: how far the decode times lie before the times pictures went in, for the B pictures.
    pub fn new(late: Ticks) -> Clock { Clock { last: None, late } }
    pub fn dts(&mut self, pts: Ticks, own: Option<Ticks>, went_in: Option<Ticks>) -> Ticks {
        let dts = match (own, went_in) { (Some(d), _) => d, (None, Some(t)) if self.late > 0 => t - self.late, _ => pts };
        let dts = match self.last { Some(l) if dts.min(pts) <= l => l + 1, _ => dts.min(pts) };
        self.last = Some(dts);
        dts
    }
}

/// The frame rate's exact grid: picture n is at `base + n / fps`, wherever its own time wobbles.
pub(crate) struct Grid { fps: (u32, u32), base: Option<Ticks>, last: i64,
    /// The longest hole that is filled, in places.
    fill: i64 }
impl Grid {
    pub fn new(fps: (u32, u32)) -> Grid { let fps = (fps.0.max(1), fps.1.max(1)); Grid { fps, base: None, last: -1, fill: fps.0 as i64 / fps.1 as i64 / 4 } }
    /// However long the hole.
    pub fn fill_all(&mut self) { self.fill = u32::MAX as i64 / 2; }
    pub fn time(&self, slot: i64) -> Ticks { self.base.unwrap_or(0) + (slot as i128 * self.fps.1 as i128 * SECOND as i128 / self.fps.0 as i128) as i64 }
    /// The place for a picture of this time, and how many places before it are empty. None: its place is taken.
    fn place(&self, pts: Ticks) -> Option<(i64, i64)> {
        let Some(base) = self.base else { return Some((0, 0)) };
        // In hundredths of a place; one that comes early still gets the next free place, up to a wobble of three quarters.
        let at = ((pts - base) as i128 * self.fps.0 as i128 * 100).div_euclid(self.fps.1 as i128 * SECOND as i128) as i64;
        let next = self.last + 1;
        if at < next * 100 - 75 { return None; }
        let slot = (at + 50).div_euclid(100).max(next);
        Some((slot, slot - next))
    }
    /// The first place and how many from there on the picture fills.
    pub fn take(&mut self, pts: Ticks) -> Option<(i64, u32)> {
        let (slot, empty) = self.place(pts)?;
        self.base.get_or_insert(pts);
        self.last = slot;
        // Longer than a quarter of a second: a pause, or an encoder too slow, whom more pictures would not help.
        if empty <= self.fill { Some((slot - empty, empty as u32 + 1)) } else {
            info!("no pictures for {empty} places before {}", self.time(slot));
            Some((slot, 1))
        }
    }
}

/// Watches what the encoder really writes. Quality: a scene too rich for the cap gets a coarser QP until it calms down.
/// Bitrate: the average asked of the encoder is trimmed until the measured one is the chosen one.
pub(crate) struct Meter { rate: RateMode, since: Option<Ticks>, bits: f64, extra: u32,
    /// How much more than it writes the encoder must be asked for, lastingly; and what was asked last.
    gain: f64, trim: f64, all: f64, spans: u32 }
#[derive(Debug, PartialEq)]
pub(crate) enum Turn { Coarser { cq: u32, extra: u32 }, Mean(u32) }
impl Meter {
    pub fn new(rate: RateMode) -> Meter { Meter { rate, since: None, bits: 0.0, extra: 0, gain: 1.0, trim: 1.0, all: 0.0, spans: 0 } }
    pub fn set(&mut self, rate: RateMode) { if rate != self.rate { *self = Meter::new(rate); } }
    pub fn add(&mut self, at: Ticks, bytes: usize) -> Option<Turn> {
        let since = *self.since.get_or_insert(at);
        let span = at - since;
        // The span ends before this packet: its bits belong to the next one.
        let whole = match self.rate { RateMode::Quality { .. } => SECOND / 2, RateMode::Bitrate { .. } => 2 * SECOND };
        if (0..whole).contains(&span) { self.bits += bytes as f64 * 8.0; return None; }
        let rate = self.bits * SECOND as f64 / span.max(1) as f64;
        (self.since, self.bits) = (Some(at), bytes as f64 * 8.0);
        // Time went back, or a pause: says nothing.
        if span < 0 || span > whole * 2 { return None; }
        match self.rate {
            RateMode::Quality { cq, max_kbps } => {
                let (max, before) = (max_kbps as f64 * 1000.0, self.extra);
                if max <= 0.0 { return None; }
                // Six steps of QP halve the bits.
                if rate > max * 1.05 { self.extra = (self.extra + ((rate / max).log2() * 6.0).round().max(1.0) as u32).min(24); }
                else if rate < max * 0.75 { self.extra = self.extra.saturating_sub(1); }
                (self.extra != before).then_some(Turn::Coarser { cq, extra: self.extra })
            }
            RateMode::Bitrate { kbps } => {
                let want = kbps as f64 * 1000.0;
                // A still picture needs no bits and gets none: nothing to make up for afterwards.
                if rate < want * 0.7 { return None; }
                // The last minute counts; what is older is done with.
                if self.spans >= 30 { (self.all, self.spans) = (self.all * 29.0 / 30.0, 29); }
                (self.all, self.spans) = (self.all + rate, self.spans + 1);
                let mean = self.all / self.spans as f64;
                // Encoders settle over their first seconds by themselves; one that is far off does not.
                if want <= 0.0 || rate <= 0.0 || self.spans < 2 && (rate / want - 1.0).abs() < 0.08 { return None; }
                self.gain = (self.gain * (want * self.trim / self.gain / rate).powf(0.3)).clamp(0.8, 1.25);
                // What is off so far goes over the next ten seconds.
                let owed = (want - mean) * self.spans as f64 / 5.0;
                let trim = (self.gain + owed / want).clamp(0.8, 1.25);
                if (trim - self.trim).abs() < 0.01 { return None; }
                self.trim = trim;
                Some(Turn::Mean((kbps as f64 * trim).round() as u32))
            }
        }
    }
}

fn bps(kbps: u32) -> u32 { kbps.saturating_mul(1000) }

/// What a config's quality number is on the encoder's own scale: 51 (H.264, HEVC), 63 or 255 (AV1's index).
fn scaled_qp(codec: Codec, cq: u32, highest: u32) -> u32 {
    let own = if codec == Codec::Av1 { 63 } else { 51 };
    match (codec, highest) {
        (Codec::Av1, 64..) => (cq * 4).min(highest),
        _ if highest >= own => cq.min(own),
        _ => (cq * highest + own / 2) / own,
    }.max(1)
}
/// One QP for all pictures, and where the encoder takes them apart: finer for the key pictures others build on, coarser for B.
fn set_qp(p: &mut Props, qp: u32, highest: u32, codec: Codec) -> bool {
    let step = if codec == Codec::Av1 && highest > 63 { 4 } else { 1 };
    let one = p.set("EncodeQP", &CODECAPI_AVEncVideoEncodeQP, qp as u64);
    let (i, b) = (qp.saturating_sub(2 * step).max(1) as u64, (qp + 2 * step).min(highest) as u64);
    let each = p.set("EncodeFrameTypeQP", &CODECAPI_AVEncVideoEncodeFrameTypeQP, i | (qp as u64) << 16 | b << 32);
    one || each
}

/// The rate control modes that keep a rate mode's promise, best first.
fn controls(rate: RateMode) -> &'static [(eAVEncCommonRateControlMode, &'static str)] {
    match rate {
        RateMode::Quality { .. } => &[(eAVEncCommonRateControlMode_Quality, "constant quality")],
        RateMode::Bitrate { .. } => &[(eAVEncCommonRateControlMode_CBR, "constant bitrate"), (eAVEncCommonRateControlMode_PeakConstrainedVBR, "variable bitrate, tight peak"), (eAVEncCommonRateControlMode_UnconstrainedVBR, "variable bitrate")],
    }
}

/// The best encoder there is for the config, set up and started. Every way to ask for the same thing is tried in turn; the log
/// has each refusal with its call and number.
fn open(gpu: &Gpu, c: &EncoderConfig) -> Result<Opened> {
    if c.width == 0 || c.height == 0 || c.width % 2 != 0 || c.height % 2 != 0 || c.fps.0 == 0 || c.fps.1 == 0 || c.codec == Codec::Aac || c.rate.max_kbps() == 0 || (c.hdr && (c.codec == Codec::H264 || c.software)) {
        warn!("encoder: cannot be asked for: {c:?}");
        return Err(E_INVALIDARG.into());
    }
    let mut last = Error::from(MF_E_TOPO_CODEC_NOT_FOUND);
    let mut list = mft::encoders(gpu, c.codec, c.software);
    if list.is_empty() { warn!("encoder: {} has none for {:?}", if c.software { "Windows" } else { gpu.name.as_str() }, c.codec); }
    for n in 0..list.len() {
        for (i, &(control, how)) in controls(c.rate).iter().enumerate() {
            for b in [c.b_frames, 0].into_iter().take(if c.b_frames > 0 { 2 } else { 1 }) {
                let Some(activate) = list.get(n).cloned() else { break };
                let friendly = mft::text(&activate, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_default();
                let made = told("ActivateObject", unsafe { activate.ActivateObject::<IMFTransform>() }).and_then(|m| prepare(gpu, c, m, control, b));
                match made {
                    Ok(mut o) => {
                        o.name = mft::encoder_name(mft::vendor(&activate), &friendly, c.software);
                        if o.b_frames != c.b_frames { o.notes.insert(0, format!("{} B pictures instead of {}", o.b_frames, c.b_frames)); }
                        if i > 0 { o.notes.insert(0, format!("rate control: {how}")); }
                        info!("encoder: {friendly} {:?} {}x{} {}/{} fps, {:?} by {how}, {} B, a key every {}{}", c.codec, c.width, c.height, c.fps.0, c.fps.1, c.rate, o.b_frames, c.gop_frames,
                            if o.notes.is_empty() { String::new() } else { format!("; {}", o.notes.join("; ")) });
                        o.activate = Some(activate);
                        return Ok(o);
                    }
                    Err(e) => {
                        warn!("encoder: {friendly} {:?} {}x{} not with {how}, {b} B: {e}", c.codec, c.width, c.height);
                        last = e;
                        // An activation that was shut down may not give a second encoder: the next try has a new one.
                        unsafe { let _ = activate.ShutdownObject(); }
                        list = mft::encoders(gpu, c.codec, c.software);
                    }
                }
            }
        }
        if gpu.check().is_err() { break; }
    }
    Err(last)
}

/// The highest QP the encoder takes. AV1's is 0 to 63 in Media Foundation unless it says otherwise.
fn highest_qp(p: &Props, codec: Codec) -> Option<u32> {
    p.highest(&CODECAPI_AVEncVideoEncodeQP).map(|v| v.min(if codec == Codec::Av1 { 255 } else { 51 }) as u32)
}
fn worst_qp(codec: Codec) -> u32 { if codec == Codec::Av1 { 63 } else { 51 } }

/// Media Foundation's number for each speed.
const SPEEDS: [u32; 3] = [15, 50, 85];
fn prepare(gpu: &Gpu, c: &EncoderConfig, mft: IMFTransform, control: eAVEncCommonRateControlMode, b_frames: u32) -> Result<Opened> {
    let hardware = !c.software;
    unsafe {
        if hardware {
            told("ASYNC_UNLOCK", mft.GetAttributes().and_then(|a| a.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)))?;
            told("SET_D3D_MANAGER", mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, gpu.manager.as_raw() as usize))?;
        }
        let mut p = Props::of(&mft);
        let mut notes = vec![];
        p.set("RateControlMode", &CODECAPI_AVEncCommonRateControlMode, control.0 as u32);
        p.set("QualityVsSpeed", &CODECAPI_AVEncCommonQualityVsSpeed, SPEEDS[c.speed.min(2) as usize]);
        let mut highest = highest_qp(&p, c.codec);
        match c.rate {
            RateMode::Quality { cq, max_kbps } => {
                p.set("MaxBitRate", &CODECAPI_AVEncCommonMaxBitRate, bps(max_kbps));
                let h = highest.unwrap_or(worst_qp(c.codec));
                set_qp(&mut p, scaled_qp(c.codec, cq, h), h, c.codec);
            }
            RateMode::Bitrate { kbps } => {
                // The mean is in the output type as well, for encoders without the property.
                p.set("MaxBitRate", &CODECAPI_AVEncCommonMaxBitRate, bps(kbps + kbps / 4));
                p.set("MeanBitRate", &CODECAPI_AVEncCommonMeanBitRate, bps(kbps));
                p.set("BufferSize", &CODECAPI_AVEncCommonBufferSize, bps(kbps));
            }
        }
        p.set("GOPSize", &CODECAPI_AVEncMPVGOPSize, c.gop_frames.max(1));
        p.set("BPictureCount", &CODECAPI_AVEncMPVDefaultBPictureCount, b_frames);
        p.set("LowLatency", &CODECAPI_AVLowLatencyMode, false);
        if c.codec == Codec::H264 { p.set("CABAC", &CODECAPI_AVEncH264CABACEnable, true); }
        if c.software {
            let cores = std::thread::available_parallelism().map_or(2, |n| n.get()) as u32;
            p.set("NumWorkerThreads", &CODECAPI_AVEncNumWorkerThreads, (cores / 2).clamp(1, 8));
        }

        set_types(&mft, c, &mut notes)?;
        // What it knows only with its types set is asked for again; and then the promise is held against it.
        p.again();
        if !p.takes("RateControlMode") { return told("the rate control mode", Err(MF_E_TRANSFORM_PROPERTY_VALUE_INCOMPATIBLE.into())); }
        let mut qp = None;
        if let RateMode::Quality { cq, .. } = c.rate {
            let now = highest_qp(&p, c.codec).or(highest);
            let h = now.unwrap_or(worst_qp(c.codec));
            let own = scaled_qp(c.codec, cq, h);
            if now != highest { highest = now; set_qp(&mut p, own, h, c.codec); }
            if p.takes("EncodeQP") || p.takes("EncodeFrameTypeQP") {
                info!("encoder: QP {own}, its scale ends at {}", highest.map_or(format!("{h} (assumed)"), |h| h.to_string()));
                qp = Some((own, h));
            } else {
                let worst = worst_qp(c.codec);
                if !p.set("Quality", &CODECAPI_AVEncCommonQuality, (100 - cq.min(worst) * 100 / worst).max(1)) {
                    return told("a quality", Err(MF_E_TRANSFORM_PROPERTY_VALUE_INCOMPATIBLE.into()));
                }
                notes.push("quality set in percent, without the bitrate cap".into());
            }
        }
        let b_frames = if p.takes("BPictureCount") { b_frames } else { 0 };
        verify(c, &mft, &p, &mut notes)?;
        if let Some(got) = p.get(&CODECAPI_AVEncCommonRateControlMode) && got != control.0 as u32 { notes.push(format!("says its rate control is {got} instead of {}", control.0)); }
        if let (Some((own, _)), Some(got)) = (qp, p.get(&CODECAPI_AVEncVideoEncodeQP)) && got & 0xFFFF != own { notes.push(format!("says its QP is {} instead of {own}", got & 0xFFFF)); }
        let refused = p.refused();
        if !refused.is_empty() { notes.push(format!("does not take {}", refused.join(", "))); }
        let info = told("GetOutputStreamInfo", mft.GetOutputStreamInfo(0))?;
        let provides = info.dwFlags & (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32 != 0;
        let events = if hardware { Some(told("its events", mft.cast::<IMFMediaEventGenerator>())?) } else { None };
        told("BEGIN_STREAMING", mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0))?;
        told("START_OF_STREAM", mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0))?;
        Ok(Opened { mft, events, props: p, activate: None, name: String::new(), provides, out_size: info.cbSize.max(c.width * c.height * 3 / 2), b_frames, notes, qp })
    }
}

/// How the types are written, in the order they are tried. All have the size, rate, codec and bitrate; the later ones leave out what only
/// describes the pictures (the file says it too), or start from what the encoder offers.
const WAYS: [(&str, bool, bool, bool); 4] = [("in full", true, true, false), ("without a profile", true, false, false), ("without colours", false, true, false), ("as offered", false, false, true)];

fn set_types(mft: &IMFTransform, c: &EncoderConfig, notes: &mut Vec<String>) -> Result<()> {
    let mut last = Error::from(MF_E_INVALIDMEDIATYPE);
    for (i, (how, colours, profile, offered)) in WAYS.into_iter().enumerate() {
        // Without its profile a 10 bit stream could come out as another.
        if c.hdr && !profile { continue; }
        match set_types_so(mft, c, colours, profile, offered) {
            Ok(()) => { if i > 0 { notes.push(format!("types set {how}")); } return Ok(()); }
            Err(e) => { info!("encoder: types {how}: {e}"); last = e; }
        }
        unsafe { let _ = mft.SetInputType(0, None, 0); let _ = mft.SetOutputType(0, None, 0); }
    }
    Err(last)
}
fn set_types_so(mft: &IMFTransform, c: &EncoderConfig, colours: bool, profile: bool, offered: bool) -> Result<()> {
    let pictures = if c.hdr { MFVideoFormat_P010 } else { MFVideoFormat_NV12 };
    unsafe {
        let base = |subtype: &GUID, list: &dyn Fn(u32) -> Result<IMFMediaType>| -> Result<IMFMediaType> {
            let full = mft::video_type(subtype, c.width, c.height, c.fps, c.hdr)?;
            if !colours { for key in [&MF_MT_VIDEO_PRIMARIES, &MF_MT_TRANSFER_FUNCTION, &MF_MT_YUV_MATRIX, &MF_MT_VIDEO_NOMINAL_RANGE] { full.DeleteItem(key)?; } }
            if !offered { return Ok(full); }
            for i in 0..64 {
                let t = list(i)?;
                if t.GetGUID(&MF_MT_SUBTYPE).ok() != Some(*subtype) { continue; }
                t.SetUINT64(&MF_MT_FRAME_SIZE, mft::pair(c.width, c.height))?;
                t.SetUINT64(&MF_MT_FRAME_RATE, mft::pair(c.fps.0, c.fps.1))?;
                t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                return Ok(t);
            }
            Err(MF_E_INVALIDMEDIATYPE.into())
        };
        let output = told("the output types it offers", base(&mft::subtype(c.codec), &|i| mft.GetOutputAvailableType(0, i)))?;
        output.SetUINT32(&MF_MT_AVG_BITRATE, bps(c.rate.max_kbps()))?;
        output.SetUINT32(&MF_MT_MAX_KEYFRAME_SPACING, c.gop_frames.max(1))?;
        if profile {
            let profile = match (c.codec, c.hdr) {
                (Codec::H264, _) => eAVEncH264VProfile_High.0,
                (Codec::Hevc, false) => eAVEncH265VProfile_Main_420_8.0,
                (Codec::Hevc, true) => eAVEncH265VProfile_Main_420_10.0,
                (_, false) => eAVEncAV1VProfile_Main_420_8.0,
                (_, true) => eAVEncAV1VProfile_Main_420_10.0,
            };
            output.SetUINT32(&MF_MT_VIDEO_PROFILE, profile as u32)?;
        }
        // Encoders want the output first; one that does not says so.
        let first = match mft.SetOutputType(0, &output, 0) {
            Err(e) if e.code() == MF_E_TRANSFORM_TYPE_NOT_SET => false,
            r => { told("SetOutputType", r)?; true }
        };
        let input = told("the input types it offers", base(&pictures, &|i| mft.GetInputAvailableType(0, i)))?;
        if c.software {
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, c.width)?;
            input.SetUINT32(&MF_MT_SAMPLE_SIZE, c.width * c.height * 3 / 2)?;
        }
        told("SetInputType", mft.SetInputType(0, &input, 0))?;
        if !first { told("SetOutputType after the input's", mft.SetOutputType(0, &output, 0))?; }
        Ok(())
    }
}
/// What the encoder says it will do, against what was asked for: another size, rate or codec is a failure.
fn verify(c: &EncoderConfig, mft: &IMFTransform, p: &Props, notes: &mut Vec<String>) -> Result<()> {
    let wrong = |what: String| { warn!("encoder: it would record {what}"); Err(MF_E_INVALIDMEDIATYPE.into()) };
    unsafe {
        for (side, t) in [("in", told("GetInputCurrentType", mft.GetInputCurrentType(0))?), ("out", told("GetOutputCurrentType", mft.GetOutputCurrentType(0))?)] {
            let size = mft::unpair(t.GetUINT64(&MF_MT_FRAME_SIZE)?);
            if size != (c.width, c.height) { return wrong(format!("{}x{} ({side})", size.0, size.1)); }
            let fps = t.GetUINT64(&MF_MT_FRAME_RATE).map(mft::unpair).unwrap_or(c.fps);
            if fps.0 as u64 * c.fps.1 as u64 != c.fps.0 as u64 * fps.1 as u64 { return wrong(format!("{}/{} fps ({side})", fps.0, fps.1)); }
            if side == "in" { continue; }
            if t.GetGUID(&MF_MT_SUBTYPE)? != mft::subtype(c.codec) { return wrong("another codec".into()); }
            if let RateMode::Bitrate { kbps } = c.rate {
                let far = |got: u32| (got as f64 / bps(kbps) as f64 - 1.0).abs() > 0.02;
                if let Ok(got) = t.GetUINT32(&MF_MT_AVG_BITRATE) && far(got) { return wrong(format!("{} kbps", got / 1000)); }
                match p.get(&CODECAPI_AVEncCommonMeanBitRate) { Some(got) if far(got) => return wrong(format!("{} kbps", got / 1000)), Some(_) => {} None => notes.push("the bitrate cannot be read back".into()) }
            }
        }
    }
    if let Some(got) = p.get(&CODECAPI_AVEncMPVGOPSize) && got != c.gop_frames.max(1) { notes.push(format!("a key picture every {got} instead of {}", c.gop_frames.max(1))); }
    Ok(())
}

#[cfg(test)]
mod tests {
    //! No hardware encoder runs under Wine: a stand-in with the same manners shows that the pump keeps to them.
    use super::*;
    use crate::TexturePool;
    use windows::Win32::Foundation::{E_FAIL};
    use windows::Win32::System::Com::IStream;
    use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::{HRESULT, IUnknown, Ref, implement};

    #[derive(Clone, Copy, Default)]
    struct Manners { credits: u32, own_events: bool, fail_at: Option<usize>, hang: bool, reorder: bool,
        /// Settings: takes no B pictures, no quality mode; makes everything 8 lines higher; holds every bitrate to 5 Mbit/s.
        no_b: bool, no_quality: bool, grows: bool, slow: bool }
    #[derive(Default)]
    struct Inside { set: Vec<(GUID, Free<VARIANT>)>, types: [Option<Free<IMFMediaType>>; 2], taken: Vec<(Ticks, Free<IMFSample>)>, out: VecDeque<(Ticks, Option<Ticks>, bool)>, count: usize }
    #[implement(IMFTransform, IMFMediaEventGenerator, IMFShutdown, ICodecAPI)]
    struct Fake { events: Free<IMFMediaEventQueue>, how: Manners, inside: Mutex<Inside> }
    impl Fake {
        fn say(&self, what: MF_EVENT_TYPE) { unsafe { self.events.QueueEventParamVar(what.0 as u32, &GUID::zeroed(), S_OK, std::ptr::null()).unwrap(); } }
    }
    impl ICodecAPI_Impl for Fake_Impl {
        fn IsSupported(&self, _: *const GUID) -> Result<()> { Ok(()) }
        fn IsModifiable(&self, _: *const GUID) -> HRESULT { S_OK }
        fn GetParameterRange(&self, _: *const GUID, low: *mut VARIANT, high: *mut VARIANT, step: *mut VARIANT) -> Result<()> { unsafe { low.write(0u64.into()); high.write(51u64.into()); step.write(1u64.into()); } Ok(()) }
        fn GetParameterValues(&self, _: *const GUID, _: *mut *mut VARIANT, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetDefaultValue(&self, _: *const GUID) -> Result<VARIANT> { Err(E_NOTIMPL.into()) }
        fn GetValue(&self, k: *const GUID) -> Result<VARIANT> { let k = unsafe { *k }; lock(&self.inside).set.iter().rev().find(|s| s.0 == k).map(|s| s.1.0.clone()).ok_or_else(|| E_FAIL.into()) }
        fn SetValue(&self, k: *const GUID, v: *const VARIANT) -> Result<()> {
            let (k, mut v) = unsafe { (*k, (*v).clone()) };
            let n = mft::number(&v).unwrap_or(0) as u32;
            if self.how.no_b && k == CODECAPI_AVEncMPVDefaultBPictureCount && n > 0 { return Err(E_FAIL.into()); }
            if self.how.no_quality && k == CODECAPI_AVEncCommonRateControlMode && n == 3 { return Err(E_FAIL.into()); }
            if self.how.slow && k == CODECAPI_AVEncCommonMeanBitRate { v = n.min(5_000_000).into(); }
            lock(&self.inside).set.push((k, Free(v)));
            Ok(())
        }
        fn RegisterForEvent(&self, _: *const GUID, _: isize) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn UnregisterForEvent(&self, _: *const GUID) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn SetAllDefaults(&self) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn SetValueWithNotify(&self, _: *const GUID, _: *const VARIANT, _: *mut *mut GUID, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn SetAllDefaultsWithNotify(&self, _: *mut *mut GUID, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetAllSettings(&self, _: Ref<IStream>) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn SetAllSettings(&self, _: Ref<IStream>) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn SetAllSettingsWithNotify(&self, _: Ref<IStream>, _: *mut *mut GUID, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
    }
    impl IMFTransform_Impl for Fake_Impl {
        fn GetStreamLimits(&self, _: *mut u32, _: *mut u32, _: *mut u32, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetStreamCount(&self, _: *mut u32, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetStreamIDs(&self, _: u32, _: *mut u32, _: u32, _: *mut u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetInputStreamInfo(&self, _: u32, _: *mut MFT_INPUT_STREAM_INFO) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetOutputStreamInfo(&self, _: u32) -> Result<MFT_OUTPUT_STREAM_INFO> { Ok(MFT_OUTPUT_STREAM_INFO { dwFlags: MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32, ..Default::default() }) }
        fn GetAttributes(&self) -> Result<IMFAttributes> { mft::attributes(1) }
        fn GetInputStreamAttributes(&self, _: u32) -> Result<IMFAttributes> { Err(E_NOTIMPL.into()) }
        fn GetOutputStreamAttributes(&self, _: u32) -> Result<IMFAttributes> { Err(E_NOTIMPL.into()) }
        fn DeleteInputStream(&self, _: u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn AddInputStreams(&self, _: u32, _: *const u32) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn GetInputAvailableType(&self, _: u32, _: u32) -> Result<IMFMediaType> { Err(E_NOTIMPL.into()) }
        fn GetOutputAvailableType(&self, _: u32, _: u32) -> Result<IMFMediaType> { Err(E_NOTIMPL.into()) }
        fn SetInputType(&self, _: u32, t: Ref<IMFMediaType>, _: u32) -> Result<()> { lock(&self.inside).types[0] = Some(Free(t.ok()?.clone())); Ok(()) }
        fn SetOutputType(&self, _: u32, t: Ref<IMFMediaType>, _: u32) -> Result<()> {
            let t = t.ok()?.clone();
            if self.how.grows { unsafe { t.SetUINT64(&MF_MT_FRAME_SIZE, t.GetUINT64(&MF_MT_FRAME_SIZE)? + 8)?; } }
            lock(&self.inside).types[1] = Some(Free(t));
            Ok(())
        }
        fn GetInputCurrentType(&self, _: u32) -> Result<IMFMediaType> { lock(&self.inside).types[0].clone().map(|t| t.0).ok_or_else(|| E_FAIL.into()) }
        fn GetOutputCurrentType(&self, _: u32) -> Result<IMFMediaType> { lock(&self.inside).types[1].clone().map(|t| t.0).ok_or_else(|| E_FAIL.into()) }
        fn GetInputStatus(&self, _: u32) -> Result<u32> { Err(E_NOTIMPL.into()) }
        fn GetOutputStatus(&self) -> Result<u32> { Err(E_NOTIMPL.into()) }
        fn SetOutputBounds(&self, _: i64, _: i64) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn ProcessEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn ProcessMessage(&self, m: MFT_MESSAGE_TYPE, _: usize) -> Result<()> {
            if m == MFT_MESSAGE_COMMAND_DRAIN {
                let left: Vec<_> = { let mut i = lock(&self.inside); i.taken.drain(..).map(|t| t.0).collect() };
                for t in left { lock(&self.inside).out.push_back((t, None, false)); self.say(METransformHaveOutput); }
                self.say(METransformDrainComplete);
            }
            Ok(())
        }
        fn ProcessInput(&self, _: u32, s: Ref<IMFSample>, _: u32) -> Result<()> {
            let s = s.ok()?;
            let t = unsafe { s.GetSampleTime()? };
            let mut i = lock(&self.inside);
            i.count += 1;
            let n = i.count;
            if self.how.fail_at == Some(n) { drop(i); return unsafe { self.events.QueueEventParamVar(MEError.0 as u32, &GUID::zeroed(), E_FAIL, std::ptr::null()) }; }
            i.taken.push((t, Free(s.clone())));
            if self.how.hang { return Ok(()); }
            // Every second picture is a B of the next one: out come 0, 2, 1, 4, 3...
            let ready: Vec<(Ticks, bool)> = if !self.how.reorder { i.taken.drain(..).map(|t| (t.0, n == 1)).collect() }
                else if n == 1 { i.taken.drain(..).map(|t| (t.0, true)).collect() }
                else if i.taken.len() == 2 { let v: Vec<_> = i.taken.drain(..).collect(); vec![(v[1].0, false), (v[0].0, false)] } else { vec![] };
            let count = ready.len();
            i.out.extend(ready.into_iter().map(|(t, k)| (t, None, k)));
            drop(i);
            for _ in 0..count { self.say(METransformHaveOutput); }
            self.say(METransformNeedInput);
            Ok(())
        }
        fn ProcessOutput(&self, _: u32, _: u32, out: *mut MFT_OUTPUT_DATA_BUFFER, _: *mut u32) -> Result<()> {
            let (t, _, key) = lock(&self.inside).out.pop_front().ok_or(MF_E_TRANSFORM_NEED_MORE_INPUT)?;
            let data: &[u8] = if key { &[0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 1, 0x6a, 2, 2, 2, 0x80, 0, 0, 3, 0, 0x80, 0, 0, 0x1e, 7, 0x8c, 0x18, 0xcb, 0, 0, 0, 1, 0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0, 0, 0, 1, 0x65, 0x88, 0x84, 0x12] } else { &[0, 0, 0, 1, 0x41, 0x9a, 0x24, 0x6c] };
            let s = mft::memory_sample(data.len(), |b| b.copy_from_slice(data))?;
            unsafe { s.SetSampleTime(t)?; (*out).pSample = std::mem::ManuallyDrop::new(Some(s)); }
            Ok(())
        }
    }
    impl IMFMediaEventGenerator_Impl for Fake_Impl {
        fn GetEvent(&self, f: MEDIA_EVENT_GENERATOR_GET_EVENT_FLAGS) -> Result<IMFMediaEvent> { unsafe { self.events.GetEvent(f.0 as u32) } }
        fn BeginGetEvent(&self, _: Ref<IMFAsyncCallback>, _: Ref<IUnknown>) -> Result<()> { Err(E_NOTIMPL.into()) }
        fn EndGetEvent(&self, _: Ref<IMFAsyncResult>) -> Result<IMFMediaEvent> { Err(E_NOTIMPL.into()) }
        fn QueueEvent(&self, t: u32, g: *const GUID, s: HRESULT, v: *const PROPVARIANT) -> Result<()> {
            if self.how.own_events { unsafe { self.events.QueueEventParamVar(t, g, s, v) } } else { Err(E_NOTIMPL.into()) }
        }
    }
    impl IMFShutdown_Impl for Fake_Impl {
        fn Shutdown(&self) -> Result<()> { unsafe { self.events.Shutdown() } }
        fn GetShutdownStatus(&self) -> Result<MFSHUTDOWN_STATUS> { Err(E_NOTIMPL.into()) }
    }

    type Got = Arc<Mutex<Vec<Packet>>>;
    fn start(how: Manners) -> (Arc<Gpu>, Foundation, Got) {
        rune_win::com(true);
        crate::startup().unwrap();
        let gpu = Gpu::new(None).unwrap();
        let got = Got::default();
        let to = got.clone();
        let config = EncoderConfig { width: 1280, height: 720, b_frames: how.reorder as u32, ..Default::default() };
        let e = Foundation::start_on(&gpu, &config, Box::new(move |p| lock(&to).push(p)), move || {
            let fake = Fake { events: Free(unsafe { MFCreateEventQueue()? }), how, inside: Mutex::default() };
            for _ in 0..how.credits { fake.say(METransformNeedInput); }
            let mft: IMFTransform = fake.into();
            Ok(Opened { events: Some(mft.cast()?), props: Props::of(&mft), mft, activate: None, name: "Fake".into(), provides: true, out_size: 0, b_frames: how.reorder as u32, notes: vec![], qp: None })
        }).unwrap();
        (gpu, e, got)
    }
    fn feed(gpu: &Arc<Gpu>, e: &Foundation, n: i64) {
        let pool = TexturePool::new(gpu, 64, 64, DXGI_FORMAT_B8G8R8A8_UNORM, 12);
        for i in 0..n {
            assert!(e.wait_room(Duration::from_secs(5)).unwrap());
            let t = loop { if let Some(t) = pool.get().unwrap() { break t; } std::thread::sleep(Duration::from_millis(1)); };
            // Times that wobble by a third of a picture.
            assert!(e.submit((&t).into(), i * SECOND / 60 + [0, 50_000, -50_000][i as usize % 3]).unwrap());
        }
    }

    #[test]
    fn every_picture_comes_out_once() {
        for own_events in [true, false] {
            let (gpu, e, got) = start(Manners { credits: 2, own_events, ..Default::default() });
            feed(&gpu, &e, 200);
            let track = e.track().get();
            e.finish().unwrap();
            let got = lock(&got);
            assert_eq!(got.iter().map(|p| p.pts).collect::<Vec<_>>(), (0..200).map(|i| i * SECOND / 60).collect::<Vec<_>>());
            assert!(got[0].key && !got[1].key && got[0].duration == SECOND / 60);
            // Length-prefixed, and the decoder record is there.
            assert_eq!(&got[1].data[..], &[0, 0, 0, 4, 0x41, 0x9a, 0x24, 0x6c]);
            assert_eq!(track.config[0], 1);
        }
    }
    fn set_up(gpu: &Gpu, how: Manners, c: &EncoderConfig, control: eAVEncCommonRateControlMode) -> Result<(Opened, IMFTransform)> {
        let mft: IMFTransform = Fake { events: Free(unsafe { MFCreateEventQueue()? }), how, inside: Mutex::default() }.into();
        prepare(gpu, c, mft.clone(), control, c.b_frames).map(|o| (o, mft))
    }
    #[test]
    fn records_exactly_what_was_chosen_or_not_at_all() {
        rune_win::com(true);
        crate::startup().unwrap();
        let gpu = Gpu::new(None).unwrap();
        let quality = EncoderConfig { b_frames: 2, fps: (60_000, 1001), rate: RateMode::Quality { cq: 24, max_kbps: 40_000 }, ..Default::default() };
        let (o, mft) = set_up(&gpu, Manners::default(), &quality, eAVEncCommonRateControlMode_Quality).unwrap();
        let p = Props::of(&mft);
        assert_eq!((o.b_frames, o.qp, o.notes.len()), (2, Some((24, 51)), 0));
        assert_eq!((p.get(&CODECAPI_AVEncCommonRateControlMode), p.get(&CODECAPI_AVEncVideoEncodeQP), p.get(&CODECAPI_AVEncMPVGOPSize)), (Some(3), Some(24), Some(60)));
        // B pictures may go, and it says so.
        let (o, _) = set_up(&gpu, Manners { no_b: true, ..Default::default() }, &quality, eAVEncCommonRateControlMode_Quality).unwrap();
        assert!(o.b_frames == 0 && o.notes.iter().any(|n| n.contains("BPictureCount")), "{:?}", o.notes);
        // Size and quality may not.
        assert!(set_up(&gpu, Manners { grows: true, ..Default::default() }, &quality, eAVEncCommonRateControlMode_Quality).is_err());
        assert!(set_up(&gpu, Manners { no_quality: true, ..Default::default() }, &quality, eAVEncCommonRateControlMode_Quality).is_err());
        assert_eq!(controls(quality.rate).len(), 1);
        // Nor the bitrate.
        for (kbps, fine) in [(5000, true), (12_000, false)] {
            let c = EncoderConfig { rate: RateMode::Bitrate { kbps }, ..Default::default() };
            assert_eq!(set_up(&gpu, Manners { slow: true, ..Default::default() }, &c, eAVEncCommonRateControlMode_CBR).is_ok(), fine);
        }
    }
    #[test]
    fn synchronous_encoders_are_fed_from_system_memory() {
        rune_win::com(true);
        crate::startup().unwrap();
        let gpu = Gpu::new(None).unwrap();
        let config = EncoderConfig { width: 1280, height: 720, software: true, fps: (30, 1), ..Default::default() };
        let got = Got::default();
        let (to, g, c) = (got.clone(), gpu.clone(), config.clone());
        let e = Foundation::start_on(&gpu, &config, Box::new(move |p| lock(&to).push(p)), move || set_up(&g, Manners::default(), &c, eAVEncCommonRateControlMode_Quality).map(|o| o.0)).unwrap();
        let t = TexturePool::new(&gpu, 1280, 720, DXGI_FORMAT_B8G8R8A8_UNORM, 1).get().unwrap().unwrap();
        // The fourth picture is missing: the fifth fills its place.
        for i in (0..12).filter(|i| *i != 3) {
            assert!(e.wait_room(Duration::from_secs(5)).unwrap() && e.submit((&t).into(), 7000 + i * SECOND / 30).unwrap());
        }
        e.finish().unwrap();
        assert_eq!(lock(&got).iter().map(|p| p.pts).collect::<Vec<_>>(), (0..12).map(|i| 7000 + i * SECOND / 30).collect::<Vec<_>>());
        assert!(e_size_refused(&gpu));
    }
    /// A stream whose own header names another size than asked for ends with an error.
    fn e_size_refused(gpu: &Arc<Gpu>) -> bool {
        let config = EncoderConfig { width: 640, height: 360, software: true, ..Default::default() };
        let (g, c) = (gpu.clone(), config.clone());
        let e = Foundation::start_on(gpu, &config, Box::new(|_| panic!("a packet of the wrong size")), move || set_up(&g, Manners::default(), &c, eAVEncCommonRateControlMode_Quality).map(|o| o.0)).unwrap();
        let t = TexturePool::new(gpu, 640, 360, DXGI_FORMAT_B8G8R8A8_UNORM, 1).get().unwrap().unwrap();
        e.submit((&t).into(), 0).unwrap();
        e.finish().is_err()
    }
    #[test]
    fn reordered_pictures_get_rising_decode_times() {
        let (gpu, e, got) = start(Manners { credits: 3, own_events: true, reorder: true, ..Default::default() });
        feed(&gpu, &e, 21);
        e.finish().unwrap();
        let got = lock(&got);
        assert_eq!(got.len(), 21);
        assert_eq!(got[1].pts, 2 * SECOND / 60);
        assert!(got.windows(2).all(|w| w[0].dts < w[1].dts) && got.iter().all(|p| p.dts <= p.pts), "{:?}", got.iter().map(|p| (p.dts, p.pts)).collect::<Vec<_>>());
    }
    #[test]
    fn failure_shows_and_nothing_hangs() {
        let (gpu, e, _) = start(Manners { credits: 1, own_events: true, fail_at: Some(3), ..Default::default() });
        let t = TexturePool::new(&gpu, 64, 64, DXGI_FORMAT_B8G8R8A8_UNORM, 1).get().unwrap().unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        let mut i = 0;
        while e.submit((&t).into(), i * SECOND / 60).is_ok() { i += 1; assert!(Instant::now() < until); std::thread::sleep(Duration::from_millis(1)); }
        drop(e);
    }
    #[test]
    fn full_encoder_skips_and_holds_its_textures() {
        for own_events in [true, false] {
            let (gpu, e, _) = start(Manners { credits: 2, own_events, hang: true, ..Default::default() });
            let pool = TexturePool::new(&gpu, 64, 64, DXGI_FORMAT_B8G8R8A8_UNORM, 12);
            let mut taken = 0;
            while e.submit(pool.get().unwrap().unwrap().into(), taken * SECOND / 60).unwrap() { taken += 1; std::thread::sleep(Duration::from_millis(5)); }
            assert_eq!(taken as usize, 2 + WAITING);
            let free = std::iter::from_fn(|| pool.get().unwrap()).collect::<Vec<_>>().len();
            assert_eq!(free, 12 - taken as usize);
            // A hanging encoder ends all the same, and gives everything back.
            let from = Instant::now();
            drop(e);
            assert!(from.elapsed() < Duration::from_secs(2));
            assert_eq!(std::iter::from_fn(|| pool.get().unwrap()).collect::<Vec<_>>().len(), 12);
        }
    }
    #[test]
    fn the_average_lands_on_the_chosen_bitrate() {
        // An encoder that writes a tenth too little, in uneven pictures.
        let mut m = Meter::new(RateMode::Bitrate { kbps: 10_000 });
        let (mut asked, mut bits) = (10_000.0, 0.0);
        for i in 0..60 * 60i64 {
            let bytes = asked * 0.9 * 1000.0 / 60.0 / 8.0 * if i % 60 == 0 { 7.0 } else { 53.0 / 59.0 };
            bits += bytes * 8.0;
            if let Some(Turn::Mean(k)) = m.add(i * SECOND / 60, bytes as usize) { asked = k as f64; }
        }
        assert!((bits / 60.0 / 10_000_000.0 - 1.0).abs() < 0.02, "{}", bits / 60.0);
        // One that writes a sixth too much is right again within twenty seconds, what it wrote before counted in.
        let mut m = Meter::new(RateMode::Bitrate { kbps: 10_000 });
        let (mut asked, mut bits) = (10_000.0, 0.0);
        for i in 0..20 * 60i64 {
            let bytes = asked * 1.165 * 1000.0 / 60.0 / 8.0;
            bits += bytes * 8.0;
            if let Some(Turn::Mean(k)) = m.add(i * SECOND / 60, bytes as usize) { asked = k as f64; }
        }
        assert!((bits / 20.0 / 10_000_000.0 - 1.0).abs() < 0.04, "{}", bits / 20.0);
    }
    #[test]
    fn every_place_of_the_grid_once() {
        let mut g = Grid::new((60_000, 1001));
        assert_eq!(g.take(777), Some((0, 1)));
        let at = |n: i64| 777 + n * 1001 * SECOND / 60_000;
        // Twice within one place: the second goes; a hole of two is filled; a long one stays.
        assert_eq!((g.take(at(1) - 90_000), g.take(at(1) + 20_000), g.take(at(4))), (Some((1, 1)), None, Some((2, 3))));
        assert_eq!((g.take(at(600)), g.time(600)), (Some((600, 1)), at(600)));
        // Pictures half a place late all the way each get their own.
        let mut g = Grid::new((60, 1));
        let got: Vec<_> = (0..100).filter_map(|i| g.take(if i == 0 { 0 } else { i * SECOND / 60 + SECOND / 120 - [900, 0, 1200][i as usize % 3] })).collect();
        assert_eq!(got.iter().map(|g| g.1).sum::<u32>() as i64, g.last + 1);
        assert!((99..=101).contains(&(g.last + 1)));
    }
    #[test]
    fn numbers() {
        assert_eq!((scaled_qp(Codec::Av1, 26, 255), scaled_qp(Codec::Av1, 26, 63), scaled_qp(Codec::Av1, 26, 51), scaled_qp(Codec::H264, 23, 51)), (104, 26, 21, 23));
        let mut m = Meter::new(RateMode::Quality { cq: 20, max_kbps: 1 });
        assert_eq!(m.add(0, 500), None);
        // Four times the cap: 12 steps; then calm.
        assert_eq!(m.add(SECOND, 10), Some(Turn::Coarser { cq: 20, extra: 12 }));
        assert_eq!(m.add(2 * SECOND, 10), Some(Turn::Coarser { cq: 20, extra: 11 }));
        let mut c = Clock::new(0);
        assert_eq!([c.dts(5, None, Some(5)), c.dts(5, None, None), c.dts(9, Some(3), None)], [5, 6, 7]);
    }
}
