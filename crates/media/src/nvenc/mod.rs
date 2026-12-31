//! NVIDIA's encoder through its own interface (nvEncodeAPI64.dll, part of the driver, loaded while running). Media Foundation's
//! way to the same hardware takes no B pictures, no adaptive quantisation and no speed preset; this one is held to the same
//! promise: size, frame rate, codec and quality exactly as asked, or an error and Media Foundation takes over.
//!
//! `submit` hands a picture to the driver on the caller's thread and never waits for the card; one thread sleeps until the
//! next picture is done, takes its bits and hands them out.
mod api;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering::*};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use crate::encoder::{Clock, EncoderConfig, Grid, How, Meter, Out, RateMode, STALLED, TrackHandle, Turn, WAITING, lock, take_header, track_of};
use crate::{Gpu, Picture, probe};
use api::*;
use rune_core::bits;
use rune_core::packet::{Codec, Packet, SECOND, Ticks};
use rune_core::{info, warn};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::{D3D11_TEXTURE2D_DESC, ID3D11Texture2D};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{DXGI_ERROR_DEVICE_HUNG, DXGI_ERROR_DEVICE_REMOVED};
use windows::Win32::Media::MediaFoundation::MF_E_SHUTDOWN;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Threading::*;
use windows::core::{Error, GUID, HRESULT, Interface, Result, s, w};

pub const VENDOR: u32 = 0x10DE;

/// The driver's functions, for as long as the program runs.
pub(crate) struct Api(NV_ENCODE_API_FUNCTION_LIST);
// A table of functions that is only read.
unsafe impl Send for Api {}
unsafe impl Sync for Api {}

fn api() -> Result<&'static Api> {
    static API: OnceLock<Api> = OnceLock::new();
    // What failed is tried again the next time: the driver may have been put in meanwhile.
    if let Some(a) = API.get() { return Ok(a); }
    let a = load()?;
    Ok(API.get_or_init(|| a))
}
/// NVIDIA's driver said it knows no NVENC new enough.
pub fn driver_too_old() -> bool { TOO_OLD.load(Relaxed) }
static TOO_OLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
fn load() -> Result<Api> {
    unsafe {
        let m = LoadLibraryExW(w!("nvEncodeAPI64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).inspect_err(|e| info!("NVENC: nvEncodeAPI64.dll: {e}"))?;
        let (Some(newest), Some(create)) = (GetProcAddress(m, s!("NvEncodeAPIGetMaxSupportedVersion")), GetProcAddress(m, s!("NvEncodeAPICreateInstance"))) else { return Err(ERROR_PROC_NOT_FOUND.into()) };
        let newest: unsafe extern "system" fn(*mut u32) -> NVENCSTATUS = std::mem::transmute(newest);
        let create: unsafe extern "system" fn(*mut NV_ENCODE_API_FUNCTION_LIST) -> NVENCSTATUS = std::mem::transmute(create);
        let mut v = 0;
        ok("NvEncodeAPIGetMaxSupportedVersion", newest(&mut v))?;
        info!("NVENC: the driver knows version {}.{}", v >> 4, v & 15);
        TOO_OLD.store(v < NEEDED, Relaxed);
        if v < NEEDED { return Err(because(E_NOTIMPL, &format!("the driver's NVENC is {}.{}, 12.1 is needed", v >> 4, v & 15))); }
        let mut list: NV_ENCODE_API_FUNCTION_LIST = std::mem::zeroed();
        list.version = NV_ENCODE_API_FUNCTION_LIST_VER;
        ok("NvEncodeAPICreateInstance", create(&mut list))?;
        Ok(Api(list))
    }
}
/// A status as an error with its name, written down.
fn ok(call: &str, status: NVENCSTATUS) -> Result<()> { if status == NV_ENC_SUCCESS { Ok(()) } else { Err(refused(call, status, "")) } }
/// As a number: 0xA045 and the status behind it, but for those Windows has one for.
fn refused(call: &str, status: NVENCSTATUS, more: &str) -> Error {
    let code = match status { NV_ENC_ERR_DEVICE_NOT_EXIST => DXGI_ERROR_DEVICE_REMOVED, 10 => E_OUTOFMEMORY, _ => HRESULT((0xA045_0000 | status as u32 & 0xFFFF) as i32) };
    because(code, &format!("{call}: {} ({status}){}{more}", STATUS.get(status as usize).unwrap_or(&"unknown"), if more.is_empty() { "" } else { ", " }))
}
/// An error whose reason is in the log.
fn because(code: HRESULT, why: &str) -> Error { info!("NVENC: {why}"); code.into() }

/// How hard the encoder works: NVENC's p1 (fastest) to p5, whether a small first pass looks at each picture before, and by how
/// many tenths of a step the quality is asked for finer than chosen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rung { pub preset: u8, pub two_pass: bool, pub finer: u8 }
impl Rung { pub const fn new(preset: u8, two_pass: bool) -> Rung { Rung { preset, two_pass, finer: 0 } } }
impl std::fmt::Display for Rung {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "p{}{}", self.preset, if self.two_pass { ", two passes" } else { ", one pass" })?; if self.finer > 0 { write!(f, ", {}.{} finer", self.finer / 10, self.finer % 10) } else { Ok(()) } }
}
/// Up to this preset nothing that costs a game is asked of the encoder: no first pass, no adaptive quantisation, no B pictures.
const LIGHT: u8 = 2;
/// From what is wished for down to the fastest: the first pass goes first, then the preset.
pub(crate) fn ladder(preset: u8) -> impl Iterator<Item = Rung> {
    let preset = preset.clamp(1, 5);
    (preset > LIGHT).then_some(Rung::new(preset, true)).into_iter().chain((1..=preset).rev().map(|preset| Rung::new(preset, false)))
}
/// The same for a recording. Weighed on real clips at 1440p60 (`--self-test --only weigh`): p5 takes 30 % of an RTX 5070's encoder for
/// H.264, p3 takes 12 % and is a little less like the original (0.2 to 0.6 dB). So where a quality is asked for, p3 does the work and the best speed
/// asks it for the difference in quality; a few more bits stand in for the encoder's time. With a fixed bitrate there are none to
/// give: there the speed is what was chosen.
pub(crate) fn recording(c: &EncoderConfig, wish: u8) -> Vec<Rung> {
    const WORKS: u8 = 3;
    if wish < WORKS || !matches!(c.rate, RateMode::Quality { .. }) { return ladder(wish).collect(); }
    let finer = if wish < 5 { 0 } else { match c.codec { Codec::Hevc => 4, Codec::Av1 => 0, _ => 7 } };
    std::iter::once(Rung { finer, ..Rung::new(WORKS, false) }).chain((1..WORKS).rev().map(|p| Rung::new(p, false))).collect()
}

