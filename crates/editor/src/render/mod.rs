//! The compositor: one picture of an edit at a moment, for the preview and the saved file alike.
//!
//! The clip's frames come from a [`Frames`] (the player's or the export's decoders), as textures on the same card. The
//! picture, its colours and its pointwise effects are one draw; texts, pictures and the rest are one quad each.
mod gpu;
mod paint;
mod pictures;

pub use gpu::Target;
pub use paint::Letters;
use gpu::{BGRA, Card, Draw, Over, Pass, WORK};
use rune_core::edit::*;
use rune_media::Gpu;
use std::collections::HashMap;
use std::sync::Arc;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Result;

/// A decoded picture ready to be read by a shader.
pub struct Frame {
    /// BGRA, or the luma of NV12/P010.
    pub picture: ID3D11ShaderResourceView,
    /// NV12/P010's colour planes; none: `picture` is BGRA.
    pub colour: Option<ID3D11ShaderResourceView>,
    /// The picture's size as stored, and the texture's it lies in the top left of.
    pub width: u32,
    pub height: u32,
    pub texture: (u32, u32),
    /// PQ, BT.2020.
    pub hdr: bool,
    /// Degrees clockwise it is turned to be shown (a phone's video).
    pub rotation: u32,
    /// Its moment in the file, in seconds.
    pub at: f64,
}
// Views are free-threaded.
unsafe impl Send for Frame {}
unsafe impl Sync for Frame {}

impl Frame {
    /// Views of a texture that a shader may read (BGRA, NV12 or P010, bound as one).
    pub fn new(gpu: &Gpu, texture: &ID3D11Texture2D, size: (u32, u32), hdr: bool, rotation: u32, at: f64) -> Result<Frame> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc); }
        let view = |format| -> Result<ID3D11ShaderResourceView> {
            let desc = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: format, ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } } };
            let mut v = None;
            unsafe { gpu.device.CreateShaderResourceView(texture, Some(&desc), Some(&mut v))?; }
            v.ok_or_else(|| windows::Win32::Foundation::E_FAIL.into())
        };
        let (picture, colour) = match desc.Format {
            DXGI_FORMAT_NV12 => (view(DXGI_FORMAT_R8_UNORM)?, Some(view(DXGI_FORMAT_R8G8_UNORM)?)),
            DXGI_FORMAT_P010 => (view(DXGI_FORMAT_R16_UNORM)?, Some(view(DXGI_FORMAT_R16G16_UNORM)?)),
            f => (view(f)?, None),
        };
        Ok(Frame { picture, colour, width: size.0, height: size.1, texture: (desc.Width, desc.Height), hdr, rotation, at })
    }
}

/// Whose pictures are asked for: each is a decoder of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lane {
    /// The clip (its part's number tells two shots of one file apart while they cross).
    Clip { file: usize, part: usize },
    /// A video over the clip.
    Over(Id),
    Camera,
}
/// Where the compositor gets decoded pictures.
pub trait Frames {
    /// The picture of `file` shown at `at` seconds of it; none: there is none (yet), nothing is drawn.
    fn frame(&mut self, lane: Lane, file: &str, at: f64) -> Option<Arc<Frame>>;
    /// It will be asked for in a moment: all of a picture's are, before the first is waited for.
    fn soon(&mut self, lane: Lane, file: &str, at: f64) { let _ = (lane, file, at); }
}
/// The decoded pictures one drawing needs, fetched before the card is locked for it (the decoders need the card, too).
struct Got(Vec<(Lane, Option<Arc<Frame>>)>);
impl Got {
    fn fetch(p: &Project, m: &Moment, hidden: &[Id], frames: &mut dyn Frames) -> Got {
        let mut need: Vec<(Lane, &str, f64)> = vec![];
        for shot in m.cross.map_or(vec![m.now], |(a, b, ..)| vec![a, b]) {
            let Some((n, begin)) = p.file_of(shot.part) else { continue };
            let file = &p.sources[n];
            if !file.still && !p.is_picture() { need.push((Lane::Clip { file: n, part: shot.part }, &file.file, shot.source - begin)); }
            if let Some(f) = p.frame.as_ref().filter(|f| f.kind == FrameKind::Camera) && let Some(camera) = &f.camera { need.push((Lane::Camera, camera, shot.source - begin + f.camera_offset)); }
        }
        for item in &p.items {
            if let What::Video(v) = &item.what && p.is_shown(item) && p.shows(item, m.now.source) && !hidden.contains(&item.id) { need.push((Lane::Over(item.id), &v.file, v.from + m.now.source - item.start)); }
        }
        for (lane, file, at) in &need { frames.soon(*lane, file, *at); }
        Got(need.into_iter().map(|(lane, file, at)| (lane, frames.frame(lane, file, at))).collect())
    }
    fn of(&self, lane: Lane) -> Option<Source> { self.0.iter().find(|g| g.0 == lane).and_then(|g| g.1.as_deref()).map(Source::of) }
}

