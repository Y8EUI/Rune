//! The edit written to a file: by the compositor and the mixer the preview uses, or copied as it is when only its ends were cut.
//! It works on a quiet thread with a device of its own, so the PC stays free for other things.
use crate::decode::Decoders;
use crate::render::{Compositor, Target};
use crate::sound;
use rune_core::edit::{ExportChoice, ExportPlan, Format, Project, gif::Gif, lim};
use rune_core::packet::{Codec, SECOND, Ticks};
use rune_media::{Colour, Converter, EncoderConfig, ExportConfig, FileExport, Gpu, Image, RateMode, TexturePool, save_png};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows::Win32::System::Threading::*;
use windows::core::{Interface, PCWSTR};

/// What the window knows of the clip that is saved.
#[derive(Clone, Debug, Default)]
pub struct About {
    /// The clip's codec and its file's whole rate, as `core::mp4` read them (0: not known).
    pub codec: Option<Codec>,
    pub kbps: u32,
    pub title: String,
    pub game: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Failed {
    /// Megabytes needed and free.
    NoSpace(u64, u64),
    /// The file or folder cannot be written.
    Folder,
    /// The card (or Windows) has no encoder for that format.
    Encoder,
    /// Anything else, for the log and a line under "it did not work".
    Other(String),
}
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome { Done { file: PathBuf, copied: bool }, Cancelled, Failed(Failed) }

struct Shared { progress: AtomicU32, cancel: AtomicBool, outcome: Mutex<Option<Outcome>>, began: Ticks, encoder: Mutex<String> }
/// One export under way. Dropped, it is cancelled.
pub struct Export { shared: Arc<Shared>, thread: Option<std::thread::JoinHandle<()>> }

impl Export {
    /// `wake` is called from another thread as it goes on (a few times a second) and when it ends.
    pub fn start(project: Arc<Project>, choice: ExportChoice, about: About, wake: Arc<dyn Fn() + Send + Sync>) -> Export {
        let shared = Arc::new(Shared { progress: AtomicU32::new(0), cancel: AtomicBool::new(false), outcome: Mutex::new(None), began: rune_win::now(), encoder: Mutex::default() });
        let (s, w) = (shared.clone(), wake.clone());
        let thread = std::thread::Builder::new().name("export".into()).spawn(move || {
            rune_win::com(true);
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                // The PC does not fall asleep in the middle of a long one; the wish ends with this thread.
                SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED);
            }
            let started = rune_media::startup();
            let outcome = Job { p: &project, c: &choice, about: &about, s: &s, wake: &*w, said: 0 }.run();
            if started.is_ok() { rune_media::shutdown(); }
            if let Outcome::Failed(f) = &outcome { rune_core::warn!("export: {f:?}"); }
            *s.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(outcome);
            w();
        });
        if thread.is_err() { *shared.outcome.lock().unwrap_or_else(|e| e.into_inner()) = Some(Outcome::Failed(Failed::Other("no thread".into()))); wake(); }
        Export { shared, thread: thread.ok() }
    }
    /// 0..1.
    pub fn progress(&self) -> f32 { f32::from_bits(self.shared.progress.load(Ordering::Relaxed)) }
    /// Seconds still to go, once that can be told.
    pub fn left(&self) -> Option<f64> {
        let (p, past) = (self.progress() as f64, (rune_win::now() - self.shared.began) as f64 / SECOND as f64);
        (p > 0.02 && past > 1.).then(|| past / p - past)
    }
    /// The encoder at work ("NVIDIA NVENC").
    pub fn encoder(&self) -> String { self.shared.encoder.lock().unwrap_or_else(|e| e.into_inner()).clone() }
    /// Stops soon; the unfinished file goes.
    pub fn cancel(&self) { self.shared.cancel.store(true, Ordering::Release) }
    pub fn outcome(&self) -> Option<Outcome> { self.shared.outcome.lock().unwrap_or_else(|e| e.into_inner()).clone() }
}
impl Drop for Export { fn drop(&mut self) { self.cancel(); if let Some(t) = self.thread.take() { let _ = t.join(); } } }

