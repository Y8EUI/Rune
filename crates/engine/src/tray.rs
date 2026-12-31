//! The icon by the clock and its menu, in our own colours and mirrored for Arabic.
use crate::art::{self, Canvas, Font};
use rune_core::text;
use std::cell::RefCell;
use std::collections::HashMap;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::Controls::{DRAWITEMSTRUCT, MEASUREITEMSTRUCT, ODS_SELECTED};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCSTR, PCWSTR, w};

/// What the icon says to the window.
pub const MESSAGE: u32 = WM_APP + 1;
/// The icon was chosen from the keyboard.
pub const KEY_SELECT: u32 = NIN_SELECT | NINF_KEY;
const ID: u32 = 1;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum State { Active, Waiting, Paused, Recording, Error, Saved }

pub struct Tray { window: HWND, icons: HashMap<State, HICON>, shown: Option<(State, String)> }
impl Tray {
    pub fn new(window: HWND) -> Tray { Tray { window, icons: HashMap::new(), shown: None } }
    fn data(&self) -> NOTIFYICONDATAW { NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.window, uID: ID, ..Default::default() } }
    /// Shows it, or changes what differs.
    pub fn set(&mut self, state: State, tip: String) {
        let next = Some((state, tip));
        if self.shown == next { return; }
        let new = self.shown.is_none();
        self.shown = next;
        self.put(new);
    }
    /// Explorer started again: it knows of no icon.
    pub fn again(&mut self) { if self.shown.is_some() { self.put(true); } }
    fn put(&mut self, new: bool) {
        let Some((state, tip)) = self.shown.clone() else { return };
        let mut d = self.data();
        d.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE | NIF_SHOWTIP;
        d.uCallbackMessage = MESSAGE;
        d.hIcon = *self.icons.entry(state).or_insert_with(|| draw(state).icon().unwrap_or_default());
        for (to, c) in d.szTip.iter_mut().take(127).zip(tip.encode_utf16()) { *to = c; }
        unsafe {
            if new {
                // At a PC's start the taskbar may not take it yet: `again` comes with it.
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
                let _ = Shell_NotifyIconW(NIM_ADD, &d);
                d.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                let _ = Shell_NotifyIconW(NIM_SETVERSION, &d);
            } else if !Shell_NotifyIconW(NIM_MODIFY, &d).as_bool() { self.put(true); }
        }
    }
}
impl Tray {
    /// Takes it away, while its window is still there.
    pub fn hide(&mut self) { if self.shown.take().is_some() { unsafe { let _ = Shell_NotifyIconW(NIM_DELETE, &self.data()); } } }
}
impl Drop for Tray {
    fn drop(&mut self) {
        self.hide();
        unsafe {
            for (_, i) in self.icons.drain() { let _ = DestroyIcon(i); }
        }
    }
}

/// The mark on its plate: lit while it is ready to save, in the state's colour otherwise.
fn draw(state: State) -> Canvas {
    let side = unsafe { GetSystemMetrics(SM_CXSMICON) }.clamp(16, 64);
    let k = side as f32 / 32.0;
    let mut c = Canvas::new(side, side);
    let colour = match state { State::Active => art::SUN, State::Recording => art::RED, State::Saved => art::GREEN, State::Error => art::YELLOW, State::Waiting | State::Paused => art::GREY };
    c.round_rect(art::PLATE, 1.0, (k, k, 30.0 * k, 30.0 * k), 8.0 * k);
    c.ring(colour, if state == State::Active { art::LIGHT } else { colour }, 16.0 * k, 16.0 * k, 9.5 * k, 3.4 * k, state == State::Active);
    match state {
        State::Paused => for x in [12.0, 17.0] { c.round_rect(colour, 1.0, (x * k, 11.0 * k, 3.0 * k, 10.0 * k), 0.5); },
        State::Recording => c.disc(colour, 16.0 * k, 16.0 * k, 5.0 * k),
        State::Active => {}
        _ => c.disc(colour, 16.0 * k, 16.0 * k, 3.5 * k),
    }
    c
}

