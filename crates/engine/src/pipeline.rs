//! One session of recording: the card's device, the picture thread, the sound thread and where their packets go. It is built
//! off the main thread and gone whole when nothing records.
use crate::capture;
use crate::displays::Screen;
use crate::record::{Done, Recorder};
use crate::replay::{Job, Router, Saved};
use crate::sound::{self, Sound};
use crate::recover::{Note, Notes};
use crate::store;
use crate::video::{self, Cmd, Video, Which};
use std::sync::atomic::Ordering::Relaxed;
use crate::{camera, perf, shot};
use rune_core::quality;
use rune_core::mp4::FileMeta;
use rune_core::packet::{Codec, TrackInfo, TrackKind};
use rune_core::ring::{MemStore, Ring, RingStore};
use rune_core::settings::{Video as VideoSettings, *};
use rune_core::{info, text, warn};
use rune_media::{EncoderConfig, Gpu, RateMode};
use rune_win::now;
use std::path::PathBuf;
use std::time::Duration;
use std::sync::{Arc, Mutex, mpsc};
use windows::core::{Error, Result};

/// The self-test's comparison: each session with a device of its own, as it was before they shared one.
pub static APART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// What to build.
#[derive(Clone)]
pub struct Want {
    pub settings: Settings,
    pub screen: Screen,
    pub window: Option<isize>,
    pub game: u32,
    pub replay: bool,
    pub clips: PathBuf,
    /// Smart Save listens: a microphone is opened for it even with none recorded.
    pub voice: bool,
    /// Beside the main session, another screen's: the sound comes from that one.
    pub beside: Option<Arc<Router>>,
}
/// What the status page shows of it.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub encoder: String, /** Which way to it, and how it works. */ pub detail: String, pub gpu: String, pub size: (u32, u32), pub fps: u32, pub on_disk: bool,
    /// What did not go as chosen, in words.
    pub notice: Option<String>,
}

/// Media Foundation started for as long as this lives.
struct Media;
impl Media { fn new() -> Result<Media> { rune_media::startup()?; Ok(Media) } }
impl Drop for Media { fn drop(&mut self) { rune_media::shutdown(); } }

// Fields drop in this order: the threads that make packets before the place they go to, the device last.
pub struct Pipeline { video: Video, sound: Option<Sound>, router: Arc<Router>, pub facts: Facts, want: Want, seconds_kbps: u32, camera_file: bool, disk_failed: bool, notes: Option<Arc<Notes>>, sound_config: sound::Config, hdr: bool, codec: Codec, _gpu: Arc<Gpu>, _media: Media }

pub struct Hooks {
    /// The pipeline ended by itself.
    pub lost: Box<dyn FnOnce(String) + Send>,
    pub ear: Option<sound::Ear>,
}