struct Job<'a> { p: &'a Project, c: &'a ExportChoice, about: &'a About, s: &'a Shared, wake: &'a (dyn Fn() + Send + Sync), said: Ticks }
enum Stop { Cancelled, Failed(Failed) }
impl From<windows::core::Error> for Stop { fn from(e: windows::core::Error) -> Stop { Stop::Failed(of(&e)) } }
impl From<std::io::Error> for Stop { fn from(e: std::io::Error) -> Stop { Stop::Failed(of(&windows::core::Error::from(e))) } }
fn of(e: &windows::core::Error) -> Failed {
    let is = |c: WIN32_ERROR| e.code() == c.to_hresult();
    if is(ERROR_DISK_FULL) || is(ERROR_HANDLE_DISK_FULL) { Failed::NoSpace(0, 0) }
    else if is(ERROR_ACCESS_DENIED) || is(ERROR_PATH_NOT_FOUND) || is(ERROR_WRITE_PROTECT) || is(ERROR_SHARING_VIOLATION) || is(ERROR_INVALID_NAME) { Failed::Folder }
    else { Failed::Other(e.to_string()) }
}
fn free_bytes(folder: &Path) -> Option<u64> {
    let mut free = 0;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(rune_win::wide(folder).as_ptr()), Some(&mut free), None, None).ok()?; }
    Some(free)
}

/// The unfinished file: gone unless it was finished.
struct Unfinished(PathBuf);
impl Drop for Unfinished { fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); } }

