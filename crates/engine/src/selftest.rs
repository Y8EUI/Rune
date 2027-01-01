//! `RuneRecorder.exe --self-test [seconds] [folder]`: everything that only a real PC can prove, in one go, with one report. Each step
//! runs in a process of its own: a driver that crashes or hangs in one costs that step only. A console shows how it goes.
//! `--no-codecs` leaves out the encoders one by one, `--only a,b` runs those steps (`cost`, what a game pays, only when asked).
use crate::pipeline::{self, Hooks, Pipeline, Want};
use crate::replay::Job;
use crate::{capture, displays, perf, shot};
use rune_core::mp4::{Demuxer, FileMeta};
use rune_core::packet::{Codec, SECOND, TrackKind};
use rune_core::quality;
use rune_core::settings::*;
use rune_media::RateMode;
use rune_win::{now, reg, wide};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::OnceLock;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

/// Where a step's lines go: straight into the file, so what was found is there whatever happens next.
static FILE: OnceLock<PathBuf> = OnceLock::new();
fn put(s: &str) {
    if let Some(p) = FILE.get() && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) { let _ = f.write_all(format!("{s}\r\n").as_bytes()); }
    if cfg!(debug_assertions) { println!("{s}"); }
}
struct Report;
impl Report {
    fn line(&mut self, s: impl AsRef<str>) { put(s.as_ref()); }
    fn check(&mut self, ok: bool, what: impl AsRef<str>) { put(&format!("{} {}", if ok { "PASS" } else { "FAIL" }, what.as_ref())); }
}

/// Name, the most seconds it may take beside the recording's own, what it is.
const STEPS: [(&str, u64, &str); 19] = [
    // These only when they are asked for.
    ("weigh", 900, "what each way to encode costs and what it is worth, on your own clips"),
    ("pressure", 60, "a full card for forty seconds, for the Rune that runs"), ("cost", 260, "what recording costs a game that fills the card"), ("oncpu", 180, "the same settings, recorded on the CPU"),
    ("system", 60, "this PC"), ("desktop", 180, "the screen and the sound with the chosen settings"), ("ways", 90, "both ways to copy the screen, and the live picture"), ("screens", 90, "every screen at once"), ("apart", 90, "the same with a device of its own for each screen, as before 1.1.1"), ("window", 90, "one window"), ("sound", 90, "one program's sound"), ("hdr", 150, "HDR"),
    ("rates", 300, "every codec at the screen's size and higher rates"),
    ("colours", 90, "codecs and colours"), ("memory", 90, "what each part takes of the memory"), ("h264", 400, "the H.264 encoder"), ("hevc", 400, "the HEVC encoder"), ("av1", 400, "the AV1 encoder"), ("cpu", 300, "the CPU's encoder"),
];

/// 0: everything passed.
pub fn run(settings: Settings, args: &[String]) -> i32 {
    if args.first().is_some_and(|a| a == "--step") { return step(settings, &args[1..]); }
    let only: Option<Vec<&str>> = args.iter().position(|a| a == "--only").and_then(|i| args.get(i + 1)).map(|l| l.split(',').collect());
    let plain: Vec<&String> = args.iter().enumerate().filter(|(i, a)| !a.starts_with('-') && (*i == 0 || args[i - 1] != "--only")).map(|a| a.1).collect();
    let seconds = plain.iter().find_map(|a| a.parse::<u32>().ok()).unwrap_or(15).clamp(5, 600);
    let folder = plain.iter().find(|a| a.parse::<u32>().is_err()).map(PathBuf::from).unwrap_or_else(|| rune_core::paths::local().join("self-test"));
    let folder = std::path::absolute(&folder).unwrap_or(folder);
    let mut c = Console::open();
    if let Err(e) = std::fs::create_dir_all(&folder) { c.say(&format!("FAIL the folder {} cannot be made: {e}", folder.display())); std::thread::sleep(Duration::from_secs(20)); return 1; }
    let report = folder.join("report.txt");
    let _ = std::fs::remove_file(&report);
    let _ = FILE.set(report.clone());
    unsafe { let _ = windows::Win32::System::Power::SetThreadExecutionState(windows::Win32::System::Power::ES_CONTINUOUS | windows::Win32::System::Power::ES_SYSTEM_REQUIRED | windows::Win32::System::Power::ES_DISPLAY_REQUIRED); }
    let _job = end_together();
    let born = rune_core::log::stamp(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64));
    put(&format!("Rune {} self-test, {born} (UTC), {seconds} s, in {}", rune_core::info::VERSION, folder.display()));
    let steps: Vec<_> = STEPS.into_iter().filter(|s| only.as_ref().map_or(!matches!(s.0, "cost" | "oncpu" | "pressure" | "weigh" | "apart"), |o| o.contains(&s.0)) && !(args.iter().any(|a| a == "--no-codecs") && ["colours", "memory", "h264", "hevc", "av1", "cpu"].contains(&s.0))).collect();
    let mut read = 0;
    let mut times = vec![];
    for (i, (name, most, what)) in steps.iter().enumerate() {
        put(&format!("\n== {name}: {what}"));
        c.title(&format!("Rune self-test {}/{}: {what}", i + 1, steps.len()));
        let begun = Instant::now();
        let limit = Duration::from_secs(most + seconds as u64 * 4);
        match std::env::current_exe().and_then(|exe| Command::new(exe).args(["--self-test", "--step", name, &seconds.to_string()]).arg(&folder).spawn()) {
            Err(e) => put(&format!("FAIL {name}: did not start: {e}")),
            Ok(mut child) => loop {
                c.tail(&report, &mut read, begun);
                match child.try_wait() {
                    Ok(Some(s)) => {
                        // 0 and 1 are the step's own answers.
                        if let Some(n) = s.code() && n & !1 != 0 { put(&format!("FAIL {name}: it crashed with 0x{:08X}", n as u32)); }
                        break;
                    }
                    _ if begun.elapsed() > limit => { let _ = child.kill(); let _ = child.wait(); put(&format!("FAIL {name}: hangs, ended after {} s", limit.as_secs())); break; }
                    _ => std::thread::sleep(Duration::from_millis(250)),
                }
            },
        }
        times.push(format!("{name} {:.0} s", begun.elapsed().as_secs_f64()));
        c.tail(&report, &mut read, begun);
    }
    put(&format!("\n== result\ntime: {}", times.join(", ")));
    let all = std::fs::read_to_string(&report).unwrap_or_default();
    let bad: Vec<&str> = all.lines().filter(|l| l.starts_with("FAIL")).collect();
    put(&format!("{} passed, {} failed", all.lines().filter(|l| l.starts_with("PASS")).count(), bad.len()));
    for b in &bad { put(&format!("  {b}")); }
    c.tail(&report, &mut read, Instant::now());
    put(&format!("\n== the engine's log since the start\n{}", log_since(&born)));
    c.say(&format!("\r\nReady. The report: {}\r\nThis window closes by itself in 30 seconds.", report.display()));
    if c.0.is_some() { std::thread::sleep(Duration::from_secs(30)); }
    !bad.is_empty() as i32
}

