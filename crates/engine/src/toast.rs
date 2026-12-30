//! The small card at the top of the screen that says what was saved, and a trophy's own card. Each is a window that lives on
//! a thread of its own only while it shows: it takes no focus, no clicks, and the save card is in no recording.
use crate::art::{self, Canvas, Dib, Font};
use rune_core::{info, text};
use rune_gaming::trophies::{Card, Tier};
use rune_media::images;
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::{QUNS_PRESENTATION_MODE, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon { Saved, Warning, Tip }

/// Ends the card on the screen when another comes.
struct Slot(Mutex<isize>);
static SAVE: Slot = Slot(Mutex::new(0));
static TROPHY: Slot = Slot(Mutex::new(0));

pub fn show(title: &str, detail: &str, icon: Icon) { show_file(title, detail, icon, None); }
/// A click on it opens the window with these arguments.
pub fn show_offer(title: &str, detail: &str, icon: Icon, args: &'static [&'static str]) { card(title, detail, icon, Some(Box::new(move || crate::app::open_window(args)))); }
/// `file`: a click on the card opens it; without one the pointer goes through the card.
pub fn show_file(title: &str, detail: &str, icon: Icon, file: Option<PathBuf>) {
    card(title, detail, icon, file.map(|f| Box::new(move || crate::app::open_window(&["--play", &f.to_string_lossy()])) as _));
}
fn card(title: &str, detail: &str, icon: Icon, click: Option<Box<dyn FnOnce() + Send>>) {
    let (title, detail) = (title.to_string(), detail.to_string());
    let hold = if icon == Icon::Tip || click.is_some() && detail.len() > 60 { 7.0 } else if detail.len() > 90 { 4.0 } else { 2.2 };
    info!("toast: {title}{}{detail}", if detail.is_empty() { "" } else { " | " });
    begin(&SAVE, true, click.is_some(), move |c| {
        let picture = paint(&title, &detail, icon, text::rtl(), c.scale);
        let margin = (16.0 * c.scale) as i32;
        let (x, y) = (c.work.right - picture.w - margin, c.work.top + margin);
        let slide = 14.0 * c.scale;
        let Some(mut film) = Shown::new(picture.w, picture.h) else { return };
        film.dib.pixels().copy_from_slice(&picture.px);
        let clicked = c.play(hold + 0.53, |t, first| {
            let k = if t < 0.18 { 1.0 - (1.0 - t / 0.18).powi(3) } else if t < 0.18 + hold { 1.0 } else { let k = (t - 0.18 - hold) / 0.35; 1.0 - k * k * k };
            film.at = (x + if t < 0.18 { ((1.0 - k) * slide) as i32 } else { 0 }, y);
            film.alpha = (k.clamp(0.0, 1.0) * 255.0) as u8;
            film.put(c.window, first);
            // Nothing moves while it stands: the thread sleeps through it.
            if (0.18..0.18 + hold).contains(&t) { 0.18 + hold - t } else { 0.015 }
        });
        if clicked && let Some(f) = click { f(); }
    });
}

fn begin(slot: &'static Slot, hidden: bool, takes_clicks: bool, run: impl FnOnce(&Stage) + Send + 'static) {
    let stop = unsafe { CreateEventW(None, true, false, None) }.unwrap_or_default();
    let mine = stop.0 as isize;
    {
        let mut s = slot.0.lock().unwrap_or_else(|e| e.into_inner());
        if *s != 0 { unsafe { let _ = SetEvent(HANDLE(*s as _)); } }
        *s = mine;
    }
    let done = std::thread::Builder::new().name("Card".into()).stack_size(256 << 10).spawn(move || {
        rune_win::com(true);
        if let Some(stage) = Stage::new(HANDLE(mine as _), hidden, takes_clicks) { run(&stage); }
        unsafe { windows::Win32::System::Com::CoUninitialize(); }
        let mut s = slot.0.lock().unwrap_or_else(|e| e.into_inner());
        if *s == mine { *s = 0; }
        unsafe { let _ = CloseHandle(HANDLE(mine as _)); }
    });
    if done.is_err() { *slot.0.lock().unwrap_or_else(|e| e.into_inner()) = 0; }
}

