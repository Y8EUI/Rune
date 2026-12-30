//! The window: a modern frame with its own caption buttons, input, and frames drawn only when there is a reason to.
use crate::geom::*;
use crate::gpu::{self, Gfx};
use crate::input::*;
use crate::layout::{Caption, Cursor};
use crate::theme::Theme;
use crate::ui::Ui;
use rune_win::wide;
use std::cell::{Cell, UnsafeCell};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11Device4};
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::*;
use windows::Win32::System::SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::Ime::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCWSTR, Result};
use windows_core::implement;

/// A program's window. Only `frame` must be written; it runs when something happened, never on its own.
pub trait App: 'static {
    fn frame(&mut self, ui: &mut Ui);
    /// The window is asked to close; false keeps it (show your question in the next frame).
    fn closing(&mut self, _ui: &mut Ui) -> bool { true }
    /// A `Waker` was used. Also called while the window is minimised or covered, when no frame is.
    fn woken(&mut self, _ui: &mut Ui) {}
    /// Any message Windows sends, before the window sees it; `Some` answers it.
    fn message(&mut self, _hwnd: HWND, _msg: u32, _w: WPARAM, _l: LPARAM) -> Option<LRESULT> { None }
    /// The graphics card went away (a driver update): the device to go on with, or None for the window's own new one.
    fn device_lost(&mut self) -> Option<ID3D11Device> { None }
}

/// Where a window stood, to open it there again.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement { pub x: i32, pub y: i32, pub w: i32, pub h: i32, pub maximized: bool }

pub struct WindowOptions {
    pub title: String,
    /// The inside, in DIPs.
    pub size: (f32, f32),
    pub min_size: (f32, f32),
    pub placement: Option<Placement>,
    pub theme: Theme,
    /// The program's own Direct3D device (made with BGRA support); None: the window makes one.
    pub device: Option<ID3D11Device>,
    /// The id of an icon in the program's resources (0: none).
    pub icon: u16,
}
impl Default for WindowOptions {
    fn default() -> Self { WindowOptions { title: "Rune".into(), size: (1100.0, 720.0), min_size: (760.0, 480.0), placement: None, theme: Theme::default(), device: None, icon: 0 } }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Cmd { Minimize, ToggleMaximize, Close, Fullscreen(bool), Title(String), /** In front of other windows. */ Front, /** What was large is gone: the card's memory goes back. */ GiveBack }

/// What the window is like now.
#[derive(Clone, Debug)]
pub struct WinState { pub hwnd: isize, pub active: bool, pub maximized: bool, pub fullscreen: bool, pub placement: Placement, pub(crate) wheel_px: f32, pub(crate) keys_taken: bool }
impl Default for WinState { fn default() -> Self { WinState { hwnd: 0, active: true, maximized: false, fullscreen: false, placement: Placement::default(), wheel_px: 72.0, keys_taken: false } } }
impl WinState { pub fn handle(&self) -> HWND { HWND(self.hwnd as *mut _) } }

struct WakeInner { hwnd: AtomicIsize, asked: AtomicBool, start: std::time::Instant, fake: AtomicU64 }
/// Brings a frame from any thread; many calls before it are one.
#[derive(Clone)]
pub struct Waker(Arc<WakeInner>);
/// The timer of a window that is not seen, and how long it is not until its pictures and its memory go.
const RESTED: usize = 3;
const RESTED_MS: u32 = 60_000;
const WM_WAKE: u32 = WM_APP + 0x31;
const WM_OCCLUSION: u32 = WM_APP + 0x32;
impl Waker {
    pub(crate) fn new() -> Waker { Waker(Arc::new(WakeInner { hwnd: AtomicIsize::new(0), asked: AtomicBool::new(false), start: std::time::Instant::now(), fake: AtomicU64::new(0) })) }
    pub fn wake(&self) {
        let h = self.0.hwnd.load(Ordering::Acquire);
        if !self.0.asked.swap(true, Ordering::AcqRel) && h != 0 { unsafe { let _ = PostMessageW(Some(HWND(h as *mut _)), WM_WAKE, WPARAM(0), LPARAM(0)); } }
    }
    pub(crate) fn taken(&self) -> bool { self.0.asked.swap(false, Ordering::AcqRel) }
    pub(crate) fn clock(&self) -> f64 { match self.0.fake.load(Ordering::Relaxed) { 0 => self.0.start.elapsed().as_secs_f64(), t => f64::from_bits(t) } }
    pub(crate) fn set_clock(&self, t: f64) { self.0.fake.store(t.to_bits(), Ordering::Relaxed); }
}

struct Chain { swap: IDXGISwapChain1, target: Option<ID2D1Bitmap1>, wait: HANDLE, size: (u32, u32), occlusion: Option<(IDXGIFactory2, u32)> }
impl Drop for Chain {
    fn drop(&mut self) {
        unsafe {
            if let Some((f, c)) = &self.occlusion { f.UnregisterOcclusionStatus(*c); }
            if !self.wait.is_invalid() { let _ = CloseHandle(self.wait); }
        }
    }
}

struct Win<A: App> {
    hwnd: HWND,
    ui: Ui,
    app: A,
    gfx: Option<Gfx>,
    chain: Option<Chain>,
    min: (f32, f32),
    /// Minimised; nothing of it shows (Windows says so); another window lies over all of it.
    minimized: bool, occluded: bool, covered: bool,
    looked: f64,
    deadline: Option<f64>,
    /// When `Ui::live`'s drawing was looked at last.
    live_at: f64,
    /// Another window is in front since then.
    left: Option<f64>,
    /// A frame was wanted while nothing of the window showed: it comes once something does.
    owed: bool,
    /// When the last frame began, since when each asked for the next at once, and the user's last move: what goes on moving by
    /// itself (a wheel that turns) needs no 240 frames a second.
    begun: f64, moving_since: Option<f64>, touched: f64,
    /// After a frame that could not be drawn: not before this.
    retry: f64,
    /// Set by Direct3D when the device goes away.
    removed: Option<Event>,
    cursor: Cursor,
    /// The pointer is on the window's own frame, whose shapes are Windows's.
    on_frame: bool,
    tracking: bool,
    before_full: Option<(WINDOWPLACEMENT, WINDOW_STYLE)>,
    high: u16,
    ime_on: bool,
    failures: u32,
}
/// What the window procedure reaches. While the program's own code runs, messages Windows sends in between (a file dialog's
/// loop) only leave a note.
struct Outer<A: App> { busy: Cell<bool>, due: Cell<bool>, full: Cell<bool>, /** Asked to close while it was busy. */ close: Cell<bool>, win: UnsafeCell<Win<A>> }

/// A kernel object, closed when it goes.
struct Event(HANDLE);
impl Drop for Event { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
impl Event {
    fn new() -> Option<Event> { unsafe { CreateEventW(None, false, false, None) }.ok().map(Event) }
    /// Windows's usual waits end at a tick of 15.6 ms, two pictures of a 120 fps clip: this one is exact.
    fn timer() -> Option<Event> { unsafe { CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0) }.ok().map(Event) }
}
/// Sleeps until a message, the time (seconds; None: for ever) or the event. True: it was the event.
fn sleep(timer: Option<&Event>, seconds: Option<f64>, event: Option<&Event>) -> bool {
    unsafe {
        let mut on = [HANDLE::default(); 2];
        let mut n = 0;
        if let Some(e) = event { on[n] = e.0; n += 1; }
        let ms = match (seconds, timer) {
            (Some(s), Some(t)) if s < 0.1 && SetWaitableTimer(t.0, &-((s * 1e7).max(1.0) as i64), 0, None, None, false).is_ok() => { on[n] = t.0; n += 1; INFINITE }
            (Some(s), _) => (s * 1000.0).ceil().min(1e9) as u32,
            (None, _) => INFINITE,
        };
        let r = MsgWaitForMultipleObjectsEx(if n > 0 { Some(&on[..n]) } else { None }, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        event.is_some() && r == WAIT_OBJECT_0
    }
}

/// Opens a window and runs it until it closes. Any thread; the thread becomes its own.
pub fn run<A: App>(options: WindowOptions, app: A) -> Result<()> { run_with(options, |_| app) }
/// The same for a program that needs the window's `Waker` or device to start with.
pub fn run_with<A: App>(o: WindowOptions, make: impl FnOnce(&mut Ui) -> A) -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        OleInitialize(None)?;
        let r = open(o, make);
        OleUninitialize();
        r
    }
}
unsafe fn open<A: App>(o: WindowOptions, make: impl FnOnce(&mut Ui) -> A) -> Result<()> {
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = wide(format!("RuneUi{:x}", proc::<A> as *const () as usize));
        let icon = |size: SYSTEM_METRICS_INDEX| if o.icon == 0 { HICON::default() } else {
            let s = GetSystemMetrics(size);
            LoadImageW(Some(module), PCWSTR(o.icon as usize as *const u16), IMAGE_ICON, s, s, LR_DEFAULTCOLOR).map(|h| HICON(h.0)).unwrap_or_default()
        };
        // Registered once per kind of window; a second registration fails and does no harm.
        RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(proc::<A>), hInstance: module, lpszClassName: PCWSTR(class.as_ptr()),
            hIcon: icon(SM_CXICON), hIconSm: icon(SM_CXSMICON), hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });

        let waker = Waker::new();
        let mut ui = Ui::new(o.theme, waker.clone())?;
        let device = match o.device { Some(d) => d, None => gpu::device()? };
        let gfx = Gfx::new(&ui.f, device.clone())?;
        gfx.text_params(ui.fonts.params.as_ref());
        ui.d3d = Some(device);
        ui.win.wheel_px = wheel_px();
        let app = make(&mut ui);

        // Wine draws into a window whose title bar was taken over at the wrong height: there it has no frame at all.
        let style = if gpu::under_wine() { WS_POPUP | WS_MINIMIZEBOX | WS_MAXIMIZEBOX } else { WS_OVERLAPPEDWINDOW };
        let title = wide(&o.title);
        let outer = Box::new(Outer { busy: Cell::new(true), due: Cell::new(true), full: Cell::new(false), close: Cell::new(false), win: UnsafeCell::new(Win {
            hwnd: HWND::default(), ui, app, gfx: Some(gfx), chain: None, min: o.min_size, minimized: false, occluded: false, covered: false, looked: 0.0, deadline: None, live_at: 0.0, left: None, owed: false, begun: 0.0, moving_since: None, touched: 0.0,
            retry: 0.0, removed: None, cursor: Cursor::Arrow, on_frame: false, tracking: false,
            before_full: None, high: 0, ime_on: true, failures: 0,
        }) });
        let hwnd = CreateWindowExW(WINDOW_EX_STYLE(0), PCWSTR(class.as_ptr()), PCWSTR(title.as_ptr()), style, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, CW_USEDEFAULT, None, None, Some(module), None)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, &*outer as *const Outer<A> as isize);
        let win = &mut *outer.win.get();
        win.hwnd = hwnd;
        win.ui.win.hwnd = hwnd.0 as isize;
        waker.0.hwnd.store(hwnd.0 as isize, Ordering::Release);
        win.watch_device();
        first_place(hwnd, &o.size, o.placement);
        dress(hwnd, !win.ui.theme.light);
        win.resized();
        let drop: IDropTarget = DropIn { outer: &*outer as *const Outer<A> as usize, act: drop_in::<A> }.into();
        let _ = RegisterDragDrop(hwnd, &drop);
        outer.busy.set(false);

        // The first picture is there before the window is: no white flash.
        outer.step();
        let _ = ShowWindow(hwnd, if o.placement.is_some_and(|p| p.maximized) { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL });
        let _ = SetForegroundWindow(hwnd);
        outer.due.set(true);

        let timer = Event::timer();
        let mut m = MSG::default();
        'run: loop {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                if m.message == WM_QUIT { break 'run; }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
            match outer.wait() {
                Some(s) if s <= 0.0 => outer.tick(),
                s => if sleep(timer.as_ref(), s, (*outer.win.get()).removed.as_ref()) { outer.due.set(true); },
            }
        }
        waker.0.hwnd.store(0, Ordering::Release);
        Ok(())
    }
}

