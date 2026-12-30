//! Game colours: while a listed game is in front, the graphics driver's colour level of its screen goes up; the screen's own level
//! goes back when another window comes to the front there, when the game ends, when the list changes and when Rune ends. The
//! game is never touched. A note holds each changed screen's own level until it is back, so a crash is put right at the next start.
//! vibranceGUI running: Rune steps aside. Nothing polls: the caller tells of windows, Windows tells of a game's end.
mod amd;
mod nvidia;

use crate::util::{Handle, write_whole};
use rune_core::{info, paths, settings, warn};
use rune_win::fore;
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;

/// 50 is the screen's own colours, 100 the driver's most.
pub const OFF: u32 = 50;
pub const MOST: u32 = 100;
const OTHER_TOOL: &str = "vibranceGUI";

/// A screen's level as its driver gives it: now, the driver's own middle, and its most.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Level { pub now: i32, pub default: i32, pub most: i32 }
impl Level {
    /// The driver's level for a percent of 50 to 100.
    pub fn at(self, percent: u32) -> i32 { self.default + ((self.most - self.default) as f64 * saturation(percent)).round_ties_even() as i32 }
}
/// How much colour a level adds to a recording: none at 50 %, twice the colour (1) at 100 %.
pub fn saturation(percent: u32) -> f64 { (percent.clamp(OFF, MOST) - OFF) as f64 / (MOST - OFF) as f64 }
/// That as a matrix for RGB (rows give red, green, blue): each colour moved away from its grey. A video processor's saturation of
/// 1 + `saturation` does the same on the way to NV12.
pub fn matrix(saturation: f64) -> [[f32; 3]; 3] {
    let s = saturation as f32;
    std::array::from_fn(|row| std::array::from_fn(|col| [0.299, 0.587, 0.114][col] * -s + if row == col { 1.0 + s } else { 0.0 }))
}

/// The drivers' colour setting of each screen, by its device ("\\.\DISPLAY1").
trait Screens {
    /// None: the screen has none (Intel, an NVIDIA laptop's own panel, no driver).
    fn read(&mut self, device: &str) -> Option<Level>;
    fn write(&mut self, device: &str, level: i32) -> bool;
    /// The screens changed: they are looked up again.
    fn forget(&mut self);
}
/// The real ones, each driver's library loaded at the first use only.
#[derive(Default)]
struct Drivers { found: Option<(Option<nvidia::Nvidia>, Option<amd::Amd>)> }
impl Drivers {
    fn get(&mut self) -> &mut (Option<nvidia::Nvidia>, Option<amd::Amd>) {
        self.found.get_or_insert_with(|| {
            let both = (nvidia::Nvidia::load(), amd::Amd::load());
            info!("game colours: NVIDIA {}, AMD {}", both.0.is_some(), both.1.is_some());
            both
        })
    }
}
impl Screens for Drivers {
    fn read(&mut self, device: &str) -> Option<Level> { let (n, a) = self.get(); n.as_mut().and_then(|n| n.read(device)).or_else(|| a.as_mut()?.read(device)) }
    fn write(&mut self, device: &str, level: i32) -> bool { let (n, a) = self.get(); n.as_mut().is_some_and(|n| n.write(device, level)) || a.as_mut().is_some_and(|a| a.write(device, level)) }
    fn forget(&mut self) { if let Some((n, a)) = &mut self.found { if let Some(n) = n { n.forget(); } if let Some(a) = a { a.forget(); } } }
}

/// A screen whose level is up: its own level (what goes back) and the game it is up for.
struct Up { device: String, own: i32, pid: u32, exe: String }

/// The rules, apart from Windows.
struct Rules<S: Screens> {
    screens: S,
    note: PathBuf,
    /// Exe names in lower case, and their percent.
    games: Vec<(String, u32)>,
    on_recording: bool,
    up: Vec<Up>,
    /// Screens without a colour setting, told once each.
    none: HashSet<String>,
}
impl<S: Screens> Rules<S> {
    fn new(screens: S, note: PathBuf) -> Self {
        let mut r = Rules { screens, note, games: vec![], on_recording: false, up: vec![], none: HashSet::new() };
        r.restore_leftovers();
        r
    }
    fn percent(&self, exe: &str) -> Option<u32> { self.games.iter().find(|g| g.0 == exe).map(|g| g.1) }
    fn recording(&self) -> f64 { if self.on_recording { self.up.first().and_then(|u| self.percent(&u.exe)).map_or(0.0, saturation) } else { 0.0 } }