struct Source { picture: ID3D11ShaderResourceView, colour: Option<ID3D11ShaderResourceView>, size: (f64, f64), texture: (f64, f64), hdr: bool, rotation: u32 }
impl Source {
    fn of(f: &Frame) -> Source {
        Source { picture: f.picture.clone(), colour: f.colour.clone(), size: (f.width as f64, f.height as f64), texture: (f.texture.0 as f64, f.texture.1 as f64), hdr: f.hdr, rotation: f.rotation }
    }
    fn still(s: &pictures::Still) -> Source {
        let size = (s.width as f64, s.height as f64);
        Source { picture: s.srv.clone(), colour: None, size, texture: size, hdr: false, rotation: 0 }
    }
    /// Its shape as it is shown.
    fn aspect(&self) -> f64 { let a = self.size.0 / self.size.1.max(1.); if self.rotation % 180 == 90 { 1. / a } else { a } }
    fn textures(&self) -> [Option<&ID3D11ShaderResourceView>; 3] { [Some(&self.picture), self.colour.as_ref(), None] }

    /// Reads `window` (0..1 of the picture as `turn` shows it) into the draw, for a quad `w` by `h` pixels big.
    fn aim(&self, d: &mut Draw, turn: Turn, window: Rect, w: f64, h: f64) {
        let upright = Turn { flip_h: false, flip_v: false, degrees: (self.rotation % 360) as u16 };
        let (kx, ky) = (self.size.0 / self.texture.0.max(1.), self.size.1 / self.texture.1.max(1.));
        let to = |x: f64, y: f64| { let p = upright.stored(turn.stored(Point { x: window.x + x * window.w, y: window.y + y * window.h })); (p.x * kx, p.y * ky) };
        let (o, x, y) = (to(0., 0.), to(1., 0.), to(0., 1.));
        d.tex = [[(x.0 - o.0) as f32, (y.0 - o.0) as f32, o.0 as f32, 0.], [(x.1 - o.1) as f32, (y.1 - o.1) as f32, o.1 as f32, 0.]];
        // Half a texel inside its own part: a neighbour's colour (or the padding under a video) is never read.
        let far = to(1., 1.);
        let (hx, hy) = (0.5 / self.texture.0, 0.5 / self.texture.1);
        d.bounds = [(o.0.min(far.0) + hx) as f32, (o.1.min(far.1) + hy) as f32, (o.0.max(far.0) - hx) as f32, (o.1.max(far.1) - hy) as f32];
        (d.size[0], d.size[1]) = (self.texture.0 as f32, self.texture.1 as f32);
        // Texels a pixel: one read for each, up to four; none (a sharp enlargement) when there are fewer than one.
        let across = ((x.0 - o.0) * self.texture.0).hypot((x.1 - o.1) * self.texture.1) / w.max(1.);
        let down = ((y.0 - o.0) * self.texture.0).hypot((y.1 - o.1) * self.texture.1) / h.max(1.);
        let k = across.max(down);
        d.kind[0] = if self.colour.is_none() { 0. } else if self.hdr { 2. } else { 1. };
        d.kind[1] = if k < 0.99 { 0. } else { (k - 0.05).ceil().clamp(1., 4.) as f32 };
        let (kr, kb) = if self.hdr { (0.2627, 0.0593) } else if self.size.1.min(self.size.0) <= 576. { (0.299, 0.114) } else { (0.2126, 0.0722) };
        d.yuv = [kr, kb, 0., 0.];
    }
}

