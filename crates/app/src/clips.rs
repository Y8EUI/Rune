//! The clips folder, kept up to date by a thread that sleeps until Windows says something in it changed. Pages see one
//! list; stars, names and deletions go through here. Thumbnails: read once, kept small on the disk.
use crate::engine_link::{Sight, sight};
use rune_core::library::{self, Item, Kind, Library};
use rune_core::{info, names, paths, warn};
use rune_media::images;
use rune_uikit::{Pixels, Ui, Waker};
use rune_win::wide;
use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::*};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Threading::*;
use windows::core::PCWSTR;

/// How long a deletion can be taken back.
pub const UNDO_MS: u32 = 7000;
/// A toast's button that takes a deletion back: this and the deletion's number (the shell hears it, wherever it was shown).
pub const UNDO_CODE: u64 = 1 << 32;

enum Job { Folder(PathBuf), Star(Vec<PathBuf>, bool), Rename(PathBuf, String), Delete(u64, Vec<PathBuf>), Keep(u64), Look, Quit }
/// Something a page may want to say.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble { Rename, Delete }
#[derive(Default)]
struct Inbox { items: Option<Arc<Vec<Item>>>, trouble: Option<Trouble> }
struct Shared { jobs: Mutex<VecDeque<Job>>, stir: Event, inbox: Mutex<Inbox>, hwnd: AtomicIsize, asleep: AtomicBool }
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }
impl Shared { fn job(&self, j: Job) { lock(&self.jobs).push_back(j); self.stir.set(); } }

struct Event(HANDLE);
unsafe impl Send for Event {}
unsafe impl Sync for Event {}
impl Event {
    fn new() -> windows::core::Result<Event> { unsafe { Ok(Event(CreateEventW(None, false, false, None)?)) } }
    fn set(&self) { unsafe { let _ = SetEvent(self.0); } }
}
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

pub struct Clips {
    items: Arc<Vec<Item>>,
    ready: bool,
    stamp: u64,
    folder: PathBuf,
    /// Deleted by the user, still on the disk until the time to take it back is over.
    going: Vec<(u64, HashSet<PathBuf>)>,
    /// What the recorder writes now: shown once it is whole.
    writing: Option<PathBuf>,
    next: u64,
    trouble: Option<Trouble>,
    waker: Waker,
    demo: bool,
    shared: Option<Arc<Shared>>,
    thread: Option<std::thread::JoinHandle<()>>,
}
impl Clips {
    pub fn new(waker: Waker, demo: bool) -> Clips { Clips { items: Default::default(), ready: demo, stamp: 0, folder: PathBuf::new(), going: vec![], writing: None, next: 1, trouble: None, waker, demo, shared: None, thread: None } }
    #[cfg(debug_assertions)]
    pub fn pretend(&mut self, items: Vec<Item>) { self.items = Arc::new(items); self.stamp += 1; }

    /// Whoever shows clips says so in every frame, with the folder: the thread starts then.
    pub fn watch(&mut self, folder: &Path) {
        if self.demo || folder == self.folder { return; }
        self.folder = folder.into();
        self.ready = false;
        if self.shared.is_none() {
            let Ok(stir) = Event::new() else { return };
            let s = Arc::new(Shared { jobs: Default::default(), stir, inbox: Default::default(), hwnd: AtomicIsize::new(0), asleep: AtomicBool::new(false) });
            let (me, waker) = (s.clone(), self.waker.clone());
            self.thread = std::thread::Builder::new().name("clips".into()).spawn(move || run(&me, &waker)).inspect_err(|e| warn!("clips: {e}")).ok();
            self.shared = Some(s);
        }
        self.job(Job::Folder(self.folder.clone()));
    }
    fn job(&self, j: Job) { if let Some(s) = &self.shared { s.job(j); } }
    /// Newest first.
    pub fn items(&self) -> &Arc<Vec<Item>> { &self.items }
    /// The folder was read.
    pub fn ready(&self) -> bool { self.ready }
    /// Another number whenever the list is another.
    pub fn stamp(&self) -> u64 { self.stamp }
    pub fn get(&self, path: &Path) -> Option<&Item> { self.items.iter().find(|i| i.path == path) }
    pub fn trouble(&mut self) -> Option<Trouble> { self.trouble.take() }

