//! The sound of a session: one thread takes every row's sound about sixteen times a second (Windows keeps it meanwhile),
//! lays it on the engine's clock, mixes and encodes it. With nothing to encode it only measures or listens.
mod client;
pub mod devices;
mod fx;
mod line;
pub mod partition;
pub mod plan;

use client::{Client, Target};
use devices::Change;
use rune_core::ipc::LiveRow;
use rune_core::packet::{Packet, SECOND, Ticks, TrackInfo};
use rune_core::settings::{Audio, AudioSourceKind};
use rune_core::{info, warn};
use rune_media::AacEncoder;
use rune_win::{fore, now};
use line::{Line, Place, Put};
use plan::{Row, Source};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::*;

pub use client::{kept_ms, processes_supported};

/// One AAC frame.
const BLOCK: usize = 1024;
/// A hole of so many frames at least where Windows says it lost some (5 ms).
const LOSS: i64 = 240;
const TICK_MS: u32 = 60;
/// The pace while a client's buffer may be short, or when one lost sound at the usual one.
const QUICK_MS: u32 = 15;
/// A block is mixed this long after its end (100 ms, in frames): what every capture brings by then.
const LATE: i64 = 4800;
/// A device whose packets come later still (Bluetooth) is waited for up to this (600 ms).
const LATEST: i64 = 28_800;

#[derive(Clone)]
pub struct Config { pub audio: Audio, pub game_only: bool, pub voice: bool, pub start: Ticks }
impl Config {
    /// Some row is one program's sound alone.
    pub fn single_programs(&self) -> bool { self.plan().rows.iter().any(|r| matches!(r.source, plan::Source::Programs) && r.kind != rune_core::settings::AudioSourceKind::OtherSounds && r.gain > 0.0) }
    pub fn plan(&self) -> plan::Plan { plan::plan(&self.audio, processes_supported(), self.game_only, self.voice) }
}
pub type Out = Box<dyn FnMut(Packet) + Send>;
/// Hears the microphone: 48 kHz, one channel, and when it began.
pub type Ear = Box<dyn FnMut(&[f32], Ticks) + Send>;

enum Cmd { Config(Box<Config>), Live(Vec<LiveRow>), Stop }
struct Shared {
    wake: HANDLE,
    cmds: Mutex<Vec<Cmd>>,
    levels: Mutex<Vec<(String, f32)>>,
    /// Someone looks at the levels until then.
    levels_until: AtomicI64,
    game: AtomicU32,
    /// Rune's own chime plays until then: what records the whole PC is silent meanwhile.
    chime_until: AtomicI64,
    devices_changed: AtomicBool,
    look: AtomicBool,
    quiet: Mutex<Vec<String>>,
    /// A chosen device that cannot be opened, by its name.
    deaf: Mutex<Option<String>>,
    no_mic: AtomicBool,
    /// How often the thread woke.
    wakes: AtomicU64,
}
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}
impl Shared { fn wake(&self) { unsafe { let _ = SetEvent(self.wake); } } }
impl Drop for Shared { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.wake); } } }

