//! Makes the file a place takes from a part of a clip: the clip itself or a cut of it without encoding when nothing needs changing, else
//! H.264 and AAC on the graphics card, cropped or over a blurred background, with the chosen sound, inside the size. GIFs and smaller
//! screenshots too. Whole files only: each is written under another name first.
use crate::gif;
use crate::job::{Job, Result, ShareError};
use crate::phone::PhoneFile;
use rune_core::mp4::{Demuxer, cut_tracks};
use rune_core::packet::{Codec, SECOND, Ticks, TrackKind};
use rune_core::settings::SharePlatform;
use rune_core::share_plan::{self as rules, Clip, Plan, Rect};
use rune_core::{info, paths, warn};
use rune_media::{AudioReader, Colour, Converter, EncoderConfig, ExportConfig, FileExport, Gpu, Overlay, PoolTexture, RateMode, ReadOptions, TexturePool, Thumbnailer, VideoReader};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

/// A GIF's most: seconds, pictures a second, the short side.
pub const GIF_SECONDS: f64 = 20.0;
const GIF_FPS: f64 = 30.0;
const GIF_SIDE: u32 = 480;
/// Prepared uploads are kept this long.
const KEEP: Duration = Duration::from_secs(3 * 24 * 3600);
/// The picture may start this much after the asked moment and still count as on it (seconds).
const ON_KEY: f64 = 0.02;

/// Where the file goes.
#[derive(Clone, Debug, PartialEq)]
pub enum To {
    /// An upload: kept in the local data folder for three days.
    Site(SharePlatform),
    /// A copy to keep, in the clips folder's Shared, named after its part and size (0: no limit).
    Shared { clips: PathBuf, mb: u32 },
    Phone,
}
/// What to make. The plan comes from `core::share_plan`; `most` from its spec.
#[derive(Clone, Debug, PartialEq)]
pub struct Make {
    pub clip: PathBuf,
    pub plan: Plan,
    pub most: u64,
    /// The clip's sound tracks to hear, mixed when several: `[0]` is the full mix. Empty: no sound.
    pub sound: Vec<usize>,
    pub to: To,
}
/// A finished file.
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    pub path: PathBuf,
    pub bytes: u64,
    /// "" the clip itself, "cut" without encoding, else the encoder's name.
    pub how: String,
}

// ---------------------------------------------------------------- what a clip is

/// Reads what `core::share_plan` needs to know of a clip. Quick, but it reads the disk: not on the window's thread.
pub fn look(path: &Path) -> Result<Clip> {
    let bytes = std::fs::metadata(path)?.len();
    let known = match Demuxer::open(BufReader::new(File::open(path)?)) { Ok(d) => clip_of(&d, bytes), Err(e) => { info!("share: {e}, asking Windows"); None } };
    if let Some(mut c) = known {
        if turned(path).unwrap_or(false) { (c.width, c.height) = (c.height, c.width); c.video = None; } // a phone's: its players turn it, sites may not
        return Ok(c);
    }
    let unreadable = |e: windows::core::Error| ShareError::new("share.err.clip", e);
    let _mf = Media::start()?;
    let r = VideoReader::open(&Gpu::new(None)?, path).map_err(unreadable)?;
    let i = r.info();
    let (w, h) = if i.rotation % 180 == 0 { (i.width, i.height) } else { (i.height, i.width) };
    Ok(Clip { seconds: secs(i.duration), width: w, height: h, fps: i.fps.0 as f64 / i.fps.1.max(1) as f64, video: None, hdr: i.hdr, tracks: rune_media::track_count(path), aac: false, audio_bps: 0, bytes })
}
fn clip_of<R: Read + Seek>(d: &Demuxer<R>, bytes: u64) -> Option<Clip> {
    let video = &d.tracks()[d.video()?];
    let TrackKind::Video { width, height, fps, hdr } = video.kind else { return None };
    let sound: Vec<_> = d.tracks().iter().filter(|t| matches!(t.kind, TrackKind::Audio { .. })).collect();
    (width > 0 && height > 0 && d.duration() > 0).then(|| Clip {
        seconds: secs(d.duration()), width, height, fps: fps.0 as f64 / fps.1.max(1) as f64, video: Some(video.codec), hdr, tracks: sound.len(),
        aac: sound.iter().all(|t| t.codec == Codec::Aac), audio_bps: sound.first().map_or(0, |t| t.bitrate as u64), bytes,
    })
}
/// The picture is stored on its side (its track header's matrix), as phones do.
fn turned(path: &Path) -> Option<bool> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    fn head(b: &[u8]) -> Option<([u8; 4], u64, usize)> {
        let kind = b.get(4..8)?.try_into().ok()?;
        match u32::from_be_bytes(b.get(..4)?.try_into().ok()?) { 1 => Some((kind, u64::from_be_bytes(b.get(8..16)?.try_into().ok()?), 16)), n => Some((kind, n as u64, 8)) }
    }
    let mut at = 0;
    let index = loop {
        let mut b = [0; 16];
        f.seek(SeekFrom::Start(at)).ok()?;
        let n = f.read(&mut b).ok()?;
        let (kind, size, body) = head(&b[..n])?;
        if &kind == b"moov" {
            let mut v = vec![];
            if size > 256 << 20 { return None; }
            f.seek(SeekFrom::Start(at + body as u64)).ok()?;
            (&f).take(size.checked_sub(body as u64)?).read_to_end(&mut v).ok()?;
            break v;
        }
        at = at.checked_add(size)?;
        if size < 8 || at >= len { return None; }
    };
    let inside = |b: &[u8], want: &[u8; 4]| -> Vec<Vec<u8>> {
        let (mut at, mut all) = (0usize, vec![]);
        while let Some((kind, size, body)) = b.get(at..).and_then(head) {
            let Some(end) = at.checked_add(size as usize).filter(|&e| size >= body as u64 && e <= b.len()) else { break };
            if &kind == want { all.push(b[at + body..end].to_vec()); }
            at = end;
        }
        all
    };
    for t in inside(&index, b"trak").iter().flat_map(|t| inside(t, b"tkhd")) {
        let m = if t.first()? == &1 { 52 } else { 40 };
        let n = |i: usize| t.get(m + i * 4..m + i * 4 + 4).map(|b| i32::from_be_bytes(b.try_into().unwrap_or_default()));
        if n(9)? != 0 { return Some(n(0)? == 0 && n(1)? != 0); } // the one with a width
    }
    None
}
fn secs(t: Ticks) -> f64 { t as f64 / SECOND as f64 }
fn ticks(s: f64) -> Ticks { (s * SECOND as f64).round() as Ticks }