thread_local! {
    /// What the pointer did on this thread's card since it was last asked.
    static OVER: Cell<bool> = const { Cell::new(false) };
    static CLICKED: Cell<bool> = const { Cell::new(false) };
}
struct Stage { window: HWND, stop: HANDLE, whole: RECT, work: RECT, scale: f32 }
impl Drop for Stage { fn drop(&mut self) { unsafe { let _ = DestroyWindow(self.window); } } }
impl Stage {
    /// None: the PC is in presentation mode, or no window can be made.
    fn new(stop: HANDLE, hidden: bool, takes_clicks: bool) -> Option<Stage> {
        unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            const NO_ACTIVATE: LRESULT = LRESULT(3);
            match m {
                WM_MOUSEACTIVATE => return NO_ACTIVATE,
                // Only a card that takes clicks hears of the pointer at all.
                WM_SETCURSOR => { unsafe { SetCursor(LoadCursorW(None, IDC_HAND).ok()); } return LRESULT(1); }
                WM_MOUSEMOVE => OVER.set(true),
                WM_LBUTTONUP => CLICKED.set(true),
                _ => return unsafe { DefWindowProcW(h, m, w, l) },
            }
            LRESULT(0)
        }
        unsafe {
            if SHQueryUserNotificationState().is_ok_and(|s| s == QUNS_PRESENTATION_MODE) { info!("card not shown: presentation mode"); return None; }
            let m = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
            let mut i = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
            if !GetMonitorInfoW(m, &mut i).as_bool() { return None; }
            let (mut dpi, mut y) = (96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut y);
            let instance = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance.into(), lpszClassName: w!("RuneCard"), ..Default::default() };
            RegisterClassW(&class);
            let window = CreateWindowExW(WS_EX_LAYERED | if takes_clicks { WINDOW_EX_STYLE(0) } else { WS_EX_TRANSPARENT } | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, w!("RuneCard"), w!("Rune"), WS_POPUP, 0, 0, 1, 1, None, None, Some(instance.into()), None).ok()?;
            if hidden { let _ = SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE); }
            Some(Stage { window, stop, whole: i.rcMonitor, work: i.rcWork, scale: dpi as f32 / 96.0 })
        }
    }
    /// Calls `draw` with the time since the start; it says in how many seconds it wants to be called again. The pointer over
    /// the card holds it. True: it was clicked.
    fn play(&self, seconds: f32, mut draw: impl FnMut(f32, bool) -> f32) -> bool {
        const CAME: Duration = Duration::from_millis(180);
        let mut start = Instant::now();
        let mut first = true;
        loop {
            if OVER.take() && start.elapsed() > CAME { start = Instant::now() - CAME; }
            let t = start.elapsed().as_secs_f32();
            if t >= seconds { return false; }
            let wait = draw(t, std::mem::take(&mut first)).max(0.005);
            unsafe {
                if MsgWaitForMultipleObjects(Some(&[self.stop]), false, (wait * 1000.0) as u32, QS_ALLINPUT) == WAIT_OBJECT_0 { return false; }
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
            }
            if CLICKED.take() { return true; }
        }
    }
}
/// What a card's window shows now.
struct Shown { dib: Dib, size: SIZE, at: (i32, i32), alpha: u8 }
impl Shown {
    fn new(w: i32, h: i32) -> Option<Shown> { Some(Shown { dib: Dib::new(w, h)?, size: SIZE { cx: w, cy: h }, at: (0, 0), alpha: 0 }) }
    fn put(&self, window: HWND, first: bool) {
        unsafe {
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: self.alpha, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() };
            let _ = UpdateLayeredWindow(window, None, Some(&POINT { x: self.at.0, y: self.at.1 }), Some(&self.size), Some(self.dib.dc), Some(&POINT::default()), COLORREF(0), Some(&blend), ULW_ALPHA);
            if first {
                let _ = ShowWindow(window, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOSIZE | SWP_NOMOVE | SWP_NOACTIVATE);
            }
        }
    }
}