/// The size of the picture: the chosen one, or the 9:16 layout's of the same height.
pub fn size_of(v: &VideoSettings, camera: &Camera, screen: (u32, u32)) -> (u32, u32) {
    let (w, h) = quality::output_size(v.resolution, screen.0.max(2), screen.1.max(2));
    if camera.enabled && camera.layout == CameraLayout::Vertical { camera::vertical_size(h.min(w)) } else { (w, h) }
}
/// How many bits these settings mean: a preset's quality under its cap, or the user's own bitrate to the number.
pub fn rate(v: &VideoSettings, size: (u32, u32)) -> RateMode {
    if v.quality == QualityPreset::Custom { return RateMode::Bitrate { kbps: v.custom_mbps * 1000 }; }
    let p = quality::plan(v.codec, v.quality, size.0, size.1, v.fps, v.custom_cq, v.custom_mbps);
    RateMode::Quality { cq: p.cq, max_kbps: p.max_kbps }
}
/// Seconds between key pictures: what a save starts at.
const KEY_SECONDS: u32 = 1;
/// The chosen encoder speed, 1 to 5.
/// The last start failed at the card's encoder: the CPU could do it, if the user wants that.
pub static CARD_CANNOT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn preset(v: &VideoSettings) -> u8 { v.preset.trim_start_matches(['p', 'P']).parse().unwrap_or(5u8).clamp(1, 5) }
/// What the encoder is asked for: exactly what was chosen. Only its speed gives way when it does not start so. B pictures only where
/// the card's own interface has them.
fn encoders(v: &VideoSettings, size: (u32, u32), hdr: bool) -> Vec<EncoderConfig> {
    if v.on_cpu { return vec![EncoderConfig { codec: Codec::H264, width: size.0, height: size.1, fps: (v.fps, 1), rate: rate(v, size), gop_frames: KEY_SECONDS * v.fps, b_frames: 0, hdr: false, software: true, speed: 2 }]; }
    let speed = match preset(v) { 0..=2 => 0, 3 | 4 => 1, _ => 2 };
    (0..=speed).rev().map(|speed| EncoderConfig {
        codec: v.codec.into(), width: size.0, height: size.1, fps: (v.fps, 1), rate: rate(v, size),
        gop_frames: KEY_SECONDS * v.fps, b_frames: 2, hdr, software: false, speed,
    }).collect()
}
/// "2560×1440, 60 FPS".
fn shape(size: (u32, u32), fps: u32) -> String { text::ltr(&format!("{}×{}, {fps} FPS", size.0, size.1)) }

impl Pipeline {
    /// Takes a few tenths of a second; an error is in words for the user. `old` is let go first (a screen is copied and an encoder held by one session only).
    pub fn build(want: Want, old: Option<Pipeline>, hooks: Hooks) -> std::result::Result<Pipeline, String> {
        drop(old);
        Self::make(want, hooks)
    }
    fn make(want: Want, hooks: Hooks) -> std::result::Result<Pipeline, String> {
        let failed = |e: Error| { warn!("no recording: {e}"); format!("{} ({e})", text::t("error.generic")) };
        let begun = now();
        let media = Media::new().map_err(failed)?;
        let (card, elsewhere) = capture::card_for(&want.screen.device);
        let gpu = if APART.load(Relaxed) { Gpu::new(card.as_ref()) } else { Gpu::shared(card.as_ref()) }.map_err(failed)?;
        perf::raise_gpu(&gpu);
        let s = &want.settings;
        let v = &s.video.recorded();
        let main = want.beside.is_none();
        if main { CARD_CANNOT.store(false, Relaxed); }
        let size = size_of(v, &s.camera, want.screen.shown());
        // HDR is a matter of HEVC and AV1, and of a screen that shows it.
        let hdr = v.hdr && want.screen.hdr && v.codec != VideoCodec::H264;

        let sound_config = sound_config(s, want.voice);
        let router = Arc::new(Router::default());
        // A PC with no sound service still records its picture.
        let sound = if let Some(from) = &want.beside { from.share_sound(&router); None } else { match Sound::start(sound_config.clone(), want.game, Some(router.sound()), hooks.ear) {
            Ok((sound, tracks)) => { router.sound_tracks(tracks); Some(sound) }
            Err(e) => { warn!("sound: cannot start: {e}"); None }
        } };
        let camera_file = s.camera.enabled && s.camera.separate_file;
        let lost = Arc::new(Mutex::new(Some(hooks.lost)));
        let r = router.clone();
        let (video, started) = Video::start(gpu.clone(), video::Config {
            screen: want.screen.clone(), window: want.window, elsewhere, cursor: s.capture.capture_cursor, camera: s.camera.clone(), encoders: encoders(v, size, hdr), preset: preset(v),
            // The camera's file has the camera's own size and rate.
            camera_file: camera_file.then(|| EncoderConfig { codec: Codec::H264, fps: (v.fps.min(30), 1), rate: RateMode::Quality { cq: 21, max_kbps: 16_000 }, gop_frames: v.fps.min(30), speed: if v.on_cpu { 2 } else { 0 }, software: v.on_cpu, ..Default::default() }),
        }, Box::new(move |track, which| r.video(track, which == Which::Camera)), Box::new(move |e: Error| {
            if let Some(f) = lost.lock().unwrap_or_else(|e| e.into_inner()).take() { f(e.to_string()); }
        })).map_err(|e| {
            // Nothing else is recorded in its place: the user decides.
            warn!("the encoder did not start: {e}");
            if main { CARD_CANNOT.store(!v.on_cpu, Relaxed); }
            if gpu.vendor == 0x10DE && !v.on_cpu && driver_is_new() { return text::t("status.nvidiaRestart"); }
            if gpu.vendor == 0x10DE && !v.on_cpu && rune_media::driver_too_old() { return text::t("status.nvidiaDriver"); }
            let name = format!("{}{}", Codec::from(v.codec).label(), if hdr { " HDR" } else { "" });
            text::tf("status.encoderCant", &[&name, &shape(size, v.fps)])
        })?;
        let e = &started.config;
        let facts = Facts { encoder: format!("{} {}", started.encoder, e.codec.label()), detail: started.detail.clone(), gpu: gpu.name.clone(), size: (e.width, e.height), fps: e.fps.0, on_disk: false, notice: None };
        info!("pipeline: {} ({}) on {}, {}x{} at {}{}, in {} ms", facts.encoder, facts.detail, facts.gpu, e.width, e.height, e.fps.0, if e.hdr { " HDR" } else { "" }, (now() - begun) / 10_000);
        let audio = router.sound_track_list().len() as u32 * s.audio.bitrate_kbps;
        let mut p = Pipeline { video, sound, router, facts, seconds_kbps: e.rate.max_kbps() + audio, camera_file, disk_failed: false, notes: None, sound_config, hdr: e.hdr, codec: e.codec, want: want.clone(), _gpu: gpu, _media: media };
        p.replay(want.replay);
        Ok(p)
    }