// ---------------------------------------------------------------- the files

/// Where prepared uploads are.
fn uploads() -> PathBuf { paths::local().join("Share") }
/// Removes prepared uploads older than three days, and anything a crash left half written. Call once at the program's start, on a work thread.
pub fn clean() {
    let old = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > KEEP));
    for d in std::fs::read_dir(uploads()).into_iter().flatten().flatten() {
        for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() { if old(&f.path()) { let _ = std::fs::remove_file(f.path()); } } // one still being uploaded: next time
    }
}
fn target(m: &Make) -> PathBuf {
    match &m.to {
        To::Site(p) => rules::upload_file(&uploads(), *p, &m.clip, "mp4"),
        To::Shared { clips, mb } => rules::copy_file(&rules::shared_folder(clips), &m.clip, m.plan.start, m.plan.start + m.plan.seconds, *mb),
        To::Phone => rules::copy_file(&uploads().join("phone"), &m.clip, m.plan.start, m.plan.start + m.plan.seconds, 0),
    }
}
/// A file being written beside its place; gone when it is not put there.
struct Draft { path: PathBuf, target: PathBuf }
impl Draft {
    fn new(target: PathBuf) -> Result<Draft> {
        static N: AtomicU64 = AtomicU64::new(0);
        if let Some(d) = target.parent() { std::fs::create_dir_all(d)?; }
        let mut name = target.as_os_str().to_owned();
        name.push(format!(".{}-{}.part", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        Ok(Draft { path: name.into(), target })
    }
    /// In place of an older one; beside it ("name (2).mp4") while that one is still open somewhere, an upload perhaps.
    fn place(&self, how: &str) -> Result<Prepared> {
        let bytes = std::fs::metadata(&self.path)?.len();
        let (stem, ext) = (self.target.with_extension(""), self.target.extension().unwrap_or_default().to_string_lossy().into_owned());
        // `with_extension` cuts at the last dot, which is the real extension's: names keep theirs.
        for n in 1..50 {
            let to = if n == 1 { self.target.clone() } else { let mut s = stem.as_os_str().to_owned(); s.push(format!(" ({n}).{ext}")); s.into() };
            let mut last = None;
            // An antivirus may hold the new file for a moment.
            for _ in 0..4 {
                match std::fs::rename(&self.path, &to) { Ok(()) => return Ok(Prepared { path: to, bytes, how: how.into() }), Err(e) => last = Some(e) }
                if to.exists() { break; }
                std::thread::sleep(Duration::from_millis(150));
            }
            if !to.exists() && let Some(e) = last { return Err(e.into()); }
        }
        Err(ShareError::new("share.err.failed", "no free name"))
    }
}
impl Drop for Draft { fn drop(&mut self) { let _ = std::fs::remove_file(&self.path); } }

/// The files made in this run: the same cut asked again (another try, another site) takes the one already there, while it and its clip are as they were.
struct Made { make: Make, clip: Stamp, out: Prepared, stamp: Stamp }
type Stamp = (u64, SystemTime);
static MADE: Mutex<Vec<Made>> = Mutex::new(vec![]);
fn stamp(p: &Path) -> Option<Stamp> { let m = std::fs::metadata(p).ok()?; Some((m.len(), m.modified().ok()?)) }
fn same_work(a: &Make, b: &Make) -> bool {
    // Every site's copy of the same plan is the same file; one to keep belongs in its own place.
    let place = |t: &To| if let To::Shared { .. } = t { Some(t.clone()) } else { None };
    a.clip == b.clip && a.plan == b.plan && a.sound == b.sound && place(&a.to) == place(&b.to)
}
fn made(m: &Make) -> Option<Prepared> {
    let mut all = MADE.lock().unwrap_or_else(|e| e.into_inner());
    all.retain(|x| stamp(&x.out.path) == Some(x.stamp) && stamp(&x.make.clip) == Some(x.clip));
    all.iter().find(|x| same_work(&x.make, m) && x.out.bytes <= m.most).map(|x| x.out.clone())
}
fn keep(m: &Make, out: &Prepared) {
    if let (Some(clip), Some(stamp)) = (stamp(&m.clip), stamp(&out.path)) {
        let mut all = MADE.lock().unwrap_or_else(|e| e.into_inner());
        all.retain(|x| x.out.path != out.path);
        if all.len() >= 32 { all.remove(0); }
        all.push(Made { make: m.clone(), clip, out: out.clone(), stamp });
    }
}

// ---------------------------------------------------------------- making one

/// Media Foundation, for as long as it is needed.
struct Media;
impl Media { fn start() -> Result<Media> { rune_win::com(true); rune_media::startup()?; Ok(Media) } }
impl Drop for Media { fn drop(&mut self) { rune_media::shutdown(); } }

/// Makes the file. Progress is 0 to 1 over all of it; two at once take turns.
pub fn make(m: Make) -> Job<Prepared> { Job::start("prepare", move |job| prepare(job, &m, &|p| job.at(p))) }

/// One encoding at a time: the card, the memory and a game beside it have others to serve.
fn turn<T: Clone + Send + 'static>(job: &Job<T>) -> Result<std::sync::MutexGuard<'static, ()>> {
    static TURN: Mutex<()> = Mutex::new(());
    loop {
        match TURN.try_lock() {
            Ok(g) => return Ok(g),
            Err(std::sync::TryLockError::Poisoned(e)) => return Ok(e.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => if !job.switch().sleep(Duration::from_millis(200)) { return Err(ShareError::cancelled()); }
        }
    }
}
fn quietly() { unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); } }

fn prepare<T: Clone + Send + 'static>(job: &Job<T>, m: &Make, at: &dyn Fn(f64)) -> Result<Prepared> {
    let clip = look(&m.clip)?;
    let mut m = m.clone();
    m.sound.retain(|&t| t < clip.tracks);
    m.sound.dedup();
    let sane = |v: f64| v.is_finite() && v >= 0.0;
    if !sane(m.plan.start) || !sane(m.plan.seconds) || m.plan.start >= clip.seconds || m.plan.width < 2 || m.plan.height < 2 { return Err(ShareError::new("share.err.failed", "nothing to make")); }
    m.plan.seconds = m.plan.seconds.min(clip.seconds - m.plan.start);
    if let Some(p) = made(&m) { at(1.0); return Ok(p); }
    let _turn = turn(job)?;
    if let Some(p) = made(&m) { at(1.0); return Ok(p); } // made while this one waited
    quietly();
    let out = match as_it_is(job, &m, &clip, at)? { Some(p) => p, None => { at(0.0); encoded(job, &m, &clip, at)? } };
    info!("share: {} bytes, {}", out.bytes, if out.how.is_empty() { "as it is" } else { &out.how });
    keep(&m, &out);
    at(1.0);
    Ok(out)
}

