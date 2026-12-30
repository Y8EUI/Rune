//! Small Windows helpers every program part shares. Nothing here keeps a thread or a timer.
use std::path::PathBuf;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

pub mod cloud;
pub mod crash;
pub mod fore;
pub mod hash;
pub mod http;
pub mod pipe;
pub mod reg;

/// A UTF-16 string with its end, for a call that takes a PCWSTR: `PCWSTR(wide("x").as_ptr())`.
pub fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    s.as_ref().encode_wide().chain([0]).collect()
}
pub fn from_wide(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}
/// COM on this thread: multithreaded for work threads, apartment for windows.
pub fn com(mta: bool) {
    unsafe { let _ = CoInitializeEx(None, if mta { COINIT_MULTITHREADED } else { COINIT_APARTMENTTHREADED }); }
}
/// This Windows's build: 19041 is Windows 10 2004, 22000 the first 11. None: it does not say.
pub fn build() -> Option<u32> {
    static BUILD: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| reg::read_string(windows::Win32::System::Registry::HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|b| b.parse().ok()))
}
/// Windows's display language ("ar-KW").
pub fn locale() -> String {
    let mut b = [0u16; 85];
    unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut b); }
    from_wide(&b)
}
pub fn session() -> u32 {
    let mut s = 0;
    unsafe { let _ = windows::Win32::System::RemoteDesktop::ProcessIdToSessionId(GetCurrentProcessId(), &mut s); }
    s
}
/// Time in 100 ns units on Windows's precise clock: the one clock of every capture and packet.
pub fn now() -> i64 {
    use windows::Win32::System::Performance::*;
    use std::sync::OnceLock;
    static F: OnceLock<i64> = OnceLock::new();
    let f = *F.get_or_init(|| { let mut f = 0; unsafe { let _ = QueryPerformanceFrequency(&mut f); } f.max(1) });
    let mut c = 0;
    unsafe { let _ = QueryPerformanceCounter(&mut c); }
    (c as i128 * 10_000_000 / f as i128) as i64
}
/// This process's memory in bytes: all it asked for alone, and how much of that lies in RAM now (the Task Manager's number).
#[derive(Clone, Copy, Debug, Default)]
pub struct Memory { pub private: u64, pub working: u64 }
pub fn memory() -> Memory {
    use windows::Win32::System::ProcessStatus::*;
    let mut m = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
    unsafe {
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as _, m.cb).as_bool() && m.PrivateWorkingSetSize > 0 { return Memory { private: m.PrivateUsage as u64, working: m.PrivateWorkingSetSize as u64 }; }
        // Before Windows 10 22H2: everything in RAM, shared libraries as well.
        let mut m = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut m as *mut _ as _, m.cb);
        Memory { private: m.PrivateUsage as u64, working: m.WorkingSetSize as u64 }
    }
}
/// Gives Windows back the memory of work that is over: the heaps' reserves, then every page nobody uses now.
pub fn trim() {
    use windows::Win32::System::Memory::{HeapOptimizeResources, HeapSetInformation};
    use windows::Win32::System::SystemServices::{HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, HEAP_OPTIMIZE_RESOURCES_INFORMATION};
    unsafe {
        let all = HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: HEAP_OPTIMIZE_RESOURCES_CURRENT_VERSION, Flags: 0 };
        let _ = HeapSetInformation(None, HeapOptimizeResources, Some(&all as *const _ as _), size_of_val(&all));
        let _ = windows::Win32::System::ProcessStatus::K32EmptyWorkingSet(GetCurrentProcess());
    }
}
fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s.map(PathBuf::from)
    }
}
pub fn videos_folder() -> Option<PathBuf> { known(&FOLDERID_Videos) }
pub fn desktop_folder() -> Option<PathBuf> { known(&FOLDERID_Desktop) }

/// Common start of both programs: the log, the real Videos folder. Call once, first.
pub fn start(name: &str) {
    // No library is looked for in the folder the program was started in (a clip's, a download's).
    unsafe { let _ = windows::Win32::System::LibraryLoader::SetDllDirectoryW(w!("")); }
    rune_core::paths::take_over_first_name();
    rune_core::log::init(name);
    crash::watch();
    if let Some(v) = videos_folder() { let _ = rune_core::settings::KNOWN_VIDEOS.set(v); }
}

