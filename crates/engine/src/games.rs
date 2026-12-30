//! Which game is played now, told by Windows as windows come to the front: nothing is looked at in between.
use rune_core::games::{self, Detector, Disk, Kind};
use rune_core::info;
use rune_core::names;
use rune_core::packet::{SECOND, Ticks};
use rune_win::fore::{self, App};
use rune_win::{from_wide, now, wide};
use std::path::{Path, PathBuf};
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, PWSTR, s, w};

/// A game out of the front this long is no longer played.
pub const GRACE: Ticks = 15 * SECOND;

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub pid: u32,
    pub hwnd: isize,
    pub exe: String,
    pub path: Option<PathBuf>,
    /// The name of its clips' folder.
    pub name: String,
}

pub struct Games {
    detector: Detector<Disk>,
    /// The game played now, in front or left a moment ago.
    pub now: Option<Game>,
    left: Option<Ticks>,
    /// The last one, and when it was last in front.
    last: Option<(Game, Ticks)>,
    front: Option<App>,
    front_name: Option<(isize, u32, String)>,
}

pub fn install_folder(exe: &Path) -> Option<PathBuf> { games::install_folder(exe.to_str()?).map(PathBuf::from) }

fn is_self(a: &App) -> bool { a.pid == std::process::id() || a.exe.eq_ignore_ascii_case("RuneRecorder") || a.exe.eq_ignore_ascii_case("RuneStudio") }
/// Fills its screen as a game does: a maximized window with its title bar does too where the taskbar hides itself.
fn fills(a: &App) -> bool {
    let h = HWND(a.hwnd as _);
    let framed = unsafe { IsZoomed(h).as_bool() && GetWindowLongW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 };
    a.full_screen && !framed && !matches!(a.class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd")
}

impl Games {
    pub fn new() -> Games {
        let mut disk = Disk::default();
        disk.set_listed(windows_games());
        Games { detector: Detector::new(disk), now: None, left: None, last: None, front: None, front_name: None }
    }
    /// The window in front changed, or may fill its screen now. True: another game is played, or none.
    pub fn look(&mut self) -> bool {
        let t = now();
        self.front = fore::front();
        let Some(a) = self.front.clone() else { return self.leave(t) };
        // The recorder's own window, and a game's overlay, leave things as they are.
        if is_self(&a) { return self.now.is_some() && self.leave(t); }
        let mut kind = self.detector.kind(&a.exe, a.path.as_deref(), Some(&a.class));
        let full = fills(&a);
        if kind == Kind::Unknown && full {
            // Windows may have listed it since.
            self.detector.look_mut().set_listed(windows_games());
            kind = self.detector.kind(&a.exe, a.path.as_deref(), Some(&a.class));
        }
        if kind == Kind::Overlay && self.now.is_some() { self.left = None; return false; }
        if !games::playing(kind, full) || kind == Kind::Overlay { return self.leave(t); }
        self.left = None;
        let known = self.now.as_ref().is_some_and(|g| g.pid == a.pid);
        if known {
            if let Some(g) = &mut self.now { g.hwnd = a.hwnd; self.last = Some((g.clone(), t)); }
            return false;
        }
        let g = Game { pid: a.pid, hwnd: a.hwnd, exe: a.exe.clone(), path: a.path.clone(), name: folder_name(&a, kind) };
        info!("game: {} ({})", g.exe, g.name);
        self.last = Some((g.clone(), t));
        self.now = Some(g);
        true
    }
    /// Nothing that is a game is in front; the one played is over when that lasts, or at once when it ended.
    fn leave(&mut self, t: Ticks) -> bool {
        let Some(g) = &self.now else { return false };
        let since = *self.left.get_or_insert(t);
        if since == t && let Some(l) = &mut self.last { l.1 = t; }
        if t - since < GRACE && runs(g.pid) { return false; }
        info!("game: {} left", g.exe);
        self.now = None;
        self.left = None;
        true
    }
    /// Another look is due then: a game was left a moment ago.
    pub fn waiting(&self) -> bool { self.left.is_some() }
    pub fn front(&self) -> Option<&App> { self.front.as_ref() }

    /// The folder of a clip of the last `seconds`: the game's in front, else of the one that was within them, else Desktop.
    pub fn folder(&mut self, seconds: u32) -> String {
        if let Some(a) = fore::front().filter(|a| !is_self(a)) {
            let same = self.front_name.as_ref().is_some_and(|f| (f.0, f.1) == (a.hwnd, a.pid));
            if !same {
                let kind = self.detector.kind(&a.exe, a.path.as_deref(), Some(&a.class));
                self.front_name = Some((a.hwnd, a.pid, if games::names_folder(kind, a.path.is_some()) { folder_name(&a, kind) } else { names::DESKTOP.into() }));
            }
            if let Some(f) = &self.front_name && f.2 != names::DESKTOP { return f.2.clone(); }
        }
        match &self.last { Some((g, t)) if self.now.is_some() || now() - t < seconds as Ticks * SECOND => g.name.clone(), _ => names::DESKTOP.into() }
    }
}
fn runs(pid: u32) -> bool {
    unsafe {
        // One Windows keeps closed is taken to run.
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return GetLastError() == ERROR_ACCESS_DENIED };
        let r = WaitForSingleObject(h, 0) == WAIT_TIMEOUT;
        let _ = CloseHandle(h);
        r
    }
}
/// The clip folder of a program by its name without ".exe" (window mode's chosen apps).
pub fn folder_of(a: &App) -> String { folder_name(a, Kind::Game) }