    fn configure(&mut self, s: &settings::Colours) {
        self.games.clear();
        for g in &s.games {
            let exe = plain(&g.exe);
            if g.level > OFF && self.percent(&exe).is_none() { self.games.push((exe, g.level.min(MOST))); }
        }
        self.on_recording = s.on_recording;
        for i in (0..self.up.len()).rev() {
            match self.percent(&self.up[i].exe) {
                None => self.restore(i, "its game is no longer listed"),
                // A moved slider shows at once.
                Some(p) => { let device = self.up[i].device.clone(); if let Some(l) = self.screens.read(&device) && l.now != l.at(p) { self.screens.write(&device, l.at(p)); } }
            }
        }
    }
    /// A window came to the front on a screen. `other_tool`: vibranceGUI runs (asked only when there is something to do).
    fn front(&mut self, pid: u32, exe: &str, device: &str, other_tool: &dyn Fn() -> bool) {
        let exe = plain(exe);
        let percent = self.percent(&exe);
        if device.is_empty() || (self.up.is_empty() && percent.is_none()) { return; }
        if other_tool() {
            for i in (0..self.up.len()).rev() { self.restore(i, "vibranceGUI runs"); }
            return;
        }
        for i in (0..self.up.len()).rev() {
            let (game, here) = (self.up[i].exe == exe, self.up[i].device == device);
            if game && here { self.up[i].pid = pid; } else if game || here { self.restore(i, if game { "its game moved to another screen" } else { "another window is in front" }); }
        }
        if let Some(p) = percent && !self.up.iter().any(|u| u.device == device) { self.raise(device, pid, exe, p); }
    }
    fn ended(&mut self, pid: u32) { for i in (0..self.up.len()).rev() { if self.up[i].pid == pid { self.restore(i, "its game ended"); } } }

    /// Screens were plugged or the PC woke: a driver may have put its own level back. One that is gone is let go.
    fn screens_changed(&mut self) {
        self.screens.forget();
        self.none.clear();
        let before = self.up.len();
        for i in (0..before).rev() {
            let (device, percent) = (self.up[i].device.clone(), self.percent(&self.up[i].exe));
            match (self.screens.read(&device), percent) { (Some(l), Some(p)) => { self.screens.write(&device, l.at(p)); } _ => { self.up.remove(i); } }
        }
        if self.up.len() != before { self.save_note(); }
    }
    fn raise(&mut self, device: &str, pid: u32, exe: String, percent: u32) {
        let Some(level) = self.screens.read(device) else {
            if self.none.insert(device.into()) { info!("game colours: {device} has no colour setting Rune can change"); }
            return;
        };
        // The note first: a crash right after the change still gives the level back. Without one, nothing is changed.
        self.up.push(Up { device: device.into(), own: level.now, pid, exe });
        if !self.save_note() || !self.screens.write(device, level.at(percent)) {
            self.up.pop();
            self.save_note();
            warn!("game colours: {device} could not be given a new level");
        }
    }
    fn restore(&mut self, i: usize, why: &str) {
        let u = self.up.remove(i);
        let back = self.screens.write(&u.device, u.own);
        self.save_note();
        info!("game colours: {} back to its own level ({why}){}", u.device, if back { "" } else { ": refused" });
    }
    fn restore_all(&mut self) { for i in (0..self.up.len()).rev() { self.restore(i, "Rune ends"); } }

    /// One "device|level" a line; no file when no level is up.
    fn save_note(&self) -> bool {
        if self.up.is_empty() { let _ = std::fs::remove_file(&self.note); return true; }
        let text: String = self.up.iter().map(|u| format!("{}|{}\r\n", u.device, u.own)).collect();
        if let Some(f) = self.note.parent() { let _ = std::fs::create_dir_all(f); }
        write_whole(&self.note, text.as_bytes()).inspect_err(|e| warn!("game colours: the restore note: {e}")).is_ok()
    }
    /// The last run ended with a level up: the screen's own goes back now.
    fn restore_leftovers(&mut self) {
        let Ok(text) = std::fs::read_to_string(&self.note) else { return };
        for (device, level) in text.lines().filter_map(|l| l.split_once('|')).filter_map(|(d, l)| Some((d, l.trim().parse::<i32>().ok()?))) {
            let back = self.screens.read(device).is_some_and(|l| level <= l.most) && self.screens.write(device, level);
            info!("game colours: {device} given its own level back after the last run: {back}");
        }
        let _ = std::fs::remove_file(&self.note);
    }
}
fn plain(exe: &str) -> String { let e = exe.trim().to_lowercase(); e.strip_suffix(".exe").map(String::from).unwrap_or(e) }