/// A pass over the whole frame: what it does and the colour steps after it.
enum Does { Picture, Again, Sharpen(f64), Split(f64, f64), Glow(f64, f64), Trail(Id, f64) }
struct Step1 { does: Does, ops: Vec<[[f32; 4]; 3]> }

pub struct Compositor {
    card: Card,
    paint: paint::Painter,
    pictures: pictures::Pictures,
    out: Option<Target>,
    /// Each motion blur's last picture, and the source moment it was made at.
    trails: HashMap<Id, (Arc<Target>, f64)>,
    /// Items left out of the picture (a text being typed in place).
    pub hidden: Vec<Id>,
}
// Used by one thread at a time; Direct2D's factory is the multithreaded one.
unsafe impl Send for Compositor {}

const BLACK: [f32; 4] = [0., 0., 0., 1.];

impl Compositor {
    pub fn new(gpu: &Arc<Gpu>) -> Result<Compositor> {
        Ok(Compositor { card: Card::new(gpu)?, paint: paint::Painter::new(gpu)?, pictures: pictures::Pictures::new(gpu), out: None, trails: HashMap::new(), hidden: vec![] })
    }
    pub fn gpu(&self) -> &Arc<Gpu> { &self.card.gpu }
    /// Drops what can be made again (the window is minimised, the editor closed).
    pub fn forget(&mut self) {
        self.card.forget();
        self.paint.forget();
        self.pictures.forget();
        self.trails.clear();
        self.out = None;
    }

    /// The edit at `t` edit seconds, `size` pixels big. The answer is drawn over by the next call.
    pub fn draw(&mut self, p: &Project, t: f64, size: (u32, u32), frames: &mut dyn Frames) -> Result<&Target> {
        if !self.out.as_ref().is_some_and(|o| (o.width, o.height) == size) { self.out = Some(Target::new(&self.card.gpu, size.0, size.1, BGRA, false)?); }
        let out = self.out.take().ok_or(windows::Win32::Foundation::E_FAIL)?;
        let made = self.draw_on(&out, p, t, frames);
        made.map(|_| &*self.out.insert(out))
    }

    /// The same onto a target of the caller's (BGRA).
    pub fn draw_on(&mut self, out: &Target, p: &Project, t: f64, frames: &mut dyn Frames) -> Result<()> {
        let m = p.moment(t);
        let got = m.as_ref().map(|m| Got::fetch(p, m, &self.hidden, frames));
        let _whole = self.card.enter();
        self.paint.next_frame();
        self.pictures.next_frame();
        let (Some(m), Some(got)) = (m, &got) else { self.card.clear(out, BLACK); return Ok(()) };
        match m.cross {
            None => self.scene(p, m.now, out, got, false)?,
            Some((a, b, kind, u)) => {
                let (first, next) = (self.card.work(out.width, out.height, WORK)?, self.card.work(out.width, out.height, WORK)?);
                self.scene(p, a, &first, got, true)?;
                self.scene(p, b, &next, got, true)?;
                let kind = match kind { Transition::None | Transition::Fade => 1., Transition::FadeBlack => 2., Transition::Wipe => 3., Transition::Slide => 4. };
                let d = Draw { a: [u as f32, 0., 0., 0.], kind: [0., 1., kind, 0.], ..Draw::default() };
                self.card.draw(Pass::Mix, Over::Replace, out, &d, [Some(&first.srv), None, Some(&next.srv)])?;
            }
        }
        for item in p.draw_order() {
            if p.shows(item, m.now.source) && !self.hidden.contains(&item.id) && !matches!(item.what, What::Blur(_)) { self.layer(item, m.now.source, out, got)?; }
        }
        // Motion blurs not seen for a while give their picture back.
        self.trails.retain(|id, (_, at)| p.item(*id).is_some_and(|i| m.now.source >= i.start && m.now.source <= i.end && (*at - m.now.source).abs() < 1.));
        Ok(())
    }

