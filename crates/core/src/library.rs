//! The clips folder: every video and picture in it whatever made it, by game and by day, and the size limit.
use crate::marks::{Marks, PathList, key, write_whole};
use crate::names;
use std::collections::{HashMap, HashSet};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Folders deeper than this are not looked in.
const DEPTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind { Video, Picture }

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub path: PathBuf,
    /// Its name without Rune's time ("ELDEN RING", or what it was renamed to).
    pub title: String,
    /// The folder under the clips folder, or the game in its name.
    pub game: String,
    /// The screen whose folder it is in.
    pub screen: Option<String>,
    /// When it was last written, in milliseconds since 1970.
    pub time: i64,
    pub size: u64,
    pub kind: Kind,
    /// None: a picture, or not measured yet (`Library::measure`).
    pub seconds: Option<f32>,
    pub starred: bool,
    /// Marked moments, in seconds.
    pub marks: Vec<f64>,
    /// The clip's own camera file beside it.
    pub camera: Option<PathBuf>,
    /// Its bytes are on this PC, not only in the cloud (reading it would download it).
    pub local: bool,
}

pub fn kind_of(path: &Path) -> Option<Kind> {
    let e = path.extension()?.to_str()?;
    if e.eq_ignore_ascii_case("mp4") { Some(Kind::Video) } else if ["png", "jpg", "jpeg"].iter().any(|x| e.eq_ignore_ascii_case(x)) { Some(Kind::Picture) } else { None }
}
/// "<clip>.camera.mp4": a clip's own camera file.
pub fn is_camera(path: &Path) -> bool { path.to_string_lossy().to_lowercase().ends_with(".camera.mp4") }
pub fn camera_of(clip: &Path) -> PathBuf { clip.with_file_name(format!("{}.camera.mp4", clip.file_stem().unwrap_or_default().to_string_lossy())) }
/// A clip's files: itself, and its camera file when it has one. They are deleted and moved together. (Never a
/// picture's: a screenshot of the same second has the same name.)
pub fn files_of(clip: &Path) -> Vec<PathBuf> {
    let mut v = vec![clip.to_path_buf()];
    if kind_of(clip) == Some(Kind::Video) && !is_camera(clip) { let c = camera_of(clip); if c.exists() { v.push(c); } }
    v
}

struct Found { path: PathBuf, time: i64, size: u64, kind: Kind, local: bool }
fn millis(t: SystemTime) -> i64 { match t.duration_since(UNIX_EPOCH) { Ok(d) => d.as_millis() as i64, Err(e) => -(e.duration().as_millis() as i64) } }
#[cfg(windows)]
fn attributes(m: &std::fs::Metadata) -> u32 { std::os::windows::fs::MetadataExt::file_attributes(m) }
#[cfg(not(windows))]
fn attributes(_: &std::fs::Metadata) -> u32 { 0 }

fn walk(dir: &Path, depth: usize, each: &mut dyn FnMut(PathBuf, &str, &std::fs::Metadata)) {
    // A folder that went away or cannot be read: the rest is still listed.
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        // On Windows this is what the listing already said: no look at the file itself.
        let Ok(m) = e.metadata() else { continue };
        if name.starts_with('.') || attributes(&m) & 6 != 0 { continue; }
        if m.is_dir() { if depth < DEPTH { walk(&e.path(), depth + 1, each); } } else if m.is_file() { each(e.path(), &name, &m); }
    }
}
fn find(root: &Path) -> Vec<Found> {
    let mut v = vec![];
    walk(root, 0, &mut |path, _, m| if let Some(kind) = kind_of(&path) {
        // Offline, or fetched when opened or read.
        let local = attributes(m) & (0x1000 | 0x4_0000 | 0x40_0000) == 0;
        v.push(Found { path, time: m.modified().map_or(0, millis), size: m.len(), kind, local });
    });
    v
}

/// The first folder under the root; right in the root, the game in Rune's own names, else the root's name.
fn game_of(root: &Path, path: &Path, screens: &HashMap<String, String>) -> (String, Option<String>) {
    let folder = path.strip_prefix(root).ok().and_then(|p| { let mut c = p.components(); let first = c.next()?; c.next()?; Some(root.join(first)) });
    match folder.filter(|f| screens.contains_key(&key(f))) {
        Some(f) => (in_folder(&f, path), f.file_name().map(|n| n.to_string_lossy().into_owned())),
        None => (in_folder(root, path), None),
    }
}
fn in_folder(root: &Path, path: &Path) -> String {
    let mut parts = path.strip_prefix(root).unwrap_or(path).components();
    if let (Some(first), Some(_)) = (parts.next(), parts.next()) { return first.as_os_str().to_string_lossy().into_owned(); }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    names::split(&stem).map_or_else(|| root.file_name().unwrap_or_default().to_string_lossy().into_owned(), |s| s.0.into())
}