fn first_place(hwnd: HWND, size: &(f32, f32), saved: Option<Placement>) {
    unsafe {
        let mut dpi = GetDpiForWindow(hwnd).max(96);
        if let Some(p) = saved.filter(|p| p.w > 100 && p.h > 100) {
            let (x, y, w, h) = on_a_screen(p);
            let _ = SetWindowPos(hwnd, None, x, y, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            return;
        }
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut mi).as_bool() { dpi = 96; }
        let (sw, sh) = (mi.rcWork.right - mi.rcWork.left, mi.rcWork.bottom - mi.rcWork.top);
        let px = |v: f32| (v * dpi as f32 / 96.0).round() as i32;
        let (w, h) = (px(size.0).min(sw), px(size.1).min(sh));
        let _ = SetWindowPos(hwnd, None, mi.rcWork.left + (sw - w) / 2, mi.rcWork.top + (sh - h) / 2, w, h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
}
/// The place it had, moved only when its top strip could not be taken hold of any more (a screen is gone, or smaller).
fn on_a_screen(p: Placement) -> (i32, i32, i32, i32) {
    // Its edges, which are not seen, may stand out so far.
    const EDGE: i32 = 16;
    let (whole, strip) = (RECT { left: p.x, top: p.y, right: p.x.saturating_add(p.w), bottom: p.y.saturating_add(p.h) }, RECT { left: p.x, top: p.y, right: p.x.saturating_add(p.w), bottom: p.y.saturating_add(48) });
    let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    unsafe {
        let m = MonitorFromRect(&strip, MONITOR_DEFAULTTONULL);
        if !m.is_invalid() && GetMonitorInfoW(m, &mut mi).as_bool() {
            let a = mi.rcWork;
            if strip.right.min(a.right) - strip.left.max(a.left) >= 200 && p.y >= a.top - EDGE && p.y <= a.bottom - 48 { return (p.x, p.y, p.w, p.h); }
        }
        if !GetMonitorInfoW(MonitorFromRect(&whole, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { return (0, 0, p.w, p.h); }
    }
    let a = mi.rcWork;
    let (w, h) = (p.w.min(a.right - a.left), p.h.min(a.bottom - a.top));
    (p.x.clamp(a.left, a.right - w), p.y.clamp(a.top, a.bottom - h), w, h)
}
/// Windows's own edge, shadow and round corners, dark or light with the theme.
fn dress(hwnd: HWND, dark: bool) {
    let on = dark as i32;
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
        let round = DWMWCP_ROUND.0;
        let _ = DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE, &round as *const _ as _, 4);
    }
}
fn wheel_px() -> f32 {
    let mut lines = 3u32;
    unsafe { let _ = SystemParametersInfoW(SPI_GETWHEELSCROLLLINES, 0, Some(&mut lines as *mut _ as _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)); }
    if lines == u32::MAX { 600.0 } else { lines.clamp(1, 30) as f32 * 24.0 }
}
/// Another window lies over all of this one (a full-screen game): Windows does not tell, so a moving window looks now and then.
fn covered(hwnd: HWND) -> bool {
    unsafe {
        let mut mine = RECT::default();
        if GetWindowRect(hwnd, &mut mine).is_err() { return false; }
        let mut h = hwnd;
        for _ in 0..200 {
            let Ok(up) = GetWindow(h, GW_HWNDPREV) else { return false };
            h = up;
            let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
            if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || ex.contains(WS_EX_LAYERED) || ex.contains(WS_EX_TRANSPARENT) { continue; }
            let mut cloaked = 0u32;
            let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as _, 4);
            let mut r = RECT::default();
            let bounds = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as _, size_of::<RECT>() as u32).or_else(|_| GetWindowRect(h, &mut r));
            if cloaked == 0 && bounds.is_ok() && r.left <= mine.left + 8 && r.top <= mine.top + 8 && r.right >= mine.right - 8 && r.bottom >= mine.bottom - 8 { return true; }
        }
        false
    }
}

