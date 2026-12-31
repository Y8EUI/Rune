//! What a Rune that stopped without closing its replay (a crash, a power cut) leaves on the drive becomes a clip at the
//! next start. Beside the replay's file lie its index and a note with its key, which only this Windows account can open;
//! both go with the replay when Rune ends as it should.
use crate::replay::{Saved, whole};
use crate::store::{self, WinStore};
use rune_core::mp4::FileMeta;
use rune_core::names;
use rune_core::packet::{SECOND, Ticks, TrackInfo};
use rune_core::ring::Ring;
use rune_core::{info, warn};
use serde::{Deserialize, Serialize};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// The note is written again when it says something new, or a game went on for so long.
const AGAIN: i64 = 60;

/// What a recovery needs besides the packets.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    secret: [u8; 32],
    tracks: Vec<TrackInfo>,
    /// The replay's chosen length.
    seconds: u32,
    /// The folder of the last game (or chosen app), and when it was seen, in seconds since 1970.
    game: String,
    /// The folder of the screen it was on, when each has one.
    #[serde(default)]
    screen: String,
    seen: i64,
}
fn unix(t: SystemTime) -> i64 { t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

/// The note of a replay that runs.
pub struct Notes { file: PathBuf, state: Mutex<State> }
#[derive(Default)]
struct State { written: Option<Note>, closed: bool }
impl Notes {
    pub fn new(ring: &Path) -> Notes { Notes { file: ring.with_extension("note"), state: Default::default() } }
    /// `name`: the folder of what is recorded now. The work, if there is any, is for a thread that may wait for the drive.
    pub fn now(&self, ring: &Ring, seconds: u32, name: &str, screen: &str) -> Option<Note> {
        let tracks = ring.tracks();
        // The picture's track is not known before the first picture.
        if tracks.first().is_none_or(|t| t.config.is_empty()) { return None; }
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let old = s.written.as_ref();
        let (game, seen) = if name != names::DESKTOP { (name.to_string(), unix(SystemTime::now())) } else { old.map_or((String::new(), 0), |n| (n.game.clone(), n.seen)) };
        let new = Note { secret: ring.secret(), tracks, seconds, game, screen: screen.into(), seen };
        if s.closed || old.is_some_and(|o| new.seen - o.seen < AGAIN && *o == Note { seen: o.seen, ..new.clone() }) { None } else { Some(new) }
    }
    pub fn write(&self, note: Note) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.closed { return; }
        let run = || -> io::Result<()> {
            let bytes = rune_win::hash::seal(&serde_json::to_vec(&note)?).map_err(io::Error::other)?;
            let new = self.file.with_extension("new");
            let mut f = std::fs::File::create(&new)?;
            f.write_all(&bytes)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(&new, &self.file)
        };
        if let Err(e) = run() { warn!("replay: no note for a crash: {e}"); }
        // Not tried again before something changes.
        s.written = Some(note);
    }
    /// The replay ends as it should: without the key nobody reads what is still on the drive.
    pub fn close(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.closed = true;
        for e in ["note", "new"] { let _ = std::fs::remove_file(self.file.with_extension(e)); }
    }
}

/// The files of a replay the last run left; they go when this does.
pub struct Left { ring: PathBuf, stopped: SystemTime }
impl Drop for Left {
    fn drop(&mut self) {
        for e in store::PARTS { let _ = std::fs::remove_file(self.ring.with_extension(e)); }
        // Rune's own folder, when nothing else is in it.
        if let Some(d) = self.ring.parent() { let _ = std::fs::remove_dir(d); }
    }
}
/// Before the first replay of a run: puts what the last one left aside. What an earlier start had put aside and did not
/// finish goes, so a replay that cannot be read never stops two starts.
pub fn take(chosen: Option<&str>, clips: &Path) -> Vec<Left> { store::places(chosen, clips).iter().flat_map(|(folder, _)| take_in(folder)).collect() }
fn take_in(folder: &Path) -> Vec<Left> {
    let mut found = vec![];
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()) {
        let Some((name, pid, ext)) = store::ours(&f) else { continue };
        if name == "left" { let _ = std::fs::remove_file(&f); }
        else if name == "replay" && ext == "ring" && ["map", "note"].iter().all(|e| f.with_extension(e).is_file()) && rune_core::library::unused(&f) { found.push((f.clone(), pid.to_string())); }
    }
    found.into_iter().filter_map(|(f, pid)| {
        let stopped = ["map", "note"].iter().filter_map(|e| std::fs::metadata(f.with_extension(e)).ok()?.modified().ok()).max()?;
        let ring = f.with_file_name(format!("left-{pid}.ring"));
        let left = Left { ring, stopped };
        for e in store::PARTS { if let Err(e) = std::fs::rename(f.with_extension(e), left.ring.with_extension(e)) && e.kind() != io::ErrorKind::NotFound { warn!("the last replay cannot be taken: {e}"); return None; } }
        Some(left)
    }).collect()
}

