//! Screenshots: a copy of the picture as Windows shows it, made upright, SDR and into a PNG on a thread behind the game.
use crate::capture::{self, Look, Shown, Source};
use crate::displays::Screen;
use rune_core::packet::SECOND;
use rune_media::{Colour, Gpu, Image};
use rune_win::now;
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::DXGI_ERROR_WAS_STILL_DRAWING;
use windows::Win32::System::Threading::Sleep;
use windows::core::{Error, Result};

fn desc(t: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC { let mut d = Default::default(); unsafe { t.GetDesc(&mut d); } d }
fn make(gpu: &Gpu, t: &ID3D11Texture2D, usage: D3D11_USAGE, bind: u32, cpu: u32) -> Result<ID3D11Texture2D> {
    let from = desc(t);
    let d = D3D11_TEXTURE2D_DESC { Width: from.Width, Height: from.Height, MipLevels: 1, ArraySize: 1, Format: from.Format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: 0 };
    let mut out = None;
    unsafe { gpu.device.CreateTexture2D(&d, None, Some(&mut out))?; }
    out.ok_or_else(|| E_FAIL.into())
}

/// A copy on its way from the card.
pub struct Raw { gpu: Arc<Gpu>, texture: ID3D11Texture2D, part: Option<RECT>, size: (u32, u32), format: DXGI_FORMAT, colour: Colour, turn: u32, white: f32, seen: (u32, u32) }
unsafe impl Send for Raw {}
impl Raw {
    /// `seen`: the size it is seen at on a panel that stretches it.
    pub fn copy(gpu: &Arc<Gpu>, s: &Shown, white: f32, seen: (u32, u32)) -> Result<Raw> {
        let texture = make(gpu, &s.texture, D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32)?;
        unsafe { gpu.context.CopyResource(&texture, &s.texture); gpu.context.Flush(); }
        Ok(Raw { gpu: gpu.clone(), texture, part: s.part, size: s.size, format: s.format, colour: s.colour, turn: s.turn, white, seen })
    }
    /// Reads it and makes the picture; for a background thread.
    pub fn image(self) -> Result<Image> {
        unsafe {
            let x = &self.gpu.context;
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            let start = now();
            // Asked now and then: a map that waits would hold the context the recording needs.
            loop {
                match x.Map(&self.texture, 0, D3D11_MAP_READ, D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32, Some(&mut m)) {
                    Ok(()) => break,
                    Err(e) if e.code() == DXGI_ERROR_WAS_STILL_DRAWING && now() - start < 3 * SECOND => Sleep(3),
                    Err(e) => return Err(e),
                }
            }
            let data = std::slice::from_raw_parts(m.pData as *const u8, m.RowPitch as usize * self.size.1 as usize);
            let r = self.part.unwrap_or(RECT { left: 0, top: 0, right: self.size.0 as i32, bottom: self.size.1 as i32 });
            let image = upright(data, m.RowPitch as usize, (r.left as usize, r.top as usize, (r.right - r.left) as usize, (r.bottom - r.top) as usize), self.turn, &Reader::new(self.format, self.colour, self.white));
            x.Unmap(&self.texture, 0);
            Ok(if self.seen.0 > image.width { widened(image, self.seen.0) } else { image })
        }
    }
}

/// The same picture `wide` pixels across, each between its two nearest.
fn widened(i: Image, wide: u32) -> Image {
    let (from, to) = (i.width as usize, wide as usize);
    let mut pixels = vec![0; to * i.height as usize * 4];
    for (row, out) in i.pixels.chunks_exact(from * 4).zip(pixels.chunks_exact_mut(to * 4)) {
        for (x, p) in out.chunks_exact_mut(4).enumerate() {
            let at = ((x * 2 + 1) * from * 128 / to).saturating_sub(128).min((from - 1) * 256);
            let (a, k) = (at / 256, at % 256);
            let b = (a + 1).min(from - 1);
            for c in 0..4 { p[c] = ((row[a * 4 + c] as usize * (256 - k) + row[b * 4 + c] as usize * k + 128) / 256) as u8; }
        }
    }
    Image { width: wide, height: i.height, pixels }
}

/// Reads one pixel of a desktop picture as SDR.
enum Reader { Plain, Half(Tone), Ten(Tone), TenPlain }
impl Reader {
    fn new(f: DXGI_FORMAT, c: Colour, white: f32) -> Reader {
        match f {
            DXGI_FORMAT_R16G16B16A16_FLOAT => Reader::Half(Tone::new(white)),
            DXGI_FORMAT_R10G10B10A2_UNORM if c == Colour::Hdr10 => Reader::Ten(Tone::new(white)),
            DXGI_FORMAT_R10G10B10A2_UNORM => Reader::TenPlain,
            _ => Reader::Plain,
        }
    }
    fn bytes(&self) -> usize { if matches!(self, Reader::Half(_)) { 8 } else { 4 } }
    fn read(&self, p: &[u8]) -> [u8; 4] {
        let ten = || { let v = u32::from_le_bytes([p[0], p[1], p[2], p[3]]); [v & 1023, v >> 10 & 1023, v >> 20 & 1023].map(|c| c as f32 / 1023.0) };
        match self {
            Reader::Plain => [p[0], p[1], p[2], 255],
            Reader::TenPlain => { let c = ten(); [(c[2] * 255.0 + 0.5) as u8, (c[1] * 255.0 + 0.5) as u8, (c[0] * 255.0 + 0.5) as u8, 255] }
            Reader::Half(t) => t.sdr([0, 2, 4].map(|i| half(u16::from_le_bytes([p[i], p[i + 1]])) * 80.0)),
            Reader::Ten(t) => {
                let n = ten().map(nits);
                // BT.2020's colours as BT.709's.
                t.sdr([1.6605 * n[0] - 0.5876 * n[1] - 0.0728 * n[2], -0.1246 * n[0] + 1.1329 * n[1] - 0.0083 * n[2], -0.0182 * n[0] - 0.1006 * n[1] + 1.1187 * n[2]])
            }
        }
    }
}
fn half(v: u16) -> f32 {
    let (s, e, m) = (if v >> 15 == 1 { -1.0 } else { 1.0 }, (v >> 10 & 31) as i32, (v & 1023) as f32);
    s * match e { 0 => m * 2f32.powi(-24), 31 => 65504.0, _ => (1.0 + m / 1024.0) * 2f32.powi(e - 15) }
}
/// PQ to nits.
fn nits(v: f32) -> f32 {
    let p = v.powf(1.0 / 78.84375);
    ((p - 0.8359375).max(0.0) / (18.851562 - 18.6875 * p)).powf(1.0 / 0.159_301_76) * 10_000.0
}
/// HDR light as SDR: SDR white stays white, what is brighter goes softly into the top.
struct Tone { white: f32, gamma: Vec<u8> }
impl Tone {
    fn new(white: f32) -> Tone {
        let encode = |x: f32| if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
        Tone { white: white.max(80.0), gamma: (0..4096).map(|i| (encode(i as f32 / 4095.0) * 255.0 + 0.5) as u8).collect() }
    }
    fn sdr(&self, n: [f32; 3]) -> [u8; 4] {
        const KNEE: f32 = 0.85;
        let c = n.map(|x| x.max(0.0) / self.white);
        let top = c[0].max(c[1]).max(c[2]);
        // By the brightest of the three, so no colour turns.
        let k = if top > KNEE { let over = (top - KNEE) / (1.0 - KNEE); (KNEE + (1.0 - KNEE) * over / (1.0 + over)) / top } else { 1.0 };
        let b = |x: f32| self.gamma[((x * k).min(1.0) * 4095.0 + 0.5) as usize];
        [b(c[2]), b(c[1]), b(c[0]), 255]
    }
}

fn upright(data: &[u8], pitch: usize, (x0, y0, w, h): (usize, usize, usize, usize), turn: u32, read: &Reader) -> Image {
    let (iw, ih) = if turn % 180 == 0 { (w, h) } else { (h, w) };
    let mut pixels = vec![0; iw * ih * 4];
    let size = read.bytes();
    for y in 0..h {
        let row = &data[(y + y0) * pitch + x0 * size..][..w * size];
        if turn == 0 && matches!(read, Reader::Plain) {
            let out = &mut pixels[y * w * 4..][..w * 4];
            out.copy_from_slice(row);
            for p in out.chunks_exact_mut(4) { p[3] = 255; }
            continue;
        }
        for (x, p) in row.chunks_exact(size).enumerate() {
            let (ox, oy) = match turn { 90 => (h - 1 - y, x), 180 => (w - 1 - x, h - 1 - y), 270 => (y, w - 1 - x), _ => (x, y) };
            pixels[(oy * iw + ox) * 4..][..4].copy_from_slice(&read.read(p));
        }
    }
    Image { width: iw as u32, height: ih as u32, pixels }
}

/// A picture of the screen (or a window) with nothing recording: a device for this one picture.
pub fn alone(screen: &Screen, window: Option<isize>) -> Result<Image> {
    let (card, through) = capture::card_for(&screen.device);
    let gpu = Gpu::new(card.as_ref())?;
    let mut s = capture::open(&gpu, screen, window, false, SECOND / 60, through)?;
    let start = now();
    loop {
        if let Source::Screen(d) = &s && d.blank() {
            drop(s);
            s = capture::open(&gpu, screen, window, false, SECOND / 60, through)?;
            if let Source::Screen(d) = &mut s { d.any = true; }
        }
        if s.look(50)? == Look::New && let Some(p) = s.picture() { return Raw::copy(&gpu, &p, screen.white, if p.upright() == screen.size() { screen.shown() } else { p.upright() })?.image(); }
        if now() - start > 2 * SECOND { return Err(Error::from(E_FAIL)); }
        // The window's thread hands its first picture when it can.
        if matches!(s, Source::Window(_)) { unsafe { Sleep(10); } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn turned_pictures_stand_up() {
        // 2 x 1: blue then red, lying.
        let px = [255, 0, 0, 0, 0, 0, 255, 0];
        let i = upright(&px, 8, (0, 0, 2, 1), 90, &Reader::Plain);
        assert_eq!((i.width, i.height, &i.pixels[..]), (1, 2, &[255, 0, 0, 255, 0, 0, 255, 255][..]));
        assert_eq!(upright(&px, 8, (0, 0, 2, 1), 180, &Reader::Plain).pixels, [0, 0, 255, 255, 255, 0, 0, 255]);
        assert_eq!(upright(&px, 8, (1, 0, 1, 1), 0, &Reader::Plain).pixels, [0, 0, 255, 255]);
    }
    #[test]
    fn hdr_becomes_sdr() {
        assert_eq!(half(0x3C00), 1.0);
        assert!((nits(0.5081) - 100.0).abs() < 1.0);
        let t = Tone::new(200.0);
        assert_eq!(t.sdr([0.0; 3]), [0, 0, 0, 255]);
        assert!(t.sdr([200.0; 3])[0] > 235);
        assert!(t.sdr([1000.0; 3])[0] > t.sdr([200.0; 3])[0]);
        let grey = t.sdr([100.0; 3]);
        assert!((187..=189).contains(&grey[0]), "{grey:?}");
    }
}
