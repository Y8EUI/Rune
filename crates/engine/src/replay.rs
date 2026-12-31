//! Where the encoded packets go: into the replay's ring, which keeps the last minutes, and to a recording under way. And
//! the saves: the ring's end written to a file as it is, on a thread behind the game.
use crate::record::Recorder;
use rune_core::mp4::{FileMeta, Muxer};
use rune_core::packet::{Packet, SECOND, Ticks, TrackInfo};
use rune_core::ring::Ring;
use rune_win::now;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Threading::*;

/// The picture's and the full mix's own places: the camera's file has its picture and the mix.
const MIX: u16 = 1;

#[derive(Default)]
struct Ways {
    ring: Option<Arc<Ring>>, camera_ring: Option<Arc<Ring>>, record: Option<Arc<Recorder>>, camera_record: Option<Arc<Recorder>>,
    video: Option<TrackInfo>, camera: Option<TrackInfo>, sound: Vec<TrackInfo>,
    /// Other screens' own ways: they get the same sound.
    others: Vec<Weak<Router>>,
    /// How far the picture and the sound have come without a hole.
    seen: (Ticks, Ticks),
}
#[derive(Default)]
pub struct Router { ways: Mutex<Ways>, came: Condvar }

/// What a save makes.
pub struct Job {
    pub path: PathBuf,
    /// The last so many seconds before `until`.
    pub last: u32,
    pub until: Ticks,
    pub meta: FileMeta,
    /// Marked moments on the engine's clock.
    pub marks: Vec<Ticks>,
    pub camera: Option<PathBuf>,
    /// The replay starts empty after it.
    pub fresh: bool,
}
#[derive(Debug)]
pub struct Saved { pub path: PathBuf, pub seconds: f64, pub bytes: u64, pub marks: Vec<Ticks> }

impl Router {
    fn ways(&self) -> MutexGuard<'_, Ways> { self.ways.lock().unwrap_or_else(|e| e.into_inner()) }

    pub fn sound_tracks(&self, t: Vec<TrackInfo>) { self.ways().sound = t; }
    /// The replay on or off; `video` until the encoder says more.
    pub fn replay(&self, ring: Option<Ring>, camera: Option<Ring>) {
        let mut w = self.ways();
        let old = (std::mem::replace(&mut w.ring, ring.map(Arc::new)), std::mem::replace(&mut w.camera_ring, camera.map(Arc::new)));
        if let (Some(r), Some(v)) = (&w.ring, &w.video) { r.set_track(0, v.clone()); }
        if let (Some(r), Some(v)) = (&w.camera_ring, &w.camera) { r.set_track(0, v.clone()); }
        // Closing a ring waits for its thread.
        drop(w);
        drop(old);
    }
    pub fn ring(&self) -> Option<Arc<Ring>> { self.ways().ring.clone() }
    pub fn recorder(&self) -> Option<Arc<Recorder>> { self.ways().record.clone() }
    pub fn each_recorder(&self, f: impl Fn(&Recorder)) { let w = self.ways(); for r in [&w.record, &w.camera_record].into_iter().flatten() { f(r); } }
    pub fn sound_track_list(&self) -> Vec<TrackInfo> { self.ways().sound.clone() }
    pub fn set_recorders(&self, main: Option<Arc<Recorder>>, camera: Option<Arc<Recorder>>) { let mut w = self.ways(); (w.record, w.camera_record) = (main, camera); }
    /// The tracks of a new recording, once the encoder gave its first picture; and the camera's own file's.
    pub fn tracks(&self) -> Option<(Vec<TrackInfo>, Option<Vec<TrackInfo>>)> {
        let w = self.ways();
        let all = |v: &TrackInfo, sound: &[TrackInfo]| std::iter::once(v.clone()).chain(sound.iter().cloned()).collect::<Vec<_>>();
        Some((all(w.video.as_ref()?, &w.sound), w.camera.as_ref().map(|c| all(c, &w.sound[..w.sound.len().min(1)]))))
    }
    /// The end of the newest picture that came, with all before it.
    pub fn newest(&self) -> Ticks { self.ways().seen.0 }

    /// The way of an encoder's packets.
    pub fn video(self: &Arc<Self>, track: crate::video::Track, camera: bool) -> Box<dyn FnMut(Packet) + Send> {
        let r = self.clone();
        let mut known = false;
        Box::new(move |mut p| {
            p.track = 0;
            let mut w = r.ways();
            if !std::mem::replace(&mut known, true) {
                let mut info = track();
                info.name = if camera { "Camera" } else { "Video" }.into();
                if let Some(ring) = if camera { &w.camera_ring } else { &w.ring } { ring.set_track(0, info.clone()); }
                *if camera { &mut w.camera } else { &mut w.video } = Some(info);
            }
            let (ring, record) = if camera { (&w.camera_ring, &w.camera_record) } else { (&w.ring, &w.record) };
            if let Some(ring) = ring { ring.push(&p); }
            if let Some(record) = record { record.push(&p); }
            // By its decode time: a picture may come before the B pictures shown before it, and what is shown up to its decode time is there.
            if !camera { w.seen.0 = p.dts + p.duration; drop(w); r.came.notify_all(); }
        })
    }
    pub fn sound(self: &Arc<Self>) -> Box<dyn FnMut(Packet) + Send> {
        let r = self.clone();
        Box::new(move |p| {
            r.heard(&p);
            let others = { let mut w = r.ways(); if w.others.is_empty() { return; } w.others.retain(|o| o.strong_count() > 0); w.others.clone() };
            for o in others.iter().filter_map(Weak::upgrade) { o.heard(&p); }
        })
    }
    fn heard(&self, p: &Packet) {
        let mut w = self.ways();
        if let Some(ring) = &w.ring { ring.push(p); }
        if let Some(record) = &w.record { record.push(p); }
        if p.track == MIX {
            if let Some(ring) = &w.camera_ring { ring.push(p); }
            if let Some(record) = &w.camera_record { record.push(p); }
            w.seen.1 = p.pts + p.duration;
        }
    }
    /// Another screen's way gets the sound that comes here from now on.
    pub fn share_sound(&self, with: &Arc<Router>) { let mut w = self.ways(); with.sound_tracks(w.sound.clone()); w.others.push(Arc::downgrade(with)); }

