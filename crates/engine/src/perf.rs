//! Staying out of a game's way while keeping up with it: priorities, power, memory; and what this process uses.
use rune_core::info;
use rune_media::Gpu;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::*;
use windows::core::{s, w};

/// While something records: ahead of a game's threads (a few milliseconds a frame) and at full speed in the background.
/// With nothing to do, an ordinary process again.
pub fn busy(on: bool) {
    unsafe {
        let me = GetCurrentProcess();
        let now = GetPriorityClass(me);
        // Something else chosen by the user stays.
        if on && now == NORMAL_PRIORITY_CLASS.0 { let _ = SetPriorityClass(me, ABOVE_NORMAL_PRIORITY_CLASS); }
        if !on && now == ABOVE_NORMAL_PRIORITY_CLASS.0 { let _ = SetPriorityClass(me, NORMAL_PRIORITY_CLASS); }
        let s = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION } else { 0 }, StateMask: 0,
        };
        let _ = SetProcessInformation(me, ProcessPowerThrottling, &s as *const _ as _, size_of_val(&s) as u32);
    }
}
/// The thread that paces the pictures: it works for microseconds and must not wait behind a game's busy cores.
pub fn video_thread() { unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL); } }
/// Files are written behind everything else, the disk too.
pub fn background_thread() { unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN); } }

/// The card's share of time: HIGH (the media crate's) and, where the card does not schedule its own work, REALTIME, as
/// its driver can hang at REALTIME when it does. Intel graphics stay as they are.
pub fn raise_gpu(gpu: &Gpu) {
    const INTEL: u32 = 0x8086;
    if gpu.vendor == INTEL { return; }
    gpu.raise_priority();
    if hardware_scheduling(gpu.luid) { return; }
    unsafe {
        if let Some(f) = GetModuleHandleW(w!("gdi32.dll")).ok().and_then(|m| GetProcAddress(m, s!("D3DKMTSetProcessSchedulingPriorityClass"))) {
            let set: unsafe extern "system" fn(isize, i32) -> i32 = std::mem::transmute(f);
            info!("graphics priority: realtime, 0x{:08X}", set(GetCurrentProcess().0 as isize, 5));
        }
    }
}
pub fn hardware_scheduling(luid: LUID) -> bool {
    #[repr(C)]
    struct Open { luid: LUID, adapter: u32 }
    #[repr(C)]
    struct Query { adapter: u32, kind: i32, data: *mut u32, size: u32 }
    const WDDM_2_7_CAPS: i32 = 70;
    unsafe {
        let Ok(m) = GetModuleHandleW(w!("gdi32.dll")) else { return false };
        let (Some(open), Some(query), Some(close)) = (GetProcAddress(m, s!("D3DKMTOpenAdapterFromLuid")), GetProcAddress(m, s!("D3DKMTQueryAdapterInfo")), GetProcAddress(m, s!("D3DKMTCloseAdapter"))) else { return false };
        let open: unsafe extern "system" fn(*mut Open) -> i32 = std::mem::transmute(open);
        let query: unsafe extern "system" fn(*mut Query) -> i32 = std::mem::transmute(query);
        let close: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(close);
        let mut o = Open { luid, adapter: 0 };
        if open(&mut o) != 0 { return false; }
        let mut caps = 0u32;
        let ok = query(&mut Query { adapter: o.adapter, kind: WDDM_2_7_CAPS, data: &mut caps, size: 4 }) == 0;
        close(&mut o.adapter);
        ok && caps & 2 != 0
    }
}

