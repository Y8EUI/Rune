//! The windows the sites' pages live in: plain Win32, a line on top (what Rune is doing, the file to drag in by hand), the page
//! under it. They work off screen and come up only when the user is needed, never over a game, and never in a screen capture:
//! they show sign-ins and codes. Everything here belongs to the thread that made it.
use super::com::Controller;
use crate::files;
use rune_core::text;
use rune_win::{fore, http::Cancel, wide};
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};
use windows::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// Sent from other threads: come up, or go.
pub const REVEAL: u32 = WM_APP + 1;
pub const CLOSE: u32 = WM_APP + 2;

const BACK: COLORREF = rgb(0x1A1514);
const SURFACE: COLORREF = rgb(0x2A2321);
const HOT: COLORREF = rgb(0x3A302D);
const EDGE: COLORREF = rgb(0x4A3E3A);
const WORDS: COLORREF = rgb(0xF3ECEA);
const fn rgb(c: u32) -> COLORREF { COLORREF((c & 0xFF) << 16 | c & 0xFF00 | c >> 16) }

/// Why waiting ended early: the window was closed, or the job cancelled.
#[derive(Debug, PartialEq)]
pub struct Stopped;

pub struct Win {
    pub hwnd: HWND,
    pub controller: RefCell<Option<Controller>>,
    popup: bool,
    closed: Cell<bool>,
    /// The browser in it crashed.
    pub broken: Cell<bool>,
    on_screen: Cell<bool>,
    line: RefCell<(String, COLORREF)>,
    /// The file to post, offered on the line; None: only the words.
    file: RefCell<Option<PathBuf>>,
    /// The two buttons (drag the file, show it in its folder), and the one under the mouse.
    buttons: Cell<[RECT; 2]>,
    hot: Cell<usize>,
}

fn class() -> PCWSTR {
    static ONCE: std::sync::Once = std::sync::Once::new();
    const NAME: PCWSTR = w!("RuneShareSite");
    ONCE.call_once(|| unsafe {
        let icon = wide(rune_core::paths::asset("app.ico"));
        let load = |size| LoadImageW(None, PCWSTR(icon.as_ptr()), IMAGE_ICON, size, size, LR_LOADFROMFILE).map(|h| HICON(h.0)).unwrap_or_default();
        let c = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
            hIcon: load(32), hIconSm: load(16),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hbrBackground: CreateSolidBrush(BACK),
            lpszClassName: NAME,
            ..Default::default()
        };
        RegisterClassExW(&c);
    });
    NAME
}