impl<A: App> Outer<A> {
    /// Seconds until the next frame is due (0 or less: now); None: nothing asks for one.
    fn wait(&self) -> Option<f64> {
        let w = unsafe { &*self.win.get() };
        let moves = w.ui.moving || w.ui.again;
        if w.minimized && unsafe { IsIconic(w.hwnd) }.as_bool() { return None; }
        let now = w.ui.waker.clock();
        // Windows does not tell when it can be seen again: a look a second, for one that has something to show then.
        if w.occluded || w.covered { return (self.due.get() || moves || w.owed || w.deadline.is_some() || w.ui.live.is_some()).then_some(w.looked + 1.0 - now); }
        if self.due.get() { return Some(w.retry - now); }
        if moves {
            let calm = w.moving_since.is_some_and(|s| now - s.max(w.touched) > 1.0);
            // A little less than a sixtieth: a 60 Hz screen never waits for its next but one.
            return Some(w.retry.max(if calm { w.begun + 1.0 / 75.0 } else { 0.0 }) - now);
        }
        [w.deadline, w.live_due()].into_iter().flatten().min_by(f64::total_cmp).map(|d| d.max(w.retry) - now)
    }
    /// What `wait` said is due.
    fn tick(&self) {
        let w = unsafe { &mut *self.win.get() };
        // Nothing to answer and nothing to write anew: only what changes by itself.
        let still = !self.due.get() && !w.ui.moving && !w.ui.again && !w.owed && !w.ui.acts.any && !w.occluded && !w.covered && w.deadline.is_none_or(|d| d > w.ui.waker.clock());
        if !still || w.live_due().is_none() || self.busy.replace(true) { return self.step(); }
        w.live();
        self.busy.set(false);
    }
    fn step(&self) {
        if self.busy.replace(true) { self.due.set(true); return; }
        let w = unsafe { &mut *self.win.get() };
        self.due.set(false);
        let after = w.frame();
        self.busy.set(false);
        self.after(after);
        if self.close.take() { unsafe { let _ = PostMessageW(Some(w.hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); } }
    }
    /// What must happen outside the frame, as it runs Windows's own loops.
    fn after(&self, (cmds, files): (Vec<Cmd>, Option<Vec<PathBuf>>)) {
        let w = unsafe { &mut *self.win.get() };
        let hwnd = w.hwnd;
        unsafe {
            if let Some(files) = files {
                SetTimer(Some(hwnd), 1, 15, None);
                let _ = ReleaseCapture();
                if let Err(e) = drag_out(hwnd, &files) { rune_core::warn!("drag out: {e}"); }
                let _ = KillTimer(Some(hwnd), 1);
                w.ui.on_cancel();
                self.due.set(true);
            }
            for c in cmds {
                match c {
                    Cmd::Minimize => { let _ = ShowWindow(hwnd, SW_MINIMIZE); }
                    Cmd::ToggleMaximize => { let _ = ShowWindow(hwnd, if IsZoomed(hwnd).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); }
                    Cmd::Close => { let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0)); }
                    Cmd::Title(t) => { let _ = SetWindowTextW(hwnd, PCWSTR(wide(t).as_ptr())); }
                    Cmd::GiveBack => { if let Some(g) = &mut w.gfx { g.trim(); } self.due.set(true); }
                    Cmd::Front => { if IsIconic(hwnd).as_bool() { let _ = ShowWindow(hwnd, SW_RESTORE); } let _ = SetForegroundWindow(hwnd); }
                    Cmd::Fullscreen(on) => {
                        self.full.set(on);
                        self.busy.set(true);
                        w.fullscreen(on);
                        self.busy.set(false);
                        w.resized();
                        self.due.set(true);
                    }
                }
            }
        }
    }
    /// Input that would mix with input not yet answered: that is answered first (nothing is drawn).
    fn flush(&self) {
        let w = unsafe { &mut *self.win.get() };
        if !w.ui.acts.any || self.busy.replace(true) { return; }
        let after = w.logic();
        self.busy.set(false);
        self.after(after);
    }
}