/// What the engine's log got since `born`; every line starts with its time.
fn log_since(born: &str) -> String {
    let dir = rune_core::paths::logs();
    let mut out = String::new();
    let mut on = false;
    for name in ["engine.old.log", "engine.log"] {
        let text = std::fs::read(dir.join(name)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        for l in text.lines() {
            if l.as_bytes().first().is_some_and(u8::is_ascii_digit) && let Some(t) = l.get(..born.len()) { on = t >= born; }
            if on { out.push_str(l); out.push_str("\r\n"); }
        }
    }
    out
}
/// The steps' processes end when this one does: the handle's closing sees to it.
fn end_together() -> Option<HANDLE> {
    use windows::Win32::System::JobObjects::*;
    unsafe {
        let job = CreateJobObjectW(None, PCWSTR::null()).ok()?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        SetInformationJobObject(job, JobObjectExtendedLimitInformation, &limits as *const _ as _, size_of_val(&limits) as u32).ok()?;
        AssignProcessToJobObject(job, GetCurrentProcess()).ok()?;
        Some(job)
    }
}
/// A text window of its own, so that whoever started it sees it live.
struct Console(Option<File>);
impl Console {
    fn open() -> Console {
        use windows::Win32::System::Console::*;
        unsafe {
            if AllocConsole().is_err() { return Console(None); }
            let _ = SetConsoleOutputCP(65001);
            // A click into it would stop the program that writes.
            if let Ok(f) = OpenOptions::new().read(true).write(true).open("CONIN$") { use std::os::windows::io::AsRawHandle; let _ = SetConsoleMode(HANDLE(f.as_raw_handle() as _), ENABLE_EXTENDED_FLAGS); }
        }
        let mut c = Console(OpenOptions::new().write(true).open("CONOUT$").ok());
        c.say("Rune tests itself: a few minutes. Please leave the PC alone until it says Ready.\r\n");
        c
    }
    fn say(&mut self, s: &str) { match &mut self.0 { Some(f) => { let _ = write!(f, "{s}\r\n"); } None => { let _ = writeln!(std::io::stdout(), "{s}"); } } }
    fn title(&self, s: &str) { unsafe { let _ = windows::Win32::System::Console::SetConsoleTitleW(PCWSTR(wide(s).as_ptr())); } }
    /// What the report got since the last time; the seconds go on in the last row.
    fn tail(&mut self, report: &Path, read: &mut u64, begun: Instant) {
        let mut new = String::new();
        if let Ok(mut f) = File::open(report) && f.seek(SeekFrom::Start(*read)).is_ok() { let mut b = vec![]; if f.read_to_end(&mut b).is_ok() { *read += b.len() as u64; new = String::from_utf8_lossy(&b).into_owned(); } }
        let Some(f) = &mut self.0 else { let _ = write!(std::io::stdout(), "{new}"); return };
        let _ = write!(f, "\r            \r{new}... {:.0} s", begun.elapsed().as_secs_f64());
    }
}

/// One step, in its own process.
fn step(mut settings: Settings, args: &[String]) -> i32 {
    let name = args.first().map(String::as_str).unwrap_or("");
    if name == "stage" { return stage(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)); }
    if name == "load" { return crate::cost::load(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)); }
    let seconds = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(15);
    let folder = args.get(2).map(PathBuf::from).unwrap_or_default();
    let _ = FILE.set(folder.join("report.txt"));
    rune_core::info!("self-test step: {name}");
    rune_win::com(true);
    let mut r = Report;
    let done = match name {
        "system" => { system(&mut r, &settings, &folder); Ok(()) }
        "desktop" => desktop(&mut r, settings, seconds, &folder),
        "oncpu" => { settings.video.on_cpu = true; desktop(&mut r, settings, seconds, &folder) }
        "pressure" => screen_of(&settings).and_then(|screen| {
            let l = crate::cost::Load::start()?;
            let mut meter = perf::CardMeter::new(capture::adapter_of(&screen.device).and_then(|a| unsafe { a.GetDesc1().ok() }).map(|d| d.AdapterLuid).unwrap_or_default());
            meter.read();
            for _ in 0..8 { let fps = l.measure(5.0).0; r.line(format!("the test game runs at {fps:.0} FPS, the card is {} % busy", meter.read().map_or("?".into(), |b| b.to_string()))); }
            Ok(())
        }),
        "cost" => cost(&mut r, settings, &folder),
        "weigh" => weigh(settings, &folder),
        "ways" => ways(&mut r, settings, &folder),
        "screens" => screens(&mut r, settings, &folder),
        "apart" => { pipeline::APART.store(true, Relaxed); screens(&mut r, settings, &folder) }
        "window" => window(&mut r, settings, &folder),
        "sound" => sound(&mut r, settings, &folder),
        "hdr" => hdr(&mut r, settings, &folder),
        "rates" => rates(&mut r, settings, &folder),
        part if rune_media::selftest::PARTS.contains(&part) => {
            let size = displays::pick(&settings.capture.monitor_id, None).map_or((1920, 1080), |s| s.shown());
            let seconds = seconds.clamp(4, 6);
            let m = rune_media::selftest::run(&rune_media::selftest::Options { seconds, width: size.0, height: size.1, folder: Some(folder), only: Some(part.into()), say: Some(put), ..Default::default() });
            if m.text.is_empty() { Err("nothing was tested".to_string()) } else { Ok(()) }
        }
        _ => Err("no such step".into()),
    };
    if let Err(e) = done { r.check(false, format!("{name}: {e}")); }
    0
}

