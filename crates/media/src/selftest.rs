//! Proof on a real PC (`RuneRecorder.exe --self-test`): a moving pattern goes through every encoder and mode at the frame rate's own
//! pace, into a file, and is read back and compared: how many pictures, how large, how many bits, how alike, how much CPU.
use std::fmt::Write;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use crate::*;
use rune_core::bits;
use rune_core::mp4::{Demuxer, FileMeta, Muxer};
use rune_core::packet::{Codec, Packet, SECOND, Ticks, TrackKind};
use windows::Win32::Foundation::{E_FAIL, FILETIME, RECT};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
use windows::core::Result;

#[derive(Clone, Debug)]
pub struct Options {
    /// Of recording, for each encoder and mode.
    pub seconds: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Where the files go while they are looked at; None: the temporary folder.
    pub folder: Option<PathBuf>,
    /// One part only, of `PARTS`; None: all of them.
    pub only: Option<String>,
    /// Hears each line as it is known.
    pub say: Option<fn(&str)>,
}
impl Default for Options { fn default() -> Self { Options { seconds: 6, width: 1920, height: 1080, fps: 60, folder: None, only: None, say: None } } }
/// The parts `Options::only` knows, so that each can run in a process of its own.
pub const PARTS: [&str; 6] = ["colours", "memory", "h264", "hevc", "av1", "cpu"];
#[derive(Clone, Debug, Default)]
pub struct Report { pub text: String, pub ok: bool, say: Option<fn(&str)> }
impl Report {
    fn line(&mut self, s: &str) { rune_core::info!("self-test: {s}"); if let Some(f) = self.say { f(s); } self.text.push_str(s); self.text.push('\n'); }
    fn fail(&mut self, s: &str) { self.ok = false; self.line(&format!("FAIL {s}")); }
}

/// Runs everything; takes some ten seconds for each encoder and mode. Media Foundation is started and stopped here.
pub fn run(options: &Options) -> Report {
    let mut r = Report { ok: true, say: options.say, ..Default::default() };
    let o = Options { seconds: options.seconds.clamp(2, 60), width: options.width.clamp(256, 7680) & !1, height: options.height.clamp(144, 4320) & !1, fps: options.fps.clamp(10, 240), ..options.clone() };
    rune_win::com(true);
    if let Err(e) = startup() { r.fail(&format!("Media Foundation: {e}")); return r; }
    match Gpu::new(None) {
        Ok(gpu) => all(&gpu, &o, &mut r),
        Err(e) => r.fail(&format!("graphics device: {e}")),
    }
    shutdown();
    if o.only.is_none() { r.line(if r.ok { "PASS all" } else { "FAIL" }); }
    r
}

