use crate::geom::*;
use crate::input::{Mods, vk};
use crate::layout::*;
use crate::ui::{Response, Ui};
use crate::window::Waker;
use std::sync::{Arc, Mutex};

/// Hue in turns of the circle, for the strip under the square.
const HUES: [(f32, Color); 7] = [(0.0, Color(0xFFFF0000)), (1.0 / 6.0, Color(0xFFFFFF00)), (2.0 / 6.0, Color(0xFF00FF00)), (0.5, Color(0xFF00FFFF)), (4.0 / 6.0, Color(0xFF0000FF)), (5.0 / 6.0, Color(0xFFFF00FF)), (1.0, Color(0xFFFF0000))];

/// A colour: a square of shades, a strip of hues, its code to type, a dropper for the screen, and a row of swatches.
pub struct ColorPicker<'a> { v: &'a mut Color, swatches: &'a [Color], alpha: bool, w: f32 }
#[derive(Default)]
struct State { hsv: (f32, f32, f32), of: Color, code: String, picking: Option<Arc<Mutex<Option<Option<Color>>>>> }
impl<'a> ColorPicker<'a> {
    pub fn new(v: &'a mut Color) -> ColorPicker<'a> { ColorPicker { v, swatches: &[], alpha: false, w: 232.0 } }
    pub fn swatches(mut self, s: &'a [Color]) -> Self { self.swatches = s; self }
    /// A strip for how see-through it is, too.
    pub fn alpha(mut self) -> Self { self.alpha = true; self }
    pub fn width(mut self, px: f32) -> Self { self.w = px; self }
    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response {
        let id = ui.id();
        let mut s: State = ui.take(id);
        let before = *self.v;
        // The hue and saturation last chosen stay when the colour itself has none (black, a grey).
        if s.of != *self.v || s.code.is_empty() { let (h, sa, v) = self.v.hsv(); s.hsv = (if sa == 0.0 || v == 0.0 { s.hsv.0 } else { h }, if v == 0.0 { s.hsv.1 } else { sa }, v); s.of = *self.v; s.code = self.v.hex(); }
        let mut a = self.v.a() as f32 / 255.0;
        let mut set = None;
        let mut out = Response { id, ..Default::default() };
        let mut over = false;
        ui.boxed(id, Kind::Col, lay().w(self.w).gap(12.0), Sense::NONE, |ui| ui.ltr(|ui| {
            ui.me().rtl = false;
            let sq = ui.canvas(lay().h(self.w * 0.62).radius(14.0), Sense::DRAG | Sense::FOCUS, |p, r| {
                let b = p.rect();
                let l = Rect::of_size(r.rect.size());
                if (r.pressed || r.down || r.drag_ended) && l.w > 0.0 { let q = r.local(); s.hsv.1 = (q.x / l.w).clamp(0.0, 1.0); s.hsv.2 = 1.0 - (q.y / l.h).clamp(0.0, 1.0); set = Some(()); }
                p.fill(b, 14.0, Color::from_hsv(s.hsv.0, 1.0, 1.0));
                p.fill(b, 14.0, Fill::across(Color::WHITE, Color::WHITE.fade(0.0)));
                p.fill(b, 14.0, Fill::down(Color::BLACK.fade(0.0), Color::BLACK));
                let c = vec2(b.w * s.hsv.1, b.h * (1.0 - s.hsv.2));
                knob(p, vec2(c.x.clamp(8.0, b.w - 8.0), c.y.clamp(8.0, b.h - 8.0)), Color::from_hsv(s.hsv.0, s.hsv.1, s.hsv.2));
            });
            over |= sq.settled();
            if sq.focused { for (k, dx, dy) in [(vk::LEFT, -0.02, 0.0), (vk::RIGHT, 0.02, 0.0), (vk::UP, 0.0, 0.02), (vk::DOWN, 0.0, -0.02)] { if ui.take_key(k, Mods::NONE) { s.hsv.1 = (s.hsv.1 + dx as f32).clamp(0.0, 1.0); s.hsv.2 = (s.hsv.2 + dy as f32).clamp(0.0, 1.0); set = Some(()); over = true; } } }
            let strip = |ui: &mut Ui, k: f32, fill: Fill, board: bool, dot: Color| -> (Option<f32>, bool) {
                let mut to = None;
                let r = ui.canvas(lay().h(16.0).radius(8.0), Sense::DRAG, |p, r| {
                    let b = p.rect();
                    if (r.pressed || r.down || r.drag_ended) && r.rect.w > 16.0 { to = Some(((r.local().x - 8.0) / (r.rect.w - 16.0)).clamp(0.0, 1.0)); }
                    let bar = b.shrink_xy(0.0, 2.0);
                    if board { p.fill(bar, 6.0, Color::rgb(0xCCCCCC)); }
                    p.fill(bar, 6.0, fill);
                    knob(p, vec2(8.0 + (b.w - 16.0) * to.unwrap_or(k), 8.0), dot);
                });
                (to, r.settled())
            };
            let hue = Color::from_hsv(s.hsv.0, 1.0, 1.0);
            let (to, done) = strip(ui, s.hsv.0 / 360.0, Fill::Stops { from: vec2(0.0, 0.0), to: vec2(1.0, 0.0), stops: &HUES }, false, hue);
            if let Some(k) = to { s.hsv.0 = (k * 360.0).min(359.99); set = Some(()); }
            over |= done;
            if self.alpha {
                let (to, done) = ui.key("alpha", |ui| strip(ui, a, Fill::across(self.v.fade(0.0), self.v.opaque()), true, self.v.opaque()));
                if let Some(k) = to { a = k; set = Some(()); }
                over |= done;
            }
            ui.row(lay().gap(8.0), |ui| {
                let (c, line) = (*self.v, ui.theme.stroke);
                ui.canvas(lay().size(36.0, 36.0), Sense::NONE, |p, _| { let b = p.rect(); p.fill(b, 18.0, c.opaque()); p.stroke(b, 18.0, 1.0, line); });
                let f = ui.key("code", |ui| crate::TextField::new(&mut s.code).ltr().max(9).name("Hex").show(ui));
                if f.changed && let Some(c) = Color::parse(&s.code) && s.code.trim_start_matches('#').len() == 6 { *self.v = Color(c.0 & 0xFF_FFFF | self.v.0 & 0xFF00_0000); s.of = *self.v; let (h, sa, v) = c.hsv(); s.hsv = (h, sa, v); }
                if f.entered || (f.changed && !f.focused) { over = true; }
                if !f.focused && s.code != self.v.hex() && !f.changed { s.code = self.v.hex(); }
                let words = rune_core::text::t("editor.colour.dropper");
                let e = ui.icon_toggle("eyedropper", &words, 36.0, s.picking.is_some());
                if e.clicked && s.picking.is_none() { s.picking = Some(eyedropper(ui.waker())); }
            });
            if !self.swatches.is_empty() {
                ui.wrap(lay().gap(8.0), |ui| for &c in self.swatches {
                    let on = c.opaque() == self.v.opaque();
                    let (ring, line) = (ui.theme.text, ui.theme.stroke_strong);
                    let r = ui.canvas(lay().size(24.0, 24.0).radius(12.0), Sense::CLICK | Sense::FOCUS, |p, r| {
                        let b = p.rect();
                        p.fill(if on { b.shrink(4.0) } else if r.hovered { b } else { b.shrink(1.0) }, 12.0, c);
                        if on { p.stroke(b, 12.0, 2.0, ring); } else { p.stroke(b.shrink(if r.hovered { 0.0 } else { 1.0 }), 12.0, 1.0, line); }
                    });
                    if r.clicked { *self.v = Color(c.0 & 0xFF_FFFF | self.v.0 & 0xFF00_0000); over = true; }
                });
            }
        }));
        let got = s.picking.as_ref().and_then(|p| p.lock().unwrap().take());
        if let Some(got) = got { if let Some(c) = got { *self.v = Color(c.0 & 0xFF_FFFF | self.v.0 & 0xFF00_0000); over = true; } s.picking = None; }
        if set.is_some() {
            let c = Color::from_hsv(s.hsv.0, s.hsv.1, s.hsv.2);
            *self.v = if self.alpha { c.fade(a) } else { c };
            s.of = *self.v;
            s.code = c.hex();
        }
        out.changed = *self.v != before;
        // `settled`: a drag's end counts as the change it was.
        out.drag_ended = over;
        ui.keep(id, s);
        out
    }
}
fn knob(p: &mut crate::Painter, c: Vec2, fill: Color) {
    p.circle(c, 8.5, Color::BLACK.fade(0.28));
    p.circle(c, 8.0, Color::WHITE);
    p.circle(c, 5.5, fill);
}

/// Lets the user take a colour from anywhere on the screen: a magnifier follows the pointer, a click takes, Esc or the right
/// button leaves. It runs on its own thread; the answer (None: left) is put into the cell and the waker used.
pub fn eyedropper(wake: Waker) -> Arc<Mutex<Option<Option<Color>>>> {
    let cell = Arc::new(Mutex::new(None));
    let c = cell.clone();
    let made = std::thread::Builder::new().name("dropper".into()).spawn(move || {
        let got = std::panic::catch_unwind(|| dropper::pick()).unwrap_or(None);
        *c.lock().unwrap() = Some(got);
        wake.wake();
    });
    if made.is_err() { *cell.lock().unwrap() = Some(None); }
    cell
}

mod dropper {
    use crate::geom::Color;
    use std::cell::Cell;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::HiDpi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    const CELLS: i32 = 11;
    /// The whole desktop as it was, the magnifier, and the answer.
    struct Shot { dc: HDC, x: i32, y: i32, lens: Cell<HWND>, side: i32, got: Cell<Option<Option<Color>>> }
    thread_local!(static SHOT: Cell<*const Shot> = const { Cell::new(std::ptr::null()) });

    pub fn pick() -> Option<Color> {
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let m = |i| GetSystemMetrics(i);
            let (x, y, w, h) = (m(SM_XVIRTUALSCREEN), m(SM_YVIRTUALSCREEN), m(SM_CXVIRTUALSCREEN), m(SM_CYVIRTUALSCREEN));
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(dc, bmp.into());
            let _ = BitBlt(dc, 0, 0, w, h, Some(screen), x, y, SRCCOPY);
            ReleaseDC(None, screen);
            let shot = Shot { dc, x, y, lens: Cell::new(HWND::default()), side: CELLS * 11 * GetDpiForSystem() as i32 / 96, got: Cell::new(None) };
            SHOT.set(&shot);
            let got = run(&shot, w, h);
            SHOT.set(std::ptr::null());
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            got
        }
    }
    unsafe fn run(s: &Shot, w: i32, h: i32) -> Option<Color> {
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None).ok()?.into();
            for (name, f) in [(w!("RuneDropper"), veil as WNDPROC_), (w!("RuneLens"), lens)] {
                RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(f), hInstance: module, lpszClassName: name, hCursor: LoadCursorW(None, IDC_CROSS).ok()?, ..Default::default() });
            }
            // A window over every screen that cannot be seen, but takes the click.
            let v = CreateWindowExW(WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW, w!("RuneDropper"), None, WS_POPUP, s.x, s.y, w, h, None, None, Some(module), None).ok()?;
            let _ = SetLayeredWindowAttributes(v, COLORREF(0), 1, LWA_ALPHA);
            let l = CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE, w!("RuneLens"), None, WS_POPUP, 0, 0, s.side, s.side, None, None, Some(module), None).ok();
            if let Some(l) = l {
                let _ = SetLayeredWindowAttributes(l, COLORREF(0), 255, LWA_ALPHA);
                SetWindowRgn(l, Some(CreateEllipticRgn(0, 0, s.side + 1, s.side + 1)), false);
                s.lens.set(l);
            }
            let _ = ShowWindow(v, SW_SHOW);
            let _ = SetForegroundWindow(v);
            follow(s);
            let mut m = MSG::default();
            while s.got.get().is_none() && GetMessageW(&mut m, None, 0, 0).as_bool() { DispatchMessageW(&m); }
            if let Some(l) = l { let _ = DestroyWindow(l); }
            let _ = DestroyWindow(v);
            s.got.get().flatten()
        }
    }
    type WNDPROC_ = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;
    unsafe fn follow(s: &Shot) {
        unsafe {
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let l = s.lens.get();
            if l.is_invalid() { return; }
            // Beside the pointer, on the side where there is room.
            let edge = s.x + GetSystemMetrics(SM_CXVIRTUALSCREEN);
            let x = if p.x + 24 + s.side > edge { p.x - 24 - s.side } else { p.x + 24 };
            let y = (p.y + 24).min(s.y + GetSystemMetrics(SM_CYVIRTUALSCREEN) - s.side);
            let _ = SetWindowPos(l, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            let _ = InvalidateRect(Some(l), None, false);
        }
    }
    unsafe extern "system" fn veil(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            let Some(s) = SHOT.get().as_ref() else { return DefWindowProcW(h, msg, w, l) };
            match msg {
                WM_MOUSEMOVE => follow(s),
                WM_LBUTTONDOWN => {
                    let mut p = POINT::default();
                    let _ = GetCursorPos(&mut p);
                    let c = GetPixel(s.dc, p.x - s.x, p.y - s.y).0;
                    s.got.set(Some((c != u32::MAX).then(|| Color::new(c as u8, (c >> 8) as u8, (c >> 16) as u8, 255))));
                }
                WM_RBUTTONDOWN | WM_CLOSE => s.got.set(Some(None)),
                WM_KEYDOWN if w.0 as u16 == VK_ESCAPE.0 => s.got.set(Some(None)),
                // Another window came in front: the wish is gone.
                WM_ACTIVATE if w.0 & 0xFFFF == 0 => if s.got.get().is_none() { s.got.set(Some(None)); let _ = PostMessageW(None, WM_NULL, WPARAM(0), LPARAM(0)); },
                _ => return DefWindowProcW(h, msg, w, l),
            }
            LRESULT(0)
        }
    }
    unsafe extern "system" fn lens(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        unsafe {
            let Some(s) = SHOT.get().as_ref() else { return DefWindowProcW(h, msg, w, l) };
            if msg != WM_PAINT { return DefWindowProcW(h, msg, w, l); }
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            let mut p = POINT::default();
            let _ = GetCursorPos(&mut p);
            let (n, c) = (s.side, s.side / CELLS);
            let _ = StretchBlt(dc, 0, 0, c * CELLS, c * CELLS, Some(s.dc), p.x - s.x - CELLS / 2, p.y - s.y - CELLS / 2, CELLS, CELLS, SRCCOPY);
            let hollow = GetStockObject(NULL_BRUSH);
            let was = SelectObject(dc, hollow);
            for (color, width, r) in [(0xFFFFFFu32, 2, RECT { left: c * (CELLS / 2) - 1, top: c * (CELLS / 2) - 1, right: c * (CELLS / 2 + 1) + 1, bottom: c * (CELLS / 2 + 1) + 1 })] {
                let pen = CreatePen(PS_SOLID, width, COLORREF(color));
                let old = SelectObject(dc, pen.into());
                let _ = Rectangle(dc, r.left, r.top, r.right, r.bottom);
                let _ = Ellipse(dc, 1, 1, n - 1, n - 1);
                SelectObject(dc, old);
                let _ = DeleteObject(pen.into());
            }
            SelectObject(dc, was);
            let _ = EndPaint(h, &ps);
            LRESULT(0)
        }
    }
}