pub struct Sound { shared: Arc<Shared>, thread: Option<JoinHandle<()>> }
impl Sound {
    /// `out`: where the encoded tracks go (their `Packet::track` counts from 1; the picture is 0). None: nothing is encoded.
    pub fn start(config: Config, game: u32, out: Option<Out>, voice: Option<Ear>) -> windows::core::Result<(Sound, Vec<TrackInfo>)> {
        let shared = Arc::new(Shared {
            wake: unsafe { CreateEventW(None, false, false, None)? }, cmds: Mutex::default(), levels: Mutex::default(), levels_until: AtomicI64::new(0), game: AtomicU32::new(game),
            chime_until: AtomicI64::new(0), devices_changed: AtomicBool::new(false), look: AtomicBool::new(true), quiet: Mutex::default(), deaf: Mutex::default(), no_mic: AtomicBool::new(false), wakes: AtomicU64::new(0),
        });
        let (tx, rx) = mpsc::sync_channel(1);
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("Sound".into()).stack_size(256 << 10).spawn(move || {
            rune_win::com(true);
            unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL); }
            {
                let names = config.plan().tracks;
                let tracks: windows::core::Result<Vec<Track>> = if out.is_some() {
                    names.iter().enumerate().map(|(i, _)| Track::new(i as u16 + 1, config.audio.bitrate_kbps)).collect()
                } else { Ok(vec![]) };
                match tracks {
                    Ok(tracks) => {
                        let _ = tx.send(Ok(tracks.iter().zip(&names).map(|(_, n)| rune_media::aac_track(n, config.audio.bitrate_kbps)).collect()));
                        Mixer::new(s, config, tracks, out, voice).run();
                    }
                    Err(e) => { let _ = tx.send(Err(e)); }
                }
            }
            unsafe { windows::Win32::System::Com::CoUninitialize(); }
        }).map_err(|_| windows::core::Error::from_thread())?;
        let tracks = rx.recv().unwrap_or_else(|_| Err(windows::Win32::Foundation::E_FAIL.into()))?;
        Ok((Sound { shared, thread: Some(thread) }, tracks))
    }
    fn send(&self, c: Cmd) { if let Ok(mut v) = self.shared.cmds.lock() { v.push(c); } self.shared.wake(); }
    /// New rows, volumes, filters or devices; the file's tracks must be the same ones (`Config::plan`).
    pub fn configure(&self, c: Config) { self.send(Cmd::Config(Box::new(c))); }
    pub fn live(&self, rows: Vec<LiveRow>) { self.send(Cmd::Live(rows)); }
    pub fn game(&self, pid: u32) { if self.shared.game.swap(pid, Relaxed) != pid { self.shared.look.store(true, Relaxed); self.shared.wake(); } }
    /// The loudest since the last ask, by row (0..1).
    pub fn levels(&self) -> Vec<(String, f32)> {
        self.shared.levels_until.store(now() + 2 * SECOND, Relaxed);
        let mut l = self.shared.levels.lock().unwrap_or_else(|e| e.into_inner());
        let v = l.clone();
        for r in l.iter_mut() { r.1 = 0.0; }
        v
    }
    pub fn chime(&self, until: Ticks) { self.shared.chime_until.store(until, Relaxed); }
    /// Rows with nothing to record now (their app is closed).
    pub fn quiet(&self) -> Vec<String> { self.shared.quiet.lock().map(|q| q.clone()).unwrap_or_default() }
    pub fn deaf(&self) -> Option<String> { self.shared.deaf.lock().unwrap_or_else(|e| e.into_inner()).clone() }
    pub fn no_mic(&self) -> bool { self.shared.no_mic.load(Relaxed) }
    pub fn wakes(&self) -> u64 { self.shared.wakes.load(Relaxed) }
}
impl Drop for Sound {
    fn drop(&mut self) {
        self.send(Cmd::Stop);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

/// Windows's encoder, or a development run's stand-in.
enum Encoder {
    Windows(AacEncoder),
    #[cfg(debug_assertions)]
    Fake(crate::fake::Aac),
}
impl Encoder {
    fn new(kbps: u32, index: u16) -> windows::core::Result<Encoder> {
        #[cfg(debug_assertions)]
        if crate::fake() || cfg!(test) { return Ok(Encoder::Fake(crate::fake::Aac::new(index))); }
        Ok(Encoder::Windows(AacEncoder::new(48_000, 2, kbps, index)?))
    }
    fn push(&mut self, sound: &[f32], pts: Ticks, out: &mut dyn FnMut(Packet)) -> windows::core::Result<()> {
        match self {
            Encoder::Windows(e) => e.push(sound, pts, out),
            #[cfg(debug_assertions)]
            Encoder::Fake(e) => { e.push(sound, pts, out); Ok(()) }
        }
    }
    fn finish(&mut self, out: &mut dyn FnMut(Packet)) -> windows::core::Result<()> {
        match self {
            Encoder::Windows(e) => e.finish(out),
            #[cfg(debug_assertions)]
            Encoder::Fake(_) => Ok(()),
        }
    }
}
/// An encoder takes nine megabytes: a track has one while there is sound for it, made aside in the tenth of a second before that sound is mixed.
enum Coder { None, Coming(mpsc::Receiver<windows::core::Result<Encoder>>), There(Encoder) }
/// One track's encoder. Silence goes on as copies of the encoder's own silent packet, which costs nothing.
struct Track { index: u16, kbps: u32, coder: Coder, silent: u32, last: Option<Arc<[u8]>>, resting: bool, rested: u32, next: Ticks }
/// Silent frames through the encoder before its packets hold nothing but silence.
const SETTLED: u32 = 6;
/// Silent frames after which the encoder goes (a minute).
const IDLE: u32 = 60 * 48_000 / BLOCK as u32;
impl Track {
    /// The first one, the mix, has its encoder from the start and keeps it: what does not work is known at once.
    fn new(index: u16, kbps: u32) -> windows::core::Result<Track> {
        let silence = if index == 1 { None } else { silence(kbps) };
        let coder = if silence.is_none() { Coder::There(Encoder::new(kbps, index)?) } else { Coder::None };
        Ok(Track { index, kbps, coder, silent: 0, resting: silence.is_some(), last: silence, rested: 0, next: Ticks::MIN })
    }
    /// Sound is on its way.
    fn wake(&mut self) {
        if !matches!(self.coder, Coder::None) { return; }
        let (tx, rx) = mpsc::sync_channel(1);
        let (kbps, index) = (self.kbps, self.index);
        let made = std::thread::Builder::new().name("Open sound".into()).stack_size(256 << 10).spawn(move || {
            rune_win::com(true);
            // The sound's own: it waits for this.
            unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL); }
            let _ = tx.send(Encoder::new(kbps, index));
            unsafe { windows::Win32::System::Com::CoUninitialize(); }
        });
        // Else it is made when it is needed.
        if made.is_ok() { self.coder = Coder::Coming(rx); }
    }
    fn encoder(&mut self) -> windows::core::Result<&mut Encoder> {
        if !matches!(self.coder, Coder::There(_)) {
            let e = match std::mem::replace(&mut self.coder, Coder::None) { Coder::Coming(rx) => rx.recv().ok().and_then(|e| e.ok()), _ => None };
            self.coder = Coder::There(match e { Some(e) => e, None => Encoder::new(self.kbps, self.index)? });
        }
        match &mut self.coder { Coder::There(e) => Ok(e), _ => Err(windows::Win32::Foundation::E_FAIL.into()) }
    }
    fn feed(&mut self, sound: Option<&[f32]>, pts: Ticks, out: &mut dyn FnMut(Packet)) -> windows::core::Result<()> {
        const FRAME: Ticks = BLOCK as i64 * 625 / 3;
        if sound.is_some() || !self.resting { self.encoder()?; }
        let Track { last, next, coder, .. } = self;
        let mut pass = |p: Packet| {
            // An encoder started again gives a frame from before its start: that place is taken.
            if p.pts < next.saturating_sub(FRAME / 2) { return; }
            *next = p.pts + FRAME;
            *last = Some(p.data.clone());
            out(p);
        };
        if let Coder::There(e) = coder {
            match sound {
                Some(s) => { (self.silent, self.resting) = (0, false); return e.push(s, pts, &mut pass); }
                None if self.resting => {}
                None if self.silent < SETTLED => { self.silent += 1; return e.push(&SILENCE, pts, &mut pass); }
                None => { e.finish(&mut pass)?; (self.resting, self.rested) = (true, 0); }
            }
        }
        self.rested = self.rested.saturating_add(1);
        if self.rested == IDLE && self.index != 1 { self.coder = Coder::None; }
        if let Some(data) = last.clone() && pts >= next.saturating_sub(FRAME / 2) {
            *next = pts + FRAME;
            out(Packet { track: self.index, pts, dts: pts, duration: FRAME, key: true, data });
        }
        Ok(())
    }
    fn finish(&mut self, out: &mut dyn FnMut(Packet)) { if !self.resting && let Coder::There(e) = &mut self.coder { let _ = e.finish(out); } }
}
/// The packet an encoder of this bitrate makes of nothing but silence, found once. None: there is no encoder.
fn silence(kbps: u32) -> Option<Arc<[u8]>> {
    static KNOWN: Mutex<Option<(u32, Arc<[u8]>)>> = Mutex::new(None);
    let mut k = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, p)) = k.as_ref().filter(|k| k.0 == kbps) { return Some(p.clone()); }
    let mut last = None;
    let mut keep = |p: Packet| last = Some(p.data);
    let mut e = Encoder::new(kbps, 0).ok()?;
    for i in 0..SETTLED { e.push(&SILENCE, i as i64 * BLOCK as i64 * 625 / 3, &mut keep).ok()?; }
    e.finish(&mut keep).ok()?;
    *k = Some((kbps, last.clone()?));
    last
}
static SILENCE: [f32; BLOCK * 2] = [0.0; BLOCK * 2];

