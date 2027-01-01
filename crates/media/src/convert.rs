use std::mem::ManuallyDrop;
use std::sync::Arc;
use crate::Gpu;
use rune_core::info;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, FreeLibrary, RECT};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::core::{Interface, PCSTR, Result, s, w};

/// How a texture's numbers mean colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    /// Desktop SDR: sRGB, full range.
    Srgb,
    /// HDR desktop as FP16: linear, 1.0 is 80 nits.
    ScRgb,
    /// HDR desktop as R10G10B10A2: BT.2020 PQ, full range.
    Hdr10,
    /// SDR video: BT.709 limited range YCbCr.
    Video,
    /// HDR video: BT.2020 PQ limited range YCbCr.
    VideoHdr,
}
impl Colour {
    fn sdr(self) -> bool { matches!(self, Colour::Srgb | Colour::Video) }
    fn yuv(self) -> bool { matches!(self, Colour::Video | Colour::VideoHdr) }
    fn space(self) -> DXGI_COLOR_SPACE_TYPE {
        match self {
            Colour::Srgb => DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            Colour::ScRgb => DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709,
            Colour::Hdr10 => DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020,
            Colour::Video => DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709,
            Colour::VideoHdr => DXGI_COLOR_SPACE_YCBCR_STUDIO_G2084_LEFT_P2020,
        }
    }
}
/// A second picture over the first (the camera).
#[derive(Clone)]
pub struct Overlay {
    /// NV12 (`Colour::Video`), or BGRA with premultiplied alpha (`Colour::Srgb`), which may shape it.
    pub texture: ID3D11Texture2D,
    pub colour: Colour,
    /// Part of `texture`; None: all of it.
    pub from: Option<RECT>,
    /// Where on the output, in its pixels.
    pub to: RECT,
    /// 0.0 to 1.0.
    pub alpha: f32,
    pub mirror: bool,
}

/// Scales and converts on the card: with the video processor where it does the job exactly, else with a small shader.
pub struct Converter {
    gpu: Arc<Gpu>,
    input: (u32, u32, DXGI_FORMAT, Colour),
    output: (u32, u32, DXGI_FORMAT, Colour),
    dest: Option<RECT>,
    degrees: u32,
    white: f32,
    overlay: Option<Overlay>,
    video: Option<Video>,
    shader: Option<Shader>,
    /// Sources no view can be made of go through this.
    copy: Option<ID3D11Texture2D>,
    by_copy: bool,
}

/// Views of the last few textures: capture and decoders go round a handful. A view keeps its texture alive, so a pointer stays one texture's.
struct Views<V>(Vec<((usize, u32), V)>);
impl<V: Clone> Views<V> {
    const MOST: usize = 24;
    fn get(&mut self, t: &ID3D11Texture2D, slice: u32, make: impl FnOnce() -> Result<V>) -> Result<V> {
        let key = (t.as_raw() as usize, slice);
        if let Some(i) = self.0.iter().position(|v| v.0 == key) { return Ok(self.0[i].1.clone()); }
        let v = make()?;
        if self.0.len() >= Self::MOST { self.0.remove(0); }
        self.0.push((key, v.clone()));
        Ok(v)
    }
}