/// One line of the menu; an empty `text` is a line between groups.
#[derive(Clone, Default)]
pub struct Item { pub id: &'static str, pub text: String, pub key: String, pub accent: bool }

struct Look { items: Vec<Item>, font: Font, scale: f32 }
thread_local!(static LOOK: RefCell<Option<Look>> = const { RefCell::new(None) });

/// Shows the menu at a place of the screen and gives what was chosen. The window's messages go on meanwhile.
pub fn menu(window: HWND, items: Vec<Item>, (x, y): (i32, i32)) -> Option<&'static str> {
    dark();
    unsafe {
        let m = CreatePopupMenu().ok()?;
        // The size of the screen the menu comes up on, not of the one the hidden window is on.
        let (mut dpi, mut same) = (96, 96);
        let _ = GetDpiForMonitor(MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST), MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
        let scale = dpi.max(96) as f32 / 96.0;
        let sample = items.first().map(|i| i.text.clone()).unwrap_or_default();
        for (i, item) in items.iter().enumerate() {
            let flags = MF_OWNERDRAW | if item.text.is_empty() { MF_SEPARATOR | MF_DISABLED } else { MF_ENABLED };
            let _ = AppendMenuW(m, flags, i + 1, PCWSTR(i as *const u16));
        }
        let back = CreateSolidBrush(colour(art::PLATE));
        let _ = SetMenuInfo(m, &MENUINFO { cbSize: size_of::<MENUINFO>() as u32, fMask: MIM_BACKGROUND | MIM_STYLE, dwStyle: MNS_NOCHECK, hbrBack: back, ..Default::default() });
        let ids: Vec<&'static str> = items.iter().map(|i| i.id).collect();
        LOOK.with(|l| *l.borrow_mut() = Some(Look { items, font: Font::new(&sample, 13.5 * scale, false), scale }));
        // Without this the menu would stay when the user clicks elsewhere.
        let _ = SetForegroundWindow(window);
        let flags = TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0 | if text::rtl() { TPM_LAYOUTRTL.0 | TPM_RIGHTALIGN.0 } else { 0 };
        let chosen = TrackPopupMenuEx(m, flags, x, y, window, None).0;
        let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
        LOOK.with(|l| l.borrow_mut().take());
        let _ = DestroyMenu(m);
        let _ = DeleteObject(back.into());
        ids.get((chosen as usize).wrapping_sub(1)).copied()
    }
}
fn colour(rgb: u32) -> COLORREF { COLORREF((rgb & 0xFF) << 16 | rgb & 0xFF00 | rgb >> 16 & 0xFF) }
/// The menu's frame dark as the rest (Windows 10 1903 and later).
fn dark() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| unsafe {
        const SET_PREFERRED_APP_MODE: usize = 135;
        const FORCE_DARK: i32 = 2;
        let new = rune_win::build().is_some_and(|b| b >= 18362);
        if new && let Ok(m) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) && let Some(f) = GetProcAddress(m, PCSTR(SET_PREFERRED_APP_MODE as _)) {
            let set: unsafe extern "system" fn(i32) -> i32 = std::mem::transmute(f);
            set(FORCE_DARK);
        }
    });
}

/// WM_MEASUREITEM.
pub fn measure(m: &mut MEASUREITEMSTRUCT) {
    LOOK.with(|l| if let Some(l) = &*l.borrow() && let Some(i) = l.items.get(m.itemData) {
        if i.text.is_empty() { (m.itemWidth, m.itemHeight) = (1, (9.0 * l.scale) as u32); return; }
        let key = if i.key.is_empty() { 0 } else { l.font.measure(&i.key, None).0 + (28.0 * l.scale) as i32 };
        m.itemWidth = (l.font.measure(&i.text, None).0 + key) as u32 + (28.0 * l.scale) as u32;
        m.itemHeight = (32.0 * l.scale) as u32;
    });
}
/// WM_DRAWITEM. The place Windows gives is mirrored already in a right-to-left menu.
pub fn draw_item(d: &DRAWITEMSTRUCT) {
    LOOK.with(|l| if let Some(l) = &*l.borrow() && let Some(i) = l.items.get(d.itemData) {
        unsafe {
            let (r, dc, s) = (d.rcItem, d.hDC, l.scale);
            let fill = |r: RECT, rgb| { let b = CreateSolidBrush(colour(rgb)); FillRect(dc, &r, b); let _ = DeleteObject(b.into()); };
            fill(r, art::PLATE);
            let side = (12.0 * s) as i32;
            if i.text.is_empty() { let y = (r.top + r.bottom) / 2; fill(RECT { left: r.left + side, top: y, right: r.right - side, bottom: y + 1 }, art::LINE); return; }
            if d.itemState.0 & ODS_SELECTED.0 != 0 {
                let (b, p) = (CreateSolidBrush(colour(0x2C3F54)), CreatePen(PS_SOLID, 1, colour(0x2C3F54)));
                let (ob, op) = (SelectObject(dc, b.into()), SelectObject(dc, p.into()));
                let (e, k) = ((4.0 * s) as i32, (8.0 * s) as i32);
                let _ = RoundRect(dc, r.left + e, r.top + 1, r.right - e, r.bottom - 1, k, k);
                SelectObject(dc, ob);
                SelectObject(dc, op);
                let _ = DeleteObject(b.into());
                let _ = DeleteObject(p.into());
            }
            let old = SelectObject(dc, l.font.0.into());
            SetBkMode(dc, TRANSPARENT);
            let write = |t: &str, rgb, style: DRAW_TEXT_FORMAT| {
                SetTextColor(dc, colour(rgb));
                let mut t = crate::art::letters(t, style.contains(DT_RTLREADING));
                DrawTextW(dc, &mut t, &mut RECT { left: r.left + side, right: r.right - side, ..r }, style | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
            };
            // Whatever way the mirrored place reads, a line with an English name in it stays in Arabic's order.
            write(&if text::rtl() { format!("\u{202B}{}\u{202C}", i.text) } else { i.text.clone() }, if i.accent { art::SUN } else { art::TEXT }, DT_LEFT);
            if !i.key.is_empty() { write(&i.key, art::QUIET, DT_RIGHT); }
            SelectObject(dc, old);
        }
    });
}
