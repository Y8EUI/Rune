//! The small card at the top right of the screen: what was saved, as a picture of itself, or a line of words; and a trophy's own card. Each is a window that lives on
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
/// What was saved, shown as itself. `line`: under the title; `badge`: how long it is, or "". A click opens it when `click` is set.
pub fn show_saved(title: &str, line: &str, badge: &str, file: PathBuf, click: bool) {
    let (title, line, badge) = (title.to_string(), line.to_string(), badge.to_string());
    info!("toast: {title} | {line} | {badge}");
    begin(&SAVE, true, click, move |c| {
        let taken = Taken::new(picture_of(&file, (Taken::W * c.scale) as u32).as_ref(), &title, &line, &badge, text::rtl(), c.scale);
        let margin = (18.0 * c.scale) as i32;
        let (w, h) = taken.room();
        let Some(mut film) = Shown::new(w, h) else { return };
        film.at = (c.work.right - w - margin, c.work.top + margin);
        let x = film.at.0;
        let clicked = c.play(CAME + 2.4 + GONE, CAME, |t, first| {
            let gone = ((t - CAME - 2.4) / GONE).clamp(0.0, 1.0);
            if t < CAME + 0.03 || first { film.dib.pixels().copy_from_slice(&taken.at(t).px); }
            film.at.0 = x + (gone * gone * 14.0 * c.scale) as i32;
            film.alpha = ((t / 0.12).min(1.0) * (1.0 - gone * gone) * 255.0) as u8;
            film.put(c.window, first);
            if (CAME + 0.03..CAME + 2.4).contains(&t) { CAME + 2.4 - t } else { 0.015 }
        });
        if clicked { crate::app::open_window(&["--play", &file.to_string_lossy()]); }
    });
}
/// How long a picture takes to come and to go, in seconds.
const CAME: f32 = 0.95;
const GONE: f32 = 0.35;
/// A moment near a clip's end, which is what it was saved for; or the screenshot itself.
pub fn picture_of(file: &std::path::Path, width: u32) -> Option<rune_media::Image> {
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
    let i = if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) { images::load_fit(file, width * 2, width * 2) }
        else { rune_media::Thumbnailer::keys(file, width).and_then(|mut t| { let long = t.duration(); t.near((long - 3 * rune_core::packet::SECOND).max(long / 2)) }) };
    unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_NORMAL); }
    i.inspect_err(|e| info!("card: no picture: {e}")).ok()
}
/// The card of a picture, and the light that goes once round its edge: each pixel of that with how much and how far along it is.
struct Taken { card: Canvas, edge: Vec<(usize, f32, f32)> }
impl Taken {
    const W: f32 = 184.0;
    /// It comes this much larger.
    const FROM: f32 = 1.5;
    fn new(picture: Option<&rune_media::Image>, title: &str, line: &str, badge: &str, rtl: bool, s: f32) -> Taken {
        let (w, h) = ((Self::W * s).round(), (Self::W * s * 9.0 / 16.0).round());
        let mut c = Canvas::new(w as i32, h as i32);
        c.round_rect(art::PLATE, 1.0, (0.0, 0.0, w, h), 0.0);
        match picture {
            // All of the card is filled, whatever the picture's shape.
            Some(i) => { let k = (w / i.width as f32).max(h / i.height as f32); let (pw, ph) = (i.width as f32 * k, i.height as f32 * k); c.picture(i, ((w - pw) / 2.0, (h - ph) / 2.0, pw, ph), 1.0); }
            None => c.ring(art::SUN, art::LIGHT, w / 2.0, h * 0.36, 15.0 * s, 3.2 * s, true),
        }
        c.shade(art::INK, h * 0.3, h * 0.78, 0.9);
        let pad = 11.0 * s;
        // A longer title is smaller, down to where it is still read.
        let wide = Font::new(title, 12.5 * s, true).measure(title, None).0.max(1) as f32;
        let big = Font::new(title, 12.5 * s * ((w - 2.0 * pad) / wide).clamp(0.76, 1.0), true);
        let side = if rtl { DT_RTLREADING | DT_RIGHT } else { DT_LEFT } | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS;
        let (left, right, low) = (pad as i32, (w - pad) as i32, (h - 7.0 * s) as i32);
        let mut taken = 0;
        if !badge.is_empty() {
            let f = Font::new(badge, 10.5 * s, true);
            let bw = f.measure(badge, None).0 + (12.0 * s) as i32;
            let x = if rtl { left } else { right - bw };
            let at = RECT { left: x, top: low - (18.0 * s) as i32, right: x + bw, bottom: low };
            c.round_rect(art::INK, 0.8, (at.left as f32, at.top as f32, bw as f32, 17.0 * s), 5.0 * s);
            c.text(&f, badge, art::TEXT, at, DT_CENTER | DT_SINGLELINE | DT_VCENTER);
            taken = bw + (8.0 * s) as i32;
        }
        let wide = Font::new(line, 10.5 * s, false).measure(line, None).0.max(1) as f32;
        let small = Font::new(line, 10.5 * s * ((right - left - taken) as f32 / wide).clamp(0.86, 1.0), false);
        let words = if line.is_empty() { low } else { low - (17.0 * s) as i32 };
        c.text(&big, title, art::TEXT, RECT { left, top: words - (19.0 * s) as i32, right, bottom: words }, side);
        c.text(&small, line, art::QUIET, RECT { left: if rtl { left + taken } else { left }, top: words - s as i32, right: if rtl { right } else { right - taken }, bottom: low }, side);
        let r = 10.0 * s;
        c.cut(r);
        let line = 1.8 * s;
        let mut edge = vec![];
        for y in 0..c.h { for x in 0..c.w {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let a = (0.5 - ((art::rounded(px, py, 0.0, 0.0, w, h, r) + line / 2.0).abs() - line / 2.0)).clamp(0.0, 1.0);
            if a <= 0.0 { continue; }
            // Along the edge from the top's middle, clockwise.
            let turn = (px - w / 2.0).atan2(h / 2.0 - py) / std::f32::consts::TAU;
            edge.push(((y * c.w + x) as usize, a, turn.rem_euclid(1.0)));
        } }
        Taken { card: c, edge }
    }
    fn room(&self) -> (i32, i32) { ((self.card.w as f32 * Self::FROM).ceil() as i32, (self.card.h as f32 * Self::FROM).ceil() as i32) }
    /// How it stands `t` seconds after it began, at the top right of its room.
    fn at(&self, t: f32) -> Canvas {
        let ease = |k: f32| 1.0 - (1.0 - k.clamp(0.0, 1.0)).powi(3);
        let mut now = Canvas { w: self.card.w, h: self.card.h, px: self.card.px.clone() };
        let k = ((t - 0.3) / 0.6).clamp(0.0, 1.0);
        let round = k * k * (3.0 - 2.0 * k) * 1.02;
        for &(i, a, at) in &self.edge { if at < round { now.dot(i, art::between(art::SUN, art::LIGHT, (2.0 * at - 1.0).abs()), a); } }
        // The shutter.
        let flash = (1.0 - t / 0.3).clamp(0.0, 1.0) * 0.45;
        if flash > 0.0 { for p in now.px.chunks_exact_mut(4) { let a = p[3] as f32; for c in &mut p[..3] { *c = (*c as f32 + (a - *c as f32) * flash) as u8; } } }
        let (w, h) = self.room();
        let mut all = Canvas::new(w, h);
        let k = 1.0 + (Self::FROM - 1.0) * (1.0 - ease(t / 0.45));
        let (cw, ch) = if t >= 0.45 { (now.w as f32, now.h as f32) } else { (now.w as f32 * k, now.h as f32 * k) };
        all.picture(&rune_media::Image { width: now.w as u32, height: now.h as u32, pixels: now.px }, (w as f32 - cw, 0.0, cw, ch), 1.0);
        all
    }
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
        let clicked = c.play(hold + 0.53, 0.18, |t, first| {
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
    /// the card holds it where it was once it had come (`came`). True: it was clicked.
    fn play(&self, seconds: f32, came: f32, mut draw: impl FnMut(f32, bool) -> f32) -> bool {
        let came = Duration::from_secs_f32(came);
        let mut start = Instant::now();
        let mut first = true;
        loop {
            if OVER.take() && start.elapsed() > came { start = Instant::now() - came; }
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

/// A card of words, for what has no picture: its sign, the title and a quieter line, in the same thin frame of light.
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
    let r = 11.0 * s;
    let whole = (0.5, 0.5, w as f32 - 1.0, h as f32 - 1.0);
    c.round_rect(art::PLATE, 0.97, whole, r);
    let sign = match icon { Icon::Saved | Icon::Tip => art::SUN, Icon::Warning => art::YELLOW };
    c.round_frame(sign, 0.85, whole, r, 1.4 * s);
    let (d, y) = (DISC * s, (h as f32 - DISC * s) / 2.0);
    let x = if rtl { w as f32 - PAD * s - d } else { PAD * s };
    let at = |px: f32, py: f32| (x + d * px, y + d * py);
    let line_w = 2.6 * s;
    c.round_rect(sign, 0.15, (x, y, d, d), 9.0 * s);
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
    c.play(5.85, 0.35, |t, first| {
        f.alpha = ((t / 0.35).min((5.85 - t) / 0.5).clamp(0.0, 1.0) * 255.0) as u8;
        f.put(c.window, first);
        if (0.35..5.35).contains(&t) { 5.35 - t } else { 0.015 }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_picture_comes_larger_and_its_edge_is_drawn() {
        let p = rune_media::Image { width: 320, height: 180, pixels: [90, 60, 40, 255].repeat(320 * 180) };
        let c = Taken::new(Some(&p), "Clip saved", "ELDEN RING", "0:30", false, 1.0);
        assert_eq!((c.card.w, c.card.h, c.room()), (184, 104, (276, 156)));
        let lit = |t: f32| c.at(t).px.chunks_exact(4).filter(|p| p[3] > 0).count();
        let gold = |t: f32| c.at(t).px.chunks_exact(4).filter(|p| p[2] > 230 && p[0] < 200).count();
        assert!(lit(0.0) > 42_000 && (18_900..19_200).contains(&lit(1.0)), "{} {}", lit(0.0), lit(1.0));
        assert!(gold(0.35) < gold(0.6) && gold(0.6) < gold(CAME));
        assert_eq!(c.at(CAME).px, c.at(CAME + 0.03).px, "it stands still");
        // Longer words than there is room for, and no picture.
        Taken::new(None, &"كلمة ".repeat(20), &"كلمة ".repeat(20), "1:02:03 ×3", true, 1.5);
        if let Some(out) = std::env::var_os("RUNE_TEST_OUT") { samples(std::path::Path::new(&out)); }
    }
    /// Pictures of the cards, to look at.
    fn samples(out: &std::path::Path) {
        let file = std::fs::read_dir(out).unwrap().flatten().map(|f| f.path()).find(|f| f.extension().is_some_and(|e| e == "png")).unwrap();
        let p = images::load_fit(&file, 400, 400).unwrap();
        text::set_language("ar");
        let save = |c: &Canvas, n: &str| rune_media::save_png(&out.join("out").join(n), &rune_media::Image { width: c.w as u32, height: c.h as u32, pixels: c.px.clone() }).unwrap();
        std::fs::create_dir_all(out.join("out")).unwrap();
        for (s, n) in [(1.0, "1"), (2.0, "2")] {
            let c = Taken::new(Some(&p), &text::t("toast.saved"), "ELDEN RING", &text::ltr("0:30 ×2"), true, s);
            for t in [0.05, 0.2, 0.5, 1.0] { save(&c.at(t), &format!("ar{n}-{t}.png")); }
            let e = Taken::new(Some(&p), "Clip saved", "Counter-Strike 2 • by voice and more", "5:00", false, s);
            save(&e.at(1.0), &format!("en{n}.png"));
            save(&Taken::new(None, &text::t("toast.recordSaved"), "Desktop • 62 MB", "0:16", true, s).at(1.0), &format!("none{n}.png"));
            save(&paint(&text::t("toast.notSaved"), &text::t("toast.notSaved.busy"), Icon::Warning, true, s), &format!("warn{n}.png"));
            save(&paint(&text::t("toast.marked"), "", Icon::Saved, true, s), &format!("mark{n}.png"));
        }
    }
    #[test]
    fn a_long_line_takes_two() {
        let short = paint("Clip saved", "Game", Icon::Saved, false, 1.0);
        assert_eq!((short.w, short.h), (301, 64));
        let long = paint("تم", &"كلمة ".repeat(25), Icon::Warning, true, 1.0);
        assert!(long.h > 70 && long.w <= 361, "{}x{}", long.w, long.h);
    }
}