impl Converter {
    #[allow(clippy::too_many_arguments)]
    pub fn new(gpu: &Arc<Gpu>, in_w: u32, in_h: u32, in_format: DXGI_FORMAT, in_colour: Colour, out_w: u32, out_h: u32, out_format: DXGI_FORMAT, out_colour: Colour) -> Result<Converter> {
        if in_w == 0 || in_h == 0 || out_w == 0 || out_h == 0 || matches!(out_colour, Colour::ScRgb | Colour::Hdr10) || (out_colour.yuv() && (out_w % 2 != 0 || out_h % 2 != 0)) {
            return Err(E_INVALIDARG.into());
        }
        let mut c = Converter {
            gpu: gpu.clone(), input: (in_w, in_h, in_format, in_colour), output: (out_w, out_h, out_format, out_colour),
            dest: None, degrees: 0, white: 200.0, overlay: None, video: None, shader: None, copy: None, by_copy: false,
        };
        // Drivers differ in how they map HDR; the shader is the same everywhere.
        if in_colour.sdr() == out_colour.sdr() && (in_colour.sdr() || in_colour.yuv()) {
            let to_video = (in_format, in_colour, out_format, out_colour) == (DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb, DXGI_FORMAT_NV12, Colour::Video);
            if to_video && !*gpu.exact.get_or_init(|| exact(gpu)) { info!("the shader converts instead of the video processor"); }
            else { match Video::new(gpu, c.input, c.output) { Ok(v) => c.video = Some(v), Err(e) => info!("no video processor for format {} to {}: {e}", in_format.0, out_format.0) } }
        }
        if c.video.is_none() { c.shader()?; }
        Ok(c)
    }
    /// "video processor", or "shader".
    pub fn how(&self) -> &'static str { if self.video.is_some() { "video processor" } else { "shader" } }
    /// `src_rect`: the part to take (None: all).
    pub fn convert(&mut self, src: &ID3D11Texture2D, src_rect: Option<RECT>, dst: &ID3D11Texture2D) -> Result<()> { self.convert_slice(src, 0, src_rect, dst) }
    /// The same from one slice of a texture array (a decoder's).
    pub fn convert_slice(&mut self, src: &ID3D11Texture2D, slice: u32, src_rect: Option<RECT>, dst: &ID3D11Texture2D) -> Result<()> {
        let (w, h, _, colour) = self.input;
        let all = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
        let from = src_rect.map_or(all, |r| meet(r, all));
        let (ow, oh, _, _) = self.output;
        let full = RECT { left: 0, top: 0, right: ow as i32, bottom: oh as i32 };
        let mut to = self.dest.unwrap_or(full);
        if self.output.3.yuv() { to = RECT { left: to.left & !1, top: to.top & !1, right: (to.right + 1) & !1, bottom: (to.bottom + 1) & !1 }; }
        if empty(&from) || empty(&to) { return Err(E_INVALIDARG.into()); }

        let mut done = false;
        if let Some(v) = &mut self.video {
            let r = if self.by_copy { Err(E_INVALIDARG.into()) } else { v.draw(src, slice, from, dst, meet(to, full), self.degrees) };
            if let Err(e) = &r && !self.by_copy && self.gpu.check().is_ok() { info!("video processor: the source goes through a copy: {e}"); self.by_copy = true; }
            // A source it takes no view of (its flags): through a copy.
            let r = match r { Err(_) if self.gpu.check().is_ok() => copied(&self.gpu, &mut self.copy, src, slice).and_then(|c| v.draw(&c, 0, from, dst, meet(to, full), self.degrees)), r => r };
            match r {
                Ok(()) => done = true,
                Err(e) => { self.gpu.check()?; info!("video processor failed, the shader goes on: {e}"); self.video = None; }
            }
        }
        if !done {
            let clear = to.left > 0 || to.top > 0 || to.right < ow as i32 || to.bottom < oh as i32;
            let (degrees, white) = (self.degrees, self.white);
            self.draw(src, slice, colour, from, dst, to, Look { degrees, white, mirror: false, alpha: None, clear })?;
        }
        if let Some(o) = self.overlay.clone() && o.alpha > 0.0 && !empty(&o.to) {
            let mut d = D3D11_TEXTURE2D_DESC::default();
            unsafe { o.texture.GetDesc(&mut d); }
            let all = RECT { left: 0, top: 0, right: d.Width as i32, bottom: d.Height as i32 };
            let from = o.from.map_or(all, |r| meet(r, all));
            if !empty(&from) { self.draw(&o.texture, 0, o.colour, from, dst, o.to, Look { degrees: 0, white: self.white, mirror: o.mirror, alpha: Some(o.alpha.min(1.0)), clear: false })?; }
        }
        Ok(())
    }
    /// Drawn over every picture from now on; None: nothing.
    pub fn overlay(&mut self, overlay: Option<Overlay>) { self.overlay = overlay; }
    /// Where the picture goes on the output (None: all of it); the rest is black.
    pub fn dest(&mut self, rect: Option<RECT>) { self.dest = rect; }
    /// Clockwise, in degrees: 0, 90, 180, 270.
    pub fn rotate(&mut self, degrees: u32) { self.degrees = degrees % 360 / 90 * 90; }
    /// Brightness of SDR white on an HDR desktop, for HDR to SDR (Windows's slider; 200 by default).
    pub fn sdr_white(&mut self, nits: f32) { if nits.is_finite() { self.white = nits.clamp(80.0, 1000.0); } }

    fn shader(&mut self) -> Result<&mut Shader> {
        if self.shader.is_none() { self.shader = Some(Shader::new(&self.gpu)?); }
        self.shader.as_mut().ok_or_else(|| E_FAIL.into())
    }
    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, src: &ID3D11Texture2D, slice: u32, colour: Colour, from: RECT, dst: &ID3D11Texture2D, to: RECT, look: Look) -> Result<()> {
        let (format, out) = (self.output.2, self.output.3);
        let gpu = self.gpu.clone();
        let shader = self.shader()?;
        let targets = shader.targets(&gpu, dst, format)?;
        let (inputs, size) = match shader.inputs(&gpu, src, slice) {
            Ok(i) => i,
            Err(_) => {
                let c = copied(&gpu, &mut self.copy, src, slice)?;
                self.shader()?.inputs(&gpu, &c, 0)?
            }
        };
        self.shader()?.draw(&gpu, &inputs, size, colour, from, &targets, out, to, look)
    }
}

fn meet(a: RECT, b: RECT) -> RECT { RECT { left: a.left.max(b.left), top: a.top.max(b.top), right: a.right.min(b.right), bottom: a.bottom.min(b.bottom) } }
fn empty(r: &RECT) -> bool { r.right <= r.left || r.bottom <= r.top }

/// `src` in a texture of our own that any view can be made of.
fn copied(gpu: &Gpu, keep: &mut Option<ID3D11Texture2D>, src: &ID3D11Texture2D, slice: u32) -> Result<ID3D11Texture2D> {
    let (mut d, mut k) = (D3D11_TEXTURE2D_DESC::default(), D3D11_TEXTURE2D_DESC::default());
    unsafe {
        src.GetDesc(&mut d);
        if let Some(t) = keep.as_ref() { t.GetDesc(&mut k); }
        if (d.Width, d.Height, d.Format) != (k.Width, k.Height, k.Format) {
            // The video processor reads nothing that is a shader's only.
            let make = |bind: D3D11_BIND_FLAG| gpu.texture(d.Width, d.Height, d.Format, D3D11_USAGE_DEFAULT, bind.0 as u32, 0, None);
            *keep = Some(make(D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).or_else(|_| make(D3D11_BIND_SHADER_RESOURCE))?);
        }
        let to = keep.clone().ok_or(E_FAIL)?;
        // Slices are subresources: one mip each.
        gpu.context.CopySubresourceRegion(&to, 0, 0, 0, 0, src, slice * d.MipLevels.max(1), None);
        Ok(to)
    }
}