/// The two clips with the most in them, a game's before the desktop's.
fn weigh(s: Settings, folder: &Path) -> Result<(), String> {
    fn all(d: &Path, deep: u32, to: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()) {
            if e.is_dir() { if deep > 0 { all(&e, deep - 1, to); } } else if e.extension().is_some_and(|x| x.eq_ignore_ascii_case("mp4")) { to.push(e); }
        }
    }
    let mut files = vec![];
    // One laid beside the report is wanted before all others.
    let own = folder.join("clip.mp4");
    all(Path::new(&s.output.folder), 2, &mut files);
    let mut clips: Vec<(bool, u64, PathBuf)> = files.into_iter().filter_map(|p| {
        let bytes = p.metadata().ok()?.len();
        let d = Demuxer::open(File::open(&p).ok()?).ok()?;
        let v = d.video()?;
        let t = &d.tracks()[v];
        if !matches!(t.kind, TrackKind::Video { width, height, hdr: false, .. } if width >= 1280 && height >= 720) { return None; }
        let seconds = d.samples(v).len() as u64 / 60;
        (seconds >= 6).then(|| (!p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("Desktop")), bytes / seconds, p))
    }).collect();
    clips.sort_by(|a, b| b.cmp(a));
    put(&format!("{} clips fit", clips.len()));
    let clips: Vec<PathBuf> = clips.into_iter().take(2).map(|c| { put(&format!("  {}, {} kB a second", if c.0 { "a game" } else { "the desktop" }, c.1 >> 10)); c.2 }).collect();
    let clips: Vec<PathBuf> = own.is_file().then_some(own).into_iter().chain(clips).collect();
    if clips.is_empty() { return Err("no clips to weigh with".into()); }
    let rate = |codec| { let p = quality::plan(codec, s.video.quality, 2560, 1440, 60, s.video.custom_cq, s.video.custom_mbps); RateMode::Quality { cq: p.cq, max_kbps: p.max_kbps } };
    let rates = [(Codec::H264, rate(VideoCodec::H264)), (Codec::Hevc, rate(VideoCodec::Hevc)), (Codec::Av1, rate(VideoCodec::Av1))];
    let luid = rune_media::Gpu::new(None).map_err(|e| e.to_string())?.luid;
    let mut meter = perf::CardMeter::new(luid);
    rune_media::selftest::weigh(&clips, &rates, folder, &mut |t| put(t), &mut || meter.read()).map_err(|e| e.to_string())
}
fn system(r: &mut Report, s: &Settings, folder: &Path) {
    use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
    let nt = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
    let read = |v| reg::read_string(HKEY_LOCAL_MACHINE, nt, v).unwrap_or_default();
    r.line(format!("Windows: {} {} build {}.{}", read("ProductName"), read("DisplayVersion"), read("CurrentBuildNumber"), reg::read_u32(HKEY_LOCAL_MACHINE, nt, "UBR").unwrap_or(0)));
    r.line(format!("CPU: {}, {} threads; memory: {} MB, {} free; {} GB free for the test", reg::read_string(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default().trim(),
        cores(), perf::memory().0 >> 20, perf::memory().1 >> 20, perf::free_bytes(folder).unwrap_or(0) >> 30));
    for l in capture::describe_all() { r.line(l); }
    for x in displays::all() {
        r.line(format!("screen: {} ({}) {}x{} at {} Hz{}{}", x.name, x.device, x.size().0, x.size().1, x.hz, if x.primary { ", the main one" } else { "" }, if x.hdr { format!(", HDR with white at {:.0} nits", x.white) } else { String::new() }));
        if let Some(d) = capture::adapter_of(&x.device).and_then(|a| unsafe { a.GetDesc1().ok() }) { r.line(format!("  its card schedules its own work: {}", perf::hardware_scheduling(d.AdapterLuid))); }
    }
    unsafe {
        use windows::Win32::UI::HiDpi::*;
        r.check(AreDpiAwarenessContextsEqual(GetThreadDpiAwarenessContext(), DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).as_bool(), "the program knows each screen's own scale (the screen's copy needs it)");
    }
    r.line(format!("another Rune records meanwhile: {}", rune_win::OnlyOne::take(rune_core::info::ENGINE_MUTEX).is_none()));
    let (v, a) = (&s.video, &s.audio);
    r.line(format!("chosen: {:?} {:?} {:?} at {} FPS, {:?} (cq {}, {} Mbps), speed {}, HDR {}; replay {} s, on disk {} ({:?}); sound {:?}, {} rows, {} kbps; camera {}", s.capture.mode, v.codec, v.resolution, v.fps, v.quality, v.custom_cq, v.custom_mbps, v.preset, v.hdr,
        s.replay.seconds, s.replay.on_disk, s.replay.disk_drive, a.layout, a.sources.len(), a.bitrate_kbps, s.camera.enabled));
    r.line(format!("single programs' sound can be recorded: {}", crate::sound::processes_supported()));
    r.line(format!("memory with nothing started: {}", memory()));
}
fn cores() -> usize { std::thread::available_parallelism().map_or(1, |n| n.get()) }
fn memory() -> String {
    use windows::Win32::System::Memory::*;
    // What it is made of: large pieces are the drivers' and the ring's own, small ones heaps and stacks.
    let (mut at, mut large, mut small, mut images) = (0usize, vec![], 0usize, std::collections::BTreeMap::<usize, usize>::new());
    unsafe {
        let mut m = MEMORY_BASIC_INFORMATION::default();
        while VirtualQuery(Some(at as _), &mut m, size_of_val(&m)) != 0 {
            let here = m.Protect.0 & (PAGE_READWRITE.0 | PAGE_WRITECOPY.0 | PAGE_EXECUTE_READWRITE.0) != 0;
            if m.State == MEM_COMMIT && m.Type == MEM_PRIVATE { if m.RegionSize >= 1 << 20 { large.push(m.RegionSize); } else { small += m.RegionSize; } }
            else if m.State == MEM_COMMIT && m.Type == MEM_IMAGE && here { *images.entry(m.AllocationBase as usize).or_default() += m.RegionSize; }
            let Some(next) = (m.BaseAddress as usize).checked_add(m.RegionSize) else { break };
            at = next;
        }
    }
    large.sort_unstable_by(|a, b| b.cmp(a));
    let mb = |n: usize| n as f64 / 1_048_576.0;
    let mut own: Vec<(usize, usize)> = images.into_iter().map(|(at, n)| (n, at)).collect();
    own.sort_unstable_by(|a, b| b.cmp(a));
    let name = |at: usize| unsafe {
        let mut name = [0u16; 260];
        windows::Win32::System::ProcessStatus::K32GetModuleBaseNameW(GetCurrentProcess(), Some(HMODULE(at as _)), &mut name);
        rune_win::from_wide(&name)
    };
    let used = perf::used();
    format!("{:.1} MB in use (the Task Manager's number), {:.1} MB private: {:.1} MB in {} pieces over 1 MB (the largest {}), {:.1} MB in small ones, {:.1} MB of programs' data ({})", mb(used.working as usize), mb(used.private as usize),
        mb(large.iter().sum()), large.len(), large.iter().take(12).map(|n| format!("{:.1}", mb(*n))).collect::<Vec<_>>().join(" "), mb(small), mb(own.iter().map(|o| o.0).sum()),
        own.iter().take(4).map(|&(n, at)| format!("{} {:.1}", name(at), mb(n))).collect::<Vec<_>>().join(", "))
}
/// The loaded libraries, the largest first.
fn modules() -> String {
    use windows::Win32::System::ProcessStatus::*;
    unsafe {
        let (me, mut need, mut all) = (GetCurrentProcess(), 0, vec![HMODULE::default(); 1024]);
        if !K32EnumProcessModules(me, all.as_mut_ptr(), size_of_val(&all[..]) as u32, &mut need).as_bool() { return String::new(); }
        all.truncate(need as usize / size_of::<HMODULE>());
        let mut v: Vec<(u32, String)> = all.iter().map(|&m| {
            let (mut name, mut i) = ([0u16; 260], MODULEINFO::default());
            K32GetModuleBaseNameW(me, Some(m), &mut name);
            let _ = K32GetModuleInformation(me, m, &mut i, size_of::<MODULEINFO>() as u32);
            (i.SizeOfImage, rune_win::from_wide(&name))
        }).collect();
        v.sort_by(|a, b| b.cmp(a));
        format!("{} libraries: {}", v.len(), v.iter().map(|(n, s)| format!("{s} {:.1}", *n as f64 / 1_048_576.0)).collect::<Vec<_>>().join(", "))
    }
}
/// Every thread's name and CPU time so far, in 100 ns.
fn threads() -> Vec<(u32, String, u64)> {
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    let mut v = vec![];
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) else { return v };
        let mut e = THREADENTRY32 { dwSize: size_of::<THREADENTRY32>() as u32, ..Default::default() };
        let mut more = Thread32First(all, &mut e).is_ok();
        while more {
            if e.th32OwnerProcessID == GetCurrentProcessId() && let Ok(h) = OpenThread(THREAD_QUERY_LIMITED_INFORMATION, false, e.th32ThreadID) {
                let mut t = [FILETIME::default(); 4];
                let [a, b, c, d] = &mut t;
                let _ = GetThreadTimes(h, a, b, c, d);
                let ticks = |t: &FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
                let name = GetThreadDescription(h).ok().map(|p| { let s = p.to_string().unwrap_or_default(); let _ = LocalFree(Some(HLOCAL(p.0 as _))); s }).filter(|s| !s.is_empty()).unwrap_or_else(|| "unnamed".into());
                v.push((e.th32ThreadID, name, ticks(&t[2]) + ticks(&t[3])));
                let _ = CloseHandle(h);
            }
            more = Thread32Next(all, &mut e).is_ok();
        }
        let _ = CloseHandle(all);
    }
    v
}

