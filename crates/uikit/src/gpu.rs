//! Direct3D 11 and Direct2D 1.1: the device, and drawing a frame's operations with it.
use crate::geom::*;
use crate::image::Image;
use crate::text::LaidRef;
use std::collections::HashMap;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

pub(crate) fn rf(r: Rect) -> D2D_RECT_F { D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() } }
fn v2(p: Vec2) -> Vector2 { Vector2 { x: p.x, y: p.y } }
fn cf(c: Color) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c.r() as f32 / 255.0, g: c.g() as f32 / 255.0, b: c.b() as f32 / 255.0, a: c.a() as f32 / 255.0 } }
const BGRA: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
fn props(options: D2D1_BITMAP_OPTIONS, alpha: D2D1_ALPHA_MODE) -> D2D1_BITMAP_PROPERTIES1 {
    D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { alphaMode: alpha, ..BGRA }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: options, colorContext: ManuallyDrop::new(None) }
}

/// A picture on the graphics card: a decoder's NV12/P010 (any slice of an array) or a BGRA texture of the window's own device.
#[derive(Clone)]
pub struct Texture {
    pub texture: ID3D11Texture2D,
    pub slice: u32,
    /// Changes whenever what the texture holds does (a frame's time will do): the same one is converted only once.
    pub serial: u64,
    pub hdr: bool,
}

impl Texture {
    /// Its pixels, as wide and as tall as they are.
    pub fn size(&self) -> Vec2 { let mut d = D3D11_TEXTURE2D_DESC::default(); unsafe { self.texture.GetDesc(&mut d); } vec2(d.Width as f32, d.Height as f32) }
}

/// What a custom Direct2D or Direct3D drawing gets (`Painter::raw`). The transform and target are set; leave them as they were.
pub struct Raw<'a> { pub dc: &'a ID2D1DeviceContext, pub d3d: &'a ID3D11Device, pub context: &'a ID3D11DeviceContext, pub rect: Rect, pub scale: f32 }

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Stroke { Fill, Line(f32), /** The width scales with the shape. */ Round(f32) }
pub(crate) enum Op {
    Rect { r: Rect, rad: f32, fill: Fill },
    /// Drawn inside its rectangle's edge.
    Border { r: Rect, rad: f32, w: f32, c: Color },
    Ellipse { r: Rect, fill: Fill, w: Stroke },
    Line { a: Vec2, b: Vec2, w: f32, c: Color },
    Path { g: ID2D1PathGeometry1, xf: Matrix3x2, fill: Fill, w: Stroke },
    Text { l: LaidRef, at: Vec2, c: Color },
    Image { i: Image, src: Option<Rect>, dst: Rect, rad: f32, a: f32, blur: f32 },
    Video { t: Texture, src: Option<Rect>, dst: Rect, rad: f32, a: f32 },
    Shadow { r: Rect, rad: f32, blur: f32, a: f32 },
    Clip { r: Rect, rad: f32 },
    Fade(f32),
    Turn(Matrix3x2),
    Raw(#[allow(clippy::type_complexity)] Rc<dyn Fn(&Raw)>, Rect),
    /// Drawn into a picture of its own once, which stands for it until the size or the device is another.
    Kept { id: u64, r: Rect, ops: Rc<Vec<Op>> },
    Pop,
}
struct Keep { id: u64, size: (u32, u32), bmp: ID2D1Bitmap1, used: u64 }
enum Undo { Clip(Rect), Layer(Rect), Fade(f32), Turn(Matrix3x2) }

struct Converted { key: (isize, u32, u64), size: (u32, u32), tex: ID3D11Texture2D, bmp: ID2D1Bitmap1, used: u64 }
struct Vp { key: (u32, u32, u32, u32), en: ID3D11VideoProcessorEnumerator, vp: ID3D11VideoProcessor }

pub(crate) struct Gfx {
    pub d3d: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    pub dc: ID2D1DeviceContext,
    dev: ID2D1Device,
    lock: Option<ID3D11Multithread>,
    pub f: ID2D1Factory1,
    brush: ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle1,
    shadows: HashMap<(u32, u32), ID2D1Bitmap1>,
    /// Gradients by their places and colours: a new one is a small picture for the card each time.
    stops: std::cell::RefCell<HashMap<Vec<(u32, u32)>, ID2D1GradientStopCollection>>,
    images: HashMap<u64, (ID2D1Bitmap1, std::sync::Weak<crate::image::Inner>)>,
    converted: Vec<Converted>,
    kept: Option<Keep>,
    vp: Option<Vp>,
    /// Layers, premultiplied gradients and good scaling: everywhere but in Wine.
    layers: bool,
    frame: u64,
    scale: f32,
    fade: f32,
    base: Matrix3x2,
    at: Vec2,
    /// What the clips leave (window DIPs); nothing: what is drawn is skipped.
    seen: Rect,
    undo: Vec<Undo>,
    /// The log knows that this device draws no video.
    told: bool,
}

pub(crate) fn factory() -> Result<ID2D1Factory1> { unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) } }
/// The graphics card's device, or Windows's software one.
pub(crate) fn device() -> Result<ID3D11Device> { card().or_else(|_| made(D3D_DRIVER_TYPE_WARP)) }
/// The graphics card's only: after a lost one it may take some seconds to come back.
pub(crate) fn card() -> Result<ID3D11Device> { made(D3D_DRIVER_TYPE_HARDWARE) }
fn made(kind: D3D_DRIVER_TYPE) -> Result<ID3D11Device> {
    let mut last = windows::core::Error::from_hresult(E_FAIL);
    // Video support too, so a decoder can share it; not every software device has it.
    for flags in [D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS, D3D11_CREATE_DEVICE_BGRA_SUPPORT] {
        let mut d = None;
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
        match unsafe { D3D11CreateDevice(None, kind, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut d), None, None) } {
            Ok(()) => if let Some(d) = d { return Ok(d) },
            Err(e) => last = e,
        }
    }
    Err(last)
}
pub(crate) fn under_wine() -> bool {
    use windows::Win32::System::LibraryLoader::*;
    static W: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| unsafe {
        GetModuleHandleW(windows::core::w!("ntdll.dll")).is_ok_and(|m| GetProcAddress(m, windows::core::s!("wine_get_version")).is_some())
    });
    *W
}

