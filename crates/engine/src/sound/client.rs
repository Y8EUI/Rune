//! One capture from Windows: a device, what a device plays, or a process with its children. Always 48 kHz, two channels.
use super::devices;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Media::Audio::*;
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0};
use windows::Win32::System::Com::{BLOB, CLSCTX_ALL, CoTaskMemFree};
use windows::Win32::System::Threading::{CreateEventW, GetCurrentProcessId};
use windows::Win32::System::Variant::VT_BLOB;
use windows::core::*;

pub const RATE: i64 = 48_000;
/// Windows keeps this much for a thread that comes late (100 ns units).
const BUFFER: i64 = 10_000_000;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Target { Input(String), Output(String), Process(u32) }

/// `mix`: how much of each channel goes left and right; none: they are left and right.
pub struct Client { from: From, name: String, mix: Vec<[f32; 2]>, room: Option<u32>, process: bool }
/// The most frames that lay there for a program's client in one look, none of them lost. Windows calls its room 10 ms and keeps far more: this is what is sure.
static KEPT: AtomicU32 = AtomicU32::new(0);
// SAFETY: made on one multithreaded-apartment thread and used on another of the same apartment, by one at a time.
unsafe impl Send for Client {}
enum From {
    Windows { audio: IAudioClient, capture: IAudioCaptureClient, ready: HANDLE },
    /// A tone, for runs on a PC without sound.
    #[cfg(debug_assertions)]
    Fake { at: i64, hz: f32 },
}

/// A packet: the time of its first frame (100 ns, QPC; None: Windows does not know), its frames, their samples or None for
/// that many silent ones, and whether Windows lost some before it.
pub struct Piece<'a> { pub at: Option<i64>, pub frames: usize, pub sound: Option<&'a [f32]>, pub broken: bool }

fn format(channels: u16, mask: u32) -> WAVEFORMATEXTENSIBLE {
    let align = channels * 4;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX { wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16, nChannels: channels, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * align as u32, nBlockAlign: align, wBitsPerSample: 32, cbSize: 22 },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: 32 }, dwChannelMask: mask, SubFormat: KSDATAFORMAT_SUBTYPE_IEEE_FLOAT,
    }
}
const STEREO: (u16, u32) = (2, 3);
/// A program's sound is asked for in 7.1: asked for in two channels, one on a surround device comes far too quiet.
const SURROUND: (u16, u32) = (8, 0x63F);
/// The device's own channels, when they are more than two: only its rate is left to Windows, and the channels come here whole.
unsafe fn own_channels(audio: &IAudioClient) -> (u16, u32) {
    unsafe {
        let Ok(p) = audio.GetMixFormat() else { return STEREO };
        let f = p.read_unaligned();
        let (tag, n, extra) = (f.wFormatTag, f.nChannels, f.cbSize);
        let mask = if tag as u32 == WAVE_FORMAT_EXTENSIBLE && extra >= 22 { (p as *const WAVEFORMATEXTENSIBLE).read_unaligned().dwChannelMask } else { 0 };
        CoTaskMemFree(Some(p as _));
        if (3..=32).contains(&n) { (n, mask) } else { STEREO }
    }
}
/// How channels come together in two, by the speakers they are for: the middle, the sides and the back at -3 dB, the bass
/// left out, nothing turned down for it (a stereo app keeps its level). Channels of no known place: the first two alone.
fn mix_of((channels, mask): (u16, u32)) -> Vec<[f32; 2]> {
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    if channels <= 2 { return vec![]; }
    let known = mask.count_ones() >= channels as u32;
    let mut bits = (0..32).filter(|b| mask >> b & 1 == 1);
    (0..channels).map(|i| match (known, bits.next()) {
        (false, _) => match i { 0 => [1.0, 0.0], 1 => [0.0, 1.0], _ => [0.0, 0.0] },
        (_, Some(0)) => [1.0, 0.0],
        (_, Some(1)) => [0.0, 1.0],
        // Front, back and top middles.
        (_, Some(2 | 8 | 11 | 13 | 16)) => [H, H],
        (_, Some(4 | 6 | 9 | 12 | 15)) => [H, 0.0],
        (_, Some(5 | 7 | 10 | 14 | 17)) => [0.0, H],
        _ => [0.0, 0.0],
    }).collect()
}