/// The clip itself, or its part without encoding; None: it must be encoded.
fn as_it_is<T: Clone + Send + 'static>(job: &Job<T>, m: &Make, clip: &Clip, at: &dyn Fn(f64)) -> Result<Option<Prepared>> {
    // Several tracks chosen are mixed, so encoded; a silent clip has nothing to choose.
    if !rules::copies_as_it_is(&m.plan, clip, m.most) || m.sound.len() > 1 { return Ok(None); }
    let d = Demuxer::open(BufReader::new(File::open(&m.clip)?))?;
    let Some(video) = d.video() else { return Ok(None) };
    let sound: Vec<usize> = (0..d.tracks().len()).filter(|&t| matches!(d.tracks()[t].kind, TrackKind::Audio { .. })).collect();
    let wanted: Vec<usize> = m.sound.iter().filter_map(|&i| sound.get(i).copied()).collect();
    let (from, to) = (ticks(m.plan.start), ticks(m.plan.start + m.plan.seconds));
    let whole = m.plan.start <= ON_KEY && m.plan.start + m.plan.seconds >= clip.seconds - 0.05;
    if whole && wanted == sound && clip.bytes <= m.most { return Ok(Some(Prepared { path: m.clip.clone(), bytes: clip.bytes, how: String::new() })); }
    // Sites do not all heed what an edit list hides: the cut starts on a key picture or is encoded.
    let Some(key) = d.keyframes().into_iter().find(|&k| (k - from).abs() <= ticks(ON_KEY)) else { return Ok(None) };
    drop(d);
    let draft = Draft::new(target(m))?;
    let share = m.plan.seconds / clip.seconds.max(0.001) * clip.bytes as f64;
    let output = Watched { file: File::create(&draft.path)?, done: 0, step: &|n| { at((n as f64 / share.max(1.0)).min(0.99)); !job.switch().is_cancelled() } };
    let cut = cut_tracks(BufReader::with_capacity(1 << 20, File::open(&m.clip)?), BufWriter::with_capacity(1 << 20, output), key, to, |t| t == video || wanted.contains(&t))
        .and_then(|w| w.into_inner().map_err(|e| e.into_error())).and_then(|w| w.file.sync_data());
    job.check()?;
    cut?;
    // A busy part can come out over the size: encoded after all.
    if std::fs::metadata(&draft.path)?.len() > m.most { return Ok(None); }
    draft.place("cut").map(Some)
}
/// Counts what is written, and stops when told to.
struct Watched<'a> { file: File, done: u64, step: &'a dyn Fn(u64) -> bool }
impl Write for Watched<'_> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if !(self.step)(self.done) { return Err(io::Error::other("cancelled")); }
        let n = self.file.write(b)?;
        self.done += n as u64;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> { self.file.flush() }
}
impl Seek for Watched<'_> { fn seek(&mut self, to: SeekFrom) -> io::Result<u64> { self.file.seek(to) } }

fn encoded<T: Clone + Send + 'static>(job: &Job<T>, m: &Make, clip: &Clip, at: &dyn Fn(f64)) -> Result<Prepared> {
    let _mf = Media::start()?;
    let draft = Draft::new(target(m))?;
    let mut last = None;
    // The card's encoder; again on a fresh device when that one was lost; then Windows's own on the CPU.
    for (round, software) in [false, false, true].into_iter().enumerate() {
        if round == 1 && !last.as_ref().is_some_and(|(_, lost)| *lost) { continue; }
        let gpu = match Gpu::new(None) { Ok(g) => g, Err(e) => { last = Some((ShareError::new("share.err.encoder", e), false)); continue } };
        let (mut bps, mut tried) = (m.plan.video_bps, 0);
        let r: Result<()> = loop {
            tried += 1;
            match encode(job, &gpu, m, clip, &draft.path, bps, software, at) {
                Err(e) => break Err(e),
                Ok((name, sound)) => {
                    let bytes = std::fs::metadata(&draft.path)?.len();
                    if bytes <= m.most { return draft.place(&name); }
                    info!("share: {bytes} bytes at {bps} b/s is over {}", m.most);
                    match rules::retry(bps, bytes, bytes.saturating_sub(sound), m.most, tried, m.plan.seconds) {
                        Some(b) => bps = b,
                        None => return Err(ShareError::new("share.err.tooLong", format!("{bytes} bytes for {}", m.most))),
                    }
                    at(0.0);
                }
            }
        };
        if let Err(e) = r {
            // Not the encoder's doing: another one would not help.
            if e.is_cancelled() || matches!(e.key, "share.err.gone" | "share.err.clip") { return Err(e); }
            warn!("share: {e}, trying the next encoder");
            last = Some((e, gpu.check().is_err()));
        }
    }
    Err(last.map_or_else(|| ShareError::new("share.err.encoder", "no encoder"), |(e, _)| e))
}

