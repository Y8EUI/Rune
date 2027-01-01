//! The recorder, seen from the window: a thread of its own speaks through the pipe, looks how the recorder is while the
//! window can be seen, and brings a frame only when something is different.
use rune_core::ipc::*;
use rune_core::settings::Settings;
use rune_core::{info, warn};
use rune_uikit::{Ui, Waker};
use rune_win::pipe::ask;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicIsize, AtomicU32, Ordering::*};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Performance::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::SystemInformation::GetSystemInfo;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;

/// What the recorder takes of the PC.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load { /** Percent of the whole CPU. */ pub cpu: f32, pub memory: u64, /** Percent of the card's encoder; None: Windows does not say. */ pub encoder: Option<f32> }
impl Load {
    /// As finely as it is ever written: what is the same in it is no reason for a frame.
    fn shown(&self) -> (i32, u64, Option<i32>) { ((self.cpu * 10.0).round() as i32, self.memory >> 20, self.encoder.map(|e| e.round() as i32)) }
}

enum Job { Ask(Request), Save(Box<Settings>), Start, Look }
/// The live picture, or one of each screen where several are recorded.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen { pub picture: Option<Preview>, pub screens: Vec<Shown> }
#[derive(Default)]
struct Inbox { preview: Option<Seen>, status: Option<Option<Box<Status>>>, caps: Option<Box<Caps>>, levels: Option<Vec<(String, f32)>>, load: Option<Option<Load>>, error: Option<String>, save_failed: bool, original: Option<bool> }
#[derive(Default)]
struct Shared {
    inbox: Mutex<Inbox>,
    hwnd: AtomicIsize,
    /// Milliseconds between two looks; whether the load is shown too.
    every: AtomicU32,
    load: AtomicBool,
    /// Levels are wanted until then (`rune_win::now`).
    levels: AtomicI64,
    /// The live picture is wanted until then.
    preview: AtomicI64,
    /// When the window's last frame was.
    frame: AtomicI64,
    /// The thread waits for the window to be seen again.
    asleep: AtomicBool,
}
impl Shared { fn inbox(&self) -> std::sync::MutexGuard<'_, Inbox> { self.inbox.lock().unwrap_or_else(|e| e.into_inner()) } }

pub struct EngineLink {
    status: Option<Status>,
    caps: Option<Caps>,
    levels: Vec<(String, f32)>,
    preview: Seen,
    load: Option<Load>,
    error: Option<String>,
    save_failed: bool,
    known: bool,
    /// The original Kairos runs too: its keys are the same.
    original: bool,
    started: bool,
    typed: f64,
    to: Option<Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    shared: Arc<Shared>,
}

impl EngineLink {
    pub fn new(waker: Waker, demo: bool) -> EngineLink {
        let shared = Arc::new(Shared { every: AtomicU32::new(1000), ..Default::default() });
        let (to, jobs) = channel();
        let s = shared.clone();
        let thread = if demo { None } else { std::thread::Builder::new().name("engine link".into()).stack_size(512 << 10).spawn(move || run(&s, &jobs, &waker)).inspect_err(|e| warn!("engine link: {e}")).ok() };
        EngineLink { status: None, caps: None, levels: vec![], preview: Seen::default(), load: None, error: None, save_failed: false, known: demo, original: false, started: demo, typed: -9.0, to: thread.is_some().then_some(to), thread, shared }
    }
    /// For a picture of a page.
    #[cfg(debug_assertions)]
    pub fn pretend(&mut self, status: Option<Status>, caps: Option<Caps>, load: Option<Load>) { (self.status, self.caps, self.load) = (status, caps, load); }

    /// How the recorder is; None: it does not run (or did not answer yet: `known`).
    pub fn status(&self) -> Option<&Status> { self.status.as_ref() }
    pub fn known(&self) -> bool { self.known }
    /// What this PC has, once `Request::Caps` was answered.
    pub fn caps(&self) -> Option<&Caps> { self.caps.as_ref() }
    pub fn levels(&self) -> &[(String, f32)] { &self.levels }
    pub fn load(&self) -> Option<Load> { self.load }
    /// Where the picture of what is recorded now is, as long as this is said every three seconds at least (or `preview_wanted`).
    pub fn preview(&self) -> &Seen {
        let now = rune_win::now();
        if self.shared.preview.swap(now + PREVIEW_HELD, Relaxed) < now { self.job(Job::Look); }
        &self.preview
    }
    /// Says the same between two frames.
    pub fn preview_wanted(&self) -> impl Fn() + use<> { let s = self.shared.clone(); move || s.preview.store(rune_win::now() + PREVIEW_HELD, Relaxed) }
    pub fn original_runs(&self) -> bool { self.original }
    /// Why the last request was refused; once.
    pub fn error(&mut self) -> Option<String> { self.error.take() }
    pub fn save_failed(&mut self) -> bool { std::mem::take(&mut self.save_failed) }