impl Client {
    /// Opens it on a thread of its own: a Bluetooth headset takes seconds, and the other rows' sound must not wait for it.
    pub fn open(target: &Target) -> Receiver<Result<Client>> {
        let (tx, rx) = mpsc::sync_channel(1);
        let target = target.clone();
        let _ = std::thread::Builder::new().name("Open sound".into()).stack_size(256 << 10).spawn(move || {
            rune_win::com(true);
            let _ = tx.send(Client::make(&target));
            unsafe { windows::Win32::System::Com::CoUninitialize(); }
        });
        rx
    }
    fn make(target: &Target) -> Result<Client> {
        #[cfg(debug_assertions)]
        if crate::fake() {
            let hz = match target { Target::Input(_) => 330.0, Target::Output(_) => 220.0, Target::Process(p) => 400.0 + (p % 400) as f32 };
            return Ok(Client { from: From::Fake { at: rune_win::now(), hz }, name: format!("{target:?}"), mix: vec![], room: None, process: false });
        }
        unsafe {
            let (id, out) = match target {
                Target::Process(pid) => {
                    let c = Client::of_process(*pid);
                    if c.is_ok() { try_room(); }
                    return c;
                }
                Target::Input(id) => (id, false),
                Target::Output(id) => (id, true),
            };
            let e = devices::enumerator()?;
            // By its id, not as "the device for calls": Windows turns every other app down while a stream of that one is open.
            let d = e.GetDevice(PCWSTR(rune_win::wide(devices::id_of(&devices::find(&e, id, out)?)).as_ptr()))?;
            let name = devices::name_of(&d);
            let flags = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY | if out { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            let new = || -> Result<IAudioClient> {
                let audio: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
                if !out && let Ok(a) = audio.cast::<IAudioClient2>() {
                    let _ = a.SetClientProperties(&AudioClientProperties { cbSize: size_of::<AudioClientProperties>() as u32, eCategory: AudioCategory_Other, ..Default::default() });
                }
                Ok(audio)
            };
            let audio = new()?;
            let own = own_channels(&audio);
            // A client that refused a format cannot be asked again: a new one.
            Client::start(audio, flags, own, name.clone()).or_else(|e| if own == STEREO || e.code() != AUDCLNT_E_UNSUPPORTED_FORMAT { Err(e) } else { Client::start(new()?, flags, STEREO, name) })
        }
    }
    unsafe fn of_process(pid: u32) -> Result<Client> {
        let mut c = unsafe { Client::start(process_client(pid)?, AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK, SURROUND, format!("process {pid}"))? };
        c.process = true;
        Ok(c)
    }
    unsafe fn start(audio: IAudioClient, flags: u32, channels: (u16, u32), name: String) -> Result<Client> {
        unsafe {
            let f = format(channels.0, channels.1);
            audio.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER, 0, &f.Format, None)?;
            let ready = if flags & AUDCLNT_STREAMFLAGS_EVENTCALLBACK != 0 {
                // Windows wants the event; nobody waits on it: the sound thread looks at its own pace.
                let h = CreateEventW(None, false, false, None)?;
                if let Err(e) = audio.SetEventHandle(h) { let _ = CloseHandle(h); return Err(e); }
                h
            } else { HANDLE::default() };
            let made = audio.GetService::<IAudioCaptureClient>().and_then(|c| audio.Start().map(|_| c));
            // For a program's sound some versions say nothing, or a number that cannot be.
            let room = audio.GetBufferSize().ok().filter(|n| (240..RATE as u32 * 10).contains(n));
            match made {
                Ok(capture) => Ok(Client { from: From::Windows { audio, capture, ready }, name, mix: mix_of(channels), room, process: false }),
                Err(e) => { if !ready.is_invalid() { let _ = CloseHandle(ready); } Err(e) }
            }
        }
    }
    pub fn name(&self) -> &str { &self.name }
    /// The milliseconds Windows keeps for it, when it says.
    pub fn room_ms(&self) -> Option<u32> { self.room.map(|n| n / (RATE as u32 / 1000)) }
    /// It must be read more often than every `ms`: Windows says it keeps too little, and nothing has shown that it keeps more. What was
    /// seen counts only with room for a thread that comes much too late.
    pub fn is_short(&self, ms: u32) -> bool { self.room_ms().is_some_and(|r| r < ms * 2) && !(self.process && kept_ms() >= ms * 4) }