#[cfg(debug_assertions)]
static STARTED: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
/// How busy a card is, from two looks: the share of the time its busiest engine worked, as Task Manager shows it.
pub struct CardMeter { luid: LUID, nodes: Vec<i64>, at: i64 }
impl CardMeter {
    pub fn new(luid: LUID) -> CardMeter { CardMeter { luid, nodes: vec![], at: 0 } }
    /// 0 to 100; None: the first look, or Windows does not say.
    pub fn read(&mut self) -> Option<u32> {
        // A development run says how busy it is: RUNE_FAKE=97 for its first forty seconds.
        #[cfg(debug_assertions)]
        if let Some(n) = std::env::var("RUNE_FAKE").ok().and_then(|v| v.parse().ok()).filter(|n| *n > 1) { return Some(if rune_win::now() - *STARTED.get_or_init(rune_win::now) < 40 * 10_000_000 { n } else { 5 }); }
        use windows::Wdk::Graphics::Direct3D::*;
        let ask = |kind, node: u32| {
            let mut q = D3DKMT_QUERYSTATISTICS { Type: kind, AdapterLuid: self.luid, ..Default::default() };
            q.Anonymous.QueryNode = D3DKMT_QUERYSTATISTICS_QUERY_NODE { NodeId: node };
            // Its result comes back in the same place.
            (unsafe { D3DKMTQueryStatistics(std::hint::black_box(&mut q)) }.0 >= 0).then_some(q)
        };
        let nodes = unsafe { ask(D3DKMT_QUERYSTATISTICS_ADAPTER, 0)?.QueryResult.AdapterInformation.NodeCount }.min(64);
        let now = rune_win::now();
        let all: Vec<i64> = (0..nodes).map(|n| ask(D3DKMT_QUERYSTATISTICS_NODE, n).map_or(0, |q| unsafe { q.QueryResult.NodeInformation.GlobalInformation.RunningTime })).collect();
        let (before, then) = (std::mem::replace(&mut self.nodes, all), std::mem::replace(&mut self.at, now));
        if before.len() != self.nodes.len() || before.is_empty() || now - then < 1_000_000 { return None; }
        self.nodes.iter().zip(&before).map(|(a, b)| ((a - b).max(0) as f64 * 100.0 / (now - then) as f64).round().min(100.0) as u32).max()
    }
}

/// `trim` for a thread that must not stand still meanwhile.
pub fn trim_aside() {
    let _ = std::thread::Builder::new().name("Trim".into()).stack_size(64 << 10).spawn(|| {
        unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST); }
        let before = used();
        trim();
        let after = used();
        info!("memory: {} MB private, {} MB of it in use, {} after giving back", after.private >> 20, before.working >> 20, after.working >> 20);
    });
}

fn ticks(t: FILETIME) -> u64 { (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64 }
fn times(h: HANDLE) -> Option<(u64, u64)> {
    let mut t = [FILETIME::default(); 4];
    let [a, b, c, d] = &mut t;
    unsafe { GetProcessTimes(h, a, b, c, d).ok()?; }
    Some((ticks(t[0]), ticks(t[2]) + ticks(t[3])))
}
/// CPU time this process has used, all its threads, in 100 ns.
pub fn cpu_used() -> u64 { times(unsafe { GetCurrentProcess() }).map_or(0, |t| t.1) }
pub use rune_win::{memory as used, trim};
/// When a process started, or None when it cannot be opened.
pub fn started(pid: u32) -> Option<u64> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let t = times(h).map(|t| t.0);
        let _ = CloseHandle(h);
        t
    }
}

/// Free bytes on the drive of `path` (its nearest folder that exists); None: unknown.
pub fn free_bytes(path: &std::path::Path) -> Option<u64> {
    let at = path.ancestors().find(|p| p.is_dir())?;
    let mut free = 0;
    unsafe { windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(windows::core::PCWSTR(rune_win::wide(at).as_ptr()), Some(&mut free), None, None).ok()?; }
    Some(free)
}
/// (all, free) memory of the PC.
pub fn memory() -> (u64, u64) {
    use windows::Win32::System::SystemInformation::*;
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    unsafe { let _ = GlobalMemoryStatusEx(&mut m); }
    (m.ullTotalPhys, m.ullAvailPhys)
}