/// What a recording costs, from here to `lines`.
struct Cost { gpu: Option<GpuUse>, threads: Vec<(u32, String, u64)>, cpu: u64, t: i64, wakes: (u64, u64) }
impl Cost {
    fn new(x: &Session) -> Cost { let (gpu, threads) = (GpuUse::new(), threads()); Cost { gpu, threads, cpu: perf::cpu_used(), t: now(), wakes: x.wakes() } }
    fn lines(&self, r: &mut Report, x: &Session) {
        let took = (now() - self.t).max(1) as f64;
        let used = (perf::cpu_used() - self.cpu) as f64 / took * 100.0;
        r.line(format!("CPU: {:.2} % of the PC, {used:.1} % of one core, over {:.1} s", used / cores() as f64, took / SECOND as f64));
        let mut by: Vec<(f64, String)> = threads().into_iter().map(|(id, name, n)| (n.saturating_sub(self.threads.iter().find(|t| t.0 == id).map_or(0, |t| t.2)) as f64 / took * 100.0, name)).filter(|t| t.0 >= 0.01).collect();
        by.sort_by(|a, b| b.0.total_cmp(&a.0));
        r.line(format!("  of one core by thread: {}", by.iter().map(|(n, s)| format!("{s} {n:.2} %")).collect::<Vec<_>>().join(", ")));
        let (wakes, s) = (x.wakes(), took / SECOND as f64);
        r.line(format!("wake-ups a second: {:.0} of the sound's thread, {:.0} of the picture's; Windows keeps {} ms of a program's sound at least", (wakes.0 - self.wakes.0) as f64 / s, (wakes.1 - self.wakes.1) as f64 / s, crate::sound::kept_ms()));
        for l in self.gpu.as_ref().map(GpuUse::lines).unwrap_or_default() { r.line(l); }
    }
}

/// A small window whose picture never stands still, with a soft tone, in a program of another name than Rune's: something to record.
struct Stage { child: Child, exe: PathBuf, hwnd: isize }
impl Stage {
    fn start(folder: &Path) -> Result<Stage, String> {
        let exe = folder.join("SelfTestStage.exe");
        std::env::current_exe().and_then(|me| std::fs::copy(me, &exe)).map_err(|e| format!("the test window: {e}"))?;
        let child = Command::new(&exe).args(["--self-test", "--step", "stage", &std::process::id().to_string()]).spawn().map_err(|e| format!("the test window: {e}"))?;
        let mut s = Stage { child, exe, hwnd: 0 };
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(10) {
            if let Ok(h) = unsafe { FindWindowW(STAGE, PCWSTR::null()) } { s.hwnd = h.0 as isize; std::thread::sleep(Duration::from_millis(500)); return Ok(s); }
            std::thread::sleep(Duration::from_millis(50));
        }
        Err("the test window did not come".into())
    }
}
impl Drop for Stage { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); let _ = std::fs::remove_file(&self.exe); } }
const STAGE: PCWSTR = w!("RuneSelfTestStage");
const TONE: f64 = 440.0;
fn stage(parent: u32) -> i32 {
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { if m == WM_CLOSE { return LRESULT(0); } unsafe { DefWindowProcW(h, m, w, l) } }
    rune_win::com(true);
    let mut n = 0u64;
    let tone = rune_media::AudioOut::open(None, Box::new(move |b| {
        for f in b.chunks_exact_mut(2) { let v = ((n as f64 * TONE * std::f64::consts::TAU / 48_000.0).sin() * 0.03) as f32; f.fill(v); n += 1; }
        b.len() / 2
    }));
    if let Ok(t) = &tone { t.set_volume(1.0); t.play(); }
    unsafe {
        let Ok(parent) = OpenProcess(PROCESS_SYNCHRONIZE, false, parent) else { return 1 };
        let c = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: STAGE, ..Default::default() };
        RegisterClassW(&c);
        let Ok(h) = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, STAGE, w!("Rune self-test"), WS_POPUP | WS_VISIBLE, 40, 40, 960, 540, None, None, None, None) else { return 1 };
        let dc = GetDC(Some(h));
        let brushes = [0x4030E0u32, 0x30C060, 0xE09030, 0x202020].map(|c| CreateSolidBrush(COLORREF(c)));
        let mut i = 0i32;
        while WaitForSingleObject(parent, 0) == WAIT_TIMEOUT {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
            for k in 0..12 { let y = (k * 45 + i * 3) % 540; FillRect(dc, &RECT { left: 0, top: y, right: 960, bottom: y + 45 }, brushes[(k as usize) % 4]); }
            i += 1;
            // Once for each picture of the screen.
            if windows::Win32::Graphics::Dwm::DwmFlush().is_err() { Sleep(8); }
        }
    }
    0
}

/// A session, and how it ended if it ended by itself.
struct Session { p: Pipeline, ended: mpsc::Receiver<String> }
impl Session {
    fn start(r: &mut Report, s: &Settings, screen: &displays::Screen, window: Option<isize>, game: u32, folder: &Path) -> Result<Session, String> {
        let begun = now();
        let (lost, ended) = mpsc::channel();
        let want = Want { settings: s.clone(), screen: screen.clone(), window, game, replay: true, clips: folder.into(), voice: false, beside: None };
        let p = Pipeline::build(want, None, Hooks { lost: Box::new(move |e| { let _ = lost.send(e); }), ear: None }).map_err(|e| format!("the recording does not start: {e}"))?;
        let made = now() - begun;
        // The first picture out of the encoder.
        while p.newest() == 0 && now() - begun < 8 * SECOND { std::thread::sleep(Duration::from_millis(5)); }
        r.line(format!("started in {} ms, first picture after {} ms: {} on {}, through {}{}", made / 10_000, (now() - begun) / 10_000, p.facts.encoder, p.facts.gpu, p.facts.detail, p.facts.notice.as_ref().map(|n| format!(" ({n})")).unwrap_or_default()));
        let s = Session { p, ended };
        s.alive()?;
        if s.p.newest() == 0 { return Err("no picture comes out of the encoder".into()); }
        Ok(s)
    }
    fn alive(&self) -> Result<(), String> { match self.ended.try_recv() { Ok(e) => Err(format!("the recording ended by itself: {e}")), Err(_) => Ok(()) } }
    /// How often the sound's thread and the picture's woke so far.
    fn wakes(&self) -> (u64, u64) { (self.p.sound().map_or(0, crate::sound::Sound::wakes), self.p.stats().wakes.load(Relaxed)) }
    /// Sent, new, made up for, lost, so far.
    fn counts(&self) -> [u64; 4] { let s = self.p.stats(); [&s.sent, &s.fresh, &s.late, &s.lost].map(|n| n.load(Relaxed)) }
    /// Checks the pictures since `before`; the share of them that were new.
    fn pictures(&self, r: &mut Report, before: [u64; 4], what: &str) -> f64 {
        let now = self.counts();
        let [sent, fresh, late, lost] = [0, 1, 2, 3].map(|i| now[i] - before[i]);
        r.check(lost == 0 && late * 50 <= sent, format!("{what}: {sent} pictures, {fresh} new, {late} made up for, {lost} lost"));
        fresh as f64 / sent.max(1) as f64
    }
    fn record(&self, path: &Path) -> Result<mpsc::Receiver<crate::record::Done>, String> {
        let _ = std::fs::remove_file(path);
        let (done, recorded) = mpsc::channel();
        self.p.record(path.into(), FileMeta { title: "Self-test".into(), ..Default::default() }, move |d| { let _ = done.send(d); }).map_err(|e| format!("the recording does not start: {e}"))?;
        Ok(recorded)
    }
    fn stop(&self, r: &mut Report, recorded: mpsc::Receiver<crate::record::Done>) -> bool {
        self.p.stop_recording();
        let d = recorded.recv_timeout(Duration::from_secs(60));
        self.p.recording_done();
        let why = match &d { Ok(d) => d.error.as_ref().map(|e| e.to_string()), Err(_) => Some("not ready within a minute".into()) };
        r.check(why.is_none(), format!("the file is whole{}", why.as_ref().map(|e| format!(": {e}")).unwrap_or_default()));
        why.is_none()
    }
}
fn sleep(seconds: f64) { std::thread::sleep(Duration::from_secs_f64(seconds)); }
fn screen_of(s: &Settings) -> Result<displays::Screen, String> { displays::pick(&s.capture.monitor_id, None).ok_or_else(|| "no screen".into()) }