    /// Hands over everything that came. `fold`: room for the mix down to two channels, kept by the caller.
    pub fn read(&mut self, fold: &mut Vec<f32>, mut got: impl FnMut(Piece)) -> Result<()> {
        let mix = &self.mix;
        let capture = match &mut self.from {
            From::Windows { capture, .. } => &*capture,
            #[cfg(debug_assertions)]
            From::Fake { at, hz } => {
                while *at + 100_000 <= rune_win::now() {
                    fold.clear();
                    fold.extend((0..480).flat_map(|i| { let s = ((*at / 100_000 * 480 + i) as f32 * *hz * std::f32::consts::TAU / 48_000.0).sin() * 0.2; [s, s] }));
                    got(Piece { at: Some(*at), frames: 480, sound: Some(fold), broken: false });
                    *at += 100_000;
                }
                return Ok(());
            }
        };
        let now = rune_win::now();
        let (mut run, mut most) = (0, 0);
        unsafe {
            while capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags, mut qpc) = (std::ptr::null_mut(), 0u32, 0u32, 0u64);
                capture.GetBuffer(&mut data, &mut frames, &mut flags, None, Some(&mut qpc))?;
                if frames == 0 { break; }
                let n = frames as usize;
                let has = |f: _AUDCLNT_BUFFERFLAGS| flags & f.0 as u32 != 0;
                // A time far from now is a driver's nonsense.
                let at = Some(qpc as i64).filter(|t| qpc != 0 && !has(AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR) && (now - 30_000_000..now + 2_000_000).contains(t));
                let broken = has(AUDCLNT_BUFFERFLAGS_DATA_DISCONTINUITY);
                run = if broken { frames } else { run + frames };
                most = most.max(run);
                let mut piece = Piece { at, frames: n, sound: None, broken };
                if !has(AUDCLNT_BUFFERFLAGS_SILENT) && !data.is_null() {
                    let raw = std::slice::from_raw_parts(data as *const f32, n * mix.len().max(2));
                    let (loud, whole) = look(raw);
                    if loud {
                        if mix.is_empty() && whole { piece.sound = Some(raw); }
                        else { fold_down(raw, mix, whole, fold); piece.sound = Some(fold); }
                    }
                }
                got(piece);
                capture.ReleaseBuffer(frames)?;
            }
        }
        if self.process { KEPT.fetch_max(most, Relaxed); }
        Ok(())
    }
}
/// The milliseconds Windows is known to keep of a program's sound.
pub fn kept_ms() -> u32 { KEPT.load(Relaxed) / (RATE as u32 / 1000) }
/// Finds out once a run, on a client of its own that records this very program (silence), what Windows keeps for one that is not read
/// for a while. No sound of anybody's is put at stake for it.
fn try_room() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.swap(true, Relaxed) { return; }
    let _ = std::thread::Builder::new().name("Open sound".into()).stack_size(256 << 10).spawn(|| {
        rune_win::com(true);
        if let Ok(mut c) = unsafe { Client::of_process(GetCurrentProcessId()) } {
            std::thread::sleep(Duration::from_millis(400));
            let _ = c.read(&mut vec![], |_| {});
            rune_core::info!("sound: Windows keeps {} ms of a program's sound at least", kept_ms());
        }
        unsafe { windows::Win32::System::Com::CoUninitialize(); }
    });
}
impl Drop for Client {
    fn drop(&mut self) {
        #[allow(irrefutable_let_patterns)]
        if let From::Windows { audio, ready, .. } = &self.from { unsafe { let _ = audio.Stop(); if !ready.is_invalid() { let _ = CloseHandle(*ready); } } }
    }
}

