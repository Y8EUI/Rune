//! The edit's sound on this PC: files read for the mixer, noise taken out, waveforms, and the voice-over's microphone.
//! The mix itself (levels, fades, speed, loudness, limiter) is `rune_core::edit::dsp`.
use rune_core::edit::dsp::{Even, Mixer, Opener, Peaks, PcmSource, SoundRef};
use rune_core::edit::{Clean, Project, resolve};
use rune_core::packet::{SECOND, Ticks};
use rune_media::AudioReader;
use nnnoiseless::DenoiseState;
use std::collections::HashMap;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, Result};

const RATE: i64 = 48_000;

/// A mixer for an edit that reads its files from this PC.
pub fn mixer(p: Arc<Project>) -> Mixer { Mixer::new(p, opener()) }
pub fn opener() -> Opener {
    Box::new(|r: &SoundRef| {
        let made = FileSound::open(r).inspect_err(|e| rune_core::warn!("a sound of the edit could not be read: {e}")).ok()?;
        Some(if r.even { Box::new(Even::new(Box::new(made))) as Box<dyn PcmSource> } else { Box::new(made) })
    })
}

/// Steady noise (a fan, hiss) taken out of a voice, ear by ear.
struct Cleaner {
    ears: [Box<DenoiseState<'static>>; 2],
    /// How much of what it hears as noise goes, 0..1.
    strength: f32,
    /// The frame before (once there is one), then what is not cleaned yet.
    held: Vec<f32>,
    fresh: bool,
}
impl Cleaner {
    const FRAME: usize = DenoiseState::FRAME_SIZE;
    fn new(strength: f32) -> Cleaner { Cleaner { ears: [DenoiseState::new(), DenoiseState::new()], strength, held: vec![], fresh: true } }
    /// Takes sound in, gives it out cleaned one frame (10 ms) later, that first frame left out.
    fn push(&mut self, sound: &[f32], out: &mut Vec<f32>) {
        self.held.extend_from_slice(sound);
        let mut used = if self.fresh { 0 } else { 2 * Self::FRAME };
        let (mut ear, mut clean) = ([[0f32; Self::FRAME]; 2], [[0f32; Self::FRAME]; 2]);
        while self.held.len() - used >= 2 * Self::FRAME {
            // Its sound comes out a frame late: mixed with the frame before.
            for (i, f) in self.held[used..used + 2 * Self::FRAME].chunks_exact(2).enumerate() { ear[0][i] = f[0] * 32767.; ear[1][i] = f[1] * 32767.; }
            self.ears[0].process_frame(&mut clean[0], &ear[0]);
            if ear[0] == ear[1] { clean[1] = clean[0]; } else { self.ears[1].process_frame(&mut clean[1], &ear[1]); }
            if !self.fresh {
                let (dry, wet) = (1. - self.strength, self.strength / 32767.);
                let before = &self.held[used - 2 * Self::FRAME..used];
                for i in 0..Self::FRAME { for c in 0..2 { out.push(before[2 * i + c] * dry + clean[c][i] * wet); } }
            }
            self.fresh = false;
            used += 2 * Self::FRAME;
        }
        // One frame stays for the next one's dry share.
        self.held.drain(..used.saturating_sub(2 * Self::FRAME));
    }
}

/// What decodes a sound track: Media Foundation's reader (or a test's).
trait Reads: Send { fn seek(&mut self, t: Ticks) -> Result<()>; fn read(&mut self, out: &mut Vec<f32>) -> Result<bool>; }
impl Reads for AudioReader {
    fn seek(&mut self, t: Ticks) -> Result<()> { AudioReader::seek(self, t) }
    fn read(&mut self, out: &mut Vec<f32>) -> Result<bool> { AudioReader::read(self, out) }
}
/// A file's sound track anywhere in it, with what was read lately kept (the speed's search looks back a little).
struct FileSound { reader: Box<dyn Reads>, clean: Clean, cleaner: Option<Cleaner>, kept: Vec<f32>, begin: i64, ended: bool, history: usize, fresh: Vec<f32> }
impl FileSound {
    fn open(r: &SoundRef) -> Result<FileSound> {
        Ok(FileSound::of(Box::new(AudioReader::open(&resolve(&r.file), r.stream as usize)?), r.clean, r.even))
    }
    fn of(reader: Box<dyn Reads>, clean: Clean, even: bool) -> FileSound {
        // An even loudness looks two seconds ahead of what is played.
        let history = if even { 120_000 } else { 9_600 };
        let mut s = FileSound { reader, clean, cleaner: None, kept: vec![], begin: 0, ended: false, history, fresh: vec![] };
        s.restart();
        s
    }
    fn restart(&mut self) {
        self.cleaner = match self.clean { Clean::Off => None, Clean::Light => Some(Cleaner::new(0.6)), Clean::Strong => Some(Cleaner::new(1.)) };
        self.kept.clear();
        self.ended = false;
    }
    fn end(&self) -> i64 { self.begin + self.kept.len() as i64 / 2 }
}
impl PcmSource for FileSound {
    fn read(&mut self, at: i64, out: &mut [f32]) {
        let n = out.len() as i64 / 2;
        if at < self.begin && self.begin > 0 || at > self.end() + RATE && !self.ended {
            // Cleaning listens to a third of a second first, to know the noise.
            let from = (at - if self.clean == Clean::Off { 0 } else { RATE / 3 }).max(0);
            self.restart();
            self.begin = from;
            if self.reader.seek(((from as i128 * SECOND as i128 + RATE as i128 - 1) / RATE as i128) as Ticks).is_err() { self.ended = true; }
        }
        while !self.ended && self.end() < at + n {
            self.fresh.clear();
            match self.reader.read(&mut self.fresh) {
                Ok(true) => {}
                _ => { self.ended = true; if self.cleaner.is_some() { self.fresh.resize(2 * Cleaner::FRAME, 0.); } }
            }
            match &mut self.cleaner { Some(c) => c.push(&self.fresh, &mut self.kept), None => self.kept.extend_from_slice(&self.fresh) }
        }
        out.fill(0.);
        let (a, b) = (at.max(self.begin), (at + n).min(self.end()));
        if a < b { out[2 * (a - at) as usize..2 * (b - at) as usize].copy_from_slice(&self.kept[2 * (a - self.begin) as usize..2 * (b - self.begin) as usize]); }
        // Let go in big steps, not a little each time.
        let old = ((at - self.begin).max(0) as usize).saturating_sub(self.history).min(self.kept.len() / 2);
        if old > self.history.max(48_000) { self.kept.drain(..2 * old); self.begin += old as i64; }
    }
}

// ---------------------------------------------------------------- waveforms

#[derive(Default)]
struct Wanted { queue: Vec<(PathBuf, u32)>, ready: HashMap<(PathBuf, u32), Option<Arc<Peaks>>>, working: bool, closing: bool }
/// Waveforms of sound tracks, worked out on one quiet thread and kept on the disk for the next time.
pub struct Waveforms { shared: Arc<(Mutex<Wanted>, Condvar)>, wake: Arc<dyn Fn() + Send + Sync> }
impl Waveforms {
    /// `wake` is called (from another thread) when one is ready.
    pub fn new(wake: Arc<dyn Fn() + Send + Sync>) -> Waveforms { Waveforms { shared: Arc::default(), wake } }
    /// The track's waveform; none while it is being worked out (or when the file cannot be read).
    pub fn get(&self, file: &str, stream: u32) -> Option<Arc<Peaks>> {
        let key = (resolve(file), stream);
        let mut w = lock(&self.shared.0);
        if let Some(r) = w.ready.get(&key) { return r.clone(); }
        if !w.queue.contains(&key) { w.queue.push(key); }
        if !w.working {
            w.working = true;
            let (shared, wake) = (self.shared.clone(), self.wake.clone());
            let started = std::thread::Builder::new().name("waveforms".into()).spawn(move || work(&shared, &*wake));
            w.working = started.is_ok();
        }
        None
    }
}
impl Drop for Waveforms { fn drop(&mut self) { lock(&self.shared.0).closing = true; } }
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

fn work(shared: &(Mutex<Wanted>, Condvar), wake: &(dyn Fn() + Send + Sync)) {
    rune_win::com(true);
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST); }
    let _ = rune_media::startup();
    loop {
        // The newest wish first: it is what is on the screen.
        let next = { let mut w = lock(&shared.0); let next = if w.closing { None } else { w.queue.last().cloned() }; if next.is_none() { w.working = false; } next };
        let Some(key) = next else { break };
        let made = peaks(&key.0, key.1, &|| lock(&shared.0).closing);
        let mut w = lock(&shared.0);
        w.queue.retain(|k| *k != key);
        w.ready.insert(key, made.map(Arc::new));
        drop(w);
        wake();
    }
    rune_media::shutdown();
}
fn peaks(file: &Path, stream: u32, stop: &dyn Fn() -> bool) -> Option<Peaks> {
    let m = std::fs::metadata(file).ok()?;
    let changed = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos();
    let key = format!("{}|{}|{changed}|{stream}", file.to_string_lossy().to_lowercase(), m.len());
    let hash = key.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let folder = rune_core::paths::local().join("Waves");
    let kept = folder.join(format!("{hash:016x}.wave"));
    if let Ok(d) = std::fs::read(&kept) { return Some(Peaks::of(d)); }
    let mut reader = AudioReader::open(file, stream as usize).ok()?;
    let (mut p, mut sound) = (Peaks::default(), vec![]);
    while !stop() {
        sound.clear();
        if !reader.read(&mut sound).ok()? { p.end(); break; }
        p.push(&sound);
    }
    if stop() { return None; }
    if std::fs::create_dir_all(&folder).is_ok() && std::fs::write(&kept, &p.data).is_ok() { tidy(&folder, 300); }
    Some(p)
}
/// The newest `most` files of a folder stay.
fn tidy(folder: &Path, most: usize) {
    let mut all: Vec<_> = std::fs::read_dir(folder).into_iter().flatten().flatten().filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path()))).collect();
    if all.len() <= most { return; }
    all.sort();
    let gone = all.len() - most;
    for (_, p) in all.drain(..gone) { let _ = std::fs::remove_file(p); }
}