/// How long this way is left alone after it failed.
const AVOIDED: Duration = Duration::from_secs(600);
static FAILED: Mutex<Option<Instant>> = Mutex::new(None);
/// It failed where Media Foundation may not: the next encoders go that way.
pub(crate) fn avoid() { *lock(&FAILED) = Some(Instant::now()); }
/// Whether it is worth a try on this card.
pub(crate) fn may(gpu: &Gpu) -> bool {
    if lock(&FAILED).is_some_and(|t| t.elapsed() < AVOIDED) { info!("NVENC: failed a moment ago: through Media Foundation"); return false; }
    let deaths = probe::deaths(gpu);
    if deaths >= 2 { warn!("NVENC: the program ended {deaths} times while trying it with this driver: through Media Foundation"); }
    deaths < 2
}

/// Starts at the best speed that keeps up. `out` is taken only when it runs.
pub(crate) fn start(gpu: &Arc<Gpu>, c: &EncoderConfig, how: &How, out: &mut Option<Out>) -> Result<Direct> {
    // Written down before the first call into the driver: a crash in there must not happen at every start.
    let trial = probe::Trial::begin(gpu);
    let wish = how.preset.unwrap_or([1, 3, 5][c.speed.min(2) as usize]).clamp(1, 5);
    let api = api()?;
    let (rung, note) = if how.leisure { (Rung::new(wish, wish > LIGHT), None) } else { probe::rung(gpu, c, wish, |rung, out| Direct::start(api, gpu, c, rung, &mut Some(out), None)) };
    let mut d = Direct::start(api, gpu, c, rung, out, trial)?;
    if let Some(n) = note { info!("encoder: {n}"); d.notes.push(n); }
    Ok(d)
}
/// At exactly this speed, for measuring.
pub(crate) fn start_at(gpu: &Arc<Gpu>, c: &EncoderConfig, rung: Rung, out: Out) -> Result<Direct> { Direct::start(api()?, gpu, c, rung, &mut Some(out), probe::Trial::begin(gpu)) }

/// A place for one picture's bits, and the event that says they are there.
struct Output { bits: *mut c_void, done: HANDLE }

