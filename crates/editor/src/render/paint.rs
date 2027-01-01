//! Texts, drawings and shapes made into textures by Direct2D and DirectWrite, only as big as they are, and kept while they are used.
use super::gpu::{BGRA, Target};
use rune_core::edit::*;
use rune_media::Gpu;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::mem::ManuallyDrop;
use std::sync::Arc;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::core::*;
use windows_numerics::{Matrix3x2, Vector2};

/// The word being said (the accent over a video); white when the text itself has that colour.
const LIT: [u8; 3] = [0xFF, 0xB4, 0x5C];
/// Letters on the word lit in a box.
const INK: [u8; 3] = [0x14, 0x20, 0x2F];
/// Behind a boxed text.
const BACKING: D2D1_COLOR_F = D2D1_COLOR_F { r: 0.055, g: 0.094, b: 0.141, a: 0.76 };

fn rgb(c: [u8; 3], a: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c[0] as f32 / 255., g: c[1] as f32 / 255., b: c[2] as f32 / 255., a } }
fn color(s: &str) -> [u8; 3] { parse_color(s).unwrap_or([255; 3]) }
fn lighter(c: [u8; 3], k: f32) -> [u8; 3] { c.map(|v| (v as f32 + (255. - v as f32) * k) as u8) }
fn at(x: f64, y: f64) -> Vector2 { Vector2 { x: x as f32, y: y as f32 } }

fn round_ends() -> D2D1_STROKE_STYLE_PROPERTIES1 {
    D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10., ..Default::default() }
}

/// Something drawn: its texture and the box it fills, in pixels of the frame at the size it was drawn.
pub struct Drawn { pub target: Target, pub x: f64, pub y: f64, pub scale: f64 }

/// The editor's fonts and how its texts are laid out: on any thread, without a graphics card.
pub struct Letters { write: IDWriteFactory, fonts: Option<IDWriteFontCollection> }

pub struct Painter {
    gpu: Arc<Gpu>,
    d2d: ID2D1Factory1,
    device: ID2D1Device,
    dc: ID2D1DeviceContext,
    letters: Letters,
    round: ID2D1StrokeStyle1,
    kept: HashMap<u64, (Arc<Drawn>, u64)>,
    bytes: usize,
    now: u64,
}
/// What drawings may take on the card before the ones not used lately go.
const MOST_BYTES: usize = 96 << 20;

/// What a text shows at a moment, in UTF-8 bytes: the word lit, and how much is typed.
#[derive(Clone, PartialEq, Hash)]
struct State { lit: Option<std::ops::Range<usize>>, typed: usize }