fn all(gpu: &Arc<Gpu>, o: &Options, r: &mut Report) {
    let wanted = |part: &str| o.only.as_deref().is_none_or(|p| p == part);
    if wanted("colours") {
        r.line(&format!("{} (0x{:04X})", gpu.name, gpu.vendor));
        for c in [Codec::H264, Codec::Hevc, Codec::Av1] {
            r.line(&format!("{c:?}: encoders {:?}, decoders {:?}", crate::mft::known(c, false), crate::mft::known(c, true)));
        }
        r.line(&format!("this card encodes {:?}", encoders(gpu)));
        match crate::convert::video_colours(gpu) {
            Ok(off) if off <= 3 => r.line(&format!("PASS the video processor's colours: off by {off} of 255 at most")),
            // No fault of a recording: the shader takes its place.
            Ok(off) => r.line(&format!("NOTE the video processor's colours are off by {off} of 255: the shader converts instead")),
            Err(e) => r.line(&format!("NOTE no video processor ({e}): the shader converts instead")),
        }
        match shader_colours(gpu) {
            Ok(off) if off <= 3 => r.line(&format!("PASS the shader's colours: off by {off} of 255 at most")),
            Ok(off) => r.fail(&format!("the shader's colours: off by {off} of 255")),
            Err(e) => r.fail(&format!("the shader: {e}")),
        }
    }
    if wanted("memory") && let Err(e) = memory(o, r) { r.fail(&format!("the parts' memory: {e}")); }
    let scale = (o.width as f64 * o.height as f64 * o.fps as f64 / (1920.0 * 1080.0 * 60.0)).powf(0.75);
    let kbps = |k: f64| (k * scale) as u32;
    let folder = o.folder.clone().unwrap_or_else(std::env::temp_dir);
    let mut said = false;
    for (part, codec) in [("h264", Codec::H264), ("hevc", Codec::Hevc), ("av1", Codec::Av1)] {
        if !wanted(part) { continue; }
        if !encoders(gpu).contains(&codec) {
            // Every card that encodes has H.264; the others are a matter of its age.
            if codec == Codec::H264 { r.fail("this card has no H264 encoder"); } else { r.line(&format!("NOTE this card has no {codec:?} encoder")); }
            continue;
        }
        let quality = RateMode::Quality { cq: if codec == Codec::Av1 { 26 } else { 21 }, max_kbps: kbps(60_000.0) };
        let c = EncoderConfig { codec, rate: quality, speed: 2, ..base(o) };
        let ways: &[Backend] = if gpu.vendor == crate::nvenc::VENDOR { &[Backend::Direct, Backend::Foundation] } else { &[Backend::Foundation] };
        for &way in ways {
            let how = How { backend: Some(way), ..Default::default() };
            // As the engine asks for it on each way.
            let c = EncoderConfig { b_frames: if way == Backend::Direct { 2 } else { 0 }, ..c.clone() };
            r.line(&format!("-- through {way}"));
            let mut jobs = vec![("quality", c.clone()), ("bitrate", EncoderConfig { rate: RateMode::Bitrate { kbps: kbps(20_000.0) }, ..c.clone() })];
            if codec != Codec::H264 { jobs.push(("quality HDR", EncoderConfig { hdr: true, ..c.clone() })); }
            // An encoder that is off at first is brought back over some seconds.
            let long = |c: &EncoderConfig| if busy(c) && way == Backend::Foundation { o.seconds.max(20) } else { o.seconds };
            for (mode, c) in jobs { job(gpu, long(&c), mode, &c, how, &folder, &mut said, r); }
            match still(gpu, &c, how) {
                Ok(()) => r.line(&format!("PASS {codec:?} one texture given again and again")),
                Err(e) => r.fail(&format!("{codec:?} one texture given again and again: {e}")),
            }
            if way == Backend::Direct { match lasting(gpu, &c, how) { Ok(t) => r.line(&format!("PASS {codec:?} {t}")), Err(e) => r.fail(&format!("{codec:?} for a while: {e}")) } }
            speeds(gpu, &c, way, r);
            match ends(gpu, &c, how) { Ok(()) => r.line(&format!("PASS {codec:?} started and ended twenty times")), Err(e) => r.fail(&format!("{codec:?} started and ended again and again: {e}")) }
        }
        // What a recording gets here, measured as a recording does it.
        for fps in [60, 120, 240] {
            let c = EncoderConfig { fps: (fps, 1), gop_frames: fps, b_frames: 2, ..c.clone() };
            let begun = Instant::now();
            match VideoEncoder::start(gpu, &c, Box::new(|_| {})) {
                Ok(e) => r.line(&format!("a recording at {fps} takes {}{}, started in {} ms", e.detail(), e.notes().iter().map(|n| format!("; {n}")).collect::<String>(), begun.elapsed().as_millis())),
                Err(e) => r.fail(&format!("{codec:?} {}x{} at {fps} does not start: {e}", c.width, c.height)),
            }
        }
    }
    if wanted("cpu") {
        // At a size it can follow.
        let cpu = Options { width: 1280, height: 720, fps: 30, ..o.clone() };
        job(gpu, o.seconds, "CPU quality", &EncoderConfig { rate: RateMode::Quality { cq: 23, max_kbps: 20_000 }, software: true, ..base(&cpu) }, How::default(), &folder, &mut said, r);
        job(gpu, o.seconds.max(20), "CPU bitrate", &EncoderConfig { rate: RateMode::Bitrate { kbps: 6000 }, software: true, ..base(&cpu) }, How::default(), &folder, &mut said, r);
    }
}
#[allow(clippy::too_many_arguments)]
fn job(gpu: &Arc<Gpu>, seconds: u32, mode: &str, c: &EncoderConfig, how: How, folder: &Path, said: &mut bool, r: &mut Report) {
    let path = folder.join(format!("rune-self-test-{}.mp4", std::process::id()));
    let name = format!("{:?} {mode}, {}x{} at {}", c.codec, c.width, c.height, c.fps.0);
    let (mut text, mut faults) = (String::new(), vec![]);
    if let Err(e) = one(gpu, seconds, c, how, &path, &mut text, &mut faults, said) { faults.push(e.to_string()); }
    let _ = std::fs::remove_file(&path);
    if faults.is_empty() { r.line(&format!("PASS {name}: {text}")); } else { r.fail(&format!("{name}: {}; {text}", faults.join("; "))); }
}
/// The shader alone, off the formula at worst.
fn shader_colours(gpu: &Arc<Gpu>) -> Result<u8> {
    let (w, h) = (256u32, 64u32);
    let colours = [[255u8, 255, 255, 255], [0, 0, 255, 255], [0, 255, 0, 255], [200, 120, 40, 255]];
    let pixels: Vec<u8> = (0..w * h).flat_map(|i| colours[(i % w / 64) as usize]).collect();
    let src = gpu.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some((&pixels, w * 4)))?;
    let to = TexturePool::new(gpu, w, h, DXGI_FORMAT_NV12, 1).get()?.ok_or(E_FAIL)?;
    crate::convert::by_shader(gpu, &src, (w, h), &to)?;
    let got = read_luma(gpu, &to, 0, w, h)?;
    let mut right = vec![0; (w * h * 3 / 2) as usize];
    crate::convert::bgra_to_nv12(&pixels, w as usize * 4, w as usize, h as usize, &mut right);
    Ok((0..4).map(|i| { let at = (h / 2 * w) as usize + i * 64 + 32; got[at].abs_diff(right[at]) }).max().unwrap_or(0))
}
/// A still screen: the same texture for a second. NVENC maps a texture once at a time; whoever drives it must see to it.
fn still(gpu: &Arc<Gpu>, c: &EncoderConfig, how: How) -> Result<()> {
    let picture = Pattern::new(gpu, c, false)?.draw(1)?;
    let got = Arc::new(Mutex::new(0i64));
    let n = got.clone();
    let e = VideoEncoder::start_with(gpu, c, how, Box::new(move |_| *n.lock().unwrap_or_else(|e| e.into_inner()) += 1))?;
    for i in 0..c.fps.0 as i64 {
        if !e.wait_room(Duration::from_secs(3))? { return Err(E_FAIL.into()); }
        e.submit(&picture, i * SECOND * c.fps.1 as i64 / c.fps.0 as i64, 0)?;
    }
    e.finish()?;
    let got = *got.lock().unwrap_or_else(|e| e.into_inner());
    if got == c.fps.0 as i64 { Ok(()) } else { Err(because(&format!("{got} of {} pictures", c.fps.0))) }
}
fn because(why: &str) -> windows::core::Error { windows::core::Error::new(E_FAIL, why) }
/// Every speed there is, when nobody waits for the clock.
fn speeds(gpu: &Arc<Gpu>, c: &EncoderConfig, way: Backend, r: &mut Report) {
    let pictures = match Pattern::new(gpu, c, false).and_then(|mut p| (0..12).map(|n| p.draw(n)).collect::<Result<Vec<_>>>()) { Ok(p) => p, Err(e) => return r.fail(&format!("the pattern: {e}")) };
    let mut said = vec![];
    let mut one = |name: String, start: &dyn Fn() -> Result<VideoEncoder>| match start().and_then(|e| speed(e, c, &pictures)) {
        Ok(n) => said.push(format!("{name}: {n:.0}")),
        Err(e) => r.fail(&format!("{:?} {name} at full speed: {e}", c.codec)),
    };
    if way == Backend::Direct {
        for rung in crate::nvenc::ladder(5) { one(rung.to_string(), &|| VideoEncoder::start_at(gpu, c, rung, Box::new(|_| {}))); }
    } else {
        for speed in [2, 1, 0] { one(format!("speed {speed}"), &|| VideoEncoder::start_with(gpu, &EncoderConfig { speed, ..c.clone() }, How { backend: Some(way), ..Default::default() }, Box::new(|_| {}))); }
    }
    r.line(&format!("{:?} pictures a second at {}x{} through {way}: {}", c.codec, c.width, c.height, said.join("; ")));
}
/// What each way to work costs the encoder and what it is worth, on pictures of real recordings: how busy the card is at the
/// frame rate's own pace, how large the file, how alike the pictures. `busy` looks at the card and starts a new look.
pub fn weigh(clips: &[PathBuf], rates: &[(Codec, RateMode)], folder: &Path, say: &mut dyn FnMut(&str), busy: &mut dyn FnMut() -> Option<u32>) -> Result<()> {
    use crate::nvenc::Rung;
    rune_win::com(true);
    startup()?;
    let gpu = Gpu::new(None)?;
    let path = folder.join(format!("rune-weigh-{}.mp4", std::process::id()));
    let ways = [(5, true, 0, 0), (5, true, 2, 0), (4, false, 0, 0), (3, false, 0, 0), (3, false, 0, 4), (3, false, 0, 7), (3, false, 0, 10)];
    for (n, clip) in clips.iter().enumerate() {
        let (pictures, info) = match real(&gpu, clip, 120) { Ok(p) => p, Err(e) => { say(&format!("clip {}: not read: {e}", n + 1)); continue; } };
        let plain = pictures.iter().map(|p| read_luma(&gpu, p, 0, info.width, info.height)).collect::<Result<Vec<_>>>()?;
        say(&format!("clip {}: {}x{}, {} pictures", n + 1, info.width, info.height, pictures.len()));
        for &(codec, rate) in rates {
            if !encoders(&gpu).contains(&codec) { continue; }
            for (preset, two_pass, worse, finer) in ways {
                let rate = match rate { RateMode::Quality { cq, max_kbps } => RateMode::Quality { cq: cq + worse, max_kbps }, r => r };
                let c = EncoderConfig { codec, width: info.width, height: info.height, fps: (60, 1), gop_frames: 60, b_frames: 2, rate, speed: 2, ..Default::default() };
                let rung = Rung { preset, two_pass, finer };
                let name = format!("{codec:?} {rung}{}", if worse > 0 { format!(", quality {worse} lower") } else { String::new() });
                match weighed(&gpu, &c, rung, &pictures, &plain, &path, busy) { Ok(t) => say(&format!("{name}: {t}")), Err(e) => say(&format!("{name}: {e}")) }
            }
        }
    }
    let _ = std::fs::remove_file(&path);
    shutdown();
    Ok(())
}
/// The clip's pictures from its middle on, in textures of their own.
fn real(gpu: &Arc<Gpu>, clip: &Path, most: usize) -> Result<(Vec<PoolTexture>, VideoInfo)> {
    let mut reader = VideoReader::open(gpu, clip)?;
    let i = reader.info().clone();
    let (w, h) = (i.width & !1, i.height & !1);
    if i.format != DXGI_FORMAT_NV12 { return Err(because("no NV12")); }
    reader.seek(i.duration / 2)?;
    let pool = TexturePool::new(gpu, w, h, DXGI_FORMAT_NV12, most);
    let mut all = vec![];
    while all.len() < most && let Some(f) = reader.next()? {
        let to = pool.get()?.ok_or(E_FAIL)?;
        let part = D3D11_BOX { left: 0, top: 0, front: 0, right: w, bottom: h, back: 1 };
        unsafe { gpu.context.CopySubresourceRegion(&*to, 0, 0, 0, 0, &f.texture, f.subresource, Some(&part)); }
        all.push(to);
    }
    if all.len() < 2 { return Err(because("too short")); }
    Ok((all, VideoInfo { width: w, height: h, ..i }))
}
fn weighed(gpu: &Arc<Gpu>, c: &EncoderConfig, rung: crate::nvenc::Rung, pictures: &[PoolTexture], plain: &[Vec<u8>], path: &Path, busy: &mut dyn FnMut() -> Option<u32>) -> Result<String> {
    // There and back again: no cut in it.
    let turn = pictures.len() * 2 - 2;
    let place = |n: usize| { let n = n % turn; if n < pictures.len() { n } else { turn - n } };
    let count = 240;
    let packets: Arc<Mutex<Vec<Packet>>> = Arc::default();
    let to = packets.clone();
    let e = VideoEncoder::start_at(gpu, c, rung, Box::new(move |p| to.lock().unwrap_or_else(|e| e.into_inner()).push(p)))?;
    let begun = Instant::now();
    let mut card = None;
    for n in 0..count {
        let due = Duration::from_nanos(n as u64 * 1_000_000_000 / 60);
        if let Some(wait) = due.checked_sub(begun.elapsed()) { std::thread::sleep(wait); }
        if n == 45 { busy(); }
        if n == count - 5 { card = busy(); }
        if !e.wait_room(Duration::from_secs(3))? { return Err(because("it hangs")); }
        e.submit(&pictures[place(n)], n as i64 * SECOND / 60, 0)?;
    }
    let track = e.track_handle();
    let took = e.notes().join("; ");
    e.finish()?;
    let packets = std::mem::take(&mut *packets.lock().unwrap_or_else(|e| e.into_inner()));
    let bytes: usize = packets.iter().map(|p| p.data.len()).sum();
    let mut file = Muxer::new(File::create(path)?, vec![track.get()], FileMeta { title: "Weighed".into(), ..Default::default() })?;
    for p in &packets { file.write(p)?; }
    file.finish()?;
    let mut reader = VideoReader::open(gpu, path)?;
    let (mut n, mut like, mut form, mut least) = (0, 0.0, 0.0, f64::MAX);
    while n < count && let Some(f) = reader.next()? {
        let got = read_luma(gpu, &f.texture, f.subresource, c.width, c.height)?;
        let right = &plain[place(n)];
        let p = psnr(&got, right);
        (like, form, least, n) = (like + p, form + ssim(&got, right, c.width as usize), least.min(p), n + 1);
    }
    let k = n.max(1) as f64;
    let e = speed(VideoEncoder::start_at(gpu, c, rung, Box::new(|_| {}))?, c, pictures)?;
    Ok(format!("card {} %, {:.0} kbps, PSNR {:.3} (lowest {least:.2}), SSIM {:.5}, {e:.0} a second, {n} pictures{}", card.map_or("?".into(), |v| v.to_string()), bytes as f64 * 8.0 * 60.0 / count as f64 / 1000.0, like / k, form / k, if took.is_empty() { String::new() } else { format!(" [{took}]") }))
}
/// How alike two pictures' shapes are, in fields of 8 by 8: 1 is the same.
fn ssim(a: &[u8], b: &[u8], w: usize) -> f64 {
    const A: f64 = 6.5025;
    const B: f64 = 58.5225;
    let (mut sum, mut fields) = (0.0, 0u64);
    for y in (0..(a.len().min(b.len()) / w.max(1)) / 8 * 8).step_by(8) {
        for x in (0..w / 8 * 8).step_by(8) {
            let (mut sa, mut sb, mut aa, mut bb, mut ab) = (0u32, 0u32, 0u32, 0u32, 0u32);
            for r in 0..8 {
                let at = (y + r) * w + x;
                for (p, q) in a[at..at + 8].iter().zip(&b[at..at + 8]) { let (p, q) = (*p as u32, *q as u32); sa += p; sb += q; aa += p * p; bb += q * q; ab += p * q; }
            }
            let (ma, mb) = (sa as f64 / 64.0, sb as f64 / 64.0);
            let (va, vb, co) = (aa as f64 / 64.0 - ma * ma, bb as f64 / 64.0 - mb * mb, ab as f64 / 64.0 - ma * mb);
            sum += (2.0 * ma * mb + A) * (2.0 * co + B) / ((ma * ma + mb * mb + A) * (va + vb + B));
            fields += 1;
        }
    }
    sum / fields.max(1) as f64
}
/// Encoders that end at full work, every other one without waiting for its last pictures.
fn ends(gpu: &Arc<Gpu>, c: &EncoderConfig, how: How) -> Result<()> {
    let mut pattern = Pattern::new(gpu, c, false)?;
    let pictures = (0..4).map(|n| pattern.draw(n)).collect::<Result<Vec<_>>>()?;
    for round in 0..20 {
        let e = VideoEncoder::start_with(gpu, c, how, Box::new(|_| {}))?;
        for n in 0..24 + round { e.wait_room(Duration::from_secs(3))?; e.submit(&pictures[n as usize % 4], n * SECOND * c.fps.1 as i64 / c.fps.0 as i64, 0)?; }
        if round % 2 == 0 { e.finish()?; }
    }
    Ok(())
}
fn speed(e: VideoEncoder, c: &EncoderConfig, pictures: &[PoolTexture]) -> Result<f64> {
    let begun = Instant::now();
    let mut n = 0;
    while n < 600 && begun.elapsed() < Duration::from_secs(2) {
        if !e.wait_room(Duration::from_secs(3))? { return Err(E_FAIL.into()); }
        e.submit(&pictures[n as usize % pictures.len()], n * SECOND * c.fps.1 as i64 / c.fps.0 as i64, 0)?;
        n += 1;
    }
    e.finish()?;
    Ok(n as f64 / begun.elapsed().as_secs_f64())
}
/// Twenty seconds as a session is: times that wobble, pictures given twice, holes, key pictures asked for, other numbers on the way.
fn lasting(gpu: &Arc<Gpu>, c: &EncoderConfig, how: How) -> Result<String> {
    const SECONDS: i64 = 20;
    let (fps, step) = (c.fps.0 as i64 / c.fps.1 as i64, SECOND * c.fps.1 as i64 / c.fps.0 as i64);
    let place = |n: i64| n * SECOND * c.fps.1 as i64 / c.fps.0 as i64;
    let mut pattern = Pattern::new(gpu, c, false)?;
    let got: Arc<Mutex<Vec<(Ticks, Ticks, bool)>>> = Arc::default();
    let to = got.clone();
    let e = VideoEncoder::start_with(gpu, c, how, Box::new(move |p| to.lock().unwrap_or_else(|e| e.into_inner()).push((p.pts, p.dts, p.key))))?;
    let (begun, mut skipped, mut asked, mut last, mut memory) = (Instant::now(), 0, vec![], None, rune_win::memory());
    for n in 0..SECONDS * fps {
        if let Some(wait) = Duration::from_nanos((n * step * 100) as u64).checked_sub(begun.elapsed()) { std::thread::sleep(wait); }
        if n == 5 * fps { memory = rune_win::memory(); }
        // One left out now and then: the next fills its place.
        if n % 211 == 210 { continue; }
        if n % 97 == 50 { e.request_key(); asked.push(n); }
        if n == 10 * fps { e.set_rate(match c.rate { RateMode::Quality { cq, max_kbps } => RateMode::Quality { cq: cq + 4, max_kbps }, r => r }); }
        if n % 3 != 2 || last.is_none() { last = Some(pattern.draw(n)?); }
        let Some(t) = &last else { continue };
        if !e.submit(t, place(n) + [0, 1, -1][n as usize % 3] * step / 4, 0)? { skipped += 1; }
    }
    drop(last);
    e.finish()?;
    let grown = rune_win::memory().private as f64 - memory.private as f64;
    let mut got = std::mem::take(&mut *got.lock().unwrap_or_else(|e| e.into_inner()));
    if skipped > 0 { return Err(because(&format!("{skipped} pictures skipped"))); }
    if !got.windows(2).all(|w| w[0].1 < w[1].1) || got.iter().any(|p| p.1 > p.0) { return Err(because("decode times out of order")); }
    got.sort_unstable_by_key(|p| p.0);
    if got.len() as i64 != SECONDS * fps || got.iter().enumerate().any(|(i, p)| (p.0 - place(i as i64)).abs() > 200) { return Err(because(&format!("{} pictures instead of {}, or not each in its place", got.len(), SECONDS * fps))); }
    if let Some(n) = asked.iter().find(|&&n| !got[n as usize].2) { return Err(because(&format!("no key picture at {n}, where one was asked for"))); }
    if grown > 16e6 { return Err(because(&format!("it took {:.1} MB more on the way", grown / 1e6))); }
    Ok(format!("{SECONDS} s with holes, repeats, {} key pictures asked for and another quality on the way: {} pictures, {:+.1} MB of memory since its fifth second", asked.len(), got.len(), grown / 1e6))
}
/// What each part of a recording takes of the memory, one put to the other.
fn memory(o: &Options, r: &mut Report) -> Result<()> {
    let mut before = rune_win::memory();
    let mut say = |what: &str| {
        // The driver's threads settle.
        std::thread::sleep(Duration::from_millis(300));
        let now = rune_win::memory();
        let mb = |a: u64, b: u64| (a as f64 - b as f64) / 1_048_576.0;
        r.line(&format!("{what}: {:+.1} MB private, {:+.1} MB in use; {:.1} and {:.1} in all", mb(now.private, before.private), mb(now.working, before.working), mb(now.private, 0), mb(now.working, 0)));
        before = now;
    };
    say("this test so far");
    let gpu = Gpu::new(None)?;
    say("a graphics device");
    let c = EncoderConfig { rate: RateMode::Quality { cq: 21, max_kbps: 40_000 }, speed: 2, b_frames: 2, ..base(o) };
    let mut pattern = Pattern::new(&gpu, &c, false)?;
    let pictures = (0..3).map(|n| pattern.draw(n)).collect::<Result<Vec<_>>>()?;
    say("the video processor and three pictures on the card");
    let run = |how: How| -> Result<VideoEncoder> {
        let e = VideoEncoder::start_with(&gpu, &c, how, Box::new(|_| {}))?;
        for n in 0..o.fps as i64 { e.wait_room(Duration::from_secs(3))?; e.submit(&pictures[n as usize % 3], n * SECOND / o.fps as i64, 0)?; }
        Ok(e)
    };
    for way in [Backend::Direct, Backend::Foundation] {
        match run(How { backend: Some(way), ..Default::default() }) {
            Ok(e) => { say(&format!("an H.264 encoder through {way}, at work")); drop(e); say("  and gone"); }
            Err(e) => say(&format!("no encoder through {way} ({e})")),
        }
    }
    let mut sound = (0..6).map(|i| AacEncoder::new(RATE, CHANNELS, 192, i)).collect::<Result<Vec<_>>>()?;
    for a in &mut sound { a.push(&vec![0.01; RATE as usize * 2], 0, &mut |_| {})?; }
    say("six AAC encoders");
    drop(sound);
    say("  and gone");
    drop((pictures, pattern, gpu));
    say("the graphics device gone");
    Ok(())
}
fn base(o: &Options) -> EncoderConfig { EncoderConfig { width: o.width, height: o.height, fps: (o.fps, 1), gop_frames: o.fps, ..Default::default() } }

