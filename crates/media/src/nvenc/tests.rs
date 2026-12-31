//! No NVENC runs under Wine. A stand-in with the driver's rules takes its place: it looks at every struct's version, at who is
//! mapped, locked and registered when, holds back B pictures as the real one does, and writes down each rule that is broken.
use super::*;
use crate::{TexturePool, encoder::VideoEncoder};
use std::collections::{HashMap, HashSet};
use std::sync::MutexGuard;
use std::sync::mpsc::{Sender, channel};

#[derive(Clone, Copy, Default)]
struct Manners { /** How long a picture takes. */ ms: u64, /** What the card can. */ no_b: bool, no_two_pass: bool, no_10_bit: bool, refuses_all: bool, /** The how manieth call says busy, fails, or never ends. */ busy_at: u64, fail_at: u64, hang_at: u64, wrong_size: bool }
#[derive(Default)]
struct Notes { faults: Vec<String>, manners: Manners, /** Of the last session. */ rates: Vec<(u32, u32, u32, u8)>, sessions: u32, open: u32, config: Option<(i32, u32, u32, u32, u32)>, most_known: usize, /** Of each reconfiguration: the preset, the passes, whether the game's cores help. */ speeds: Vec<(GUID, u32, bool)>, keeps_preset: bool }
static NOTES: Mutex<Option<Notes>> = Mutex::new(None);
fn notes<R>(f: impl FnOnce(&mut Notes) -> R) -> R { f(lock(&NOTES).get_or_insert_default()) }
fn hold(ok: bool, what: &str) -> bool { if !ok { notes(|n| n.faults.push(what.into())); } ok }

struct Bits { data: Vec<u8>, time: u64, kind: u32, ready: bool, locked: bool }
type Buffer = Arc<Mutex<Bits>>;
struct Waiting { time: u64, input: usize }
#[derive(Default)]
struct Card {
    ready: bool, b: usize, gop: u64, count: u64, calls: u64,
    events: HashSet<usize>, buffers: HashMap<usize, Buffer>, known: HashSet<usize>, mapped: HashSet<usize>,
    /// Pictures held back; outputs given and not used yet; inputs still read.
    held: Vec<Waiting>, outputs: VecDeque<(usize, usize)>, reading: Arc<Mutex<Vec<usize>>>,
    work: Option<Sender<Work>>, worker: Option<std::thread::JoinHandle<()>>, next: usize, ended: bool,
}
struct Work { buffer: Option<Buffer>, input: usize, time: u64, kind: u32, event: usize, hang: bool }
const KEY: &[u8] = &[0, 0, 0, 1, 0x67, 0x64, 0, 0x1f, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 1, 0x6a, 2, 2, 2, 0x80, 0, 0, 3, 0, 0x80, 0, 0, 0x1e, 7, 0x8c, 0x18, 0xcb, 0, 0, 0, 1, 0x68, 0xeb, 0xe3, 0xcb, 0x22, 0xc0, 0, 0, 1, 0x65, 0x88, 0x84, 0x12];

impl Card {
    /// One picture to the hardware: it writes into the oldest output.
    fn write(&mut self, w: Waiting, kind: u32) {
        let Some((buffer, event)) = self.outputs.pop_front() else { hold(false, "no output left"); return };
        lock(&self.reading).push(w.input);
        let hang = notes(|n| n.manners.hang_at) == self.calls;
        if let Some(t) = &self.work { let _ = t.send(Work { buffer: self.buffers.get(&buffer).cloned(), input: w.input, time: w.time, kind, event, hang }); }
    }
    /// What is held back: the last as a P, the ones before it as B.
    fn let_go(&mut self) {
        let Some(p) = self.held.pop() else { return };
        self.write(p, 0);
        for b in std::mem::take(&mut self.held) { self.write(b, 1); }
    }
}
fn work(jobs: std::sync::mpsc::Receiver<Work>, reading: Arc<Mutex<Vec<usize>>>, ms: u64) {
    for w in jobs {
        if w.hang { std::thread::sleep(Duration::from_secs(60)); }
        if ms > 0 && w.buffer.is_some() { std::thread::sleep(Duration::from_millis(ms)); }
        if let Some(b) = w.buffer {
            let mut b = lock(&b);
            hold(!b.ready && !b.locked, "an output written before it was read");
            (b.data, b.time, b.kind, b.ready) = (if w.kind == NV_ENC_PIC_TYPE_IDR { KEY.to_vec() } else { vec![0, 0, 0, 1, 0x41, 0x9a, w.time as u8 | 1, 0x6c] }, w.time, w.kind, true);
            let mut r = lock(&reading);
            if let Some(i) = r.iter().position(|&i| i == w.input) { r.remove(i); }
        }
        unsafe { SetEvent(HANDLE(w.event as _)).unwrap(); }
    }
}