fn whole(v: f64) -> (u32, u32) { if (v - v.round()).abs() < 0.01 { (v.round().max(1.0) as u32, 1) } else { ((v * 1000.0).round().max(1.0) as u32, 1000) } }
fn rect(r: Rect) -> RECT { RECT { left: r.x as i32, top: r.y as i32, right: (r.x + r.w) as i32, bottom: (r.y + r.h) as i32 } }

/// One pass over the part, at one bitrate. Gives the encoder's name and the sound's share of the bytes.
#[allow(clippy::too_many_arguments)]
fn encode<T: Clone + Send + 'static>(job: &Job<T>, gpu: &Arc<Gpu>, m: &Make, clip: &Clip, to: &Path, bps: u64, software: bool, at: &dyn Fn(f64)) -> Result<(String, u64)> {
    let failed = |e: windows::core::Error| ShareError::new("share.err.encoder", e);
    let unreadable = |e: windows::core::Error| ShareError::new("share.err.clip", e);
    let p = &m.plan;
    // Straight from the decoder where that is upright SDR; else as Windows shows it.
    let mut reader = VideoReader::open(gpu, &m.clip).map_err(unreadable)?;
    if reader.info().hdr || reader.info().rotation != 0 || reader.info().format != DXGI_FORMAT_NV12 {
        reader = VideoReader::open_with(gpu, &m.clip, &ReadOptions { bgra: true, ..Default::default() }).map_err(unreadable)?;
    }
    let (start, length) = (ticks(p.start), ticks(p.seconds));
    reader.seek(start).map_err(unreadable)?;
    let mut picture = Frames::new(gpu, reader.info(), clip, p, (DXGI_FORMAT_NV12, Colour::Video)).map_err(failed)?;
    let mut sound = Mix::open(&m.clip, &m.sound, start, p.seconds).map_err(unreadable)?;
    let fps = whole(p.fps);
    let audio = if p.audio_bps > 0 { p.audio_bps } else { clip.sound_bps().clamp(96_000, 320_000) };
    let config = ExportConfig {
        video: EncoderConfig { codec: Codec::H264, width: p.width, height: p.height, fps, rate: RateMode::Bitrate { kbps: (bps / 1000).max(1) as u32 }, gop_frames: (p.fps * 2.0).round().max(1.0) as u32, b_frames: 2, software, speed: 2, ..Default::default() },
        audio: if sound.is_some() { vec![String::new()] } else { vec![] },
        audio_kbps: (audio / 1000) as u32,
        title: m.clip.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        game: rules::game_of_file(&m.clip),
    };
    let mut out = FileExport::new(gpu, to, &config).map_err(failed)?;
    let slot = |t: Ticks| (secs(t) * fps.0 as f64 / fps.1 as f64).round() as i64;
    let moment = |n: i64| (n as i128 * SECOND as i128 * fps.1 as i128 / fps.0 as i128) as Ticks;
    // Fewer pictures a second than the clip's: one for each slot. As many: a picture that came a little early or late still counts.
    let thinned = clip.fps > p.fps * 1.05;
    let mut last = -1;
    while let Some(f) = reader.next().map_err(unreadable)? {
        job.check()?;
        let t = f.pts - start;
        if t >= length { break; }
        if t + f.duration <= 0 { continue; }
        let mut n = slot(t.max(0));
        if n <= last { if thinned || n < last { continue; } n = last + 1; }
        if moment(n) >= length { break; }
        last = n;
        let made = picture.make(job, &f.texture, f.subresource).map_err(|e| e.unwrap_or_else(failed))?;
        out.push_video(made, moment(n)).map_err(failed)?;
        if let Some(s) = &mut sound { s.push(secs(t) + 0.5, &mut out).map_err(|e| e.map_or_else(unreadable, failed))?; }
        at((t as f64 / length.max(1) as f64).clamp(0.0, 0.99));
    }
    if last < 0 { return Err(ShareError::new("share.err.clip", "no picture in this part")); }
    let mut spoken = 0;
    if let Some(s) = &mut sound { s.push(f64::INFINITY, &mut out).map_err(|e| e.map_or_else(unreadable, failed))?; spoken = (audio as f64 / 8.0 * p.seconds) as u64; }
    let name = out.encoder();
    out.finish().map_err(failed)?;
    Ok((name, spoken))
}

/// An error of our own (cancelled, stuck) or Windows's.
type Odd = std::result::Result<ShareError, windows::core::Error>;
trait Which { fn unwrap_or_else(self, f: impl FnOnce(windows::core::Error) -> ShareError) -> ShareError; }
impl Which for Box<Odd> { fn unwrap_or_else(self, f: impl FnOnce(windows::core::Error) -> ShareError) -> ShareError { match *self { Ok(e) => e, Err(e) => f(e) } } }

/// The plan's picture from the clip's: scaled, a window of it, or all of it over a blurred mirror of itself.
struct Frames { colour: Colour, main: Converter, from: Option<RECT>, pool: TexturePool, behind: Option<Behind> }
/// The blur: halved again and again to 1/32, mirrored there, and doubled back up. Each step costs a quarter of the one before, and
/// the way up smooths like a wide, soft brush.
struct Behind { front: Converter, front_to: PoolTexture, place: RECT, first: Converter, first_from: RECT, first_to: PoolTexture, steps: Vec<(Converter, PoolTexture)>, _pools: Vec<TexturePool> }