impl<A: App> Win<A> {
    fn scale(&self) -> f32 { unsafe { GetDpiForWindow(self.hwnd).max(96) as f32 / 96.0 } }
    fn resized(&mut self) {
        let mut r = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut r);
            self.ui.scale = self.scale();
            self.ui.size = vec2(r.right as f32, r.bottom as f32) * (1.0 / self.ui.scale);
            self.ui.win.maximized = IsZoomed(self.hwnd).as_bool();
            let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
            if !self.ui.win.fullscreen && GetWindowPlacement(self.hwnd, &mut p).is_ok() {
                let mut n = p.rcNormalPosition;
                if !self.ui.win.maximized && !self.minimized { let _ = GetWindowRect(self.hwnd, &mut n); }
                self.ui.win.placement = Placement { x: n.left, y: n.top, w: n.right - n.left, h: n.bottom - n.top, maximized: self.ui.win.maximized };
            }
        }
    }
    fn logic(&mut self) -> (Vec<Cmd>, Option<Vec<PathBuf>>) {
        let (ui, app) = (&mut self.ui, &mut self.app);
        let light = ui.theme.light;
        ui.run(ui.waker.clock(), &mut |ui| app.frame(ui));
        if ui.theme.light != light { dress(self.hwnd, !ui.theme.light); }
        self.deadline = ui.wake_in.map(|s| ui.now + s);
        (std::mem::take(&mut ui.cmds), ui.files_out.take())
    }
    /// Twice a second is enough for one that nobody has touched for long.
    fn live_every(&self) -> Option<f64> { self.ui.live.as_ref().map(|l| if self.left.is_some_and(|t| self.ui.waker.clock() - t > 60.0) { l.0.max(0.5) } else { l.0 }) }
    fn live_due(&self) -> Option<f64> { self.live_every().map(|e| self.live_at + e) }
    /// The last frame once more, where what changes by itself in it did.
    fn live(&mut self) {
        let now = self.ui.waker.clock();
        if self.live_due().is_none_or(|t| t > now) || unsafe { IsIconic(self.hwnd) }.as_bool() { return; }
        // From when it was due, so that it keeps its rate; from now after a pause.
        let every = self.live_every().unwrap_or(0.0);
        self.live_at = if now - self.live_at < every * 2.0 { self.live_at + every } else { now };
        if now - self.looked > 1.0 {
            self.looked = now;
            self.covered = covered(self.hwnd);
            if self.covered { return self.rest(); }
        }
        let Some((_, look)) = self.ui.live.clone() else { return };
        if !look() { return; }
        if let Some(c) = &self.chain && !c.wait.is_invalid() { unsafe { WaitForSingleObject(c.wait, 200); } }
        self.show();
    }
    /// Another window lies over it: after a minute what can be made again goes.
    fn rest(&self) { unsafe { SetTimer(Some(self.hwnd), RESTED, RESTED_MS, None); } }
    fn frame(&mut self) -> (Vec<Cmd>, Option<Vec<PathBuf>>) {
        // (It may have been minimised, or brought back, while the program's own code ran.)
        self.minimized = unsafe { IsIconic(self.hwnd) }.as_bool();
        if self.minimized { return (vec![], None); }
        self.owed = true;
        if self.occluded {
            self.looked = self.ui.waker.clock();
            let still = self.chain.as_ref().is_some_and(|c| unsafe { c.swap.Present(0, DXGI_PRESENT_TEST) } == DXGI_STATUS_OCCLUDED);
            if still { return (vec![], None); }
            self.occluded = false;
        }
        // A size that changed while the program's own code ran (a file dialog's loop).
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut r); }
        if (vec2(r.right as f32, r.bottom as f32) * (1.0 / self.ui.scale) - self.ui.size).len() > 0.01 || self.scale() != self.ui.scale { self.resized(); }
        let now = self.ui.waker.clock();
        if self.covered || now - self.looked > 1.0 {
            self.looked = now;
            let was = std::mem::replace(&mut self.covered, covered(self.hwnd));
            if self.covered { if !was { self.rest(); } return (vec![], None); }
        }
        if let Some(c) = &self.chain && !c.wait.is_invalid() { unsafe { WaitForSingleObject(c.wait, 200); } }
        self.owed = false;
        self.begun = self.ui.waker.clock();
        let after = self.logic();
        self.moving_since = if self.ui.moving || self.ui.again { self.moving_since.or(Some(self.begun)) } else { None };
        self.live_at = self.begun;
        self.show();
        self.place_ime();
        self.place_cursor();
        after
    }
    fn show(&mut self) {
        if let Err(e) = self.draw() {
            self.failures += 1;
            if self.failures < 3 || self.failures.is_multiple_of(50) { rune_core::warn!("drawing: {e}"); }
            self.renew();
            self.ui.again = true;
            // At once the first time; a driver that is being replaced is gone for some seconds.
            self.retry = self.ui.waker.clock() + if self.failures < 2 { 0.0 } else { (0.05 * self.failures as f64).min(1.0) };
        } else { self.failures = 0; }
    }
    fn draw(&mut self) -> Result<()> {
        let mut r = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut r); }
        let size = (r.right.max(1) as u32, r.bottom.max(1) as u32);
        let Some(g) = &mut self.gfx else { return Err(E_FAIL.into()) };
        unsafe {
            if let Some(c) = &mut self.chain && c.size != size {
                c.target = None;
                g.settle();
                c.swap.ResizeBuffers(0, size.0, size.1, DXGI_FORMAT_UNKNOWN, if c.wait.is_invalid() { DXGI_SWAP_CHAIN_FLAG(0) } else { DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT })?;
                c.size = size;
            }
            if self.chain.is_none() { self.chain = Some(chain(g, self.hwnd, size)?); }
            let c = self.chain.as_mut().unwrap();
            if c.target.is_none() { c.target = Some(g.target_of(&c.swap.GetBuffer::<IDXGISurface>(0)?)?); }
            g.begin(c.target.as_ref().unwrap(), self.ui.scale);
            crate::paint::draw(&mut self.ui, g);
            g.end()?;
            let hr = c.swap.Present(1, DXGI_PRESENT(0));
            if hr == DXGI_STATUS_OCCLUDED { self.occluded = true; Ok(()) } else { hr.ok() }
        }
    }
    /// After a lost device: everything of the graphics card is made anew.
    fn renew(&mut self) {
        let lost = self.gfx.as_ref().is_none_or(|g| g.lost());
        self.chain = None;
        if let Some(g) = &self.gfx { g.settle(); }
        if !lost && self.failures < 5 { return; }
        self.gfx = None;
        self.ui.d3d = None;
        self.ui.thumbs.device_lost();
        // Windows's software device only when the card stays away: once taken it is kept.
        let make = if self.failures < 20 { gpu::card } else { gpu::device };
        let Ok(d) = self.app.device_lost().map_or_else(make, Ok) else { return };
        self.gfx = Gfx::new(&self.ui.f, d.clone()).inspect_err(|e| rune_core::warn!("device: {e}")).ok();
        if let Some(g) = &self.gfx { g.text_params(self.ui.fonts.params.as_ref()); }
        self.ui.d3d = Some(d);
        self.ui.device_epoch += 1;
        self.watch_device();
    }
    /// A window that rests is drawn again when its device goes, too: what it showed is gone with it.
    fn watch_device(&mut self) {
        self.removed = None;
        let Some(d) = self.gfx.as_ref().and_then(|g| g.d3d.cast::<ID3D11Device4>().ok()) else { return };
        if let Some(e) = Event::new() && unsafe { d.RegisterDeviceRemovedEvent(e.0) }.is_ok() { self.removed = Some(e); }
    }
    /// The shape follows what lies under a pointer that rests, too.
    fn place_cursor(&mut self) {
        let c = self.ui.cursor_now();
        if std::mem::replace(&mut self.cursor, c) != c && self.ui.inside && !self.on_frame { show_cursor(c); }
    }
    fn fullscreen(&mut self, on: bool) {
        unsafe {
            if on && self.before_full.is_none() {
                let mut p = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
                let _ = GetWindowPlacement(self.hwnd, &mut p);
                let style = WINDOW_STYLE(GetWindowLongPtrW(self.hwnd, GWL_STYLE) as u32);
                self.before_full = Some((p, style));
                self.ui.win.fullscreen = true;
                let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
                let _ = GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, (style.0 & !WS_OVERLAPPEDWINDOW.0) as isize);
                let r = mi.rcMonitor;
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOP), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
            } else if !on && let Some((p, style)) = self.before_full.take() {
                self.ui.win.fullscreen = false;
                SetWindowLongPtrW(self.hwnd, GWL_STYLE, style.0 as isize);
                let _ = SetWindowPlacement(self.hwnd, &p);
                let _ = SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
            }
        }
    }
    /// The input method is on only in a text field, its list beside the caret.
    fn place_ime(&mut self) {
        unsafe {
            let on = self.ui.caret.is_some();
            if on != self.ime_on {
                self.ime_on = on;
                let _ = ImmAssociateContextEx(self.hwnd, HIMC::default(), if on { IACE_DEFAULT } else { 0 });
            }
            let Some(c) = self.ui.caret else { return };
            let imc = ImmGetContext(self.hwnd);
            if imc.is_invalid() { return; }
            let k = self.ui.scale;
            let at = POINT { x: (c.x * k) as i32, y: (c.y * k) as i32 };
            let area = RECT { left: at.x, top: at.y, right: at.x + 2, bottom: (c.bottom() * k) as i32 };
            let _ = ImmSetCompositionWindow(imc, &COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: at, rcArea: area });
            let _ = ImmSetCandidateWindow(imc, &CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: at, rcArea: area });
            let _ = ImmReleaseContext(self.hwnd, imc);
        }
    }
    fn at(&self, l: LPARAM) -> Vec2 { vec2((l.0 & 0xFFFF) as i16 as f32, (l.0 >> 16 & 0xFFFF) as i16 as f32) * (1.0 / self.ui.scale) }
    fn at_screen(&self, l: LPARAM) -> Vec2 {
        let mut p = POINT { x: (l.0 & 0xFFFF) as i16 as i32, y: (l.0 >> 16 & 0xFFFF) as i16 as i32 };
        unsafe { let _ = ScreenToClient(self.hwnd, &mut p); }
        vec2(p.x as f32, p.y as f32) * (1.0 / self.ui.scale)
    }
    fn track(&mut self, frame: bool) {
        if self.tracking { return; }
        let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: if frame { TME_LEAVE | TME_NONCLIENT } else { TME_LEAVE }, hwndTrack: self.hwnd, dwHoverTime: 0 };
        self.tracking = unsafe { TrackMouseEvent(&mut t) }.is_ok();
    }
}