    fn change(&mut self, f: impl FnOnce(&mut Vec<Item>)) { f(Arc::make_mut(&mut self.items)); self.stamp += 1; }
    pub fn star(&mut self, files: Vec<PathBuf>, on: bool) {
        self.change(|v| for i in v { if files.contains(&i.path) { i.starred = on; } });
        self.job(Job::Star(files, on));
    }
    /// Reads the folder again (a file came from here, or a drive came back).
    pub fn look(&self) { self.job(Job::Look); }
    pub fn rename(&mut self, file: PathBuf, name: String) { self.job(Job::Rename(file, name)); }
    /// Gone from the list now, from the disk after `UNDO_MS`; `undo` with this number takes it back.
    pub fn delete(&mut self, files: Vec<PathBuf>) -> u64 {
        let n = self.next;
        self.next += 1;
        let gone: HashSet<PathBuf> = files.iter().cloned().collect();
        self.change(|v| v.retain(|i| !gone.contains(&i.path)));
        self.going.push((n, gone));
        self.job(Job::Delete(n, files));
        n
    }
    pub fn undo(&mut self, n: u64) { self.going.retain(|g| g.0 != n); self.job(Job::Keep(n)); }

    /// The file the recorder has under way.
    pub fn writing(&mut self, file: Option<&str>) {
        if self.writing.as_deref() == file.map(Path::new) { return; }
        self.writing = file.map(PathBuf::from);
        if let Some(f) = &self.writing && self.items.iter().any(|i| i.path == *f) { let f = f.clone(); self.change(|v| v.retain(|i| i.path != f)); }
        self.look();
    }
    pub fn frame(&mut self, ui: &Ui) {
        self.poll();
        if let Some(s) = &self.shared { s.hwnd.store(ui.window().hwnd, Relaxed); if s.asleep.swap(false, AcqRel) { s.job(Job::Look); } }
    }
    pub fn poll(&mut self) {
        let Some(s) = &self.shared else { return };
        let i = std::mem::take(&mut *lock(&s.inbox));
        if i.trouble.is_some() { self.trouble = i.trouble; }
        let Some(mut items) = i.items else { return };
        // What is about to go is not shown again; what went is forgotten.
        if !self.going.is_empty() {
            let there: HashSet<&PathBuf> = items.iter().map(|i| &i.path).collect();
            self.going.retain(|g| g.1.iter().any(|p| there.contains(p)));
            if self.going.iter().any(|g| !g.1.is_empty()) { let going = &self.going; Arc::make_mut(&mut items).retain(|i| !going.iter().any(|g| g.1.contains(&i.path))); }
        }
        if let Some(f) = &self.writing && items.iter().any(|i| i.path == *f) { Arc::make_mut(&mut items).retain(|i| i.path != *f); }
        (self.items, self.ready) = (items, true);
        self.stamp += 1;
    }
}
impl Drop for Clips {
    /// Deletions that wait are done now.
    fn drop(&mut self) { self.job(Job::Quit); if let Some(t) = self.thread.take() { let _ = t.join(); } }
}