// ---------------------------------------------------------------- the voice-over

struct Hearing { stop: AtomicBool, level: AtomicU32, first: Mutex<Option<Ticks>>, frames: std::sync::atomic::AtomicI64 }
/// The microphone being written to a WAV file (48 kHz, 16 bit).
pub struct Take { shared: Arc<Hearing>, thread: Option<std::thread::JoinHandle<Result<()>>>, file: PathBuf }
impl Take {
    /// `device`: an endpoint id (none: Windows's default microphone).
    pub fn start(device: Option<&str>, file: &Path) -> Result<Take> {
        let shared = Arc::new(Hearing { stop: AtomicBool::new(false), level: AtomicU32::new(0), first: Mutex::new(None), frames: Default::default() });
        let (s, d, f) = (shared.clone(), device.map(str::to_string), file.to_path_buf());
        let (tell, told) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().name("voice-over".into()).spawn(move || {
            rune_win::com(true);
            unsafe { listen(d.as_deref(), &f, &s, tell) }
        }).map_err(|_| E_FAIL)?;
        match told.recv() {
            Ok(()) => Ok(Take { shared, thread: Some(thread), file: file.to_path_buf() }),
            // It ended before it began: why.
            Err(_) => Err(thread.join().ok().and_then(|r| r.err()).unwrap_or(E_FAIL.into())),
        }
    }
    /// The loudest since the last call, 0..1: the meter.
    pub fn level(&self) -> f32 { f32::from_bits(self.shared.level.swap(0, Ordering::Relaxed)) }
    pub fn seconds(&self) -> f64 { self.shared.frames.load(Ordering::Relaxed) as f64 / RATE as f64 }
    /// When its first sample was heard, on `win::now`'s clock: with the player's moment then, where the take belongs.
    pub fn first(&self) -> Option<Ticks> { *lock(&self.shared.first) }
    /// The microphone went away.
    pub fn ended(&self) -> bool { self.thread.as_ref().is_none_or(|t| t.is_finished()) }
    /// Closes the file; its path and its length in seconds.
    pub fn stop(mut self) -> Result<(PathBuf, f64)> {
        self.end()?;
        Ok((self.file.clone(), self.seconds()))
    }
    fn end(&mut self) -> Result<()> {
        self.shared.stop.store(true, Ordering::Release);
        self.thread.take().map_or(Ok(()), |t| t.join().unwrap_or(Err(E_FAIL.into())))
    }
}
impl Drop for Take { fn drop(&mut self) { let _ = self.end(); } }