impl Painter {
    pub fn new(gpu: &Arc<Gpu>) -> Result<Painter> {
        unsafe {
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_MULTI_THREADED, None)?;
            let device = d2d.CreateDevice(&gpu.device.cast::<IDXGIDevice>()?)?;
            device.SetMaximumTextureMemory(32 << 20);
            let dc = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            let round = d2d.CreateStrokeStyle(&round_ends(), None)?;
            Ok(Painter { gpu: gpu.clone(), d2d, device, dc, letters: Letters::new()?, round, kept: HashMap::new(), bytes: 0, now: 0 })
        }
    }

    pub fn next_frame(&mut self) {
        self.now += 1;
        if self.bytes <= MOST_BYTES { return; }
        let mut old: Vec<_> = self.kept.iter().filter(|(_, (_, used))| self.now - used > 2).map(|(k, (_, used))| (*used, *k)).collect();
        old.sort_unstable();
        for (_, k) in old {
            if self.bytes <= MOST_BYTES * 3 / 4 { break; }
            if let Some((d, _)) = self.kept.remove(&k) { self.bytes -= (d.target.width * d.target.height * 4) as usize; }
        }
    }
    pub fn forget(&mut self) { self.kept.clear(); self.bytes = 0; unsafe { self.device.ClearResources(0) } }

    /// The item's drawing for a frame of this size at a source moment; none when there is nothing to see. A picture that grows is
    /// drawn once at its biggest.
    pub fn drawn(&mut self, item: &Item, frame: (u32, u32), source: f64) -> Result<Option<Arc<Drawn>>> {
        let state = match &item.what {
            What::Text(t) => State { lit: if t.style.follows() { t.lit(item.length(), source - item.start) } else { None }, typed: t.typed(item.start, item.end, source) },
            What::Stroke(_) | What::Shape(_) => State { lit: None, typed: 0 },
            _ => return Ok(None),
        };
        let mut scale = lim(item.max_scale(), 0.05, 20.);
        let mut h = DefaultHasher::new();
        (frame, scale.to_bits(), &state).hash(&mut h);
        hash_of(&item.what, &mut h);
        let key = h.finish();
        if let Some((d, used)) = self.kept.get_mut(&key) { *used = self.now; return Ok(Some(d.clone())); }

        let (w, h) = (frame.0 as f64, frame.1 as f64);
        let Some(b) = item.bounds() else { return Ok(None) };
        // Room round it for edges, shadows, letters over the box, an arrow's head.
        let room = match &item.what {
            What::Text(t) => t.size * h * 0.6,
            What::Stroke(s) => (s.width * h).max(1.),
            What::Shape(s) => (s.width * h).max(1.) * 4.,
            _ => 0.,
        };
        let mut area = (b.x * w - room, b.y * h - room, b.right() * w + room, b.bottom() * h + room);
        let layout = if let What::Text(t) = &item.what {
            if t.text.is_empty() || state.typed == 0 { return Ok(None); }
            let l = self.letters.layout(t, w, h)?;
            // Letters may be taller (or wider: one long word) than their box.
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe { l.GetMetrics(&mut m)?; }
            let (over_x, over_y) = (((m.widthIncludingTrailingWhitespace as f64 - b.w * w) / 2.).max(0.), ((m.height as f64 - b.h * h) / 2.).max(0.));
            area = (area.0 - over_x, area.1 - over_y, area.2 + over_x, area.3 + over_y);
            Some((l, m))
        } else { None };
        // Never many times the frame: past that it is enlarged.
        let most = ((area.2 - area.0) / (2. * w)).max((area.3 - area.1) / (2. * h)).max((area.2 - area.0).max(area.3 - area.1) / 8192.);
        scale = scale.min(1f64.max(1. / most)).min(8192. / (area.2 - area.0).max(area.3 - area.1).max(1.));
        let (x, y) = ((area.0 * scale).floor(), (area.1 * scale).floor());
        let size = |a: f64, b: f64| ((b * scale).ceil() - a).clamp(1., 8192.) as u32;
        let target = Target::new(&self.gpu, size(x, area.2), size(y, area.3), BGRA, false)?;
        unsafe {
            let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: BGRA, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96., dpiY: 96.,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: ManuallyDrop::new(None) };
            let bitmap = self.dc.CreateBitmapFromDxgiSurface(&target.texture.cast::<IDXGISurface>()?, Some(&props))?;
            self.dc.SetTarget(&bitmap);
            self.dc.BeginDraw();
            self.dc.Clear(None);
            self.dc.SetTransform(&Matrix3x2 { m11: scale as f32, m12: 0., m21: 0., m22: scale as f32, m31: -x as f32, m32: -y as f32 });
            let made = match (&item.what, &layout) {
                (What::Text(t), Some((l, m))) => text(&self.d2d, &self.dc, &self.round, t, l, m, &state, w, h),
                (What::Stroke(s), _) => self.stroke(s, w, h),
                (What::Shape(s), _) => self.shape(s, w, h),
                _ => Ok(()),
            };
            let ended = self.dc.EndDraw(None, None);
            self.dc.SetTarget(None);
            made.and(ended)?;
        }
        let d = Arc::new(Drawn { target, x: x / scale, y: y / scale, scale });
        self.bytes += (d.target.width * d.target.height * 4) as usize;
        self.kept.insert(key, (d.clone(), self.now));
        Ok(Some(d))
    }

    unsafe fn stroke(&self, s: &Stroke, w: f64, h: f64) -> Result<()> {
        unsafe {
            let brush = self.dc.CreateSolidColorBrush(&rgb(color(&s.color), 1.), None)?;
            let width = (s.width * h).max(1.) as f32;
            for line in s.strokes.iter().filter(|l| !l.is_empty()) {
                let p: Vec<Vector2> = line.iter().map(|p| at(p.x * w, p.y * h)).collect();
                if p.len() == 1 { self.dc.FillEllipse(&D2D1_ELLIPSE { point: p[0], radiusX: width / 2., radiusY: width / 2. }, &brush); continue; }
                let g = self.d2d.CreatePathGeometry()?;
                let sink = g.Open()?;
                sink.BeginFigure(p[0], D2D1_FIGURE_BEGIN_HOLLOW);
                // Through the middles of the points: a hand's line without corners.
                for i in 1..p.len() - 1 { sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: p[i], point2: Vector2 { x: (p[i].x + p[i + 1].x) / 2., y: (p[i].y + p[i + 1].y) / 2. } }); }
                sink.AddLine(p[p.len() - 1]);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                self.dc.DrawGeometry(&g, &brush, width, &self.round);
            }
            Ok(())
        }
    }

    unsafe fn shape(&self, s: &Shape, w: f64, h: f64) -> Result<()> {
        unsafe {
            let brush = self.dc.CreateSolidColorBrush(&rgb(color(&s.color), 1.), None)?;
            let width = (s.width * h).max(1.) as f32;
            let (a, b) = (at(s.from.x * w, s.from.y * h), at(s.to.x * w, s.to.y * h));
            match s.kind {
                ShapeKind::Rectangle => self.dc.DrawRectangle(&D2D_RECT_F { left: a.x.min(b.x), top: a.y.min(b.y), right: a.x.max(b.x), bottom: a.y.max(b.y) }, &brush, width, &self.round),
                ShapeKind::Ellipse => self.dc.DrawEllipse(&D2D1_ELLIPSE { point: Vector2 { x: (a.x + b.x) / 2., y: (a.y + b.y) / 2. }, radiusX: (a.x - b.x).abs() / 2., radiusY: (a.y - b.y).abs() / 2. }, &brush, width, &self.round),
                ShapeKind::Arrow => {
                    let (dx, dy) = (b.x - a.x, b.y - a.y);
                    let length = dx.hypot(dy);
                    if length < 1e-3 { return Ok(()); }
                    let (ux, uy) = (dx / length, dy / length);
                    // The head: a share of the line's width, no longer than the arrow.
                    let head = (width * 5.).min(length);
                    let base = Vector2 { x: b.x - ux * head, y: b.y - uy * head };
                    self.dc.DrawLine(a, base, &brush, width, &self.round);
                    let g = self.d2d.CreatePathGeometry()?;
                    let sink = g.Open()?;
                    sink.BeginFigure(b, D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLine(Vector2 { x: base.x - uy * head * 0.6, y: base.y + ux * head * 0.6 });
                    sink.AddLine(Vector2 { x: base.x + uy * head * 0.6, y: base.y - ux * head * 0.6 });
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    sink.Close()?;
                    self.dc.FillGeometry(&g, &brush, None);
                }
            }
            Ok(())
        }
    }
}