    /// The replay on or off; what it held goes.
    pub fn replay(&mut self, on: bool) {
        self.want.replay = on;
        self.notes = None;
        // The old one gives its room back first.
        self.router.replay(None, None);
        if !on { return; }
        let r = self.want.settings.replay.clone();
        let seconds = r.seconds.max(if r.quick_enabled { r.quick_seconds } else { 0 }) + KEY_SECONDS + 2;
        let ring = self.ring(if self.want.beside.is_none() { "replay" } else { "screen" }, seconds, self.seconds_kbps, self.tracks());
        self.facts.on_disk = ring.as_ref().is_some_and(|r| r.1);
        if r.on_disk && !self.facts.on_disk && self.facts.notice.is_none() { self.facts.notice = Some(text::t("status.diskReplayFailed")); }
        let camera = if self.camera_file { self.ring("camera", seconds, 20_000, self.tracks().into_iter().take(2).collect()).map(|r| r.0) } else { None };
        self.router.replay(ring.map(|r| r.0), camera);
    }
    fn tracks(&self) -> Vec<TrackInfo> {
        let (w, h) = self.facts.size;
        let video = TrackInfo { codec: self.codec, name: "Video".into(), kind: TrackKind::Video { width: w, height: h, fps: (self.facts.fps, 1), hdr: self.hdr }, bitrate: self.seconds_kbps * 1000, config: vec![] };
        std::iter::once(video).chain(self.router.sound_track_list()).collect()
    }
    /// The second value: it is on a drive. One with less room than the chosen length can need says so.
    fn ring(&mut self, name: &str, seconds: u32, kbps: u32, tracks: Vec<TrackInfo>) -> Option<(Ring, bool)> {
        let span = seconds as i64 * rune_core::packet::SECOND;
        // The most it can take, at the highest bitrate all along.
        let bytes = quality::ring_bytes(kbps, seconds);
        let enough = kbps as u64 * 125 * seconds as u64;
        let r = self.want.settings.replay.clone();
        if r.on_disk && !self.disk_failed && let Some(store) = store::open(name, r.disk_drive.as_deref(), &self.want.clips, bytes, name == "replay") {
            if store.capacity() < enough { self.short(); }
            let notes = store.notes();
            match Ring::new(Box::new(store), span, tracks.clone()) { Ok(r) => { if notes.is_some() { self.notes = notes; } return Some((r, true)) } Err(e) => warn!("replay: {e}") }
        }
        // A quarter of the PC's memory at most, and half of what is free: the game needs the rest.
        let (all, free) = perf::memory();
        let bytes = quality::ring_bytes_in_ram(kbps, seconds, all, free);
        if bytes < enough { self.short(); }
        info!("replay: {} MB of memory at most", bytes >> 20);
        Ring::new(Box::new(MemStore::new(bytes)), span, tracks).inspect_err(|e| warn!("replay: {e}")).ok().map(|r| (r, false))
    }