struct Capture {
    target: Target, client: Option<Client>, opening: Option<mpsc::Receiver<windows::core::Result<Client>>>, place: Place, mic: Option<fx::Mic>, pending: Vec<f32>, pending_at: i64,
    /// The device it is on; when it was opened, when it is tried again, and how often it failed in a row.
    opened: String, since: Ticks, retry: Ticks, fails: u32,
}
impl Capture {
    fn new(target: Target, row: &Row) -> Capture {
        Capture { target, client: None, opening: None, place: Place::default(), mic: fx::Mic::new(row.noise, row.gate), pending: vec![], pending_at: 0, opened: String::new(), since: 0, retry: 0, fails: 0 }
    }
    /// Opens it, or takes it over once it is open.
    fn look(&mut self, t: Ticks, e: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>) {
        if self.client.is_some() { if self.fails > 0 && t - self.since > 5 * SECOND { self.fails = 0; } return; }
        let Some(rx) = &self.opening else {
            if t >= self.retry { self.opened = self.device(e); self.opening = Some(Client::open(&self.target)); }
            return;
        };
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => {}
            Ok(Ok(c)) => {
                info!("sound: {} opened{}", c.name(), c.room_ms().map(|r| format!(", {r} ms")).unwrap_or_default());
                (self.client, self.opening, self.place, self.since) = (Some(c), None, Place::default(), t);
                self.pending.clear();
            }
            Ok(Err(e)) => { if self.fails == 0 { warn!("sound: {:?} did not open: {e}", self.target); } self.failed(t); }
            Err(_) => self.failed(t),
        }
    }
    /// It is tried again in 1, 2, 4... seconds: a program after a minute at most, a device (one an app has for itself) after five.
    fn failed(&mut self, t: Ticks) {
        (self.client, self.opening) = (None, None);
        self.retry = t + (SECOND << self.fails.min(6)).min(if matches!(self.target, Target::Process(_)) { 60 } else { 5 } * SECOND);
        self.fails += 1;
    }
    /// It ended by itself: at once again when it had run for a while.
    fn ended(&mut self, t: Ticks) { if t - self.since > 5 * SECOND { self.fails = 0; (self.client, self.retry) = (None, t); } else { self.failed(t); } }
    fn again(&mut self) { (self.client, self.opening, self.retry, self.fails) = (None, None, 0, 0); }
    /// One failure is a device that changes; two in a row mean its sound cannot be had.
    fn failing(&self) -> bool { self.client.is_none() && self.fails >= 2 }
    /// The device its setting means now.
    fn device(&self, e: Option<&windows::Win32::Media::Audio::IMMDeviceEnumerator>) -> String {
        match (&self.target, e) {
            (Target::Input(id), Some(e)) => devices::find(e, id, false).map(|d| devices::id_of(&d)).unwrap_or_default(),
            (Target::Output(id), Some(e)) => devices::find(e, id, true).map(|d| devices::id_of(&d)).unwrap_or_default(),
            _ => String::new(),
        }
    }
}