impl Gfx {
    pub fn new(f: &ID2D1Factory1, d3d: ID3D11Device) -> Result<Gfx> {
        unsafe {
            let dxgi: IDXGIDevice = d3d.cast()?;
            let ctx = d3d.GetImmediateContext()?;
            // A decoder may use this device from its own thread.
            let lock = ctx.cast::<ID3D11Multithread>().ok();
            if let Some(l) = &lock { let _ = l.SetMultithreadProtected(true); }
            let dev = f.CreateDevice(&dxgi)?;
            // What Direct2D keeps by itself between frames: glyphs and small work surfaces.
            dev.SetMaximumTextureMemory(48 << 20);
            let dc = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let brush = dc.CreateSolidColorBrush(&cf(Color::WHITE), None)?;
            let round = f.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() }, None)?;
            Ok(Gfx { d3d, ctx, dc, dev, lock, f: f.clone(), brush, round, shadows: HashMap::new(), stops: Default::default(), images: HashMap::new(), converted: vec![], kept: None, vp: None, layers: !under_wine(),
                frame: 0, scale: 1.0, fade: 1.0, base: Matrix3x2::identity(), at: Vec2::ZERO, seen: Rect::ZERO, undo: vec![], told: false })
        }
    }
    pub fn text_params(&self, p: Option<&windows::Win32::Graphics::DirectWrite::IDWriteRenderingParams>) { if let Some(p) = p { unsafe { self.dc.SetTextRenderingParams(p); } } }
    pub fn lost(&self) -> bool { unsafe { self.d3d.GetDeviceRemovedReason().is_err() } }
    /// Gives back what can be made again (the window is minimised).
    pub fn trim(&mut self) {
        self.converted.clear();
        self.kept = None;
        self.vp = None;
        self.stops.borrow_mut().clear();
        self.images.retain(|_, (_, w)| w.upgrade().is_some_and(|i| !i.has_pixels()));
        unsafe {
            self.dev.ClearResources(0);
            if let Ok(d) = self.d3d.cast::<IDXGIDevice3>() { d.Trim(); }
        }
    }
    /// Lets go of what the card still holds for later: a new swap chain is refused while the window's old one waits to be destroyed.
    pub fn settle(&self) { unsafe { self.dc.SetTarget(None); self.ctx.ClearState(); self.ctx.Flush(); } }
    pub fn target_of(&self, s: &IDXGISurface) -> Result<ID2D1Bitmap1> {
        unsafe { self.dc.CreateBitmapFromDxgiSurface(s, Some(&props(D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_ALPHA_MODE_IGNORE))) }
    }

    pub fn begin(&mut self, target: &ID2D1Bitmap1, scale: f32) {
        self.frame += 1;
        self.scale = scale;
        self.fade = 1.0;
        self.base = Matrix3x2::identity();
        self.at = Vec2::ZERO;
        self.undo.clear();
        self.seen = rect(-1e6, -1e6, 2e6, 2e6);
        unsafe {
            if let Some(l) = &self.lock { l.Enter(); }
            self.dc.SetTarget(target);
            // Wine cuts wrongly at another DPI: there the scale is a transform.
            let dpi = if self.layers { 96.0 * scale } else { self.base = Matrix3x2::scale(scale, scale); 96.0 };
            self.dc.SetDpi(dpi, dpi);
            self.dc.BeginDraw();
            self.dc.SetTransform(&self.base);
        }
    }
    pub fn end(&mut self) -> Result<()> {
        while !self.undo.is_empty() { self.pop(); }
        let r = unsafe {
            let r = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            if let Some(l) = &self.lock { l.Leave(); }
            r
        };
        let now = self.frame;
        // No video any more: its page was closed, and there may not be another frame for long.
        if self.converted.iter().any(|c| c.used == now) { self.converted.retain(|c| now - c.used < 4); } else { self.converted.clear(); self.vp = None; }
        if self.kept.as_ref().is_some_and(|k| k.used != now) { self.kept = None; }
        self.images.retain(|_, (_, w)| w.strong_count() > 0);
        r
    }

    pub fn origin(&mut self, at: Vec2) { if self.at != at { self.at = at; self.place(); } }
    fn place(&self) { unsafe { self.dc.SetTransform(&(Matrix3x2::translation(self.at.x, self.at.y) * self.base)); } }
    pub fn push_turn(&mut self, m: Matrix3x2) { self.undo.push(Undo::Turn(self.base)); self.base = m * self.base; self.place(); }
    pub fn push_fade(&mut self, k: f32) { self.undo.push(Undo::Fade(self.fade)); self.fade *= k; }
    pub fn push_clip(&mut self, r: Rect, rad: f32) {
        let was = self.seen;
        // Its box in the window, whatever turns it.
        let m = Matrix3x2::translation(self.at.x, self.at.y) * self.base;
        let to = |x: f32, y: f32| vec2(x * m.m11 + y * m.m21 + m.m31, x * m.m12 + y * m.m22 + m.m32);
        let ends = [to(r.x, r.y), to(r.right(), r.y), to(r.x, r.bottom()), to(r.right(), r.bottom())];
        let (lo, hi) = ends.iter().fold((ends[0], ends[0]), |(l, h), p| (vec2(l.x.min(p.x), l.y.min(p.y)), vec2(h.x.max(p.x), h.y.max(p.y))));
        self.seen = Rect::from_ends(lo, hi).intersect(was);
        if self.seen.is_empty() { self.undo.push(Undo::Clip(was)); return; }
        unsafe {
            if rad > 0.0 && self.layers && let Ok(g) = self.f.CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT { rect: rf(r), radiusX: rad, radiusY: rad }) {
                let mut p = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(r), geometricMask: ManuallyDrop::new(g.cast().ok()), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    maskTransform: Matrix3x2::identity(), opacity: 1.0, opacityBrush: ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE };
                self.dc.PushLayer(&p, None);
                ManuallyDrop::drop(&mut p.geometricMask);
                self.undo.push(Undo::Layer(was));
            } else {
                self.dc.PushAxisAlignedClip(&rf(r), D2D1_ANTIALIAS_MODE_ALIASED);
                self.undo.push(Undo::Clip(was));
            }
        }
    }
    pub fn pop(&mut self) {
        match self.undo.pop() {
            Some(Undo::Clip(was)) => { if !self.seen.is_empty() { unsafe { self.dc.PopAxisAlignedClip(); } } self.seen = was; }
            Some(Undo::Layer(was)) => { unsafe { self.dc.PopLayer(); } self.seen = was; }
            Some(Undo::Fade(f)) => self.fade = f,
            Some(Undo::Turn(m)) => { self.base = m; self.place(); }
            None => {}
        }
    }

    fn solid(&self, c: Color) -> ID2D1Brush {
        unsafe { self.brush.SetColor(&cf(c)); self.brush.SetOpacity(self.fade); }
        self.brush.clone().into()
    }
    fn fill(&self, f: &Fill, r: Rect) -> Option<ID2D1Brush> {
        let at = |p: Vec2| Vector2 { x: r.x + p.x * r.w, y: r.y + p.y * r.h };
        let bp = D2D1_BRUSH_PROPERTIES { opacity: self.fade, transform: Matrix3x2::identity() };
        let linear = |from: Vec2, to: Vec2, stops: &[(f32, Color)]| unsafe {
            self.dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: at(from), endPoint: at(to) }, Some(&bp), &self.stops(stops)?).ok().map(Into::into)
        };
        match *f {
            Fill::Solid(c) => (c.a() > 0).then(|| self.solid(c)),
            Fill::Linear { from, to, a, b, hold } => linear(from, to, &[(0.0, a), (hold.clamp(0.0, 0.999), a), (1.0, b)]),
            Fill::Stops { from, to, stops } => linear(from, to, stops),
            Fill::Radial { center, radius, a, b } => unsafe {
                self.dc.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: at(center), gradientOriginOffset: Vector2::zero(), radiusX: radius * r.w, radiusY: radius * r.h }, Some(&bp), &self.stops(&[(0.0, a), (1.0, b)])?).ok().map(Into::into)
            },
        }
    }
    fn stops(&self, stops: &[(f32, Color)]) -> Option<ID2D1GradientStopCollection> {
        let key: Vec<(u32, u32)> = stops.iter().map(|s| (s.0.to_bits(), s.1.0)).collect();
        let mut all = self.stops.borrow_mut();
        if let Some(s) = all.get(&key) { return Some(s.clone()); }
        let made: Vec<D2D1_GRADIENT_STOP> = stops.iter().map(|&(position, c)| {
            let mut color = cf(c);
            // Wine blends a gradient's colours as if they were premultiplied.
            if !self.layers { for v in [&mut color.r, &mut color.g, &mut color.b] { *v *= color.a; } }
            D2D1_GRADIENT_STOP { position, color }
        }).collect();
        let s = unsafe { ID2D1RenderTarget::CreateGradientStopCollection(&self.dc, &made, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }.ok()?;
        // Colours that fade make new ones with every frame.
        if all.len() > 64 { all.clear(); }
        all.insert(key, s.clone());
        Some(s)
    }
    pub fn rect(&self, r: Rect, rad: f32, fill: &Fill) {
        if r.is_empty() { return; }
        let Some(b) = self.fill(fill, r) else { return };
        let rad = rad.min(r.w / 2.0).min(r.h / 2.0);
        unsafe { if rad <= 0.0 { self.dc.FillRectangle(&rf(r), &b) } else { self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(r), radiusX: rad, radiusY: rad }, &b) } }
    }
    pub fn border(&self, r: Rect, rad: f32, w: f32, c: Color) {
        if r.is_empty() || c.a() == 0 || w <= 0.0 { return; }
        let i = r.shrink(w / 2.0);
        let rad = (rad.min(r.w / 2.0).min(r.h / 2.0) - w / 2.0).max(0.0);
        unsafe { self.dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(i), radiusX: rad, radiusY: rad }, &self.solid(c), w, None) }
    }

    pub fn hidden(&self) -> bool { self.seen.is_empty() }
    pub fn op(&mut self, op: &Op) {
        if self.seen.is_empty() && !matches!(op, Op::Clip { .. } | Op::Fade(_) | Op::Turn(_) | Op::Pop) { return; }
        unsafe {
            match op {
                Op::Rect { r, rad, fill } => self.rect(*r, *rad, fill),
                Op::Border { r, rad, w, c } => self.border(*r, *rad, *w, *c),
                Op::Ellipse { r, fill, w } => {
                    let Some(b) = self.fill(fill, *r) else { return };
                    let e = |r: Rect| D2D1_ELLIPSE { point: v2(r.center()), radiusX: r.w / 2.0, radiusY: r.h / 2.0 };
                    match *w { Stroke::Fill => self.dc.FillEllipse(&e(*r), &b), Stroke::Line(w) | Stroke::Round(w) => self.dc.DrawEllipse(&e(r.shrink(w / 2.0)), &b, w, None) }
                }
                Op::Line { a, b, w, c } => self.dc.DrawLine(v2(*a), v2(*b), &self.solid(*c), *w, &self.round),
                Op::Path { g, xf, fill, w } => {
                    let b = match fill { Fill::Solid(c) => Some(self.solid(*c)), f => g.GetBounds(None).ok().and_then(|b| self.fill(f, rect(b.left, b.top, b.right - b.left, b.bottom - b.top))) };
                    let Some(b) = b else { return };
                    let here = Matrix3x2::translation(self.at.x, self.at.y) * self.base;
                    self.dc.SetTransform(&(*xf * here));
                    match *w { Stroke::Fill => self.dc.FillGeometry(g, &b, None), Stroke::Line(w) | Stroke::Round(w) => self.dc.DrawGeometry(g, &b, w, &self.round) }
                    self.dc.SetTransform(&here);
                }
                Op::Text { l, at, c } => self.dc.DrawTextLayout(v2(*at), &l.layout, &self.solid(*c), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT),
                Op::Shadow { r, rad, blur, a } => self.shadow(*r, *rad, *blur, *a),
                Op::Clip { r, rad } => self.push_clip(*r, *rad),
                Op::Fade(k) => self.push_fade(*k),
                Op::Turn(m) => { let here = self.at; self.push_turn(Matrix3x2::translation(-here.x, -here.y) * *m * Matrix3x2::translation(here.x, here.y)); }
                Op::Pop => self.pop(),
                Op::Image { i, src, dst, rad, a, blur } => {
                    let Some(b) = self.bitmap(i) else { return };
                    if *blur > 0.0 && self.blurred(&b, *dst, *rad, *a, *blur) { return; }
                    self.picture(&b, *src, *dst, *rad, *a, i.size().x > dst.w * self.scale * 1.5);
                }
                Op::Video { t, src, dst, rad, a } => if let Some((b, src)) = self.video(t, *src, *dst) { {
                    let wide = src.map_or_else(|| b.GetPixelSize().width as f32, |s| s.w);
                    self.picture(&b, src, *dst, *rad, *a, wide > dst.w * self.scale * 1.5);
                } },
                Op::Kept { id, r, ops } => {
                    let size = ((r.w * self.scale).round().max(1.0) as u32, (r.h * self.scale).round().max(1.0) as u32);
                    if self.kept.as_ref().is_none_or(|k| k.id != *id || k.size != size) {
                        self.kept = None;
                        // No room for it on the card: drawn as it is, each time.
                        match self.aside(size, r.pos(), ops) { Ok(bmp) => self.kept = Some(Keep { id: *id, size, bmp, used: 0 }), Err(_) => { for op in ops.iter() { self.op(op); } return; } }
                    }
                    let now = self.frame;
                    if let Some(k) = &mut self.kept { k.used = now; self.dc.DrawBitmap(&k.bmp, Some(&rf(*r)), self.fade, D2D1_INTERPOLATION_MODE_LINEAR, None, None); }
                }
                Op::Raw(f, r) => {
                    let _ = self.dc.Flush(None, None);
                    f(&Raw { dc: &self.dc, d3d: &self.d3d, context: &self.ctx, rect: *r, scale: self.scale });
                }
            }
        }
    }

    fn bitmap(&mut self, i: &Image) -> Option<ID2D1Bitmap1> {
        if let Some((b, _)) = self.images.get(&i.0.id) { return Some(b.clone()); }
        let b = i.with_pixels(|px| unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: i.0.w, height: i.0.h }, Some(px.as_ptr() as _), i.0.w * 4, &props(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_PREMULTIPLIED)).ok() })??;
        i.uploaded();
        self.images.insert(i.0.id, (b.clone(), std::sync::Arc::downgrade(&i.0)));
        Some(b)
    }
    fn picture(&self, b: &ID2D1Bitmap1, src: Option<Rect>, dst: Rect, rad: f32, a: f32, shrunk: bool) {
        if dst.is_empty() { return; }
        unsafe {
            let s = b.GetPixelSize();
            let src = src.unwrap_or(rect(0.0, 0.0, s.width as f32, s.height as f32));
            if src.is_empty() { return; }
            let rad = rad.min(dst.w / 2.0).min(dst.h / 2.0);
            if rad <= 0.0 {
                let how = if shrunk && self.layers { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else { D2D1_INTERPOLATION_MODE_LINEAR };
                self.dc.DrawBitmap(b, Some(&rf(dst)), a * self.fade, how, Some(&rf(src)), None);
                return;
            }
            let m = Matrix3x2 { m11: dst.w / src.w, m12: 0.0, m21: 0.0, m22: dst.h / src.h, m31: dst.x - src.x * dst.w / src.w, m32: dst.y - src.y * dst.h / src.h };
            let how = if shrunk && self.layers { D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR } else { D2D1_INTERPOLATION_MODE_LINEAR };
            let Ok(br) = ID2D1DeviceContext::CreateBitmapBrush(&self.dc, b, Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: how }),
                Some(&D2D1_BRUSH_PROPERTIES { opacity: a * self.fade, transform: m })) else { return };
            self.dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rf(dst), radiusX: rad, radiusY: rad }, &br);
        }
    }
    /// The whole picture, covering `dst`, out of focus. False: this Direct2D has no effects.
    fn blurred(&mut self, b: &ID2D1Bitmap1, dst: Rect, rad: f32, a: f32, blur: f32) -> bool {
        unsafe {
            let s = b.GetPixelSize();
            let fit = dst.fit(s.width as f32 / s.height.max(1) as f32, true);
            let k = fit.w / s.width.max(1) as f32;
            let Ok(e) = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur) else { return false };
            e.SetInput(0, b, true);
            if e.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(blur / k).min(250.0).to_ne_bytes()).is_err() { return false; }
            let _ = e.SetValue(2, D2D1_PROPERTY_TYPE_ENUM, &1u32.to_ne_bytes()); // hard edges: no dark rim
            let Ok(out) = e.GetOutput() else { return false };
            self.push_clip(dst, rad);
            self.push_turn_local(Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: fit.x, m32: fit.y });
            self.dc.DrawImage(&out, None, None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER);
            self.pop();
            self.pop();
            // An effect has no opacity of its own: what shows through is laid back over it by the caller's veil.
            let _ = a;
            true
        }
    }
    fn push_turn_local(&mut self, m: Matrix3x2) {
        let h = self.at;
        self.push_turn(Matrix3x2::translation(-h.x, -h.y) * m * Matrix3x2::translation(h.x, h.y));
    }

    /// A soft black shadow from one small picture per radius and blur, stretched by its middle: the same everywhere, and cheaper than an effect.
    fn shadow(&mut self, r: Rect, rad: f32, blur: f32, a: f32) {
        let s = self.scale;
        let rad = rad.min(r.w / 2.0).min(r.h / 2.0);
        let (pr, pb) = ((rad * s).round() as u32, (blur * s).round().clamp(1.0, 96.0) as u32);
        let edge = pr + pb * 2; // a corner: the round part and the softness inside and outside
        let side = edge * 2 + 4;
        if !self.shadows.contains_key(&(pr, pb)) {
            if self.shadows.len() > 24 { self.shadows.clear(); }
            let px = shadow_picture(side as usize, pb as usize, pr as f32);
            let Ok(b) = (unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: side, height: side }, Some(px.as_ptr() as _), side * 4, &props(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_PREMULTIPLIED)) }) else { return };
            self.shadows.insert((pr, pb), b);
        }
        let b = &self.shadows[&(pr, pb)];
        let (o, e) = (r.grow(pb as f32 / s), edge as f32 / s);
        let ew = e.min(o.w / 2.0);
        let eh = e.min(o.h / 2.0);
        let xs = [(o.x, ew, 0.0, ew * s), (o.x + ew, o.w - 2.0 * ew, edge as f32 + 1.0, 2.0), (o.right() - ew, ew, side as f32 - ew * s, ew * s)];
        let ys = [(o.y, eh, 0.0, eh * s), (o.y + eh, o.h - 2.0 * eh, edge as f32 + 1.0, 2.0), (o.bottom() - eh, eh, side as f32 - eh * s, eh * s)];
        // Hard edges, or the seams between the nine parts show at a place between two pixels.
        unsafe { self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED); }
        for (y, h, sy, sh) in ys { for (x, w, sx, sw) in xs {
            if w > 0.0 && h > 0.0 { unsafe { self.dc.DrawBitmap(b, Some(&rf(rect(x, y, w, h))), a * self.fade, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, Some(&rf(rect(sx, sy, sw, sh))), None); } }
        } }
        unsafe { self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); }
    }

    /// The texture as something Direct2D draws, and the part of it that shows.
    fn video(&mut self, t: &Texture, src: Option<Rect>, dst: Rect) -> Option<(ID2D1Bitmap1, Option<Rect>)> {
        unsafe {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            t.texture.GetDesc(&mut d);
            let ptr = t.texture.as_raw() as isize;
            if d.Format == DXGI_FORMAT_B8G8R8A8_UNORM && d.ArraySize == 1 && d.BindFlags & D3D11_BIND_SHADER_RESOURCE.0 as u32 != 0 {
                // Direct2D reads it where it is; the wrapper lasts as long as it is shown.
                if let Some(c) = self.converted.iter_mut().find(|c| c.key == (ptr, u32::MAX, 0)) { c.used = self.frame; return Some((c.bmp.clone(), src)); }
                let bmp = self.dc.CreateBitmapFromDxgiSurface(&t.texture.cast::<IDXGISurface>().ok()?, Some(&props(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_IGNORE))).ok()?;
                self.converted.push(Converted { key: (ptr, u32::MAX, 0), size: (d.Width, d.Height), tex: t.texture.clone(), bmp: bmp.clone(), used: self.frame });
                return Some((bmp, src));
            }
            let src = src.unwrap_or(rect(0.0, 0.0, d.Width as f32, d.Height as f32)).intersect(rect(0.0, 0.0, d.Width as f32, d.Height as f32));
            // Scaled by the video processor to the size it shows at (never above the source's own).
            let even = |v: f32| ((v.round() as u32).max(2) + 1) & !1;
            let size = (even((dst.w * self.scale).min(src.w)), even((dst.h * self.scale).min(src.h)));
            let key = (ptr, t.slice, t.serial);
            if let Some(c) = self.converted.iter_mut().find(|c| c.key == key && c.size == size) { c.used = self.frame; return Some((c.bmp.clone(), None)); }
            // The last frame's picture of the same size is written over.
            let reuse = self.converted.iter().position(|c| c.size == size && c.key.1 != u32::MAX && c.used < self.frame);
            let (tex, bmp) = match reuse {
                Some(i) => { let c = self.converted.swap_remove(i); (c.tex, c.bmp) }
                None => {
                    let mut tex = None;
                    self.d3d.CreateTexture2D(&D3D11_TEXTURE2D_DESC { Width: size.0, Height: size.1, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                        Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, CPUAccessFlags: 0, MiscFlags: 0 }, None, Some(&mut tex)).ok()?;
                    let tex = tex?;
                    let bmp = self.dc.CreateBitmapFromDxgiSurface(&tex.cast::<IDXGISurface>().ok()?, Some(&props(D2D1_BITMAP_OPTIONS_NONE, D2D1_ALPHA_MODE_IGNORE))).ok()?;
                    (tex, bmp)
                }
            };
            // What Direct2D has queued so far goes first: it shares the device's context.
            let _ = self.dc.Flush(None, None);
            if let Err(e) = self.convert(t, &d, src, &tex, size) { if !std::mem::replace(&mut self.told, true) { rune_core::warn!("a video's picture could not be drawn (format {}): {e}", d.Format.0); } return None; }
            self.converted.push(Converted { key, size, tex, bmp: bmp.clone(), used: self.frame });
            Some((bmp, None))
        }
    }
    unsafe fn convert(&mut self, t: &Texture, d: &D3D11_TEXTURE2D_DESC, src: Rect, out: &ID3D11Texture2D, size: (u32, u32)) -> Result<()> {
        unsafe {
            let (vd, vc): (ID3D11VideoDevice, ID3D11VideoContext) = (self.d3d.cast()?, self.ctx.cast()?);
            let key = (d.Width, d.Height, size.0, size.1);
            if self.vp.as_ref().is_none_or(|v| v.key != key) {
                let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
                let en = vd.CreateVideoProcessorEnumerator(&D3D11_VIDEO_PROCESSOR_CONTENT_DESC { InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: d.Width, InputHeight: d.Height,
                    OutputFrameRate: rate, OutputWidth: size.0, OutputHeight: size.1, Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL })?;
                let vp = vd.CreateVideoProcessor(&en, 0)?;
                vc.VideoProcessorSetStreamAutoProcessingMode(&vp, 0, false);
                vc.VideoProcessorSetStreamFrameFormat(&vp, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
                self.vp = Some(Vp { key, en, vp });
            }
            let Vp { en, vp, .. } = self.vp.as_ref().unwrap();
            if let Ok(c1) = vc.cast::<ID3D11VideoContext1>() {
                let yuv = matches!(d.Format, DXGI_FORMAT_NV12 | DXGI_FORMAT_P010 | DXGI_FORMAT_YUY2 | DXGI_FORMAT_AYUV);
                c1.VideoProcessorSetStreamColorSpace1(vp, 0, if t.hdr { DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020 } else if yuv { DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709 } else { DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 });
                c1.VideoProcessorSetOutputColorSpace1(vp, DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709);
            }
            let r = RECT { left: src.x.round() as i32, top: src.y.round() as i32, right: src.right().round() as i32, bottom: src.bottom().round() as i32 };
            vc.VideoProcessorSetStreamSourceRect(vp, 0, true, Some(&r));
            let whole = RECT { left: 0, top: 0, right: size.0 as i32, bottom: size.1 as i32 };
            vc.VideoProcessorSetStreamDestRect(vp, 0, true, Some(&whole));
            vc.VideoProcessorSetOutputTargetRect(vp, true, Some(&whole));
            let (mut iv, mut ov) = (None, None);
            vd.CreateVideoProcessorInputView(&t.texture, en, &D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: t.slice } } }, Some(&mut iv))?;
            vd.CreateVideoProcessorOutputView(out, en, &D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, Anonymous: Default::default() }, Some(&mut ov))?;
            let Some(ov) = ov else { return Err(E_FAIL.into()) };
            let mut s = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(iv), ..std::mem::zeroed() }];
            let done = vc.VideoProcessorBlt(vp, &ov, 0, &s);
            ManuallyDrop::drop(&mut s[0].pInputSurface);
            done
        }
    }

    /// Draws `ops` into a picture of so many pixels with a context of their own; this one's work is not disturbed.
    fn aside(&mut self, size: (u32, u32), from: Vec2, ops: &[Op]) -> Result<ID2D1Bitmap1> {
        unsafe {
            let bmp = self.canvas(size.0, size.1)?;
            let dc = self.dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTarget(&bmp);
            let base = if self.layers { Matrix3x2::identity() } else { Matrix3x2::scale(self.scale, self.scale) };
            let dpi = if self.layers { 96.0 * self.scale } else { 96.0 };
            dc.SetDpi(dpi, dpi);
            let dc = std::mem::replace(&mut self.dc, dc);
            let was = (std::mem::replace(&mut self.fade, 1.0), std::mem::replace(&mut self.base, base), std::mem::replace(&mut self.at, from * -1.0), std::mem::replace(&mut self.seen, rect(-1e6, -1e6, 2e6, 2e6)), std::mem::take(&mut self.undo));
            self.dc.BeginDraw();
            self.dc.Clear(None);
            self.place();
            for op in ops { match op { Op::Pop => self.pop(), op => self.op(op) } }
            while !self.undo.is_empty() { self.pop(); }
            let done = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            self.dc = dc;
            (self.fade, self.base, self.at, self.seen, self.undo) = was;
            done.map(|()| bmp)
        }
    }

    /// An off-screen target of so many pixels, and its pixels read back (BGRA).
    pub fn canvas(&self, w: u32, h: u32) -> Result<ID2D1Bitmap1> {
        unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &props(D2D1_BITMAP_OPTIONS_TARGET, D2D1_ALPHA_MODE_PREMULTIPLIED)) }
    }
    pub fn read(&self, b: &ID2D1Bitmap1) -> Result<Vec<u8>> {
        unsafe {
            let s = b.GetPixelSize();
            let surface: IDXGISurface = b.GetSurface()?;
            let tex: ID3D11Texture2D = surface.cast()?;
            let mut d = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut d);
            (d.Usage, d.BindFlags, d.CPUAccessFlags, d.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            let mut copy = None;
            self.d3d.CreateTexture2D(&d, None, Some(&mut copy))?;
            let Some(copy) = copy else { return Err(E_FAIL.into()) };
            self.ctx.CopyResource(&copy, &tex);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            self.ctx.Map(&copy, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let mut out = Vec::with_capacity((s.width * s.height * 4) as usize);
            for y in 0..s.height as usize { out.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), s.width as usize * 4)); }
            self.ctx.Unmap(&copy, 0);
            Ok(out)
        }
    }
}