/// The bitrate needs pictures that can use every bit of it.
fn busy(c: &EncoderConfig) -> bool { matches!(c.rate, RateMode::Bitrate { .. }) }

/// One recording and everything measured on it. `faults`: what is not as it must be.
#[allow(clippy::too_many_arguments)]
fn one(gpu: &Arc<Gpu>, seconds: u32, c: &EncoderConfig, how: How, path: &Path, t: &mut String, faults: &mut Vec<String>, said_sound: &mut bool) -> Result<()> {
    let count = seconds as i64 * c.fps.0 as i64 / c.fps.1 as i64;
    let mut pattern = Pattern::new(gpu, c, busy(c))?;

    // Record, at the pace of the frame rate.
    let muxer: Arc<Mutex<(Vec<Packet>, u64)>> = Default::default();
    let to = muxer.clone();
    let encoder = VideoEncoder::start_with(gpu, c, how, Box::new(move |p| { let mut m = to.lock().unwrap_or_else(|e| e.into_inner()); m.1 += p.data.len() as u64; m.0.push(p); }))?;
    let (name, b) = (format!("{} ({})", encoder.name(), encoder.detail()), encoder.b_frames());
    let mut sound = AacEncoder::new(RATE, CHANNELS, 160, 1).ok();
    let mut audio = vec![];
    let (cpu, begun) = (cpu_time(), Instant::now());
    let mut skipped = 0;
    let mut submit = Duration::ZERO;
    for n in 0..count {
        let due = Duration::from_nanos((n as i128 * 1_000_000_000 * c.fps.1 as i128 / c.fps.0 as i128) as u64);
        if let Some(wait) = due.checked_sub(begun.elapsed()) { std::thread::sleep(wait); }
        let from = Instant::now();
        let picture = pattern.draw(n)?;
        if !encoder.submit(&picture, n * SECOND * c.fps.1 as i64 / c.fps.0 as i64, 0)? { skipped += 1; }
        submit = submit.max(from.elapsed());
        if let Some(s) = &mut sound { s.push(&clicks(n, c.fps), n * SECOND * c.fps.1 as i64 / c.fps.0 as i64, &mut |p| audio.push(p))?; }
    }
    let (track, qp) = (encoder.track_handle(), encoder.qp_used());
    let notes = encoder.notes();
    encoder.finish()?;
    if let Some(s) = &mut sound { s.finish(&mut |p| audio.push(p))?; }
    let took = begun.elapsed().as_secs_f64();
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let core = (cpu_time() - cpu) / took * 100.0;
    let _ = write!(t, "{name}{}, ", if notes.is_empty() { String::new() } else { format!(" [{}]", notes.join("; ")) });
    let (packets, bytes) = std::mem::take(&mut *muxer.lock().unwrap_or_else(|e| e.into_inner()));
    let mut tracks = vec![track.get()];
    if let Some(s) = &sound { tracks.push(s.track("Sound")); }
    let mut file = Muxer::new(File::create(path)?, tracks, FileMeta { title: "Self-test".into(), ..Default::default() })?;
    for p in packets.iter().chain(&audio) { file.write(p)?; }
    file.finish()?;

    // The file itself.
    if skipped > 0 { faults.push(format!("{skipped} pictures skipped")); }
    let d = Demuxer::open(File::open(path)?)?;
    let video = d.video().ok_or(E_FAIL)?;
    let written = d.samples(video).len() as i64;
    if written != count { faults.push(format!("{written} pictures instead of {count}")); }
    let mut times: Vec<Ticks> = (0..written as usize).map(|i| d.pts(video, i)).collect();
    times.sort_unstable();
    let uneven = times.iter().enumerate().filter(|(i, t)| (**t - times[0] - *i as i64 * SECOND * c.fps.1 as i64 / c.fps.0 as i64).abs() > 200).count();
    if uneven > 0 { faults.push(format!("{uneven} pictures off the frame rate's grid")); }
    let info = &d.tracks()[video];
    if info.codec != c.codec { faults.push(format!("{:?} instead of {:?}", info.codec, c.codec)); }
    match bits::sequence(info.codec, &info.config) {
        Some(s) if (s.width, s.height) == (c.width, c.height) => {}
        s => faults.push(format!("size in the stream: {s:?}")),
    }
    if !matches!(info.kind, TrackKind::Video { width, height, .. } if (width, height) == (c.width, c.height)) { faults.push("size in the file".into()); }
    let keys = d.keyframes().len();
    let measured = bytes as f64 * 8.0 / seconds as f64 / 1000.0;
    match c.rate {
        RateMode::Bitrate { kbps } => {
            let off = (measured / kbps as f64 - 1.0) * 100.0;
            let _ = write!(t, "{measured:.0} of {kbps} kbps ({off:+.1} %)");
            if off.abs() > 5.0 { faults.push("the average bitrate is not the chosen one".into()); }
        }
        RateMode::Quality { cq, max_kbps } => {
            let _ = write!(t, "{measured:.0} kbps at quality {cq} (cap {max_kbps})");
            if measured > max_kbps as f64 * 1.1 { faults.push("over the bitrate cap".into()); }
        }
    }
    // Those shown before one that was decoded before them. (AV1 hides its own.)
    let shown_later = (0..written as usize).fold((Ticks::MIN, 0), |(most, n), i| { let p = d.pts(video, i); (most.max(p), n + (p < most) as u32) }).1;
    if b > 0 && c.codec != Codec::Av1 && shown_later == 0 { faults.push("no B picture among them".into()); }
    let _ = write!(t, ", {written} pictures, {shown_later} of them B, {keys} keys, CPU {:.2} % of the PC, {core:.1} % of a core, QP used {qp:?}, longest submit {:.1} ms", core / cores, submit.as_secs_f64() * 1000.0);

    // The rest says nothing against the file: each part on its own.
    let begun = Instant::now();
    if let Err(e) = back(gpu, c, path, count, t, faults) {
        faults.push(format!("cannot be read back: {e}{}", if c.codec == Codec::H264 { "" } else { " (Windows's own decoder for it is an extension from the Store)" }));
    }
    let read = begun.elapsed().as_secs_f64();
    if sound.is_none() { faults.push("no AAC encoder".into()); } else if let Err(e) = heard(path, t, faults, said_sound) { faults.push(format!("the sound cannot be read back: {e}")); }
    let begun = Instant::now();
    // An export takes the way a recording takes: once is enough.
    if !c.software && how.backend != Some(Backend::Foundation) || gpu.vendor != crate::nvenc::VENDOR && !c.software {
        let other = path.with_extension("export.mp4");
        if let Err(e) = exported(gpu, c, &other, faults) { faults.push(format!("no export: {e}")); }
        let _ = std::fs::remove_file(&other);
    }
    let _ = write!(t, "; {took:.1} s recorded, {read:.1} s read back, {:.1} s exported", begun.elapsed().as_secs_f64());
    Ok(())
}
/// Back to pictures.
fn back(gpu: &Arc<Gpu>, c: &EncoderConfig, path: &Path, count: i64, t: &mut String, faults: &mut Vec<String>) -> Result<()> {
    let mut pattern = Pattern::new(gpu, c, busy(c))?;
    let mut reader = VideoReader::open(gpu, path)?;
    let i = reader.info().clone();
    if (i.width, i.height) != (c.width, c.height) { faults.push(format!("decoded as {}x{}", i.width, i.height)); }
    if i.hdr != c.hdr { faults.push(format!("HDR read back as {}", i.hdr)); }
    let (mut n, mut wrong, mut worst, mut sum, mut compared) = (0, 0, f64::MAX, 0.0, 0);
    while let Some(f) = reader.next()? {
        let luma = read_luma(gpu, &f.texture, f.subresource, c.width, c.height)?;
        if Pattern::number(&luma, c.width) != n { wrong += 1; }
        if n % (c.fps.0 as i64 / 2).max(1) == 1 {
            let like = psnr(&luma, &read_luma(gpu, &*pattern.draw(n)?, 0, c.width, c.height)?);
            (worst, sum, compared) = (worst.min(like), sum + like, compared + 1);
        }
        n += 1;
    }
    if n != count { faults.push(format!("{n} pictures decoded")); }
    if wrong > 0 { faults.push(format!("{wrong} pictures out of place")); }
    let mean = sum / compared.max(1) as f64;
    let _ = write!(t, ", PSNR {mean:.1} dB (lowest {worst:.1})");
    if compared == 0 || mean < if busy(c) { 24.0 } else { 30.0 } { faults.push("pictures differ from what was recorded".into()); }
    // An exact seek backwards, and one just before a key picture.
    for at in [count / 2 + 3, c.fps.0 as i64 - 1] {
        reader.seek(at * SECOND * c.fps.1 as i64 / c.fps.0 as i64)?;
        let got = match reader.next()? { Some(f) => Pattern::number(&read_luma(gpu, &f.texture, f.subresource, c.width, c.height)?, c.width), None => -1 };
        if got != at { faults.push(format!("a seek to picture {at} gives {got}")); }
    }
    // A clip that starts and ends between key pictures, as a saved replay does: what is hidden stays hidden, and jumps are exact.
    drop(reader);
    let place = |n: i64| n * SECOND * c.fps.1 as i64 / c.fps.0 as i64;
    let (from, to) = (count / 4 + 7, count - 11);
    let part = path.with_extension("part.mp4");
    let made = || -> std::io::Result<()> {
        rune_core::mp4::cut(std::io::BufReader::new(std::fs::File::open(path)?), std::io::BufWriter::new(std::fs::File::create(&part)?), place(from), place(to))?;
        Ok(())
    };
    match made() {
        Ok(()) => {
            let mut look = || -> Result<()> {
                let mut reader = VideoReader::open(gpu, &part)?;
                let number = |f: Option<crate::Frame>| -> Result<i64> { Ok(match f { Some(f) => Pattern::number(&read_luma(gpu, &f.texture, f.subresource, c.width, c.height)?, c.width), None => -1 }) };
                let (first, mut n, mut last) = (number(reader.next()?)?, 1, -1);
                while let Some(f) = reader.next()? { n += 1; last = number(Some(f))?; }
                if (first, n, last) != (from, to - from, to - 1) { faults.push(format!("a cut of {from} to {to} shows {n} pictures, {first} to {last}")); }
                for at in [(to - from) / 2 + 3, 0, to - from - 1] {
                    reader.seek(place(at))?;
                    let got = number(reader.next()?)?;
                    if got != from + at { faults.push(format!("in a cut, a seek to picture {} gives {got}", from + at)); }
                }
                Ok(())
            };
            if let Err(e) = look() { faults.push(format!("a cut: {e}")); }
        }
        Err(e) => faults.push(format!("no cut: {e}")),
    }
    let _ = std::fs::remove_file(&part);
    if thumbnail(path, SECOND, 320)?.width != 320 { faults.push("thumbnail".into()); }
    Ok(())
}
fn heard(path: &Path, t: &mut String, faults: &mut Vec<String>, said: &mut bool) -> Result<()> {
    let mut all = vec![];
    let mut a = AudioReader::open(path, 0)?;
    while all.len() < RATE as usize * 4 && a.read(&mut all)? {}
    // The click at one second is the first loud sample.
    match all.chunks_exact(2).position(|f| f[0].abs() > 0.25) {
        Some(at) => {
            let late = (at as f64 - RATE as f64) * 1000.0 / RATE as f64;
            if !std::mem::replace(said, true) { let _ = write!(t, ", sound {late:+.1} ms"); }
            if late.abs() > 15.0 { faults.push(format!("sound off by {late:+.1} ms")); }
        }
        None => faults.push("no sound read back".into()),
    }
    Ok(())
}
/// `FileExport`, as fast as it goes: every picture must be there, one hole filled.
fn exported(gpu: &Arc<Gpu>, c: &EncoderConfig, path: &Path, faults: &mut Vec<String>) -> Result<()> {
    let mut pattern = Pattern::new(gpu, c, busy(c))?;
    let config = ExportConfig { video: c.clone(), audio: vec!["Sound".into()], audio_kbps: 128, title: "Self-test".into(), game: String::new() };
    let mut e = FileExport::new(gpu, path, &config)?;
    let count = c.fps.0 as i64;
    for n in (0..count).filter(|n| *n != 5) {
        e.push_video(&pattern.draw(n)?, n * SECOND * c.fps.1 as i64 / c.fps.0 as i64)?;
        e.push_audio(0, &clicks(n, c.fps))?;
    }
    e.finish()?;
    let d = Demuxer::open(File::open(path)?)?;
    let written = d.video().map_or(0, |v| d.samples(v).len()) as i64;
    if written != count { faults.push(format!("export wrote {written} of {count} pictures")); }
    Ok(())
}