fn wav_header(bytes: u32) -> [u8; 44] {
    let mut h = [0u8; 44];
    let (rate, each) = (RATE as u32, 4u32);
    for (at, part) in [(0, *b"RIFF"), (4, (bytes + 36).to_le_bytes()), (8, *b"WAVE"), (12, *b"fmt "), (16, 16u32.to_le_bytes()), (20, [1, 0, 2, 0]), (24, rate.to_le_bytes()), (28, (rate * each).to_le_bytes()), (32, [4, 0, 16, 0]), (36, *b"data"), (40, bytes.to_le_bytes())] {
        h[at..at + 4].copy_from_slice(&part);
    }
    h
}

unsafe fn listen(device: Option<&str>, file: &Path, s: &Hearing, begun: std::sync::mpsc::Sender<()>) -> Result<()> {
    let io = |e: std::io::Error| windows::core::Error::from(e);
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = match device.filter(|d| !d.is_empty()) {
            Some(id) => all.GetDevice(PCWSTR(rune_win::wide(id).as_ptr())).or_else(|_| all.GetDefaultAudioEndpoint(eCapture, eConsole))?,
            None => all.GetDefaultAudioEndpoint(eCapture, eConsole)?,
        };
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        // Windows makes whatever the microphone gives into 48 kHz stereo.
        let format = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 2_000_000, 0, &format, None)?;
        let event = CreateEventW(None, false, false, None)?;
        let event = windows::core::Owned::new(event);
        client.SetEventHandle(*event)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        if let Some(d) = file.parent() { let _ = std::fs::create_dir_all(d); }
        let mut out = std::io::BufWriter::new(std::fs::File::create(file).map_err(io)?);
        out.write_all(&wav_header(0)).map_err(io)?;
        client.Start()?;
        let _ = begun.send(());
        let mut bytes = 0u32;
        let mut heard = || -> Result<()> {
            while !s.stop.load(Ordering::Acquire) && bytes < u32::MAX - (1 << 20) {
                WaitForSingleObject(*event, 200);
                while capture.GetNextPacketSize()? > 0 {
                    let (mut data, mut n, mut flags, mut at) = (std::ptr::null_mut(), 0, 0, 0);
                    capture.GetBuffer(&mut data, &mut n, &mut flags, None, Some(&mut at))?;
                    let mut first = lock(&s.first);
                    if first.is_none() { *first = Some(if at > 0 { at as Ticks } else { rune_win::now() }); }
                    drop(first);
                    let mut peak = 0f32;
                    let silent = flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null();
                    for i in 0..n as usize * 2 {
                        let v = if silent { 0. } else { (data as *const f32).add(i).read_unaligned() };
                        peak = peak.max(v.abs());
                        out.write_all(&((v.clamp(-1., 1.) * 32767.) as i16).to_le_bytes()).map_err(io)?;
                    }
                    capture.ReleaseBuffer(n)?;
                    bytes += n * 4;
                    s.frames.fetch_add(n as i64, Ordering::Relaxed);
                    let _ = s.level.try_update(Ordering::Relaxed, Ordering::Relaxed, |b| Some(f32::from_bits(b).max(peak).to_bits()));
                }
            }
            Ok(())
        };
        let end = heard();
        let _ = client.Stop();
        // Whatever happened, what was heard is a whole file.
        out.seek(SeekFrom::Start(0)).map_err(io)?;
        out.write_all(&wav_header(bytes)).map_err(io)?;
        out.flush().map_err(io)?;
        end
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cleaning_keeps_time_and_takes_the_noise() {
        // A hiss with a tone burst in it: the hiss goes, and the sound is where it was.
        let mut seed = 1u32;
        let sound: Vec<f32> = (0..96_000).flat_map(|_| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); let v = (seed >> 8) as f32 / (1 << 24) as f32 - 0.5; [v * 0.05; 2] }).collect();
        let (mut c, mut out) = (Cleaner::new(1.), vec![]);
        for piece in sound.chunks(1_922) { c.push(piece, &mut out); }
        assert_eq!(out.len(), sound.len() - 2 * Cleaner::FRAME);
        let power = |s: &[f32]| (s.iter().map(|v| v * v).sum::<f32>() / s.len() as f32).sqrt();
        assert!(power(&out[96_000..]) < power(&sound[96_000..]) * 0.7, "{} of {}", power(&out[96_000..]), power(&sound[96_000..]));
        // None of it taken: the very same sound.
        let (mut c, mut out) = (Cleaner::new(0.), vec![]);
        for piece in sound.chunks(3_000) { c.push(piece, &mut out); }
        assert!(out.iter().zip(&sound).all(|(a, b)| (a - b).abs() < 1e-6));
    }
    /// Three seconds whose sample n is n: every answer tells where it came from.
    struct Count { at: i64, seeks: Arc<AtomicU32> }
    impl Reads for Count {
        fn seek(&mut self, t: Ticks) -> Result<()> { self.seeks.fetch_add(1, Ordering::Relaxed); self.at = (t as i128 * RATE as i128 / SECOND as i128) as i64; Ok(()) }
        fn read(&mut self, out: &mut Vec<f32>) -> Result<bool> {
            let end = (self.at + 1024).min(3 * RATE);
            for n in self.at..end { out.extend([n as f32; 2]); }
            let more = end > self.at;
            self.at = end;
            Ok(more)
        }
    }
    #[test]
    fn a_sound_is_read_right_anywhere() {
        for clean in [Clean::Off, Clean::Light] {
            let seeks = Arc::new(AtomicU32::new(0));
            let mut s = FileSound::of(Box::new(Count { at: 0, seeks: seeks.clone() }), clean, false);
            let mut check = |at: i64| {
                let mut out = vec![9f32; 960];
                s.read(at, &mut out);
                // Cleaned, the numbers change, but silence outside the file does not.
                for (i, f) in out.chunks_exact(2).enumerate() { let n = at + i as i64; let want = if (0..3 * RATE).contains(&n) { n as f32 } else { 0. }; if clean == Clean::Off || want == 0. && n != 0 { assert_eq!(f, [want; 2], "{clean:?} frame {n}"); } }
            };
            for i in 0..280 { check(i * 480 - 960); }
            assert_eq!(seeks.load(Ordering::Relaxed), 0, "one block after another needs no seek");
            for at in [100_000, 99_000, 5, 143_900, 144_100, 30_000, 29_000, -5_000] { check(at); }
        }
    }
    #[test]
    fn a_wav_header_is_right() {
        let h = wav_header(1000);
        assert_eq!((&h[..4], &h[8..16], &h[36..40]), (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..]));
        assert_eq!(u32::from_le_bytes([h[28], h[29], h[30], h[31]]), 192_000);
    }
}