impl Left {
    /// A clip of what the replay held, in the game's folder. None when it is not worth one: nobody played (`any`: it was
    /// Rune's own crash, so whatever was recorded counts), or nothing whole is there.
    pub fn save(self, clips: &Path, per_app: bool, any: bool) -> Option<(Saved, String)> {
        match self.write(clips, per_app, any) {
            Ok(Some(s)) => { info!("the last replay saved: {} ({:.1} s)", s.0.path.display(), s.0.seconds); Some(s) }
            Ok(None) => { info!("a replay was left; no game was played, nothing kept"); None }
            Err(e) => { warn!("the last replay cannot be saved: {e}"); None }
        }
    }
    fn write(&self, clips: &Path, per_app: bool, any: bool) -> io::Result<Option<(Saved, String)>> {
        let note: Note = serde_json::from_slice(&rune_win::hash::unseal(&std::fs::read(self.ring.with_extension("note"))?).map_err(io::Error::other)?)?;
        let played = !note.game.is_empty() && note.seen >= unix(self.stopped) - note.seconds as i64 - 2 * AGAIN;
        if !played && !any { return Ok(None); }
        let name = if played { note.game } else { names::DESKTOP.to_string() };
        let last = note.seconds as Ticks * SECOND;
        let index = std::fs::read(self.ring.with_extension("map"))?;
        let ring = Ring::left(Box::new(WinStore::left(&self.ring)?), &index, &note.secret, note.tracks, last + SECOND)?;
        let snapshot = ring.snapshot(last + SECOND / 2).ok_or(io::ErrorKind::NotFound)?;
        let end = snapshot.start() + snapshot.length();
        let start = snapshot.start().max(end - last);
        if end - start < SECOND { return Err(io::Error::other("it is too short")); }
        if crate::perf::free_bytes(clips).is_some_and(|f| f < snapshot.bytes() + (64 << 20)) { return Err(io::ErrorKind::StorageFull.into()); }
        let path = names::free(&names::clip_file(&clips.join(&note.screen), &name, rune_win::local(unix(self.stopped) * 1000), per_app, "mp4"), None);
        let meta = FileMeta { title: path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), game: name.clone(), created_unix: unix(self.stopped), marks: vec![] };
        let bytes = whole(&path, ring.tracks(), meta, Some((start, end)), |m| snapshot.read(&mut |p| m.write(&p)))?;
        // Lists sort by it: it belongs where it was played.
        if let Ok(f) = std::fs::File::options().write(true).open(&path) { let _ = f.set_modified(self.stopped); }
        Ok(Some((Saved { path, seconds: (end - start) as f64 / SECOND as f64, bytes, marks: vec![] }, name)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::packet::Packet;
    use rune_media::EncoderConfig;
    use std::time::Duration;

    /// A replay as a crash leaves it: nothing of it closed.
    fn crash(dir: &Path, pid: u32, game: &str, seconds: i64) {
        let ring = dir.join(format!("replay-{pid}.ring"));
        let store = WinStore::new(&ring, 16 << 20, true, true).unwrap();
        let notes = store.notes().unwrap();
        let config = EncoderConfig { width: 640, height: 360, fps: (30, 1), ..Default::default() };
        let r = Ring::new(Box::new(store), 5 * SECOND, vec![crate::fake::Video::track(&config)]).unwrap();
        for i in 0..seconds * 30 {
            let at = i * SECOND / 30;
            let mut data = 39_996u32.to_be_bytes().to_vec();
            data.push(if i % 30 == 0 { 0x65 } else { 0x41 });
            data.resize(40_000, (i % 251) as u8);
            r.push(&Packet { track: 0, pts: at, dts: at, duration: SECOND / 30, key: i % 30 == 0, data: data.into() });
            // As slow as the drive is: what waits for it is lost in a crash.
            while r.waiting() > 0 { std::thread::sleep(Duration::from_millis(5)); }
        }
        let note = notes.now(&r, 5, game, "").unwrap();
        notes.write(note);
        assert!(notes.now(&r, 5, game, "").is_none() && notes.now(&r, 5, names::DESKTOP, "").is_none(), "nothing new");
        assert!(take_in(dir).is_empty(), "it runs");
        // What a dead process holds goes, its files do not.
        store::ABANDON.store(true, std::sync::atomic::Ordering::Relaxed);
        drop(r);
        store::ABANDON.store(false, std::sync::atomic::Ordering::Relaxed);
    }
    #[test]
    fn a_crash_leaves_a_clip_and_nothing_else() {
        let dir = std::env::temp_dir().join(format!("rune-recover-{}", std::process::id()));
        let (rings, clips) = (dir.join("rings"), dir.join("clips"));
        std::fs::create_dir_all(&clips).unwrap();
        crash(&rings, 11, "Some Game", 12);
        let left = take_in(&rings);
        assert_eq!(left.len(), 1);
        assert!(rings.join("left-11.ring").exists() && !rings.join("replay-11.ring").exists());
        let (saved, name) = left.into_iter().next().unwrap().save(&clips, true, false).unwrap();
        assert_eq!((name.as_str(), saved.path.parent().unwrap().file_name().unwrap().to_str().unwrap()), ("Some Game", "Some Game"));
        assert!((saved.seconds - 5.0).abs() < 0.05, "{}", saved.seconds);
        assert!(rune_core::mp4::Demuxer::open(std::fs::File::open(&saved.path).unwrap()).is_ok());
        assert!(!rings.exists(), "nothing stays");
        // The desktop is kept only when Rune itself crashed.
        crash(&rings, 12, names::DESKTOP, 3);
        assert!(take_in(&rings).pop().unwrap().save(&clips, true, false).is_none());
        crash(&rings, 13, names::DESKTOP, 3);
        assert_eq!(take_in(&rings).pop().unwrap().save(&clips, true, true).unwrap().1, names::DESKTOP);
        // A start that ended while it saved: not tried again.
        crash(&rings, 14, "Some Game", 3);
        std::mem::forget(take_in(&rings));
        assert!(rings.join("left-14.ring").exists() && take_in(&rings).is_empty() && !rings.join("left-14.ring").exists());
        // Closed as it should be: no key, no file.
        let store = WinStore::new(&rings.join("replay-15.ring"), 8 << 20, true, true).unwrap();
        assert!(rings.join("replay-15.ring").exists() && rings.join("replay-15.map").exists());
        drop(store);
        assert!(!rings.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