/// A black rounded square `blur` in from each edge, softened by three box blurs each way (close to a Gaussian). BGRA, premultiplied.
fn shadow_picture(side: usize, blur: usize, rad: f32) -> Vec<u8> {
    let b = blur as f32;
    let s = side as f32;
    let mut a: Vec<f32> = (0..side * side).map(|i| {
        let (x, y) = ((i % side) as f32 + 0.5, (i / side) as f32 + 0.5);
        let half = s / 2.0 - b;
        let (dx, dy) = (((x - s / 2.0).abs() - half + rad).max(0.0), ((y - s / 2.0).abs() - half + rad).max(0.0));
        (rad - dx.hypot(dy) + 0.5).clamp(0.0, 1.0)
    }).collect();
    let r = (blur / 3).max(1);
    let mut line = vec![0.0f32; side];
    for pass in 0..6 {
        let (step, jump) = if pass % 2 == 0 { (1, side) } else { (side, 1) };
        for l in 0..side {
            let at = |i: usize| l * jump + i * step;
            let mut sum = (0..=r.min(side - 1)).map(|i| a[at(i)]).sum::<f32>();
            for i in 0..side {
                line[i] = sum / (2 * r + 1) as f32;
                if i + r + 1 < side { sum += a[at(i + r + 1)]; }
                if i >= r { sum -= a[at(i - r)]; }
            }
            for i in 0..side { a[at(i)] = line[i]; }
        }
    }
    a.iter().flat_map(|&v| [0, 0, 0, (v * 255.0).round().clamp(0.0, 255.0) as u8]).collect()
}