/// The real thing with the user's settings: recording, clip, pause, screenshot, and its cost.
fn cost(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    s.replay.enabled = true;
    s.replay.seconds = 30;
    let screen = screen_of(&s)?;
    let load = crate::cost::Load::start()?;
    perf::busy(true);
    // The game alone before and after each recording: a card gets warm and slower.
    let mut alone = load.measure(4.0);
    let mut meter = perf::CardMeter::new(capture::adapter_of(&screen.device).and_then(|a| unsafe { a.GetDesc1().ok() }).map(|d| d.AdapterLuid).unwrap_or_default());
    for (preset, ease) in [("p5", 0), ("p5", 1), ("p5", 2), ("p1", 0)] {
        s.video.preset = preset.into();
        let mut busy = None;
        let mut sum = [0.0; 4];
        for _ in 0..3 {
            let want = Want { settings: s.clone(), screen: screen.clone(), window: None, game: 0, replay: true, clips: folder.into(), voice: false, beside: None };
            let p = Pipeline::build(want, None, Hooks { lost: Box::new(|_| {}), ear: None }).map_err(|e| format!("the recording does not start: {e}"))?;
            p.ease(ease);
            sleep(1.5);
            meter.read();
            let on = load.measure(4.0);
            busy = meter.read().or(busy);
            drop(p);
            sleep(0.7);
            let after = load.measure(4.0);
            for (k, v) in sum.iter_mut().zip([(alone.0 + after.0) / 2.0, on.0, (alone.1 + after.1) / 2.0, on.1]) { *k += v / 3.0; }
            alone = after;
        }
        let less = (1.0 - sum[1] / sum[0]) * 100.0;
        r.check(less < 8.0, format!("a game at the card's limit runs at {:.0} instead of {:.0} FPS ({less:.1} % less) at encoder speed {preset}, held back {ease} of 2, the card {} % busy; its longest waits are {:.1} ms, without Rune {:.1}", sum[1], sum[0], busy.map_or("?".into(), |b| b.to_string()), sum[3], sum[2]));
    }
    Ok(())
}
/// Opens the live picture as the window does, on a device of its own; how much of it is not black.
fn opened(screen: &displays::Screen, p: rune_core::ipc::Preview) -> Result<f64, String> {
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dxgi::IDXGIKeyedMutex;
    use windows::core::Interface;
    let read = || -> windows::core::Result<f64> {
        let gpu = rune_media::Gpu::new(capture::card_for(&screen.device).0.as_ref())?;
        let (mut shared, mut copy): (Option<ID3D11Texture2D>, _) = (None, None);
        let none = || windows::core::Error::from(E_FAIL);
        unsafe {
            gpu.device.OpenSharedResource(HANDLE(p.handle as usize as _), &mut shared)?;
            let shared = shared.ok_or_else(none)?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            shared.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.MiscFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            gpu.device.CreateTexture2D(&d, None, Some(&mut copy))?;
            let copy: ID3D11Texture2D = copy.ok_or_else(none)?;
            let lock: IDXGIKeyedMutex = shared.cast()?;
            lock.AcquireSync(rune_core::ipc::PREVIEW_NEW, 200)?;
            gpu.context.CopyResource(&copy, &shared);
            lock.ReleaseSync(rune_core::ipc::PREVIEW_TAKEN)?;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let (mut lit, mut all) = (0, 0);
            for y in (0..d.Height as usize).step_by(7) {
                let row = std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), d.Width as usize * 4);
                for p in row.chunks_exact(4).step_by(7) { all += 1; lit += (p[0].max(p[1]).max(p[2]) > 24) as u32; }
            }
            gpu.context.Unmap(&copy, 0);
            Ok(lit as f64 / all.max(1) as f64)
        }
    };
    read().map_err(|e| e.to_string())
}
/// Every screen at once, as `Capture::every_screen` has it: the main one's session with its sound, and one beside it for each other.
fn screens(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    s.replay.enabled = true;
    (s.capture.mode, s.capture.every_screen, s.camera.enabled) = (CaptureMode::Screen, true, false);
    let all = displays::all();
    let names = rune_core::names::screen_folders(&all.iter().map(|x| (x.id.as_str(), x.name.as_str())).collect::<Vec<_>>());
    for (x, n) in all.iter().zip(&names) { r.line(format!("{n}: {}x{} at {} Hz{}{}", x.shown().0, x.shown().1, x.hz, if x.primary { ", the main one" } else { "" }, if x.hdr { ", HDR" } else { "" })); }
    r.check(names.iter().collect::<HashSet<_>>().len() == all.len() && names.iter().all(|n| !n.is_empty()), "each screen has a folder of its own");
    if all.len() < 2 { r.line("one screen only: nothing more to try"); return Ok(()); }
    let main = displays::pick("", None).ok_or("no screen")?;
    let stage = Stage::start(folder);
    if let Err(e) = &stage { r.check(false, e); }
    let x = Session::start(r, &s, &main, None, stage.as_ref().map_or(0, |s| s.child.id()), folder)?;
    let alone = Cost::new(&x);
    sleep(3.0);
    r.line("-- one screen");
    r.line(format!("memory: {}", memory()));
    alone.lines(r, &x);
    let mut sides = vec![];
    for (screen, name) in all.into_iter().zip(names).filter(|a| a.0.id != main.id) {
        let (lost, ended) = mpsc::channel();
        let want = Want { settings: s.clone(), screen: screen.clone(), window: None, game: 0, replay: true, clips: folder.into(), voice: false, beside: Some(x.p.router()) };
        let p = Pipeline::build(want, None, Hooks { lost: Box::new(move |e| { let _ = lost.send(e); }), ear: None }).map_err(|e| format!("{name} does not start: {e}"))?;
        let begun = now();
        while p.newest() == 0 && now() - begun < 8 * SECOND { sleep(0.01); }
        r.check(p.newest() != 0, format!("{name}: {} on {}, through {}", p.facts.encoder, p.facts.gpu, p.facts.detail));
        sides.push((name, screen, Session { p, ended }));
    }
    let paths: Vec<PathBuf> = (0..=sides.len()).map(|n| folder.join(format!("screen-{}.mp4", n + 1))).collect();
    let each = || std::iter::once(&x).chain(sides.iter().map(|s| &s.2));
    let recorded = each().zip(&paths).map(|(x, p)| x.record(p)).collect::<Result<Vec<_>, _>>()?;
    let (start, cost, before) = (now(), Cost::new(&x), each().map(Session::counts).collect::<Vec<_>>());
    sleep(6.0);
    r.line(format!("-- {} screens", paths.len()));
    r.line(format!("memory: {}", memory()));
    cost.lines(r, &x);
    for (n, (x, b)) in each().zip(before).enumerate() { x.pictures(r, b, &format!("screen {}", n + 1)); }
    // A clip of the same moment from each.
    let until = now();
    let clips: Vec<_> = each().enumerate().map(|(n, x)| {
        let path = folder.join(format!("screen-{}-clip.mp4", n + 1));
        let _ = std::fs::remove_file(&path);
        let (saved, answer) = mpsc::channel();
        let job = Job { path, last: 4, until, meta: FileMeta { title: "Self-test clip".into(), ..Default::default() }, marks: vec![], camera: None, fresh: false };
        x.p.save(job, move |a| { let _ = saved.send(a); }).map(|_| answer).map_err(|e| e.to_string())
    }).collect();
    for (n, c) in clips.into_iter().enumerate() {
        let c = c.and_then(|a| a.recv_timeout(Duration::from_secs(60)).map_err(|_| "not ready within a minute".to_string())?.map_err(|e| e.to_string()));
        r.check(c.as_ref().is_ok_and(|c| (c.seconds - 4.0).abs() < 0.05), format!("screen {}: a clip of the last 4 s: {:?}", n + 1, c.map(|c| c.seconds)));
    }
    let long = (now() - start) as f64 / SECOND as f64;
    for (n, (x, recorded)) in each().zip(recorded).enumerate() {
        r.line(format!("-- {}", paths[n].display()));
        if !x.stop(r, recorded) { continue; }
        let size = pipeline::size_of(&s.video, &s.camera, x.p.want().screen.shown());
        let asked = Asked { codec: s.video.codec.into(), size, fps: s.video.fps, rate: pipeline::rate(&s.video, size), still: n > 0 || stage.is_err() };
        if let Err(e) = check(r, &paths[n], &asked, long, 1.0) { r.check(false, e); }
    }
    for x in each() { x.alive()?; }
    Ok(())
}
/// The other way to copy the screen, the way back, and what the Status page shows.
fn ways(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    s.replay.enabled = true;
    let screen = screen_of(&s)?;
    r.line(format!("seen at {}x{} of {}x{}, the panel stretches: {:?}", screen.shown().0, screen.shown().1, screen.size().0, screen.size().1, screen.panel));
    let stage = Stage::start(folder);
    if let Err(e) = &stage { r.check(false, e); }
    let x = Session::start(r, &s, &screen, None, 0, folder)?;
    for (on, what) in [(false, "the usual way"), (true, "the other way"), (false, "the usual way again")] {
        x.p.other_way(on);
        sleep(1.0);
        let before = x.counts();
        sleep(3.0);
        let fresh = x.pictures(r, before, what);
        r.check(fresh > 0.3, format!("{what} brings new pictures: {:.0} %", fresh * 100.0));
        x.alive()?;
    }
    x.p.preview();
    sleep(0.5);
    let p = x.p.preview();
    r.check(p.is_some_and(|p| p.handle != 0 && p.width >= 640), format!("the live picture: {p:?}"));
    if let Some(p) = p {
        let seen = opened(&screen, p); r.check(seen.as_ref().is_ok_and(|lit| *lit > 0.02), format!("another program's device reads it: {seen:?} of it is lit"));
        // It moves: the next one is there once the last was taken.
        let next = if stage.is_ok() { opened(&screen, p) } else { seen };
        r.check(next.is_ok(), format!("and the one after it: {next:?}"));
    }
    sleep(4.5);
    r.check(x.p.stats().preview.lock().is_ok_and(|p| p.is_none()), "it ends when nobody looks");
    x.alive()
}
fn desktop(r: &mut Report, mut s: Settings, seconds: u32, folder: &Path) -> Result<(), String> {
    s.replay.enabled = true;
    s.replay.seconds = s.replay.seconds.max(seconds + 5);
    let v = s.video.recorded();
    let screen = screen_of(&s)?;
    let size = pipeline::size_of(&v, &s.camera, screen.shown());
    let rate = pipeline::rate(&v, size);
    r.line(format!("chosen: {} {}x{} at {} FPS, encoder speed {}, {}", Codec::from(v.codec).label(), size.0, size.1, v.fps, v.preset, match rate { RateMode::Quality { cq, max_kbps } => format!("quality {cq} up to {max_kbps} kbps"), RateMode::Bitrate { kbps } => format!("{kbps} kbps") }));
    r.check(size == quality::output_size(v.resolution, screen.shown().0, screen.shown().1) || s.camera.enabled, "the size is the chosen one");
    let stage = Stage::start(folder);
    if let Err(e) = &stage { r.check(false, e); }
    let game = stage.as_ref().map_or(0, |s| s.child.id());

    perf::busy(true);
    let x = Session::start(r, &s, &screen, None, game, folder)?;
    let (whole, clip, picture, paused) = (folder.join("recording.mp4"), folder.join("clip.mp4"), folder.join("screenshot.png"), folder.join("paused.mp4"));
    let start = now();
    let recorded = x.record(&whole)?;
    // The memory first: Windows's counters of the card take some themselves.
    sleep(3.0);
    r.line(format!("memory while recording: {}", memory()));
    r.line(modules());
    let (cost, before) = (Cost::new(&x), x.counts());
    sleep(seconds as f64);
    cost.lines(r, &x);
    let fresh = x.pictures(r, before, "while recording");
    drop(cost);
    r.line(format!("memory at the end: {}", memory()));
    if let Err(e) = x.alive() { r.check(false, e); }

    // The clip's length is one the replay holds whole.
    let last = (seconds - 2).max(3);
    let _ = std::fs::remove_file(&clip);
    let (saved, answer) = mpsc::channel();
    let job = Job { path: clip.clone(), last, until: now(), meta: FileMeta { title: "Self-test clip".into(), ..Default::default() }, marks: vec![now() - SECOND], camera: None, fresh: false };
    let begun = now();
    let clip_seconds = match x.p.save(job, move |a| { let _ = saved.send(a); }) {
        Err(e) => Err(e.to_string()),
        Ok(()) => match answer.recv_timeout(Duration::from_secs(60)) { Ok(Ok(c)) => Ok(c.seconds), Ok(Err(e)) => Err(e.to_string()), Err(_) => Err("not ready within a minute".into()) },
    };
    r.check(clip_seconds.is_ok(), format!("a clip is saved, in {} ms{}", (now() - begun) / 10_000, clip_seconds.as_ref().err().map(|e| format!(": {e}")).unwrap_or_default()));
    let begun = now();
    let picture_made = crate::toast::picture_of(&clip, 184).map(|i| (i.width, i.height));
    r.check(picture_made.is_some(), format!("the clip's picture for its card, in {} ms: {picture_made:?}", (now() - begun) / 10_000));
    let shot = x.p.shot().recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string()).and_then(|x| x.and_then(|x| x.image()).and_then(|i| rune_media::save_png(&picture, &i).map(|_| (i.width, i.height))).map_err(|e| e.to_string()));
    r.check(shot.as_ref().is_ok_and(|x| *x == screen.shown()), format!("a screenshot while recording: {shot:?}"));
    let stop = now();
    let good = x.stop(r, recorded);

    // Two seconds, a pause of two, two more.
    match x.record(&paused) {
        Ok(recorded) => {
            sleep(2.0);
            x.p.pause_recording(true);
            sleep(2.0);
            x.p.pause_recording(false);
            sleep(2.0);
            if x.stop(r, recorded) {
                let asked = Asked { codec: v.codec.into(), size, fps: v.fps, rate, still: true };
                r.line("-- paused.mp4: a pause leaves no hole");
                if let Err(e) = check(r, &paused, &asked, 4.0, 0.5) { r.check(false, e); }
            }
        }
        Err(e) => r.check(false, e),
    }
    // Every step back and forth inside one file: its rate and its pictures' places must not change.
    let eased = folder.join("eased.mp4");
    match x.record(&eased) {
        Ok(recorded) => {
            for step in [1, 2, 0, 2, 0] { sleep(1.5); x.p.ease(step); }
            sleep(1.5);
            if x.stop(r, recorded) {
                let asked = Asked { codec: v.codec.into(), size, fps: v.fps, rate, still: true };
                r.line("-- eased.mp4: holding back and coming again leaves no trace but softer pictures");
                if let Err(e) = check(r, &eased, &asked, 9.0, 0.5) { r.check(false, e); }
            }
        }
        Err(e) => r.check(false, e),
    }
    let left = x.ended.try_recv();
    r.check(left.is_err(), format!("the session lasts to the end{}", left.map(|e| format!(": {e}")).unwrap_or_default()));
    let begun = now();
    drop(x);
    perf::busy(false);
    let took = (now() - begun) / 10_000;
    r.line(format!("ended in {took} ms; memory after it: {}", memory()));
    // As the engine does once nothing records.
    perf::trim();
    r.line(format!("and what is in use once it is given back: {:.1} MB", perf::used().working as f64 / 1_048_576.0));
    let begun = now();
    let alone = shot::alone(&screen, None).map(|i| (i.width, i.height)).map_err(|e| e.to_string());
    r.check(alone.as_ref().is_ok_and(|a| *a == screen.shown()), format!("a screenshot with nothing recording, in {} ms: {alone:?}", (now() - begun) / 10_000));
    if stage.is_ok() { r.check(fresh > 0.5, format!("{:.0} % of the pictures were new, with a window that never stands still", fresh * 100.0)); }

    let asked = Asked { codec: v.codec.into(), size, fps: v.fps, rate, still: fresh < 0.5 };
    let mut own = vec![];
    if good {
        r.line("-- recording.mp4");
        match check(r, &whole, &asked, (stop - start) as f64 / SECOND as f64, 0.25) { Ok(v) => own = v, Err(e) => r.check(false, e) }
    }
    if let Ok(clip_seconds) = clip_seconds {
        r.line("-- clip.mp4");
        r.check((clip_seconds - last as f64).abs() < 0.05, format!("the last {last} s were asked for: {clip_seconds:.3} s"));
        match check(r, &clip, &asked, last as f64, 0.05) {
            Ok(mine) if !own.is_empty() => {
                // Pictures the recording did not have yet are at the clip's start only.
                let own: HashSet<u64> = own.into_iter().collect();
                let known = mine.iter().skip_while(|h| !own.contains(h)).filter(|h| !own.contains(h)).count();
                r.check(known == 0 && mine.iter().any(|h| own.contains(h)), "the clip's pictures are the encoder's own, bit for bit");
            }
            Ok(_) => {}
            Err(e) => r.check(false, e),
        }
    }
    small(r, &whole);
    Ok(())
}
/// The small pictures of a strip, one key picture each, taken the light way and the plain one: the same pictures?
fn small(r: &mut Report, file: &Path) {
    let mut take = |light: bool| {
        let (at, cpu) = (now(), perf::cpu_used());
        let made = if light { rune_media::Thumbnailer::keys(file, 240) } else { rune_media::Thumbnailer::open(file, 240) }.map(|mut t| { let long = t.duration(); (0..8).filter_map(|n| t.near(long * (2 * n + 1) / 16).ok()).collect::<Vec<_>>() }).unwrap_or_default();
        r.line(format!("  8 small pictures {}: {:.0} ms, {:.0} ms of a core", if light { "one at a time" } else { "the usual way" }, (now() - at) as f64 / 1e4, (perf::cpu_used() - cpu) as f64 / 1e4));
        made
    };
    let (light, plain) = (take(true), take(false));
    r.check(light.len() == 8 && light == plain, format!("a strip's small pictures: {} of 8, the same both ways: {}", light.len(), light == plain));
}