impl Frames {
    /// `out`: what the encoder takes.
    fn new(gpu: &Arc<Gpu>, i: &rune_media::VideoInfo, clip: &Clip, p: &Plan, out: (DXGI_FORMAT, Colour)) -> windows::core::Result<Frames> {
        // BGRA pictures come upright already.
        let bgra = i.format == DXGI_FORMAT_B8G8R8A8_UNORM;
        let (w, h) = if bgra && i.rotation % 180 != 0 { (i.height, i.width) } else { (i.width, i.height) };
        let colour = if bgra { Colour::Srgb } else { Colour::Video };
        let pool = TexturePool::new(gpu, p.width, p.height, out.0, 14);
        let video = |iw, ih, f, c, ow, oh| Converter::new(gpu, iw, ih, f, c, ow, oh, out.0, out.1);
        if !p.blurred {
            // The plan was made for the size the clip says it has.
            let same = (w, h) == (clip.width, clip.height);
            let from = p.crop.map(|c| if same { rect(c) } else { fitted(c, (clip.width, clip.height), (w, h)) });
            return Ok(Frames { colour: out.1, main: video(w, h, i.format, colour, p.width, p.height)?, from, pool, behind: None });
        }
        let (part, place, _) = rules::background(w, h, p.width, p.height);
        let mut pools = vec![];
        let mut one = |ow: u32, oh: u32, f| -> windows::core::Result<PoolTexture> {
            let pool = TexturePool::new(gpu, ow, oh, f, 1);
            let t = pool.get()?.ok_or(windows::Win32::Foundation::E_FAIL)?;
            pools.push(pool);
            Ok(t)
        };
        let size = |k: u32| ((p.width / k).max(2), (p.height / k).max(2));
        let small = DXGI_FORMAT_B8G8R8A8_UNORM;
        let (fw, fh) = size(4);
        let first_to = one(fw, fh, small)?;
        let first = Converter::new(gpu, w, h, i.format, colour, fw, fh, small, Colour::Srgb)?;
        let (mut steps, mut at) = (vec![], (fw, fh));
        for k in [8, 16, 32, 16, 8, 4] {
            let (sw, sh) = size(k);
            steps.push((Converter::new(gpu, at.0, at.1, small, Colour::Srgb, sw, sh, small, Colour::Srgb)?, one(sw, sh, small)?));
            at = (sw, sh);
        }
        let behind = Behind {
            front: video(w, h, i.format, colour, place.w, place.h)?, front_to: one(place.w, place.h, out.0)?, place: rect(place),
            first, first_from: rect(part), first_to, steps, _pools: pools,
        };
        Ok(Frames { colour: out.1, main: video(fw, fh, small, Colour::Srgb, p.width, p.height)?, from: None, pool, behind: Some(behind) })
    }
    fn make<T: Clone + Send + 'static>(&mut self, job: &Job<T>, src: &ID3D11Texture2D, slice: u32) -> std::result::Result<PoolTexture, Box<Odd>> {
        let win = |e| Box::new(Err(e));
        // The encoder gives its pictures back as it goes; five seconds without one is a driver that hangs.
        let mut out = None;
        for _ in 0..2500 {
            out = self.pool.get().map_err(win)?;
            if out.is_some() { break; }
            job.check().map_err(|e| Box::new(Ok(e)))?;
            std::thread::sleep(Duration::from_millis(2));
        }
        let Some(out) = out else { return Err(Box::new(Ok(ShareError::new("share.err.encoder", "the encoder is stuck")))) };
        match &mut self.behind {
            None => self.main.convert_slice(src, slice, self.from, &out).map_err(win)?,
            Some(b) => {
                b.front.convert_slice(src, slice, None, &b.front_to).map_err(win)?;
                b.first.convert_slice(src, slice, Some(b.first_from), &b.first_to).map_err(win)?;
                let mut from = b.first_to.clone();
                for (i, (c, to)) in b.steps.iter_mut().enumerate() {
                    if i == 3 {
                        // Drawn once more over itself, turned round: the smallest picture, so it costs nothing.
                        let (w, h) = extent(to);
                        c.overlay(Some(Overlay { texture: (*from).clone(), colour: Colour::Srgb, from: None, to: RECT { left: 0, top: 0, right: w, bottom: h }, alpha: 1.0, mirror: true }));
                    }
                    c.convert(&from, None, to).map_err(win)?;
                    from = to.clone();
                }
                self.main.overlay(Some(Overlay { texture: (*b.front_to).clone(), colour: self.colour, from: None, to: b.place, alpha: 1.0, mirror: false }));
                self.main.convert(&from, None, &out).map_err(win)?;
            }
        }
        Ok(out)
    }
}
fn extent(t: &PoolTexture) -> (i32, i32) {
    let mut d = Default::default();
    unsafe { t.GetDesc(&mut d); }
    (d.Width as i32, d.Height as i32)
}
/// A window made for one size of picture, on the same picture in another.
fn fitted(c: Rect, made: (u32, u32), now: (u32, u32)) -> RECT {
    let (sx, sy) = (now.0 as f64 / made.0.max(1) as f64, now.1 as f64 / made.1.max(1) as f64);
    let edge = |v: u32, s: f64, most: u32| ((v as f64 * s).round() as u32).min(most) as i32 & !1;
    RECT { left: edge(c.x, sx, now.0), top: edge(c.y, sy, now.1), right: edge(c.x + c.w, sx, now.0).max(2), bottom: edge(c.y + c.h, sy, now.1).max(2) }
}