/// `out_of_mix`: its sound is in what stands in for another row already. `stands_in`: it is that.
struct Strip { row: Row, gain: f32, line: Line, captures: Vec<Capture>, peak: f32, out_of_mix: bool, stands_in: bool }
impl Strip {
    fn tracks(&self) -> u8 { if self.out_of_mix { self.row.tracks & !1 } else { self.row.tracks } }
    /// All PC sound, as a playback device plays it.
    fn is_all(&self) -> bool { self.row.id == "system" && matches!(self.row.source, Source::Output(_)) && !self.stands_in }
    /// A row of one named program (the game, Discord, an added app).
    fn is_app(&self) -> bool { self.row.source == Source::Programs && self.row.kind != AudioSourceKind::OtherSounds }
}

struct Mixer {
    shared: Arc<Shared>, config: Config, strips: Vec<Strip>, tracks: Vec<Track>, out: Option<Out>, voice: Option<Ear>,
    /// The next frame to mix, by its number since `config.start`; `late`: how long after it that happens.
    next: i64, late: i64, limiter: fx::Limiter, enumerator: Option<windows::Win32::Media::Audio::IMMDeviceEnumerator>, watch: Option<devices::Watch>,
    /// Kept while they run: an app's session closes in its silence, and the start of its next sound would be lost.
    kept: HashSet<u32>, on_devices: devices::RowPlayers, looked: Ticks,
    /// The rows whose sound cannot be had and the rows that play off the main device, as what stands in was last set for.
    failing: Vec<String>, off_main: HashSet<String>, stood: Option<(bool, Vec<String>, Vec<String>)>,
    /// How often it looks, and the holes that were losses.
    pace: u32, losses: u32,
    buffers: Vec<Vec<f32>>, fold: Vec<f32>, mono: Vec<f32>, failed: bool,
}
impl Mixer {
    fn new(shared: Arc<Shared>, config: Config, tracks: Vec<Track>, out: Option<Out>, voice: Option<Ear>) -> Mixer {
        let enumerator = if crate::fake() { None } else { devices::enumerator().inspect_err(|e| warn!("sound: no devices: {e}")).ok() };
        let tell = shared.clone();
        let watch = enumerator.as_ref().and_then(|e| devices::Watch::new(e, Arc::new(move |c| {
            tell.look.store(true, Relaxed);
            if c == Change::Devices { tell.devices_changed.store(true, Relaxed); tell.wake(); }
        })).ok());
        let mut m = Mixer { shared, config: config.clone(), strips: vec![], tracks, out, voice, next: 0, late: LATE, limiter: Default::default(), enumerator, watch, kept: HashSet::new(), on_devices: Default::default(), looked: 0, failing: vec![], off_main: HashSet::new(), stood: None, pace: TICK_MS, losses: 0,
            buffers: vec![vec![0.0; BLOCK * 2]; rune_core::settings::OWN_TRACKS + 2], fold: vec![], mono: vec![], failed: false };
        m.next = m.frame(now());
        m.next -= m.next.rem_euclid(BLOCK as i64);
        m.configure(config);
        m
    }
    fn frame(&self, t: Ticks) -> i64 { (t - self.config.start) * 3 / 625 }

    fn run(mut self) {
        loop {
            unsafe { WaitForSingleObject(self.shared.wake, self.pace); }
            self.shared.wakes.fetch_add(1, Relaxed);
            let cmds = std::mem::take(&mut *self.shared.cmds.lock().unwrap_or_else(|e| e.into_inner()));
            for c in cmds {
                match c {
                    Cmd::Stop => { self.stop(); return; }
                    Cmd::Config(c) => self.configure(*c),
                    Cmd::Live(rows) => for r in rows {
                        for s in self.strips.iter_mut().filter(|s| s.row.id == r.id) { s.row.gain = if r.muted { 0.0 } else { r.volume.clamp(0.0, 2.0) as f32 }; }
                    },
                }
            }
            if self.shared.devices_changed.swap(false, Relaxed) { self.devices_changed(); }
            let t = now();
            // The look asked for by a new sound; and now and then anyway, for apps that closed or came silently.
            if (self.shared.look.load(Relaxed) && t - self.looked > SECOND / 2) || t - self.looked > 15 * SECOND { self.look(t); }
            self.read(t);
            self.stand_in();
            for s in self.strips.iter().filter(|s| s.line.any() && s.row.gain > 0.0) {
                let on = s.tracks();
                for (k, t) in self.tracks.iter_mut().enumerate() { if on >> k & 1 == 1 { t.wake(); } }
            }
            self.mix(t);
            if self.out.is_some() { crate::trail::look(t); }
        }
    }
    fn stop(&mut self) {
        if let Some(out) = &mut self.out { for t in &mut self.tracks { t.finish(&mut |p| out(p)); } }
    }