/// A short recording with these settings; its file is checked and goes.
fn short(r: &mut Report, s: &Settings, window: Option<isize>, game: u32, folder: &Path, seconds: f64, still: bool, look: impl FnOnce(&mut Report, &Session, &Path)) -> Result<f64, String> {
    let screen = screen_of(s)?;
    let size = pipeline::size_of(&s.video, &s.camera, screen.shown());
    let x = Session::start(r, s, &screen, window, game, folder)?;
    let path = folder.join("short.mp4");
    let recorded = x.record(&path)?;
    let (start, cost, before) = (now(), Cost::new(&x), x.counts());
    sleep(seconds);
    cost.lines(r, &x);
    let fresh = x.pictures(r, before, "pictures");
    let long = (now() - start) as f64 / SECOND as f64;
    if x.stop(r, recorded) {
        let asked = Asked { codec: s.video.codec.into(), size, fps: s.video.fps, rate: pipeline::rate(&s.video, size), still };
        if let Err(e) = check(r, &path, &asked, long, 0.6) { r.check(false, e); }
        look(r, &x, &path);
    }
    let _ = std::fs::remove_file(&path);
    x.alive()?;
    Ok(fresh)
}

fn window(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    let stage = Stage::start(folder)?;
    s.capture.mode = CaptureMode::Window;
    let fresh = short(r, &s, Some(stage.hwnd), stage.child.id(), folder, 5.0, true, |r, x, _| {
        r.check(!x.p.stats().window_gone.load(Relaxed), "the window itself is recorded, not the screen in its place");
        let shot = x.p.shot().recv_timeout(Duration::from_secs(5)).map_err(|e| e.to_string()).and_then(|x| x.and_then(|x| x.image()).and_then(|i| rune_media::save_png(&folder.join("window.png"), &i).map(|_| (i.width, i.height))).map_err(|e| e.to_string()));
        r.check(shot.as_ref().is_ok_and(|x| *x == (960, 540)), format!("a screenshot of the window, 960x540: {shot:?}"));
    })?;
    r.check(fresh > 0.5, format!("{:.0} % of the pictures were new", fresh * 100.0));
    Ok(())
}

