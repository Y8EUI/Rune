use std::path::Path;
use crate::Image;
use crate::mft;
use crate::reader::fit;
use crate::source::{self, Layout, Picture, Pictures};
use rune_core::packet::Ticks;
use windows::Win32::Media::MediaFoundation::*;
use windows::core::Result;

/// A video's picture at `t`, `max_w` wide at most. Decoded on the CPU: no device is made for it.
pub fn thumbnail(path: &Path, t: Ticks, max_w: u32) -> Result<Image> { Thumbnailer::open(path, max_w)?.at(t) }

/// Many small pictures of one file (a strip on a timeline).
/// Media Foundation runs as long as it does: without it Windows waits for a picture for ever.
pub struct Thumbnailer { pictures: Pictures, max_w: u32, _runs: Runs }
struct Runs;
impl Drop for Runs { fn drop(&mut self) { crate::shutdown(); } }
impl Thumbnailer {
    pub fn open(path: &Path, max_w: u32) -> Result<Thumbnailer> { Self::with(path, max_w, false) }
    /// For `near` alone. A decoder works on as many pictures at once as the CPU has threads, and gives the first when all are
    /// under way: for one key picture this one takes one.
    pub fn keys(path: &Path, max_w: u32) -> Result<Thumbnailer> { Self::with(path, max_w, true) }
    fn with(path: &Path, max_w: u32, one: bool) -> Result<Thumbnailer> {
        crate::startup()?;
        let runs = Runs;
        let attributes = || { let a = mft::attributes(3)?; unsafe { a.SetUINT32(&MF_SOURCE_READER_DISABLE_DXVA, 1)?; if one { a.SetUINT32(&MF_LOW_LATENCY, 1)?; } } Ok(a) };
        Ok(Thumbnailer { pictures: Pictures::open(path, attributes, (&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, Layout::Bgrx))?, max_w: max_w.max(1), _runs: runs })
    }
    pub fn duration(&self) -> Ticks { self.pictures.duration }
    /// Exactly the picture shown at `t`; rising times decode on from the last one.
    pub fn at(&mut self, t: Ticks) -> Result<Image> {
        self.pictures.seek(t)?;
        let p = self.pictures.next()?;
        self.small(p)
    }
    /// The key picture before `t`: one decoded picture each, for a fast strip.
    pub fn near(&mut self, t: Ticks) -> Result<Image> {
        let p = self.pictures.near(t)?;
        self.small(p)
    }
    fn small(&mut self, p: Option<Picture>) -> Result<Image> {
        let p = p.ok_or(MF_E_END_OF_STREAM)?;
        let shape = self.pictures.shape;
        let sideways = self.pictures.rotation % 180 != 0;
        let upright = if sideways { (shape.shown.1, shape.shown.0) } else { shape.shown };
        let (w, h) = fit(upright, (self.max_w, u32::MAX));
        let size = if sideways { (h, w) } else { (w, h) };
        let image = source::with_picture(&p.sample, &shape, |bytes, stride, flipped| shrink(bytes, stride, flipped, shape.layout, shape.coded.1 as usize, shape.shown, size, self.pictures.hdr))?;
        Ok(turn(image, self.pictures.rotation))
    }
}