struct Shared {
    rules: Rules<Drivers>,
    /// The process waited for, and what ends that wait.
    watched: Option<(u32, Arc<Handle>)>,
    told: f64,
}

type OnLook = Arc<dyn Fn(f64) + Send + Sync>;
/// The engine's game colours. Dropping it gives every screen its own level back.
pub struct Vibrance { shared: Arc<Mutex<Shared>>, on_look: OnLook }
fn lock(m: &Mutex<Shared>) -> MutexGuard<'_, Shared> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Vibrance {
    /// Puts right what a crash left (the drivers are loaded only then, or at the first listed game). `on_look`: the recording's
    /// colours changed, as `saturation` (0: none); it may be called from another thread.
    pub fn start(on_look: impl Fn(f64) + Send + Sync + 'static) -> Vibrance {
        let rules = Rules::new(Drivers::default(), paths::local().join("colours-restore.txt"));
        Vibrance { shared: Arc::new(Mutex::new(Shared { rules, watched: None, told: 0.0 })), on_look: Arc::new(on_look) }
    }
    /// The settings, at start and whenever they change. True: a game is listed, so `front` wants every foreground change (and the
    /// window in front now); false: it needs none.
    pub fn configure(&self, s: &settings::Colours) -> bool { self.change(|r| { r.configure(s); !r.games.is_empty() }) }
    /// This window came to the front.
    pub fn front(&self, app: &fore::App) {
        // Every window switch comes here: no look at the screen when there is nothing to do.
        self.change(|r| if !r.up.is_empty() || r.percent(&plain(&app.exe)).is_some() {
            r.front(app.pid, &app.exe, &device_of(app.hwnd), &|| fore::processes().iter().any(|p| p.2.eq_ignore_ascii_case(OTHER_TOOL)));
        });
    }
    /// WM_DISPLAYCHANGE, or the PC woke.
    pub fn screens_changed(&self) { self.change(|r| r.screens_changed()) }
    /// The colour the recording gets now, as `saturation`; 0 unless the settings say recordings get it.
    pub fn recording(&self) -> f64 { lock(&self.shared).rules.recording() }

    fn change<T>(&self, act: impl FnOnce(&mut Rules<Drivers>) -> T) -> T {
        let mut s = lock(&self.shared);
        let out = act(&mut s.rules);
        let pid = s.rules.up.first().map(|u| u.pid);
        if s.watched.as_ref().map(|w| w.0) != pid {
            if let Some((_, end)) = s.watched.take() { end.set(); }
            s.watched = pid.and_then(|p| Some((p, watch(p, self.shared.clone(), self.on_look.clone())?)));
        }
        tell(s, &self.on_look);
        out
    }
}
impl Drop for Vibrance { fn drop(&mut self) { self.change(|r| r.restore_all()) } }