/// The stage plays a tone: it must be on the game's track and not on "other sounds".
fn sound(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    if !crate::sound::processes_supported() { r.line("NOTE this Windows cannot record single programs"); return Ok(()); }
    let stage = Stage::start(folder)?;
    s.audio = Audio { layout: AudioLayout::Separate, sources: Audio::built_in(), ..Default::default() };
    short(r, &s, None, stage.child.id(), folder, 5.0, true, |r, _, path| {
        let names: Vec<String> = File::open(path).ok().and_then(|f| Demuxer::open(f).ok()).map(|d| d.tracks().iter().filter(|t| matches!(t.kind, TrackKind::Audio { .. })).map(|t| t.name.clone()).collect()).unwrap_or_default();
        for (i, name) in names.iter().enumerate() {
            match tone(path, i) {
                Err(e) => r.check(false, format!("sound track {name}: {e}")),
                Ok((level, share)) => {
                    let heard = share > 0.5 && level > 0.005;
                    let line = format!("sound track {name}: level {level:.4}, the test's tone is {:.0} % of it", share * 100.0);
                    match name.as_str() { "Game" => r.check(heard, line), "Mix" => r.check(level > 0.005, line), "Other sounds" | "Discord" => r.check(!heard, line), _ => r.line(line) }
                }
            }
        }
        r.check(names.iter().any(|n| n == "Game"), format!("the tracks: {}", names.join(", ")));
    }).map(|_| ())
}
/// A track's level (RMS) from its second second on, and how much of its power is the test's tone.
fn tone(path: &Path, track: usize) -> Result<(f64, f64), String> {
    let (mut all, words) = (vec![], |e: windows::core::Error| e.to_string());
    let mut a = rune_media::AudioReader::open(path, track).map_err(words)?;
    while all.len() < 48_000 * 2 * 4 && a.read(&mut all).map_err(words)? {}
    Ok(tone_in(&all.chunks_exact(2).skip(48_000).map(|f| f[0]).collect::<Vec<_>>()))
}
fn tone_in(v: &[f32]) -> (f64, f64) {
    let v = &v[..v.len() / 4800 * 4800];
    if v.is_empty() { return (0.0, 0.0); }
    let power = v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len() as f64;
    // Pieces of a tenth of a second, 44 whole waves each: a lost sample between them does not matter.
    let of: f64 = v.chunks_exact(4800).map(|c| {
        let (a, b) = c.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, x)| { let w = i as f64 * TONE * std::f64::consts::TAU / 48_000.0; (a + *x as f64 * w.cos(), b + *x as f64 * w.sin()) });
        2.0 * (a * a + b * b) / (4800.0f64 * 4800.0)
    }).sum::<f64>() / (v.len() / 4800) as f64;
    (power.sqrt(), if power > 0.0 { of / power } else { 0.0 })
}