    fn job(&self, j: Job) { if let Some(t) = &self.to { let _ = t.send(j); } }
    /// Asks and goes on; what comes back shows in `status`, `caps`, `levels` or `error`.
    pub fn send(&self, r: Request) { self.job(Job::Ask(r)); }
    /// "save", "quick", "toggle", "record", "pauseRecord", "screenshot", "mark", "length1"..."length3".
    pub fn action(&self, id: &str) { self.send(Request::Action { id: id.into() }); }
    pub fn save(&self, s: &Settings) { self.job(Job::Save(Box::new(s.clone()))); }
    /// A hotkey box listens: said in every frame meanwhile, so keys typed there run nothing.
    pub fn typing(&mut self, ui: &mut Ui) {
        // The recorder forgets it after a few seconds by itself.
        if ui.time() - self.typed > 1.5 { self.typed = ui.time(); self.send(Request::Typing { on: true }); }
        ui.repaint_after(1500);
    }
    pub fn start(&self) { self.job(Job::Start); }
    /// Sound levels, some 15 a second, as long as this is said in every frame.
    pub fn want_levels(&self) {
        let now = rune_win::now();
        if self.shared.levels.swap(now + 5_000_000, Relaxed) < now { self.job(Job::Look); }
    }
    /// How often a look is worth it: a page that shows numbers wants one every second.
    pub fn look_every(&self, ms: u32, load: bool) {
        self.shared.load.store(load, Relaxed);
        if self.shared.every.swap(ms, Relaxed) > ms { self.job(Job::Look); }
    }

    pub fn frame(&mut self, ui: &Ui) {
        self.poll();
        let hwnd = ui.window().hwnd;
        self.shared.frame.store(rune_win::now(), Relaxed);
        if self.shared.hwnd.swap(hwnd, Relaxed) != hwnd && !self.started { self.started = true; self.job(Job::Look); }
        if self.shared.asleep.swap(false, AcqRel) { self.job(Job::Look); }
    }
    pub fn poll(&mut self) {
        let i = std::mem::take(&mut *self.shared.inbox());
        if let Some(s) = i.status { self.known = true; self.status = s.map(|b| *b); if self.status.is_none() { self.load = None; self.levels.clear(); self.preview = Seen::default(); } }
        if let Some(c) = i.caps { self.caps = Some(*c); }
        if let Some(l) = i.levels { self.levels = l; }
        if let Some(p) = i.preview { self.preview = p; }
        if let Some(l) = i.load { self.load = l; }
        if let Some(o) = i.original { self.original = o; }
        if i.error.is_some() { self.error = i.error; }
        self.save_failed |= i.save_failed;
    }
}
impl Drop for EngineLink {
    /// What was asked before is still done: the last settings are written.
    fn drop(&mut self) { self.to = None; if let Some(t) = self.thread.take() { let _ = t.join(); } }
}

/// Longer than the looks of a window that lies behind others are apart.
const PREVIEW_HELD: i64 = 30_000_000;

#[derive(Clone, Copy, PartialEq)]
pub enum Sight { Shown, Behind, Hidden, Minimised }
/// Whether the window can be seen at all: under a full-screen game nothing is asked and nothing drawn.
pub fn sight(h: isize) -> Sight {
    let h = HWND(h as _);
    unsafe {
        if h.is_invalid() { return Sight::Shown; }
        if IsIconic(h).as_bool() { return Sight::Minimised; }
        let front = GetForegroundWindow();
        if front == h { return Sight::Shown; }
        if !front.is_invalid() && MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST) == MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST) && rune_win::fore::covers_screen(front) && !IsZoomed(front).as_bool() { return Sight::Hidden; }
        Sight::Behind
    }
}