/// A decoded picture made smaller and BGRA in one go: each new pixel is the middle of what it covers (up to 4 x 4 samples).
#[allow(clippy::too_many_arguments)]
fn shrink(from: &[u8], stride: usize, flipped: bool, layout: Layout, rows: usize, shown: (u32, u32), size: (u32, u32), hdr: bool) -> Image {
    let (sw, sh, w, h) = (shown.0 as usize, shown.1 as usize, size.0 as usize, size.1 as usize);
    let mut pixels = vec![255u8; w * h * 4];
    let (nx, ny) = ((sw / w).clamp(1, 4), (sh / h).clamp(1, 4));
    let wide = |at: usize| from.get(at + 1).map_or(0.0, |&b| (from[at] as u32 | (b as u32) << 8) as f32 / 256.0);
    let byte = |at: usize| from.get(at).copied().unwrap_or(0) as f32;
    let n = (nx * ny) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0f32; 3];
            for j in 0..ny {
                let sy = ((y * ny + j) * 2 + 1) * sh / (h * ny * 2);
                for i in 0..nx {
                    let sx = ((x * nx + i) * 2 + 1) * sw / (w * nx * 2);
                    let v = match layout {
                        Layout::Bgrx => { let at = if flipped { rows - 1 - sy } else { sy } * stride + sx * 4; [byte(at), byte(at + 1), byte(at + 2)] }
                        Layout::Nv12 => { let c = (rows + sy / 2) * stride + sx / 2 * 2; [byte(sy * stride + sx), byte(c), byte(c + 1)] }
                        Layout::P010 => { let c = (rows + sy / 2) * stride + sx / 2 * 4; [wide(sy * stride + sx * 2), wide(c), wide(c + 2)] }
                    };
                    for k in 0..3 { sum[k] += v[k]; }
                }
            }
            let [a, b, c] = sum.map(|v| v / n);
            let bgr = if layout == Layout::Bgrx { [a, b, c] } else {
                let (l, u, v) = ((a - 16.0) / 219.0, (b - 128.0) / 224.0, (c - 128.0) / 224.0);
                if hdr { tone([l + 1.4746 * v, l - 0.164553 * u - 0.571353 * v, l + 1.8814 * u]) }
                else { [l + 1.8556 * u, l - 0.187324 * u - 0.468124 * v, l + 1.5748 * v].map(|v| v * 255.0) }
            };
            for (o, v) in pixels[(y * w + x) * 4..].iter_mut().zip(bgr) { *o = v.round().clamp(0.0, 255.0) as u8; }
        }
    }
    Image { width: size.0, height: size.1, pixels }
}
/// BT.2020 PQ (red first) to sRGB (blue first, 0..255), as the converter's shader does it.
fn tone(rgb: [f32; 3]) -> [f32; 3] {
    let l = rgb.map(|v| {
        let p = v.clamp(0.0, 1.0).powf(1.0 / 78.84375);
        ((p - 0.8359375).max(0.0) / (18.8515625 - 18.6875 * p)).powf(1.0 / 0.159_301_76) * 10_000.0 / 200.0
    });
    let m = l[0].max(l[1]).max(l[2]);
    let k = if m > 0.8 { let t = (m - 0.8) / 0.2; (0.8 + 0.2 * t / (1.0 + t)) / m } else { 1.0 };
    let [r, g, b] = l.map(|v| v * k);
    [-0.018151 * r - 0.100579 * g + 1.118730 * b, -0.124550 * r + 1.132900 * g - 0.008349 * b, 1.660491 * r - 0.587641 * g - 0.072850 * b]
        .map(|v| { let v = v.clamp(0.0, 1.0); 255.0 * if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 } })
}
/// Turned clockwise by quarter turns.
pub(crate) fn turn(i: Image, degrees: u32) -> Image {
    let (w, h) = (i.width as usize, i.height as usize);
    if degrees % 360 < 90 || w == 0 || h == 0 { return i; }
    let sideways = degrees % 180 != 0;
    let (nw, nh) = if sideways { (h, w) } else { (w, h) };
    let mut pixels = vec![0; i.pixels.len()];
    for (n, out) in pixels.chunks_exact_mut(4).enumerate() {
        let (x, y) = (n % nw, n / nw);
        let (sx, sy) = match degrees % 360 { 90 => (y, h - 1 - x), 180 => (w - 1 - x, h - 1 - y), _ => (w - 1 - y, x) };
        out.copy_from_slice(&i.pixels[(sy * w + sx) * 4..][..4]);
    }
    Image { width: nw as u32, height: nh as u32, pixels }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_pictures() {
        // 8 x 4, padded to 16 x 8: left half red, right half white.
        let mut nv12 = vec![0u8; 16 * 12];
        for y in 0..4 { for x in 0..8 { nv12[y * 16 + x] = if x < 4 { 63 } else { 235 }; } }
        for y in 0..2 { for x in 0..4 { let c = (8 + y) * 16 + x * 2; (nv12[c], nv12[c + 1]) = if x < 2 { (102, 240) } else { (128, 128) }; } }
        let i = shrink(&nv12, 16, false, Layout::Nv12, 8, (8, 4), (4, 2), false);
        assert_eq!((i.width, i.height, i.pixels.len()), (4, 2, 32));
        assert!(i.pixels[0] <= 2 && i.pixels[1] <= 2 && i.pixels[2] >= 253 && i.pixels[12..15] == [255; 3]);
        // A cut buffer gives black, not a panic.
        shrink(&nv12[..20], 16, false, Layout::P010, 8, (8, 4), (4, 2), true);
        let t = turn(i.clone(), 90);
        assert_eq!((t.width, t.height), (2, 4));
        assert!(t.pixels[2] >= 253 && t.pixels[0] <= 2 && t.pixels[3 * 8..][..3] == [255; 3]);
        assert_eq!(turn(turn(i.clone(), 270), 90), i);
        // White on an HDR desktop at 200 nits (PQ 0.5791) comes out as the shader's white.
        let w = tone([0.5791; 3]);
        assert!(w.iter().all(|v| (240.0..247.0).contains(v)), "{w:?}");
        assert_eq!((fit((1920, 1080), (320, u32::MAX)), fit((100, 50), (320, 320))), ((320, 180), (100, 50)));
    }
}
