//! Small lists beside the settings, as the original keeps them: the clips Rune saved (clips.txt) and those the user
//! keeps (kept.txt), a full path a line; the marked moments (marks.txt), a path, a tab and seconds ("12.5;40.0").
use crate::packet::{SECOND, Ticks};
use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// One list is changed at a time in this process; between processes, whole files are swapped in and lines appended whole.
static GATE: Mutex<()> = Mutex::new(());

fn full(p: &Path) -> String { std::path::absolute(p).unwrap_or_else(|_| p.into()).to_string_lossy().into_owned() }
/// How Windows compares paths: any case.
pub fn key(p: &Path) -> String { fold(&full(p)) }
fn fold(s: &str) -> String { s.to_lowercase() }

/// A file another program holds for a moment is tried again.
fn patient<T>(mut f: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    for _ in 0..10 {
        match f() { Err(e) if e.kind() != io::ErrorKind::NotFound => std::thread::sleep(Duration::from_millis(50)), r => return r }
    }
    f()
}
fn read(p: &Path) -> io::Result<Vec<String>> {
    match patient(|| std::fs::read(p)) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).trim_start_matches('\u{feff}').lines().filter(|l| !l.is_empty()).map(String::from).collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(e),
    }
}
fn append(p: &Path, line: &str) -> io::Result<()> {
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    patient(|| std::fs::OpenOptions::new().create(true).append(true).open(p)?.write_all(format!("{line}\r\n").as_bytes()))
}
/// Written beside and swapped in: a reader never sees half a list.
pub(crate) fn write_whole(p: &Path, text: &str) -> io::Result<()> {
    if let Some(d) = p.parent() { std::fs::create_dir_all(d)?; }
    let new = p.with_extension(format!("{}.tmp", std::process::id()));
    let r = std::fs::write(&new, text).and_then(|_| patient(|| std::fs::rename(&new, p)));
    if r.is_err() { let _ = std::fs::remove_file(&new); }
    r
}
fn write(p: &Path, lines: &[String]) -> io::Result<()> { write_whole(p, &lines.iter().flat_map(|l| [l.as_str(), "\r\n"]).collect::<String>()) }

/// A list of clips.
#[derive(Clone, Debug)]
pub struct PathList { path: PathBuf }
impl PathList {
    pub fn new(path: PathBuf) -> Self { PathList { path } }
    /// The clips Rune itself saved: all that the size limit may remove.
    pub fn saved() -> Self { Self::new(crate::paths::roaming().join("clips.txt")) }
    /// The folders of screens (`Capture::every_screen`): games are looked for inside them.
    pub fn screens() -> Self { Self::new(crate::paths::roaming().join("screens.txt")) }
    /// The starred ones: it never removes these.
    pub fn kept() -> Self { Self::new(crate::paths::roaming().join("kept.txt")) }

    /// Every path's `key` with the path as written. An error is not an empty list: nothing may be removed on it.
    pub fn load(&self) -> io::Result<HashMap<String, String>> { Ok(read(&self.path)?.into_iter().map(|l| (fold(&l), l)).collect()) }
    pub fn has(&self, clip: &Path) -> bool { self.load().is_ok_and(|l| l.contains_key(&key(clip))) }
    /// Adds a line without reading the list.
    pub fn add(&self, clip: &Path) -> io::Result<()> { let _g = GATE.lock(); append(&self.path, &full(clip)) }
    pub fn set(&self, clip: &Path, on: bool) -> io::Result<()> {
        self.change(|lines| {
            let k = key(clip);
            let had = lines.iter().any(|l| fold(l) == k);
            if on && !had { lines.push(full(clip)); }
            if !on { lines.retain(|l| fold(l) != k); }
            had != on
        })
    }
    /// A renamed clip keeps its place; one not listed is not added.
    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.change(|lines| {
            let k = key(from);
            let had = lines.iter().any(|l| fold(l) == k);
            lines.retain(|l| fold(l) != k);
            if had { lines.push(full(to)); }
            had
        })
    }
    /// Forgets clips that are gone, and says each once.
    pub fn prune(&self) -> io::Result<()> {
        // Looked for before the lock: a sleeping disk must not hold up a save.
        let gone: Vec<String> = read(&self.path)?.into_iter().filter(|l| !Path::new(l).exists()).collect();
        self.change(|lines| {
            let before = lines.len();
            let mut seen = std::collections::HashSet::new();
            lines.retain(|l| seen.insert(fold(l)) && !gone.contains(l));
            lines.len() != before
        })
    }
    fn change(&self, f: impl FnOnce(&mut Vec<String>) -> bool) -> io::Result<()> {
        let _g = GATE.lock();
        let mut lines = read(&self.path)?;
        if f(&mut lines) { write(&self.path, &lines) } else { Ok(()) }
    }
}

/// The marked moments of saved clips.
#[derive(Clone, Debug)]
pub struct Marks { path: PathBuf }
impl Marks {
    pub fn new(path: PathBuf) -> Self { Marks { path } }
    pub fn standard() -> Self { Self::new(crate::paths::roaming().join("marks.txt")) }

