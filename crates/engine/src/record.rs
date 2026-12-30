//! A full recording: the session's packets into one file, on a thread that wakes about once a second. The file plays up to
//! its last second whatever happens to Rune.
use rune_core::mp4::{FileMeta, Muxer};
use rune_core::packet::{Packet, SECOND, Ticks, TrackInfo};
use rune_win::now;
use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// A finished recording, or what went wrong with it (the file up to there plays).
#[derive(Debug)]
pub struct Done { pub path: PathBuf, pub seconds: f64, pub bytes: u64, pub marks: Vec<Ticks>, pub error: Option<io::Error> }

#[derive(Default)]
struct Queue { packets: Vec<Packet>, bytes: usize, pause: Option<Ticks>, resume: Option<Ticks>, stop: Option<Ticks>, marks: Vec<Ticks>, waiting: bool }
/// `length`: milliseconds written.
struct Shared { queue: Mutex<Queue>, more: Condvar, bytes: AtomicU64, length: AtomicU64 }

pub struct Recorder { shared: Arc<Shared>, pub path: PathBuf }
impl Drop for Recorder { fn drop(&mut self) { self.stop(); } }
/// Woken for this many packets or bytes; stopped when so much waits that the disk must be stuck.
const MANY: usize = 300;
const LOTS: usize = 2 << 20;
const STUCK: usize = 256 << 20;

impl Recorder {
    /// The file begins with the next key picture: ask the encoder for one.
    pub fn start(path: PathBuf, tracks: Vec<TrackInfo>, meta: FileMeta, done: impl FnOnce(Done) + Send + 'static) -> io::Result<Recorder> {
        if let Some(dir) = path.parent() { std::fs::create_dir_all(dir)?; }
        let file = std::fs::OpenOptions::new().write(true).read(true).create_new(true).open(&path)?;
        let sound = tracks.len() > 1;
        let muxer = Muxer::new(file, tracks, meta)?;
        let shared = Arc::new(Shared { queue: Mutex::default(), more: Condvar::new(), bytes: AtomicU64::new(0), length: AtomicU64::new(0) });
        let (s, p) = (shared.clone(), path.clone());
        std::thread::Builder::new().name("Recording".into()).stack_size(256 << 10).spawn(move || done(run(&s, muxer, p, sound)))?;
        Ok(Recorder { shared, path })
    }
    fn change(&self, f: impl FnOnce(&mut Queue)) { f(&mut self.shared.queue.lock().unwrap_or_else(|e| e.into_inner())); self.shared.more.notify_one(); }
    pub fn push(&self, p: &Packet) {
        let mut q = self.shared.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.bytes > STUCK { return; }
        q.bytes += p.data.len();
        q.packets.push(p.clone());
        if q.waiting && (q.packets.len() >= MANY || q.bytes >= LOTS || q.stop.is_some()) { self.shared.more.notify_one(); }
    }
    pub fn pause(&self) { self.change(|q| { q.pause = Some(now()); q.resume = None; }); }
    /// Goes on with the next key picture: ask for one.
    pub fn resume(&self) { self.change(|q| q.resume = Some(now())); }
    pub fn mark(&self) { let t = now(); self.change(|q| q.marks.push(t)); }
    /// What was shown until now is still written; `done` tells when.
    pub fn stop(&self) { self.change(|q| { q.stop.get_or_insert(now()); }); }
    pub fn bytes(&self) -> u64 { self.shared.bytes.load(Relaxed) }
    pub fn seconds(&self) -> f64 { self.shared.length.load(Relaxed) as f64 / 1000.0 }
}