/// The driver's session. Closed once, by `close` or when dropped.
struct Session { api: &'static Api, encoder: AtomicPtr<c_void>, outputs: Vec<Output>, flushed: HANDLE }
unsafe impl Send for Session {}
unsafe impl Sync for Session {}
impl Session {
    fn open(api: &'static Api, gpu: &Gpu) -> Result<Session> {
        let mut p = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS::new();
        (p.deviceType, p.device, p.apiVersion) = (NV_ENC_DEVICE_TYPE_DIRECTX, gpu.device.as_raw(), NVENCAPI_VERSION);
        let mut encoder = std::ptr::null_mut();
        let Some(f) = api.0.nvEncOpenEncodeSessionEx else { return Err(E_NOTIMPL.into()) };
        // After a failure there is nothing to destroy.
        ok("OpenEncodeSessionEx", unsafe { f(&mut p, &mut encoder) })?;
        if encoder.is_null() { return Err(E_POINTER.into()); }
        Ok(Session { api, encoder: AtomicPtr::new(encoder), outputs: vec![], flushed: HANDLE::default() })
    }
    fn raw(&self) -> *mut c_void { self.encoder.load(Relaxed) }
    fn call<T>(&self, f: Option<unsafe extern "system" fn(*mut c_void, *mut T) -> NVENCSTATUS>, p: *mut T) -> NVENCSTATUS {
        const UNIMPLEMENTED: NVENCSTATUS = 22;
        match f { Some(f) if !self.raw().is_null() => unsafe { f(self.raw(), p) }, _ => UNIMPLEMENTED }
    }
    fn told(&self, call: &str, status: NVENCSTATUS) -> Result<()> {
        if status == NV_ENC_SUCCESS { return Ok(()); }
        let more = self.api.0.nvEncGetLastErrorString.filter(|_| !self.raw().is_null()).map(|f| unsafe { f(self.raw()) }).filter(|p| !p.is_null()).map(|p| unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()).unwrap_or_default();
        Err(refused(call, status, more.trim()))
    }
    /// What the card can do; 0 when it does not say.
    fn cap(&self, codec: GUID, which: u32) -> i32 {
        let mut p = NV_ENC_CAPS_PARAM::new();
        p.capsToQuery = which;
        let mut v = 0;
        match self.api.0.nvEncGetEncodeCaps { Some(f) if unsafe { f(self.raw(), codec, &mut p, &mut v) } == NV_ENC_SUCCESS => v, _ => 0 }
    }
    fn event(&self, e: HANDLE, on: bool) -> NVENCSTATUS {
        let mut p = NV_ENC_EVENT_PARAMS::new();
        p.completionEvent = e.0;
        self.call(if on { self.api.0.nvEncRegisterAsyncEvent } else { self.api.0.nvEncUnregisterAsyncEvent }, &mut p)
    }
    fn make_event(&self) -> Result<HANDLE> {
        let e = unsafe { CreateEventW(None, false, false, None)? };
        self.told("RegisterAsyncEvent", self.event(e, true)).inspect_err(|_| unsafe { let _ = CloseHandle(e); })?;
        Ok(e)
    }
    /// Everything of the session goes; the textures must be let go before.
    fn close(&self) {
        if self.raw().is_null() { return; }
        for e in self.outputs.iter().map(|o| o.done).chain([self.flushed]).filter(|e| !e.is_invalid()) {
            self.event(e, false);
            unsafe { let _ = CloseHandle(e); }
        }
        for o in &self.outputs { self.call(self.api.0.nvEncDestroyBitstreamBuffer, o.bits); }
        let encoder = self.encoder.swap(std::ptr::null_mut(), Relaxed);
        if let Some(f) = self.api.0.nvEncDestroyEncoder { let _ = ok("DestroyEncoder", unsafe { f(encoder) }); }
    }
}
impl Drop for Session { fn drop(&mut self) { self.close(); } }

/// What is asked of the driver beside size, rate, codec and quality; each may be refused.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Extras { b: u32, b_ref: bool, aq: bool, two_pass: bool, high_tier: bool, finer: u8 }

/// A session set up; `config` belongs to `init`.
struct Opened { session: Session, init: Box<NV_ENC_INITIALIZE_PARAMS>, config: Box<NV_ENC_CONFIG>, b: u32, notes: Vec<String> }

fn codec_guid(c: Codec) -> GUID { match c { Codec::Hevc => NV_ENC_CODEC_HEVC_GUID, Codec::Av1 => NV_ENC_CODEC_AV1_GUID, _ => NV_ENC_CODEC_H264_GUID } }

fn open(api: &'static Api, gpu: &Gpu, c: &EncoderConfig, rung: Rung) -> Result<Opened> {
    if c.width == 0 || c.height == 0 || c.width % 2 != 0 || c.height % 2 != 0 || c.fps.0 == 0 || c.fps.1 == 0 || c.codec == Codec::Aac || c.rate.max_kbps() == 0 || c.hdr && c.codec == Codec::H264 || c.software {
        return Err(E_INVALIDARG.into());
    }
    let guid = codec_guid(c.codec);
    let mut session = Session::open(api, gpu)?;
    let cap = |which| session.cap(guid, which);
    let (w, h) = (cap(NV_ENC_CAPS_WIDTH_MAX), cap(NV_ENC_CAPS_HEIGHT_MAX));
    if c.width as i32 > w || c.height as i32 > h { return Err(because(E_INVALIDARG, &format!("{:?} goes up to {w}x{h} on this card", c.codec))); }
    if c.hdr && cap(NV_ENC_CAPS_SUPPORT_10BIT_ENCODE) == 0 { return Err(because(E_INVALIDARG, "no 10 bit on this card")); }
    if cap(NV_ENC_CAPS_ASYNC_ENCODE_SUPPORT) == 0 { return Err(because(E_NOTIMPL, "no asynchronous mode")); }
    let b = c.b_frames.min(cap(NV_ENC_CAPS_NUM_MAX_BFRAMES).max(0) as u32).min(c.gop_frames.saturating_sub(1));
    // The middle B as a reference made HEVC better and AV1 worse in the original's measurements.
    let b_ref = b >= 2 && c.codec != Codec::Av1 && cap(NV_ENC_CAPS_SUPPORT_BFRAME_REF_MODE) > 0;
    let (blocks, most) = (c.width.div_ceil(16) as u64 * c.height.div_ceil(16) as u64 * c.fps.0 as u64 / c.fps.1 as u64, cap(NV_ENC_CAPS_MB_PER_SEC_MAX));
    let vbv = cap(NV_ENC_CAPS_SUPPORT_CUSTOM_VBV_BUF_SIZE) != 0;
    // From everything down to nothing: a card that says it can and then refuses still records. The two fastest speeds are for a
    // game that needs all of the card: they begin with nothing, which costs it half as much.
    let light = rung.preset <= LIGHT;
    let all = if light { Extras { b: 0, b_ref: false, aq: false, two_pass: false, high_tier: false, finer: rung.finer } } else { Extras { b, b_ref, aq: true, two_pass: rung.two_pass, high_tier: false, finer: rung.finer } };
    let mut tries = vec![all];
    if c.codec != Codec::H264 { tries.push(Extras { high_tier: true, ..all }); }
    tries.push(Extras { b_ref: false, ..all });
    tries.push(Extras { b_ref: false, aq: false, two_pass: false, ..all });
    tries.push(Extras { b: 0, b_ref: false, aq: false, two_pass: false, high_tier: false, finer: rung.finer });
    tries.dedup();
    let mut last = Error::from(E_FAIL);
    for (i, x) in tries.into_iter().enumerate() {
        // A session that refused its settings takes no others.
        if i > 0 { session = Session::open(api, gpu)?; }
        match set_up(&mut session, c, rung, x, vbv) {
            Ok((init, config)) => {
                let mut notes = vec![];
                if x.b != c.b_frames && !light { notes.push(format!("{} B pictures instead of {}", x.b, c.b_frames)); }
                if i > 0 { notes.push(format!("not as wished, but with {x:?}")); }
                info!("encoder: NVENC directly, {:?} {}x{} {}/{} fps, {:?}, {rung}, {} B{}, a key every {}; needs {blocks} blocks a second of {most}", c.codec, c.width, c.height, c.fps.0, c.fps.1, c.rate, x.b, if x.b_ref { " (the middle one a reference)" } else { "" }, c.gop_frames);
                return Ok(Opened { session, init, config, b: x.b, notes });
            }
            Err(e) => { warn!("encoder: NVENC not with {x:?}, {rung}: {e}"); last = e; }
        }
        if gpu.check().is_err() { break; }
    }
    Err(last)
}

fn set_up(s: &mut Session, c: &EncoderConfig, rung: Rung, x: Extras, vbv: bool) -> Result<(Box<NV_ENC_INITIALIZE_PARAMS>, Box<NV_ENC_CONFIG>)> {
    let (codec, preset) = (codec_guid(c.codec), PRESETS[rung.preset.clamp(1, 5) as usize - 1]);
    let mut base = NV_ENC_PRESET_CONFIG::boxed();
    base.presetCfg.version = NV_ENC_CONFIG_VER;
    let Some(f) = s.api.0.nvEncGetEncodePresetConfigEx else { return Err(E_NOTIMPL.into()) };
    s.told("GetEncodePresetConfigEx", unsafe { f(s.raw(), codec, preset, NV_ENC_TUNING_INFO_HIGH_QUALITY, &mut *base) })?;
    let mut config = Box::new(base.presetCfg);
    drop(base);
    fill(&mut config, c, x, vbv);
    let mut init = NV_ENC_INITIALIZE_PARAMS::boxed();
    (init.encodeGUID, init.presetGUID, init.tuningInfo) = (codec, preset, NV_ENC_TUNING_INFO_HIGH_QUALITY);
    (init.encodeWidth, init.encodeHeight, init.darWidth, init.darHeight) = (c.width, c.height, c.width, c.height);
    (init.frameRateNum, init.frameRateDen) = c.fps;
    (init.enableEncodeAsync, init.enablePTD, init.encodeConfig) = (1, 1, &mut *config);
    s.told("InitializeEncoder", s.call(s.api.0.nvEncInitializeEncoder, &mut *init))?;
    // Four more than B pictures is NVIDIA's least; at high rates more are under way at once. Each takes megabytes.
    let room = x.b as usize + if c.fps.0 as u64 > 120 * c.fps.1 as u64 { 6 } else { 4 };
    for _ in 0..room {
        let mut p = NV_ENC_CREATE_BITSTREAM_BUFFER::new();
        s.told("CreateBitstreamBuffer", s.call(s.api.0.nvEncCreateBitstreamBuffer, &mut p))?;
        s.outputs.push(Output { bits: p.bitstreamBuffer, done: HANDLE::default() });
        let event = s.make_event()?;
        if let Some(o) = s.outputs.last_mut() { o.done = event; }
    }
    s.flushed = s.make_event()?;
    Ok((init, config))
}
/// The preset's own settings, with what was chosen and what Rune wants everywhere put over them.
fn fill(config: &mut NV_ENC_CONFIG, c: &EncoderConfig, x: Extras, vbv: bool) {
    let gop = c.gop_frames.max(1);
    config.version = NV_ENC_CONFIG_VER;
    config.gopLength = gop;
    config.frameIntervalP = x.b as i32 + 1;
    config.frameFieldMode = NV_ENC_PARAMS_FRAME_FIELD_MODE_FRAME;
    config.profileGUID = match (c.codec, c.hdr) {
        (Codec::Hevc, true) => NV_ENC_HEVC_PROFILE_MAIN10_GUID,
        (Codec::Hevc, false) => NV_ENC_HEVC_PROFILE_MAIN_GUID,
        (Codec::Av1, _) => NV_ENC_AV1_PROFILE_MAIN_GUID,
        _ => NV_ENC_H264_PROFILE_HIGH_GUID,
    };
    let rc = &mut config.rcParams;
    rc.version = NV_ENC_RC_PARAMS_VER;
    // No look-ahead: a game that fills the card starves it. Temporal AQ runs on the game's cores as well.
    rc.flags &= !(RC_enableMinQP | RC_enableMaxQP | RC_enableAQ | RC_aqStrength | RC_enableLookahead | RC_enableTemporalAQ | RC_zeroReorderDelay);
    rc.lookaheadDepth = 0;
    if x.aq { rc.flags |= RC_enableAQ | bits(RC_aqStrength, 8); }
    rc.multiPass = if x.two_pass { NV_ENC_TWO_PASS_QUARTER_RESOLUTION } else { NV_ENC_MULTI_PASS_DISABLED };
    set_rate(rc, c.rate, vbv, x.finer);

    let (primaries, transfer, matrix) = if c.hdr { (9, 16, 9) } else { (1, 1, 1) };
    let vui = |v: &mut NV_ENC_CONFIG_H264_VUI_PARAMETERS| {
        const UNSPECIFIED: u32 = 5;
        (v.videoSignalTypePresentFlag, v.videoFormat, v.videoFullRangeFlag) = (1, UNSPECIFIED, 0);
        (v.colourDescriptionPresentFlag, v.colourPrimaries, v.transferCharacteristics, v.colourMatrix) = (1, primaries, transfer, matrix);
    };
    let b_ref = if x.b_ref { NV_ENC_BFRAME_REF_MODE_MIDDLE } else { NV_ENC_BFRAME_REF_MODE_DISABLED };
    let depth = if c.hdr { 2 } else { 0 };
    // Which part of the union is meant goes by the codec; the driver filled the same one.
    unsafe {
        match c.codec {
            Codec::Hevc => {
                let v = &mut config.encodeCodecConfig.hevcConfig;
                (v.level, v.idrPeriod, v.useBFramesAsRef, v.sliceMode, v.sliceModeData) = (NV_ENC_LEVEL_AUTOSELECT, gop, b_ref, 3, 1);
                if x.high_tier { v.tier = 1; }
                v.flags &= !(HEVC_outputAUD | HEVC_disableSPSPPS | HEVC_chromaFormatIDC | HEVC_pixelBitDepthMinus8 | HEVC_enableFillerDataInsertion);
                v.flags |= HEVC_repeatSPSPPS | bits(HEVC_chromaFormatIDC, 1) | bits(HEVC_pixelBitDepthMinus8, depth);
                vui(&mut v.hevcVUIParameters);
            }
            Codec::Av1 => {
                let v = &mut config.encodeCodecConfig.av1Config;
                (v.level, v.idrPeriod, v.useBFramesAsRef) = (NV_ENC_LEVEL_AV1_AUTOSELECT, gop, b_ref);
                v.tier = x.high_tier as u32;
                v.flags &= !(AV1_outputAnnexBFormat | AV1_disableSeqHdr | AV1_chromaFormatIDC | AV1_enableBitstreamPadding | AV1_inputPixelBitDepthMinus8 | AV1_pixelBitDepthMinus8);
                v.flags |= AV1_repeatSeqHdr | bits(AV1_chromaFormatIDC, 1) | bits(AV1_inputPixelBitDepthMinus8, depth) | bits(AV1_pixelBitDepthMinus8, depth);
                (v.colorPrimaries, v.transferCharacteristics, v.matrixCoefficients, v.colorRange) = (primaries, transfer, matrix, 0);
            }
            _ => {
                let v = &mut config.encodeCodecConfig.h264Config;
                (v.level, v.idrPeriod, v.useBFramesAsRef, v.sliceMode, v.sliceModeData, v.chromaFormatIDC) = (NV_ENC_LEVEL_AUTOSELECT, gop, b_ref, 3, 1, 1);
                v.flags &= !(H264_outputAUD | H264_disableSPSPPS | H264_enableFillerDataInsertion);
                v.flags |= H264_repeatSPSPPS;
                vui(&mut v.h264VUIParameters);
            }
        }
    }
}
fn set_rate(rc: &mut NV_ENC_RC_PARAMS, rate: RateMode, vbv: bool, finer: u8) {
    match rate {
        // One quality, as OBS's CQVBR: no average, only the cap.
        RateMode::Quality { cq, max_kbps } => {
            (rc.rateControlMode, rc.averageBitRate, rc.maxBitRate) = (NV_ENC_PARAMS_RC_VBR, 0, max_kbps.saturating_mul(1000));
            // Whole steps and 256ths; 0 would mean none at all.
            let fine = (cq.clamp(1, 63) * 256).saturating_sub(finer as u32 * 256 / 10).max(256);
            (rc.targetQuality, rc.targetQualityLSB) = ((fine >> 8) as u8, (fine & 255) as u8);
            (rc.vbvBufferSize, rc.vbvInitialDelay) = (0, 0);
        }
        // A second's room, the length of a group: it lands on the average without starving the key pictures.
        RateMode::Bitrate { kbps } => {
            let bps = kbps.saturating_mul(1000);
            (rc.rateControlMode, rc.averageBitRate, rc.maxBitRate) = (NV_ENC_PARAMS_RC_CBR, bps, bps);
            (rc.targetQuality, rc.targetQualityLSB) = (0, 0);
            (rc.vbvBufferSize, rc.vbvInitialDelay) = (if vbv { bps } else { 0 }, 0);
        }
    }
}

/// A texture the driver knows; mapped while `uses` pictures that show it are inside.
struct Known { texture: ID3D11Texture2D, handle: *mut c_void, mapped: *mut c_void, format: u32, uses: u32, last: u64 }
/// A picture inside the encoder: the how manieth it is, its place on the grid, its texture. The texture is written again only
/// when this is gone.
struct Inside { n: u64, slot: i64, known: usize, _picture: Picture }
/// Textures kept registered; a pool has far fewer.
const KNOWN: usize = 32;

/// Everything `submit`'s side needs; one user at a time.
struct Feed { picture: Box<NV_ENC_PIC_PARAMS>, init: Box<NV_ENC_INITIALIZE_PARAMS>, config: Box<NV_ENC_CONFIG>, known: Vec<Option<Known>>, inside: VecDeque<Inside>, /** It takes no other numbers while it runs. */ fixed: bool, /** What it was opened with, while it works the fast way. */ full: Option<(GUID, u32, u32)> }
// Only used under its lock.
unsafe impl Send for Feed {}
impl Feed {
    /// The texture's place in `known`, mapped once more.
    fn map(&mut self, s: &Session, c: &EncoderConfig, texture: &ID3D11Texture2D, n: u64) -> Result<usize> {
        let i = match self.known.iter().position(|k| k.as_ref().is_some_and(|k| k.texture == *texture)) { Some(i) => i, None => self.register(s, c, texture)? };
        let Some(k) = &mut self.known[i] else { return Err(E_UNEXPECTED.into()) };
        // The same texture again while it is still read: mapped already, and mapping is once at a time.
        if k.uses == 0 {
            let mut p = NV_ENC_MAP_INPUT_RESOURCE::new();
            p.registeredResource = k.handle;
            s.told("MapInputResource", s.call(s.api.0.nvEncMapInputResource, &mut p))?;
            (k.mapped, k.format) = (p.mappedResource, p.mappedBufferFmt);
        }
        (k.uses, k.last) = (k.uses + 1, n);
        Ok(i)
    }
    fn register(&mut self, s: &Session, c: &EncoderConfig, texture: &ID3D11Texture2D) -> Result<usize> {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut d); }
        let format = match d.Format {
            DXGI_FORMAT_NV12 if !c.hdr => NV_ENC_BUFFER_FORMAT_NV12,
            DXGI_FORMAT_P010 if c.hdr => NV_ENC_BUFFER_FORMAT_YUV420_10BIT,
            DXGI_FORMAT_B8G8R8A8_UNORM if !c.hdr => NV_ENC_BUFFER_FORMAT_ARGB,
            f => return Err(because(E_INVALIDARG, &format!("a texture of format {}", f.0))),
        };
        if d.Width < c.width || d.Height < c.height { return Err(because(E_INVALIDARG, &format!("a texture of {}x{}", d.Width, d.Height))); }
        let mut p = NV_ENC_REGISTER_RESOURCE::new();
        (p.resourceType, p.resourceToRegister, p.bufferFormat, p.bufferUsage) = (NV_ENC_INPUT_RESOURCE_TYPE_DIRECTX, texture.as_raw(), format, NV_ENC_INPUT_IMAGE);
        (p.width, p.height) = (c.width, c.height);
        s.told("RegisterResource", s.call(s.api.0.nvEncRegisterResource, &mut p))?;
        let new = Known { texture: texture.clone(), handle: p.registeredResource, mapped: std::ptr::null_mut(), format, uses: 0, last: 0 };
        if self.known.len() >= KNOWN && let Some(i) = (0..self.known.len()).filter(|&i| self.known[i].as_ref().is_none_or(|k| k.uses == 0)).min_by_key(|&i| self.known[i].as_ref().map_or(0, |k| k.last)) {
            if let Some(old) = self.known[i].replace(new) { s.call(s.api.0.nvEncUnregisterResource, old.handle); }
            return Ok(i);
        }
        self.known.push(Some(new));
        Ok(self.known.len() - 1)
    }
    fn unmap(&mut self, s: &Session, i: usize) {
        let Some(k) = &mut self.known[i] else { return };
        k.uses = k.uses.saturating_sub(1);
        if k.uses == 0 { let _ = s.told("UnmapInputResource", s.call(s.api.0.nvEncUnmapInputResource, std::mem::replace(&mut k.mapped, std::ptr::null_mut()))); }
    }
    /// Lets go of the pictures that are `gone`.
    fn release(&mut self, s: &Session, gone: impl Fn(&Inside) -> bool) {
        let mut i = 0;
        while i < self.inside.len() {
            if gone(&self.inside[i]) { if let Some(p) = self.inside.remove(i) { self.unmap(s, p.known); } } else { i += 1; }
        }
    }
}