/// The folder's changes, from Windows, one look at a time.
struct Watch { dir: HANDLE, event: Event, over: Box<OVERLAPPED>, buffer: Box<[u32; 4096]>, on: bool }
impl Watch {
    fn new(folder: &Path) -> Option<Watch> {
        unsafe {
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
            let dir = CreateFileW(PCWSTR(wide(folder).as_ptr()), FILE_LIST_DIRECTORY.0, share, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None).ok()?;
            let Ok(event) = Event::new() else { let _ = CloseHandle(dir); return None };
            let mut w = Watch { dir, over: Box::new(OVERLAPPED { hEvent: event.0, ..Default::default() }), event, buffer: Box::new([0; 4096]), on: false };
            w.again();
            w.on.then_some(w)
        }
    }
    fn again(&mut self) {
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE;
        self.on = unsafe { ReadDirectoryChangesW(self.dir, self.buffer.as_mut_ptr() as _, size_of_val(&*self.buffer) as u32, true, what, None, Some(&mut *self.over), None) }.is_ok();
    }
    /// After its event: whether something changed that the list shows (not a clip still being written).
    fn changed(&mut self) -> bool {
        let mut n = 0;
        let ok = unsafe { GetOverlappedResult(self.dir, &*self.over, &mut n, false) }.is_ok();
        let mut any = !ok || n == 0; // too much at once to say what
        let bytes = unsafe { std::slice::from_raw_parts(self.buffer.as_ptr() as *const u8, (n as usize).min(size_of_val(&*self.buffer))) };
        let u32_at = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
        let mut at = 0;
        while let (Some(next), Some(len)) = (u32_at(at), u32_at(at + 8)) {
            let name: Vec<u16> = bytes.get(at + 12..at + 12 + len).unwrap_or(&[]).chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
            let name = PathBuf::from(String::from_utf16_lossy(&name));
            let file = name.file_name().unwrap_or_default().to_string_lossy().into_owned();
            any |= !names::is_part(&file) && (library::kind_of(&name).is_some() || name.extension().is_none());
            if next == 0 { break; }
            at += next;
        }
        self.again();
        any
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            // Windows writes into the buffer until the call is over.
            if self.on && CancelIoEx(self.dir, Some(&*self.over)).is_ok() { let mut n = 0; let _ = GetOverlappedResult(self.dir, &*self.over, &mut n, true); }
            let _ = CloseHandle(self.dir);
        }
        let _ = &self.event;
    }
}

fn run(s: &Shared, waker: &Waker) {
    rune_win::com(false);
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
    let mut lib = Library::open();
    let mut folder = PathBuf::new();
    let mut watch: Option<Watch> = None;
    let mut going: Vec<(u64, Vec<PathBuf>, Instant)> = vec![];
    // When the folder is read again: a little after the last change, as one save makes several.
    let mut due: Option<Instant> = None;
    let mut first = true;
    loop {
        let now = Instant::now();
        let next = going.iter().map(|g| g.2).chain(due).min();
        let wait = next.map_or(INFINITE, |t| t.saturating_duration_since(now).as_millis() as u32 + 1);
        let mut on = vec![s.stir.0];
        if let Some(w) = &watch && w.on { on.push(w.event.0); }
        let which = unsafe { WaitForMultipleObjects(&on, false, wait) };
        if which.0 == WAIT_OBJECT_0.0 + 1 && let Some(w) = &mut watch && w.changed() { due = Some(Instant::now() + Duration::from_millis(250)); }
        loop {
            let Some(j) = lock(&s.jobs).pop_front() else { break };
            match j {
                Job::Folder(f) => { folder = f; watch = Watch::new(&folder); due = Some(Instant::now()); }
                Job::Look => due = Some(due.map_or_else(Instant::now, |d| d.min(Instant::now()))),
                Job::Star(files, on) => for f in files { if let Err(e) = lib.kept().set(&f, on) { warn!("star: {e}"); } },
                Job::Rename(from, name) => {
                    if let Err(e) = rename(&mut lib, &from, &name) { info!("rename: {e}"); lock(&s.inbox).trouble = Some(Trouble::Rename); waker.wake(); }
                    due = Some(Instant::now());
                }
                Job::Delete(n, files) => going.push((n, files, Instant::now() + Duration::from_millis(UNDO_MS as u64))),
                Job::Keep(n) => { going.retain(|g| g.0 != n); due = Some(Instant::now()); }
                Job::Quit => { for g in going { delete(&g.1); } return; }
            }
        }
        let now = Instant::now();
        let mut left = vec![];
        for g in going { if g.2 > now { left.push(g); } else { if !delete(&g.1) { lock(&s.inbox).trouble = Some(Trouble::Delete); } due = Some(now + Duration::from_millis(100)); } }
        going = left;
        if due.is_none_or(|d| d > now) { continue; }
        due = None;
        if sight(s.hwnd.load(Relaxed)) == Sight::Minimised { s.asleep.store(true, Release); continue; }
        // A folder that was not there may be now.
        if watch.as_ref().is_none_or(|w| !w.on) { watch = Watch::new(&folder); }
        let mut items = lib.scan(&folder);
        // Clips that found no other place: they are the user's all the same.
        let last = rune_core::settings::last_clips();
        if last.is_dir() && !folder.starts_with(&last) && !last.starts_with(&folder) { items.extend(lib.scan(&last)); items.sort_by(|a, b| b.time.cmp(&a.time)); }
        publish(s, waker, &items);
        let mut told = Instant::now();
        let mut news = false;
        for i in 0..items.len() {
            if !lib.measure(&mut items[i]) { continue; }
            news = true;
            if told.elapsed().as_millis() > 300 { publish(s, waker, &items); told = Instant::now(); news = false; if !lock(&s.jobs).is_empty() { due = Some(Instant::now()); break; } }
        }
        if news { publish(s, waker, &items); }
        if due.is_none() { let _ = lib.remember(&items); if std::mem::take(&mut first) { clear_thumbs(&items); } }
    }
}
fn publish(s: &Shared, waker: &Waker, items: &[Item]) { lock(&s.inbox).items = Some(Arc::new(items.to_vec())); waker.wake(); }