    fn configure(&mut self, c: Config) {
        let plan = c.plan();
        let early = plan.rows.iter().map(|r| -r.offset_ms as i64 * 48).max().unwrap_or(0).max(0);
        (self.late, self.pace, self.losses) = (LATE + early, TICK_MS, 0);
        let mut old = std::mem::take(&mut self.strips);
        old.retain(|s| !s.stands_in);
        self.stood = None;
        self.strips = plan.rows.into_iter().map(|row| {
            let room = 24_000 + self.late + (row.offset_ms.max(0) as i64) * 48;
            let line = Line::new(room as usize, self.next);
            match old.iter().position(|s| s.row.id == row.id && s.row.source == row.source && s.row.kind == row.kind) {
                Some(i) => {
                    let mut s = old.swap_remove(i);
                    if (s.row.noise, s.row.gate) != (row.noise, row.gate) { for c in &mut s.captures { c.mic = fx::Mic::new(row.noise, row.gate); c.pending.clear(); } }
                    if s.row.offset_ms != row.offset_ms { s.line = line; for c in &mut s.captures { c.place = Place::default(); } } else { s.line.grow(room as usize); }
                    s.out_of_mix = false;
                    s.row = row;
                    s
                }
                None => {
                    let captures = match &row.source {
                        Source::Input(id) => vec![Capture::new(Target::Input(id.clone()), &row)],
                        Source::Output(id) => vec![Capture::new(Target::Output(id.clone()), &row)],
                        Source::Programs => vec![],
                    };
                    Strip { gain: row.gain, row, line, captures, peak: 0.0, out_of_mix: false, stands_in: false }
                }
            }
        }).collect();
        self.config = Config { start: self.config.start, ..c };
        *self.shared.levels.lock().unwrap_or_else(|e| e.into_inner()) = self.strips.iter().filter(|s| !s.row.id.is_empty()).map(|s| (s.row.id.clone(), 0.0)).collect();
        let listens = self.strips.iter().any(|s| s.row.source == Source::Programs || s.is_all());
        if let Some(w) = &mut self.watch { w.sessions(listens); }
        self.shared.look.store(true, Relaxed);
        self.looked = 0;
    }
    fn devices_changed(&mut self) {
        let listens = self.strips.iter().any(|s| s.row.source == Source::Programs || s.is_all());
        if let Some(w) = &mut self.watch { w.sessions(listens); }
        let e = self.enumerator.clone();
        for c in self.strips.iter_mut().flat_map(|s| &mut s.captures) {
            // One being opened may be for the device before.
            if c.client.is_none() || !matches!(c.target, Target::Process(_)) && c.device(e.as_ref()) != c.opened { c.again(); }
        }
    }