fn chain(g: &Gfx, hwnd: HWND, size: (u32, u32)) -> Result<Chain> {
    unsafe {
        let dxgi: IDXGIDevice = g.d3d.cast()?;
        let f: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        let mut d = DXGI_SWAP_CHAIN_DESC1 { Width: size.0, Height: size.1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2, Scaling: DXGI_SCALING_NONE, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, AlphaMode: DXGI_ALPHA_MODE_IGNORE, Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32, ..Default::default() };
        let make = |d: &DXGI_SWAP_CHAIN_DESC1| f.CreateSwapChainForHwnd(&g.d3d, hwnd, d, None, None);
        let swap = make(&d).or_else(|_| {
            // An old driver or Wine: no waiting on a frame, and the plainest flip.
            (d.Flags, d.SwapEffect, d.Scaling, d.AlphaMode) = (0, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_SCALING_STRETCH, DXGI_ALPHA_MODE_UNSPECIFIED);
            make(&d)
        }).or_else(|_| { (d.SwapEffect, d.BufferCount) = (DXGI_SWAP_EFFECT_DISCARD, 1); make(&d) })?;
        let _ = f.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER | DXGI_MWA_NO_WINDOW_CHANGES);
        let mut wait = HANDLE::default();
        if d.Flags != 0 && let Ok(s2) = swap.cast::<IDXGISwapChain2>() { let _ = s2.SetMaximumFrameLatency(1); wait = s2.GetFrameLatencyWaitableObject(); }
        let occlusion = f.RegisterOcclusionStatusWindow(hwnd, WM_OCCLUSION).ok().map(|c| (f, c));
        Ok(Chain { swap, target: None, wait, size, occlusion })
    }
}

fn show_cursor(c: Cursor) {
    let name = match c {
        Cursor::Arrow => IDC_ARROW, Cursor::Hand => IDC_HAND, Cursor::Text => IDC_IBEAM, Cursor::SizeX => IDC_SIZEWE, Cursor::SizeY => IDC_SIZENS, Cursor::SizeAll | Cursor::Grab => IDC_SIZEALL,
        Cursor::SizeDiag => IDC_SIZENWSE, Cursor::SizeDiag2 => IDC_SIZENESW, Cursor::Cross => IDC_CROSS, Cursor::No => IDC_NO,
        Cursor::Hidden => { unsafe { SetCursor(None); } return; }
    };
    unsafe { SetCursor(LoadCursorW(None, name).ok()); }
}
fn mods() -> Mods { let d = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0; Mods { ctrl: d(VK_CONTROL), shift: d(VK_SHIFT), alt: d(VK_MENU) } }
fn frame_px(hwnd: HWND) -> i32 { unsafe { let d = GetDpiForWindow(hwnd); GetSystemMetricsForDpi(SM_CYFRAME, d) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, d) } }