type S = NVENCSTATUS;
const NO: S = 8;
fn card<'a>(e: *mut c_void) -> MutexGuard<'a, Card> { lock(unsafe { &*(e as *const Mutex<Card>) }) }
unsafe extern "system" fn open(p: *mut NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS, out: *mut *mut c_void) -> S {
    let p = unsafe { &*p };
    if !hold(p.version == 0x7101000c && p.apiVersion == 0x0100000c && p.deviceType == 0 && !p.device.is_null(), "open") { return NO; }
    notes(|n| { n.sessions += 1; n.open += 1; });
    unsafe { *out = Box::into_raw(Box::new(Mutex::new(Card { next: 0x1000, ..Default::default() }))) as _; }
    0
}
unsafe extern "system" fn caps(_: *mut c_void, _: GUID, p: *mut NV_ENC_CAPS_PARAM, v: *mut i32) -> S {
    let (p, m) = (unsafe { &*p }, notes(|n| n.manners));
    hold(p.version == 0x7101000c, "caps version");
    unsafe { *v = match p.capsToQuery { 0 => if m.no_b { 0 } else { 4 }, 16 | 17 => 4096, 26 | 30 => 1, 32 => 8_000_000, 39 => !m.no_10_bit as i32, 43 => 2, _ => 0 }; }
    0
}
unsafe extern "system" fn preset(_: *mut c_void, _: GUID, _: GUID, tuning: u32, p: *mut NV_ENC_PRESET_CONFIG) -> S {
    let p = unsafe { &mut *p };
    if !hold(p.version == 0xf104000c && p.presetCfg.version == 0xf108000c && tuning == 1, "preset") { return 15; }
    // As a slow preset comes: with look-ahead and B pictures of its own.
    (p.presetCfg.gopLength, p.presetCfg.frameIntervalP, p.presetCfg.rcParams.lookaheadDepth, p.presetCfg.rcParams.flags) = (250, 4, 16, 0x20 | 0x100);
    0
}
fn read_config(p: &NV_ENC_INITIALIZE_PARAMS) -> &NV_ENC_CONFIG { unsafe { &*p.encodeConfig } }
fn keep_rate(c: &NV_ENC_CONFIG) { let r = &c.rcParams; hold(r.version == 0x7101000c && r.flags & 0x120 == 0 && r.lookaheadDepth == 0, "rate control"); notes(|n| n.rates.push((r.rateControlMode, r.averageBitRate, r.maxBitRate, r.targetQuality))); }
unsafe extern "system" fn init(e: *mut c_void, p: *mut NV_ENC_INITIALIZE_PARAMS) -> S {
    let p = unsafe { &*p };
    let c = read_config(p);
    let m = notes(|n| n.manners);
    if !hold(p.version == 0xf106000c && c.version == 0xf108000c && p.enableEncodeAsync == 1 && p.enablePTD == 1 && p.tuningInfo == 1 && p.flags == 0, "init") { return 15; }
    let mut k = card(e);
    if !hold(!k.ready, "set up twice") { return 9; }
    if m.refuses_all || m.no_two_pass && c.rcParams.multiPass != 0 { return 12; }
    keep_rate(c);
    let h = unsafe { &c.encodeCodecConfig.h264Config };
    notes(|n| n.config = Some((c.frameIntervalP, c.gopLength, h.idrPeriod, h.useBFramesAsRef, h.flags)));
    (k.ready, k.b, k.gop) = (true, c.frameIntervalP as usize - 1, c.gopLength as u64);
    let (tx, rx) = channel();
    let reading = k.reading.clone();
    (k.work, k.worker) = (Some(tx), Some(std::thread::spawn(move || work(rx, reading, m.ms))));
    0
}
unsafe extern "system" fn reconfigure(e: *mut c_void, p: *mut NV_ENC_RECONFIGURE_PARAMS) -> S {
    let p = unsafe { &*p };
    if !hold(p.version == 0xf101000c && p.reInitEncodeParams.version == 0xf106000c && p.flags == 0 && card(e).ready, "reconfigure") { return NO; }
    let c = read_config(&p.reInitEncodeParams);
    let now = (p.reInitEncodeParams.presetGUID, c.rcParams.multiPass, c.rcParams.flags & RC_enableAQ != 0);
    if notes(|n| { n.speeds.push(now); n.keeps_preset && now.0 == PRESETS[0] }) { return NO; }
    keep_rate(c);
    0
}
unsafe extern "system" fn make(e: *mut c_void, p: *mut NV_ENC_CREATE_BITSTREAM_BUFFER) -> S {
    let p = unsafe { &mut *p };
    let mut k = card(e);
    if !hold(p.version == 0x7101000c && k.ready, "make output") { return NO; }
    k.next += 1;
    let id = k.next;
    k.buffers.insert(id, Arc::new(Mutex::new(Bits { data: vec![], time: 0, kind: 0, ready: false, locked: false })));
    p.bitstreamBuffer = id as _;
    0
}
unsafe extern "system" fn unmake(e: *mut c_void, b: *mut c_void) -> S { hold(card(e).buffers.remove(&(b as usize)).is_some(), "unmake output"); 0 }
unsafe extern "system" fn event_on(e: *mut c_void, p: *mut NV_ENC_EVENT_PARAMS) -> S { let p = unsafe { &*p }; hold(p.version == 0x7101000c && card(e).events.insert(p.completionEvent as usize), "event on"); 0 }
unsafe extern "system" fn event_off(e: *mut c_void, p: *mut NV_ENC_EVENT_PARAMS) -> S { let p = unsafe { &*p }; hold(card(e).events.remove(&(p.completionEvent as usize)), "event off"); 0 }
unsafe extern "system" fn register(e: *mut c_void, p: *mut NV_ENC_REGISTER_RESOURCE) -> S {
    let p = unsafe { &mut *p };
    let mut k = card(e);
    if !hold(p.version == 0x7104000c && p.resourceType == 0 && p.bufferUsage == 0 && !p.resourceToRegister.is_null(), "register") { return NO; }
    hold(k.known.insert(p.resourceToRegister as usize), "a texture registered twice");
    let count = k.known.len();
    notes(|n| n.most_known = n.most_known.max(count));
    p.registeredResource = p.resourceToRegister;
    0
}
unsafe extern "system" fn unregister(e: *mut c_void, r: *mut c_void) -> S { let mut k = card(e); hold(!k.mapped.contains(&(r as usize)) && k.known.remove(&(r as usize)), "unregister"); 0 }
unsafe extern "system" fn map(e: *mut c_void, p: *mut NV_ENC_MAP_INPUT_RESOURCE) -> S {
    let p = unsafe { &mut *p };
    let mut k = card(e);
    let id = p.registeredResource as usize;
    if !hold(p.version == 0x7104000c && k.known.contains(&id), "map") { return 24; }
    if !hold(k.mapped.insert(id), "a texture mapped twice") { return 16; }
    (p.mappedResource, p.mappedBufferFmt) = (id as _, NV_ENC_BUFFER_FORMAT_ARGB);
    0
}
unsafe extern "system" fn unmap(e: *mut c_void, m: *mut c_void) -> S {
    let mut k = card(e);
    let id = m as usize;
    hold(k.mapped.remove(&id), "unmap");
    hold(!lock(&k.reading).contains(&id) && k.held.iter().all(|h| h.input != id), "unmapped while it is read");
    0
}
unsafe extern "system" fn encode(e: *mut c_void, p: *mut NV_ENC_PIC_PARAMS) -> S {
    let p = unsafe { &*p };
    let mut k = card(e);
    let m = notes(|n| n.manners);
    if !hold(p.version == 0xf106000c && !k.ended && k.events.contains(&(p.completionEvent as usize)), "encode") { return NO; }
    if p.encodePicFlags & NV_ENC_PIC_FLAG_EOS != 0 {
        k.let_go();
        k.ended = true;
        if let Some(t) = &k.work { let _ = t.send(Work { buffer: None, input: 0, time: 0, kind: 0, event: p.completionEvent as usize, hang: false }); }
        return 0;
    }
    k.calls += 1;
    if k.calls == m.busy_at { return NV_ENC_ERR_ENCODER_BUSY; }
    if k.calls == m.fail_at { return 20; }
    let (input, output) = (p.inputBuffer as usize, p.outputBitstream as usize);
    hold(k.mapped.contains(&input) && p.bufferFmt == NV_ENC_BUFFER_FORMAT_ARGB && p.pictureStruct == 1, "a picture that is not mapped");
    hold(k.buffers.get(&output).is_some_and(|b| { let b = lock(b); !b.ready && !b.locked }) && k.outputs.iter().all(|o| o.0 != output && o.1 != p.completionEvent as usize), "an output that is in use");
    k.outputs.push_back((output, p.completionEvent as usize));
    let w = Waiting { time: p.inputTimeStamp, input };
    if k.count % k.gop == 0 || p.encodePicFlags & NV_ENC_PIC_FLAG_FORCEIDR != 0 {
        k.let_go();
        k.write(w, NV_ENC_PIC_TYPE_IDR);
        k.count = 1;
        return 0;
    }
    k.count += 1;
    k.held.push(w);
    if k.held.len() <= k.b { return NV_ENC_ERR_NEED_MORE_INPUT; }
    k.let_go();
    0
}
unsafe extern "system" fn lock_bits(e: *mut c_void, p: *mut NV_ENC_LOCK_BITSTREAM) -> S {
    let p = unsafe { &mut *p };
    let Some(b) = card(e).buffers.get(&(p.outputBitstream as usize)).cloned() else { hold(false, "lock what is not there"); return NO };
    let mut b = lock(&b);
    if !hold(p.version == 0xf101000c && p.flags == 0 && b.ready && !b.locked, "lock before it is done") { return NO; }
    b.locked = true;
    (p.bitstreamBufferPtr, p.bitstreamSizeInBytes, p.outputTimeStamp, p.pictureType, p.frameAvgQP) = (b.data.as_mut_ptr() as _, b.data.len() as u32, b.time, b.kind, 20 + b.kind);
    0
}
unsafe extern "system" fn unlock(e: *mut c_void, b: *mut c_void) -> S {
    let Some(b) = card(e).buffers.get(&(b as usize)).cloned() else { hold(false, "unlock what is not there"); return NO };
    let mut b = lock(&b);
    hold(b.locked, "unlock");
    (b.locked, b.ready) = (false, false);
    0
}
unsafe extern "system" fn header(e: *mut c_void, p: *mut NV_ENC_SEQUENCE_PARAM_PAYLOAD) -> S {
    let p = unsafe { &*p };
    hold(p.version == 0x7101000c && card(e).ready, "header");
    let mut d = KEY[..KEY.len() - 8].to_vec();
    // Another level of detail in the size: 1296 wide.
    if notes(|n| n.manners.wrong_size) { d[11] = 0x51; }
    unsafe { std::ptr::copy_nonoverlapping(d.as_ptr(), p.spsppsBuffer as *mut u8, d.len()); *p.outSPSPPSPayloadSize = d.len() as u32; }
    0
}
unsafe extern "system" fn destroy(e: *mut c_void) -> S {
    let mut k = card(e);
    hold(k.mapped.is_empty() && k.known.is_empty() && k.buffers.is_empty() && k.events.is_empty(), "destroyed with something of it in use");
    hold(k.calls == 0 || k.ended, "destroyed without a flush");
    k.work = None;
    let worker = k.worker.take();
    drop(k);
    if notes(|n| n.manners.hang_at) == 0 { if let Some(w) = worker { let _ = w.join(); } }
    unsafe { drop(Box::from_raw(e as *mut Mutex<Card>)); }
    notes(|n| n.open -= 1);
    0
}
fn fake() -> &'static Api {
    static API: OnceLock<Api> = OnceLock::new();
    API.get_or_init(|| {
        let mut l: NV_ENCODE_API_FUNCTION_LIST = unsafe { std::mem::zeroed() };
        l.nvEncOpenEncodeSessionEx = Some(open); l.nvEncGetEncodeCaps = Some(caps); l.nvEncGetEncodePresetConfigEx = Some(preset); l.nvEncInitializeEncoder = Some(init); l.nvEncReconfigureEncoder = Some(reconfigure);
        l.nvEncCreateBitstreamBuffer = Some(make); l.nvEncDestroyBitstreamBuffer = Some(unmake); l.nvEncRegisterAsyncEvent = Some(event_on); l.nvEncUnregisterAsyncEvent = Some(event_off);
        l.nvEncRegisterResource = Some(register); l.nvEncUnregisterResource = Some(unregister); l.nvEncMapInputResource = Some(map); l.nvEncUnmapInputResource = Some(unmap);
        l.nvEncEncodePicture = Some(encode); l.nvEncLockBitstream = Some(lock_bits); l.nvEncUnlockBitstream = Some(unlock); l.nvEncGetSequenceParams = Some(header); l.nvEncDestroyEncoder = Some(destroy);
        Api(l)
    })
}

