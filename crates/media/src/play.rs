use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;
use crate::mft::Free;
use crate::RATE;
use rune_core::packet::{SECOND, Ticks};
use windows::Win32::Foundation::{CloseHandle, HANDLE, PROPERTYKEY, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::Multimedia::WAVE_FORMAT_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, Result, implement};

type Fill = Box<dyn FnMut(&mut [f32]) -> usize + Send>;

/// Sound out through WASAPI (shared, event driven): 48 kHz stereo f32, on a thread that sleeps while paused. Without any
/// device it still takes the sound in time, so a player's clock goes on.
pub struct AudioOut { shared: Arc<Shared>, thread: Option<std::thread::JoinHandle<()>> }

struct Shared { state: Mutex<State>, stir: Event }
#[derive(Default)]
struct State {
    playing: bool,
    flush: bool,
    quit: bool,
    /// The default device is another now.
    moved: bool,
    volume: f32,
    /// Counts flushes: sound filled before one is not played after it.
    turn: u64,
    /// What the device has been given and may not have played yet.
    pieces: VecDeque<Piece>,
    /// Frames of `fill`'s sound given so far.
    given: u64,
    clock: Clock,
}
/// `frames` of sound from `from` on, given to the device at its frame `at` (silence may follow).
struct Piece { at: u64, from: u64, frames: u64 }

/// How far the device is, in frames at 48 kHz since it was last opened or emptied.
#[derive(Default)]
enum Clock { #[default] None, Device(Free<IAudioClock>, u64), Time { since: Option<Instant>, before: f64 } }
impl Clock {
    fn frames(&self, playing: bool) -> u64 {
        match self {
            Clock::None => 0,
            Clock::Device(c, frequency) => {
                let (mut at, mut when) = (0, 0);
                if unsafe { c.GetPosition(&mut at, Some(&mut when)) }.is_err() { return 0; }
                // The position is some milliseconds old; the sound went on.
                let age = if playing { (rune_win::now() - when as i64).clamp(0, SECOND / 20) } else { 0 };
                (at as u128 * RATE as u128 / (*frequency).max(1) as u128) as u64 + age as u64 * RATE as u64 / SECOND as u64
            }
            Clock::Time { since, before } => ((before + since.map_or(0.0, |s| s.elapsed().as_secs_f64())) * RATE as f64) as u64,
        }
    }
    fn is_time(&self) -> bool { matches!(self, Clock::Time { .. }) }
}
impl State {
    fn heard(&self) -> u64 {
        let at = self.clock.frames(self.playing);
        match self.pieces.iter().rev().find(|p| p.at <= at) {
            Some(p) => p.from + (at - p.at).min(p.frames),
            None => self.pieces.front().map_or(self.given, |p| p.from),
        }
    }
}

struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    fn new() -> Result<Event> { unsafe { Ok(Event(CreateEventW(None, false, false, None)?)) } }
    fn set(&self) { unsafe { let _ = SetEvent(self.0); } }
}
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> { self.state.lock().unwrap_or_else(|e| e.into_inner()) }
    fn change(&self, f: impl FnOnce(&mut State)) { f(&mut self.state()); self.stir.set(); }
}