/// A picture for `times` places on the frame grid from `slot` on (more than one: it fills a hole); `key`: the first one starts anew.
struct Job { picture: Picture, slot: i64, times: u32, key: bool }
struct State {
    queue: VecDeque<Job>,
    /// Times of the pictures inside, in the order they went in.
    sent: VecDeque<Ticks>,
    /// Pictures given to the driver, and those whose bits were taken. No more than there are outputs lie between.
    submitted: u64, done: u64,
    /// `finish` was called; the driver was told that nothing more comes; nobody wants the rest.
    draining: bool, flushed: bool, stop: bool,
    grid: Grid,
    /// The numbers in use, and those the driver has still to be told.
    asked: RateMode, rate: Option<RateMode>, light: Option<bool>,
    /// The average asked of the encoder, trimmed so that the measured one is right.
    kbps: Option<u32>,
    ended: Option<Result<()>>,
    /// The session is closed.
    gone: bool,
    used: Option<(u32, u32)>,
    alive: Instant,
}
struct Inner {
    c: EncoderConfig, gpu: Arc<Gpu>, b: u32, vbv: bool, /** `Rung::finer`, for other numbers on the way. */ finer: u8, session: Session,
    /// Taken before `state` where both are.
    feed: Mutex<Feed>,
    state: Mutex<State>,
    /// Room in the line, or the end.
    changed: Condvar,
    /// The thread has something else to look at than the next picture's bits.
    wake: HANDLE,
    key: AtomicBool,
}
unsafe impl Send for Inner {}
unsafe impl Sync for Inner {}
impl Drop for Inner { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.wake); } } }