/// Whether there is any sound in it, and whether all of it is numbers.
fn look(raw: &[f32]) -> (bool, bool) {
    raw.iter().fold((false, true), |(any, all), s| (any | (*s != 0.0), all & s.is_finite()))
}
/// Down to two channels. `whole`: all of it is numbers; else a sample that is none is silence (it would stay in the filters for ever).
fn fold_down(raw: &[f32], mix: &[[f32; 2]], whole: bool, out: &mut Vec<f32>) {
    let sound = |s: f32| if whole || s.is_finite() { s } else { 0.0 };
    out.clear();
    if mix.is_empty() { out.extend(raw.iter().map(|&s| sound(s))); return; }
    let one = |f: &[f32], mix: &[[f32; 2]]| f.iter().zip(mix).fold([0.0; 2], |a, (&s, m)| { let s = sound(s); [a[0] + s * m[0], a[1] + s * m[1]] });
    // A program's eight channels are the usual case: of a known number they go much faster.
    if let Ok(mix) = <&[[f32; 2]; 8]>::try_from(mix) { out.extend(raw.as_chunks::<8>().0.iter().flat_map(|f| one(f, mix))); }
    else { out.extend(raw.chunks_exact(mix.len()).flat_map(|f| one(f, mix))); }
}

#[implement(IActivateAudioInterfaceCompletionHandler)]
struct Done(mpsc::Sender<()>);
impl IActivateAudioInterfaceCompletionHandler_Impl for Done_Impl {
    fn ActivateCompleted(&self, _: Ref<IActivateAudioInterfaceAsyncOperation>) -> Result<()> { let _ = self.0.send(()); Ok(()) }
}
fn process_client(pid: u32) -> Result<IAudioClient> {
    unsafe {
        // On the heap: should Windows never answer, it stays for a late look at it.
        let params = Box::into_raw(Box::new(AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 { ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS { TargetProcessId: pid, ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE } },
        }));
        // Never cleared: the blob is this function's own.
        let variant = std::mem::ManuallyDrop::new(PROPVARIANT { Anonymous: PROPVARIANT_0 { Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
            vt: VT_BLOB, Anonymous: PROPVARIANT_0_0_0 { blob: BLOB { cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32, pBlobData: params as *mut u8 } }, ..Default::default()
        }) } });
        let (tx, rx) = mpsc::channel();
        let done: IActivateAudioInterfaceCompletionHandler = Done(tx).into();
        let op = ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, &IAudioClient::IID, Some(&*variant), &done);
        if op.is_ok() && rx.recv_timeout(Duration::from_secs(5)).is_err() { return Err(Error::from(ERROR_TIMEOUT.to_hresult())); }
        drop(Box::from_raw(params));
        let op = op?;
        let (mut hr, mut unknown) = (HRESULT(0), None);
        op.GetActivateResult(&mut hr, &mut unknown)?;
        hr.ok()?;
        unknown.ok_or_else(|| Error::from(E_FAIL))?.cast()
    }
}

/// Windows records single programs from version 2004 on.
pub fn processes_supported() -> bool { crate::fake() || rune_win::build().is_some_and(|b| b >= 19041) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn channels_come_together() {
        let mut out = vec![];
        let h = std::f32::consts::FRAC_1_SQRT_2;
        // 7.1: left alone keeps its level, the middle goes to both, the bass to none.
        fold_down(&[0.5, 0.0, 1.0, 9.0, 0.0, 0.0, 0.0, 1.0], &mix_of(SURROUND), true, &mut out);
        assert_eq!(out, [0.5 + h, h + h]);
        fold_down(&[0.1, 0.2, 0.0, 0.5], &mix_of((4, 0x33)), true, &mut out);
        assert_eq!(out, [0.1, 0.2 + 0.5 * h]);
        fold_down(&[0.1, 0.2, 0.3], &mix_of((3, 0)), true, &mut out);
        assert_eq!(out, [0.1, 0.2]);
        fold_down(&[f32::NAN, 0.25], &mix_of(STEREO), false, &mut out);
        assert_eq!(out, [0.0, 0.25]);
        fold_down(&[0.5, 0.0, f32::INFINITY, 9.0, 0.0, 0.0, 0.0, 1.0], &mix_of(SURROUND), false, &mut out);
        assert_eq!(out, [0.5, h]);
    }
    #[test]
    fn sound_is_told_from_silence() {
        assert_eq!(look(&[0.0, -0.0, 0.0]), (false, true));
        assert_eq!(look(&[0.0, -1e-30]), (true, true));
        assert_eq!(look(&[0.0, f32::MAX, f32::MIN]), (true, true));
        for bad in [f32::NAN, -f32::NAN, f32::INFINITY, f32::NEG_INFINITY] { assert_eq!(look(&[0.5, bad, 0.0]), (true, false)); }
        assert_eq!(look(&[]), (false, true));
    }
}