    /// Finds the programs of each row.
    fn look(&mut self, t: Ticks) {
        self.shared.look.store(false, Relaxed);
        self.looked = t;
        if self.strips.iter().any(|s| s.row.source == Source::Programs) {
            let found = self.programs();
            for s in self.strips.iter_mut().filter(|s| s.row.source == Source::Programs) {
                let want = found.get(&s.row.id).map(Vec::as_slice).unwrap_or(&[]);
                s.captures.retain(|c| matches!(c.target, Target::Process(p) if want.contains(&p)));
                for &pid in want.iter().take(32) {
                    if !s.captures.iter().any(|c| c.target == Target::Process(pid)) { s.captures.push(Capture::new(Target::Process(pid), &s.row)); }
                }
            }
        }
        // A voice chat on Windows's device for calls belongs to all the PC's sound.
        if let Some(e) = self.enumerator.clone() {
            for s in self.strips.iter_mut().filter(|s| s.is_all()) {
                let Source::Output(id) = &s.row.source else { continue };
                let calls = devices::calls_beside(&e, id);
                if s.captures.get(1).map(|c| &c.target) == calls.as_ref().map(|c| Target::Output(c.clone())).as_ref() { continue; }
                info!("sound: the device for calls is recorded {}", if calls.is_some() { "too" } else { "no more" });
                s.captures.truncate(1);
                s.captures.extend(calls.map(|c| Capture::new(Target::Output(c), &s.row)));
            }
            let deaf = self.strips.iter().filter(|s| s.row.tracks != 0 && s.row.gain > 0.0).filter_map(|s| s.captures.first().filter(|c| c.failing())).find_map(|c| match &c.target { Target::Input(id) | Target::Output(id) => devices::name(&e, id), _ => None });
            *self.shared.deaf.lock().unwrap_or_else(|e| e.into_inner()) = deaf;
        }
        *self.shared.quiet.lock().unwrap_or_else(|e| e.into_inner()) = self.strips.iter().filter(|s| s.captures.is_empty() && !s.row.id.is_empty()).map(|s| s.row.id.clone()).collect();
    }
    fn programs(&mut self) -> HashMap<String, Vec<u32>> {
        let game = self.shared.game.load(Relaxed);
        let procs: Vec<partition::Proc> = fore::processes().into_iter().map(|(pid, parent, name)| partition::Proc { pid, parent, name }).collect();
        let e = self.enumerator.as_ref();
        let outputs: Vec<String> = self.strips.iter().filter(|s| !s.stands_in).filter_map(|s| match &s.row.source { Source::Output(id) => e.and_then(|e| devices::find(e, id, true).ok()).map(|d| devices::id_of(&d)), _ => None }).collect();
        let players = e.map(|e| devices::players(e, &outputs)).unwrap_or_default();
        let on_outputs = self.on_devices.look(&players, !outputs.is_empty());
        let running: HashSet<u32> = procs.iter().map(|p| p.pid).collect();
        self.kept.retain(|p| running.contains(p) && !on_outputs.contains(p));
        self.kept.extend(&players.all);
        let a = &self.config.audio;
        let targets = a.sources.iter().filter(|r| r.kind == AudioSourceKind::App).map(|r| (r.id.clone(), r.target.clone())).collect();
        let has = |list: &[String], n: &str| list.iter().any(|x| x.eq_ignore_ascii_case(n));
        let rows: Vec<Row> = self.strips.iter().filter(|s| !s.stands_in).map(|s| s.row.clone()).collect();
        let found = partition::assign(&procs, &self.kept, &partition::Input {
            game, rows: &rows, targets: &targets, on_outputs: &on_outputs, own_name: "RuneRecorder",
            left_out: &|n| has(&a.other_left_out, n) || partition::is_mixer(n) && !has(&a.other_kept_in, n),
        }, &Processes(Default::default()));
        self.off_main.clear();
        if !self.failing.is_empty() && !players.elsewhere.is_empty() {
            for (row, tops) in &found {
                let tree = partition::under(&procs, tops);
                if tree.iter().any(|p| players.elsewhere.contains(p)) && !tree.iter().any(|p| players.on_main.contains(p)) { self.off_main.insert(row.clone()); }
            }
        }
        let other = rows.iter().find(|r| r.kind == AudioSourceKind::OtherSounds).and_then(|r| found.get(&r.id));
        self.kept = other.into_iter().flatten().copied().collect();
        found
    }

    fn read(&mut self, t: Ticks) {
        let start = self.config.start;
        let (mut no_mic, mut tardy, mut short) = (false, 0, false);
        for s in &mut self.strips {
            let Strip { row, line, captures, .. } = s;
            let offset = row.offset_ms as i64 * 48;
            let mic = matches!(row.source, Source::Input(_));
            for c in captures {
                c.look(t, self.enumerator.as_ref());
                let Some(client) = &mut c.client else { no_mic |= row.kind == AudioSourceKind::Microphone && c.fails > 0; continue };
                let room = client.room_ms();
                short |= client.is_short(TICK_MS);
                let (place, fx, pending, pending_at) = (&mut c.place, &mut c.mic, &mut c.pending, &mut c.pending_at);
                // The filters hold a block back and give it out later still.
                let back = fx.as_ref().map_or(0, |f| f.delay() + fx::BLOCK as i64);
                let (mono, mut voice) = (&mut self.mono, if row.voice { self.voice.as_mut() } else { None });
                let done = client.read(&mut self.fold, |piece| {
                    let (n, sound) = (piece.frames, piece.sound);
                    let due = piece.at.map(|at| (at - start) * 3 / 625 + offset);
                    let Put { at, frames: made, lap, joined, hole } = place.put(due, (t - start) * 3 / 625 + offset - n as i64, n, piece.broken);
                    // Sound lost between two looks: Windows kept less than was asked for.
                    if piece.broken && room.is_none_or(|r| r < TICK_MS * 4) && (LOSS..LOSS * 60).contains(&hole) { self.losses += 1; }
                    if joined && row.tracks != 0 { tardy = tardy.max(line.next() - at + back); }
                    if joined && line.next() - at > LATEST && place.go_blind() { info!("sound: a device's times are far from the clock: its reads count"); tardy = 0; }
                    if mic {
                        match sound { Some(s) => fx::voice(s, mono), None => { mono.clear(); mono.resize(n, 0.0); } }
                        if let Some(v) = &mut voice { v(mono, start + (at - offset) * 625 / 3); }
                    }
                    if row.tracks == 0 { return; }
                    if let Some(fx) = fx {
                        if !joined || lap > 0 { pending.clear(); }
                        if lap > 0 { return; }
                        if pending.is_empty() { *pending_at = at; }
                        pending.extend((0..made).map(|i| line::stretched_mono(mono, made, i)));
                        let whole = pending.len() / fx::BLOCK * fx::BLOCK;
                        for (i, b) in pending[..whole].chunks_exact_mut(fx::BLOCK).enumerate() {
                            fx.run(b);
                            line.add(*pending_at + (i * fx::BLOCK) as i64 - fx.delay(), fx::BLOCK, |i| [b[i]; 2]);
                        }
                        pending.drain(..whole);
                        *pending_at += whole as i64;
                    } else if let Some(s) = sound {
                        let empty = |c: usize| s.iter().skip(c).step_by(2).all(|x| x.abs() < 1e-5);
                        let to = at + lap as i64;
                        if mic && (empty(0) || empty(1)) { line.add(to, made - lap, |i| [line::stretched_mono(mono, made, i + lap); 2]); }
                        else if made == n { line.add_all(to, &s.as_chunks().0[lap..n]); }
                        else { line.add(to, made - lap, |i| line::stretched(s, n, made, i + lap)); }
                    }
                });
                if let Err(e) = done { info!("sound: {} ended: {e}", client.name()); c.ended(t); }
            }
        }
        self.shared.no_mic.store(no_mic, Relaxed);
        let pace = if short || self.losses >= 3 { QUICK_MS } else { TICK_MS };
        if self.pace != pace { info!("sound: read every {pace} ms{}", if self.losses >= 3 { ": some was lost" } else if short { ": Windows says it keeps little of it" } else { "" }); self.pace = pace; }
        // A device's packets came after their block was mixed: from now on that is done later.
        if tardy > 0 && self.late < LATEST {
            self.late = (self.late + tardy + 480).min(LATEST);
            info!("sound: a device is slow: mixed {} ms late", self.late / 48);
            for s in &mut self.strips { s.line.grow((24_000 + self.late + s.row.offset_ms.max(0) as i64 * 48) as usize); }
        }
    }

