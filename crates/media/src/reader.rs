use std::path::Path;
use std::sync::Arc;
use crate::mft::{self, Free};
use crate::source::{self, Layout, Pictures};
use crate::{Colour, Converter, Gpu, PoolTexture, TexturePool};
use rune_core::info;
use rune_core::packet::Ticks;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::{Interface, Result};

#[derive(Clone, Debug, PartialEq)]
pub struct VideoInfo {
    /// As shown, before `rotation`. A decoder's texture may be larger: the picture is its top left part.
    pub width: u32,
    pub height: u32,
    /// Clockwise turn for showing it (phones): 0, 90, 180, 270. Already done in `bgra` pictures.
    pub rotation: u32,
    pub fps: (u32, u32),
    pub duration: Ticks,
    pub hdr: bool,
    /// What `next` gives: NV12, P010 or BGRA.
    pub format: DXGI_FORMAT,
}
#[derive(Clone, Debug, Default)]
pub struct ReadOptions {
    /// Pictures as SDR BGRA (tone mapped, turned upright) instead of the decoder's NV12/P010.
    pub bgra: bool,
    /// HDR pictures as `bgra`, others as the decoder has them.
    pub tone: bool,
    /// With `bgra`: scaled down to fit.
    pub fit: Option<(u32, u32)>,
}
/// One decoded picture; the decoder's own memory, so keep only a few at a time.
#[derive(Clone)]
pub struct Frame {
    pub texture: ID3D11Texture2D,
    /// The slice of `texture` the picture is in (for `Converter::convert_slice`).
    pub subresource: u32,
    pub pts: Ticks,
    pub duration: Ticks,
    _kept: Kept,
}
#[derive(Clone)]
enum Kept { Decoder(#[allow(dead_code)] Free<IMFSample>), Pool(#[allow(dead_code)] PoolTexture) }

/// A file's pictures, decoded on the card (on the CPU when it cannot).
pub struct VideoReader {
    gpu: Arc<Gpu>,
    pictures: Pictures,
    info: VideoInfo,
    options: ReadOptions,
    /// For pictures decoded in system memory.
    upload: Option<(Layout, u32, u32, TexturePool)>,
    bgra: Option<Bgra>,
}
struct Bgra { from: (DXGI_FORMAT, u32, u32), size: (u32, u32), converter: Converter, pool: TexturePool }
pub(crate) const KEPT: usize = 8;

impl VideoReader {
    pub fn open(gpu: &Arc<Gpu>, path: &Path) -> Result<VideoReader> { VideoReader::open_with(gpu, path, &ReadOptions::default()) }
    pub fn open_with(gpu: &Arc<Gpu>, path: &Path, options: &ReadOptions) -> Result<VideoReader> {
        let attributes = |card: bool, views: bool| {
            let a = mft::attributes(5)?;
            if !card { return Ok(a); }
            unsafe {
                a.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &gpu.manager)?;
                a.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1)?;
                if views { a.SetUINT32(&MF_SOURCE_READER_D3D11_BIND_FLAGS, (D3D11_BIND_DECODER | D3D11_BIND_SHADER_RESOURCE).0 as u32)?; }
            }
            Ok(a)
        };
        let open = |card, views| Pictures::open(path, || attributes(card, views), (&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, Layout::Nv12));
        // A decoder makes its textures (and shows what it cannot do) only at the first picture: read here, given out later.
        let tried = |views| { let mut p = open(true, views)?; p.first()?; Ok::<_, windows::core::Error>(p) };
        // Not every driver's decoder textures can be seen by shaders (the converter copies those), and not every card decodes.
        let pictures = tried(true).or_else(|_| tried(false)).or_else(|e| { info!("a video is decoded by the CPU: {e}"); open(false, false) })?;
        let mut options = options.clone();
        options.bgra |= options.tone && pictures.hdr;
        let mut r = VideoReader {
            gpu: gpu.clone(),
            info: VideoInfo { width: 0, height: 0, rotation: pictures.rotation, fps: pictures.fps, duration: pictures.duration, hdr: pictures.hdr, format: DXGI_FORMAT_UNKNOWN },
            pictures, options, upload: None, bgra: None,
        };
        r.look();
        Ok(r)
    }
    pub fn info(&self) -> &VideoInfo { &self.info }
    /// The next picture `next` gives is the one shown at `t`.
    pub fn seek(&mut self, t: Ticks) -> Result<()> { self.pictures.seek(t) }
    /// None at the end.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<Frame>> {
        let Some(p) = self.pictures.next()? else { return Ok(None) };
        self.look();
        let raw = match card_texture(&p.sample) {
            Some((texture, subresource)) => Frame { texture, subresource, pts: p.pts, duration: p.duration, _kept: Kept::Decoder(p.sample) },
            None => {
                let t = self.upload(&p.sample)?;
                Frame { texture: (*t).clone(), subresource: 0, pts: p.pts, duration: p.duration, _kept: Kept::Pool(t) }
            }
        };
        if self.options.bgra { self.to_bgra(raw).map(Some) } else { Ok(Some(raw)) }
    }

    /// The size may change within a file.
    fn look(&mut self) {
        let s = &self.pictures.shape;
        (self.info.width, self.info.height) = s.shown;
        self.info.format = if self.options.bgra { DXGI_FORMAT_B8G8R8A8_UNORM } else { format(s.layout) };
    }
    fn upload(&mut self, sample: &IMFSample) -> Result<PoolTexture> {
        let shape = self.pictures.shape;
        let key = (shape.layout, shape.coded.0, shape.coded.1);
        let (even_w, even_h) = (shape.coded.0.next_multiple_of(2), shape.coded.1.next_multiple_of(2));
        if self.upload.as_ref().is_none_or(|u| (u.0, u.1, u.2) != key) { self.upload = Some((key.0, key.1, key.2, TexturePool::new(&self.gpu, even_w, even_h, format(shape.layout), KEPT))); }
        let Some((_, _, _, pool)) = &mut self.upload else { return Err(E_FAIL.into()) };
        let texture = take(&self.gpu, pool, even_w, even_h, format(shape.layout))?;
        let gpu = &self.gpu;
        source::with_picture(sample, &shape, |bytes, stride, flipped| unsafe {
            let need = stride * (even_h as usize * if shape.layout == Layout::Bgrx { 2 } else { 3 } / 2);
            if bytes.len() == need && !flipped {
                gpu.context.UpdateSubresource(&*texture, 0, None, bytes.as_ptr() as _, stride as u32, 0);
            } else {
                // A last row cut short, or upside down.
                let mut all = vec![0; need];
                let rows = need / stride;
                for (i, row) in bytes.chunks(stride).enumerate() { let to = if flipped { rows - 1 - i } else { i }; all[to * stride..][..row.len()].copy_from_slice(row); }
                gpu.context.UpdateSubresource(&*texture, 0, None, all.as_ptr() as _, stride as u32, 0);
            }
        })?;
        Ok(texture)
    }
    fn to_bgra(&mut self, raw: Frame) -> Result<Frame> {
        let shape = self.pictures.shape;
        let from = (format(shape.layout), shape.shown.0, shape.shown.1);
        if self.bgra.as_ref().is_none_or(|b| b.from != from) {
            let upright = if self.info.rotation % 180 == 0 { shape.shown } else { (shape.shown.1, shape.shown.0) };
            let size = self.options.fit.map_or(upright, |f| fit(upright, f));
            let colour = match shape.layout { Layout::Bgrx => Colour::Srgb, Layout::P010 if self.info.hdr => Colour::VideoHdr, _ => Colour::Video };
            let mut converter = Converter::new(&self.gpu, from.1, from.2, from.0, colour, size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb)?;
            converter.rotate(self.info.rotation);
            self.bgra = Some(Bgra { from, size, converter, pool: TexturePool::new(&self.gpu, size.0, size.1, DXGI_FORMAT_B8G8R8A8_UNORM, KEPT) });
        }
        let Some(b) = &mut self.bgra else { return Err(E_FAIL.into()) };
        let to = take(&self.gpu, &mut b.pool, b.size.0, b.size.1, DXGI_FORMAT_B8G8R8A8_UNORM)?;
        b.converter.convert_slice(&raw.texture, raw.subresource, None, &to)?;
        Ok(Frame { texture: (*to).clone(), subresource: 0, pts: raw.pts, duration: raw.duration, _kept: Kept::Pool(to) })
    }
}