/// A text as it shows at a moment, on any target of `d2d`'s.
#[allow(clippy::too_many_arguments)]
unsafe fn text(d2d: &ID2D1Factory1, dc: &ID2D1RenderTarget, round_ends: &ID2D1StrokeStyle1, t: &Text, l: &IDWriteTextLayout, m: &DWRITE_TEXT_METRICS, state: &State, w: f64, h: f64) -> Result<()> {
    unsafe {
        let size = (t.size * h).max(1.) as f32;
        let (left, top, bw, bh) = ((t.rect.x * w) as f32, (t.rect.y * h) as f32, (t.rect.w * w) as f32, (t.rect.h * h) as f32);
        let origin = Vector2 { x: left + Letters::inset(t, h) as f32, y: top + (bh - m.height) / 2. };
        let own = color(&t.color);
        let second = t.second.as_deref().and_then(parse_color);
        let brush = |c: D2D1_COLOR_F| dc.CreateSolidColorBrush(&c, None);
        let round = match t.style { TextStyle::Box => 0.18, TextStyle::Pill => 0.5, _ => 0. };
        if round > 0. {
            let r = D2D_RECT_F { left, top, right: left + bw, bottom: top + bh };
            dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: bh.min(bw) * round, radiusY: bh.min(bw) * round }, &brush(second.map_or(BACKING, |c| rgb(c, 0.9)))?);
        }
        let own_box = D2D_RECT_F { left, top, right: left + bw, bottom: top + bh };
        match t.style {
            // A strip with a bar of light where the line begins.
            TextStyle::Band => {
                let r = (bh * 0.06).max(1.);
                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: own_box, radiusX: r, radiusY: r }, &brush(second.map_or(BACKING, |c| rgb(c, 0.9)))?);
                let bar = (bh * 0.085).max(2.);
                let x = if t.rtl() { left + bw - bar } else { left };
                dc.FillRectangle(&D2D_RECT_F { left: x, top, right: x + bar, bottom: top + bh }, &brush(rgb(if second.is_some() || own == LIT { own } else { LIT }, 1.))?);
            }
            // A tag: ringed in the letters' own colour.
            TextStyle::Tag => {
                let (r, w) = (bh.min(bw) * 0.5, (size * 0.07).max(1.));
                dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: own_box, radiusX: r, radiusY: r }, &brush(second.map_or(BACKING, |c| rgb(c, 0.9)))?);
                let inner = D2D_RECT_F { left: left + w * 1.5, top: top + w * 1.5, right: left + bw - w * 1.5, bottom: top + bh - w * 1.5 };
                dc.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: inner, radiusX: r, radiusY: r }, &brush(rgb(own, 0.95))?, w, None);
            }
            _ => {}
        }
        // Places in the text as DirectWrite counts them.
        let utf16 = |bytes: usize| t.text[..bytes].encode_utf16().count() as u32;
        let all = utf16(t.text.len());
        // Letters not typed yet keep their places and are not seen.
        let hidden = brush(D2D1_COLOR_F::default())?;
        if state.typed < t.text.len() { let from = utf16(state.typed); l.SetDrawingEffect(&hidden, DWRITE_TEXT_RANGE { startPosition: from, length: all - from })?; }
        // One shape for each run of letters.
        let shapes = |dx: f32| -> Result<Vec<ID2D1Geometry>> {
            let made = std::cell::RefCell::new(vec![]);
            let r: IDWriteTextRenderer = Shapes { d2d: d2d.clone(), hidden: hidden.clone().cast()?, made }.into();
            l.Draw(None, &r, origin.x + dx, origin.y + dx)?;
            Ok(r.cast_object::<Shapes>()?.made.take())
        };
        let word = t.style.follows();
        let edge = second.filter(|_| !word).unwrap_or(if is_light(own) { [0; 3] } else { [255; 3] });
        let edged = |all: &[ID2D1Geometry], c: D2D1_COLOR_F, width: f32| -> Result<()> {
            let b = brush(c)?;
            for g in all { dc.DrawGeometry(g, &b, (size * width).max(1.), round_ends); }
            Ok(())
        };
        let filled = |all: &[ID2D1Geometry], c: D2D1_COLOR_F| -> Result<()> {
            let b = brush(c)?;
            for g in all { dc.FillGeometry(g, &b, None); }
            Ok(())
        };
        let halo = |all: &[ID2D1Geometry], strength: f32| -> Result<()> {
            for (width, alpha) in [(0.44, 0.10), (0.32, 0.16), (0.21, 0.24), (0.11, 0.34)] { edged(all, rgb(own, alpha * strength), width)?; }
            Ok(())
        };
        match t.style {
            // Letters that stand out of the picture: their side in the other colour.
            TextStyle::Lift => {
                let side = second.unwrap_or(if own == LIT { INK } else { LIT });
                for n in (1..=6).rev() { filled(&shapes(size * 0.014 * n as f32)?, rgb(side, 1.))?; }
            }
            TextStyle::Edge => { edged(&shapes((size * 0.04).max(1.))?, rgb(edge, 0.45), 0.2)?; edged(&shapes(0.)?, rgb(edge, 1.), 0.2)?; }
            TextStyle::Follow => edged(&shapes(0.)?, rgb(edge, 0.85), 0.12)?,
            TextStyle::Halo => { let g = shapes(0.)?; for (width, alpha) in [(0.7, 0.07), (0.5, 0.10), (0.32, 0.16), (0.16, 0.26)] { edged(&g, rgb(own, alpha), width)?; } }
            TextStyle::Tube => {
                // Only the letters' rim is lit; filled last, so that no seam shows where Arabic letters join.
                let g = shapes(0.)?;
                halo(&g, 0.7)?;
                edged(&g, rgb(own, 1.), 0.13)?;
                edged(&g, rgb(lighter(own, 0.7), 1.), 0.05)?;
                return filled(&g, rgb(own.map(|v| (v as f32 * 0.16) as u8 + 8), 1.));
            }
            TextStyle::Shadow => filled(&shapes((size * 0.07).max(1.))?, rgb(edge, 0.85))?,
            TextStyle::Outline | TextStyle::Words => edged(&shapes(0.)?, rgb(edge, 1.), 0.14)?,
            TextStyle::Glow => halo(&shapes(0.)?, 0.6)?,
            TextStyle::Neon => {
                // A tube of light: the colour's halo round letters lit from inside.
                let g = shapes(0.)?;
                halo(&g, 1.)?;
                edged(&g, rgb(own, 1.), 0.05)?;
                return filled(&g, rgb(lighter(own, 0.6), 1.));
            }
            TextStyle::Plain | TextStyle::Band | TextStyle::Tag | TextStyle::Box | TextStyle::Pill => {}
        }
        if let Some(word) = state.lit.clone().filter(|r| r.end <= state.typed) {
            let from = utf16(word.start);
            if t.style == TextStyle::Follow {
                // The word stands on a box of light.
                let (mut found, mut n) = ([DWRITE_HIT_TEST_METRICS::default(); 4], 0);
                if l.HitTestTextRange(from, utf16(word.end) - from, origin.x, origin.y, Some(&mut found), &mut n).is_ok() {
                    let (c, pad) = (second.unwrap_or(LIT), size * 0.12);
                    for f in &found[..(n as usize).min(4)] {
                        let r = D2D_RECT_F { left: f.left - pad, top: f.top + f.height * 0.04, right: f.left + f.width + pad, bottom: f.top + f.height * 0.98 };
                        dc.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: size * 0.2, radiusY: size * 0.2 }, &brush(rgb(c, 1.))?);
                    }
                    l.SetDrawingEffect(&brush(rgb(if is_light(c) { INK } else { [255; 3] }, 1.))?, DWRITE_TEXT_RANGE { startPosition: from, length: utf16(word.end) - from })?;
                }
            } else {
            l.SetDrawingEffect(&brush(rgb(second.unwrap_or(if own == LIT { [255; 3] } else { LIT }), 1.))?, DWRITE_TEXT_RANGE { startPosition: from, length: utf16(word.end) - from })?;
            }
        }
        dc.DrawTextLayout(origin, l, &brush(rgb(own, 1.))?, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        Ok(())
    }
}