fn folder_name(a: &App, kind: Kind) -> String {
    if kind == Kind::Unknown && a.path.is_some() { return names::DESKTOP.into(); }
    let path = a.path.as_ref().and_then(|p| p.to_str());
    if games::is_emulator(&a.exe) && let Some(args) = arguments(a.pid) && let Some(rom) = names::rom_name(&args, &|f| Path::new(f).is_file()) { return rom; }
    let product = a.path.as_deref().and_then(product);
    names::folder_for(&names::App { exe: &a.exe, path, product: product.as_deref(), title: Some(&a.title).filter(|t| !t.is_empty()).map(|t| t.as_str()) })
}
/// The product name in a program's version information, else its description.
pub fn product(p: &Path) -> Option<String> {
    unsafe {
        let p = wide(p);
        let size = GetFileVersionInfoSizeW(PCWSTR(p.as_ptr()), None);
        if size == 0 { return None; }
        let mut b = vec![0u8; size as usize];
        GetFileVersionInfoW(PCWSTR(p.as_ptr()), None, size, b.as_mut_ptr() as _).ok()?;
        let read = |key: &str| -> Option<Vec<u16>> {
            let (mut at, mut n) = (std::ptr::null_mut(), 0);
            VerQueryValueW(b.as_ptr() as _, PCWSTR(wide(key).as_ptr()), &mut at, &mut n).as_bool().then(|| std::slice::from_raw_parts(at as *const u16, n as usize).to_vec())
        };
        // A list of (language, code page); the number counts bytes there.
        let (mut at, mut n) = (std::ptr::null_mut(), 0);
        let own = if VerQueryValueW(b.as_ptr() as _, w!("\\VarFileInfo\\Translation"), &mut at, &mut n).as_bool() && n >= 4 { let t = std::slice::from_raw_parts(at as *const u16, 2); Some((t[0], t[1])) } else { None };
        ["ProductName", "FileDescription"].iter().find_map(|key| own.into_iter().chain([(0x409, 0x4B0), (0x409, 0x4E4), (0, 0x4B0)]).find_map(|(l, c)| {
            read(&format!("\\StringFileInfo\\{l:04x}{c:04x}\\{key}")).map(|v| from_wide(&v).trim().to_string()).filter(|s| !s.is_empty())
        }))
    }
}
/// The words a process was started with.
fn arguments(pid: u32) -> Option<Vec<String>> {
    type Query = unsafe extern "system" fn(HANDLE, i32, *mut core::ffi::c_void, u32, *mut u32) -> i32;
    const COMMAND_LINE: i32 = 60;
    unsafe {
        let m = windows::Win32::System::LibraryLoader::GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let query: Query = std::mem::transmute(windows::Win32::System::LibraryLoader::GetProcAddress(m, s!("NtQueryInformationProcess"))?);
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        // A UNICODE_STRING (length in bytes, room, a pointer) and its text behind it.
        let mut b = vec![0u64; 8192];
        let mut n = 0;
        let ok = query(h, COMMAND_LINE, b.as_mut_ptr() as _, (b.len() * 8) as u32, &mut n) == 0;
        let _ = CloseHandle(h);
        let length = b[0] as u16 as usize / 2;
        let text = b[1] as usize;
        let (from, to) = (b.as_ptr() as usize, b.as_ptr() as usize + b.len() * 8);
        if !ok || length == 0 || text < from || text + length * 2 > to { return None; }
        let mut line = std::slice::from_raw_parts(text as *const u16, length).to_vec();
        line.push(0);
        let mut count = 0;
        let v = windows::Win32::UI::Shell::CommandLineToArgvW(PCWSTR(line.as_ptr()), &mut count);
        if v.is_null() { return None; }
        let all = (1..count.max(0) as usize).filter_map(|i| (*v.add(i)).to_string().ok()).collect();
        LocalFree(Some(HLOCAL(v as _)));
        Some(all)
    }
}
/// The programs Windows's own game list has.
fn windows_games() -> Vec<String> {
    const LIST: &str = r"System\GameConfigStore\Children";
    let mut all = vec![];
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(LIST).as_ptr()), None, KEY_READ, &mut key).is_err() { return all; }
        for i in 0..4096 {
            let (mut name, mut n) = ([0u16; 256], 256);
            if RegEnumKeyExW(key, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break; }
            all.extend(rune_win::reg::read_string(HKEY_CURRENT_USER, &format!(r"{LIST}\{}", from_wide(&name)), "MatchedExeFullPath"));
        }
        let _ = RegCloseKey(key);
    }
    all
}