/// A detailed picture that slides, with its own number in black and white fields at the top left.
/// `busy`: over it lie patches of other grain, each picture somewhere else: nothing foretells them, like leaves, water and smoke in a game.
struct Pattern { gpu: Arc<Gpu>, wide: ID3D11Texture2D, busy: Option<(ID3D11Texture2D, ID3D11Texture2D)>, label: ID3D11Texture2D, converter: Converter, pool: TexturePool, size: (u32, u32) }
const SLIDE: u32 = 256;
const PATCH: u32 = 128;
const FIELD: u32 = 16;
const FIELDS: u32 = 16;
impl Pattern {
    fn new(gpu: &Arc<Gpu>, c: &EncoderConfig, busy: bool) -> Result<Pattern> {
        let (w, h) = (c.width + SLIDE, c.height + SLIDE);
        let mut pixels = vec![255u8; (w * h * 4) as usize];
        let mut seed = 0x2545_F491u32;
        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i as u32 % w, i as u32 / w);
            seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
            // Slopes, edges, and grain in a third of the fields: something to do for every encoder.
            let grain = if (x / 96 + y / 96) % 3 == 0 { (seed & 63) as i32 - 32 } else { (seed & 7) as i32 - 4 };
            let edge = if (x / 24 + y / 24) % 2 == 0 { 30 } else { 0 };
            for (k, base) in [x * 200 / w, y * 200 / h, (x + y) * 200 / (w + h)].into_iter().enumerate() { p[k] = (base as i32 + edge + grain).clamp(0, 255) as u8; }
        }
        let bind = (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32;
        let wide = gpu.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, bind, 0, Some((&pixels, w * 4)))?;
        let busy = if busy {
            for p in pixels.chunks_exact_mut(4) {
                seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5;
                let v = 96 + (seed >> 5 & 31) as u8;
                (p[0], p[1], p[2]) = (v, v, v);
            }
            let texture = |data| gpu.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, bind, 0, data);
            Some((texture(Some((&pixels[..], w * 4)))?, texture(None)?))
        } else { None };
        let label = gpu.texture(FIELD * FIELDS, FIELD, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, bind, 0, None)?;
        let (format, colour) = if c.hdr { (DXGI_FORMAT_P010, Colour::VideoHdr) } else { (DXGI_FORMAT_NV12, Colour::Video) };
        let mut converter = Converter::new(gpu, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb, c.width, c.height, format, colour)?;
        let to = RECT { left: 0, top: 0, right: (FIELD * FIELDS) as i32, bottom: FIELD as i32 };
        converter.overlay(Some(Overlay { texture: label.clone(), colour: Colour::Srgb, from: None, to, alpha: 1.0, mirror: false }));
        Ok(Pattern { gpu: gpu.clone(), wide, busy, label, converter, pool: TexturePool::new(gpu, c.width, c.height, format, 16), size: (c.width, c.height) })
    }
    fn draw(&mut self, n: i64) -> Result<PoolTexture> {
        let line: Vec<u8> = (0..FIELD * FIELDS).flat_map(|x| { let v = if n >> (x / FIELD) & 1 == 1 { 255 } else { 0 }; [v, v, v, 255] }).collect();
        let fields = line.repeat(FIELD as usize);
        unsafe { self.gpu.context.UpdateSubresource(&self.label, 0, None, fields.as_ptr() as _, FIELD * FIELDS * 4, 0); }
        // There and back, a few pixels a picture.
        let slide = |step: i64| { let at = (n * step).rem_euclid(SLIDE as i64 * 2); at.min(SLIDE as i64 * 2 - at) as i32 };
        let (x, y) = (slide(4), slide(2));
        let from = RECT { left: x, top: y, right: x + self.size.0 as i32, bottom: y + self.size.1 as i32 };
        let until = Instant::now() + Duration::from_secs(4);
        let to = loop {
            if let Some(t) = self.pool.get()? { break t; }
            if Instant::now() > until { return Err(E_FAIL.into()); }
            std::thread::sleep(Duration::from_millis(1));
        };
        let source = match &self.busy {
            None => &self.wide,
            Some((grain, mixed)) => {
                unsafe { self.gpu.context.CopyResource(mixed, &self.wide); }
                // A third of the picture, the same places for the same number.
                let (w, h) = (self.size.0 + SLIDE, self.size.1 + SLIDE);
                let mut seed = (n as u32 + 1).wrapping_mul(0x9E37_79B9) | 1;
                let mut any = |most: u32| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed % most.max(1) };
                for _ in 0..w * h / (3 * PATCH * PATCH) {
                    let (fx, fy, tx, ty) = (any(w - PATCH), any(h - PATCH), any(w - PATCH), any(h - PATCH));
                    unsafe { self.gpu.context.CopySubresourceRegion(mixed, 0, tx, ty, 0, grain, 0, Some(&D3D11_BOX { left: fx, top: fy, front: 0, right: fx + PATCH, bottom: fy + PATCH, back: 1 })); }
                }
                mixed
            }
        };
        self.converter.convert(source, Some(from), &to)?;
        Ok(to)
    }
    /// The number a decoded picture carries.
    fn number(luma: &[u8], width: u32) -> i64 {
        (0..FIELDS).map(|i| ((luma[(FIELD / 2 * width + i * FIELD + FIELD / 2) as usize] > 80) as i64) << i).sum()
    }
}
/// The sound of one picture's time: silence with a click (a loud start of a tone) at one second.
fn clicks(n: i64, fps: (u32, u32)) -> Vec<f32> {
    let at = |n: i64| n * RATE as i64 * fps.1 as i64 / fps.0 as i64;
    (at(n)..at(n + 1)).flat_map(|i| { let i = i - RATE as i64; let v = if (0..4800).contains(&i) { (i as f32 * 0.13).cos() * 0.8 } else { 0.0 }; [v, v] }).collect()
}