impl Letters {
    pub fn new() -> Result<Letters> {
        let write: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let fonts = own_fonts(&write).inspect_err(|e| rune_core::warn!("the editor's fonts: {e}")).ok();
        Ok(Letters { write, fonts })
    }
    /// DirectWrite's factory and the shipped fonts (families as `core::edit::FONTS` names them), for a list of fonts that shows each in itself.
    pub fn fonts(&self) -> (&IDWriteFactory, Option<&IDWriteFontCollection>) { (&self.write, self.fonts.as_ref()) }
    /// The text in its box's width on a frame `w` by `h`, as the compositor draws it.
    pub fn layout(&self, t: &Text, w: f64, h: f64) -> Result<IDWriteTextLayout> {
        let font = font_of(&t.font);
        let own = self.fonts.as_ref().filter(|_| font.file.is_some());
        unsafe {
            let f = self.write.CreateTextFormat(&HSTRING::from(font.family), own, DWRITE_FONT_WEIGHT(font.weight as i32), DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, (t.size * h).max(1.) as f32,
                &HSTRING::from(if t.rtl() { "ar" } else { "en-us" }))?;
            f.SetTextAlignment(match t.align { TextAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER, TextAlign::Start => DWRITE_TEXT_ALIGNMENT_LEADING, TextAlign::End => DWRITE_TEXT_ALIGNMENT_TRAILING })?;
            f.SetReadingDirection(if t.rtl() { DWRITE_READING_DIRECTION_RIGHT_TO_LEFT } else { DWRITE_READING_DIRECTION_LEFT_TO_RIGHT })?;
            let text: Vec<u16> = t.text.encode_utf16().collect();
            self.write.CreateTextLayout(&text, &f, (t.rect.w * w - 2. * Self::inset(t, h)).max(1.) as f32, 100_000.)
        }
    }
    /// The text as the saved clip shows it, alone on a see-through picture `w` by `h` pixels big (BGRA premultiplied): for the lists
    /// that show a font or a style in itself. `lit`: its first word is being said. On any thread with COM.
    pub fn picture(&self, t: &Text, lit: bool, w: u32, h: u32) -> Result<Vec<u8>> {
        use windows::Win32::Graphics::Imaging::*;
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let bitmap = wic.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
            let d2d: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let round = d2d.CreateStrokeStyle(&round_ends(), None)?;
            let to = d2d.CreateWicBitmapRenderTarget(&bitmap, &D2D1_RENDER_TARGET_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: BGRA, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96., dpiY: 96., ..Default::default() })?;
            let (fw, fh) = (w as f64, h as f64);
            let l = self.layout(t, fw, fh)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            to.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            to.BeginDraw();
            to.Clear(None);
            let state = State { lit: if lit { t.word_ranges().first().cloned() } else { None }, typed: t.text.len() };
            let made = text(&d2d, &to, &round, t, &l, &m, &state, fw, fh);
            let ended = to.EndDraw(None, None);
            made.and(ended)?;
            let mut px = vec![0; w as usize * h as usize * 4];
            bitmap.CopyPixels(std::ptr::null(), w * 4, &mut px)?;
            Ok(px)
        }
    }
    /// How far from its box's sides (pixels) a text that is not centred stands.
    pub fn inset(t: &Text, h: f64) -> f64 { if t.align == TextAlign::Center { 0. } else { t.size * h * 0.5 } }
    /// How big a text's box is for its letters on a frame of this size, as shares of it; `most`: no wider than this.
    pub fn text_box(&self, t: &Text, frame: (f64, f64), most: f64) -> Result<(f64, f64)> {
        let (w, h) = frame;
        let pad = t.size * h * 0.5;
        let mut own = Text { align: TextAlign::Center, ..t.clone() };
        if own.text.is_empty() { own.text = "Aa".into(); }
        own.rect.w = (most - pad * 2. / w).max(0.01);
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe { self.layout(&own, w, h)?.GetMetrics(&mut m)?; }
        Ok((((m.widthIncludingTrailingWhitespace as f64 + pad * 2.) / w).min(1.), ((m.height as f64 + pad) / h).min(1.)))
    }
}