/// The clips folder and what is known of it between two looks: lengths are read from each file once.
pub struct Library { lengths: HashMap<String, Length>, file: Option<PathBuf>, changed: bool, saved: PathList, kept: PathList, screens: PathList, marks: Marks }
#[derive(Clone, Copy)]
struct Length { size: u64, time: i64, seconds: f32 }

impl Library {
    /// The user's own: lists beside the settings, lengths among the working files.
    pub fn open() -> Library { Self::at(&crate::paths::roaming(), Some(crate::paths::local().join("lengths.txt"))) }
    /// Lists in a folder; lengths remembered in a file, or only as long as this lives.
    pub fn at(lists: &Path, lengths: Option<PathBuf>) -> Library {
        let text = lengths.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        let known = text.lines().filter_map(|l| {
            let mut p = l.splitn(4, '\t');
            let (size, time, seconds) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?, p.next()?.parse::<f32>().ok().filter(|s| s.is_finite())?);
            Some((p.next()?.to_string(), Length { size, time, seconds }))
        }).collect();
        Library { lengths: known, file: lengths, changed: false, saved: PathList::new(lists.join("clips.txt")), kept: PathList::new(lists.join("kept.txt")), screens: PathList::new(lists.join("screens.txt")), marks: Marks::new(lists.join("marks.txt")) }
    }
    pub fn saved(&self) -> &PathList { &self.saved }
    pub fn kept(&self) -> &PathList { &self.kept }
    pub fn marks(&self) -> &Marks { &self.marks }

    /// Every video and picture, newest first. Quick for thousands: only the folders are read; lengths that are not known
    /// yet stay None (`measure`).
    pub fn scan(&mut self, root: &Path) -> Vec<Item> {
        let found = find(root);
        // A camera file belongs to its clip; one whose clip is gone is a video of its own.
        let cameras: HashSet<String> = found.iter().filter(|f| is_camera(&f.path)).map(|f| key(&f.path)).collect();
        let owned: HashMap<String, PathBuf> = if cameras.is_empty() { HashMap::new() } else {
            found.iter().filter(|f| f.kind == Kind::Video && !is_camera(&f.path)).map(|f| camera_of(&f.path)).map(|c| (key(&c), c)).filter(|c| cameras.contains(&c.0)).collect()
        };
        let (kept, screens, mut marks) = (self.kept.load().unwrap_or_default(), self.screens.load().unwrap_or_default(), self.marks.load());
        let mut items: Vec<Item> = found.into_iter().filter_map(|f| {
            let k = key(&f.path);
            if owned.contains_key(&k) { return None; }
            let stem = f.path.file_stem().unwrap_or_default().to_string_lossy();
            let (game, screen) = game_of(root, &f.path, &screens);
            let camera = if owned.is_empty() || f.kind == Kind::Picture { None } else { owned.get(&key(&camera_of(&f.path))).cloned() };
            Some(Item {
                title: names::title(&stem), game, screen, time: f.time, size: f.size, kind: f.kind,
                seconds: self.lengths.get(&k).filter(|l| l.size == f.size && l.time == f.time).map(|l| l.seconds),
                starred: kept.contains_key(&k), marks: marks.remove(&k).unwrap_or_default(), camera, local: f.local, path: f.path,
            })
        }).collect();
        items.sort_by(|a, b| b.time.cmp(&a.time).then_with(|| b.path.cmp(&a.path)));
        items
    }

    /// Reads one clip's length when it is not known: a few small reads of its index. False: nothing changed.
    pub fn measure(&mut self, item: &mut Item) -> bool {
        if item.kind != Kind::Video || item.seconds.is_some() || !item.local { return false; }
        let seconds = crate::mp4::probe(&item.path).map_or(0.0, |p| p.seconds as f32);
        item.seconds = Some(seconds);
        self.lengths.insert(key(&item.path), Length { size: item.size, time: item.time, seconds });
        self.changed = true;
        true
    }
    /// Keeps the lengths for the next time; those of clips not in `items` go.
    pub fn remember(&mut self, items: &[Item]) -> io::Result<()> {
        let there: HashSet<String> = items.iter().map(|i| key(&i.path)).collect();
        let before = self.lengths.len();
        self.lengths.retain(|k, _| there.contains(k));
        if !self.changed && before == self.lengths.len() { return Ok(()); }
        self.changed = false;
        let Some(file) = &self.file else { return Ok(()) };
        write_whole(file, &self.lengths.iter().map(|(k, l)| format!("{}\t{}\t{}\t{k}\n", l.size, l.time, l.seconds)).collect::<String>())
    }

    /// A clip renamed or moved: its star, its marks and its place among Rune's own come along.
    pub fn renamed(&mut self, from: &Path, to: &Path) -> io::Result<()> {
        if let Some(l) = self.lengths.remove(&key(from)) { self.lengths.insert(key(to), l); self.changed = true; }
        // The star first: between the two it must never be a clip the size limit may take.
        self.kept.rename(from, to)?;
        self.saved.rename(from, to)?;
        self.marks.rename(from, to)
    }
}