/// The brightness of a picture on the card, 8 bit.
fn read_luma(gpu: &Gpu, t: &ID3D11Texture2D, slice: u32, w: u32, h: u32) -> Result<Vec<u8>> {
    let mut d = D3D11_TEXTURE2D_DESC::default();
    unsafe { t.GetDesc(&mut d); }
    let copy = gpu.texture(d.Width, d.Height, d.Format, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None)?;
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    let (w, h) = (w.min(d.Width) as usize, h.min(d.Height) as usize);
    unsafe {
        gpu.context.CopySubresourceRegion(&copy, 0, 0, 0, 0, t, slice, None);
        gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let mut out = Vec::with_capacity(w * h);
        for y in 0..h {
            let row = (m.pData as *const u8).add(y * m.RowPitch as usize);
            if d.Format == DXGI_FORMAT_P010 { out.extend(std::slice::from_raw_parts(row, w * 2).chunks_exact(2).map(|p| p[1])); } else { out.extend_from_slice(std::slice::from_raw_parts(row, w)); }
        }
        gpu.context.Unmap(&copy, 0);
        Ok(out)
    }
}
fn psnr(a: &[u8], b: &[u8]) -> f64 {
    let sum: u64 = a.iter().zip(b).map(|(a, b)| (a.abs_diff(*b) as u64).pow(2)).sum();
    let mean = sum as f64 / a.len().max(1) as f64;
    if a.len() != b.len() { 0.0 } else if mean == 0.0 { 99.0 } else { 10.0 * (255.0 * 255.0 / mean).log10() }
}
/// This process's CPU seconds so far, all threads.
fn cpu_time() -> f64 {
    let mut t = [FILETIME::default(); 4];
    let [a, b, kernel, user] = &mut t;
    unsafe { let _ = GetProcessTimes(GetCurrentProcess(), a, b, kernel, user); }
    let n = |f: &FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
    (n(kernel) + n(user)) as f64 / SECOND as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn says_what_is_missing_instead_of_failing() {
        // Under Wine there is no encoder at all: every line is an honest FAIL and nothing panics or hangs.
        let r = run(&Options { seconds: 2, width: 640, height: 360, fps: 30, ..Default::default() });
        println!("{}", r.text);
        assert!(r.text.contains("CPU quality"));
    }
    #[test]
    fn measures() {
        assert_eq!(psnr(&[1, 2], &[1, 2]), 99.0);
        let a: Vec<u8> = (0..256u32).map(|n| (n * 37 % 251) as u8).collect();
        let b: Vec<u8> = a.iter().map(|v| v / 2 + 40).collect();
        assert!((ssim(&a, &a, 16) - 1.0).abs() < 1e-9 && ssim(&a, &b, 16) < 0.95);
        assert!((psnr(&[0; 100], &[10; 100]) - 28.13).abs() < 0.01);
        let mut luma = vec![16u8; 64 * 16 * 16];
        for (i, v) in luma.iter_mut().enumerate() { if (i % 256) / 16 == 3 { *v = 235; } }
        assert_eq!(Pattern::number(&luma, 256), 8);
        let all: Vec<f32> = (0..60).flat_map(|n| clicks(n, (30, 1))).collect();
        assert_eq!((all.len(), all.chunks(2).position(|f| f[0] > 0.25)), (96000 * 2, Some(48000)));
    }
}
