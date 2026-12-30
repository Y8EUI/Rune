//! Notices an unlocked achievement without looking for one: Steam writes the account's file for a game (appcache\stats) when the
//! game stores its progress, and Windows wakes the one thread here for that, or when Steam says another game runs. Between the two
//! it sleeps; the game and Steam are never asked anything. What only Steam knows (the share of players, the icon) comes from a
//! helper process of some seconds, once for each unlock, when this PC does not have it yet.
use super::{Card, Tier};
use crate::steam::schema::{Entry, Schema, Unlocked, state_file, stats_folder};
use crate::steam::{self, Line};
use crate::util::Handle;
use rune_core::{info, text::t, warn};
use rune_win::wide;
use std::collections::BTreeSet;
use std::mem::offset_of;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::core::{PCWSTR, Result};

/// An unlock is told while it is this fresh by Steam's own time; an older one just reached this PC (played elsewhere).
const FRESH: u64 = 120;
/// Steam may write a file in parts: it is read once it was left alone this long, and again a few times while it does not read.
const SETTLE: Duration = Duration::from_millis(150);
const TRIES: u32 = 8;

/// Steam as the watcher sees it (a made-up one in the tests).
struct Place {
    steam: PathBuf,
    account: Box<dyn Fn() -> u32 + Send>,
    running: Box<dyn Fn() -> u32 + Send>,
    details: Box<dyn Fn(u32, &str) -> Option<Line> + Send>,
}

/// Watches while it lives; dropping it ends its thread.
pub struct Watcher { stop: Arc<Handle>, thread: Option<JoinHandle<()>> }
impl Watcher {
    /// `on_card` runs on the watcher's thread: a card for each unlock, then the platinum's after a game's last one.
    /// None: Steam is not installed. Costs one sleeping thread; keep it only while trophies are on.
    pub fn start(on_card: impl FnMut(Card) + Send + 'static) -> Option<Watcher> {
        let steam = steam::folder()?;
        let last = steam.clone();
        Watcher::start_at(Place {
            steam, account: Box::new(move || steam::account(&last)), running: Box::new(steam::running_app),
            details: Box::new(steam::details),
        }, on_card).inspect_err(|e| warn!("trophies: {e}")).ok()
    }
    fn start_at(place: Place, mut on_card: impl FnMut(Card) + Send + 'static) -> Result<Watcher> {
        let stop = Arc::new(Handle::event(true)?);
        let theirs = stop.clone();
        let mut eyes = Eyes::new(&place.steam)?;
        let thread = std::thread::Builder::new().name("trophies".into()).stack_size(256 << 10).spawn(move || {
            unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
            let mut known = Known::default();
            known.game_changed(&place);
            while let Some(woke) = eyes.wait(&theirs) {
                if woke.running { known.game_changed(&place); }
                for app in woke.apps {
                    for card in known.look(&place, app) { on_card(card); }
                    if unsafe { WaitForSingleObject(theirs.get(), 0) } == WAIT_OBJECT_0 { return; }
                }
            }
        })?;
        Ok(Watcher { stop, thread: Some(thread) })
    }
}
impl Drop for Watcher {
    fn drop(&mut self) {
        self.stop.set();
        // Dropped from a card's own call, it cannot wait for itself.
        if let Some(t) = self.thread.take() && t.thread().id() != std::thread::current().id() { let _ = t.join(); }
    }
}

#[derive(Default)]
struct Woke { running: bool, apps: BTreeSet<u32> }

/// The two things that wake it: a file changed in Steam's stats folder, a value changed in Steam's registry key.
struct Eyes { folder: PathBuf, dir: Option<Dir>, key: Option<(HKEY, Handle)> }
unsafe impl Send for Eyes {}
/// The folder's pending read. Boxed parts: Windows writes into both until the read ends.
struct Dir { handle: Handle, event: Handle, over: Box<OVERLAPPED>, buffer: Box<[u32; 1024]>, reading: bool }