/// The card's video processor.
struct Video {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    list: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    inputs: Views<ID3D11VideoProcessorInputView>,
    outputs: Views<ID3D11VideoProcessorOutputView>,
    set: Option<(RECT, RECT, u32)>,
}
impl Video {
    fn new(gpu: &Gpu, input: (u32, u32, DXGI_FORMAT, Colour), output: (u32, u32, DXGI_FORMAT, Colour)) -> Result<Video> {
        unsafe {
            let device: ID3D11VideoDevice = gpu.device.cast()?;
            let context: ID3D11VideoContext = gpu.context.cast()?;
            let rate = DXGI_RATIONAL { Numerator: 60, Denominator: 1 };
            let content = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
                InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, InputFrameRate: rate, InputWidth: input.0, InputHeight: input.1,
                OutputFrameRate: rate, OutputWidth: output.0, OutputHeight: output.1, Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
            };
            let list = device.CreateVideoProcessorEnumerator(&content)?;
            let takes = |f, flag: D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT| list.CheckVideoProcessorFormat(f).is_ok_and(|v| v & flag.0 as u32 != 0);
            if !takes(input.2, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT) || !takes(output.2, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT) { return Err(E_INVALIDARG.into()); }
            if let Ok(l) = list.cast::<ID3D11VideoProcessorEnumerator1>() && !l.CheckVideoProcessorFormatConversion(input.2, input.3.space(), output.2, output.3.space())?.as_bool() {
                return Err(E_INVALIDARG.into());
            }
            let p = device.CreateVideoProcessor(&list, 0)?;
            context.VideoProcessorSetStreamFrameFormat(&p, 0, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE);
            // The driver's own "improvements" (sharpening, contrast) stay out of recordings.
            context.VideoProcessorSetStreamAutoProcessingMode(&p, 0, false);
            match context.cast::<ID3D11VideoContext1>() {
                Ok(c) => {
                    c.VideoProcessorSetStreamColorSpace1(&p, 0, input.3.space());
                    c.VideoProcessorSetOutputColorSpace1(&p, output.3.space());
                }
                // Before Windows 10's: one bit field each: RGB range (1: limited), matrix (1: BT.709), nominal range (1: 16-235, 2: 0-255).
                Err(_) if input.3.sdr() && output.3.sdr() => {
                    let old = |c: Colour| D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: if c.yuv() { 1 << 2 | 1 << 4 } else { 1 << 2 | 2 << 4 } };
                    context.VideoProcessorSetStreamColorSpace(&p, 0, &old(input.3));
                    context.VideoProcessorSetOutputColorSpace(&p, &old(output.3));
                }
                Err(e) => return Err(e),
            }
            let black = D3D11_VIDEO_COLOR { Anonymous: D3D11_VIDEO_COLOR_0 { RGBA: D3D11_VIDEO_COLOR_RGBA { R: 0.0, G: 0.0, B: 0.0, A: 1.0 } } };
            context.VideoProcessorSetOutputBackgroundColor(&p, false, &black);
            Ok(Video { device, context, list, processor: p, inputs: Views(vec![]), outputs: Views(vec![]), set: None })
        }
    }
    fn draw(&mut self, src: &ID3D11Texture2D, slice: u32, from: RECT, dst: &ID3D11Texture2D, to: RECT, degrees: u32) -> Result<()> {
        unsafe {
            let (device, list) = (&self.device, &self.list);
            let input = self.inputs.get(src, slice, || {
                let d = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC { FourCC: 0, ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D, Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPIV { MipSlice: 0, ArraySlice: slice } } };
                let mut v = None;
                device.CreateVideoProcessorInputView(src, list, &d, Some(&mut v))?;
                v.ok_or_else(|| E_FAIL.into())
            })?;
            let output = self.outputs.get(dst, 0, || {
                let d = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC { ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D, Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 } } };
                let mut v = None;
                device.CreateVideoProcessorOutputView(dst, list, &d, Some(&mut v))?;
                v.ok_or_else(|| E_FAIL.into())
            })?;
            if self.set != Some((from, to, degrees)) {
                self.context.VideoProcessorSetStreamSourceRect(&self.processor, 0, true, Some(&from));
                self.context.VideoProcessorSetStreamDestRect(&self.processor, 0, true, Some(&to));
                self.context.VideoProcessorSetStreamRotation(&self.processor, 0, degrees != 0, D3D11_VIDEO_PROCESSOR_ROTATION((degrees / 90) as i32));
                self.set = Some((from, to, degrees));
            }
            let mut stream = [D3D11_VIDEO_PROCESSOR_STREAM { Enable: true.into(), pInputSurface: ManuallyDrop::new(Some(input)), ..Default::default() }];
            let r = self.context.VideoProcessorBlt(&self.processor, &output, 0, &stream);
            ManuallyDrop::drop(&mut stream[0].pInputSurface);
            r
        }
    }
}