/// The chosen tracks as one, from the part's start, as long as the part.
struct Mix { tracks: Vec<(AudioReader, Vec<f32>, bool)>, sent: u64, total: u64, block: Vec<f32> }
impl Mix {
    fn open(path: &Path, tracks: &[usize], start: Ticks, seconds: f64) -> windows::core::Result<Option<Mix>> {
        if tracks.is_empty() { return Ok(None); }
        let tracks = tracks.iter().map(|&t| { let mut r = AudioReader::open(path, t)?; r.seek(start)?; Ok((r, vec![], false)) }).collect::<windows::core::Result<_>>()?;
        Ok(Some(Mix { tracks, sent: 0, total: (seconds * rune_media::RATE as f64).round() as u64, block: vec![] }))
    }
    /// Everything up to `until` seconds goes to the file. An error: Err(the clip's), Ok(the file's).
    fn push(&mut self, until: f64, out: &mut FileExport) -> std::result::Result<(), SoundError> {
        let to = if until.is_finite() { ((until * rune_media::RATE as f64) as u64).min(self.total) } else { self.total };
        while self.sent < to {
            let frames = (to - self.sent).min(4800) as usize;
            self.block.clear();
            self.block.resize(frames * 2, 0.0);
            for (reader, have, ended) in &mut self.tracks {
                while have.len() < frames * 2 && !*ended { *ended = !reader.read(have).map_err(SoundError::Clip)?; }
                let n = have.len().min(frames * 2);
                for (to, from) in self.block.iter_mut().zip(have.drain(..n)) { *to += from; }
            }
            // One track alone is as it was; several together may go over.
            if self.tracks.len() > 1 { for s in &mut self.block { *s = soft(*s); } }
            out.push_audio(0, &self.block).map_err(SoundError::File)?;
            self.sent += frames as u64;
        }
        Ok(())
    }
}
enum SoundError { Clip(windows::core::Error), File(windows::core::Error) }
impl SoundError {
    fn map_or_else(self, clip: impl FnOnce(windows::core::Error) -> ShareError, file: impl FnOnce(windows::core::Error) -> ShareError) -> ShareError { match self { SoundError::Clip(e) => clip(e), SoundError::File(e) => file(e) } }
}
/// Untouched up to 0.8, then bent so that it never passes 1.
fn soft(s: f32) -> f32 { let a = s.abs(); if a <= 0.8 { s } else { (1.0 - 0.04 / (a - 0.6)).copysign(s) } }

// ---------------------------------------------------------------- for the phone, screenshots, GIFs

/// Files a phone plays and saves: clips as they are when it can (H.264), else a copy; screenshots as they are. The status is
/// "share.phone.preparing"; the progress is over all of them. Then `PhoneServer::start`.
pub fn for_phone(files: Vec<PathBuf>) -> Job<Vec<PhoneFile>> {
    Job::start("prepare for the phone", move |job| {
        job.say("share.phone.preparing");
        let n = files.len().max(1) as f64;
        let mut out = vec![];
        for (i, f) in files.iter().enumerate() {
            job.check()?;
            job.at(i as f64 / n);
            let name = PhoneFile::new(f);
            if crate::sites::is_picture(f) { if !f.is_file() { return Err(ShareError::new("share.err.gone", f.display())); } out.push(name); continue; }
            let c = look(f)?;
            if rules::plays_on_phones(&c) { out.push(name); continue; }
            let m = Make { clip: f.clone(), plan: rules::copy_plan(0, &c, 0.0, c.seconds), most: u64::MAX, sound: if c.tracks > 0 { vec![0] } else { vec![] }, to: To::Phone };
            let p = prepare(job, &m, &|p| job.at((i as f64 + p) / n))?;
            out.push(PhoneFile { path: p.path, name: name.name });
        }
        Ok(out)
    })
}

/// A screenshot as the site takes it: the file itself, or a JPEG copy under its limit.
pub fn picture(path: &Path, site: SharePlatform) -> Job<Prepared> {
    let path = path.to_path_buf();
    Job::start("prepare picture", move |job| {
        let (bytes, most) = (std::fs::metadata(&path)?.len(), rules::picture_limit(site));
        if bytes <= most { return Ok(Prepared { path, bytes, how: String::new() }); }
        rune_win::com(true);
        let unreadable = |e: windows::core::Error| ShareError::new("share.pictureUnreadable", e);
        let mut image = rune_media::load_image(&path).map_err(unreadable)?;
        let draft = Draft::new(rules::upload_file(&uploads(), site, &path, "jpg"))?;
        for (i, quality) in [92, 85, 75, 85, 75, 60].into_iter().enumerate() {
            job.check()?;
            if i == 3 { image = rune_media::images::load_fit(&path, image.width * 2 / 3, image.height * 2 / 3).map_err(unreadable)?; } // no quality was enough: smaller
            rune_media::save_jpeg(&draft.path, &image, quality)?;
            if std::fs::metadata(&draft.path)?.len() <= most { return draft.place("jpeg"); }
        }
        Err(ShareError::new("share.err.failed", "the picture stays too big"))
    })
}