    /// Waits until everything up to `t` came out of the encoders: the picture has a few frames in them, the sound a tenth of
    /// a second.
    fn wait_for(&self, t: Ticks) {
        let mut w = self.ways();
        let start = now();
        while (w.seen.0 < t || !w.sound.is_empty() && w.seen.1 < t) && now() - start < 2 * SECOND {
            w = self.came.wait_timeout(w, Duration::from_millis(50)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
    /// Writes a clip on a thread of its own; `done` runs there.
    pub fn save(self: &Arc<Self>, job: Job, done: impl FnOnce(io::Result<Saved>) + Send + 'static) -> io::Result<()> {
        let r = self.clone();
        std::thread::Builder::new().name("Save".into()).stack_size(512 << 10).spawn(move || done(r.write(job)))?;
        Ok(())
    }
    fn write(&self, job: Job) -> io::Result<Saved> {
        unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST); }
        self.wait_for(job.until);
        let (ring, camera_ring) = { let w = self.ways(); (w.ring.clone(), w.camera_ring.clone()) };
        let ring = ring.ok_or_else(|| io::Error::other("the replay stopped"))?;
        let last = job.last as Ticks * SECOND;
        let snapshot = ring.snapshot(last + SECOND / 2).ok_or_else(|| io::Error::other("the replay is empty"))?;
        let camera = job.camera.as_ref().and_then(|_| camera_ring.as_ref()?.snapshot(last + SECOND / 2));
        if job.fresh { ring.clear(); if let Some(c) = &camera_ring { c.clear(); } }
        // It begins with a key picture up to a second before: that much is in the file but not shown.
        let (start, end) = (snapshot.start().max(job.until - last), (snapshot.start() + snapshot.length()).min(job.until));
        let length = end - start;
        if length <= 0 { return Err(io::Error::other("the replay is empty")); }
        let marks: Vec<Ticks> = job.marks.iter().map(|m| m - start).filter(|m| (0..=length).contains(m)).collect();
        let meta = FileMeta { marks: marks.clone(), ..job.meta.clone() };
        let bytes = whole(&job.path, ring.tracks(), meta, Some((start, end)), |m| snapshot.read(&mut |p| m.write(&p)))?;
        if let (Some(c), Some(path), Some(r)) = (camera, &job.camera, camera_ring) {
            // The same moments as the clip's, so the two lie on each other in the editor.
            let show = (start.max(c.start()), end);
            if let Err(e) = whole(path, r.tracks(), FileMeta { marks: marks.clone(), ..job.meta }, Some(show), |m| c.read(&mut |p| m.write(&p))) { rune_core::warn!("camera clip not saved: {e}"); }
        }
        Ok(Saved { path: job.path, seconds: length as f64 / SECOND as f64, bytes, marks })
    }
}

/// Writes a file beside its place and moves it there whole; its size.
pub fn whole(path: &Path, tracks: Vec<TrackInfo>, meta: FileMeta, show: Option<(Ticks, Ticks)>, fill: impl FnOnce(&mut Muxer<std::fs::File>) -> io::Result<()>) -> io::Result<u64> {
    if let Some(d) = path.parent() { std::fs::create_dir_all(d)?; }
    let part = rune_core::names::part(path);
    let run = || {
        let file = std::fs::File::create(&part)?;
        behind_others(&file);
        let mut m = Muxer::new_plain(file, tracks, meta)?;
        if let Some((from, until)) = show { m.show(from, until); }
        fill(&mut m)?;
        let file = m.finish()?;
        let size = file.metadata()?.len();
        drop(file);
        std::fs::rename(&part, path)?;
        Ok(size)
    };
    run().inspect_err(|_| { let _ = std::fs::remove_file(&part); })
}
/// A game reading its own files goes first.
fn behind_others(f: &std::fs::File) {
    use std::os::windows::io::AsRawHandle;
    let hint = FILE_IO_PRIORITY_HINT_INFO { PriorityHint: IoPriorityHintLow };
    unsafe { let _ = SetFileInformationByHandle(HANDLE(f.as_raw_handle() as _), FileIoPriorityHintInfo, &hint as *const _ as _, size_of_val(&hint) as u32); }
}