fn run(s: &Shared, jobs: &Receiver<Job>, waker: &Waker) {
    let mut meter = Meter::default();
    let mut last = String::new();
    let mut launched = false;
    let mut looked = 0i64;
    let mut turn = 0u32;
    let (mut picture, mut hangs) = (Seen::default(), false);
    // The load the window knows; when it was woken for a look and has not drawn since.
    let (mut load, mut woke, mut other) = (None, 0i64, false);
    loop {
        let levels = s.levels.load(Relaxed) > rune_win::now();
        let every = s.every.load(Relaxed).max(250);
        let see = sight(s.hwnd.load(Relaxed));
        let job = if see == Sight::Minimised {
            s.asleep.store(true, Release);
            let j = jobs.recv().map_err(|_| RecvTimeoutError::Disconnected);
            s.asleep.store(false, Release);
            j
        } else {
            // (A window that comes back says so itself, mostly.)
            if see == Sight::Hidden { s.asleep.store(true, Release); }
            let wait = match see { Sight::Hidden => 5000, _ if levels => 66, Sight::Behind => every.max(2000), _ => every };
            jobs.recv_timeout(Duration::from_millis(wait as u64))
        };
        let mut look = false;
        match job {
            Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => { if see == Sight::Hidden { continue; } look = true; }
            Ok(Job::Look) => look = true,
            Ok(Job::Start) => { launch(); launched = true; wait_for_it(); look = true; }
            Ok(Job::Save(new)) => {
                match new.save() {
                    Ok(()) => { let _ = ask(&Request::Apply); }
                    Err(e) => { warn!("settings: {e}"); s.inbox().save_failed = true; waker.wake(); }
                }
                look = true;
            }
            Ok(Job::Ask(Request::Status)) => look = true,
            Ok(Job::Ask(r)) => {
                match ask(&r) {
                    Some(Reply::Caps(c)) => s.inbox().caps = Some(c),
                    Some(Reply::Levels { rows }) => s.inbox().levels = Some(rows),
                    Some(Reply::Error { text }) => s.inbox().error = Some(text),
                    Some(Reply::Status(_) | Reply::Preview { .. } | Reply::Ok) => {}
                    None => last.clear(),
                }
                if !matches!(r, Request::Live { .. } | Request::Typing { .. }) { look = true; }
                waker.wake();
            }
        }
        if levels && let Some(Reply::Levels { rows }) = ask(&Request::Levels) { s.inbox().levels = Some(rows); waker.wake(); }
        let now = rune_win::now();
        // Between two levels the rest is asked no more often than without them.
        if !look || (levels && now - looked < every as i64 * 10_000) { continue; }
        looked = now;
        let mut status = match ask(&Request::Status) { Some(Reply::Status(b)) => Some(b), _ => None };
        // One that ran and ended was told to: by the user, or by the setup.
        launched |= status.is_some();
        // The window alone records nothing: the recorder starts with it.
        if status.is_none() && !launched {
            launched = true;
            launch();
            wait_for_it();
            status = match ask(&Request::Status) { Some(Reply::Status(b)) => Some(b), _ => None };
        }
        if s.preview.load(Relaxed) > now || picture != Seen::default() {
            // Not wanted any more: not asked for, and it ends by itself.
            let p = if s.preview.load(Relaxed) > now && status.is_some() { match ask(&Request::Preview) { Some(Reply::Preview { picture, screens }) => Seen { picture, screens }, _ => Seen::default() } } else { Seen::default() };
            if p != picture { picture = p.clone(); s.inbox().preview = Some(p); waker.wake(); }
        }
        // One that was woken and draws nothing for long hangs. Written down once.
        if see != Sight::Shown || s.frame.load(Relaxed) >= woke { (hangs, woke) = (false, 0); }
        else if now - woke > 8 * 10_000_000 && s.frame.load(Relaxed) != 0 && !std::mem::replace(&mut hangs, true) { warn!("the window draws nothing for {} s", (now - s.frame.load(Relaxed)) / 10_000_000); }
        let mut news = false;
        if s.load.load(Relaxed) {
            let l = status.as_ref().map(|b| meter.read(b.pid));
            if l.map(|l| l.shown()) != load { load = l.map(|l| l.shown()); s.inbox().load = Some(l); news = true; }
        } else { (meter, load) = Default::default(); }
        if turn.is_multiple_of(15) { let o = original(); if std::mem::replace(&mut other, o) != o { s.inbox().original = Some(o); news = true; } }
        turn = turn.wrapping_add(1);
        // Told in thousandths, and never twice the same.
        if let Some(b) = &mut status { b.fps = b.fps.round(); }
        let words = status.as_ref().map_or_else(|| "off".into(), |b| serde_json::to_string(b).unwrap_or_default());
        if words != last { last = words; s.inbox().status = Some(status); news = true; }
        if news { if woke == 0 { woke = now; } waker.wake(); }
    }
}
fn launch() { if let Err(e) = rune_win::spawn_beside(info::ENGINE_EXE, &["--background"]) { warn!("the recorder did not start: {e}"); } }
fn wait_for_it() { for _ in 0..30 { std::thread::sleep(Duration::from_millis(100)); if ask(&Request::Status).is_some() { return; } } }
/// The original Kairos, or this program under its first name, is on: both hear the same keys and record the same screen.
fn original() -> bool { !rune_core::paths::own_data() && info::FORERUNNERS.iter().any(|n| rune_win::is_held(n)) }

