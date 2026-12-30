//! Pictures and playing GIFs as textures: read once, kept while they are shown.
use rune_core::edit::{gif, resolve};
use rune_media::{Gpu, Image, images};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use windows::Win32::Foundation::E_FAIL;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Result;

#[derive(Clone)]
pub struct Still { pub srv: ID3D11ShaderResourceView, pub width: u32, pub height: u32 }
struct Playing {
    pictures: images::Animation,
    /// When each picture ends, and which one the texture holds.
    ends: Vec<f64>,
    at: Option<usize>,
}
struct Held { still: Option<Still>, texture: Option<ID3D11Texture2D>, playing: Option<Playing>, bytes: usize, used: u64 }

pub struct Pictures { gpu: Arc<Gpu>, all: HashMap<String, Held>, now: u64 }
const MOST_BYTES: usize = 192 << 20;

fn upload(gpu: &Gpu, i: &Image) -> Result<(ID3D11Texture2D, Still)> {
    if i.width == 0 || i.height == 0 || i.pixels.len() < (i.width as usize) * i.height as usize * 4 { return Err(E_FAIL.into()); }
    let desc = D3D11_TEXTURE2D_DESC { Width: i.width, Height: i.height, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
    let data = D3D11_SUBRESOURCE_DATA { pSysMem: i.pixels.as_ptr() as _, SysMemPitch: i.width * 4, SysMemSlicePitch: 0 };
    let (mut t, mut srv) = (None, None);
    unsafe {
        gpu.device.CreateTexture2D(&desc, Some(&data), Some(&mut t))?;
        let t: ID3D11Texture2D = t.ok_or(E_FAIL)?;
        gpu.device.CreateShaderResourceView(&t, None, Some(&mut srv))?;
        Ok((t, Still { srv: srv.ok_or(E_FAIL)?, width: i.width, height: i.height }))
    }
}

impl Pictures {
    pub fn new(gpu: &Arc<Gpu>) -> Pictures { Pictures { gpu: gpu.clone(), all: HashMap::new(), now: 0 } }
    pub fn next_frame(&mut self) {
        self.now += 1;
        let mut bytes: usize = self.all.values().map(|h| h.bytes).sum();
        while bytes > MOST_BYTES {
            let Some(old) = self.all.iter().filter(|(_, h)| self.now - h.used > 2).min_by_key(|(_, h)| h.used).map(|(k, _)| k.clone()) else { break };
            bytes -= self.all.remove(&old).map_or(0, |h| h.bytes);
        }
    }
    pub fn forget(&mut self) { self.all.clear(); }

    fn open(&self, file: &str) -> Held {
        let path: PathBuf = resolve(file);
        let made = (|| -> Result<Held> {
            if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")) {
                let bytes = std::fs::read(&path).map_err(|_| E_FAIL)?;
                let mut end = 0.;
                let ends: Vec<f64> = gif::delays(&bytes).into_iter().map(|d| { end += d; end }).collect();
                if ends.len() > 1 && let Ok(pictures) = images::Animation::open(&path) {
                    return Ok(Held { still: None, texture: None, playing: Some(Playing { pictures, ends, at: None }), bytes: 0, used: 0 });
                }
            }
            // Bigger than a 4K frame it is never seen whole.
            let (texture, still) = upload(&self.gpu, &images::load_fit(&path, 4096, 4096)?)?;
            Ok(Held { bytes: (still.width * still.height * 4) as usize, still: Some(still), texture: Some(texture), playing: None, used: 0 })
        })();
        made.unwrap_or_else(|e| {
            rune_core::warn!("a picture of the edit could not be read: {e}");
            Held { still: None, texture: None, playing: None, bytes: 0, used: 0 }
        })
    }
    /// The picture `at` seconds after it came on (a GIF plays over and over); none: it cannot be read.
    pub fn at(&mut self, file: &str, at: f64) -> Option<Still> {
        if !self.all.contains_key(file) { let h = self.open(file); self.all.insert(file.to_string(), h); }
        let (gpu, now) = (self.gpu.clone(), self.now);
        let h = self.all.get_mut(file)?;
        h.used = now;
        if let Some(p) = &mut h.playing {
            let t = at.max(0.) % p.ends.last().copied().unwrap_or(1.).max(0.01);
            let n = p.ends.partition_point(|e| *e <= t).min(p.ends.len() - 1);
            if p.at != Some(n) {
                // One after another only: the way round when the moment is behind.
                let steps = match p.at { Some(at) => (n + p.ends.len() - at) % p.ends.len(), None => n + 1 };
                for left in (0..steps).rev() {
                    let Ok((image, _)) = p.pictures.next() else { p.at = Some(n); break };
                    if left > 0 { continue; }
                    match (&h.texture, &h.still) {
                        (Some(t), Some(s)) if s.width == image.width && s.height == image.height => unsafe { gpu.context.UpdateSubresource(t, 0, None, image.pixels.as_ptr() as _, image.width * 4, 0) },
                        _ => if let Ok((t, s)) = upload(&gpu, image) { h.bytes = (s.width * s.height * 4) as usize; (h.texture, h.still) = (Some(t), Some(s)); },
                    }
                }
                p.at = Some(n);
            }
        }
        h.still.clone()
    }
}