/// The tests share one driver: one after the other.
static ONE: Mutex<()> = Mutex::new(());
struct Run { gpu: Arc<Gpu>, got: Arc<Mutex<Vec<Packet>>>, _one: MutexGuard<'static, ()> }
impl Run {
    fn new(manners: Manners) -> Run {
        let one = lock(&ONE);
        rune_win::com(true);
        crate::startup().unwrap();
        *lock(&NOTES) = Some(Notes { manners, ..Default::default() });
        *lock(&FAILED) = None;
        Run { gpu: Gpu::new(None).unwrap(), got: Arc::default(), _one: one }
    }
    fn start(&self, c: &EncoderConfig) -> Result<VideoEncoder> {
        let to = self.got.clone();
        Direct::start(fake(), &self.gpu, c, Rung::new(5, true), &mut Some(Box::new(move |p| lock(&to).push(p))), None).map(VideoEncoder::direct)
    }
    /// Pictures of a pool that is just large enough.
    fn feed(&self, e: &VideoEncoder, n: std::ops::Range<i64>) {
        let pool = TexturePool::new(&self.gpu, 1280, 720, DXGI_FORMAT_B8G8R8A8_UNORM, 14);
        for i in n {
            assert!(e.wait_room(Duration::from_secs(5)).unwrap());
            let t = loop { if let Some(t) = pool.get().unwrap() { break t; } std::thread::sleep(Duration::from_millis(1)); };
            assert!(e.submit(&t, i * SECOND / 60 + [0, 50_000, -50_000][i as usize % 3], 0).unwrap());
        }
    }
    /// No rule was broken, and nothing is left open.
    fn clean(&self) { notes(|n| { assert!(n.faults.is_empty(), "{:?}", n.faults); assert_eq!(n.open, 0); }); }
}
fn config(b: u32) -> EncoderConfig { EncoderConfig { width: 1280, height: 720, b_frames: b, ..Default::default() } }

#[test]
fn every_picture_comes_out_once_in_its_place() {
    for (b, ms) in [(0, 0), (2, 0), (2, 3), (1, 1)] {
        let r = Run::new(Manners { ms, ..Default::default() });
        let e = r.start(&config(b)).unwrap();
        // Size and headers are known before the first picture.
        assert_eq!((e.b_frames(), e.track().config[0], e.takes_again(), e.notes().len()), (b, 1, true, 0));
        r.feed(&e, 0..150);
        e.request_key();
        r.feed(&e, 150..200);
        assert_eq!(e.qp_used().map(|q| q.0), Some(20));
        e.finish().unwrap();
        let got = lock(&r.got);
        let mut shown: Vec<_> = got.iter().map(|p| p.pts).collect();
        assert_eq!(shown.is_sorted(), b == 0);
        shown.sort_unstable();
        assert_eq!(shown, (0..200).map(|i| i * SECOND / 60).collect::<Vec<_>>());
        // Decode times rise, stay before the times shown, and nothing already decoded is shown later than what comes next asks for.
        assert!(got.windows(2).all(|w| w[0].dts < w[1].dts) && got.iter().all(|p| p.dts <= p.pts));
        for (i, p) in got.iter().enumerate() { assert!(got[i + 1..].iter().all(|q| q.pts > p.dts)); }
        assert_eq!(got.iter().filter(|p| p.key).map(|p| p.pts * 60 / SECOND).collect::<Vec<_>>(), [0, 60, 120, 150]);
        assert_eq!(&got[1].data[..4], &[0, 0, 0, 4]);
        notes(|n| assert!(n.config == Some((b as i32 + 1, 60, 60, if b >= 2 { 2 } else { 0 }, H264_repeatSPSPPS)) && n.most_known <= 28 && n.sessions == 1, "{:?} {}", n.config, n.most_known));
        r.clean();
    }
}
#[test]
fn one_texture_again_and_again_and_holes() {
    let r = Run::new(Manners { ms: 1, ..Default::default() });
    let e = r.start(&config(2)).unwrap();
    let t = TexturePool::new(&r.gpu, 1280, 720, DXGI_FORMAT_B8G8R8A8_UNORM, 1).get().unwrap().unwrap();
    // 15 places at once are more than there are outputs.
    for i in [0, 1, 2, 3, 18, 19, 33] { assert!(e.wait_room(Duration::from_secs(5)).unwrap() && e.submit(&t, i * SECOND / 60, 0).unwrap()); }
    e.finish().unwrap();
    assert_eq!(lock(&r.got).len(), 34);
    assert!(!t.in_use());
    notes(|n| assert_eq!(n.most_known, 1));
    r.clean();
}
#[test]
fn the_rate_is_what_was_chosen() {
    let r = Run::new(Manners::default());
    let e = r.start(&EncoderConfig { rate: RateMode::Quality { cq: 21, max_kbps: 60_000 }, ..config(2) }).unwrap();
    e.set_rate(RateMode::Bitrate { kbps: 1 });
    e.set_rate(RateMode::Quality { cq: 30, max_kbps: 20_000 });
    r.feed(&e, 0..3);
    drop(e);
    notes(|n| assert_eq!(std::mem::take(&mut n.rates), [(1, 0, 60_000_000, 21), (1, 0, 20_000_000, 30)]));
    let e = r.start(&EncoderConfig { rate: RateMode::Bitrate { kbps: 25_000 }, ..config(2) }).unwrap();
    r.feed(&e, 0..3);
    drop(e);
    notes(|n| assert_eq!(n.rates, [(2, 25_000_000, 25_000_000, 0)]));
    r.clean();
}
#[test]
fn a_recording_works_lightly_and_asks_for_the_difference() {
    let quality = |codec| EncoderConfig { codec, rate: RateMode::Quality { cq: 18, max_kbps: 90_000 }, ..config(2) };
    let first = |c: &EncoderConfig, wish| recording(c, wish)[0];
    for (codec, finer) in [(Codec::H264, 7), (Codec::Hevc, 4), (Codec::Av1, 0)] {
        assert_eq!((first(&quality(codec), 5), first(&quality(codec), 3)), (Rung { finer, ..Rung::new(3, false) }, Rung::new(3, false)));
        // A game that needs the card still finds the two fastest behind it.
        assert_eq!(recording(&quality(codec), 5).iter().map(|r| r.preset).collect::<Vec<_>>(), [3, 2, 1]);
    }
    assert_eq!((first(&quality(Codec::H264), 2), first(&quality(Codec::H264), 1)), (Rung::new(2, false), Rung::new(1, false)));
    // Nothing to give in exchange with a fixed bitrate.
    let fixed = EncoderConfig { rate: RateMode::Bitrate { kbps: 25_000 }, ..config(2) };
    assert_eq!(recording(&fixed, 5), ladder(5).collect::<Vec<_>>());
    let mut rc = unsafe { std::mem::zeroed::<NV_ENC_RC_PARAMS>() };
    let mut got = |cq, finer| { set_rate(&mut rc, RateMode::Quality { cq, max_kbps: 1000 }, false, finer); (rc.targetQuality, rc.targetQualityLSB) };
    assert_eq!((got(18, 0), got(18, 7), got(18, 10), got(1, 7)), ((18, 0), (17, 77), (17, 0), (1, 0)));
}
#[test]
fn it_goes_easy_and_comes_back() {
    for keeps in [false, true] {
        let r = Run::new(Manners::default());
        notes(|n| n.keeps_preset = keeps);
        let e = r.start(&config(2)).unwrap();
        e.lighten(false);
        r.feed(&e, 0..3);
        e.lighten(true);
        r.feed(&e, 3..30);
        std::thread::sleep(Duration::from_millis(500));
        e.lighten(false);
        r.feed(&e, 30..33);
        e.finish().unwrap();
        notes(|n| {
            let s = std::mem::take(&mut n.speeds);
            let (first, last) = (s[0], *s.last().unwrap());
            assert!(first == (PRESETS[0], NV_ENC_MULTI_PASS_DISABLED, false) && last.0 != PRESETS[0] && last.1 != NV_ENC_MULTI_PASS_DISABLED && last.2, "{s:?}");
            assert_eq!(s.len(), if keeps { 3 } else { 2 }, "{s:?}");
            if keeps { assert_eq!(s[1], (last.0, NV_ENC_MULTI_PASS_DISABLED, false)); }
        });
        r.clean();
    }
}
#[test]
fn helpers_may_go_but_size_and_depth_not() {
    let r = Run::new(Manners { no_b: true, ..Default::default() });
    let e = r.start(&config(2)).unwrap();
    assert!(e.b_frames() == 0 && e.notes()[0].contains("0 B pictures instead of 2"));
    drop(e);
    notes(|n| n.manners = Manners { no_two_pass: true, ..Default::default() });
    let e = r.start(&config(2)).unwrap();
    assert!(e.b_frames() == 2 && !e.notes().is_empty());
    drop(e);
    notes(|n| n.manners = Manners { wrong_size: true, no_10_bit: true, ..Default::default() });
    assert!(r.start(&config(2)).is_err());
    assert!(r.start(&EncoderConfig { codec: Codec::Hevc, hdr: true, ..config(2) }).is_err());
    assert!(r.start(&EncoderConfig { width: 5120, ..config(2) }).is_err() && r.start(&EncoderConfig { hdr: true, ..config(2) }).is_err());
    notes(|n| n.manners = Manners { refuses_all: true, ..Default::default() });
    // The way out is still there for the one who comes next.
    let mut out: Option<Out> = Some(Box::new(|_| {}));
    assert!(Direct::start(fake(), &r.gpu, &config(2), Rung::new(1, false), &mut out, None).is_err() && out.is_some());
    r.clean();
}
#[test]
fn busy_is_no_failure() {
    for busy_at in [1, 7] {
        let r = Run::new(Manners { ms: 2, busy_at, ..Default::default() });
        let e = r.start(&config(2)).unwrap();
        r.feed(&e, 0..40);
        e.finish().unwrap();
        assert_eq!(lock(&r.got).len(), 40);
        r.clean();
    }
}
#[test]
fn a_failure_ends_it_and_the_next_goes_another_way() {
    let r = Run::new(Manners { ms: 1, fail_at: 20, ..Default::default() });
    let e = r.start(&config(2)).unwrap();
    let t = TexturePool::new(&r.gpu, 1280, 720, DXGI_FORMAT_B8G8R8A8_UNORM, 1).get().unwrap().unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let mut i = 0;
    while e.submit(&t, i * SECOND / 60, 0).is_ok() { i += 1; assert!(Instant::now() < until); std::thread::sleep(Duration::from_millis(1)); }
    assert!(!may(&r.gpu));
    drop(e);
    assert!(!t.in_use());
    r.clean();
}
#[test]
fn a_driver_that_hangs_is_left() {
    let r = Run::new(Manners { hang_at: 9, ..Default::default() });
    let e = r.start(&config(0)).unwrap();
    let t = TexturePool::new(&r.gpu, 1280, 720, DXGI_FORMAT_B8G8R8A8_UNORM, 1).get().unwrap().unwrap();
    let begun = Instant::now();
    let mut i = 0;
    // Full, then an error once it gave no sign of life for so long.
    loop {
        match e.submit(&t, i * SECOND / 60, 0) { Ok(true) => i += 1, Ok(false) => std::thread::sleep(Duration::from_millis(50)), Err(_) => break }
        assert!(begun.elapsed() < STALLED * 2);
    }
    assert_eq!(i, 8 + 4 + WAITING as i64);
    let from = Instant::now();
    drop(e);
    assert!(from.elapsed() < Duration::from_millis(3500));
    // Not `clean`: it is what a hanging driver leaves.
}
#[test]
fn dropped_in_the_middle() {
    let r = Run::new(Manners { ms: 4, ..Default::default() });
    for n in [0, 1, 2, 5, 9] {
        let e = r.start(&config(2)).unwrap();
        r.feed(&e, 0..n);
        let from = Instant::now();
        drop(e);
        assert!(from.elapsed() < Duration::from_millis(500), "{:?}", from.elapsed());
    }
    r.clean();
}