    /// An app's own sound cannot be had: all the PC's stands in for it meanwhile, on its track and in the mix, where the
    /// rows it holds already are left out. Never while an app is muted: it would be heard in there.
    fn stand_in(&mut self) {
        let failing: Vec<String> = self.strips.iter().filter(|s| s.is_app() && s.row.gain > 0.0 && s.captures.iter().any(Capture::failing)).map(|s| s.row.id.clone()).collect();
        if failing != self.failing { self.shared.look.store(true, Relaxed); self.failing = failing; }
        if self.failing.is_empty() && self.stood.is_none() { return; }
        let muted = self.strips.iter().any(|s| s.row.source == Source::Programs && s.row.gain == 0.0);
        let mut off: Vec<String> = self.off_main.iter().cloned().collect();
        off.sort();
        let plan = (!self.failing.is_empty()).then(|| (!muted, self.failing.clone(), off));
        if plan == self.stood { return; }
        self.strips.retain(|s| !s.stands_in);
        let used = plan.as_ref().is_some_and(|p| p.0);
        for s in &mut self.strips { s.out_of_mix = used && s.row.source == Source::Programs && !self.off_main.contains(&s.row.id); }
        match &plan {
            Some((true, rows, _)) => {
                info!("sound: {} cannot be recorded: all the PC's sound in their place meanwhile", rows.join(", "));
                let of = |id: &String| self.strips.iter().find(|s| s.row.id == *id);
                let tracks = rows.iter().filter_map(of).fold(1, |t, s| t | s.row.tracks);
                let gain = match &rows[..] { [one] => of(one).map_or(1.0, |s| s.row.gain), _ => 1.0 };
                let row = Row { id: rows[0].clone(), kind: AudioSourceKind::Output, source: Source::Output("default".into()), gain, tracks, offset_ms: 0, noise: false, gate: false, voice: false };
                let capture = Capture::new(Target::Output("default".into()), &row);
                self.strips.push(Strip { gain, line: Line::new((24_000 + self.late) as usize, self.next), captures: vec![capture], peak: 0.0, out_of_mix: false, stands_in: true, row });
            }
            Some((false, rows, _)) => info!("sound: {} cannot be recorded, and all the PC's sound would hold a muted app: nothing in their place", rows.join(", ")),
            None => info!("sound: every app's own sound again"),
        }
        self.stood = plan;
    }