fn rename(lib: &mut Library, from: &Path, name: &str) -> std::io::Result<()> {
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidInput);
    let ext = from.extension().ok_or_else(bad)?.to_string_lossy().into_owned();
    let to = from.with_file_name(format!("{}.{ext}", names::typed(name).ok_or_else(bad)?));
    if to == from { return Ok(()); }
    // Only its letters' case is another: that is no other file.
    let to = if to.to_string_lossy().to_lowercase() == from.to_string_lossy().to_lowercase() { to } else { names::free(&to, None) };
    let camera = library::files_of(from).into_iter().nth(1);
    std::fs::rename(from, &to)?;
    if let Some(c) = camera && let Err(e) = std::fs::rename(&c, library::camera_of(&to)) { warn!("camera file: {e}"); }
    lib.renamed(from, &to)
}
/// GetDriveType's answer for a disk of the PC.
const FIXED: u32 = 3;
/// Whether what is deleted there goes to a recycle bin (a network or removable drive has none).
pub fn has_bin(file: &Path) -> bool {
    let root: PathBuf = file.components().take(2).collect();
    !file.to_string_lossy().starts_with(r"\\") && unsafe { GetDriveTypeW(PCWSTR(wide(root.join("")).as_ptr())) } == FIXED
}
fn delete(files: &[PathBuf]) -> bool {
    let all: Vec<PathBuf> = files.iter().flat_map(|f| library::files_of(f)).filter(|f| f.exists()).collect();
    let (bin, no_bin): (Vec<_>, Vec<_>) = all.into_iter().partition(|f| has_bin(f));
    let mut ok = bin.is_empty() || rune_win::recycle(&bin);
    for f in no_bin { if let Err(e) = std::fs::remove_file(&f) { warn!("delete: {e}"); ok = false; } }
    ok
}

// ---- Thumbnails ----