fn hdr(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    let screen = screen_of(&s)?;
    if !screen.hdr { r.line("NOTE the screen is not in HDR now: only the encoders' own test covers HDR"); return Ok(()); }
    let stage = Stage::start(folder);
    for (codec, hdr) in [(VideoCodec::Hevc, true), (VideoCodec::Av1, true), (VideoCodec::H264, false)] {
        (s.video.codec, s.video.hdr) = (codec, hdr);
        r.line(format!("-- {} {}", Codec::from(codec).label(), if hdr { "in HDR" } else { "as SDR from the HDR desktop" }));
        let done = short(r, &s, None, 0, folder, 4.0, stage.is_err(), |r, _, path| {
            let got = File::open(path).ok().and_then(|f| Demuxer::open(f).ok()).and_then(|d| d.video().map(|v| matches!(d.tracks()[v].kind, TrackKind::Video { hdr: true, .. })));
            r.check(got == Some(hdr), format!("the file says HDR: {got:?}"));
        });
        if let Err(e) = done { r.check(false, e); }
    }
    Ok(())
}

fn rates(r: &mut Report, mut s: Settings, folder: &Path) -> Result<(), String> {
    let screen = screen_of(&s)?;
    let stage = Stage::start(folder);
    (s.video.resolution, s.video.quality, s.video.hdr) = (OutputResolution::Native, QualityPreset::High, false);
    let gpu = rune_media::Gpu::new(capture::adapter_of(&screen.device).as_ref()).map_err(|e| e.to_string())?;
    let can = rune_media::encoders(&gpu);
    drop(gpu);
    for codec in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] {
        if !can.contains(&codec.into()) { continue; }
        for fps in [60, 120, 240] {
            if fps > 60 && fps > screen.hz + 5 { continue; }
            (s.video.codec, s.video.fps) = (codec, fps);
            r.line(format!("-- {} {}x{} at {fps}", Codec::from(codec).label(), screen.shown().0, screen.shown().1));
            if let Err(e) = short(r, &s, None, 0, folder, 3.0, stage.is_err(), |_, _, _| {}) { r.check(false, e); }
        }
    }
    Ok(())
}

struct Asked { codec: Codec, size: (u32, u32), fps: u32, rate: RateMode, still: bool }
/// Reads a file and holds it against the settings; its pictures' data, each as a number.
fn check(r: &mut Report, path: &Path, a: &Asked, seconds: f64, slack: f64) -> Result<Vec<u64>, String> {
    let open = || Demuxer::open(std::io::BufReader::new(std::fs::File::open(path)?));
    let mut d = open().map_err(|e| format!("{} can be read: {e}", path.display()))?;
    let v = d.video().ok_or("a picture track")?;
    let info = d.tracks()[v].clone();
    let sounds: Vec<String> = d.tracks().iter().filter(|t| matches!(t.kind, TrackKind::Audio { .. })).map(|t| t.name.clone()).collect();
    r.line(format!("{:.1} MB, sound tracks: {}", std::fs::metadata(path).map_or(0, |m| m.len()) as f64 / 1_048_576.0, sounds.join(", ")));
    r.check(info.codec == a.codec, format!("codec {}", info.codec.label()));
    if let TrackKind::Video { width, height, .. } = info.kind { r.check((width, height) == a.size, format!("size {width}x{height}")); }
    let stream = rune_core::bits::sequence(info.codec, &info.config).map(|s| (s.width, s.height));
    r.check(stream.is_none_or(|s| s == a.size), format!("size in the stream itself {stream:?}"));
    let length = d.duration();
    let long = length as f64 / SECOND as f64;
    r.check((long - seconds).abs() <= slack + 1.0 / a.fps as f64, format!("length {long:.3} s, {seconds:.3} s expected"));

    // The pictures shown; those before the start (a clip begins inside a group) are in the file but hidden.
    let shown: Vec<usize> = (0..d.samples(v).len()).filter(|&i| { let t = d.pts(v, i); t > -SECOND / 2000 && t < length - SECOND / 2000 }).collect();
    // The picture's own length: the sound may go on for a few hundredths.
    let own = d.range(v).1.min(length) as f64 / SECOND as f64;
    let want = own * a.fps as f64;
    r.check((shown.len() as f64 - want).abs() <= 1.0, format!("{} pictures, {want:.1} at {} FPS", shown.len(), a.fps));
    let mut times: Vec<i64> = shown.iter().map(|&i| d.pts(v, i)).collect();
    times.sort_unstable();
    let step = SECOND as f64 / a.fps as f64;
    let uneven = times.windows(2).filter(|w| ((w[1] - w[0]) as f64 - step).abs() > SECOND as f64 / 5000.0).count();
    r.check(uneven == 0, format!("constant frame rate ({uneven} uneven steps)"));

    let bytes: u64 = shown.iter().map(|&i| d.samples(v)[i].size as u64).sum();
    let kbps = bytes as f64 * 8.0 / 1000.0 / own.max(0.001);
    match a.rate {
        RateMode::Quality { cq, max_kbps } => r.check(kbps <= max_kbps as f64 * 1.1, format!("bitrate {kbps:.0} kbps, quality {cq} under its limit of {max_kbps}")),
        RateMode::Bitrate { kbps: want } => {
            let near = (kbps / want as f64 - 1.0).abs() <= 0.10;
            r.check(near || a.still && kbps < want as f64, format!("bitrate {kbps:.0} kbps, {want} chosen{}", if near || !a.still { "" } else { " (a still screen needs less)" }));
        }
    }
    let ends: Vec<f64> = (0..d.tracks().len()).filter(|&t| t != v).map(|t| d.range(t).1 as f64 / SECOND as f64).collect();
    r.check(ends.iter().all(|e| (e - long).abs() < 0.15), format!("the sound ends with the picture ({ends:.2?})"));
    let mut hashes = vec![];
    for i in shown {
        let p = d.read(v, i).map_err(|e| format!("every picture can be read: {e}"))?;
        let mut h = DefaultHasher::new();
        p.data.hash(&mut h);
        hashes.push(h.finish());
    }
    Ok(hashes)
}

/// What Windows's own counters say this process takes of the card's engines.
struct GpuUse { query: windows::Win32::System::Performance::PDH_HQUERY, counter: windows::Win32::System::Performance::PDH_HCOUNTER }
impl GpuUse {
    fn new() -> Option<GpuUse> {
        use windows::Win32::System::Performance::*;
        unsafe {
            let (mut query, mut counter) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
            if PdhOpenQueryW(None, 0, &mut query) != 0 { return None; }
            let path = rune_win::wide(format!(r"\GPU Engine(pid_{}_*)\Utilization Percentage", std::process::id()));
            if PdhAddEnglishCounterW(query, windows::core::PCWSTR(path.as_ptr()), 0, &mut counter) != 0 || PdhCollectQueryData(query) != 0 { PdhCloseQuery(query); return None; }
            Some(GpuUse { query, counter })
        }
    }
    /// The mean since `new`, by kind of engine.
    fn lines(&self) -> Vec<String> {
        use windows::Win32::System::Performance::*;
        unsafe {
            if PdhCollectQueryData(self.query) != 0 { return vec![]; }
            let (mut size, mut count) = (0, 0);
            PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            if size == 0 { return vec![]; }
            let mut b = vec![0u64; size as usize / 8 + 1];
            if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut count, Some(b.as_mut_ptr() as _)) != 0 { return vec![]; }
            let items = std::slice::from_raw_parts(b.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W, count as usize);
            let mut by: std::collections::BTreeMap<String, f64> = Default::default();
            for i in items {
                let name = i.szName.to_string().unwrap_or_default();
                *by.entry(name.rsplit("engtype_").next().unwrap_or("").to_string()).or_default() += i.FmtValue.Anonymous.doubleValue;
            }
            by.into_iter().filter(|e| e.1 > 0.005).map(|(k, v)| format!("GPU {k}: {v:.2} %")).collect()
        }
    }
}
impl Drop for GpuUse { fn drop(&mut self) { unsafe { windows::Win32::System::Performance::PdhCloseQuery(self.query); } } }