/// Tells a changed look, outside the lock.
fn tell(mut s: MutexGuard<Shared>, on_look: &OnLook) {
    let look = s.rules.recording();
    let changed = look != s.told;
    s.told = look;
    drop(s);
    if changed { on_look(look); }
}
/// One sleeping thread while a level is up: a game that ends with nothing else coming to the front gives the level back too. None:
/// Windows does not let this process be waited for (an anti-cheat); the next window in front does it then.
fn watch(pid: u32, shared: Arc<Mutex<Shared>>, on_look: OnLook) -> Option<Arc<Handle>> {
    let game = Handle::new(unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok()? });
    let end = Arc::new(Handle::event(true).ok()?);
    let theirs = end.clone();
    std::thread::Builder::new().name("colours".into()).stack_size(128 << 10).spawn(move || {
        if unsafe { WaitForMultipleObjects(&[theirs.get(), game.get()], false, INFINITE) }.0 != WAIT_OBJECT_0.0 + 1 { return; }
        let mut s = lock(&shared);
        if !s.watched.as_ref().is_some_and(|w| Arc::ptr_eq(&w.1, &theirs)) { return; }
        s.watched = None;
        s.rules.ended(pid);
        tell(s, &on_look);
    }).ok()?;
    Some(end)
}
/// The device name of the screen a window is on.
fn device_of(hwnd: isize) -> String {
    name_of(unsafe { MonitorFromWindow(HWND(hwnd as _), MONITOR_DEFAULTTONEAREST) })
}
fn name_of(screen: HMONITOR) -> String {
    let mut m = MONITORINFOEXW::default();
    m.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: cbSize says the larger structure is there to fill.
    if unsafe { GetMonitorInfoW(screen, &mut m as *mut _ as *mut MONITORINFO) }.as_bool() { rune_win::from_wide(&m.szDevice) } else { String::new() }
}
/// Whether any screen has a colour setting Rune can change, for the settings page. Loads the drivers' libraries: call it once.
pub fn supported() -> bool {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, all: LPARAM) -> windows::core::BOOL {
        // SAFETY: `all` is the list below, alive for the whole call.
        unsafe { (*(all.0 as *mut Vec<HMONITOR>)).push(m); }
        true.into()
    }
    let mut screens: Vec<HMONITOR> = vec![];
    unsafe { let _ = EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut screens as *mut _ as isize)); }
    let mut drivers = Drivers::default();
    screens.into_iter().any(|s| drivers.read(&name_of(s)).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::temp;
    use std::collections::HashMap;

    const D1: &str = r"\\.\DISPLAY1";
    const D2: &str = r"\\.\DISPLAY2";
    /// Two NVIDIA screens (0 to 63, the first one's own level 10) and a laptop's own panel with no colour setting.
    #[derive(Clone)]
    struct Fake { level: HashMap<String, i32>, writes: u32, reads: u32, forgets: u32 }
    impl Screens for Fake {
        fn read(&mut self, d: &str) -> Option<Level> { self.reads += 1; self.level.get(d).map(|l| Level { now: *l, default: 0, most: 63 }) }
        fn write(&mut self, d: &str, l: i32) -> bool { self.writes += 1; self.level.get_mut(d).map(|x| *x = l).is_some() }
        fn forget(&mut self) { self.forgets += 1; }
    }
    fn list(games: &[(&str, u32)], on_recording: bool) -> settings::Colours {
        settings::Colours { games: games.iter().map(|(e, l)| settings::GameColour { exe: e.to_string(), level: *l, ..Default::default() }).collect(), on_recording, ..Default::default() }
    }
    fn rig(games: &[(&str, u32)]) -> Rules<Fake> {
        let mut r = Rules::new(Fake { level: HashMap::from([(D1.into(), 10), (D2.into(), 0)]), writes: 0, reads: 0, forgets: 0 }, temp("colours").join("note.txt"));
        r.configure(&list(games, false));
        r
    }
    impl Rules<Fake> {
        fn go(&mut self, pid: u32, exe: &str, d: &str) { self.front(pid, exe, d, &|| false) }
        fn at(&self, d: &str) -> i32 { self.screens.level[d] }
    }

    #[test]
    fn levels_map_from_the_screens_own_to_the_drivers_most() {
        let nvidia = Level { now: 5, default: 0, most: 63 };
        let amd = Level { now: 100, default: 100, most: 200 };
        assert_eq!((nvidia.at(50), nvidia.at(75), amd.at(100), amd.at(75)), (0, 32, 200, 150));
        assert_eq!((saturation(50), saturation(100), saturation(0), saturation(900)), (0.0, 1.0, 0.0, 1.0));
        assert_eq!(matrix(0.0), [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
        for row in matrix(1.0) { assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-6, "grey stays grey"); }
        assert!((matrix(1.0)[0][0] - 1.701).abs() < 1e-6);
    }
    #[test]
    fn nothing_listed_touches_no_screen() {
        let mut r = rig(&[("off", 50)]);
        r.go(1, "off", D1);
        assert_eq!((r.games.len(), r.screens.reads, r.screens.writes), (0, 0, 0));
    }
    #[test]
    fn a_listed_game_in_front_raises_its_screen_and_its_own_level_goes_back() {
        let mut r = rig(&[("r5apex.exe", 75), ("R5Apex", 100)]);
        r.screens.level.insert(D1.into(), 21);
        r.go(300, "R5APEX", D1);
        assert_eq!((r.at(D1), std::fs::read_to_string(&r.note).unwrap().trim()), (32, r"\\.\DISPLAY1|21"));
        r.go(200, "Discord", D2);
        assert_eq!((r.at(D1), r.at(D2)), (32, 0), "a window on another screen keeps it");
        r.go(200, "Discord", D1);
        assert!(r.at(D1) == 21 && !r.note.exists(), "the level read before, not the driver's 0");
        r.go(300, "r5apex", D1);
        r.go(300, "r5apex", D2);
        assert_eq!((r.at(D1), r.at(D2)), (21, 32), "the game moved");
        r.ended(299);
        assert_eq!(r.at(D2), 32);
        r.ended(300);
        assert_eq!(r.at(D2), 0);
        r.go(301, "r5apex", D1);
        r.configure(&list(&[("r5apex", 100)], false));
        assert_eq!(r.at(D1), 63, "a moved slider shows at once");
        r.configure(&list(&[], false));
        assert_eq!(r.at(D1), 21);
        r.configure(&list(&[("r5apex", 100)], false));
        r.go(301, "r5apex", D1);
        r.restore_all();
        assert_eq!(r.at(D1), 21);
    }
    #[test]
    fn a_crash_note_gives_the_level_back_at_the_next_start() {
        let mut r = rig(&[("r5apex", 100)]);
        r.go(300, "r5apex", D1);
        let next = Rules::new(r.screens.clone(), r.note.clone());
        assert!(next.screens.level[D1] == 10 && !next.note.exists());
    }
    #[test]
    fn vibrancegui_running_means_rune_steps_aside() {
        let mut r = rig(&[("r5apex", 100)]);
        r.front(300, "r5apex", D1, &|| true);
        assert_eq!(r.screens.writes, 0);
        r.go(300, "r5apex", D1);
        r.front(300, "r5apex", D1, &|| true);
        assert_eq!((r.at(D1), r.screens.writes), (10, 2), "its own level back once");
        r.front(200, "Discord", D1, &|| panic!("nothing to do: the process list is not read"));
    }
    #[test]
    fn a_panel_without_a_colour_setting_is_skipped() {
        let mut r = rig(&[("r5apex", 100)]);
        r.go(300, "r5apex", r"\\.\DISPLAY3");
        assert!(r.screens.writes == 0 && !r.note.exists());
    }
    #[test]
    fn changed_screens_are_looked_up_again() {
        let mut r = rig(&[("r5apex", 100)]);
        r.go(300, "r5apex", D1);
        r.screens.level.insert(D1.into(), 10);
        r.screens_changed();
        assert_eq!((r.screens.forgets, r.at(D1)), (1, 63));
        r.screens.level.remove(D1);
        r.screens_changed();
        assert!(r.up.is_empty() && !r.note.exists(), "one that is gone is let go");
    }
    #[test]
    fn the_recordings_colours_follow_the_raised_screen() {
        let mut r = rig(&[]);
        r.configure(&list(&[("r5apex", 75)], true));
        assert_eq!(r.recording(), 0.0);
        r.go(300, "r5apex", D1);
        assert_eq!(r.recording(), 0.5);
        r.configure(&list(&[("r5apex", 75)], false));
        assert_eq!(r.recording(), 0.0);
    }
    #[test]
    fn a_game_that_ends_is_noticed_by_windows() {
        let mut game = std::process::Command::new("cmd.exe").args(["/c", "pause"]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).spawn().unwrap();
        let v = Vibrance { shared: Arc::new(Mutex::new(Shared { rules: Rules::new(Drivers::default(), temp("ends").join("n.txt")), watched: None, told: 0.0 })), on_look: Arc::new(|_| {}) };
        // Up as if a driver had taken it (there is none here to write to).
        v.change(|r| r.up.push(Up { device: D1.into(), own: 0, pid: game.id(), exe: "cmd".into() }));
        assert!(lock(&v.shared).watched.is_some());
        game.kill().unwrap();
        let _ = game.wait();
        for _ in 0..100 { if lock(&v.shared).rules.up.is_empty() { return; } std::thread::sleep(std::time::Duration::from_millis(50)); }
        panic!("still up");
    }
}