/// Window mode: the chosen apps ("title:class:exe") that are open, by their main window. The one in front first, else the
/// one recorded now, else the first in the list.
pub fn chosen_window(apps: &[String], now: Option<isize>) -> Option<App> {
    let exe = |a: &str| { let e = a.rsplit(':').next().unwrap_or("").to_string(); e.strip_suffix(".exe").or(e.strip_suffix(".EXE")).map(String::from).unwrap_or(e) };
    let list: Vec<String> = apps.iter().map(|a| exe(a)).filter(|e| !e.is_empty()).collect();
    if let Some(a) = fore::front() && list.iter().any(|e| e.eq_ignore_ascii_case(&a.exe)) { return Some(a); }
    if let Some(a) = now.filter(|&h| unsafe { IsWindow(Some(HWND(h as _))) }.as_bool()).and_then(|h| fore::of_window(HWND(h as _))).filter(|a| list.iter().any(|e| e.eq_ignore_ascii_case(&a.exe))) { return Some(a); }
    let open = windows();
    list.iter().find_map(|e| open.iter().find(|a| a.exe.eq_ignore_ascii_case(e))).cloned()
}
/// The windows a user sees as apps, the front ones first.
pub fn windows() -> Vec<App> {
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> windows::core::BOOL {
        unsafe {
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let tool = GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            if IsWindowVisible(h).as_bool() && cloaked == 0 && !tool && GetWindowTextLengthW(h) > 0 && GetWindow(h, GW_OWNER).is_err() { (*(out.0 as *mut Vec<HWND>)).push(h); }
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)); }
    v.into_iter().filter_map(fore::of_window).filter(|a| !is_self(a) && !matches!(a.class.as_str(), "Progman" | "WorkerW") && !a.exe.is_empty()).collect()
}