    fn mix(&mut self, t: Ticks) {
        let end = self.frame(t) - self.late;
        if end - self.next > 480_000 {
            // The PC slept or the thread was held for long: go on from now.
            let skip = (end - self.next) / BLOCK as i64 * BLOCK as i64;
            self.next += skip;
            for s in &mut self.strips { s.line = Line::new((24_000 + self.late + s.row.offset_ms.max(0) as i64 * 48) as usize, self.next); }
        }
        while self.next + BLOCK as i64 <= end { self.block(t); self.next += BLOCK as i64; }
        if t < self.shared.levels_until.load(Relaxed) {
            let mut l = self.shared.levels.lock().unwrap_or_else(|e| e.into_inner());
            for s in &mut self.strips {
                if let Some(r) = l.iter_mut().find(|r| r.0 == s.row.id) { r.1 = r.1.max(s.peak.min(1.0)); }
                s.peak = 0.0;
            }
        }
    }
    fn block(&mut self, t: Ticks) {
        let pts = self.config.start + self.next * 625 / 3;
        let metered = t < self.shared.levels_until.load(Relaxed);
        let chime = pts < self.shared.chime_until.load(Relaxed);
        let (scratch, tracks) = self.buffers.split_last_mut().expect("made with seven");
        let mut used = 0u8;
        for s in &mut self.strips {
            let on = s.tracks();
            if on == 0 && !metered { s.line.take(scratch); continue; }
            let to = if chime && matches!(s.row.source, Source::Output(_)) { 0.0 } else { s.row.gain };
            let from = std::mem::replace(&mut s.gain, to);
            if !s.line.take(scratch) || from == 0.0 && to == 0.0 { continue; }
            if from != to {
                let step = (to - from) / BLOCK as f32;
                for (i, f) in scratch.chunks_exact_mut(2).enumerate() {
                    let g = from + step * i as f32;
                    f[0] *= g;
                    f[1] *= g;
                }
            } else if to != 1.0 { for s in scratch.iter_mut() { *s *= to; } }
            if metered { s.peak = scratch.iter().fold(s.peak, |m, x| m.max(x.abs())); }
            for (k, track) in tracks.iter_mut().enumerate().filter(|(k, _)| on >> k & 1 == 1) {
                if used >> k & 1 == 0 { track.copy_from_slice(scratch); used |= 1 << k; }
                else { for (a, b) in track.iter_mut().zip(scratch.iter()) { *a += b; } }
            }
        }
        let Some(out) = &mut self.out else { return };
        if used & 1 == 1 { self.limiter.run(&mut tracks[0]); }
        for (k, track) in self.tracks.iter_mut().enumerate() {
            if let Err(e) = track.feed((used >> k & 1 == 1).then_some(&tracks[k][..]), pts, &mut |p| out(p)) && !std::mem::replace(&mut self.failed, true) { warn!("sound: track {k} not encoded: {e}"); }
        }
    }
}

/// What the partition asks about processes, each asked once a look.
struct Processes(std::cell::RefCell<HashMap<u32, Option<u64>>>);
impl partition::Look for Processes {
    fn started(&self, pid: u32) -> Option<u64> { *self.0.borrow_mut().entry(pid).or_insert_with(|| crate::perf::started(pid)) }
    fn path(&self, pid: u32) -> Option<std::path::PathBuf> { fore::path_of(pid) }
    fn install_folder(&self, exe: &std::path::Path) -> Option<std::path::PathBuf> { crate::games::install_folder(exe) }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Whether a track has an encoder or none, its packets lie side by side and say what it was fed.
    #[test]
    fn a_track_has_an_encoder_only_while_it_sounds() {
        let frame = |n: i64| n * BLOCK as i64 * 625 / 3;
        let loud = vec![1.0f32; BLOCK * 2];
        let mut t = Track::new(3, 192).unwrap();
        assert!(matches!(t.coder, Coder::None));
        let mut got: Vec<(i64, u8)> = vec![];
        let mut n = 0;
        let mut feed = |t: &mut Track, sound: bool, count: u32| for _ in 0..count { t.feed(sound.then_some(&loud[..]), frame(n), &mut |p| got.push((p.pts, p.data[0]))).unwrap(); n += 1; };
        feed(&mut t, false, 100);
        assert!(matches!(t.coder, Coder::None));
        t.wake();
        assert!(matches!(t.coder, Coder::Coming(_)));
        t.wake();
        feed(&mut t, true, 10);
        assert!(matches!(t.coder, Coder::There(_)));
        // A pause keeps it, a minute's silence does not; sound that comes unannounced gets one all the same.
        feed(&mut t, false, IDLE - 1);
        assert!(matches!(t.coder, Coder::There(_)));
        feed(&mut t, false, SETTLED + 1);
        assert!(matches!(t.coder, Coder::None));
        feed(&mut t, true, 5);
        assert!(got.windows(2).all(|w| (w[1].0 - w[0].0 - frame(1)).abs() <= 1), "no hole and none twice");
        let heard: Vec<usize> = got.iter().enumerate().filter(|g| g.1.1 == 255).map(|g| g.0).collect();
        assert_eq!((got.len(), heard.len(), heard[0], *heard.last().unwrap()), (n as usize, 15, 100, n as usize - 1));
        assert!(matches!(Track::new(1, 192).unwrap().coder, Coder::There(_)), "the mix always has one");
    }
    /// Whatever sound this PC has or lacks: it starts, tells the levels of its rows and ends.
    #[test]
    fn listens_with_or_without_devices() {
        rune_win::com(true);
        let audio = Audio { layout: rune_core::settings::AudioLayout::Together, ..Default::default() };
        let heard = Arc::new(AtomicU32::new(0));
        let h = heard.clone();
        let (s, tracks) = Sound::start(Config { audio, game_only: true, voice: true, start: now() }, 0, None, Some(Box::new(move |x, _| { h.fetch_add(x.len() as u32, Relaxed); }))).unwrap();
        assert!(tracks.is_empty());
        std::thread::sleep(std::time::Duration::from_millis(1500));
        assert_eq!(s.levels().iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["system", "mic"]);
        println!("microphone: {} (heard {} frames)", !s.no_mic(), heard.load(Relaxed));
        assert!(s.no_mic() || heard.load(Relaxed) > 24_000);
        drop(s);
    }
}