    // ------------------------------------------------------------ the clip's picture

    fn plan(&self, p: &Project, shot: Shot, boxes: bool) -> Vec<Step1> {
        let mut all = vec![Step1 { does: Does::Picture, ops: vec![] }];
        let seed = ((shot.source * 60.).round() as i64).rem_euclid(1009) as f32;
        let f3 = |v: [f64; 3], w: f32| [v[0] as f32, v[1] as f32, v[2] as f32, w];
        const O: [f32; 4] = [0.; 4];
        fn op(all: &mut Vec<Step1>, o: [[f32; 4]; 3]) {
            if all.last().is_none_or(|s| s.ops.len() == 8) { all.push(Step1 { does: Does::Again, ops: vec![] }); }
            if let Some(s) = all.last_mut() { s.ops.push(o); }
        }
        for tone in p.tones(shot.part) {
            match tone {
                Tone::Eq { light, contrast, saturation } => op(&mut all, [[light as f32, contrast as f32, saturation as f32, 1.], O, O]),
                Tone::Balance([s, m, h]) => op(&mut all, [f3(s, 2.), f3(m, 0.), f3(h, 0.)]),
                Tone::Curve(c) => {
                    let m = Tone::bends(&c);
                    op(&mut all, [[0., 0., 0., 3.], c.map(|v| v as f32), f3(m, 0.)]);
                }
                Tone::Noise(k) => op(&mut all, [[k as f32, seed, 0., 4.], O, O]),
                Tone::Sharpen(k) => all.push(Step1 { does: Does::Sharpen(k), ops: vec![] }),
            }
        }
        // The blurred boxes come before the effects: what is hidden stays hidden under a glow.
        if boxes { all.push(Step1 { does: Does::Again, ops: vec![] }); }
        for item in p.effects_at(shot.source) {
            let mut steps = vec![];
            item.effect_steps(shot.source, &mut steps);
            for s in steps {
                match s {
                    Step::Flash(k) => op(&mut all, [[k as f32, 0., 0., 5.], O, O]),
                    Step::Vignette(k) => op(&mut all, [[k as f32, 0., 0., 6.], O, O]),
                    Step::Noise(k) => op(&mut all, [[k as f32, seed, 0., 4.], O, O]),
                    Step::Lines(k) => op(&mut all, [[k as f32, 0., 0., 8.], O, O]),
                    Step::Sepia(k) => { let [r, g, b] = sepia(k); op(&mut all, [f3(r, 7.), f3(g, 0.), f3(b, 0.)]) }
                    Step::Split(r, b) => all.push(Step1 { does: Does::Split(r, b), ops: vec![] }),
                    Step::Glow(sigma, k) => all.push(Step1 { does: Does::Glow(sigma, k), ops: vec![] }),
                    Step::Trail(k) => all.push(Step1 { does: Does::Trail(item.id, k), ops: vec![] }),
                }
            }
        }
        if boxes && all.last().is_some_and(|s| matches!(s.does, Does::Again) && s.ops.is_empty()) { all.pop(); }
        all
    }

