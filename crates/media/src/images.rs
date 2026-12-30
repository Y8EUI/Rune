//! Pictures through WIC.
use std::path::Path;
use crate::reader::fit;
use crate::thumbs::turn;
use rune_core::packet::{SECOND, Ticks};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, GENERIC_READ, GENERIC_WRITE};
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::StructuredStorage::{PROPBAG2, PROPVARIANT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{HRESULT, Interface, PCWSTR, PWSTR, Result, w};

/// BGRA, premultiplied, rows of `width * 4` bytes from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Image { pub width: u32, pub height: u32, pub pixels: Vec<u8> }

/// Wider or higher than this is no picture anyone made to be looked at.
const MOST: u32 = 16384;
/// WINCODEC_ERR_BADIMAGE.
const BAD_IMAGE: HRESULT = HRESULT(0x8898_2F60_u32 as i32);

fn factory() -> Result<IWICImagingFactory> {
    let make = || unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) };
    // A thread that never met COM.
    make().or_else(|e| if e.code() == windows::Win32::Foundation::CO_E_NOTINITIALIZED { rune_win::com(true); make() } else { Err(e) })
}

/// png, jpg, webp, bmp, gif (its first picture)...; turned upright by its EXIF.
pub fn load_image(path: &Path) -> Result<Image> { load_fit(path, MOST, MOST) }
/// Scaled down to fit `max_w` x `max_h`.
pub fn load_fit(path: &Path, max_w: u32, max_h: u32) -> Result<Image> {
    let f = factory()?;
    let wide = rune_win::wide(path);
    let d = unsafe { f.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)? };
    decode(&f, &d, (max_w, max_h))
}
/// From a file in memory.
pub fn load_bytes(data: &[u8], max_w: u32, max_h: u32) -> Result<Image> {
    let f = factory()?;
    unsafe {
        let s = f.CreateStream()?;
        s.InitializeFromMemory(data)?;
        let d = f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        decode(&f, &d, (max_w, max_h))
    }
}
fn decode(f: &IWICImagingFactory, d: &IWICBitmapDecoder, room: (u32, u32)) -> Result<Image> {
    let frame = unsafe { d.GetFrame(0)? };
    // EXIF's orientation, where JPEG and the others keep it.
    let way = unsafe { frame.GetMetadataQueryReader() }.ok().and_then(|m| [w!("/app1/ifd/{ushort=274}"), w!("/ifd/{ushort=274}")].into_iter().find_map(|n| number(&m, n))).unwrap_or(1);
    let room = if way >= 5 { (room.1, room.0) } else { room };
    let mut i = pixels(f, &frame.cast()?, room)?;
    if matches!(way, 2 | 4 | 5 | 7) { for row in i.pixels.chunks_exact_mut(i.width as usize * 4) { mirror(row); } }
    Ok(match way { 3 | 4 => turn(i, 180), 6 | 7 => turn(i, 90), 5 | 8 => turn(i, 270), _ => i })
}
fn mirror(row: &mut [u8]) {
    let n = row.len() / 4;
    for x in 0..n / 2 { for k in 0..4 { row.swap(x * 4 + k, (n - 1 - x) * 4 + k); } }
}
fn pixels(f: &IWICImagingFactory, from: &IWICBitmapSource, room: (u32, u32)) -> Result<Image> {
    unsafe {
        let mut size = (0, 0);
        from.GetSize(&mut size.0, &mut size.1)?;
        if size.0 == 0 || size.1 == 0 { return Err(BAD_IMAGE.into()); }
        let to = fit(size, (room.0.min(MOST), room.1.min(MOST)));
        let mut source = from.clone();
        // Colours first: the scaler would mix straight alpha's hidden colours in.
        let c = f.CreateFormatConverter()?;
        c.Initialize(&source, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        source = c.cast()?;
        if to != size {
            let s = f.CreateBitmapScaler()?;
            s.Initialize(&source, to.0, to.1, WICBitmapInterpolationModeFant)?;
            source = s.cast()?;
        }
        let mut pixels = vec![0; to.0 as usize * to.1 as usize * 4];
        source.CopyPixels(std::ptr::null(), to.0 * 4, &mut pixels)?;
        Ok(Image { width: to.0, height: to.1, pixels })
    }
}
fn number(m: &IWICMetadataQueryReader, name: PCWSTR) -> Option<u32> {
    let mut v = PROPVARIANT::default();
    unsafe { m.GetMetadataByName(name, &mut v).ok()?; }
    u32::try_from(&v).ok()
}

pub fn save_png(path: &Path, image: &Image) -> Result<()> { save(path, image, None) }
/// `quality` 1 to 100.
pub fn save_jpeg(path: &Path, image: &Image, quality: u32) -> Result<()> { save(path, image, Some(quality.clamp(1, 100))) }
fn save(path: &Path, image: &Image, quality: Option<u32>) -> Result<()> {
    if image.width == 0 || image.height == 0 || image.pixels.len() != image.width as usize * image.height as usize * 4 { return Err(E_INVALIDARG.into()); }
    let f = factory()?;
    let done = unsafe { write(&f, path, image, quality) };
    // No half pictures.
    if done.is_err() { let _ = std::fs::remove_file(path); }
    done
}
unsafe fn write(f: &IWICImagingFactory, path: &Path, image: &Image, quality: Option<u32>) -> Result<()> {
    unsafe {
        let wide = rune_win::wide(path);
        let stream = f.CreateStream()?;
        stream.InitializeFromFilename(PCWSTR(wide.as_ptr()), GENERIC_WRITE.0)?;
        let encoder = f.CreateEncoder(if quality.is_some() { &GUID_ContainerFormatJpeg } else { &GUID_ContainerFormatPng }, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let (mut frame, mut options) = (None, None);
        encoder.CreateNewFrame(&mut frame, &mut options)?;
        let frame = frame.ok_or(E_FAIL)?;
        if let (Some(q), Some(o)) = (quality, &options) {
            let mut name: Vec<u16> = rune_win::wide("ImageQuality");
            let bag = PROPBAG2 { pstrName: PWSTR(name.as_mut_ptr()), ..Default::default() };
            let _ = o.Write(1, &bag, &VARIANT::from(q as f32 / 100.0));
        }
        frame.Initialize(options.as_ref())?;
        frame.SetSize(image.width, image.height)?;
        // Three bytes a pixel unless something shows through: smaller, faster and understood everywhere.
        let solid = quality.is_some() || image.pixels.chunks_exact(4).all(|p| p[3] == 255);
        let mut format = if solid { GUID_WICPixelFormat24bppBGR } else { GUID_WICPixelFormat32bppBGRA };
        frame.SetPixelFormat(&mut format)?;
        let bitmap = f.CreateBitmapFromMemory(image.width, image.height, if solid { &GUID_WICPixelFormat32bppBGR } else { &GUID_WICPixelFormat32bppPBGRA }, image.width * 4, &image.pixels)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&bitmap, &format, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        frame.WriteSource(&c, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()
    }
}

/// An animated gif, one composed picture after another.
pub struct Animation { factory: IWICImagingFactory, decoder: IWICBitmapDecoder, count: u32, at: u32, canvas: Image, after: After }
/// What to do with a picture before the next one.
enum After { Keep, Clear(Area), Back(Vec<u8>) }
#[derive(Clone, Copy)]
struct Area { x: usize, y: usize, w: usize, h: usize }
impl Animation {
    pub fn open(path: &Path) -> Result<Animation> {
        let factory = factory()?;
        let wide = rune_win::wide(path);
        unsafe {
            let decoder = factory.CreateDecoderFromFilename(PCWSTR(wide.as_ptr()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
            let count = decoder.GetFrameCount()?;
            let screen = decoder.GetMetadataQueryReader().ok().and_then(|m| Some((number(&m, w!("/logscrdesc/Width"))?, number(&m, w!("/logscrdesc/Height"))?)));
            let (width, height) = match screen { Some(s) if s.0 > 0 && s.1 > 0 => s, _ => { let mut s = (0, 0); decoder.GetFrame(0)?.GetSize(&mut s.0, &mut s.1)?; s } };
            if count == 0 || width == 0 || height == 0 || width > MOST || height > MOST { return Err(BAD_IMAGE.into()); }
            Ok(Animation { canvas: Image { width, height, pixels: vec![0; width as usize * height as usize * 4] }, factory, decoder, count, at: 0, after: After::Keep })
        }
    }
    pub fn len(&self) -> usize { self.count as usize }
    pub fn is_empty(&self) -> bool { self.count == 0 }
    /// The next picture and how long it shows; starts again after the last.
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<(&Image, Ticks)> {
        if self.at == self.count { (self.at, self.after) = (0, After::Keep); self.canvas.pixels.fill(0); }
        let (frame, meta) = unsafe { let f = self.decoder.GetFrame(self.at)?; let m = f.GetMetadataQueryReader().ok(); (f, m) };
        self.at += 1;
        let get = |n| meta.as_ref().and_then(|m| number(m, n)).unwrap_or(0);
        let picture = pixels(&self.factory, &frame.cast()?, (MOST, MOST))?;
        let (cw, ch) = (self.canvas.width as usize, self.canvas.height as usize);
        let (x, y) = (get(w!("/imgdesc/Left")) as usize, get(w!("/imgdesc/Top")) as usize);
        let area = Area { x: x.min(cw), y: y.min(ch), w: (picture.width as usize).min(cw.saturating_sub(x)), h: (picture.height as usize).min(ch.saturating_sub(y)) };
        match std::mem::replace(&mut self.after, After::Keep) {
            After::Keep => {}
            After::Clear(a) => for row in 0..a.h { self.canvas.pixels[((a.y + row) * cw + a.x) * 4..][..a.w * 4].fill(0); },
            After::Back(p) => self.canvas.pixels = p,
        }
        self.after = match get(w!("/grctlext/Disposal")) { 2 => After::Clear(area), 3 => After::Back(self.canvas.pixels.clone()), _ => After::Keep };
        for row in 0..area.h {
            let from = &picture.pixels[row * picture.width as usize * 4..][..area.w * 4];
            let to = &mut self.canvas.pixels[((area.y + row) * cw + area.x) * 4..][..area.w * 4];
            // A gif's pixels are there or not.
            for (t, f) in to.chunks_exact_mut(4).zip(from.chunks_exact(4)) { if f[3] != 0 { t.copy_from_slice(f); } }
        }
        // Browsers show anything faster than 20 ms for 100 ms, and gifs are made with that in mind.
        let delay = get(w!("/grctlext/Delay"));
        Ok((&self.canvas, if delay < 2 { SECOND / 10 } else { delay as i64 * SECOND / 100 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn folder() -> std::path::PathBuf { let d = std::env::temp_dir().join("rune-media-images"); std::fs::create_dir_all(&d).unwrap(); d }
    #[test]
    fn pictures_there_and_back() {
        rune_win::com(true);
        let mut i = Image { width: 40, height: 20, pixels: (0..800).flat_map(|n| if n % 40 < 20 { [0, 0, 255, 255] } else { [255, 255, 255, 255] }).collect() };
        let p = folder().join("a #1%20.png");
        save_png(&p, &i).unwrap();
        assert_eq!(load_image(&p).unwrap(), i);
        let small = load_fit(&p, 10, 100).unwrap();
        assert_eq!((small.width, small.height), (10, 5));
        assert_eq!(load_bytes(&std::fs::read(&p).unwrap(), 40, 40).unwrap(), i);
        // Half see-through white, premultiplied.
        i.pixels[..4].copy_from_slice(&[128, 128, 128, 128]);
        save_png(&p, &i).unwrap();
        assert_eq!(load_image(&p).unwrap().pixels[..8], [128, 128, 128, 128, 0, 0, 255, 255]);
        let j = folder().join("a.jpg");
        save_jpeg(&j, &i, 95).unwrap();
        let back = load_image(&j).unwrap();
        assert!(back.pixels[360] < 12 && back.pixels[362] > 240);
        assert!(load_bytes(b"not a picture at all", 9, 9).is_err());
        assert!(save_png(&folder().join("no/such/folder.png"), &i).is_err());
    }
    #[test]
    fn gif_pictures_are_composed() {
        rune_win::com(true);
        // 2 x 1: red red; then blue on the right only, shown for 50 ms.
        let gif: &[u8] = &[b'G', b'I', b'F', b'8', b'9', b'a', 2, 0, 1, 0, 0x80, 0, 0, 255, 0, 0, 0, 0, 255,
            0x21, 0xf9, 4, 4, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 2, 0, 1, 0, 0, 2, 2, 0x04, 0x0a, 0,
            0x21, 0xf9, 4, 4, 5, 0, 0, 0, 0x2c, 1, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x4c, 1, 0, 0x3b];
        let p = folder().join("a.gif");
        std::fs::write(&p, gif).unwrap();
        let mut a = Animation::open(&p).unwrap();
        assert_eq!((a.len(), a.canvas.width, a.canvas.height), (2, 2, 1));
        assert_eq!(a.next().unwrap(), (&Image { width: 2, height: 1, pixels: vec![0, 0, 255, 255, 0, 0, 255, 255] }, SECOND / 10));
        assert_eq!(a.next().unwrap(), (&Image { width: 2, height: 1, pixels: vec![0, 0, 255, 255, 255, 0, 0, 255] }, SECOND / 20));
        assert_eq!(a.next().unwrap().0.pixels[4..], [0, 0, 255, 255]);
    }
}
