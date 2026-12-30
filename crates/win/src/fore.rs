//! The window in front and the program it belongs to.
use super::from_wide;
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PWSTR;

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub hwnd: isize,
    pub pid: u32,
    /// The program's name without ".exe".
    pub exe: String,
    /// Its file, or None when Windows keeps it (a game its anti-cheat guards).
    pub path: Option<PathBuf>,
    pub class: String,
    pub title: String,
    /// The window covers its whole screen.
    pub full_screen: bool,
}

pub fn front() -> Option<App> {
    let h = unsafe { GetForegroundWindow() };
    if h.is_invalid() { None } else { of_window(h) }
}
pub fn of_window(h: HWND) -> Option<App> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); }
    if pid == 0 { return None; }
    let path = path_of(pid);
    let exe = path.as_ref().and_then(|p| p.file_stem()).map(|s| s.to_string_lossy().into_owned()).or_else(|| name_of(pid)).unwrap_or_default();
    let mut b = [0u16; 256];
    let class = unsafe { let n = GetClassNameW(h, &mut b); String::from_utf16_lossy(&b[..n as usize]) };
    let title = unsafe { let n = GetWindowTextW(h, &mut b); String::from_utf16_lossy(&b[..n as usize]) };
    Some(App { hwnd: h.0 as isize, pid, exe, path, class, title, full_screen: covers_screen(h) })
}
pub fn covers_screen(h: HWND) -> bool {
    unsafe {
        let (mut r, mut m) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
        GetWindowRect(h, &mut r).is_ok() && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m).as_bool()
            && r.left <= m.rcMonitor.left && r.top <= m.rcMonitor.top && r.right >= m.rcMonitor.right && r.bottom >= m.rcMonitor.bottom
    }
}
pub fn path_of(pid: u32) -> Option<PathBuf> {
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let (mut b, mut n) = ([0u16; 1024], 1024u32);
        let ok = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).is_ok();
        let _ = CloseHandle(p);
        ok.then(|| PathBuf::from(String::from_utf16_lossy(&b[..n as usize])))
    }
}
/// Every process: its id, its parent's and its program's name without ".exe".
pub fn processes() -> Vec<(u32, u32, String)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut all = vec![];
    unsafe {
        let Ok(s) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return all };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(s, &mut e).is_ok();
        while ok {
            let n = from_wide(&e.szExeFile);
            all.push((e.th32ProcessID, e.th32ParentProcessID, n.strip_suffix(".exe").map(String::from).unwrap_or(n)));
            ok = Process32NextW(s, &mut e).is_ok();
        }
        let _ = CloseHandle(s);
    }
    all
}
fn name_of(pid: u32) -> Option<String> { processes().into_iter().find(|p| p.0 == pid).map(|p| p.2) }