impl Job<'_> {
    fn run(mut self) -> Outcome {
        match self.write() {
            Ok((file, copied)) => Outcome::Done { file, copied },
            Err(Stop::Cancelled) => Outcome::Cancelled,
            Err(Stop::Failed(f)) => Outcome::Failed(f),
        }
    }
    fn goes_on(&mut self, progress: f64) -> std::result::Result<(), Stop> {
        if self.s.cancel.load(Ordering::Acquire) { return Err(Stop::Cancelled); }
        self.s.progress.store((lim(progress, 0., 1.) as f32).to_bits(), Ordering::Relaxed);
        let now = rune_win::now();
        if now - self.said > SECOND / 5 { self.said = now; (self.wake)(); }
        Ok(())
    }

    fn write(&mut self) -> std::result::Result<(PathBuf, bool), Stop> {
        let (p, c) = (self.p, self.c);
        std::fs::create_dir_all(&c.folder).map_err(|_| Stop::Failed(Failed::Folder))?;
        let plan = p.export_plan(c, self.about.kbps);
        let copy = self.about.codec.and_then(|codec| p.copies(c, codec));
        // Room for it, and a little for Windows.
        let need = match copy { Some((n, a, b)) => (std::fs::metadata(&p.sources[n].file).map_or(0, |m| m.len()) as f64 * (b - a) / p.sources[n].seconds.max(0.1)) as u64, None => p.export_bytes(c, self.about.kbps) };
        if let Some(free) = free_bytes(&c.folder) && free < need + (200 << 20) { return Err(Stop::Failed(Failed::NoSpace((need >> 20) + 200, free >> 20))); }

        let target = c.target("Rune");
        // Written under another name beside it: a file replaced is whole until the new one is.
        let part = Unfinished(target.with_extension(format!("{}.part", c.format.extension())));
        let mut copied = false;
        if let Some((n, a, b)) = copy {
            let ticks = |s: f64| (s * SECOND as f64).round() as Ticks;
            let made = (|| {
                let input = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(&p.sources[n].file)?);
                let output = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&part.0)?);
                rune_core::mp4::cut(input, output, ticks(a), ticks(b))?.into_inner().map_err(|e| e.into_error())?.sync_all()
            })();
            match made {
                Ok(()) => copied = true,
                // Not one of ours, perhaps: it is written anew.
                Err(e) => rune_core::info!("the cut could not be copied ({e}): encoded instead"),
            }
        }
        self.goes_on(0.)?;
        let cover = c.cover.map(|at| (at, target.with_file_name(format!("{} cover.png", target.file_stem().unwrap_or_default().to_string_lossy()))));
        if !copied || cover.is_some() {
            let gpu = Gpu::new(None)?;
            // Behind the game and the desktop in the card's queue, too.
            unsafe { if let Ok(d) = gpu.device.cast::<IDXGIDevice>() { let _ = d.SetGPUThreadPriority(-4); } }
            let mut c = Compositor::new(&gpu)?;
            let mut frames = Decoders::new(&gpu, true);
            if !copied {
                let edit = p.keep_last(plan.seconds);
                if self.c.format == Format::Gif { self.gif(&gpu, &mut c, &mut frames, &edit, &plan, &part.0)?; }
                else { self.video(&gpu, &mut c, &mut frames, &edit, &plan, &part.0)?; }
            }
            if let Some((at, file)) = cover {
                let (w, h) = p.size();
                frames.begin(None);
                let t = c.draw(p, at + 0.1 / p.fps(), (w, h), &mut frames)?;
                save_png(&file, &Image { width: w, height: h, pixels: t.pixels(&gpu)? })?;
            }
        }
        unsafe { MoveFileExW(PCWSTR(rune_win::wide(&part.0).as_ptr()), PCWSTR(rune_win::wide(&target).as_ptr()), MOVEFILE_REPLACE_EXISTING | MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH)?; }
        self.goes_on(1.).or_else(|e| if let Stop::Cancelled = e { Ok(()) } else { Err(e) })?;
        Ok((target, copied))
    }

    /// Edit seconds between pictures, as a part plays them.
    fn step(p: &Project, at: f64, fps: f64) -> f64 {
        let k = p.part_playing(at).and_then(|i| p.parts.get(i));
        k.map_or(1. / fps, |k| k.speed / fps * if k.reversed { -1. } else { 1. })
    }

    fn video(&mut self, gpu: &Arc<Gpu>, c: &mut Compositor, frames: &mut Decoders, p: &Project, plan: &ExportPlan, file: &Path) -> std::result::Result<(), Stop> {
        let codec = self.c.format.codec().unwrap_or(Codec::H264);
        let fps = plan.fps.0 as f64 / plan.fps.1 as f64;
        let sound = p.sources.iter().any(|s| !s.tracks.is_empty()) || p.items.iter().any(|i| i.is_sound() || i.video().is_some_and(|v| v.has_sound));
        let rate = match plan.cq { Some(cq) => RateMode::Quality { cq, max_kbps: plan.max_kbps }, None => RateMode::Bitrate { kbps: plan.avg_kbps } };
        let config = |software| ExportConfig {
            video: EncoderConfig { codec, width: plan.width, height: plan.height, fps: plan.fps, rate, gop_frames: (fps * 2.).round().max(1.) as u32, b_frames: 2, hdr: false, software, speed: 1 },
            audio: if sound { vec![String::new()] } else { vec![] },
            audio_kbps: plan.audio_kbps,
            title: self.about.title.clone(),
            game: self.about.game.clone(),
        };
        let mut out = FileExport::new(gpu, file, &config(false)).or_else(|e| {
            rune_core::info!("export: no hardware encoder for {codec:?} ({e})");
            FileExport::new(gpu, file, &config(true))
        }).map_err(|e| match of(&e) { Failed::Other(_) => Stop::Failed(Failed::Encoder), f => Stop::Failed(f) })?;
        *self.s.encoder.lock().unwrap_or_else(|e| e.into_inner()) = out.encoder();

        let pool = TexturePool::new(gpu, plan.width, plan.height, DXGI_FORMAT_NV12, 12);
        let mut convert = Converter::new(gpu, plan.width, plan.height, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb, plan.width, plan.height, DXGI_FORMAT_NV12, Colour::Video)?;
        let picture = Target::new(gpu, plan.width, plan.height, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
        let mut mixer = sound.then(|| sound::mixer(Arc::new(p.clone())));
        let length = p.output();
        let count = ((length * fps).round() as i64).max(1);
        let mut block = vec![];
        for n in 0..count {
            let at = n as f64 / fps;
            self.goes_on(n as f64 / count as f64)?;
            // The sound goes a little ahead of the picture: the file's index stays close together.
            if let Some(m) = &mut mixer {
                while !m.at_end() && m.position() as f64 / 48_000. < at + 0.25 { m.next(&mut block); out.push_audio(0, &block)?; }
            }
            frames.begin(None);
            frames.step = Self::step(p, at, fps);
            c.draw_on(&picture, p, (at + 0.1 / fps.max(p.fps())).min(length), frames)?;
            let to = loop {
                if let Some(t) = pool.get()? { break t; }
                self.goes_on(n as f64 / count as f64)?;
                std::thread::sleep(std::time::Duration::from_millis(2)); // the encoder still holds them all
            };
            convert.convert(&picture.texture, None, &to)?;
            out.push_video(to, (n as i128 * SECOND as i128 * plan.fps.1 as i128 / plan.fps.0 as i128) as Ticks)?;
        }
        if let Some(m) = &mut mixer { while !m.at_end() { m.next(&mut block); out.push_audio(0, &block)?; } }
        out.finish()?;
        Ok(())
    }

    fn gif(&mut self, gpu: &Arc<Gpu>, c: &mut Compositor, frames: &mut Decoders, p: &Project, plan: &ExportPlan, file: &Path) -> std::result::Result<(), Stop> {
        let fps = plan.fps.0 as f64 / plan.fps.1 as f64;
        let picture = Target::new(gpu, plan.width, plan.height, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
        let mut out = Gif::new(std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(file)?), plan.width as u16, plan.height as u16)?;
        let count = ((p.output() * fps).round() as i64).max(1);
        for n in 0..count {
            let at = n as f64 / fps;
            self.goes_on(n as f64 / count as f64)?;
            frames.begin(None);
            frames.step = Self::step(p, at, fps);
            c.draw_on(&picture, p, at + 0.1 / fps.max(p.fps()), frames)?;
            out.push(&picture.pixels(gpu)?, 1. / fps)?;
        }
        out.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::edit::{Source, What, Item, Effect, EffectKind};

    fn done(e: &Export) -> Outcome { loop { if let Some(o) = e.outcome() { return o; } std::thread::sleep(std::time::Duration::from_millis(5)); } }
    fn out() -> PathBuf { let d = std::env::var_os("RUNE_TEST_OUT").map_or_else(std::env::temp_dir, PathBuf::from).join("export"); std::fs::create_dir_all(&d).unwrap(); d }

    #[test]
    fn a_gif_of_a_picture_and_a_cancelled_one() {
        if crate::decode::tests::gpu().is_none() { return; }
        let picture = rune_core::paths::asset("brand/youtube.png").to_string_lossy().into_owned();
        let p = Project::new(vec![Source { file: picture, seconds: 2., width: 320, height: 240, fps: 30., still: true, ..Source::default() }]).with(Item::new(0., 2., What::Effect(Effect { kind: EffectKind::ZoomPunch, strength: 1., speed: 1. })));
        let c = ExportChoice { name: "a: b?".into(), folder: out(), format: Format::Gif, fps: 10, replace: true, cover: Some(1.), ..ExportChoice::default() };
        let e = Export::start(Arc::new(p.clone()), c.clone(), About::default(), Arc::new(|| ()));
        let Outcome::Done { file, copied: false } = done(&e) else { panic!("{:?}", e.outcome()) };
        assert_eq!((file.file_name().unwrap().to_str().unwrap(), e.progress()), ("a  b.gif", 1.));
        assert_eq!(rune_core::edit::gif::delays(&std::fs::read(&file).unwrap()).len(), 20);
        assert!(file.with_file_name("a  b cover.png").exists());
        let e = Export::start(Arc::new(p), ExportChoice { name: "gone".into(), ..c }, About::default(), Arc::new(|| ()));
        e.cancel();
        assert_eq!(done(&e), Outcome::Cancelled);
        assert!(!out().join("gone.gif").exists() && !out().join("gone.gif.part").exists());
    }
    #[test]
    fn a_plain_cut_is_copied() {
        let Ok(file) = std::env::var("RUNE_TEST_CLIP") else { return };
        let p = Project::new(vec![Source { file, seconds: 6., width: 640, height: 360, fps: 60., ..Source::default() }]).trim_at(1.5, true).unwrap().trim_at(2., false).unwrap();
        let c = ExportChoice { name: "cut".into(), folder: out(), replace: true, ..ExportChoice::default() };
        let e = Export::start(Arc::new(p), c, About { codec: Some(Codec::H264), ..About::default() }, Arc::new(|| ()));
        let Outcome::Done { file, copied: true } = done(&e) else { panic!("{:?}", e.outcome()) };
        let d = rune_core::mp4::Demuxer::open(std::fs::File::open(file).unwrap()).unwrap();
        assert!((d.duration() - 2 * SECOND).abs() < SECOND / 20, "{}", d.duration());
        let e = Export::start(Arc::new(Project::new(vec![Source::default()])), ExportChoice { name: "x".into(), folder: "Z:\\proc\\no".into(), ..ExportChoice::default() }, About::default(), Arc::new(|| ()));
        assert!(matches!(done(&e), Outcome::Failed(_)));
    }
}