impl Win {
    /// Off screen, not in the taskbar, never activated. `size` in unscaled pixels; an owned one (a popup) closes with its owner.
    pub fn new(title: &str, size: (i32, i32), owner: Option<&Win>) -> Result<Rc<Win>> {
        unsafe {
            let dpi = owner.map_or_else(|| GetDpiForSystem(), |o| GetDpiForWindow(o.hwnd)).max(96) as i32;
            let rtl = if text::rtl() { WS_EX_LAYOUTRTL | WS_EX_NOINHERITLAYOUT } else { WINDOW_EX_STYLE(0) };
            let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | rtl, class(), PCWSTR(wide(title).as_ptr()), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, -32000, -32000,
                size.0 * dpi / 96, size.1 * dpi / 96, owner.map(|o| o.hwnd), None, None, None)?;
            let win = Rc::new(Win {
                hwnd, controller: RefCell::new(None), popup: owner.is_some(), closed: Cell::new(false), broken: Cell::new(false), on_screen: Cell::new(false),
                line: RefCell::new((String::new(), WORDS)), file: RefCell::new(None), buttons: Cell::default(), hot: Cell::new(usize::MAX),
            });
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, Rc::into_raw(win.clone()) as isize);
            let on = BOOL(1);
            let _ = DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4);
            let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            Ok(win)
        }
    }
    pub fn closed(&self) -> bool { self.closed.get() }
    pub fn on_screen(&self) -> bool { self.on_screen.get() }
    pub fn close(&self) { if !self.closed() { unsafe { let _ = DestroyWindow(self.hwnd); } } }
    pub fn title(&self, t: &str) { unsafe { let _ = SetWindowTextW(self.hwnd, PCWSTR(wide(t).as_ptr())); } }
    pub fn offer_file(&self, f: Option<PathBuf>) { *self.file.borrow_mut() = f; self.layout(); }

    /// The line over the page, from its text key.
    pub fn say(&self, key: &str) {
        let colour = match key {
            "share.pub.posted" | "accounts.signedIn" => rgb(0x7FCF9A),
            "share.pub.manual" | "share.pub.login" | "share.pub.check" | "share.pub.pressPost" | "share.pub.pressPublish" | "share.site.googleBlocked" | "share.site.googleBlockedYouTube" => rgb(0xF2B661),
            _ => rgb(0xF48BA4),
        };
        *self.line.borrow_mut() = (text::t(key), colour);
        self.layout();
    }

    /// On screen, for the user to sign in, press Post or finish. It takes the focus only from Rune itself: over a game being
    /// played it waits behind it, on the taskbar.
    pub fn reveal(&self) {
        unsafe {
            let front = GetForegroundWindow();
            let app = fore::front();
            let ours = app.as_ref().is_none_or(|a| a.pid == std::process::id() || a.exe.eq_ignore_ascii_case("RuneRecorder") || a.exe.eq_ignore_ascii_case("RuneStudio"));
            // The desktop or the taskbar in front is no game: under them the window would be hidden for good.
            let desktop = app.is_some_and(|a| a.exe.eq_ignore_ascii_case("explorer"));
            if !self.on_screen.replace(true) {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
                let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) & !((WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize);
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style | WS_EX_APPWINDOW.0 as isize);
                let (mut r, mut m) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
                let _ = GetWindowRect(self.hwnd, &mut r);
                let _ = GetMonitorInfoW(MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY), &mut m);
                let a = m.rcWork;
                let (w, h) = ((r.right - r.left).min(a.right - a.left), (r.bottom - r.top).min(a.bottom - a.top));
                // Shown without the focus it would sit above the game: under it first.
                let move_to = |after: Option<HWND>, flags| SetWindowPos(self.hwnd, after, a.left + (a.right - a.left - w) / 2, a.top + (a.bottom - a.top - h) / 2, w, h, SWP_NOACTIVATE | flags);
                let after = if ours || desktop { None } else { under(front, self.hwnd) };
                if move_to(after, SET_WINDOW_POS_FLAGS(0)).is_err() { let _ = move_to(None, SWP_NOZORDER); } // that window just went
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            if !ours { return; } // restoring a minimized window would give it the focus
            if IsIconic(self.hwnd).as_bool() { let _ = ShowWindow(self.hwnd, SW_RESTORE); }
            let _ = SetForegroundWindow(self.hwnd);
        }
    }
    /// Back off screen, still working.
    pub fn hide(&self) {
        if !self.on_screen.replace(false) { return; }
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_HIDE);
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE) & !(WS_EX_APPWINDOW.0 as isize);
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, style | (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 as isize);
            let _ = SetWindowPos(self.hwnd, None, -32000, -32000, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER);
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
    }

    /// Runs this thread's windows until `done` or `time` is over (then false).
    pub fn wait(&self, cancel: &Cancel, time: Duration, done: impl Fn() -> bool) -> std::result::Result<bool, Stopped> {
        let until = Instant::now() + time;
        loop {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { let _ = TranslateMessage(&m); DispatchMessageW(&m); }
            }
            if self.closed() || cancel.is_cancelled() { return Err(Stopped); }
            if done() { return Ok(true); }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { return Ok(false); }
            unsafe { MsgWaitForMultipleObjectsEx(None, (left.as_millis() as u32).clamp(1, 60_000), QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
        }
    }
    /// A cancelled job wakes this thread, until the guard goes.
    pub fn wakes(&self, cancel: &Cancel) -> rune_win::http::OnCancel {
        let h = self.hwnd.0 as isize;
        cancel.on_cancel(move || unsafe { let _ = PostMessageW(Some(HWND(h as _)), WM_NULL, WPARAM(0), LPARAM(0)); })
    }

    // ------------------------------------------------------------ the line

    fn px(&self, v: i32) -> i32 { v * unsafe { GetDpiForWindow(self.hwnd) }.max(96) as i32 / 96 }
    fn font(&self) -> HFONT {
        unsafe { CreateFontW(-self.px(14), 0, 0, 0, FW_NORMAL.0 as i32, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Segoe UI")) }
    }
    fn labels(&self) -> [String; 2] { [text::t("share.site.drag"), text::t("share.showFile")] }
    /// Places the buttons, the words and the page; gives the words' place and the line's height (0: no line).
    fn measure(&self) -> (RECT, i32) {
        let mut c = RECT::default();
        unsafe { let _ = GetClientRect(self.hwnd, &mut c); }
        let line = self.line.borrow();
        if self.popup && line.0.is_empty() { self.buttons.set(Default::default()); return (RECT::default(), 0); }
        unsafe {
            let dc = GetDC(Some(self.hwnd));
            let font = self.font();
            let old = SelectObject(dc, font.into());
            let (mut end, mut places) = (c.right - self.px(16), [RECT::default(); 2]);
            if self.file.borrow().is_some() {
                for (i, label) in self.labels().iter().enumerate().rev() {
                    let mut r = RECT::default();
                    draw(dc, label, &mut r, DT_CALCRECT | DT_SINGLELINE);
                    let w = r.right + self.px(26);
                    places[i] = RECT { left: end - w, right: end, top: 0, bottom: self.px(32) };
                    end -= w + self.px(8);
                }
                end -= self.px(8);
            }
            let left = self.px(36);
            let mut words = RECT { left, top: 0, right: end.max(left + self.px(80)), bottom: 0 };
            draw(dc, &line.0, &mut words, DT_CALCRECT | DT_WORDBREAK);
            words.right = end.max(left + self.px(80));
            SelectObject(dc, old);
            let _ = DeleteObject(font.into());
            ReleaseDC(Some(self.hwnd), dc);
            let high = (words.bottom + self.px(20)).max(self.px(52));
            for p in &mut places { p.top = (high - self.px(32)) / 2; p.bottom = p.top + self.px(32); }
            self.buttons.set(places);
            let top = (high - words.bottom) / 2;
            words.bottom += top;
            words.top = top;
            (words, high)
        }
    }
    pub fn layout(&self) {
        if self.closed() { return; }
        let (_, high) = self.measure();
        let mut c = RECT::default();
        unsafe {
            let _ = GetClientRect(self.hwnd, &mut c);
            let _ = InvalidateRect(Some(self.hwnd), Some(&RECT { bottom: high.max(1), ..c }), false);
        }
        if let Some(k) = &*self.controller.borrow() { k.bounds(RECT { top: high, bottom: c.bottom.max(high), ..c }); }
    }
    fn paint(&self) {
        unsafe {
            let mut p = PAINTSTRUCT::default();
            let dc = BeginPaint(self.hwnd, &mut p);
            let (mut words, high) = self.measure();
            let mut c = RECT::default();
            let _ = GetClientRect(self.hwnd, &mut c);
            let fill = |r: &RECT, colour| { let b = CreateSolidBrush(colour); FillRect(dc, r, b); let _ = DeleteObject(b.into()); };
            // Until the page is there it covers nothing: all of it is ours.
            fill(&c, BACK);
            if high > 0 {
                let line = self.line.borrow();
                fill(&RECT { top: high - 1, bottom: high, ..c }, EDGE);
                let font = self.font();
                let old = (SelectObject(dc, font.into()), SelectObject(dc, GetStockObject(NULL_PEN)));
                let dot = CreateSolidBrush(line.1);
                let before = SelectObject(dc, dot.into());
                let (x, y, d) = (self.px(16), high / 2 - self.px(4), self.px(10));
                let _ = Ellipse(dc, x, y, x + d, y + d);
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, WORDS);
                // A mirrored window reads right to left by itself.
                draw(dc, &line.0, &mut words, DT_WORDBREAK | DT_NOPREFIX);
                if self.file.borrow().is_some() {
                    let pen = CreatePen(PS_SOLID, 1, EDGE);
                    SelectObject(dc, pen.into());
                    for (i, label) in self.labels().iter().enumerate() {
                        let mut r = self.buttons.get()[i];
                        let b = CreateSolidBrush(if self.hot.get() == i { HOT } else { SURFACE });
                        SelectObject(dc, b.into());
                        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, self.px(14), self.px(14));
                        draw(dc, label, &mut r, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
                        SelectObject(dc, before);
                        let _ = DeleteObject(b.into());
                    }
                    SelectObject(dc, GetStockObject(NULL_PEN));
                    let _ = DeleteObject(pen.into());
                }
                SelectObject(dc, before);
                SelectObject(dc, old.1);
                SelectObject(dc, old.0);
                let _ = DeleteObject(dot.into());
                let _ = DeleteObject(font.into());
            }
            let _ = EndPaint(self.hwnd, &p);
        }
    }
    fn button_at(&self, l: LPARAM) -> usize {
        let (x, y) = (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
        self.buttons.get().iter().position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom).unwrap_or(usize::MAX)
    }
    fn hover(&self, i: usize) {
        if self.hot.replace(i) == i { return; }
        unsafe {
            for r in self.buttons.get() { let _ = InvalidateRect(Some(self.hwnd), Some(&r), false); }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 };
            let _ = TrackMouseEvent(&mut t);
        }
    }

    fn message(&self, m: u32, l: LPARAM) -> Option<LRESULT> {
        unsafe {
            match m {
                WM_PAINT => self.paint(),
                WM_ERASEBKGND => return Some(LRESULT(1)),
                WM_SIZE => self.layout(),
                WM_MOVE => if let Some(k) = &*self.controller.borrow() { k.moved() },
                WM_SETFOCUS => if let Some(k) = &*self.controller.borrow() { k.focus() },
                WM_DPICHANGED => {
                    let r = *(l.0 as *const RECT);
                    let _ = SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                    self.layout();
                }
                WM_GETMINMAXINFO => {
                    let least = if self.popup { (420, 400) } else { (720, 560) };
                    (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: self.px(least.0), y: self.px(least.1) };
                }
                WM_MOUSEMOVE => self.hover(self.button_at(l)),
                WM_MOUSELEAVE => self.hover(usize::MAX),
                WM_SETCURSOR if (l.0 & 0xFFFF) as u32 == HTCLIENT && self.hot.get() < 2 => {
                    SetCursor(LoadCursorW(None, if self.hot.get() == 0 { IDC_SIZEALL } else { IDC_HAND }).ok());
                    return Some(LRESULT(1));
                }
                WM_LBUTTONDOWN => {
                    let file = self.file.borrow().clone(); // let go before the drag's own message loop
                    match (self.button_at(l), file) {
                        (0, Some(f)) => files::drag(self.hwnd, &[f]),
                        (1, Some(f)) => files::reveal(&f),
                        _ => {}
                    }
                }
                REVEAL => self.reveal(),
                CLOSE => { let _ = DestroyWindow(self.hwnd); }
                WM_DESTROY => {
                    self.closed.set(true);
                    let page = self.controller.borrow_mut().take();
                    if let Some(k) = page { k.close(); }
                }
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

/// No words are no call: an empty slice's pointer is not one to read.
unsafe fn draw(dc: HDC, words: &str, r: &mut RECT, format: DRAW_TEXT_FORMAT) {
    if !words.is_empty() { unsafe { DrawTextW(dc, &mut words.encode_utf16().collect::<Vec<_>>(), r, format); } }
}

/// The window to go right under: the one in front, or the window it belongs to; None where it cannot be (nothing there, or one kept on top).
unsafe fn under(mut front: HWND, own: HWND) -> Option<HWND> {
    unsafe {
        while let Ok(o) = GetWindow(front, GW_OWNER) && !o.is_invalid() && IsWindowVisible(o).as_bool() { front = o; }
        let on_top = GetWindowLongPtrW(front, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as isize != 0;
        // Under a game kept on top: at the top of the ordinary windows, which is still under it.
        (!front.is_invalid() && front != own).then_some(if on_top { HWND_TOP } else { front })
    }
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Win;
        if p.is_null() { return DefWindowProcW(h, m, w, l); }
        if m == WM_NCDESTROY {
            SetWindowLongPtrW(h, GWLP_USERDATA, 0);
            drop(Rc::from_raw(p));
            return DefWindowProcW(h, m, w, l);
        }
        // Its own count: a message may close the window it is for.
        Rc::increment_strong_count(p);
        let win = Rc::from_raw(p);
        win.message(m, l).unwrap_or_else(|| DefWindowProcW(h, m, w, l))
    }
}