fn run(s: &Shared, muxer: Muxer<File>, path: PathBuf, sound: bool) -> Done {
    unsafe { let _ = windows::Win32::System::Threading::SetThreadPriority(windows::Win32::System::Threading::GetCurrentThread(), windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL); }
    let mut w = Writer { muxer, state: State::Run, offset: 0, end: 0, floor: Ticks::MIN, first: None };
    let mut marks: Vec<Ticks> = vec![];
    // How far the picture and the sound have come.
    let mut seen = [Ticks::MIN; 2];
    let error = loop {
        let mut q = s.queue.lock().unwrap_or_else(|e| e.into_inner());
        if q.packets.len() < MANY && q.bytes < LOTS && q.stop.is_none() {
            q.waiting = true;
            q = s.more.wait_timeout(q, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
            q.waiting = false;
        }
        let packets = std::mem::take(&mut q.packets);
        let (pause, resume, stop) = (q.pause.take(), q.resume.take(), q.stop);
        let new_marks = std::mem::take(&mut q.marks);
        let stuck = q.bytes > STUCK;
        q.bytes = 0;
        drop(q);
        for p in &packets { let s = &mut seen[(p.track > 0) as usize]; *s = (*s).max(p.dts + p.duration); }
        if let Some(at) = pause { w.pause(at); }
        // Before the packets: the key picture it asked for may be among them already.
        if let Some(from) = resume { w.resume(from); }
        let failed = packets.iter().try_for_each(|p| if stop.is_some_and(|t| w.after(p, t)) { Ok(()) } else { w.packet(p) }).err();
        marks.extend(new_marks.iter().filter_map(|&m| w.place(m)));
        s.bytes.store(w.muxer.bytes(), Relaxed);
        s.length.store((w.muxer.seconds() * 1000.0) as u64, Relaxed);
        if stuck { break Some(io::Error::new(io::ErrorKind::TimedOut, "the disk could not keep up")); }
        if let Some(e) = failed { break Some(e); }
        if let Some(t) = stop {
            // The picture and the sound of its last moment are still on their way.
            if seen[0] >= t && (!sound || seen[1] >= t) || now() - t > SECOND * 3 / 2 { break None; }
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let (seconds, bytes) = (w.muxer.seconds(), w.muxer.bytes());
    let zero = w.first.unwrap_or(0);
    let marks: Vec<Ticks> = marks.into_iter().map(|m| (m - zero).max(0)).collect();
    if error.is_some() { return Done { path, seconds, bytes, marks, error }; }
    w.muxer.set_marks(marks.clone());
    crate::perf::background_thread();
    match w.muxer.finish() {
        Ok(f) => { let bytes = f.metadata().map_or(bytes, |m| m.len()); Done { path, seconds, bytes, marks, error: None } }
        Err(e) => Done { path, seconds, bytes, marks, error: Some(e) },
    }
}

enum State { Run, Paused(Ticks), Resuming { at: Ticks, from: Ticks, held: Vec<Packet> } }
/// Leaves the pauses out: after one everything moves back to where the last picture ended.
struct Writer { muxer: Muxer<File>, state: State, offset: Ticks, end: Ticks, floor: Ticks, first: Option<Ticks> }
impl Writer {
    fn write(&mut self, p: &Packet) -> io::Result<()> {
        if p.pts + p.duration <= self.floor { return Ok(()); }
        if p.track == 0 && (p.key || self.first.is_some()) { self.first.get_or_insert(p.pts); self.end = self.end.max(p.pts + p.duration); }
        if self.offset == 0 { return self.muxer.write(p); }
        self.muxer.write(&Packet { pts: p.pts - self.offset, dts: p.dts - self.offset, ..p.clone() })
    }
    /// Whether a packet belongs to what comes after `t`. Pictures are cut only where nothing before the cut needs one behind it: a
    /// picture that B pictures from before `t` build on comes along with them, so the file may end a picture or two later.
    fn after(&self, p: &Packet, t: Ticks) -> bool {
        // Lengths are rounded: a picture's end is not always to the tick where the next one starts.
        if p.track == 0 { p.pts >= self.end && (self.end + p.duration / 4 >= t || p.dts >= t) } else { p.pts >= t }
    }
    fn packet(&mut self, p: &Packet) -> io::Result<()> {
        if let State::Paused(at) | State::Resuming { at, .. } = self.state && !self.after(p, at) { return self.write(p); }
        match &mut self.state {
            State::Run => self.write(p),
            State::Paused(_) => Ok(()),
            State::Resuming { from, held, .. } => {
                if p.track != 0 { held.push(p.clone()); return Ok(()); }
                if !p.key || p.pts < *from { return Ok(()); }
                let held = std::mem::take(held);
                self.state = State::Run;
                self.offset += (p.pts - self.end).max(0);
                self.floor = p.pts;
                self.write(p)?;
                held.iter().try_for_each(|h| self.write(h))
            }
        }
    }
    fn pause(&mut self, at: Ticks) { if matches!(self.state, State::Run) { self.state = State::Paused(at); } }
    fn resume(&mut self, from: Ticks) { if let State::Paused(at) = self.state { self.state = State::Resuming { at, from, held: vec![] }; } }
    /// A moment on the file's own time; None: in a pause.
    fn place(&self, t: Ticks) -> Option<Ticks> { matches!(self.state, State::Run).then_some(t - self.offset) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::mp4::Demuxer;
    use rune_core::packet::{Codec, TrackKind};
    use std::sync::mpsc;
    /// Sixty pictures a second (a key one every ten) and sound around them.
    fn packets(from: Ticks, ticks: Ticks) -> Vec<Packet> {
        let mut v = vec![];
        for i in 0..ticks * 60 / SECOND {
            let t = from + i * SECOND / 60;
            v.push(Packet { track: 0, pts: t, dts: t, duration: SECOND / 60, key: i % 10 == 0, data: vec![0, 0, 0, 2, 0x65, 0x88].into() });
            v.push(Packet { track: 1, pts: t, dts: t, duration: SECOND / 60, key: true, data: vec![0x21, 0x10, 4].into() });
        }
        v
    }
    #[test]
    fn a_pause_leaves_no_hole() {
        let dir = std::env::temp_dir().join(format!("rune-record-{}", std::process::id()));
        let path = dir.join("r.mp4");
        let config = rune_core::bits::aac_config(48_000, 2);
        let track = |codec, kind, config| TrackInfo { codec, name: "x".into(), kind, bitrate: 1000, config };
        let tracks = vec![track(Codec::H264, TrackKind::Video { width: 64, height: 64, fps: (60, 1), hdr: false }, vec![1, 100, 0, 10, 255, 225, 0, 4, 0x67, 100, 0, 10, 1, 0, 2, 0x68, 0xEE]),
            track(Codec::Aac, TrackKind::Audio { rate: 48_000, channels: 2 }, config)];
        let (tx, rx) = mpsc::channel();
        let r = Recorder::start(path.clone(), tracks, FileMeta::default(), move |d| { let _ = tx.send(d); }).unwrap();
        let t = now();
        for p in packets(t - 2 * SECOND, 2 * SECOND) { r.push(&p); }
        r.pause();
        std::thread::sleep(Duration::from_millis(300));
        for p in packets(now(), SECOND / 5) { r.push(&p); } // in the pause
        std::thread::sleep(Duration::from_millis(300));
        r.resume();
        std::thread::sleep(Duration::from_millis(50));
        for p in packets(now() - SECOND / 100, SECOND) { r.push(&p); }
        std::thread::sleep(Duration::from_millis(1100));
        r.stop();
        for p in packets(now(), SECOND / 10) { r.push(&p); }
        let done = rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(done.error.is_none(), "{:?}", done.error);
        let d = Demuxer::open(File::open(&path).unwrap()).unwrap();
        let length = d.duration() as f64 / SECOND as f64;
        assert!((2.6..3.05).contains(&length), "{length}");
        let n = d.samples(0).len();
        for i in 1..n { let step = d.pts(0, i) - d.pts(0, i - 1); assert!(step < SECOND / 25, "{i} {step}"); }
        drop(d);
        let _ = std::fs::remove_dir_all(dir);
    }
    /// The same pictures as an encoder with two B pictures gives them: 0, 3, 1, 2, 6, 4, 5..., a key one every ten.
    fn reordered(from: Ticks, count: i64) -> Vec<Packet> {
        let at = |i: i64| from + i * SECOND / 60;
        let mut order = vec![];
        for g in 0..count / 10 { order.extend([0, 3, 1, 2, 6, 4, 5, 9, 7, 8].map(|i| g * 10 + i)); }
        order.iter().enumerate().map(|(n, &i)| Packet { track: 0, pts: at(i), dts: at(n as i64 - 2), duration: SECOND / 60, key: i % 10 == 0, data: vec![0, 0, 0, 2, 0x65, 0x88].into() }).collect()
    }
    #[test]
    fn a_cut_leaves_no_b_picture_without_its_references() {
        // Everywhere a pause and an end can fall.
        let track = TrackInfo { codec: Codec::H264, name: "x".into(), kind: TrackKind::Video { width: 64, height: 64, fps: (60, 1), hdr: false }, bitrate: 1000, config: vec![1, 100, 0, 10, 255, 225, 0, 4, 0x67, 100, 0, 10, 1, 0, 2, 0x68, 0xEE] };
        let path = std::env::temp_dir().join(format!("rune-cut-{}.mp4", std::process::id()));
        for half in 45..70i64 {
            let t = 7 * SECOND + half * SECOND / 120;
            let file = std::fs::OpenOptions::new().write(true).read(true).create(true).truncate(true).open(&path).unwrap();
            let mut w = Writer { muxer: Muxer::new(file, vec![track.clone()], FileMeta::default()).unwrap(), state: State::Run, offset: 0, end: 0, floor: Ticks::MIN, first: None };
            w.pause(t);
            for p in reordered(7 * SECOND, 100) { w.packet(&p).unwrap(); }
            // Half pictures: all up to there, and two whole ones more at most.
            let first = ((w.end - 7 * SECOND) as f64 * 120.0 / SECOND as f64).round() as i64;
            assert!((half..=half + 5).contains(&first), "{half} {first}");
            w.resume(20 * SECOND);
            let stop = 20 * SECOND + half * SECOND / 120;
            for p in reordered(20 * SECOND, 100) { if !w.after(&p, stop) { w.packet(&p).unwrap(); } }
            w.muxer.finish().unwrap();
            let d = Demuxer::open(File::open(&path).unwrap()).unwrap();
            let mut shown: Vec<_> = (0..d.samples(0).len()).map(|i| d.pts(0, i)).collect();
            shown.sort_unstable();
            assert!(shown.len() as i64 >= half && shown.windows(2).all(|w| (w[1] - w[0] - SECOND / 60).abs() < SECOND / 2000), "{half}: {shown:?}");
        }
        std::fs::remove_file(path).unwrap();
    }
}