unsafe extern "system" fn proc<A: App>(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let outer = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Outer<A>;
        // (A window without a title bar, as under Wine, has nothing to take over.)
        if msg == WM_NCCALCSIZE && wp.0 != 0 && (GetWindowLongPtrW(h, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0 || (!outer.is_null() && (*outer).full.get())) {
            // Windows keeps its edges (resizing, shadow, round corners); only the title bar's strip becomes ours.
            let r = &mut (*(lp.0 as *mut NCCALCSIZE_PARAMS)).rgrc[0];
            if !outer.is_null() && (*outer).full.get() { return LRESULT(0); }
            let top = r.top;
            DefWindowProcW(h, msg, wp, lp);
            r.top = top;
            if IsZoomed(h).as_bool() {
                r.top += frame_px(h);
                // A task bar that hides itself needs a strip of the screen to come back from.
                let mut a = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
                if SHAppBarMessage(ABM_GETSTATE, &mut a) as u32 & ABS_AUTOHIDE != 0 { r.bottom -= 2; }
            }
            return LRESULT(0);
        }
        if outer.is_null() { return DefWindowProcW(h, msg, wp, lp); }
        let o = &*outer;
        if o.busy.get() {
            if matches!(msg, WM_SIZE | WM_PAINT | WM_WAKE | WM_ACTIVATE | WM_DPICHANGED | WM_DISPLAYCHANGE) { o.due.set(true); }
            // Windows's own answer would take the window from under the code that runs.
            if msg == WM_CLOSE { o.close.set(true); return LRESULT(0); }
            if msg == WM_DESTROY { PostQuitMessage(0); }
            return DefWindowProcW(h, msg, wp, lp);
        }
        {
            let w = &mut *o.win.get();
            o.busy.set(true);
            let taken = w.app.message(h, msg, wp, lp);
            o.busy.set(false);
            if let Some(r) = taken { o.due.set(true); return r; }
        }
        handle(o, h, msg, wp, lp).unwrap_or_else(|| DefWindowProcW(h, msg, wp, lp))
    }
}

unsafe fn handle<A: App>(o: &Outer<A>, h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    unsafe {
        let w = &mut *o.win.get();
        const DONE: Option<LRESULT> = Some(LRESULT(0));
        if matches!(msg, WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYFIRST..=WM_KEYLAST) { w.touched = w.ui.waker.clock(); }
        let caption = || matches!(wp.0 as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE);
        match msg {
            WM_DESTROY => { let _ = RevokeDragDrop(h); PostQuitMessage(0); return DONE; }
            WM_CLOSE => {
                o.busy.set(true);
                let yes = w.app.closing(&mut w.ui);
                o.busy.set(false);
                o.due.set(true);
                if yes { let _ = DestroyWindow(h); }
                return DONE;
            }
            WM_ERASEBKGND => return Some(LRESULT(1)),
            WM_PAINT => { let _ = ValidateRect(Some(h), None); o.step(); return DONE; }
            WM_WAKE => {
                w.ui.waker.taken();
                o.busy.set(true);
                w.app.woken(&mut w.ui);
                o.busy.set(false);
                o.due.set(true);
                return DONE;
            }
            // Windows ends (or signs out): no question can be answered now, but what waits is written.
            WM_ENDSESSION if wp.0 != 0 => { o.busy.set(true); w.app.closing(&mut w.ui); o.busy.set(false); return DONE; }
            WM_DISPLAYCHANGE => o.due.set(true),
            WM_OCCLUSION => { o.due.set(true); return DONE; }
            WM_TIMER => {
                if wp.0 == RESTED {
                    let _ = KillTimer(Some(h), RESTED);
                    if w.minimized || w.covered { if let Some(g) = &mut w.gfx { g.trim(); } w.ui.thumbs.rest(); rune_win::trim(); }
                } else if wp.0 == 2 { let _ = KillTimer(Some(h), 2); if w.minimized { if let Some(g) = &mut w.gfx { g.trim(); } w.rest(); } }
                else if o.wait().is_some_and(|s| s <= 0.0) { o.tick(); }
                return DONE;
            }
            WM_ENTERSIZEMOVE | WM_ENTERMENULOOP => { SetTimer(Some(h), 1, 15, None); }
            WM_EXITSIZEMOVE | WM_EXITMENULOOP => { let _ = KillTimer(Some(h), 1); w.resized(); o.due.set(true); }
            WM_SIZE => {
                w.minimized = wp.0 as u32 == SIZE_MINIMIZED;
                if w.minimized { SetTimer(Some(h), 2, 2000, None); return DONE; }
                w.resized();
                w.covered = false;
                // At once, so the picture keeps up with the edge being dragged.
                if IsWindowVisible(h).as_bool() { o.step(); }
                return DONE;
            }
            WM_MOVE => { if !w.minimized { w.resized(); } }
            WM_DPICHANGED => {
                let r = &*(lp.0 as *const RECT);
                let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                w.resized();
                o.due.set(true);
                return DONE;
            }
            WM_GETMINMAXINFO => {
                let m = &mut *(lp.0 as *mut MINMAXINFO);
                let k = w.scale();
                m.ptMinTrackSize = POINT { x: (w.min.0 * k) as i32, y: (w.min.1 * k) as i32 };
                return DONE;
            }
            WM_SETTINGCHANGE => w.ui.win.wheel_px = wheel_px(),
            WM_ACTIVATE => {
                w.ui.win.active = wp.0 as u32 & 0xFFFF != WA_INACTIVE;
                w.left = (!w.ui.win.active).then(|| w.ui.waker.clock());
                w.covered = false;
                o.due.set(true);
            }
            WM_KILLFOCUS => { w.ui.mods = Mods::NONE; w.ui.ime = None; }

            WM_NCHITTEST => {
                let d = DefWindowProcW(h, msg, wp, lp);
                if d.0 as u32 != HTCLIENT { return Some(d); }
                let p = w.at_screen(lp);
                let (full, max) = (w.ui.win.fullscreen, IsZoomed(h).as_bool());
                if !full && !max && p.y < 5.0 {
                    return Some(LRESULT(if p.x < 12.0 { HTTOPLEFT } else if p.x > w.ui.size.x - 12.0 { HTTOPRIGHT } else { HTTOP } as isize));
                }
                return Some(LRESULT(match w.ui.caption_at(p) {
                    Some(Caption::Drag) if !full => HTCAPTION, Some(Caption::Min) => HTMINBUTTON, Some(Caption::Max) => HTMAXBUTTON, Some(Caption::Close) => HTCLOSE, _ => HTCLIENT,
                } as isize));
            }
            // The caption buttons are ours, but Windows must know them (its snap layouts open on the maximise one).
            WM_NCMOUSEMOVE => {
                w.track(true);
                w.on_frame = true;
                if w.ui.press.is_some() && GetKeyState(VK_LBUTTON.0 as i32) >= 0 { w.ui.on_cancel(); o.due.set(true); }
                let p = w.at_screen(lp);
                if w.ui.on_move(p) { o.due.set(true); }
                if caption() { return DONE; }
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if caption() => { let p = w.at_screen(lp); w.ui.on_move(p); o.flush(); w.ui.on_press(false); o.due.set(true); return DONE; }
            WM_NCLBUTTONUP if caption() => { let p = w.at_screen(lp); w.ui.on_move(p); o.flush(); w.ui.on_release(); o.due.set(true); return DONE; }
            // A press on the window's own strip still closes what is open and ends typing.
            WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => { o.flush(); w.ui.on_press(false); w.ui.on_cancel(); o.step(); }

            WM_MOUSEMOVE => {
                w.track(false);
                w.on_frame = false;
                // Let go where no message came from (a caption button takes no hold of the mouse).
                if w.ui.press.is_some() && wp.0 as u32 & MK_LBUTTON.0 == 0 { w.ui.on_cancel(); o.due.set(true); }
                let p = w.at(lp); if w.ui.on_move(p) { o.due.set(true); }
                return DONE;
            }
            WM_MOUSELEAVE | WM_NCMOUSELEAVE => { w.tracking = false; if w.ui.on_leave() { o.due.set(true); } return DONE; }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN | WM_RBUTTONDBLCLK => {
                let p = w.at(lp);
                w.ui.mods = mods();
                w.ui.on_move(p);
                o.flush();
                let right = matches!(msg, WM_RBUTTONDOWN | WM_RBUTTONDBLCLK);
                w.ui.on_press(right);
                if !right { SetCapture(h); }
                o.due.set(true);
                return DONE;
            }
            WM_LBUTTONUP => { let p = w.at(lp); w.ui.on_move(p); o.flush(); w.ui.on_release(); let _ = ReleaseCapture(); o.due.set(true); return DONE; }
            // The middle and side buttons are keys (4, 5 and 6), as in a hotkey.
            WM_MBUTTONDOWN | WM_XBUTTONDOWN => {
                w.ui.mods = mods();
                let p = w.at(lp);
                w.ui.on_move(p);
                w.ui.on_key(Key { vk: if msg == WM_MBUTTONDOWN { 4 } else { 4 + (wp.0 >> 16 & 3) as u16 }, mods: w.ui.mods, repeat: false });
                o.due.set(true);
                return DONE;
            }
            WM_CAPTURECHANGED => { if w.ui.press.is_some() && lp.0 != h.0 as isize { w.ui.on_cancel(); o.due.set(true); } return DONE; }
            WM_MOUSEWHEEL | WM_MOUSEHWHEEL => {
                let n = (wp.0 >> 16 & 0xFFFF) as i16 as f32 / 120.0;
                w.ui.mods = mods();
                let p = w.at_screen(lp);
                w.ui.on_move(p);
                w.ui.on_wheel(if msg == WM_MOUSEWHEEL { vec2(0.0, n) } else { vec2(-n, 0.0) });
                o.due.set(true);
                return DONE;
            }
            WM_SETCURSOR if lp.0 as u32 & 0xFFFF == HTCLIENT => {
                w.cursor = w.ui.cursor_now();
                show_cursor(w.cursor);
                return Some(LRESULT(1));
            }

            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u16;
                w.ui.mods = mods();
                if !w.ui.acts.text.is_empty() { o.flush(); }
                if vk == VK_PROCESSKEY.0 { return None; }
                w.ui.on_key(Key { vk, mods: w.ui.mods, repeat: lp.0 >> 30 & 1 == 1 });
                o.due.set(true);
                // Alt+F4 and Alt+Space stay Windows's, unless a hotkey is being typed.
                if msg == WM_KEYDOWN || w.ui.win.keys_taken || !matches!(vk, 0x73 | 0x20) { return DONE; }
            }
            WM_KEYUP | WM_SYSKEYUP => { w.ui.mods = mods(); return DONE; }
            WM_SYSCHAR if wp.0 != 0x20 || w.ui.win.keys_taken => return DONE,
            WM_CHAR => {
                let c = wp.0 as u16;
                if c < 32 || c == 127 { return DONE; }
                let s = match (char::decode_utf16([w.high, c]).next(), c) {
                    _ if (0xD800..0xDC00).contains(&c) => { w.high = c; return DONE; }
                    (Some(Ok(ch)), 0xDC00..0xE000) => ch,
                    _ => match char::from_u32(c as u32) { Some(ch) => ch, None => return DONE },
                };
                if !w.ui.acts.keys.is_empty() && w.ui.acts.keys.iter().any(|k| k.vk < 0x30) { o.flush(); }
                w.ui.acts.text.push(s);
                w.ui.acts.any = true;
                o.due.set(true);
                return DONE;
            }
            WM_IME_SETCONTEXT => return Some(DefWindowProcW(h, msg, wp, LPARAM(lp.0 & !(ISC_SHOWUICOMPOSITIONWINDOW as isize)))),
            WM_IME_STARTCOMPOSITION => return DONE,
            WM_IME_ENDCOMPOSITION => { w.ui.ime = None; o.due.set(true); return DONE; }
            WM_IME_COMPOSITION => {
                let imc = ImmGetContext(h);
                let read = |what: IME_COMPOSITION_STRING| {
                    let n = ImmGetCompositionStringW(imc, what, None, 0).max(0) as usize;
                    let mut b = vec![0u16; n / 2];
                    ImmGetCompositionStringW(imc, what, Some(b.as_mut_ptr() as _), n as u32);
                    String::from_utf16_lossy(&b)
                };
                let what = lp.0 as u32;
                if what & GCS_RESULTSTR.0 != 0 { o.flush(); let s = read(GCS_RESULTSTR); w.ui.acts.text.push_str(&s); w.ui.ime = None; }
                if what & GCS_COMPSTR.0 != 0 {
                    let s = read(GCS_COMPSTR);
                    let at = ImmGetCompositionStringW(imc, GCS_CURSORPOS, None, 0).max(0) as usize & 0xFFFF;
                    w.ui.ime = (!s.is_empty()).then_some((s, at));
                }
                let _ = ImmReleaseContext(h, imc);
                w.ui.acts.any = true;
                o.due.set(true);
                return DONE;
            }
            _ => {}
        }
        None
    }
}

