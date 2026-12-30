//! What is recorded now, for the window's Status page: a small picture shared on the card, drawn only while the page asks for it
//! and has taken the last one (the lock's key says whose turn it is: `ipc::PREVIEW_TAKEN`, then `PREVIEW_NEW`).
use rune_core::ipc::{self, PREVIEW_NEW, PREVIEW_TAKEN};
use rune_core::packet::{SECOND, Ticks};
use rune_media::{Colour, Converter, Gpu};
use std::sync::Arc;
use windows::Win32::Foundation::{E_FAIL, WAIT_ABANDONED};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::{IDXGIKeyedMutex, IDXGIResource};
use windows::core::{Interface, Result};

/// Enough for the page's small picture on a screen at twice the size.
const WIDE: u32 = 800;
/// Asked for again before this is over.
const LASTS: Ticks = 3 * SECOND;
/// Fifteen a second: a small picture that shows what is recorded needs no more, and each costs the card and the window's drawing.
const EVERY: Ticks = SECOND / 16;

pub struct Preview { texture: ID3D11Texture2D, lock: IDXGIKeyedMutex, converter: Converter, until: Ticks, next: Ticks, /** The newest picture is not drawn yet. */ owed: bool, pub told: ipc::Preview }
impl Preview {
    /// `size`, `format`: of the recorded picture.
    pub fn new(gpu: &Arc<Gpu>, size: (u32, u32), format: DXGI_FORMAT, hdr: bool, t: Ticks) -> Result<Preview> {
        let k = (WIDE as f64 / size.0.max(size.1) as f64).min(1.0);
        let (w, h) = (((size.0 as f64 * k) as u32).max(2) & !1, ((size.1 as f64 * k) as u32).max(2) & !1);
        let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, CPUAccessFlags: 0, MiscFlags: D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX.0 as u32 };
        let mut texture = None;
        unsafe { gpu.device.CreateTexture2D(&d, None, Some(&mut texture))?; }
        let texture = texture.ok_or(E_FAIL)?;
        let handle = unsafe { texture.cast::<IDXGIResource>()?.GetSharedHandle()? };
        let converter = Converter::new(gpu, size.0, size.1, format, if hdr { Colour::VideoHdr } else { Colour::Video }, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, Colour::Srgb)?;
        let card = (gpu.luid.HighPart as i64) << 32 | gpu.luid.LowPart as i64;
        Ok(Preview { lock: texture.cast()?, texture, converter, until: t + LASTS, next: 0, owed: true, told: ipc::Preview { handle: handle.0 as usize as u64, card, width: w, height: h } })
    }
    pub fn asked(&mut self, t: Ticks) { self.until = t + LASTS; }
    pub fn over(&self, t: Ticks) -> bool { t > self.until }
    /// Never waits: until the window has taken the last one, or for a fifteenth of a second, a new one is owed. `new`: this one was not here before.
    pub fn draw(&mut self, picture: &ID3D11Texture2D, new: bool, t: Ticks) -> Result<()> {
        self.owed |= new;
        if !self.owed || t < self.next { return Ok(()); }
        unsafe {
            // WAIT_TIMEOUT is no error code: it says "not yet" as a success. A window that ended with it in its hands leaves it useless.
            let got = (Interface::vtable(&self.lock).AcquireSync)(self.lock.as_raw(), PREVIEW_TAKEN, 0);
            if got.0 == WAIT_ABANDONED.0 as i32 { return Err(E_FAIL.into()); }
            if got.0 != 0 { return if got.is_err() { got.ok() } else { Ok(()) }; }
            let drawn = self.converter.convert(picture, None, &self.texture);
            self.lock.ReleaseSync(PREVIEW_NEW)?;
            (self.next, self.owed) = (t + EVERY, false);
            drawn
        }
    }
}