    /// One shot with its zoom, look, blurred boxes and effects over the whole of `out`. `crossing`: one of two.
    fn scene(&mut self, p: &Project, shot: Shot, out: &Target, got: &Got, crossing: bool) -> Result<()> {
        let blurs: Vec<_> = p.draw_order().into_iter().filter(|i| matches!(i.what, What::Blur(_)) && p.shows(i, shot.source) && !self.hidden.contains(&i.id)).cloned().collect();
        let plan = self.plan(p, shot, !blurs.is_empty());
        let zoom = p.zoom_at(shot);
        let boxed = |s: &Step1| matches!(s.does, Does::Again) && !blurs.is_empty();
        // With nothing after the boxes they are drawn last of all.
        let boxes_at = plan.iter().position(boxed).unwrap_or(plan.len());
        let mut now: Option<Arc<Target>> = None;
        for (n, step) in plan.iter().enumerate() {
            if n == boxes_at && let Some(t) = &now { self.boxes(t.clone(), &blurs, shot.source, zoom)?; }
            let last = n + 1 == plan.len();
            let made = if last { None } else { Some(self.card.work(out.width, out.height, WORK)?) };
            let to = made.as_deref().unwrap_or(out);
            let mut d = Draw { size: [out.width as f32, out.height as f32, out.width as f32, out.height as f32], ..Draw::default() };
            for (k, o) in step.ops.iter().enumerate() { d.ops[k * 3..k * 3 + 3].copy_from_slice(o); }
            let before = now.take();
            match (&step.does, &before) {
                (Does::Picture, _) => self.picture(p, shot, to, zoom, d, got)?,
                (_, None) => {}
                (Does::Again, Some(b)) => self.card.draw(Pass::Filter, Over::Replace, to, &d, [Some(&b.srv), None, None])?,
                (Does::Sharpen(k), Some(b)) => { d.kind = [0., 1., 1., *k as f32]; self.card.draw(Pass::Filter, Over::Replace, to, &d, [Some(&b.srv), None, None])? }
                (Does::Split(r, bl), Some(b)) => { d.kind = [0., 1., 2., 0.]; d.a = [*r as f32, *bl as f32, 0., 0.]; self.card.draw(Pass::Filter, Over::Replace, to, &d, [Some(&b.srv), None, None])? }
                (Does::Glow(sigma, k), Some(b)) => {
                    let whole = Source { picture: b.srv.clone(), colour: None, size: (b.width as f64, b.height as f64), texture: (b.width as f64, b.height as f64), hdr: false, rotation: 0 };
                    let soft = self.soft(&whole, Turn::default(), Rect::FULL, (b.width as f64, b.height as f64), sigma * b.height as f64)?;
                    d.kind = [0., 1., 3., *k as f32];
                    self.card.draw(Pass::Filter, Over::Replace, to, &d, [Some(&b.srv), None, Some(&soft.srv)])?;
                }
                (Does::Trail(id, k), Some(b)) => {
                    // The last picture with this one over it; a jump in time starts it again. (One of two crossing shots has no past of its own.)
                    let past = self.trails.remove(id).filter(|(t, at)| !crossing && (t.width, t.height) == (b.width, b.height) && shot.source - at > -1e-6 && shot.source - at < 0.12);
                    let mixed = self.card.work(b.width, b.height, WORK)?;
                    match &past {
                        Some((t, at)) => {
                            d.kind = [0., 1., 4., if shot.source - at < 1e-6 { 0. } else { *k as f32 }];
                            let first = Draw { ops: [[0.; 4]; 24], ..d };
                            self.card.draw(Pass::Filter, Over::Replace, &mixed, &first, [Some(&b.srv), None, Some(&t.srv)])?;
                        }
                        None => self.card.draw(Pass::Filter, Over::Replace, &mixed, &Draw { ops: [[0.; 4]; 24], ..d }, [Some(&b.srv), None, None])?,
                    }
                    d.kind = [0., 1., 0., 0.];
                    self.card.draw(Pass::Filter, Over::Replace, to, &d, [Some(&mixed.srv), None, None])?;
                    if !crossing { self.trails.insert(*id, (mixed, shot.source)); }
                }
            }
            now = made;
        }
        if boxes_at == plan.len() && !blurs.is_empty() {
            // Read from a copy: a target cannot be read while it is drawn on.
            let copy = self.card.work(out.width, out.height, out.format)?;
            unsafe { self.card.gpu.context.CopyResource(&copy.texture, &out.texture); }
            self.boxes_on(out, &copy, &blurs, shot.source, zoom)?;
        }
        Ok(())
    }