// ---- Files dragged in and out ----

enum InFiles { Enter(Vec<PathBuf>), Over, Leave, Drop(Vec<PathBuf>) }
#[implement(IDropTarget)]
struct DropIn { outer: usize, act: unsafe fn(usize, InFiles, POINTL) -> bool }
unsafe fn drop_in<A: App>(outer: usize, what: InFiles, at: POINTL) -> bool {
    unsafe {
        let o = &*(outer as *const Outer<A>);
        if o.busy.get() { return false; }
        let w = &mut *o.win.get();
        let mut p = POINT { x: at.x, y: at.y };
        let _ = ScreenToClient(w.hwnd, &mut p);
        let p = vec2(p.x as f32, p.y as f32) * (1.0 / w.ui.scale);
        match what {
            InFiles::Enter(f) => { w.ui.files_over = !f.is_empty(); w.ui.on_move(p); }
            InFiles::Over => { w.ui.on_move(p); }
            InFiles::Leave => { w.ui.files_over = false; w.ui.on_leave(); }
            InFiles::Drop(f) => { w.ui.on_move(p); w.ui.files = Some(f); w.ui.acts.any = true; w.ui.files_over = false; }
        }
        o.step();
        w.ui.files_over && w.ui.takes_files()
    }
}
fn paths_of(d: Option<&IDataObject>) -> Vec<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let Some(d) = d else { return vec![] };
    let f = FORMATETC { cfFormat: CF_HDROP.0, ptd: std::ptr::null_mut(), dwAspect: DVASPECT_CONTENT.0, lindex: -1, tymed: TYMED_HGLOBAL.0 as u32 };
    unsafe {
        let Ok(mut m) = d.GetData(&f) else { return vec![] };
        let drop = HDROP(m.u.hGlobal.0);
        let v = (0..DragQueryFileW(drop, u32::MAX, None).min(5000)).map(|i| {
            let mut b = vec![0u16; DragQueryFileW(drop, i, None) as usize + 1];
            let n = DragQueryFileW(drop, i, Some(&mut b)) as usize;
            PathBuf::from(std::ffi::OsString::from_wide(&b[..n]))
        }).collect();
        ReleaseStgMedium(&mut m);
        v
    }
}
impl DropIn_Impl {
    fn tell(&self, what: InFiles, at: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        let yes = unsafe { (self.act)(self.outer, what, *at) };
        if !effect.is_null() { unsafe { *effect = if yes { DROPEFFECT_COPY } else { DROPEFFECT_NONE }; } }
        Ok(())
    }
}
impl IDropTarget_Impl for DropIn_Impl {
    fn DragEnter(&self, d: windows_core::Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, at: &POINTL, e: *mut DROPEFFECT) -> Result<()> { self.tell(InFiles::Enter(paths_of(d.as_ref())), at, e) }
    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, at: &POINTL, e: *mut DROPEFFECT) -> Result<()> { self.tell(InFiles::Over, at, e) }
    fn DragLeave(&self) -> Result<()> { self.tell(InFiles::Leave, &POINTL::default(), std::ptr::null_mut()) }
    fn Drop(&self, d: windows_core::Ref<IDataObject>, _: MODIFIERKEYS_FLAGS, at: &POINTL, e: *mut DROPEFFECT) -> Result<()> { self.tell(InFiles::Drop(paths_of(d.as_ref())), at, e) }
}
/// Hands files to Windows's drag and drop until they are let go: a copy, with the shell's own picture of them.
fn drag_out(hwnd: HWND, files: &[PathBuf]) -> Result<()> {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = files.iter().map(|f| ILCreateFromPathW(PCWSTR(wide(f).as_ptr())) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        if ids.is_empty() { return Err(ERROR_FILE_NOT_FOUND.into()); }
        let r = SHCreateShellItemArrayFromIDLists(&ids).and_then(|a| {
            let d: IDataObject = a.BindToHandler(None, &BHID_DataObject)?;
            SHDoDragDrop(Some(hwnd), &d, None, DROPEFFECT_COPY)
        });
        for i in ids { ILFree(Some(i)); }
        r.map(|_| ())
    }
}