    fn short(&mut self) { self.facts.notice.get_or_insert(text::tf("status.replayShort", &[&text::duration(self.want.settings.replay.seconds as u64)])); }
    /// What a crash must leave to have the replay again, when that is something new. `name`: the folder of what is recorded now; `screen`: the screen's.
    pub fn note(&self, name: &str, screen: &str) -> Option<(Arc<Notes>, Note)> {
        let n = self.notes.as_ref()?;
        Some((n.clone(), n.now(&*self.router.ring()?, self.want.settings.replay.seconds, name, screen)?))
    }
    /// The last run's replay took the room this one's needed, and is gone now.
    pub fn more_room(&mut self) { if self.want.replay && self.facts.notice.take().is_some() { self.replay(true); } }
    pub fn replay_seconds(&self) -> f64 { self.router.ring().map_or(0.0, |r| r.seconds()) }
    pub fn replay_on(&self) -> bool { self.router.ring().is_some() }
    /// The drive let the replay down: it starts again in memory.
    pub fn replay_without_disk(&mut self) { self.disk_failed = true; self.replay(true); }
    /// Why the replay takes nothing more.
    pub fn replay_failed(&self) -> Option<String> { self.router.ring()?.failed() }
    pub fn save(&self, job: Job, done: impl FnOnce(std::io::Result<Saved>) + Send + 'static) -> std::io::Result<()> { self.router.save(job, done) }
    pub fn save_bytes(&self, seconds: u32) -> u64 { self.seconds_kbps as u64 * 125 * seconds as u64 / 2 }

    /// False: no picture came out of the encoder yet.
    pub fn record(&self, path: PathBuf, meta: FileMeta, done: impl FnOnce(Done) + Send + 'static) -> std::io::Result<()> {
        let (tracks, camera) = self.router.tracks().ok_or_else(|| std::io::Error::other("no picture yet"))?;
        let camera = camera.and_then(|t| Recorder::start(camera_of(&path), t, meta.clone(), |d| if let Some(e) = d.error { warn!("camera recording: {e}"); }).inspect_err(|e| warn!("camera recording: {e}")).ok());
        let main = Recorder::start(path, tracks, meta, done)?;
        self.router.set_recorders(Some(Arc::new(main)), camera.map(Arc::new));
        self.video.send(Cmd::Key);
        Ok(())
    }
    pub fn recorder(&self) -> Option<Arc<Recorder>> { self.router.recorder() }
    pub fn stop_recording(&self) { self.router.each_recorder(Recorder::stop); }
    pub fn pause_recording(&self, on: bool) {
        self.router.each_recorder(if on { Recorder::pause } else { Recorder::resume });
        if !on { self.video.send(Cmd::Key); }
    }
    /// The recording's file is closed.
    pub fn recording_done(&self) { self.router.set_recorders(None, None); }

    pub fn window(&mut self, w: Option<isize>) { if self.want.window != w { self.want.window = w; self.video.send(Cmd::Window(w)); } }
    pub fn screen(&mut self, s: Screen) { if self.want.screen != s { self.want.screen = s.clone(); self.video.send(Cmd::Screen(Box::new(s))); } }
    pub fn game(&mut self, pid: u32) { self.want.game = pid; if let Some(s) = &self.sound { s.game(pid); } }
    /// Smart Save begins or stops to listen.
    pub fn hear(&mut self, on: bool) {
        if self.sound_config.voice == on { return; }
        self.sound_config.voice = on;
        if let Some(s) = &self.sound { s.configure(self.sound_config.clone()); }
    }
    pub fn ease(&self, n: u8) { self.video.send(Cmd::Ease(n)); }
    /// What is recorded now, shared on the card; the first ask only starts it.
    pub fn preview(&self) -> Option<rune_core::ipc::Preview> { self.video.send(Cmd::Preview); *self.stats().preview.lock().unwrap_or_else(|e| e.into_inner()) }
    pub fn other_way(&self, on: bool) { self.video.send(Cmd::Other(on)); }
    pub fn card(&self) -> windows::Win32::Foundation::LUID { self._gpu.luid }
    pub fn shot(&self) -> mpsc::Receiver<Result<shot::Raw>> { let (tx, rx) = mpsc::channel(); self.video.send(Cmd::Shot(tx)); rx }
    pub fn sound(&self) -> Option<&Sound> { self.sound.as_ref() }
    pub fn stats(&self) -> &video::Stats { self.video.stats() }
    pub fn newest(&self) -> i64 { self.router.newest() }
    pub fn want(&self) -> &Want { &self.want }
    pub fn router(&self) -> Arc<Router> { self.router.clone() }

    /// Whether other settings need another session; else they are taken over now.
    pub fn apply(&mut self, s: &Settings, voice: bool) -> bool {
        let old = &self.want.settings;
        let video = |s: &Settings| { let mut v = s.video.clone(); (v.more, v.ease) = Default::default(); v };
        let camera = |s: &Settings| (s.camera.enabled, s.camera.device.clone(), s.camera.layout, s.camera.separate_file);
        let mode = |s: &Settings| (s.capture.mode, s.capture.monitor_id.clone(), s.capture.every_screen);
        let sound = sound_config(s, voice);
        if video(s) != video(old) || camera(s) != camera(old) && (s.camera.enabled || old.camera.enabled) || mode(s) != mode(old)
            || sound.plan().tracks != self.sound_config.plan().tracks || s.audio.bitrate_kbps != old.audio.bitrate_kbps { return true; }
        if s.camera != old.camera { self.video.send(Cmd::Camera(s.camera.clone())); }
        if s.capture.capture_cursor != old.capture.capture_cursor { self.video.send(Cmd::Cursor(s.capture.capture_cursor)); }
        if (s.audio != old.audio || voice != self.sound_config.voice) && let Some(x) = &self.sound { x.configure(sound.clone()); }
        self.sound_config = sound;
        // What the replay holds stays when only what a save takes of it changed.
        let ring = |r: &Replay| (r.on_disk, r.disk_drive.clone(), r.seconds.max(if r.quick_enabled { r.quick_seconds } else { 0 }));
        let replay = ring(&s.replay) != ring(&old.replay);
        self.want.settings = s.clone();
        if replay && self.want.replay { self.replay(true); }
        false
    }
}

/// NVIDIA's encoder library came after Windows started: the driver was updated, and the card may want a restart first.
fn driver_is_new() -> bool {
    let Some(windows) = std::env::var_os("SystemRoot") else { return false };
    let up = Duration::from_millis(unsafe { windows::Win32::System::SystemInformation::GetTickCount64() });
    std::fs::metadata(PathBuf::from(windows).join(r"System32\nvEncodeAPI64.dll")).and_then(|m| m.created()).ok().and_then(|made| made.elapsed().ok()).is_some_and(|age| age < up)
}

/// "….camera.mp4": where a clip's own camera file is.
pub fn camera_of(clip: &std::path::Path) -> PathBuf { clip.with_extension("camera.mp4") }

/// The sound rows of these settings.
pub fn sound_config(s: &Settings, voice: bool) -> sound::Config {
    sound::Config { audio: s.audio.clone(), game_only: true, voice, start: session_start() }
}
/// One start for every session of this run, so a new session's sound goes on where the last one's clock was.
fn session_start() -> i64 { static T: std::sync::OnceLock<i64> = std::sync::OnceLock::new(); *T.get_or_init(now) }