pub(crate) struct Direct { inner: Arc<Inner>, track: TrackHandle, pub rung: Rung, pub notes: Vec<String>, thread: Option<std::thread::JoinHandle<()>> }
impl Direct {
    fn start(api: &'static Api, gpu: &Arc<Gpu>, c: &EncoderConfig, rung: Rung, out: &mut Option<Out>, trial: Option<probe::Trial>) -> Result<Direct> {
        let Opened { session, init, config, b, notes } = open(api, gpu, c, rung)?;
        let track = track_of(c);
        // The stream's own header says size and depth before the first picture: another one than asked for never starts.
        let mut ready = false;
        let mut head = [0u8; 1024];
        let mut size = 0u32;
        let mut p = NV_ENC_SEQUENCE_PARAM_PAYLOAD::new();
        (p.spsppsBuffer, p.inBufferSize, p.outSPSPPSPayloadSize) = (head.as_mut_ptr() as _, head.len() as u32, &mut size);
        if session.told("GetSequenceParams", session.call(api.0.nvEncGetSequenceParams, &mut p)).is_ok() { ready = take_header(c, &track, &head[..(size as usize).min(head.len())])?; }

        let room = session.outputs.len();
        let inner = Arc::new(Inner {
            b, vbv: config.rcParams.vbvBufferSize != 0, finer: rung.finer, session, wake: unsafe { CreateEventW(None, false, false, None)? }, key: AtomicBool::new(false), changed: Condvar::new(), gpu: gpu.clone(),
            feed: Mutex::new(Feed { picture: NV_ENC_PIC_PARAMS::boxed(), init, config, known: Vec::with_capacity(16), inside: VecDeque::with_capacity(room + b as usize + 1), fixed: false, full: None }),
            state: Mutex::new(State { queue: VecDeque::with_capacity(WAITING), sent: VecDeque::with_capacity(room + 1), submitted: 0, done: 0, draining: false, flushed: false, stop: false, grid: Grid::new(c.fps), asked: c.rate, rate: None, light: None, kbps: None, ended: None, gone: false, used: None, alive: Instant::now() }),
            c: c.clone(),
        });
        let Some(on_packet) = out.take() else { return Err(E_INVALIDARG.into()) };
        let usual = SECOND * c.fps.1 as i64 / c.fps.0 as i64;
        // AV1's pictures come in the order they are shown, each with the hidden ones it needs.
        let late = if c.codec == Codec::Av1 { 0 } else { b.min(2) as i64 * usual };
        let sink = Sink { out: on_packet, track: track.clone(), ready, clock: Clock::new(late), meter: matches!(c.rate, RateMode::Bitrate { .. }).then(|| Meter::new(c.rate)), usual, bytes: vec![], trial };
        let i = inner.clone();
        let thread = std::thread::Builder::new().name("encoder".into()).spawn(move || i.run(sink)).map_err(|_| Error::from(E_OUTOFMEMORY))?;
        Ok(Direct { inner, track, rung, notes, thread: Some(thread) })
    }
    pub fn track(&self) -> &TrackHandle { &self.track }
    pub fn b_frames(&self) -> u32 { self.inner.b }
    pub fn qp_used(&self) -> Option<(u32, u32)> { lock(&self.inner.state).used }
    pub fn submit(&self, picture: Picture, pts: Ticks) -> Result<bool> { self.inner.submit(picture, pts) }
    pub fn wait_room(&self, timeout: Duration) -> Result<bool> {
        let until = Instant::now() + timeout;
        let mut s = lock(&self.inner.state);
        loop {
            s.failed()?;
            if s.queue.len() < WAITING { return Ok(true); }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(false); }
            s = self.inner.changed.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    pub fn fill_every_hole(&self) { lock(&self.inner.state).grid.fill_all(); }
    pub fn request_key(&self) { self.inner.key.store(true, Relaxed); }
    pub fn lighten(&self, on: bool) { lock(&self.inner.state).light = Some(on); }
    pub fn set_rate(&self, rate: RateMode) {
        if std::mem::discriminant(&rate) == std::mem::discriminant(&self.inner.c.rate) { let mut s = lock(&self.inner.state); (s.asked, s.rate) = (rate, Some(rate)); }
    }
    pub fn finish(self) -> Result<()> {
        {
            let mut s = lock(&self.inner.state);
            if s.submitted == 0 && s.queue.is_empty() { return s.failed(); }
            (s.draining, s.alive) = (true, Instant::now());
        }
        self.inner.pump().map_err(|e| self.inner.fault(e))?;
        let mut s = lock(&self.inner.state);
        loop {
            if let Some(end) = &s.ended { return end.clone(); }
            if s.alive.elapsed() > STALLED { drop(s); return Err(self.inner.fault(DXGI_ERROR_DEVICE_HUNG.into())); }
            s = self.inner.changed.wait_timeout(s, Duration::from_millis(500)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}
impl Drop for Direct {
    fn drop(&mut self) {
        let Some(thread) = self.thread.take() else { return };
        { let mut s = lock(&self.inner.state); s.stop = true; s.queue.clear(); }
        self.inner.changed.notify_all();
        unsafe { let _ = SetEvent(self.inner.wake); }
        if thread.thread().id() == std::thread::current().id() { return; }
        let until = Instant::now() + Duration::from_secs(3);
        let mut s = lock(&self.inner.state);
        while !s.gone {
            let left = until.saturating_duration_since(Instant::now());
            // A driver that hangs keeps its thread; better one thread lost than Rune.
            if left.is_zero() { warn!("the encoder does not end; left behind"); return; }
            s = self.inner.changed.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        drop(s);
        let _ = thread.join();
    }
}
impl State {
    fn failed(&self) -> Result<()> { match &self.ended { Some(Err(e)) => Err(e.clone()), Some(Ok(())) => Err(MF_E_SHUTDOWN.into()), None => Ok(()) } }
}

impl Inner {
    /// An error in the middle of a session: unless the card itself is gone, the next encoder goes through Media Foundation.
    fn fault(&self, e: Error) -> Error {
        if e.code() != DXGI_ERROR_DEVICE_REMOVED && self.gpu.check().is_ok() { avoid(); }
        e
    }
    fn submit(&self, picture: Picture, pts: Ticks) -> Result<bool> {
        {
            let mut s = lock(&self.state);
            s.failed()?;
            if s.queue.len() >= WAITING {
                if s.alive.elapsed() <= STALLED { return Ok(false); }
                drop(s);
                self.gpu.check()?;
                return Err(self.fault(DXGI_ERROR_DEVICE_HUNG.into()));
            }
            // An idle encoder's silence is no stall.
            if s.queue.is_empty() && s.sent.is_empty() { s.alive = Instant::now(); }
            let Some((slot, times)) = s.grid.take(pts) else { return Ok(true) };
            s.queue.push_back(Job { picture, slot, times, key: self.key.swap(false, Relaxed) });
        }
        self.pump().map_err(|e| self.fault(e))?;
        Ok(true)
    }
    /// Gives the driver what waits in line, as far as there is room for its bits; then the end.
    fn pump(&self) -> Result<()> {
        let mut f = lock(&self.feed);
        loop {
            let (picture, slot, key) = {
                let mut s = lock(&self.state);
                if s.stop || s.flushed || s.ended.is_some() || s.submitted - s.done >= self.session.outputs.len() as u64 { return Ok(()); }
                match s.queue.front() {
                    Some(j) => (j.picture.clone(), j.slot, j.key),
                    None if s.draining => {
                        s.flushed = true;
                        drop(s);
                        self.flush()?;
                        unsafe { let _ = SetEvent(self.wake); }
                        return Ok(());
                    }
                    None => return Ok(()),
                }
            };
            if !self.encode(&mut f, picture, slot, key)? { return Ok(()); }
            let mut s = lock(&self.state);
            // For its other places it stays in line. (Stopped meanwhile, the line is empty.)
            if let Some(j) = s.queue.front_mut() && j.times > 1 { (j.slot, j.times, j.key) = (j.slot + 1, j.times - 1, false); } else { s.queue.pop_front(); }
            drop(s);
            self.changed.notify_all();
        }
    }
    /// One picture into the driver. Ok(false): it is busy; what is under way brings the next try.
    fn encode(&self, f: &mut Feed, picture: Picture, slot: i64, key: bool) -> Result<bool> {
        let (n, rate, kbps, light) = { let mut s = lock(&self.state); (s.submitted, s.rate.take(), s.kbps.take(), s.light.take()) };
        if let Some(on) = light { self.lighten(f, on); }
        if let Some(rate) = kbps.map(|kbps| RateMode::Bitrate { kbps }).or(rate) { self.reconfigure(f, rate); }
        let known = f.map(&self.session, &self.c, &picture, n)?;
        f.inside.push_back(Inside { n, slot, known, _picture: picture });
        let o = &self.session.outputs[(n % self.session.outputs.len() as u64) as usize];
        let (mapped, format) = f.known[known].as_ref().map_or((std::ptr::null_mut(), 0), |k| (k.mapped, k.format));
        let p = &mut *f.picture;
        (p.inputWidth, p.inputHeight, p.inputPitch) = (self.c.width, self.c.height, self.c.width);
        (p.encodePicFlags, p.frameIdx, p.inputTimeStamp, p.inputDuration) = (if key { NV_ENC_PIC_FLAG_FORCEIDR } else { 0 }, n as u32, slot as u64, 1);
        (p.inputBuffer, p.bufferFmt, p.pictureStruct) = (mapped, format, NV_ENC_PIC_STRUCT_FRAME);
        (p.outputBitstream, p.completionEvent) = (o.bits, o.done.0);
        // Counted first: its bits may be there before the call returns.
        let alone = { let mut s = lock(&self.state); let t = s.grid.time(slot); s.sent.push_back(t); s.submitted += 1; s.submitted == s.done + 1 };
        let mut status;
        let mut tries = 0;
        loop {
            status = self.session.call(self.session.api.0.nvEncEncodePicture, p);
            // Busy with nothing of ours under way: nobody else would try again.
            if status != NV_ENC_ERR_ENCODER_BUSY || !alone || tries >= 100 { break; }
            tries += 1;
            std::thread::sleep(Duration::from_millis(1));
        }
        // It needs the next picture first: a B.
        if matches!(status, NV_ENC_SUCCESS | NV_ENC_ERR_NEED_MORE_INPUT) { return Ok(true); }
        { let mut s = lock(&self.state); s.sent.pop_back(); s.submitted -= 1; }
        if let Some(i) = f.inside.pop_back() { f.unmap(&self.session, i.known); }
        if status == NV_ENC_ERR_ENCODER_BUSY && !alone { return Ok(false); }
        self.session.told("EncodePicture", status).map(|_| false)
    }
    fn flush(&self) -> Result<()> {
        let mut p = NV_ENC_PIC_PARAMS::boxed();
        (p.encodePicFlags, p.completionEvent) = (NV_ENC_PIC_FLAG_EOS, self.session.flushed.0);
        match self.session.call(self.session.api.0.nvEncEncodePicture, &mut *p) { NV_ENC_ERR_NEED_MORE_INPUT => Ok(()), s => self.session.told("EncodePicture (the end)", s) }
    }
    /// One pass, no help from the game's cores and the fastest preset; or what it was opened with.
    fn lighten(&self, f: &mut Feed, on: bool) {
        if on == f.full.is_some() || f.fixed { return; }
        let rc = &f.config.rcParams;
        let now = (f.init.presetGUID, rc.multiPass, rc.flags);
        let to = f.full.take().unwrap_or((PRESETS[0], NV_ENC_MULTI_PASS_DISABLED, now.2 & !(RC_enableAQ | RC_aqStrength)));
        if on { f.full = Some(now); }
        // A driver that keeps to its preset still leaves out the second pass.
        for preset in [to.0, now.0] {
            (f.init.presetGUID, f.config.rcParams.multiPass, f.config.rcParams.flags) = (preset, to.1, to.2);
            match self.tell(f) { Ok(()) => { info!("encoder: {}{}", if on { "the fast way" } else { "as chosen again" }, if preset == to.0 { "" } else { ", at the same preset" }); return; } Err(e) => info!("encoder: it does not change its speed so: {e}") }
        }
        (f.init.presetGUID, f.config.rcParams.multiPass, f.config.rcParams.flags) = now;
        f.full = if on { None } else { Some(to) };
    }
    fn tell(&self, f: &mut Feed) -> Result<()> {
        let mut p = NV_ENC_RECONFIGURE_PARAMS::boxed();
        p.reInitEncodeParams = *f.init;
        p.reInitEncodeParams.encodeConfig = &mut *f.config;
        self.session.told("ReconfigureEncoder", self.session.call(self.session.api.0.nvEncReconfigureEncoder, &mut *p))
    }
    /// Other numbers from the next picture on.
    fn reconfigure(&self, f: &mut Feed, rate: RateMode) {
        if f.fixed { return; }
        set_rate(&mut f.config.rcParams, rate, self.vbv, self.finer);
        if let Err(e) = self.tell(f) { warn!("encoder: goes on with the old rate: {e}"); f.fixed = true; }
    }

    /// The thread: asleep until the next picture's bits are there.
    fn run(&self, mut sink: Sink) {
        // It only passes bits on, and must do so while a game fills every core.
        unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST); }
        let ended = self.take_all(&mut sink);
        // The callback goes first: whoever sees the end knows no packet follows.
        drop(sink);
        let ended = {
            let stopped = lock(&self.state).stop;
            ended.map_err(|e| if stopped { e } else { warn!("encoder stopped: {e}"); self.fault(e) })
        };
        { let mut s = lock(&self.state); s.queue.clear(); s.ended = Some(ended); }
        self.changed.notify_all();
        self.close();
        lock(&self.state).gone = true;
        self.changed.notify_all();
    }
    fn take_all(&self, sink: &mut Sink) -> Result<()> {
        loop {
            let n = {
                let s = lock(&self.state);
                if s.stop || s.flushed && s.done == s.submitted { return Ok(()); }
                s.done
            };
            let o = &self.session.outputs[(n % self.session.outputs.len() as u64) as usize];
            match unsafe { WaitForMultipleObjects(&[self.wake, o.done], false, INFINITE) } {
                WAIT_OBJECT_0 => {}
                e if e.0 == WAIT_OBJECT_0.0 + 1 => self.take(o, sink)?,
                _ => return Err(Error::from_thread()),
            }
        }
    }
    fn take(&self, o: &Output, sink: &mut Sink) -> Result<()> {
        let (api, codec) = (&self.session.api.0, self.c.codec);
        let mut l = NV_ENC_LOCK_BITSTREAM::new();
        l.outputBitstream = o.bits;
        self.session.told("LockBitstream", self.session.call(api.nvEncLockBitstream, &mut l))?;
        let raw = if l.bitstreamBufferPtr.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(l.bitstreamBufferPtr as *const u8, l.bitstreamSizeInBytes as usize) } };
        let key = l.pictureType == NV_ENC_PIC_TYPE_IDR;
        let head = if key && !sink.ready { take_header(&self.c, &sink.track, raw) } else { Ok(sink.ready) };
        sink.bytes.clear();
        bits::to_sample_in(codec, raw, &mut sink.bytes);
        self.session.told("UnlockBitstream", self.session.call(api.nvEncUnlockBitstream, o.bits))?;
        sink.ready = head?;
        let slot = l.outputTimeStamp as i64;
        let (went_in, pts, done, rate) = {
            let mut s = lock(&self.state);
            s.done += 1;
            s.alive = Instant::now();
            s.used = Some(s.used.map_or((l.frameAvgQP, l.frameAvgQP), |u| (u.0.min(l.frameAvgQP), u.1.max(l.frameAvgQP))));
            (s.sent.pop_front(), s.grid.time(slot), s.done, s.asked)
        };
        // Its own picture is read to the end; so is, whatever the order was, every one as old as the B pictures allow.
        lock(&self.feed).release(&self.session, |i| i.slot == slot || i.n + (self.b as u64) < done);
        self.pump()?;
        sink.give(self, key, if codec == Codec::Av1 { went_in.unwrap_or(pts) } else { pts }, went_in, rate);
        Ok(())
    }
    /// Lets the driver finish, then takes everything back in the order NVIDIA asks for.
    fn close(&self) {
        let mut f = lock(&self.feed);
        let (done, submitted, flushed) = { let mut s = lock(&self.state); (s.done, s.submitted, std::mem::replace(&mut s.flushed, true)) };
        if !flushed && submitted > 0 { let _ = self.flush(); }
        let until = Instant::now() + Duration::from_millis(700);
        for n in done..submitted {
            let o = &self.session.outputs[(n % self.session.outputs.len() as u64) as usize];
            if unsafe { WaitForSingleObject(o.done, until.saturating_duration_since(Instant::now()).as_millis() as u32) } != WAIT_OBJECT_0 { info!("NVENC: {} pictures never came out", submitted - n); break; }
            let mut l = NV_ENC_LOCK_BITSTREAM::new();
            l.outputBitstream = o.bits;
            if self.session.call(self.session.api.0.nvEncLockBitstream, &mut l) == NV_ENC_SUCCESS { self.session.call(self.session.api.0.nvEncUnlockBitstream, o.bits); }
        }
        // The end's own event as well: only then is nothing of ours in use.
        if submitted > 0 { unsafe { WaitForSingleObject(self.session.flushed, 100); } }
        f.release(&self.session, |_| true);
        for k in f.known.drain(..).flatten() { self.session.call(self.session.api.0.nvEncUnregisterResource, k.handle); }
        self.session.close();
    }
}

/// Turns the encoder's bits into packets, on its thread. `bytes` is used again for each: a packet costs one allocation.
struct Sink { out: Out, track: TrackHandle, ready: bool, clock: Clock, meter: Option<Meter>, usual: Ticks, bytes: Vec<u8>, trial: Option<probe::Trial> }
impl Sink {
    fn give(&mut self, i: &Inner, key: bool, pts: Ticks, went_in: Option<Ticks>, rate: RateMode) {
        // Without its header nothing can be played; the first key picture brings it.
        if self.bytes.is_empty() || !self.ready { return; }
        if let Some(t) = self.trial.take() { t.passed(); }
        let dts = self.clock.dts(pts, None, went_in);
        if let Some(m) = &mut self.meter {
            m.set(rate);
            if let Some(Turn::Mean(kbps)) = m.add(dts, self.bytes.len()) { lock(&i.state).kbps = Some(kbps); }
        }
        (self.out)(Packet { track: 0, pts, dts, duration: self.usual, key, data: self.bytes.as_slice().into() });
    }
}
