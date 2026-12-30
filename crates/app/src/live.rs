//! What the recorder records now: its picture on the card, copied for this window when there is a new one.
use crate::engine_link::EngineLink;
use rune_core::info;
use rune_core::ipc::{PREVIEW_NEW, PREVIEW_TAKEN, Preview};
use rune_uikit::Texture;
use std::rc::Rc;
use windows::Win32::Foundation::{E_FAIL, HANDLE};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIKeyedMutex};
use windows::core::{Interface, Result};

struct Open { of: Preview, shared: ID3D11Texture2D, lock: IDXGIKeyedMutex, own: ID3D11Texture2D, context: ID3D11DeviceContext }
impl Open {
    /// Copies the picture that waits; false: there is none newer than the last.
    fn take(&self) -> bool {
        unsafe {
            // WAIT_TIMEOUT is no error code: only 0 is "yours".
            if (Interface::vtable(&self.lock).AcquireSync)(self.lock.as_raw(), PREVIEW_NEW, 0).0 != 0 { return false; }
            self.context.CopyResource(&self.own, &self.shared);
            let _ = self.lock.ReleaseSync(PREVIEW_TAKEN);
        }
        true
    }
}
#[derive(Default)]
pub struct Live { open: Option<Rc<Open>>, /** This one could not be opened: not tried again and again. */ refused: Option<Preview>, epoch: u64 }
impl Live {
    /// The newest picture; None: there is none that this window's card can show.
    pub fn picture(&mut self, device: Option<&ID3D11Device>, epoch: u64, told: Option<Preview>) -> Option<Texture> {
        if self.epoch != epoch { *self = Live { epoch, ..Default::default() }; }
        let Some(p) = told else { self.open = None; return None };
        if self.open.as_ref().is_none_or(|o| o.of != p) {
            self.open = None;
            if self.refused == Some(p) { return None; }
            match open(device?, p) { Ok(o) => self.open = Some(Rc::new(o)), Err(e) => { info!("live picture: {e}"); self.refused = Some(p); return None; } }
        }
        let o = self.open.as_ref()?;
        o.take();
        Some(Texture { texture: o.own.clone(), slice: 0, serial: 0, hdr: false })
    }
    /// For `Ui::live`: brings the picture's texture up to date between two frames of the page, and says whether it changed.
    pub fn watch(&self, engine: &EngineLink) -> impl Fn() -> bool + use<> {
        let (open, wanted) = (self.open.clone(), engine.preview_wanted());
        move || { wanted(); open.as_ref().is_some_and(|o| o.take()) }
    }
}
fn open(device: &ID3D11Device, p: Preview) -> Result<Open> {
    unsafe {
        let card = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?.AdapterLuid;
        // A texture is shared on its own card only.
        if (card.HighPart as i64) << 32 | card.LowPart as i64 != p.card { return Err(E_FAIL.into()); }
        let mut shared: Option<ID3D11Texture2D> = None;
        device.OpenSharedResource(HANDLE(p.handle as usize as _), &mut shared)?;
        let shared = shared.ok_or(E_FAIL)?;
        let mut d = D3D11_TEXTURE2D_DESC::default();
        shared.GetDesc(&mut d);
        d.MiscFlags = 0;
        let mut own = None;
        device.CreateTexture2D(&d, None, Some(&mut own))?;
        let o = Open { of: p, lock: shared.cast()?, shared, own: own.ok_or(E_FAIL)?, context: device.GetImmediateContext()? };
        // One that was taken already (by this page a moment ago) may be the last for long: a still screen brings no other.
        if !o.take() && (Interface::vtable(&o.lock).AcquireSync)(o.lock.as_raw(), PREVIEW_TAKEN, 4).0 == 0 {
            o.context.CopyResource(&o.own, &o.shared);
            let _ = o.lock.ReleaseSync(PREVIEW_TAKEN);
        }
        Ok(o)
    }
}

/// Something to look at in a picture of the page.
#[cfg(debug_assertions)]
pub fn made_up(device: &ID3D11Device) -> Option<Texture> {
    use windows::Win32::Graphics::Dxgi::Common::*;
    // RUNE_LIVE names a picture, or anything else for a pattern.
    let own = std::env::var_os("RUNE_LIVE").and_then(|f| rune_uikit::decode(std::path::Path::new(&f), 1920).ok());
    let (w, h, px) = match own {
        Some(p) => (p.w, p.h, p.bgra),
        None => (640u32, 360u32, (0..360u32).flat_map(|y| (0..640u32).flat_map(move |x| [(x / 4) as u8, (y / 2) as u8, if (x / 40 + y / 40) % 2 == 0 { 120 } else { 70 }, 255])).collect()),
    };
    let d = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32, ..Default::default() };
    let mut t = None;
    unsafe { device.CreateTexture2D(&d, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: w * 4, SysMemSlicePitch: 0 }), Some(&mut t)).ok()?; }
    Some(Texture { texture: t?, slice: 0, serial: 0, hdr: false })
}