impl Dir {
    fn open(folder: &Path) -> Option<Dir> {
        let handle = unsafe {
            CreateFileW(PCWSTR(wide(folder).as_ptr()), FILE_LIST_DIRECTORY.0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED, None).map(Handle::new).ok()?
        };
        let mut d = Dir { handle, event: Handle::event(true).ok()?, over: Box::default(), buffer: Box::new([0; 1024]), reading: false };
        d.read().then_some(d)
    }
    fn read(&mut self) -> bool {
        *self.over = OVERLAPPED { hEvent: self.event.get(), ..Default::default() };
        // SAFETY: the buffer and OVERLAPPED are boxed and outlive the read (`drop` cancels and waits).
        self.reading = unsafe {
            ReadDirectoryChangesW(self.handle.get(), self.buffer.as_mut_ptr() as _, size_of_val(&*self.buffer) as u32, false,
                FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE, None, Some(&mut *self.over), None).is_ok()
        };
        self.reading
    }
    /// The apps whose files changed, and the next read begun. None: the folder is gone. An overflow tells no names: `all` is set.
    fn take(&mut self, all: &mut bool) -> Option<Vec<u32>> {
        let mut n = 0;
        let done = unsafe { GetOverlappedResult(self.handle.get(), &*self.over, &mut n, true) };
        self.reading = false;
        done.ok()?;
        *all = n == 0;
        // SAFETY: `n` bytes of the buffer were written.
        let bytes = unsafe { std::slice::from_raw_parts(self.buffer.as_ptr() as *const u8, (n as usize).min(size_of_val(&*self.buffer))) };
        let apps = names(bytes).iter().filter_map(|n| app_of(n)).collect();
        self.read().then_some(apps)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        if !self.reading { return; }
        let mut n = 0;
        unsafe { let _ = CancelIoEx(self.handle.get(), Some(&*self.over)); let _ = GetOverlappedResult(self.handle.get(), &*self.over, &mut n, true); }
    }
}
/// The names in a FILE_NOTIFY_INFORMATION list.
fn names(b: &[u8]) -> Vec<String> {
    let (mut all, mut at) = (vec![], 0);
    let u32_at = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    while let (Some(next), Some(len)) = (u32_at(at), u32_at(at + offset_of!(FILE_NOTIFY_INFORMATION, FileNameLength))) {
        let from = at + offset_of!(FILE_NOTIFY_INFORMATION, FileName);
        let Some(name) = b.get(from..from + len) else { break };
        all.push(String::from_utf16_lossy(&name.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()));
        if next == 0 { break; }
        at += next;
    }
    all
}
/// "UserGameStats_<account>_<app>.bin", also while it is swapped in under a longer name.
fn app_of(name: &str) -> Option<u32> {
    let (_, app) = name.to_ascii_lowercase().strip_prefix("usergamestats_")?.split_once('_').map(|(a, b)| (a.to_string(), b.to_string()))?;
    app.split('.').next()?.parse().ok()
}

impl Eyes {
    fn new(steam: &Path) -> Result<Eyes> {
        let folder = stats_folder(steam);
        let mut key = HKEY::default();
        let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(steam::KEY).as_ptr()), None, KEY_NOTIFY | KEY_QUERY_VALUE, &mut key).is_ok() };
        let mut eyes = Eyes { dir: Dir::open(&folder), folder, key: None };
        if opened { eyes.key = Some((key, Handle::event(false)?)); eyes.ask_key(); }
        Ok(eyes)
    }
    fn ask_key(&self) { if let Some((k, e)) = &self.key { unsafe { let _ = RegNotifyChangeKeyValue(*k, false, REG_NOTIFY_CHANGE_LAST_SET, Some(e.get()), true); } } }

    /// Sleeps until something changed and was then left alone for a moment; None: stopped.
    fn wait(&mut self, stop: &Handle) -> Option<Woke> {
        let mut woke = Woke::default();
        loop {
            let mut on = vec![stop.get()];
            if let Some((_, e)) = &self.key { on.push(e.get()); }
            let dir_at = on.len();
            if let Some(d) = &self.dir { on.push(d.event.get()); }
            // Nothing pending: asleep for as long as it takes.
            let pending = woke.running || !woke.apps.is_empty();
            let r = unsafe { WaitForMultipleObjects(&on, false, if pending { SETTLE.as_millis() as u32 } else { INFINITE }) };
            if r == WAIT_TIMEOUT { return Some(woke); }
            match r.0.wrapping_sub(WAIT_OBJECT_0.0) as usize {
                0 => return None,
                i if i == dir_at => {
                    let mut all = false;
                    match self.dir.as_mut().and_then(|d| d.take(&mut all)) { Some(apps) => woke.apps.extend(apps), None => self.dir = None }
                    woke.running |= all;
                }
                i if i < on.len() => {
                    self.ask_key();
                    woke.running = true;
                    // Steam made its folder since (its first game), or made it anew.
                    if self.dir.is_none() { self.dir = Dir::open(&self.folder); }
                }
                _ => { warn!("trophies: the wait failed: {}", windows::core::Error::from_thread()); return None; }
            }
        }
    }
}
impl Drop for Eyes { fn drop(&mut self) { if let Some((k, _)) = &self.key { unsafe { let _ = RegCloseKey(*k); } } } }