    fn picture(&mut self, p: &Project, shot: Shot, to: &Target, zoom: Rect, d: Draw, got: &Got) -> Result<()> {
        self.card.clear(to, BLACK);
        let Some((n, _)) = p.file_of(shot.part) else { return Ok(()) };
        let file = &p.sources[n];
        let source = if file.still || p.is_picture() { self.pictures.at(&file.file, 0.).map(|s| Source::still(&s)) }
            else { got.of(Lane::Clip { file: n, part: shot.part }) };
        let (w, h) = (to.width as f64, to.height as f64);
        let (at, window) = p.placed(n);
        if let Some(s) = &source {
            if let Some(f) = p.frame.as_ref().filter(|f| f.kind == FrameKind::Blur) && at != Rect::FULL {
                // A soft, darker copy fills what the picture leaves.
                let back = p.crop.unwrap_or(Rect::FULL).within(cover(f.aspect, p.source_aspect(n), 0.5));
                let soft = self.soft(s, p.turn, back, (w, h), 0.03 * h)?;
                let whole = Source { picture: soft.srv.clone(), colour: None, size: (soft.width as f64, soft.height as f64), texture: (soft.width as f64, soft.height as f64), hdr: false, rotation: 0 };
                let mut d = Draw { a: [0.6, 0., 0., 0.], ..d };
                whole.aim(&mut d, Turn::default(), zoom, w, h);
                d.kind[1] = 1.;
                self.card.draw(Pass::Picture, Over::Replace, to, &d, whole.textures())?;
            }
            self.placed(s, p.turn, at, window, zoom, d, to)?;
        }
        if let Some(f) = p.frame.as_ref().filter(|f| f.kind == FrameKind::Camera) && let Some(c) = got.of(Lane::Camera) {
            let band = Rect::new(0., 0., 1., Frame9::CAMERA);
            self.placed(&c, Turn::default(), band, cover(f.aspect / Frame9::CAMERA, c.aspect(), 0.5), zoom, d, to)?;
        }
        Ok(())
    }
    /// A picture's window in a box of the frame, seen through the zoom.
    #[allow(clippy::too_many_arguments)]
    fn placed(&mut self, s: &Source, turn: Turn, at: Rect, window: Rect, zoom: Rect, mut d: Draw, to: &Target) -> Result<()> {
        let b = seen(at, zoom);
        s.aim(&mut d, turn, window, b.w * to.width as f64, b.h * to.height as f64);
        d.place = [[(2. * b.w) as f32, 0., (2. * b.x - 1.) as f32, 0.], [0., (-2. * b.h) as f32, (1. - 2. * b.y) as f32, 0.]];
        d.a = [1., 0., 0., 0.];
        self.card.draw(Pass::Picture, Over::Replace, to, &d, s.textures())
    }

    /// A blurred copy of a picture's window, as small as its softness allows; `shown`: the size it stands for, `sigma` in its pixels.
    fn soft(&mut self, s: &Source, turn: Turn, window: Rect, shown: (f64, f64), sigma: f64) -> Result<Arc<Target>> {
        let k = (sigma / 3.).max(1.);
        let (w, h) = ((shown.0 / k).ceil().clamp(1., 4096.) as u32, (shown.1 / k).ceil().clamp(1., 4096.) as u32);
        // Down in halves (a read covers four texels at most), then across, then down the columns.
        let (mut source, mut turn, mut window) = (Source { picture: s.picture.clone(), colour: s.colour.clone(), ..*s }, turn, window);
        let mut small;
        loop {
            let quarter = turn.quarter() != (source.rotation % 180 == 90);
            let (sw, sh) = if quarter { (source.size.1 * window.w, source.size.0 * window.h) } else { (source.size.0 * window.w, source.size.1 * window.h) };
            let (tw, th) = (w.max((sw / 4.) as u32), h.max((sh / 4.) as u32));
            small = self.card.work(tw, th, WORK)?;
            let mut d = Draw::default();
            source.aim(&mut d, turn, window, tw as f64, th as f64);
            d.kind[1] = d.kind[1].max(1.);
            self.card.draw(Pass::Small, Over::Replace, &small, &d, source.textures())?;
            if (tw, th) == (w, h) { break; }
            source = Source { picture: small.srv.clone(), colour: None, size: (tw as f64, th as f64), texture: (tw as f64, th as f64), hdr: false, rotation: 0 };
            (turn, window) = (Turn::default(), Rect::FULL);
        }
        let half = [0.5 / w as f32, 0.5 / h as f32];
        let bounds = [half[0], half[1], 1. - half[0], 1. - half[1]];
        for a in [[1. / w as f32, 0., 0., 0.], [0., 1. / h as f32, 0., 0.]] {
            let next = self.card.work(w, h, WORK)?;
            let d = Draw { a, bounds, kind: [0., 1., 0., (sigma / k) as f32], ..Draw::default() };
            self.card.draw(Pass::Soft, Over::Replace, &next, &d, [Some(&small.srv), None, None])?;
            small = next;
        }
        Ok(small)
    }