/// Whether the video processor turns full range RGB into limited range BT.709 as the formula says: some drivers mix up the
/// ranges or take another matrix. A small picture, once per device.
fn exact(gpu: &Gpu) -> bool {
    match video_colours(gpu) {
        Ok(off) => { info!("video processor: colours off by {off} of 255 at most"); off <= 3 }
        Err(e) => { info!("video processor: not usable: {e}"); false }
    }
}
/// How far the video processor's colours are from the formula at worst, over eight bars.
pub(crate) fn video_colours(gpu: &Gpu) -> Result<u8> {
    const W: usize = 512;
    const H: usize = 128;
    const BAR: usize = W / 8;
    let colours = [[255u8, 255, 255, 255], [0, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255], [0, 0, 0, 255], [128, 128, 128, 255], [30, 200, 90, 255], [220, 40, 170, 255]];
    let row: Vec<u8> = (0..W).flat_map(|x| colours[x / BAR]).collect();
    let pixels = row.repeat(H);
    let (w, h) = (W as u32, H as u32);
    let bind = |b: D3D11_BIND_FLAG| b.0 as u32;
    let src = gpu.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, bind(D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE), 0, Some((&pixels, w * 4)))?;
    let dst = gpu.texture(w, h, DXGI_FORMAT_NV12, D3D11_USAGE_DEFAULT, bind(D3D11_BIND_RENDER_TARGET), 0, None)?;
    let read = gpu.texture(w, h, DXGI_FORMAT_NV12, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None)?;
    let all = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
    Video::new(gpu, (w, h, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb), (w, h, DXGI_FORMAT_NV12, Colour::Video))?.draw(&src, 0, all, &dst, all, 0)?;
    let mut right = vec![0; W * H * 3 / 2];
    bgra_to_nv12(&pixels, W * 4, W, H, &mut right);
    let mut m = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        gpu.context.CopyResource(&read, &dst);
        gpu.context.Map(&read, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
        let pitch = m.RowPitch as usize;
        let got = std::slice::from_raw_parts(m.pData as *const u8, pitch * (H * 3 / 2));
        // The bars' middles: no filter reaches there.
        let mut off = 0;
        for bar in 0..8 {
            let (x, y) = (bar * BAR + BAR / 2, H / 2);
            for (row, at) in [(y, x), (H + y / 2, x), (H + y / 2, x + 1)] { off = off.max(got[row * pitch + at].abs_diff(right[row * W + at])); }
        }
        gpu.context.Unmap(&read, 0);
        Ok(off)
    }
}

/// SDR to NV12 with the shader, whatever the video processor can do.
pub(crate) fn by_shader(gpu: &Arc<Gpu>, src: &ID3D11Texture2D, (w, h): (u32, u32), dst: &ID3D11Texture2D) -> Result<()> {
    let mut c = Converter::new(gpu, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb, w, h, DXGI_FORMAT_NV12, Colour::Video)?;
    c.video = None;
    c.convert(src, None, dst)
}

struct Look { degrees: u32, white: f32, mirror: bool, alpha: Option<f32>, clear: bool }
/// A target's planes: one for RGB, luma and chroma for video.
type Planes = [Option<ID3D11RenderTargetView>; 2];
type Inputs = [Option<ID3D11ShaderResourceView>; 2];
/// What a compiled pixel shader is for: in, out, plane, taps, over.
type Kind = (Colour, Colour, u8, u8, bool);

#[repr(C)]
#[derive(Default)]
struct Constants { part: [f32; 4], turn: [f32; 4], edge: [f32; 4], more: [f32; 4], over: [f32; 4] }