/// The folder at once, lengths too, with the user's stars and marks.
pub fn scan(folder: &Path) -> Vec<Item> {
    let mut l = Library::open();
    let mut items = l.scan(folder);
    for i in &mut items { l.measure(i); }
    let _ = l.remember(&items);
    items
}

/// The parts of a list (newest first) that are one day each, on the user's clock.
pub fn by_day(items: &[Item], local: &dyn Fn(i64) -> names::Stamp) -> Vec<((i32, u8, u8), Range<usize>)> {
    let mut days: Vec<((i32, u8, u8), Range<usize>)> = vec![];
    for (i, item) in items.iter().enumerate() {
        let day = local(item.time.div_euclid(1000)).date();
        match days.last_mut() { Some(d) if d.0 == day => d.1.end = i + 1, _ => days.push((day, i..i + 1)) }
    }
    days
}
/// Every game and how many it has, in the alphabet's order.
pub fn games(items: &[Item]) -> Vec<(String, usize)> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut v: Vec<(String, usize)> = vec![];
    for i in items {
        let n = *at.entry(i.game.to_lowercase()).or_insert_with(|| { v.push((i.game.clone(), 0)); v.len() - 1 });
        v[n].1 += 1;
    }
    v.sort_by_cached_key(|g| g.0.to_lowercase());
    v
}
pub fn newest_video(root: &Path) -> Option<PathBuf> {
    find(root).into_iter().filter(|f| f.kind == Kind::Video && !is_camera(&f.path)).max_by_key(|f| f.time).map(|f| f.path)
}