/// What the running game had at the last look: a new one is what is there now and was not.
#[derive(Default)]
struct Known { app: u32, account: u32, had: Option<Unlocked> }
impl Known {
    /// Another game runs: what it has already is read now, so its first unlock is told from those. None runs: the last one's is
    /// kept, as Steam may write a game's file just after it ended.
    fn game_changed(&mut self, p: &Place) {
        let app = (p.running)();
        if app == 0 || app == self.app { return; }
        let account = (p.account)();
        *self = Known { app, account, had: Unlocked::read(&state_file(&p.steam, account, app)) };
    }
    /// The cards for what is new in a game's file.
    fn look(&mut self, p: &Place, app: u32) -> Vec<Card> {
        let account = (p.account)();
        let file = state_file(&p.steam, account, app);
        let now = (0..TRIES).find_map(|i| { if i > 0 { std::thread::sleep(SETTLE); } Unlocked::read(&file) });
        let Some(now) = now else { return vec![] };
        let had = if (self.app, self.account) == (app, account) { self.had.take() } else { None };
        *self = Known { app, account, had: Some(now.clone()) };
        if had.as_ref() == Some(&now) { return vec![]; }
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // Without an earlier look only Steam's time tells a new one.
        let fresh = |time: u32| if time == 0 { had.is_some() } else { (time as u64).abs_diff(clock) <= FRESH };
        let is_new = |at: &(u32, u32), time: u32| had.as_ref().is_none_or(|h| !h.0.contains_key(at)) && fresh(time);
        // Bits of ordinary stats are in there too, so the schema is read only when something may be new, and tells.
        if !now.0.iter().any(|(at, time)| is_new(at, *time)) { return vec![]; }
        let Some(schema) = Schema::read(&p.steam, app, &steam::language()) else { return vec![] };
        let new: Vec<&Entry> = schema.entries.iter().filter(|e| now.has(e).is_some_and(|time| is_new(&e.at, time))).collect();
        if new.is_empty() { return vec![]; }
        let shares = steam::shares(&p.steam, account, app);
        let mut cards: Vec<Card> = new.iter().map(|e| {
            let (mut percent, mut icon) = (shares.get(&e.api).copied(), steam::icon(app, &e.icon, false));
            if percent.is_none() || icon.is_none() {
                match (p.details)(app, &e.api) { Some(l) => { percent = l.percent.or(percent); icon = icon.or(l.icon); } None => info!("trophies: Steam said nothing more of {}", e.api) }
            }
            Card { title: t("trophy.earned"), text: if e.name.is_empty() { e.api.clone() } else { e.name.clone() }, description: e.description.clone(), icon, tier: Tier::of(percent), app, percent }
        }).collect();
        if schema.entries.len() > 1 && schema.entries.iter().all(|e| now.has(e).is_some()) {
            cards.push(Card::platinum(app, steam::game_name(&p.steam, app).unwrap_or(schema.name)));
        }
        cards
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steam::schema::schema_file;
    use crate::steam::schema::tests::{schema, state};
    use crate::util::temp;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc::channel;

    fn place(steam: &Path, running: Arc<AtomicU32>) -> Place {
        std::fs::create_dir_all(stats_folder(steam)).unwrap();
        std::fs::write(schema_file(steam, 480), schema(false)).unwrap();
        Place {
            steam: steam.into(), account: Box::new(|| 7), running: Box::new(move || running.load(Ordering::SeqCst)),
            details: Box::new(|_, api| Some(Line { api: Some(api.into()), percent: Some(if api == "ACH_50" { 5.0 } else { 50.0 }), icon: Some("i.png".into()) })),
        }
    }
    fn now() -> u32 { SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as u32 }

    #[test]
    fn an_unlock_is_told_once_and_an_old_one_never() {
        let steam = temp("watch");
        let p = place(&steam, Arc::new(AtomicU32::new(480)));
        let file = state_file(&steam, 7, 480);
        let mut k = Known::default();
        let mut look = |has: &[(u32, u32)]| { std::fs::write(&file, state(has)).unwrap(); k.look(&p, 480) };
        assert_eq!(look(&[(0, 1_500_000_000)]), [], "had for years, never seen here before");
        let c = look(&[(0, 1_500_000_000), (1, now()), (2, 1_600_000_000)]);
        assert_eq!((c.len(), c[0].text.as_str(), c[0].tier, c[0].icon.clone()), (1, "ACH_50", Tier::Gold, Some("i.png".into())), "the new one alone; another PC's old one came along");
        assert_eq!(look(&[(0, 1_500_000_000), (1, now()), (2, 1_600_000_000)]), []);
        assert_eq!(look(&[(0, 1_500_000_000), (1, now()), (2, 1_600_000_000), (5, 0)]).len(), 1, "no time said, but not there a moment ago");
        let all = look(&[(0, 1), (1, 1), (2, 1), (3, 1), (4, now()), (5, 1)]);
        assert_eq!((all.len(), all[1].tier, all[1].text.as_str()), (2, Tier::Platinum, "Test Game"), "the last one, then the platinum");
        assert_eq!(k.look(&p, 999), [], "a game with no files");
    }
    #[test]
    fn windows_wakes_it_when_steam_writes_the_file() {
        let steam = temp("watch-live");
        let p = place(&steam, Arc::new(AtomicU32::new(480)));
        let file = state_file(&steam, 7, 480);
        std::fs::write(&file, state(&[(0, 1_500_000_000)])).unwrap();
        let (tx, rx) = channel();
        let w = Watcher::start_at(p, move |c| { let _ = tx.send(c); }).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        // As Steam may: cut short first, then whole.
        let whole = state(&[(0, 1_500_000_000), (5, now())]);
        std::fs::write(&file, &whole[..9]).unwrap();
        std::thread::sleep(Duration::from_millis(250));
        std::fs::write(&file, &whole).unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap().text, "ACH_PLAIN");
        assert!(rx.recv_timeout(Duration::from_millis(600)).is_err(), "once");
        let ending = std::time::Instant::now();
        drop(w);
        assert!(ending.elapsed() < Duration::from_secs(2) && rx.recv().is_err(), "its thread is gone");
    }
    #[test]
    fn the_changed_files_names_are_read() {
        let mut b = vec![];
        for (n, last) in [("UserGameStats_7_480.bin", false), ("other.txt", true)] {
            let name: Vec<u8> = n.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let size = (12 + name.len()).next_multiple_of(4);
            b.extend((if last { 0 } else { size as u32 }).to_le_bytes());
            b.extend(3u32.to_le_bytes());
            b.extend((name.len() as u32).to_le_bytes());
            let end = b.len() - 12 + size;
            b.extend(name);
            b.resize(end, 0);
        }
        assert_eq!(names(&b), ["UserGameStats_7_480.bin", "other.txt"]);
        for cut in 0..b.len() { names(&b[..cut]); }
        assert_eq!((app_of("UserGameStats_7_480.bin"), app_of("usergamestats_7_480.bin.tmp"), app_of("UserGameStatsSchema_480.bin")), (Some(480), Some(480), None));
    }
}