struct Shader {
    vertex: ID3D11VertexShader,
    pixel: Vec<(Kind, ID3D11PixelShader)>,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
    blend: ID3D11BlendState,
    sources: Views<(Inputs, (u32, u32))>,
    targets: Views<Planes>,
}
impl Shader {
    fn new(gpu: &Gpu) -> Result<Shader> {
        unsafe {
            let code = compile(None)?;
            let mut vertex = None;
            gpu.device.CreateVertexShader(&code, None, Some(&mut vertex))?;
            let mut sampler = None;
            let d = D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxAnisotropy: 1, ComparisonFunc: D3D11_COMPARISON_NEVER, ..Default::default() };
            gpu.device.CreateSamplerState(&d, Some(&mut sampler))?;
            let mut constants = None;
            let d = D3D11_BUFFER_DESC { ByteWidth: size_of::<Constants>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() };
            gpu.device.CreateBuffer(&d, None, Some(&mut constants))?;
            let mut blend = None;
            let mut d = D3D11_BLEND_DESC::default();
            d.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
                BlendEnable: true.into(), SrcBlend: D3D11_BLEND_ONE, DestBlend: D3D11_BLEND_INV_SRC_ALPHA, BlendOp: D3D11_BLEND_OP_ADD,
                SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
            };
            gpu.device.CreateBlendState(&d, Some(&mut blend))?;
            Ok(Shader { vertex: vertex.ok_or(E_FAIL)?, pixel: vec![], sampler: sampler.ok_or(E_FAIL)?, constants: constants.ok_or(E_FAIL)?, blend: blend.ok_or(E_FAIL)?, sources: Views(vec![]), targets: Views(vec![]) })
        }
    }
    fn pixel(&mut self, gpu: &Gpu, kind: Kind) -> Result<ID3D11PixelShader> {
        if let Some(p) = self.pixel.iter().find(|p| p.0 == kind) { return Ok(p.1.clone()); }
        let code = compile(Some(kind))?;
        let mut p = None;
        unsafe { gpu.device.CreatePixelShader(&code, None, Some(&mut p))?; }
        let p = p.ok_or(E_FAIL)?;
        self.pixel.push((kind, p.clone()));
        Ok(p)
    }
    fn targets(&mut self, gpu: &Gpu, dst: &ID3D11Texture2D, format: DXGI_FORMAT) -> Result<Planes> {
        self.targets.get(dst, 0, || {
            let view = |f| {
                let d = D3D11_RENDER_TARGET_VIEW_DESC { Format: f, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 } } };
                let mut v = None;
                unsafe { gpu.device.CreateRenderTargetView(dst, Some(&d), Some(&mut v))?; }
                Ok::<_, windows::core::Error>(v)
            };
            let (first, second) = planes(format);
            Ok([view(first)?, match second { Some(f) => view(f)?, None => None }])
        })
    }
    /// Every source is seen as a texture array of one, so a decoder's slice needs no other shader.
    fn inputs(&mut self, gpu: &Gpu, src: &ID3D11Texture2D, slice: u32) -> Result<(Inputs, (u32, u32))> {
        self.sources.get(src, slice, || {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { src.GetDesc(&mut desc); }
            let view = |f| {
                let d = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: f, ViewDimension: D3D_SRV_DIMENSION_TEXTURE2DARRAY, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2DArray: D3D11_TEX2D_ARRAY_SRV { MostDetailedMip: 0, MipLevels: 1, FirstArraySlice: slice, ArraySize: 1 } } };
                let mut v = None;
                unsafe { gpu.device.CreateShaderResourceView(src, Some(&d), Some(&mut v))?; }
                Ok::<_, windows::core::Error>(v)
            };
            let (first, second) = planes(desc.Format);
            Ok(([view(first)?, match second { Some(f) => view(f)?, None => None }], (desc.Width, desc.Height)))
        })
    }
    #[allow(clippy::too_many_arguments)]
    fn draw(&mut self, gpu: &Gpu, inputs: &Inputs, size: (u32, u32), colour: Colour, from: RECT, targets: &Planes, out: Colour, to: RECT, look: Look) -> Result<()> {
        let (tw, th) = (size.0 as f32, size.1 as f32);
        let (fw, fh) = ((from.right - from.left) as f32, (from.bottom - from.top) as f32);
        let (dw, dh) = ((to.right - to.left) as f32, (to.bottom - to.top) as f32);
        let sideways = look.degrees % 180 != 0;
        let shrink = if sideways { (fh / dw).max(fw / dh) } else { (fw / dw).max(fh / dh) };
        let taps = if shrink > 1.05 { 4 } else { 1 };
        // From a place on the output back to the source: the turn undone.
        let mut turn: [f32; 4] = match look.degrees { 90 => [0.0, 1.0, -1.0, 0.0], 180 => [-1.0, 0.0, 0.0, -1.0], 270 => [0.0, -1.0, 1.0, 0.0], _ => [1.0, 0.0, 0.0, 1.0] };
        if look.mirror { turn[0] = -turn[0]; turn[2] = -turn[2]; }
        let mut c = Constants {
            part: [from.left as f32 / tw, from.top as f32 / th, fw / tw, fh / th],
            turn,
            edge: [(from.left as f32 + 0.5) / tw, (from.top as f32 + 0.5) / th, (from.right as f32 - 0.5) / tw, (from.bottom as f32 - 0.5) / th],
            more: [0.0, 0.0, 0.5 / tw, look.white],
            over: [look.alpha.unwrap_or(1.0), 0.0, 0.0, 0.0],
        };
        let shaders = [self.pixel(gpu, (colour, out, 0, taps, look.alpha.is_some()))?, self.pixel(gpu, (colour, out, targets[1].is_some() as u8, taps, look.alpha.is_some()))?];
        let ctx = &gpu.context;
        let whole: ID3D11Multithread = ctx.cast()?;
        unsafe {
            // Others draw with this context too: all of it in one go.
            whole.Enter();
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&self.vertex, None);
            ctx.RSSetState(None);
            ctx.OMSetDepthStencilState(None, 0);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            match look.alpha { Some(_) => ctx.OMSetBlendState(&self.blend, None, u32::MAX), None => ctx.OMSetBlendState(None, None, u32::MAX) }
            for (plane, target) in targets.iter().enumerate() {
                let Some(target) = target else { continue };
                let part = if plane == 1 { 2.0 } else { 1.0 };
                if look.clear {
                    let black = match (out, plane) { (Colour::Video, 0) => [16.0 / 255.0, 0.0, 0.0, 1.0], (Colour::Video, _) => [128.0 / 255.0, 128.0 / 255.0, 0.0, 1.0],
                        (Colour::VideoHdr, 0) => [4096.0 / 65535.0, 0.0, 0.0, 1.0], (Colour::VideoHdr, _) => [32768.0 / 65535.0, 32768.0 / 65535.0, 0.0, 1.0], _ => [0.0, 0.0, 0.0, 1.0] };
                    ctx.ClearRenderTargetView(target, &black);
                }
                (c.more[0], c.more[1]) = (part / dw, part / dh);
                ctx.UpdateSubresource(&self.constants, 0, None, &c as *const Constants as *const _, 0, 0);
                // Both unbound first, or a source that was a target a moment ago reads as black.
                ctx.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
                ctx.PSSetShaderResources(0, Some(inputs));
                ctx.PSSetShader(&shaders[plane], None);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: to.left as f32 / part, TopLeftY: to.top as f32 / part, Width: dw / part, Height: dh / part, MinDepth: 0.0, MaxDepth: 1.0 }]));
                ctx.Draw(3, 0);
            }
            ctx.OMSetRenderTargets(Some(&[None]), None);
            ctx.PSSetShaderResources(0, Some(&[None, None]));
            whole.Leave();
        }
        Ok(())
    }
}
/// The formats a texture's planes are seen as.
fn planes(format: DXGI_FORMAT) -> (DXGI_FORMAT, Option<DXGI_FORMAT>) {
    match format {
        DXGI_FORMAT_NV12 => (DXGI_FORMAT_R8_UNORM, Some(DXGI_FORMAT_R8G8_UNORM)),
        DXGI_FORMAT_P010 => (DXGI_FORMAT_R16_UNORM, Some(DXGI_FORMAT_R16G16_UNORM)),
        DXGI_FORMAT_B8G8R8A8_TYPELESS | DXGI_FORMAT_B8G8R8A8_UNORM_SRGB => (DXGI_FORMAT_B8G8R8A8_UNORM, None),
        f => (f, None),
    }
}
fn bytes(b: &ID3DBlob) -> &[u8] { unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()) } }