/// A free texture; when the caller keeps all of them, from a new pool (the old ones live until dropped).
fn take(gpu: &Arc<Gpu>, pool: &mut TexturePool, w: u32, h: u32, format: DXGI_FORMAT) -> Result<PoolTexture> {
    if let Some(t) = pool.get()? { return Ok(t); }
    *pool = TexturePool::new(gpu, w, h, format, KEPT);
    pool.get()?.ok_or_else(|| E_FAIL.into())
}
fn format(l: Layout) -> DXGI_FORMAT { match l { Layout::Nv12 => DXGI_FORMAT_NV12, Layout::P010 => DXGI_FORMAT_P010, Layout::Bgrx => DXGI_FORMAT_B8G8R8A8_UNORM } }
/// `size` scaled down to fit in `room`, its shape kept.
pub(crate) fn fit(size: (u32, u32), room: (u32, u32)) -> (u32, u32) {
    let scale = (room.0.max(1) as f64 / size.0.max(1) as f64).min(room.1.max(1) as f64 / size.1.max(1) as f64).min(1.0);
    (((size.0 as f64 * scale).round() as u32).max(1), ((size.1 as f64 * scale).round() as u32).max(1))
}
fn card_texture(sample: &IMFSample) -> Option<(ID3D11Texture2D, u32)> {
    unsafe {
        let b: IMFDXGIBuffer = sample.GetBufferByIndex(0).ok()?.cast().ok()?;
        let mut t = std::ptr::null_mut();
        b.GetResource(&ID3D11Texture2D::IID, &mut t).ok()?;
        if t.is_null() { return None; }
        Some((ID3D11Texture2D::from_raw(t), b.GetSubresourceIndex().unwrap_or(0)))
    }
}