impl AudioOut {
    /// `device`: an endpoint id (None: Windows's default, followed when it changes). `fill` writes the next samples and says how many
    /// frames it wrote; the rest is silence. Starts paused.
    pub fn open(device: Option<&str>, fill: Fill) -> Result<AudioOut> {
        let shared = Arc::new(Shared { state: Mutex::new(State { volume: 1.0, ..Default::default() }), stir: Event::new()? });
        let (s, ready, device) = (shared.clone(), Event::new()?, device.map(rune_win::wide));
        let thread = std::thread::Builder::new().name("sound out".into()).spawn(move || run(&s, ready, device, fill)).map_err(|_| windows::Win32::Foundation::E_OUTOFMEMORY)?;
        Ok(AudioOut { shared, thread: Some(thread) })
    }
    pub fn play(&self) { self.shared.change(|s| s.playing = true); }
    pub fn pause(&self) { self.shared.change(|s| s.playing = false); }
    /// Drops what is queued and counts from 0 again (after a seek).
    pub fn flush(&self) {
        self.shared.change(|s| { (s.flush, s.given) = (true, 0); s.turn += 1; s.pieces.clear(); });
    }
    /// 0.0 to 1.0 (up to 2.0 louder).
    pub fn set_volume(&self, volume: f32) { if volume.is_finite() { self.shared.state().volume = volume.clamp(0.0, 2.0); } }
    /// Time of `fill`'s sound heard since the start or the last flush: the player's clock.
    pub fn position(&self) -> Ticks { (self.shared.state().heard() as i128 * SECOND as i128 / RATE as i128) as i64 }
}
impl Drop for AudioOut {
    fn drop(&mut self) {
        self.shared.change(|s| s.quit = true);
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

struct Device { client: IAudioClient, render: IAudioRenderClient, size: u32 }
/// The device's buffer: short enough for quick pauses, long enough for a busy PC.
const BUFFER: i64 = SECOND / 20;

fn open(devices: &IMMDeviceEnumerator, id: Option<&[u16]>, ready: &Event) -> Result<(Device, Clock)> {
    unsafe {
        let device = match id { Some(id) => devices.GetDevice(PCWSTR(id.as_ptr()))?, None => devices.GetDefaultAudioEndpoint(eRender, eConsole)? };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = WAVEFORMATEX { wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16, nChannels: 2, nSamplesPerSec: RATE, nAvgBytesPerSec: RATE * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        let flags = AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &format, None)?;
        client.SetEventHandle(ready.0)?;
        let clock: IAudioClock = client.GetService()?;
        let frequency = clock.GetFrequency()?;
        Ok((Device { render: client.GetService()?, size: client.GetBufferSize()?, client }, Clock::Device(Free(clock), frequency)))
    }
}

fn run(shared: &Arc<Shared>, ready: Event, id: Option<Vec<u16>>, mut fill: Fill) {
    rune_win::com(true);
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); }
    let devices: Option<IMMDeviceEnumerator> = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
    let watch: IMMNotificationClient = Watch(shared.clone()).into();
    if id.is_none() && let Some(d) = &devices { unsafe { let _ = d.RegisterEndpointNotificationCallback(&watch); } }