/// The oldest files to remove so the rest is under the limit: never the newest.
pub fn choose(mut files: Vec<(PathBuf, u64, i64)>, limit: u64) -> Vec<PathBuf> {
    files.sort_by_key(|f| f.2);
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if limit == 0 { return vec![]; }
    files.pop();
    files.into_iter().map_while(|f| (total > limit).then(|| { total -= f.1; f.0 })).collect()
}
/// Brings the clips folder under `max_gb` (0: no limit): the oldest of the clips and screenshots Rune saved go through
/// `remove` (the recycle bin; in a cloud folder, `cloud`, freeing the copy on this PC), a clip's camera file with it.
/// Others' files are never touched, and starred ones neither go nor count. How many went.
pub fn clean_up(folder: &Path, max_gb: u32, cloud: bool, saved: &PathList, kept: &PathList, remove: &mut dyn FnMut(&Path) -> io::Result<()>) -> usize {
    clean_up_to(folder, (max_gb as u64) << 30, cloud, saved, kept, remove)
}
fn clean_up_to(folder: &Path, limit: u64, cloud: bool, saved: &PathList, kept: &PathList, remove: &mut dyn FnMut(&Path) -> io::Result<()>) -> usize {
    if limit == 0 { return 0; }
    // A list that cannot be read now: nothing goes this time.
    let (Ok(mine), Ok(kept)) = (saved.load(), kept.load()) else { return 0 };
    if mine.is_empty() { return 0; }
    let found = find(folder);
    let cameras: HashMap<String, u64> = found.iter().filter(|f| is_camera(&f.path) && (!cloud || f.local)).map(|f| (key(&f.path), f.size)).collect();
    let files = found.into_iter().filter(|f| !cloud || f.local).filter(|f| { let k = key(&f.path); mine.contains_key(&k) && !kept.contains_key(&k) }).map(|f| {
        let camera = if cameras.is_empty() || f.kind == Kind::Picture { 0 } else { cameras.get(&key(&camera_of(&f.path))).copied().unwrap_or(0) };
        (f.path, f.size + camera, f.time)
    }).collect();
    let mut gone = 0;
    for clip in choose(files, limit) {
        match files_of(&clip).iter().try_for_each(|f| remove(f)) { Ok(()) => gone += 1, Err(e) => crate::info!("folder limit: a clip stays: {e}") }
    }
    if gone > 0 && !cloud { let _ = saved.prune(); }
    gone
}
/// No program has the file open: a long export's time of change can be old while it is still being written.
#[cfg(windows)]
pub fn unused(path: &Path) -> bool { use std::os::windows::fs::OpenOptionsExt; std::fs::OpenOptions::new().read(true).share_mode(0).open(path).is_ok() }
#[cfg(not(windows))]
pub fn unused(_: &Path) -> bool { true }
/// Removes the half-written clips a program that ended left, last written before `before`. How many went.
pub fn clear_parts(folder: &Path, before: SystemTime) -> usize {
    let mut gone = 0;
    walk(folder, 0, &mut |path, name, m| if names::is_part(name) && m.modified().is_ok_and(|t| t < before) && unused(&path) && std::fs::remove_file(path).is_ok() { gone += 1; });
    gone
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    struct Folder(PathBuf);
    impl Folder {
        fn new(n: &str) -> Folder { let p = std::env::temp_dir().join(format!("rune-library-{n}-{}", std::process::id())).join("Videos"); std::fs::create_dir_all(&p).unwrap(); Folder(p) }
        fn put(&self, name: &str, minute: u64, size: usize) -> PathBuf {
            let p = name.split('/').fold(self.0.clone(), |p, n| p.join(n));
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, vec![0; size]).unwrap();
            std::fs::File::options().write(true).open(&p).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(1_791_900_000 + minute * 60)).unwrap();
            p
        }
        fn library(&self) -> Library { let d = self.0.parent().unwrap(); Library::at(d, Some(d.join("lengths.txt"))) }
    }
    impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(self.0.parent().unwrap()); } }

    #[test]
    fn a_screens_folder_is_no_game() {
        let f = Folder::new("screens");
        for (i, n) in ["Odyssey G7/ELDEN RING/ELDEN RING 2026-10-15 21-00-00.mp4", "Odyssey G7/ELDEN RING/named.mp4", "Odyssey G7/VALORANT 2026-10-15 20-00-00.mp4", "ELDEN RING/ELDEN RING 2026-10-15 19-00-00.mp4"].iter().enumerate() { f.put(n, 9 - i as u64, 3); }
        let told = |v: &[Item]| v.iter().map(|i| (i.game.clone(), i.screen.clone())).collect::<Vec<_>>();
        let mut l = f.library();
        assert_eq!(told(&l.scan(&f.0))[0], ("Odyssey G7".into(), None), "a folder of the user's own");
        l.screens.set(&f.0.join("Odyssey G7"), true).unwrap();
        let odyssey = Some("Odyssey G7".to_string());
        assert_eq!(told(&l.scan(&f.0)), [("ELDEN RING".into(), odyssey.clone()), ("ELDEN RING".into(), odyssey.clone()), ("VALORANT".into(), odyssey), ("ELDEN RING".into(), None)]);
    }
    #[test]
    fn lists_what_is_there() {
        let f = Folder::new("scan");
        let top = f.put("Elden Ring 2026-10-15 21-00-00.mp4", 1, 3);
        let plain = f.put("holiday.MP4", 2, 3);
        let apex = f.put("Apex Legends/Apex Legends 2026-10-15 20-00-00.mp4", 5, 3);
        let camera = f.put("Apex Legends/Apex Legends 2026-10-15 20-00-00.camera.mp4", 6, 3);
        let shot = f.put("Apex Legends/Apex Legends 2026-10-15 20-00-00.png", 7, 3);
        let deep = f.put("Apex Legends/Best/kill.mp4", 4, 3);
        let lone = f.put("x.camera.mp4", 3, 3);
        for n in [".cache/junk.mp4", "notes.txt", "a.mkv", "Apex Legends/.x.mp4"] { f.put(n, 9, 3); }
        let mut l = f.library();
        l.kept().set(&apex, true).unwrap();
        l.marks().add(&apex, &[3.0]).unwrap();
        let v = l.scan(&f.0);
        assert_eq!(v.iter().map(|i| i.path.clone()).collect::<Vec<_>>(), [shot.clone(), apex.clone(), deep, lone, plain, top]);
        assert_eq!((v[1].camera.as_ref(), v[0].camera.as_ref(), v[1].starred, v[0].starred), (Some(&camera), None, true, false));
        assert_eq!((v[1].marks.as_slice(), v[1].title.as_str(), v[1].kind, v[0].kind), (&[3.0][..], "Apex Legends", Kind::Video, Kind::Picture));
        assert_eq!(v.iter().map(|i| i.game.as_str()).collect::<Vec<_>>(), ["Apex Legends", "Apex Legends", "Apex Legends", "Videos", "Videos", "Elden Ring"]);
        assert_eq!(games(&v), [("Apex Legends".into(), 3), ("Elden Ring".into(), 1), ("Videos".into(), 2)]);
        assert_eq!(newest_video(&f.0), Some(apex.clone()));
        assert_eq!((files_of(&apex).len(), files_of(&shot).len()), (2, 1));
        assert!(l.scan(&f.0.join("none")).is_empty());
        // 14 October 2026, 14:00 UTC: three minutes to midnight on this clock.
        let days = by_day(&v, &|t| names::Stamp::new(t, 86_400 - 4 * 60 - (1_791_900_000 % 86_400)));
        assert_eq!(days.iter().map(|d| d.1.clone()).collect::<Vec<_>>(), [0..3, 3..6]);
        l.renamed(&apex, &apex.with_file_name("Ace.mp4")).unwrap();
        assert!(l.kept().has(&apex.with_file_name("Ace.mp4")) && !l.kept().has(&apex));
    }
    #[test]
    fn lengths_are_read_once() {
        use crate::packet::*;
        let f = Folder::new("lengths");
        let info = TrackInfo { codec: Codec::Aac, name: String::new(), kind: TrackKind::Audio { rate: 48000, channels: 2 }, bitrate: 1, config: vec![0x11, 0x90] };
        for n in 0..40 {
            let p = f.put(&format!("G/{n}.mp4"), n, 1);
            let mut m = crate::mp4::Muxer::new_plain(std::fs::File::create(p).unwrap(), vec![info.clone()], Default::default()).unwrap();
            for i in 0..48 { m.write(&Packet { track: 0, pts: i * 1_000_000, dts: 0, duration: 1_000_000, key: true, data: vec![1].into() }).unwrap(); }
            m.finish().unwrap();
        }
        f.put("bad.mp4", 100, 50);
        let mut l = f.library();
        let mut v = l.scan(&f.0);
        assert!(v.iter().all(|i| i.seconds.is_none()));
        assert_eq!(v.iter_mut().map(|i| l.measure(i) as usize).sum::<usize>(), 41);
        l.remember(&v).unwrap();
        let v = f.library().scan(&f.0);
        assert!(v.iter().all(|i| i.seconds.is_some_and(|s| if i.game == "G" { (s - 4.8).abs() < 0.001 } else { s == 0.0 })));
        f.put("G/3.mp4", 200, 60);
        assert_eq!(f.library().scan(&f.0).iter().filter(|i| i.seconds.is_none()).count(), 1, "changed since");
    }
    #[test]
    fn the_size_limit() {
        let f = Folder::new("limit");
        let mine = [f.put("a.mp4", 1, 300), f.put("star.mp4", 2, 900), f.put("b.png", 3, 200), f.put("c.mp4", 4, 200), f.put("new.mp4", 5, 200)];
        let camera = f.put("a.camera.mp4", 1, 100);
        f.put("others.mp4", 0, 5000);
        let l = f.library();
        for m in &mine { l.saved().add(m).unwrap(); }
        l.kept().set(&mine[1], true).unwrap();
        let mut gone = vec![];
        let mut run = |limit| clean_up_to(&f.0, limit, false, l.saved(), l.kept(), &mut |p| { gone.push(p.to_path_buf()); std::fs::remove_file(p) });
        assert_eq!((run(0), run(1000), run(700)), (0, 0, 1));
        assert_eq!(run(1), 2, "never the newest");
        assert_eq!(gone, [mine[0].clone(), camera, mine[2].clone(), mine[3].clone()]);
        assert_eq!(l.saved().load().unwrap().len(), 2);
        f.put("d.mp4", 0, 9);
        l.saved().add(&f.0.join("d.mp4")).unwrap();
        assert_eq!(clean_up_to(&f.0, 1, false, l.saved(), l.kept(), &mut |_| Err(io::Error::other("the bin is off"))), 0);
        // A list that cannot be read (a folder in its place) removes nothing.
        std::fs::remove_file(f.0.parent().unwrap().join("kept.txt")).unwrap();
        std::fs::create_dir(f.0.parent().unwrap().join("kept.txt")).unwrap();
        assert_eq!(clean_up_to(&f.0, 1, false, l.saved(), l.kept(), &mut |_| panic!()), 0);
        let part = names::part(&f.0.join("x.mp4"));
        std::fs::write(&part, "x").unwrap();
        assert_eq!((clear_parts(&f.0, UNIX_EPOCH), clear_parts(&f.0, SystemTime::now() + Duration::from_secs(9))), (0, 1));
    }
}