    fn boxes(&mut self, on: Arc<Target>, blurs: &[Arc<Item>], source: f64, zoom: Rect) -> Result<()> {
        let copy = self.card.work(on.width, on.height, on.format)?;
        unsafe { self.card.gpu.context.CopyResource(&copy.texture, &on.texture); }
        self.boxes_on(&on, &copy, blurs, source, zoom)
    }
    /// The blurred boxes: each reads only what is inside it.
    fn boxes_on(&mut self, on: &Target, from: &Target, blurs: &[Arc<Item>], source: f64, zoom: Rect) -> Result<()> {
        let (w, h) = (on.width as f64, on.height as f64);
        for item in blurs {
            let Some(b) = item.bounds() else { continue };
            let pose = item.pose_at(source);
            // Its corners on the frame, then through the zoom, in pixels.
            let m = Matrix::pose(&pose, item.middle(), w, h);
            let corner = |x: f64, y: f64| { let p = m.on(Point { x: x * w, y: y * h }); Point { x: (p.x - zoom.x * w) / zoom.w, y: (p.y - zoom.y * h) / zoom.h } };
            let (o, x, y, far) = (corner(b.x, b.y), corner(b.right(), b.y), corner(b.x, b.bottom()), corner(b.right(), b.bottom()));
            let xs = [o.x, x.x, y.x, far.x];
            let ys = [o.y, x.y, y.y, far.y];
            let least = |v: &[f64; 4]| v.iter().copied().fold(f64::INFINITY, f64::min);
            let most = |v: &[f64; 4]| v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let Some(area) = Rect::of(Point { x: least(&xs), y: least(&ys) }, Point { x: most(&xs), y: most(&ys) }).meet(Rect::new(0., 0., w, h)) else { continue };
            let whole = Source { picture: from.srv.clone(), colour: None, size: (w, h), texture: (w, h), hdr: false, rotation: 0 };
            let window = Rect::new(area.x / w, area.y / h, area.w / w, area.h / h);
            let soft = self.soft(&whole, Turn::default(), window, (area.w, area.h), 0.023 * h / zoom.w)?;
            let mut d = Draw { place: quad(o, x, y, w, h), a: [area.x as f32, area.y as f32, (1. / area.w) as f32, (1. / area.h) as f32], ..Draw::default() };
            d.size = [w as f32, h as f32, w as f32, h as f32];
            // It fades by its keys only as far as it still hides.
            if pose.opacity <= 0.01 { continue; }
            self.card.draw(Pass::Box, Over::Replace, on, &d, [None, None, Some(&soft.srv)])?;
        }
        Ok(())
    }

    // ------------------------------------------------------------ what lies over it