/// Media Foundation, started the first time something needs it.
pub fn media() { static ONCE: std::sync::Once = std::sync::Once::new(); ONCE.call_once(|| if let Err(e) = rune_media::startup() { warn!("media: {e}"); }); }
fn thumbs() -> PathBuf { paths::local().join("thumbs") }
fn thumb_name(i: &Item) -> String {
    use std::hash::{Hash, Hasher};
    // FNV: the same in every version of the program.
    struct Fnv(u64);
    impl Hasher for Fnv { fn finish(&self) -> u64 { self.0 } fn write(&mut self, b: &[u8]) { for x in b { self.0 = (self.0 ^ *x as u64).wrapping_mul(0x100_0000_01B3); } } }
    let mut h = Fnv(0xCBF2_9CE4_8422_2325);
    (i.path.to_string_lossy().to_lowercase(), i.size, i.time).hash(&mut h);
    format!("{:016x}.jpg", h.finish())
}
/// Pictures of clips that are gone are removed, once a run.
fn clear_thumbs(items: &[Item]) {
    let keep: HashSet<String> = items.iter().map(thumb_name).collect();
    for e in std::fs::read_dir(thumbs()).into_iter().flatten().flatten() { if !keep.contains(&*e.file_name().to_string_lossy()) { let _ = std::fs::remove_file(e.path()); } }
}
fn pixels(i: images::Image) -> Pixels { Pixels { w: i.width, h: i.height, bgra: i.pixels } }
pub const THUMB_W: u32 = 480;
/// Reads a clip's or screenshot's small picture (any thread): from the disk when it was read before.
pub fn thumb(i: &Item) -> Option<Pixels> {
    #[cfg(debug_assertions)]
    if i.path.starts_with(r"C:\demo") { return crate::demo::picture(&i.path, THUMB_W); }
    let file = thumbs().join(thumb_name(i));
    if let Ok(p) = images::load_fit(&file, THUMB_W, THUMB_W * 2) { return Some(pixels(p)); }
    if !i.local { return None; }
    let made = match i.kind {
        Kind::Picture => images::load_fit(&i.path, THUMB_W, THUMB_W * 2),
        Kind::Video => { media(); rune_media::Thumbnailer::keys(&i.path, THUMB_W).and_then(|mut t| { let at = t.duration() / 2; t.near(at) }) }
    }.inspect_err(|e| info!("thumbnail: {e}")).ok()?;
    let _ = std::fs::create_dir_all(thumbs());
    // Beside and then in place: another thread never reads half a file.
    let part = file.with_extension("part");
    if images::save_jpeg(&part, &made, 86).is_ok() { let _ = std::fs::rename(&part, &file); }
    Some(pixels(made))
}
pub const MOMENTS: u32 = 6;
/// Some moments of a clip under each other in one picture, for the pointer's preview.
pub fn moments(path: &Path) -> Option<Pixels> {
    #[cfg(debug_assertions)]
    if path.starts_with(r"C:\demo") { let mut p = crate::demo::picture(path, 360)?; let one = p.bgra.clone(); for _ in 1..MOMENTS { p.bgra.extend_from_slice(&one); } p.h *= MOMENTS; return Some(p); }
    media();
    let mut t = rune_media::Thumbnailer::keys(path, 360).ok()?;
    let long = t.duration();
    let mut all: Option<Pixels> = None;
    for n in 0..MOMENTS as i64 {
        let p = t.near(long * (2 * n + 1) / (2 * MOMENTS as i64)).ok()?;
        match &mut all {
            None => all = Some(pixels(p)),
            Some(a) if a.w == p.width && a.h == p.height * n as u32 => { a.bgra.extend_from_slice(&p.pixels); a.h += p.height; }
            _ => return None,
        }
    }
    all
}
/// An `Item` of any file, in the clips folder or not.
pub fn item_of(path: &Path) -> Option<Item> {
    let m = std::fs::metadata(path).ok()?;
    let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
    let stem = path.file_stem()?.to_string_lossy();
    let game = path.parent().and_then(|p| p.file_name()).unwrap_or_default().to_string_lossy().into_owned();
    Some(Item { title: names::title(&stem), game, time, size: m.len(), kind: library::kind_of(path)?, screen: None, seconds: None, starred: false, marks: vec![], camera: None, local: true, path: path.into() })
}
pub use rune_win::local;