    pub fn add(&self, clip: &Path, seconds: &[f64]) -> io::Result<()> {
        if seconds.is_empty() { return Ok(()); }
        let mut s = seconds.to_vec();
        s.sort_by(f64::total_cmp);
        let _g = GATE.lock();
        append(&self.path, &format!("{}\t{}", full(clip), s.iter().map(|s| format!("{s:.1}")).collect::<Vec<_>>().join(";")))
    }
    /// Every clip's marks by its `key`, in order; a clip's last line counts.
    pub fn load(&self) -> HashMap<String, Vec<f64>> {
        read(&self.path).unwrap_or_default().iter().filter_map(|l| l.rsplit_once('\t')).map(|(clip, marks)| {
            let mut m: Vec<f64> = marks.split(';').filter_map(|s| s.trim().parse().ok()).filter(|s: &f64| s.is_finite() && *s >= 0.0).collect();
            m.sort_by(f64::total_cmp);
            (fold(clip), m)
        }).collect()
    }
    pub fn of(&self, clip: &Path) -> Vec<f64> { self.load().remove(&key(clip)).unwrap_or_default() }
    pub fn rename(&self, from: &Path, to: &Path) -> io::Result<()> { self.change(from, Some(full(to))) }
    /// A clip gone, or replaced by its edit: its marks were timed to what it was.
    pub fn forget(&self, clip: &Path) -> io::Result<()> { self.change(clip, None) }
    fn change(&self, clip: &Path, to: Option<String>) -> io::Result<()> {
        let _g = GATE.lock();
        let (k, lines) = (key(clip), read(&self.path)?);
        let is = |l: &String| l.rsplit_once('\t').is_some_and(|x| fold(x.0) == k);
        if !lines.iter().any(is) { return Ok(()); }
        let new: Vec<String> = lines.into_iter().filter_map(|l| if !is(&l) { Some(l) } else {
            to.as_ref().map(|t| format!("{t}\t{}", l.rsplit_once('\t').map_or("", |x| x.1)))
        }).collect();
        write(&self.path, &new)
    }
}

/// When the mark key was pressed, as long as the longest replay goes back (20 minutes) and one more.
#[derive(Default)]
pub struct MarkLog { times: VecDeque<Ticks> }
impl MarkLog {
    pub fn add(&mut self, now: Ticks) {
        while self.times.front().is_some_and(|t| now - t > 21 * 60 * SECOND) { self.times.pop_front(); }
        self.times.push_back(now);
    }
    /// The marks between two times, from the first of them.
    pub fn between(&self, start: Ticks, end: Ticks) -> Vec<Ticks> { self.times.iter().filter(|t| (start..=end).contains(t)).map(|t| t - start).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lists() {
        let dir = std::env::temp_dir().join(format!("rune-lists-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let clip = |n: &str| dir.join(n);
        let l = PathList::new(dir.join("sub").join("clips.txt"));
        assert!(l.load().unwrap().is_empty());
        std::fs::write(clip("Here.mp4"), "").unwrap();
        for n in ["Here.mp4", "gone.mp4", "here.MP4"] { l.add(&clip(n)).unwrap(); }
        assert!(l.has(&clip("HERE.mp4")) && l.has(&clip("Gone.mp4")));
        l.prune().unwrap();
        assert_eq!(l.load().unwrap().values().collect::<Vec<_>>(), [&clip("Here.mp4").to_string_lossy()]);
        l.rename(&clip("here.mp4"), &clip("Ace.mp4")).unwrap();
        l.rename(&clip("nobody.mp4"), &clip("x.mp4")).unwrap();
        assert!(l.has(&clip("ace.mp4")) && l.load().unwrap().len() == 1);
        l.set(&clip("b.mp4"), true).unwrap();
        l.set(&clip("B.mp4"), true).unwrap();
        l.set(&clip("ACE.mp4"), false).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("sub").join("clips.txt")).unwrap(), format!("{}\r\n", clip("b.mp4").to_string_lossy()));

        let m = Marks::new(dir.join("marks.txt"));
        assert!(m.of(&clip("a.mp4")).is_empty());
        m.add(&clip("a.mp4"), &[]).unwrap();
        m.add(&clip("a.mp4"), &[1.0]).unwrap();
        m.add(&clip("b.mp4"), &[3.0]).unwrap();
        m.add(&clip("a.mp4"), &[20.0, 5.26]).unwrap();
        assert_eq!(m.of(&clip("A.MP4")), [5.3, 20.0]);
        m.rename(&clip("a.mp4"), &clip("c.mp4")).unwrap();
        assert!(m.of(&clip("a.mp4")).is_empty() && m.of(&clip("c.mp4")).len() == 2 && m.of(&clip("b.mp4")) == [3.0]);
        m.forget(&clip("c.mp4")).unwrap();
        assert!(m.of(&clip("c.mp4")).is_empty());
        std::fs::write(dir.join("marks.txt"), b"\xff\xfe\tx;NaN;2;-1\nno tab\n\t\n").unwrap();
        assert_eq!(m.load().len(), 2);
        std::fs::remove_dir_all(dir).unwrap();

        let mut log = MarkLog::default();
        for s in [0, 30, 50, 1300] { log.add(s * SECOND); }
        assert_eq!(log.between(40 * SECOND, 1300 * SECOND), [10 * SECOND, 1260 * SECOND]);
        assert!(log.between(0, 45 * SECOND).is_empty(), "too old for any replay");
    }
}