    fn layer(&mut self, item: &Arc<Item>, source: f64, out: &Target, got: &Got) -> Result<()> {
        let pose = item.pose_at(source);
        if pose.opacity <= 0.001 || pose.scale <= 0.001 { return Ok(()); }
        let (w, h) = (out.width as f64, out.height as f64);
        let mut cut = None;
        // The quad before its pose, in pixels, and what is on it.
        let (at, on) = match &item.what {
            What::Text(_) | What::Stroke(_) | What::Shape(_) => {
                let Some(d) = self.paint.drawn(item, (out.width, out.height), source)? else { return Ok(()) };
                let size = (d.target.width as f64, d.target.height as f64);
                (Rect::new(d.x, d.y, size.0 / d.scale, size.1 / d.scale), Source { picture: d.target.srv.clone(), colour: None, size, texture: size, hdr: false, rotation: 0 })
            }
            What::Image(i) => {
                let Some(s) = self.pictures.at(&i.file, source - item.start) else { return Ok(()) };
                let s = Source::still(&s);
                cut = Some((&i.cut, i.rect));
                (i.rect.fit(s.aspect(), w / h), s)
            }
            What::Video(v) => {
                let Some(s) = got.of(Lane::Over(item.id)) else { return Ok(()) };
                cut = Some((&v.cut, v.rect));
                (v.rect.fit(s.aspect(), w / h), s)
            }
            _ => return Ok(()),
        };
        let at = if cut.is_some() { Rect::new(at.x * w, at.y * h, at.w * w, at.h * h) } else { at };
        let m = Matrix::pose(&pose, item.middle(), w, h);
        let corner = |x: f64, y: f64| m.on(Point { x, y });
        let (o, x, y) = (corner(at.x, at.y), corner(at.right(), at.y), corner(at.x, at.bottom()));
        let (qw, qh) = (at.w * pose.scale, at.h * pose.scale);
        let mut d = Draw { place: quad(o, x, y, w, h), ..Draw::default() };
        on.aim(&mut d, Turn::default(), Rect::FULL, qw, qh);
        // Drawings are made at the frame's own pixels: unmoved, each texel is a pixel.
        if cut.is_none() && d.kind[1] == 0. && (pose.scale - 1.).abs() < 1e-6 { d.kind[1] = 1.; }
        (d.size[2], d.size[3], d.kind[3]) = (w as f32, h as f32, lim(pose.opacity, 0., 1.) as f32);
        d.a = [qw as f32, qh as f32, 0., 0.];
        if let Some((cut, b)) = cut {
            if pose.rotation.rem_euclid(90.) > 1e-3 { d.a[2] = 1.; }
            if cut.mask != Mask::None {
                let k = pose.scale;
                d.b = [(b.w * w * k) as f32, (b.h * h * k) as f32, ((at.x - b.x * w) * k) as f32, ((at.y - b.y * h) * k) as f32];
                d.c = [if cut.mask == Mask::Circle { 2. } else { 1. }, lim(cut.feather, 0., 1.) as f32, 0., 0.];
            }
            if let Some(key) = &cut.key {
                let ((u, v), (near, soft)) = (key.uv(), key.reach());
                d.d = [u as f32, v as f32, near as f32, soft as f32];
            }
        }
        let (pass, over) = match item.blend {
            Blend::Normal => (Pass::Layer, Over::Cover),
            Blend::Screen => (Pass::Layer, Over::Screen),
            Blend::Add => (Pass::Layer, Over::Add),
            Blend::Multiply => (Pass::LayerMultiply, Over::Multiply),
            Blend::Overlay => {
                let under = self.card.work(out.width, out.height, out.format)?;
                unsafe { self.card.gpu.context.CopyResource(&under.texture, &out.texture); }
                let mut t = on.textures();
                t[2] = Some(&under.srv);
                return self.card.draw(Pass::LayerOverlay, Over::Cover, out, &d, t);
            }
        };
        self.card.draw(pass, over, out, &d, on.textures())
    }
}

use rune_core::edit::Frame as Frame9;

/// A box of the frame as it lies on the screen when only `zoom` of the frame is shown.
fn seen(b: Rect, zoom: Rect) -> Rect { Rect::new((b.x - zoom.x) / zoom.w, (b.y - zoom.y) / zoom.h, b.w / zoom.w, b.h / zoom.h) }

/// A quad by three of its corners, in pixels of a target `w` by `h`.
fn quad(o: Point, x: Point, y: Point, w: f64, h: f64) -> [[f32; 4]; 2] {
    let (kx, ky) = (2. / w, -2. / h);
    [[((x.x - o.x) * kx) as f32, ((y.x - o.x) * kx) as f32, (o.x * kx - 1.) as f32, 0.], [((x.y - o.y) * ky) as f32, ((y.y - o.y) * ky) as f32, (o.y * ky + 1.) as f32, 0.]]
}

#[cfg(test)]
pub(crate) mod tests;