/// The part as an animated GIF in the clips folder's Shared (its last 20 seconds at most, 480 pixels on the short side, no sound).
pub fn gif(clip: &Path, start: f64, end: f64, clips: &Path) -> Job<Prepared> {
    let (clip, clips) = (clip.to_path_buf(), clips.to_path_buf());
    Job::start("prepare gif", move |job| {
        let c = look(&clip)?;
        let (start, end) = rules::clamp_trim(start, end, c.seconds, GIF_SECONDS);
        let _turn = turn(job)?;
        quietly();
        let _mf = Media::start()?;
        let fps = if c.fps > 0.0 { c.fps.min(GIF_FPS) } else { GIF_FPS };
        let width = if c.width >= c.height { (c.width as f64 * GIF_SIDE as f64 / c.height.max(1) as f64).round() as u32 } else { GIF_SIDE }.min(c.width);
        let count = (((end - start) * fps).round() as usize).max(1);
        let unreadable = |e: windows::core::Error| ShareError::new("share.err.clip", e);
        // Twice over the clip, one picture in memory at a time: the colours first, then the pictures drawn with them.
        let each = |from: f64, f: &mut dyn FnMut(usize, &rune_media::Image) -> Result<()>| -> Result<()> {
            let mut r = Thumbnailer::open(&clip, width).map_err(unreadable)?;
            for i in 0..count {
                job.check()?;
                f(i, &r.at(ticks(start + i as f64 / fps)).map_err(unreadable)?)?;
                job.at(from + 0.49 * i as f64 / count as f64);
            }
            Ok(())
        };
        let mut palette = gif::Palette::default();
        let mut size = (0, 0);
        each(0.0, &mut |_, i| { palette.count(&i.pixels); size = (i.width, i.height); Ok(()) })?;
        let mut target = rules::copy_file(&rules::shared_folder(&clips), &clip, start, end, 0);
        target.set_extension("gif");
        let draft = Draft::new(target)?;
        let (w, h) = (u16::try_from(size.0).unwrap_or(u16::MAX), u16::try_from(size.1).unwrap_or(u16::MAX));
        let mut out = gif::Writer::new(BufWriter::new(File::create(&draft.path)?), w, h, palette.colours())?;
        each(0.49, &mut |i, p| Ok(out.add(&p.pixels, i as f64 / fps)?))?;
        out.finish(end - start)?.into_inner().map_err(|e| e.into_error())?.sync_data()?;
        draft.place("gif")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::mp4::{FileMeta, Muxer};
    use rune_core::packet::{Packet, TrackInfo};

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rune-prepare-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    /// Not real pictures: what is copied is never decoded. A key picture every second, `tracks` of sound.
    fn clip(path: &Path, codec: Codec, seconds: i64, tracks: usize) {
        let mut all = vec![TrackInfo { codec, name: "Video".into(), kind: TrackKind::Video { width: 1920, height: 1080, fps: (60, 1), hdr: false }, bitrate: 8_000_000,
            config: vec![1, 100, 0, 42, 0xFF, 0xE1, 0, 4, 0x67, 100, 0, 42, 1, 0, 2, 0x68, 0xEE] }];
        for i in 0..tracks { all.push(TrackInfo { codec: Codec::Aac, name: format!("Sound {i}"), kind: TrackKind::Audio { rate: 48_000, channels: 2 }, bitrate: 192_000, config: vec![0x11, 0x90] }); }
        let mut m = Muxer::new_plain(File::create(path).unwrap(), all, FileMeta::default()).unwrap();
        for i in 0..seconds * 60 {
            let t = i * SECOND / 60;
            m.write(&Packet { track: 0, pts: t, dts: t, duration: SECOND / 60, key: i % 60 == 0, data: vec![0, 0, 0, 1, i as u8].repeat(200).into() }).unwrap();
            for a in 0..tracks { if i % 2 == 0 { m.write(&Packet { track: a as u16 + 1, pts: t, dts: t, duration: SECOND / 30, key: true, data: vec![a as u8; 60].into() }).unwrap(); } }
        }
        m.finish().unwrap();
    }
    fn whole_plan(c: &Clip, start: f64, seconds: f64) -> Plan { rules::plan(&rules::copy_spec(0), start, seconds, c, rules::Shape::Whole, 0) }

    #[test]
    fn a_fitting_clip_goes_as_it_is_or_cut() {
        let d = folder("asis");
        let f = d.join("Game").join("Game 2026-10-12 21-04-55.mp4");
        std::fs::create_dir(d.join("Game")).unwrap();
        clip(&f, Codec::H264, 10, 2);
        let c = look(&f).unwrap();
        assert_eq!((c.width, c.height, c.tracks, c.video, c.aac), (1920, 1080, 2, Some(Codec::H264), true));
        assert!((c.seconds - 10.0).abs() < 0.1 && (c.fps - 60.0).abs() < 0.1, "{c:?}");
        let to = To::Shared { clips: d.clone(), mb: 0 };
        let m = Make { clip: f.clone(), plan: whole_plan(&c, 0.0, c.seconds), most: u64::MAX, sound: vec![0, 1], to: to.clone() };
        // Two tracks to mix is work; both kept as they are cannot be told from it, so one is asked here.
        let one = Make { sound: vec![0], ..m.clone() };
        let p = make(one.clone()).wait().unwrap();
        assert_eq!((p.how.as_str(), look(&p.path).unwrap().tracks), ("cut", 1), "the other track stays behind");
        let part = make(Make { plan: whole_plan(&c, 3.0, 4.0), ..one.clone() }).wait().unwrap();
        assert_eq!(part.path, d.join("Shared").join("Game 2026-10-12 21-04-55 (0.03-0.07).mp4"));
        let cut = look(&part.path).unwrap();
        assert!((cut.seconds - 4.0).abs() < 0.1 && part.bytes < c.bytes / 2, "{cut:?}");
        // The same again: the same file, not written anew.
        let when = std::fs::metadata(&part.path).unwrap().modified().unwrap();
        assert_eq!(make(Make { plan: whole_plan(&c, 3.0, 4.0), ..one }).wait().unwrap(), part);
        assert_eq!(std::fs::metadata(&part.path).unwrap().modified().unwrap(), when);
        assert_eq!(std::fs::read_dir(d.join("Shared")).unwrap().count(), 2, "no half files");
        let single = d.join("one.mp4");
        clip(&single, Codec::H264, 3, 1);
        let c = look(&single).unwrap();
        let p = make(Make { clip: single.clone(), plan: whole_plan(&c, 0.0, c.seconds), most: u64::MAX, sound: vec![0], to }).wait().unwrap();
        assert_eq!((p.path, p.how.as_str()), (single, ""), "nothing to change: the clip itself");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_phone_gets_what_it_plays() {
        let d = folder("phone");
        let (f, s) = (d.join("a.mp4"), d.join("s.png"));
        clip(&f, Codec::H264, 2, 1);
        std::fs::write(&s, b"x").unwrap();
        let all = for_phone(vec![f.clone(), s.clone()]).wait().unwrap();
        assert_eq!(all, [PhoneFile::new(&f), PhoneFile::new(&s)]);
        assert_eq!(for_phone(vec![d.join("gone.png")]).wait().unwrap_err().key, "share.err.gone");
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn broken_files_say_so() {
        let d = folder("broken");
        let f = d.join("a.mp4");
        std::fs::write(&f, [0, 0, 0, 24, b'f', b't', b'y', b'p', 1, 2, 3]).unwrap();
        assert!(look(&f).is_err() && look(&d.join("none.mp4")).unwrap_err().key == "share.err.gone");
        assert_eq!(turned(&f), None);
        clip(&f, Codec::H264, 1, 0);
        assert_eq!(turned(&f), Some(false));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn a_taken_name_gets_a_number() {
        use std::os::windows::fs::OpenOptionsExt;
        let d = folder("place");
        let t = d.join("a v1.2.mp4");
        std::fs::write(&t, b"old").unwrap();
        let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(&t).unwrap();
        let draft = Draft::new(t.clone()).unwrap();
        std::fs::write(&draft.path, b"new").unwrap();
        let p = draft.place("cut").unwrap();
        drop((draft, held));
        assert_eq!(p.path, d.join("a v1.2 (2).mp4"));
        assert_eq!((std::fs::read(&t).unwrap(), std::fs::read(&p.path).unwrap(), std::fs::read_dir(&d).unwrap().count()), (b"old".to_vec(), b"new".to_vec(), 2));
        std::fs::remove_dir_all(d).unwrap();
    }
    #[test]
    fn small_rules() {
        assert_eq!((whole(60.0), whole(59.94), whole(29.97)), ((60, 1), (59_940, 1000), (29_970, 1000)));
        assert!(soft(0.5) == 0.5 && soft(3.0) < 1.0 && soft(-3.0) > -1.0 && (soft(0.8001) - 0.8).abs() < 0.001);
        assert_eq!(fitted(Rect::new(100, 0, 50, 100), (200, 100), (400, 200)), RECT { left: 200, top: 0, right: 300, bottom: 200 });
    }
    /// A BGRA picture of 640x360: red on the left half, blue on the right, a white line along the top.
    fn picture(gpu: &Gpu) -> ID3D11Texture2D {
        use windows::Win32::Graphics::Direct3D11::*;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC;
        let px: Vec<u8> = (0..640 * 360).flat_map(|i| if i / 640 < 20 { [255, 255, 255, 255] } else if i % 640 < 320 { [0, 0, 255, 255] } else { [255, 0, 0, 255] }).collect();
        let d = D3D11_TEXTURE2D_DESC { Width: 640, Height: 360, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32, ..Default::default() };
        let mut t = None;
        unsafe { gpu.device.CreateTexture2D(&d, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: 640 * 4, SysMemSlicePitch: 0 }), Some(&mut t)).unwrap(); }
        t.unwrap()
    }
    fn pixels(gpu: &Gpu, t: &PoolTexture) -> impl Fn(i32, i32) -> [u8; 3] + use<> {
        use windows::Win32::Graphics::Direct3D11::*;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            t.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            let mut s = None;
            gpu.device.CreateTexture2D(&d, None, Some(&mut s)).unwrap();
            let s = s.unwrap();
            gpu.context.CopyResource(&s, &**t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let all = std::slice::from_raw_parts(m.pData as *const u8, (m.RowPitch * d.Height) as usize).to_vec();
            gpu.context.Unmap(&s, 0);
            move |x, y| { let i = y as usize * m.RowPitch as usize + x as usize * 4; [all[i + 2], all[i + 1], all[i]] }
        }
    }
    #[test]
    fn a_window_of_the_picture_or_all_of_it_over_its_blur() {
        let gpu = Gpu::new(None).unwrap();
        let info = rune_media::VideoInfo { width: 640, height: 360, rotation: 0, fps: (60, 1), duration: SECOND, hdr: false, format: DXGI_FORMAT_B8G8R8A8_UNORM };
        let c = Clip { seconds: 1.0, width: 640, height: 360, fps: 60.0, video: Some(Codec::H264), hdr: false, tracks: 0, aac: true, audio_bps: 0, bytes: 1 };
        let (f, job) = (picture(&gpu), Job::<()>::start("t", |_| Ok(())));
        let draw = |shape| {
            let p = rules::plan(&rules::copy_spec(0), 0.0, 1.0, &c, shape, 360);
            assert_eq!((p.width, p.height), (360, 640));
            let mut frames = Frames::new(&gpu, &info, &c, &p, (DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb)).unwrap();
            let t = frames.make(&job, &f, 0).unwrap_or_else(|e| panic!("{}", e.unwrap_or_else(|e| ShareError::new("", e))));
            pixels(&gpu, &t)
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(&a, b)| a.abs_diff(b) < 12);
        let left = draw(rules::Shape::Crop(0.0));
        assert!(near(left(20, 300), [255, 0, 0]) && near(left(340, 300), [255, 0, 0]) && near(left(180, 5), [255; 3]), "the left end only");
        let at = draw(rules::Shape::Blurred);
        // The picture is 360x202 in the middle (from row 218), as it is.
        assert!(near(at(20, 320), [255, 0, 0]) && near(at(340, 320), [0, 0, 255]) && near(at(20, 222), [255; 3]), "{:?} {:?}", at(20, 320), at(340, 320));
        // Behind it: mirrored, so blue on the left; soft, so the middle is a mix, and no step between neighbours is hard.
        let (l, m, r) = (at(10, 560), at(180, 560), at(350, 560));
        assert!(l[2] > 200 && l[0] < 60 && r[0] > 200 && r[2] < 60, "mirrored: {l:?} {r:?}");
        assert!(m[0] > 60 && m[2] > 60, "blurred: {m:?}");
        assert!((1..360).all(|x| at(x, 560)[0].abs_diff(at(x - 1, 560)[0]) < 14), "smooth");
    }
}