/// The vertex shader, or the pixel shader of a kind. The compiler is loaded for this only.
fn compile(kind: Option<Kind>) -> Result<Vec<u8>> {
    type D3DCompile = unsafe extern "system" fn(*const u8, usize, PCSTR, *const D3D_SHADER_MACRO, *const u8, PCSTR, PCSTR, u32, u32, *mut Option<ID3DBlob>, *mut Option<ID3DBlob>) -> windows::core::HRESULT;
    const SOURCE: &str = include_str!("convert.hlsl");
    const NUMBERS: [PCSTR; 5] = [s!("0"), s!("1"), s!("2"), s!("3"), s!("4")];
    let (input, output, plane, taps, over) = kind.unwrap_or((Colour::Srgb, Colour::Srgb, 0, 1, false));
    let macros = [(s!("IN"), input as usize), (s!("OUT"), output as usize), (s!("PLANE"), plane as usize), (s!("TAPS"), taps as usize), (s!("OVER"), over as usize)]
        .map(|(n, v)| D3D_SHADER_MACRO { Name: n, Definition: NUMBERS[v] });
    let mut list = macros.to_vec();
    list.push(D3D_SHADER_MACRO::default());
    unsafe {
        let library = LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let (mut code, mut said) = (None, None);
        let r = match GetProcAddress(library, s!("D3DCompile")) {
            Some(f) => {
                let f: D3DCompile = std::mem::transmute(f);
                let (entry, target) = if kind.is_some() { (s!("ps"), s!("ps_4_0")) } else { (s!("vs"), s!("vs_4_0")) };
                const OPTIMISE: u32 = 1 << 15;
                f(SOURCE.as_ptr(), SOURCE.len(), PCSTR::null(), list.as_ptr(), std::ptr::null(), entry, target, OPTIMISE, 0, &mut code, &mut said).ok()
            }
            None => Err(E_FAIL.into()),
        };
        if let (Err(_), Some(said)) = (&r, &said) { rune_core::warn!("shader {kind:?}: {}", String::from_utf8_lossy(bytes(said))); }
        drop(said);
        // The blob is the library's: a copy, before that goes.
        let own = r.and_then(|_| code.as_ref().map(|c| bytes(c).to_vec()).ok_or_else(|| E_FAIL.into()));
        drop(code);
        let _ = FreeLibrary(library);
        own
    }
}