fn hash_of(w: &What, h: &mut DefaultHasher) {
    let bits = |v: &[f64], h: &mut DefaultHasher| v.iter().for_each(|v| v.to_bits().hash(h));
    match w {
        What::Text(t) => { (0u8, &t.text, &t.color, &t.second, t.align, t.style, &t.font).hash(h); bits(&[t.rect.x, t.rect.y, t.rect.w, t.rect.h, t.size], h); }
        What::Stroke(s) => { (1u8, &s.color, s.strokes.len()).hash(h); bits(&[s.width], h); for l in &s.strokes { l.len().hash(h); l.iter().for_each(|p| bits(&[p.x, p.y], h)); } }
        What::Shape(s) => { (2u8, s.kind, &s.color).hash(h); bits(&[s.from.x, s.from.y, s.to.x, s.to.y, s.width], h); }
        _ => {}
    }
}

/// The shipped fonts as a private collection: nothing is installed.
fn own_fonts(f: &IDWriteFactory) -> Result<IDWriteFontCollection> {
    unsafe {
        let f5: IDWriteFactory5 = f.cast()?;
        let b = f5.CreateFontSetBuilder()?;
        for font in FONTS.iter().filter_map(|f| f.file) {
            let path = rune_core::paths::asset(&format!("fonts/{font}"));
            let file = f.CreateFontFileReference(PCWSTR(rune_win::wide(&path).as_ptr()), None)?;
            if let Err(e) = b.AddFontFile(&file) { rune_core::warn!("font {font}: {e}"); }
        }
        f5.CreateFontCollectionFromFontSet(&b.CreateFontSet()?)?.cast()
    }
}