/// Holds a named lock while it lives; None: another process has it.
pub struct OnlyOne(HANDLE);
impl OnlyOne {
    pub fn take(name: &str) -> Option<OnlyOne> {
        unsafe {
            let h = CreateMutexW(None, true, PCWSTR(wide(lock_name(name)).as_ptr())).ok()?;
            if GetLastError() == ERROR_ALREADY_EXISTS { let _ = CloseHandle(h); None } else { Some(OnlyOne(h)) }
        }
    }
}
/// Whether a process holds the lock `OnlyOne::take(name)` gives, without taking it.
pub fn is_held(name: &str) -> bool {
    unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(wide(lock_name(name)).as_ptr())) }.map(|h| unsafe { let _ = CloseHandle(h); }).is_ok()
}
fn lock_name(name: &str) -> String { match std::env::var("RUNE_PIPE") { Ok(p) if !p.is_empty() => format!("{name}.{p}"), _ => name.into() } }
impl Drop for OnlyOne { fn drop(&mut self) { unsafe { let _ = ReleaseMutex(self.0); let _ = CloseHandle(self.0); } } }

/// Windows shows animations (Settings > Accessibility > Visual effects).
pub fn animations() -> bool {
    let mut on = windows::core::BOOL(1);
    unsafe { let _ = SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    on.as_bool()
}

/// Opens a file, folder or address as a double click would.
pub fn open(target: impl AsRef<std::ffi::OsStr>) {
    unsafe { ShellExecuteW(None, w!("open"), PCWSTR(wide(target).as_ptr()), None, None, SW_SHOWNORMAL); }
}
/// Starts a program of ours beside this one.
pub fn spawn_beside(exe: &str, args: &[&str]) -> std::io::Result<std::process::Child> {
    std::process::Command::new(rune_core::paths::program().join(exe)).args(args).spawn()
}
/// What the Recycle Bin holds of the drive a path is on, in bytes.
pub fn recycled(on: &std::path::Path) -> u64 {
    use windows::Win32::UI::Shell::{SHQUERYRBINFO, SHQueryRecycleBinW};
    let root: PathBuf = on.components().take(2).collect();
    let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    if unsafe { SHQueryRecycleBinW(PCWSTR(wide(&root).as_ptr()), &mut i) }.is_ok() { i.i64Size.max(0) as u64 } else { 0 }
}
/// Moves files to the recycle bin; true when all went. Windows asks first where it could only delete for good.
pub fn recycle(files: &[PathBuf]) -> bool {
    let mut from: Vec<u16> = vec![];
    for f in files { from.extend(wide(f)); }
    from.push(0);
    let mut op = SHFILEOPSTRUCTW { wFunc: FO_DELETE, pFrom: PCWSTR(from.as_ptr()), fFlags: (FOF_ALLOWUNDO | FOF_WANTNUKEWARNING | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16, ..Default::default() };
    unsafe { SHFileOperationW(&mut op) == 0 && !op.fAnyOperationsAborted.as_bool() }
}
/// A moment (milliseconds since 1970) on the user's clock.
pub fn local(ms: i64) -> rune_core::names::Stamp {
    use rune_core::names;
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FileTimeToSystemTime(from: *const FILETIME, to: *mut SYSTEMTIME) -> i32;
        fn SystemTimeToTzSpecificLocalTime(zone: *const std::ffi::c_void, utc: *const SYSTEMTIME, to: *mut SYSTEMTIME) -> i32;
    }
    let secs = ms.div_euclid(1000);
    unsafe {
        let t = (secs + 11_644_473_600) as u64 * 10_000_000;
        let f = FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 };
        let (mut utc, mut here): (SYSTEMTIME, SYSTEMTIME) = Default::default();
        // By that day's own rule, so a summer's clip keeps its summer time.
        if FileTimeToSystemTime(&f, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut here) == 0 { return names::Stamp::new(secs, 0); }
        names::Stamp { year: here.wYear as i32, month: here.wMonth as u8, day: here.wDay as u8, hour: here.wHour as u8, minute: here.wMinute as u8, second: here.wSecond as u8 }
    }
}