/// BT.709 limited range on the CPU, for the software encoder where the card has no video formats.
pub(crate) fn bgra_to_nv12(from: &[u8], pitch: usize, w: usize, h: usize, to: &mut [u8]) {
    let (luma, chroma) = to.split_at_mut(w * h);
    for (row, out) in from.chunks(pitch).zip(luma.chunks_exact_mut(w)) {
        for (p, y) in row.chunks_exact(4).zip(out) { *y = ((11966 * p[2] as i32 + 40254 * p[1] as i32 + 4064 * p[0] as i32 + (16 << 16) + 32768) >> 16) as u8; }
    }
    for (rows, out) in from.chunks(pitch * 2).zip(chroma.chunks_exact_mut(w)) {
        let (a, b) = rows.split_at(pitch.min(rows.len()));
        for (x, c) in out.chunks_exact_mut(2).enumerate() {
            // Two rows of the left column, as chroma sits there.
            let at = x * 8;
            let sum = |i: usize| a[at + i] as i32 + b.get(at + i).copied().unwrap_or(a[at + i]) as i32;
            let (blue, green, red) = (sum(0), sum(1), sum(2));
            c[0] = ((-6596 * red - 22189 * green + 28784 * blue + (256 << 16) + 65536) >> 17).clamp(0, 255) as u8;
            c[1] = ((28784 * red - 26145 * green - 2639 * blue + (256 << 16) + 65536) >> 17).clamp(0, 255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target(gpu: &Gpu, w: u32, h: u32, f: DXGI_FORMAT) -> (ID3D11Texture2D, Option<ID3D11RenderTargetView>) {
        let t = gpu.texture(w, h, f, D3D11_USAGE_DEFAULT, (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, 0, None).unwrap();
        let mut v = None;
        unsafe { gpu.device.CreateRenderTargetView(&t, None, Some(&mut v)).unwrap(); }
        (t, v)
    }
    fn read(gpu: &Gpu, t: &ID3D11Texture2D, w: u32, h: u32, f: DXGI_FORMAT, size: usize) -> Vec<u8> {
        let s = gpu.texture(w, h, f, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, None).unwrap();
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            gpu.context.CopyResource(&s, t);
            gpu.context.Map(&s, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let all = std::slice::from_raw_parts(m.pData as *const u8, m.RowPitch as usize * h as usize);
            let out = all.chunks(m.RowPitch as usize).flat_map(|r| r[..w as usize * size].to_vec()).collect();
            gpu.context.Unmap(&s, 0);
            out
        }
    }
    fn gpu() -> Arc<Gpu> { rune_win::com(true); crate::startup().unwrap(); Gpu::new(None).unwrap() }
    fn bars(w: usize, h: usize) -> Vec<u8> {
        let colours = [[255u8, 255, 255, 255], [0, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255], [0, 0, 0, 255], [128, 128, 128, 255], [30, 200, 90, 255], [220, 40, 170, 255]];
        (0..h).flat_map(|_| (0..w).flat_map(move |x| colours[x * 8 / w])).collect()
    }
    fn look() -> Look { Look { degrees: 0, white: 200.0, mirror: false, alpha: None, clear: false } }

    #[test]
    fn shader_matches_the_cpu_maths() {
        let g = gpu();
        let (w, h) = (64u32, 16u32);
        let src = bars(64, 16);
        let t = g.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some((&src, w * 4))).unwrap();
        let mut s = Shader::new(&g).unwrap();
        let (yt, y) = target(&g, w, h, DXGI_FORMAT_R8_UNORM);
        let (ct, c) = target(&g, w / 2, h / 2, DXGI_FORMAT_R8G8_UNORM);
        let (i, size) = s.inputs(&g, &t, 0).unwrap();
        let all = RECT { left: 0, top: 0, right: 64, bottom: 16 };
        s.draw(&g, &i, size, Colour::Srgb, all, &[y, c], Colour::Video, all, look()).unwrap();
        let mut cpu = vec![0; 64 * 16 * 3 / 2];
        bgra_to_nv12(&src, 256, 64, 16, &mut cpu);
        let luma = read(&g, &yt, w, h, DXGI_FORMAT_R8_UNORM, 1);
        let chroma = read(&g, &ct, w / 2, h / 2, DXGI_FORMAT_R8G8_UNORM, 2);
        for (a, b) in luma.iter().zip(&cpu) { assert!(a.abs_diff(*b) <= 1, "luma {a} {b}"); }
        // Not at the bars' edges, where the shader's filter is the softer one.
        for (i, (a, b)) in chroma.iter().zip(&cpu[64 * 16..]).enumerate() { if i / 2 % 4 != 0 { assert!(a.abs_diff(*b) <= 1, "chroma {i} {a} {b}"); } }
        assert_eq!((luma[0], luma[36]), (235, 16));
    }
    #[test]
    fn two_screens_on_one_device_keep_apart() {
        rune_win::com(true);
        crate::startup().unwrap();
        let g = Gpu::shared(None).unwrap();
        let all: Vec<_> = (0..2u32).map(|n| { let g = g.clone(); std::thread::spawn(move || {
            rune_win::com(true);
            let (w, h) = (64 + n * 64, 32 + n * 32);
            let src: Vec<u8> = (0..w * h).flat_map(|_| if n == 0 { [200, 90, 30, 255] } else { [20, 60, 240, 255] }).collect();
            let t = g.texture(w, h, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some((&src, w * 4))).unwrap();
            let (out, view) = target(&g, w, h, DXGI_FORMAT_B8G8R8A8_UNORM);
            let mut s = Shader::new(&g).unwrap();
            let (i, size) = s.inputs(&g, &t, 0).unwrap();
            let all = RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 };
            for _ in 0..300 { s.draw(&g, &i, size, Colour::Srgb, all, &[view.clone(), None], Colour::Srgb, all, look()).unwrap(); }
            assert!(read(&g, &out, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, 4).chunks(4).zip(src.chunks(4)).all(|(a, b)| a.iter().zip(b).all(|(a, b)| a.abs_diff(*b) <= 1)));
        }) }).collect();
        for t in all { t.join().unwrap(); }
    }
    #[test]
    fn turns_mirrors_and_blends() {
        let g = gpu();
        let mut src = vec![0u8; 16 * 16 * 4];
        for y in 0..16 { for x in 0..16 { let p = &mut src[(y * 16 + x) * 4..][..4]; p.copy_from_slice(if y < 8 { if x < 8 { &[0, 0, 255, 255] } else { &[0, 255, 0, 255] } } else if x < 8 { &[255, 0, 0, 255] } else { &[255, 255, 255, 255] }); } }
        let t = g.texture(16, 16, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some((&src, 64))).unwrap();
        let mut s = Shader::new(&g).unwrap();
        let (out, v) = target(&g, 16, 16, DXGI_FORMAT_B8G8R8A8_UNORM);
        let all = RECT { left: 0, top: 0, right: 16, bottom: 16 };
        let (i, size) = s.inputs(&g, &t, 0).unwrap();
        let at = |p: &[u8], x: usize, y: usize| [p[(y * 16 + x) * 4], p[(y * 16 + x) * 4 + 1], p[(y * 16 + x) * 4 + 2]];
        let planes = [v, None];
        s.draw(&g, &i, size, Colour::Srgb, all, &planes, Colour::Srgb, all, Look { degrees: 90, ..look() }).unwrap();
        let p = read(&g, &out, 16, 16, DXGI_FORMAT_B8G8R8A8_UNORM, 4);
        // Clockwise: the red top left corner is at the top right.
        assert_eq!((at(&p, 12, 3), at(&p, 3, 3), at(&p, 12, 12)), ([0, 0, 255], [255, 0, 0], [0, 255, 0]));
        s.draw(&g, &i, size, Colour::Srgb, all, &planes, Colour::Srgb, all, Look { degrees: 270, ..look() }).unwrap();
        let p = read(&g, &out, 16, 16, DXGI_FORMAT_B8G8R8A8_UNORM, 4);
        assert_eq!((at(&p, 3, 12), at(&p, 3, 3)), ([0, 0, 255], [0, 255, 0]));
        s.draw(&g, &i, size, Colour::Srgb, all, &planes, Colour::Srgb, all, look()).unwrap();
        // Half of the mirrored picture's green over the lower right white.
        let corner = RECT { left: 8, top: 8, right: 16, bottom: 16 };
        s.draw(&g, &i, size, Colour::Srgb, RECT { left: 8, top: 0, right: 16, bottom: 8 }, &planes, Colour::Srgb, corner, Look { mirror: true, alpha: Some(0.5), ..look() }).unwrap();
        let p = read(&g, &out, 16, 16, DXGI_FORMAT_B8G8R8A8_UNORM, 4);
        let c = at(&p, 12, 12);
        assert!(c[1] == 255 && c[0].abs_diff(128) < 2 && c[2].abs_diff(128) < 2, "{c:?}");
        assert_eq!(at(&p, 3, 12), [255, 0, 0]);
    }
    #[test]
    fn hdr_maps_to_known_values() {
        let g = gpu();
        // scRGB: 80 nits, 200 nits (white), 1000 nits, black.
        let half = |v: f32| { let b = v.to_bits(); if v == 0.0 { 0u16 } else { ((((b >> 23) as i32 - 127 + 15) as u32) << 10 | (b >> 13 & 1023)) as u16 } };
        let src: Vec<u8> = [1.0f32, 2.5, 12.5, 0.0].iter().flat_map(|&v| [half(v), half(v), half(v), half(1.0)]).flat_map(u16::to_le_bytes).collect();
        let t = g.texture(4, 1, DXGI_FORMAT_R16G16B16A16_FLOAT, D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE.0 as u32, 0, Some((&src, 32))).unwrap();
        let mut s = Shader::new(&g).unwrap();
        let all = RECT { left: 0, top: 0, right: 4, bottom: 1 };
        let (i, size) = s.inputs(&g, &t, 0).unwrap();
        let (yt, y) = target(&g, 4, 1, DXGI_FORMAT_R16_UNORM);
        s.draw(&g, &i, size, Colour::ScRgb, all, &[y, None], Colour::VideoHdr, all, look()).unwrap();
        let p = read(&g, &yt, 4, 1, DXGI_FORMAT_R16_UNORM, 2);
        let code: Vec<i32> = p.chunks(2).map(|c| (u16::from_le_bytes([c[0], c[1]]) / 64) as i32).collect();
        // PQ of 80, 200 and 1000 nits is 0.4856, 0.5791 and 0.7518.
        for (got, want) in code.iter().zip([489, 571, 723, 64]) { assert!((got - want).abs() <= 2, "{code:?}"); }
        let (bt, b) = target(&g, 4, 1, DXGI_FORMAT_B8G8R8A8_UNORM);
        s.draw(&g, &i, size, Colour::ScRgb, all, &[b, None], Colour::Srgb, all, look()).unwrap();
        let p = read(&g, &bt, 4, 1, DXGI_FORMAT_B8G8R8A8_UNORM, 4);
        // 80 of 200 nits is untouched (0.4 linear), white and highlights stay apart below full.
        assert!(p[0].abs_diff(170) <= 1 && (240..247).contains(&p[4]) && p[8] > p[4] + 5 && p[12] == 0, "{p:?}");
    }
    #[test]
    fn whole_converter_to_bgra() {
        let g = gpu();
        let src = bars(64, 16);
        let t = g.texture(64, 16, DXGI_FORMAT_B8G8R8A8_UNORM, D3D11_USAGE_DEFAULT, 0, 0, Some((&src, 256)));
        // Without a shader flag the copy is what is drawn from.
        let Ok(t) = t else { return };
        let mut c = Converter::new(&g, 64, 16, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb, 32, 32, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb).unwrap();
        c.dest(Some(RECT { left: 0, top: 12, right: 32, bottom: 20 }));
        let pool = crate::TexturePool::new(&g, 32, 32, DXGI_FORMAT_B8G8R8A8_UNORM, 1);
        let dst = pool.get().unwrap().unwrap();
        assert!(pool.get().unwrap().is_none());
        c.convert(&t, None, &dst).unwrap();
        let p = read(&g, &dst, 32, 32, DXGI_FORMAT_B8G8R8A8_UNORM, 4);
        assert_eq!((&p[..4], &p[(16 * 32 + 1) * 4..][..4], &p[(16 * 32 + 6) * 4..][..4]), (&[0, 0, 0, 255][..], &[255, 255, 255, 255][..], &[0, 0, 255, 255][..]));
        drop(dst);
        assert!(pool.get().unwrap().is_some());
    }
}