    let mut device: Option<Device> = None;
    let (mut opened, mut started, mut written) = (false, false, 0u64);
    // Another device is the default since this one was opened: also when that was while paused.
    let mut stale = false;
    let mut gain = 1.0;
    let mut silent = vec![];
    loop {
        let (playing, flush, moved, quit) = { let mut s = shared.state(); (s.playing, std::mem::take(&mut s.flush), std::mem::take(&mut s.moved), s.quit) };
        if quit { break; }
        stale |= moved;
        if flush && opened {
            if let Some(d) = &device { unsafe { let _ = d.client.Stop(); let _ = d.client.Reset(); } }
            let mut s = shared.state();
            if s.clock.is_time() { s.clock = Clock::Time { since: None, before: 0.0 }; }
            (started, written) = (false, 0);
        }
        // The device itself waits until something is played.
        if playing && (!opened || stale) {
            stale = false;
            if let Some(d) = device.take() { unsafe { let _ = d.client.Stop(); } }
            // The chosen one may be gone: the default then, or none.
            let made = devices.as_ref().and_then(|e| open(e, id.as_deref(), &ready).or_else(|e2| if id.is_some() { open(e, None, &ready) } else { Err(e2) }).map_err(|e| rune_core::info!("no sound device: {e}")).ok());
            let mut s = shared.state();
            // What the last one had and did not play is lost; the clock goes on from what was given.
            s.pieces.clear();
            match made { Some((d, c)) => { device = Some(d); s.clock = c; } None => s.clock = Clock::Time { since: None, before: 0.0 } }
            (opened, started, written) = (true, false, 0);
        }
        if playing != started && opened {
            if playing && let Some(d) = &device { let _ = give(shared, d, &mut fill, &mut written, &mut gain); }
            let fine = match &device { Some(d) => unsafe { if playing { d.client.Start() } else { d.client.Stop() } }.is_ok(), None => true };
            let mut s = shared.state();
            let frames = s.clock.frames(playing);
            if let Clock::Time { since, before } = &mut s.clock { (*since, *before) = if playing { (Some(Instant::now()), *before) } else { (None, frames as f64 / RATE as f64) }; }
            started = playing;
            if !fine { s.moved = true; }
        }
        let wait = match (&device, started) { (Some(_), true) => 1000, (None, true) => 20, _ => INFINITE };
        let which = unsafe { WaitForMultipleObjects(&[shared.stir.0, ready.0], false, wait) };
        if !started || which == WAIT_OBJECT_0 { continue; }
        match &device {
            // Gone (unplugged, format changed): look for one again, not in a hurry.
            Some(d) => if give(shared, d, &mut fill, &mut written, &mut gain).is_err() {
                unsafe { WaitForSingleObject(shared.stir.0, 200); }
                shared.state().moved = true;
            },
            None => {
                let want = { let s = shared.state(); s.clock.frames(true).saturating_sub(written).min(RATE as u64 / 4) } as usize;
                silent.resize(want * 2, 0.0);
                put(shared, &mut silent, &mut fill, &mut written, &mut gain);
            }
        }
    }
    if let Some(d) = &device { unsafe { let _ = d.client.Stop(); } }
    shared.state().clock = Clock::None;
    if id.is_none() && let Some(d) = &devices { unsafe { let _ = d.UnregisterEndpointNotificationCallback(&watch); } }
}
/// Fills what the device has room for.
fn give(shared: &Shared, d: &Device, fill: &mut Fill, written: &mut u64, gain: &mut f32) -> Result<()> {
    unsafe {
        let room = d.size.saturating_sub(d.client.GetCurrentPadding()?);
        if room == 0 { return Ok(()); }
        let to = std::slice::from_raw_parts_mut(d.render.GetBuffer(room)? as *mut f32, room as usize * 2);
        to.fill(0.0);
        put(shared, to, fill, written, gain);
        d.render.ReleaseBuffer(room, 0)
    }
}
fn put(shared: &Shared, to: &mut [f32], fill: &mut Fill, written: &mut u64, gain: &mut f32) {
    let (turn, volume) = { let s = shared.state(); (s.turn, s.volume) };
    let all = to.len() / 2;
    let got = fill(to).min(all);
    to[got * 2..].fill(0.0);
    // Glides to a new volume, or it would crackle.
    let step = (volume - *gain) / got.max(1) as f32;
    if step != 0.0 || volume != 1.0 {
        for f in to[..got * 2].chunks_exact_mut(2) { *gain += step; f[0] = (f[0] * *gain).clamp(-1.0, 1.0); f[1] = (f[1] * *gain).clamp(-1.0, 1.0); }
    }
    *gain = volume;
    let mut s = shared.state();
    if s.turn == turn && got > 0 {
        let from = s.given;
        s.given += got as u64;
        s.pieces.push_back(Piece { at: *written, from, frames: got as u64 });
        let at = s.clock.frames(true);
        while s.pieces.get(1).is_some_and(|p| p.at <= at) { s.pieces.pop_front(); }
    }
    *written += all as u64;
}

#[implement(IMMNotificationClient)]
struct Watch(Arc<Shared>);
impl IMMNotificationClient_Impl for Watch_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> { Ok(()) }
    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
        if flow == eRender && role == eConsole { self.0.change(|s| s.moved = true); }
        Ok(())
    }
    fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn clock_follows_the_sound() {
        let n = Arc::new(Mutex::new(0usize));
        let m = n.clone();
        // One second of sound, then nothing.
        let out = AudioOut::open(None, Box::new(move |to| { let mut n = m.lock().unwrap(); let now = (to.len() / 2).min(48000 - *n); to[..now * 2].fill(0.0); *n += now; now })).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        assert_eq!((out.position(), *n.lock().unwrap()), (0, 0));
        out.play();
        std::thread::sleep(Duration::from_millis(500));
        let a = out.position();
        assert!((SECOND / 5..SECOND * 6 / 10).contains(&a), "{a}");
        out.pause();
        std::thread::sleep(Duration::from_millis(80));
        let b = out.position();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(out.position(), b);
        out.play();
        std::thread::sleep(Duration::from_millis(1100));
        assert_eq!(out.position(), SECOND);
        *n.lock().unwrap() = 0;
        out.flush();
        assert!(out.position() < SECOND / 10);
        std::thread::sleep(Duration::from_millis(300));
        assert!(out.position() > SECOND / 10 && out.position() < SECOND / 2, "{}", out.position());
    }
}