/// Another process's share of the PC, from two looks at it.
#[derive(Default)]
struct Meter { pid: u32, busy: u64, at: i64, encoder: Option<Counter> }
struct Counter(PDH_HQUERY, PDH_HCOUNTER);
impl Drop for Counter { fn drop(&mut self) { unsafe { PdhCloseQuery(self.0); } } }
impl Meter {
    fn read(&mut self, pid: u32) -> Load {
        let mut l = Load::default();
        unsafe {
            let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return l };
            let (mut a, mut b, mut kernel, mut user) = Default::default();
            if GetProcessTimes(p, &mut a, &mut b, &mut kernel, &mut user).is_ok() {
                let ticks = |f: FILETIME| (f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64;
                let (busy, now) = (ticks(kernel) + ticks(user), rune_win::now());
                let mut si = Default::default();
                GetSystemInfo(&mut si);
                if self.pid == pid && now > self.at { l.cpu = (busy.saturating_sub(self.busy) as f64 * 100.0 / (now - self.at) as f64 / si.dwNumberOfProcessors.max(1) as f64) as f32; }
                (self.busy, self.at) = (busy, now);
            }
            let mut m = PROCESS_MEMORY_COUNTERS_EX2 { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX2>() as u32, ..Default::default() };
            if GetProcessMemoryInfo(p, &mut m as *mut _ as _, m.cb).is_ok() && m.PrivateWorkingSetSize > 0 { l.memory = m.PrivateWorkingSetSize as u64; } else {
                // Before Windows 10 22H2 it does not tell the private part.
                m.cb = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
                if GetProcessMemoryInfo(p, &mut m as *mut _ as _, m.cb).is_ok() { l.memory = if m.PrivateUsage > 0 { m.WorkingSetSize.min(m.PrivateUsage) } else { m.WorkingSetSize } as u64; }
            }
            let _ = CloseHandle(p);
        }
        self.pid = pid;
        if self.encoder.is_none() { self.encoder = Counter::open(); }
        l.encoder = self.encoder.as_ref().and_then(|c| c.read(pid));
        l
    }
}
impl Counter {
    fn open() -> Option<Counter> {
        unsafe {
            let (mut q, mut c) = (PDH_HQUERY::default(), PDH_HCOUNTER::default());
            if PdhOpenQueryW(windows::core::PCWSTR::null(), 0, &mut q) != 0 { return None; }
            let ok = PdhAddEnglishCounterW(q, windows::core::w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut c) == 0;
            let me = Counter(q, c);
            // The first reading only starts the count.
            (ok && PdhCollectQueryData(q) == 0).then_some(me)
        }
    }
    fn read(&self, pid: u32) -> Option<f32> {
        unsafe {
            if PdhCollectQueryData(self.0) != 0 { return None; }
            let (mut size, mut n) = (0, 0);
            PdhGetFormattedCounterArrayW(self.1, PDH_FMT_DOUBLE, &mut size, &mut n, None);
            if size == 0 { return None; }
            // In whole items, so they stand aligned; the names come after them in the same memory.
            let mut b = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); size as usize / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() + 1];
            if PdhGetFormattedCounterArrayW(self.1, PDH_FMT_DOUBLE, &mut size, &mut n, Some(b.as_mut_ptr())) != 0 { return None; }
            let mine = format!("pid_{pid}_");
            let mut sum = None;
            for i in &b[..(n as usize).min(b.len())] {
                let Ok(name) = i.szName.to_string() else { continue };
                if name.starts_with(&mine) && name.contains("engtype_VideoEncode") && i.FmtValue.CStatus == 0 { *sum.get_or_insert(0.0) += i.FmtValue.Anonymous.doubleValue as f32; }
            }
            sum
        }
    }
}