/// Takes a layout's letters as shapes, but the ones drawn with `hidden`.
#[implement(IDWriteTextRenderer)]
struct Shapes { d2d: ID2D1Factory1, hidden: IUnknown, made: std::cell::RefCell<Vec<ID2D1Geometry>> }
// Made, drawn with and dropped inside one call.
unsafe impl Send for Shapes {}
unsafe impl Sync for Shapes {}
impl IDWritePixelSnapping_Impl for Shapes_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> { Ok(true.into()) }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, m: *mut DWRITE_MATRIX) -> Result<()> {
        if !m.is_null() { unsafe { *m = DWRITE_MATRIX { m11: 1., m22: 1., ..Default::default() } } }
        Ok(())
    }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> { Ok(1.) }
}
impl IDWriteTextRenderer_Impl for Shapes_Impl {
    fn DrawGlyphRun(&self, _: *const core::ffi::c_void, x: f32, y: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN, _: *const DWRITE_GLYPH_RUN_DESCRIPTION, effect: Ref<IUnknown>) -> Result<()> {
        if effect.as_ref().is_some_and(|e| e.cast::<IUnknown>().is_ok_and(|e| e == self.hidden)) { return Ok(()); }
        unsafe {
            let r = run.as_ref().ok_or(E_FAIL)?;
            let Some(face) = r.fontFace.as_ref() else { return Ok(()) };
            let g = self.d2d.CreatePathGeometry()?;
            let sink = g.Open()?;
            let some = |p: *const f32| (!p.is_null()).then_some(p);
            face.GetGlyphRunOutline(r.fontEmSize, r.glyphIndices, some(r.glyphAdvances), (!r.glyphOffsets.is_null()).then_some(r.glyphOffsets), r.glyphCount, r.isSideways.as_bool(), r.bidiLevel % 2 == 1, &sink.cast::<ID2D1SimplifiedGeometrySink>()?)?;
            sink.Close()?;
            self.made.borrow_mut().push(self.d2d.CreateTransformedGeometry(&g, &Matrix3x2 { m11: 1., m12: 0., m21: 0., m22: 1., m31: x, m32: y })?.cast()?);
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn DrawStrikethrough(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn DrawInlineObject(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
}