/// A card: the mark with its sign in it, the title and a quieter line.
fn paint(title: &str, detail: &str, icon: Icon, rtl: bool, s: f32) -> Canvas {
    const PAD: f32 = 16.0;
    const DISC: f32 = 34.0;
    const GAP: f32 = 12.0;
    let (big, small) = (Font::new(title, 14.0 * s, true), Font::new(detail, 12.0 * s, false));
    let around = (PAD * 2.0 + DISC + GAP) * s;
    let line = small.measure("Ag", None).1;
    let wish = small.measure(detail, None).0;
    let most = (360.0 * s - around) as i32;
    let two = wish > most;
    let words = if two { most } else { wish.max(big.measure(title, None).0).clamp((300.0 * s - around) as i32, most) } + 1;
    let (w, h) = ((words as f32 + around) as i32, (64.0 * s) as i32 + if two { line } else { 0 });
    let mut c = Canvas::new(w, h);
    let r = 18.0 * s;
    let whole = (0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0);
    c.round_rect(art::PLATE, 0.97, whole, r);
    c.round_frame(art::LINE, 1.0, whole, r, s.max(1.0));
    let (d, y) = (DISC * s, (h as f32 - DISC * s) / 2.0);
    let x = if rtl { w as f32 - PAD * s - d } else { PAD * s };
    let at = |px: f32, py: f32| (x + d * px, y + d * py);
    let line_w = 2.6 * s;
    let sign = match icon { Icon::Saved => art::LIGHT, Icon::Warning => art::YELLOW, Icon::Tip => art::SUN };
    if icon == Icon::Warning { c.ring(sign, sign, x + d / 2.0, y + d / 2.0, d * 0.42, 3.0 * s, false); } else { c.ring(art::SUN, art::LIGHT, x + d / 2.0, y + d / 2.0, d * 0.42, 3.4 * s, true); }
    if icon == Icon::Saved { c.stroke(sign, &[at(0.33, 0.52), at(0.46, 0.64), at(0.67, 0.4)], line_w); }
    else { c.stroke(sign, &[at(0.5, 0.31), at(0.5, 0.54)], line_w); c.stroke(sign, &[at(0.5, 0.69), at(0.5, 0.695)], line_w); }
    let left = if rtl { PAD * s } else { (PAD + DISC + GAP) * s } as i32;
    let side = if rtl { DT_RTLREADING | DT_RIGHT } else { DT_LEFT };
    let alone = detail.is_empty();
    let top = if alone { 0 } else { (11.0 * s) as i32 };
    c.text(&big, title, art::TEXT, RECT { left, top, right: left + words, bottom: if alone { h } else { (33.0 * s) as i32 } }, side | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    c.text(&small, detail, art::QUIET, RECT { left, top: (34.0 * s) as i32, right: left + words, bottom: (36.0 * s) as i32 + line * if two { 2 } else { 1 } }, side | if two { DT_WORDBREAK | DT_END_ELLIPSIS } else { DT_SINGLELINE | DT_END_ELLIPSIS });
    c
}

/// A trophy's card: the achievement's picture on its tier's colour, and its name, six seconds at the top right.
pub fn trophy(card: Card) {
    info!("trophy: {} | {} ({})", card.title, card.text, card.tier.id());
    begin(&TROPHY, false, false, move |c| achievement(c, &card));
}
fn cup_colour(t: Tier) -> u32 { match t { Tier::Bronze => 0xC77B4A, Tier::Silver => 0xC3CAD3, Tier::Gold => 0xF2C14E, Tier::Platinum => 0xA9C8E8 } }
fn achievement(c: &Stage, card: &Card) {
    let s = c.scale * 1.25;
    let mut p = paint(&card.title, &card.text, Icon::Saved, text::rtl(), s);
    let (d, y) = (34.0 * s, (p.h as f32 - 34.0 * s) / 2.0);
    let x = if text::rtl() { p.w as f32 - 16.0 * s - d } else { 16.0 * s };
    p.disc(cup_colour(card.tier), x + d / 2.0, y + d / 2.0, d / 2.0);
    if let Some(i) = card.icon.as_ref().and_then(|p| images::load_fit(p, 128, 128).ok()) { p.picture(&i, (x + d * 0.1, y + d * 0.1, d * 0.8, d * 0.8), 1.0); }
    let Some(mut f) = Shown::new(p.w, p.h) else { return };
    f.dib.pixels().copy_from_slice(&p.px);
    let margin = (24.0 * c.scale) as i32;
    f.at = (c.whole.right - p.w - margin, c.whole.top + margin);
    c.play(5.85, |t, first| {
        f.alpha = ((t / 0.35).min((5.85 - t) / 0.5).clamp(0.0, 1.0) * 255.0) as u8;
        f.put(c.window, first);
        if (0.35..5.35).contains(&t) { 5.35 - t } else { 0.015 }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_long_line_takes_two() {
        let short = paint("Clip saved", "Game", Icon::Saved, false, 1.0);
        assert_eq!((short.w, short.h), (301, 64));
        let long = paint("تم", &"كلمة ".repeat(25), Icon::Warning, true, 1.0);
        assert!(long.h > 70 && long.w <= 361, "{}x{}", long.w, long.h);
    }
}