/// Words onto the clipboard.
pub fn copy_text(s: &str) -> bool {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    let u = wide(s.replace("\r\n", "\n").replace('\n', "\r\n"));
    unsafe {
        // Another program may hold it for a moment.
        if !(0..5).any(|i| { if i > 0 { std::thread::sleep(std::time::Duration::from_millis(10)); } OpenClipboard(None).is_ok() }) { return false; }
        let _ = EmptyClipboard();
        let ok = GlobalAlloc(GMEM_MOVEABLE, u.len() * 2).is_ok_and(|g| {
            let p = GlobalLock(g) as *mut u16;
            if p.is_null() { return false; }
            std::ptr::copy_nonoverlapping(u.as_ptr(), p, u.len());
            let _ = GlobalUnlock(g);
            SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(g.0))).is_ok()
        });
        let _ = CloseClipboard();
        ok
    }
}
pub fn paste_text() -> Option<String> {
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    unsafe {
        OpenClipboard(None).ok()?;
        let s = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if p.is_null() { return None; }
            let s = rune_win::from_wide(std::slice::from_raw_parts(p, GlobalSize(g) / 2));
            let _ = GlobalUnlock(g);
            Some(s.replace("\r\n", "\n"))
        });
        let _ = CloseClipboard();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;
    use std::time::{Duration, Instant};
    #[derive(Default)]
    struct Seen { frames: AtomicU32, looks: AtomicU32 }
    struct Page { seen: Arc<Seen>, live: bool, until: Instant }
    impl App for Page {
        fn frame(&mut self, ui: &mut Ui) {
            self.seen.frames.fetch_add(1, Ordering::Relaxed);
            if Instant::now() > self.until { ui.command(Cmd::Close); }
            if self.live { let s = self.seen.clone(); ui.live(30, move || { s.looks.fetch_add(1, Ordering::Relaxed); true }); }
        }
    }
    /// A window for so long; what `look` finds now and then: frames written and looks at what changes by itself.
    fn shown(live: bool, seconds: f32, look: impl FnOnce(&Seen) + Send + 'static) {
        let seen = Arc::new(Seen::default());
        let (s, long) = (seen.clone(), Duration::from_secs_f32(seconds));
        let page = Page { seen, live, until: Instant::now() + long };
        let mut looks = None;
        run_with(WindowOptions { size: (300.0, 200.0), min_size: (100.0, 100.0), ..Default::default() }, |ui| {
            let waker = ui.waker();
            looks = Some(std::thread::spawn(move || {
                // The window ends whatever was found.
                let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look(&s)));
                while waker.0.hwnd.load(Ordering::Acquire) != 0 { waker.wake(); wait(50); }
                found.unwrap();
            }));
            page
        }).unwrap();
        looks.unwrap().join().unwrap();
    }
    fn counts(s: &Seen) -> (u32, u32) { (s.frames.load(Ordering::Relaxed), s.looks.load(Ordering::Relaxed)) }
    fn wait(ms: u64) { std::thread::sleep(Duration::from_millis(ms)); }
    #[test]
    fn a_resting_window_writes_nothing() {
        shown(false, 2.0, |s| {
            wait(1000);
            let before = counts(s);
            wait(900);
            assert_eq!(counts(s), before);
        });
    }
    #[test]
    fn what_changes_by_itself_is_drawn_and_not_written() {
        shown(true, 6.5, |s| {
            wait(1000);
            let before = counts(s);
            wait(1000);
            let after = counts(s);
            assert!(after.0 - before.0 <= 1 && (8..=36).contains(&(after.1 - before.1)), "{before:?} {after:?}");
            // Under another window nothing is looked at, and once that is gone it goes on by itself.
            let (up, down) = std::sync::mpsc::channel::<()>();
            let over = std::thread::spawn(move || unsafe {
                let h = CreateWindowExW(WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW, windows::core::w!("STATIC"), PCWSTR::null(), WS_POPUP | WS_VISIBLE, 0, 0, 1600, 1000, None, None, None, None).unwrap();
                let mut m = MSG::default();
                while down.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty) { while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); } wait(5); }
                let _ = DestroyWindow(h);
            });
            wait(1300);
            let before = counts(s);
            wait(700);
            let covered = counts(s);
            drop(up);
            over.join().unwrap();
            wait(1700);
            let after = counts(s);
            assert!(covered.1 == before.1 && after.1 > covered.1 + 5, "{before:?} {covered:?} {after:?}");
        });
    }
}
