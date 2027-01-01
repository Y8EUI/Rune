use std::sync::{Arc, Mutex, Weak};
use windows::Win32::Foundation::{E_FAIL, HMODULE, LUID};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIAdapter1, IDXGIDevice};
use windows::Win32::Media::MediaFoundation::{IMFDXGIDeviceManager, MFCreateDXGIDeviceManager};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{Interface, Result, s, w};

/// One Direct3D 11 device, shared by capture, conversion and encoders.
pub struct Gpu {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub manager: IMFDXGIDeviceManager,
    pub luid: LUID,
    /// PCI vendor: 0x10DE NVIDIA, 0x1002 AMD, 0x8086 Intel.
    pub vendor: u32,
    pub name: String,
    /// The video processor makes video colours to the number (found out once; false: the shader does it).
    pub(crate) exact: std::sync::OnceLock<bool>,
}
// The device is made multithread-protected; the manager is made for sharing between threads.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

impl Gpu {
    /// A device on `adapter` (None: Windows's first), able to run video, safe to use from several threads.
    pub fn new(adapter: Option<&IDXGIAdapter1>) -> Result<Arc<Gpu>> {
        unsafe {
            let made = match adapter {
                Some(a) => {
                    let a: IDXGIAdapter = a.cast()?;
                    create(Some(&a), D3D_DRIVER_TYPE_UNKNOWN)?
                }
                None => create(None, D3D_DRIVER_TYPE_HARDWARE).or_else(|_| create(None, D3D_DRIVER_TYPE_WARP))?,
            };
            let (device, context) = made;
            Gpu::with(device, context)
        }
    }
    /// The card's one device for everything that records at the same time: the driver sets well over a hundred megabytes aside for
    /// each, and every screen has a session of its own. Gone with the last that uses it; one that was lost is not given out again.
    pub fn shared(adapter: Option<&IDXGIAdapter1>) -> Result<Arc<Gpu>> {
        static ONE: Mutex<Weak<Gpu>> = Mutex::new(Weak::new());
        let card = adapter.and_then(|a| unsafe { a.GetDesc1() }.ok()).map(|d| (d.AdapterLuid.LowPart, d.AdapterLuid.HighPart));
        let mut one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(g) = one.upgrade() && card == Some((g.luid.LowPart, g.luid.HighPart)) && g.check().is_ok() { return Ok(g); }
        let g = Gpu::new(adapter)?;
        *one = Arc::downgrade(&g);
        Ok(g)
    }
    /// The same over a device that is there already (a window's: what is decoded can be drawn without a copy).
    pub fn of(device: &ID3D11Device) -> Result<Arc<Gpu>> { unsafe { Gpu::with(device.clone(), device.GetImmediateContext()?) } }
    fn with(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Arc<Gpu>> {
        unsafe {
            let _ = context.cast::<ID3D11Multithread>()?.SetMultithreadProtected(true);
            let desc = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetDesc()?;
            let (mut token, mut manager) = (0, None);
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.ok_or(E_FAIL)?;
            manager.ResetDevice(&device, token)?;
            Ok(Arc::new(Gpu { device, context, manager, luid: desc.AdapterLuid, vendor: desc.VendorId, name: rune_win::from_wide(&desc.Description).trim().to_string(), exact: Default::default() }))
        }
    }
    /// The engine's: keeps capture smooth while a game fills the card.
    pub fn raise_priority(&self) {
        unsafe {
            // Windows only lets the process class through with the right to raise priorities; the thread's always.
            if let Some(f) = GetModuleHandleW(w!("gdi32.dll")).ok().and_then(|m| GetProcAddress(m, s!("D3DKMTSetProcessSchedulingPriorityClass"))) {
                let set: unsafe extern "system" fn(isize, i32) -> i32 = std::mem::transmute(f);
                const HIGH: i32 = 4;
                let status = set(GetCurrentProcess().0 as isize, HIGH);
                if status < 0 { rune_core::info!("GPU process priority not raised: 0x{status:08X}"); }
            }
            if let Ok(d) = self.device.cast::<IDXGIDevice>() && let Err(e) = d.SetGPUThreadPriority(7) { rune_core::info!("GPU thread priority not raised: {e}"); }
        }
    }
    /// Err: the device is gone (driver reset, card removed); make a new `Gpu`.
    pub fn check(&self) -> Result<()> { unsafe { self.device.GetDeviceRemovedReason() } }

    /// The same picture in a texture of its own.
    pub(crate) fn copy_of(&self, t: &ID3D11Texture2D) -> Result<ID3D11Texture2D> {
        let (mut d, mut copy) = (D3D11_TEXTURE2D_DESC::default(), None);
        unsafe {
            t.GetDesc(&mut d);
            self.device.CreateTexture2D(&d, None, Some(&mut copy))?;
            let copy = copy.ok_or(E_FAIL)?;
            self.context.CopyResource(&copy, t);
            Ok(copy)
        }
    }

    pub(crate) fn texture(&self, width: u32, height: u32, format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT, usage: D3D11_USAGE, bind: u32, cpu: u32, data: Option<(&[u8], u32)>) -> Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC { Width: width, Height: height, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: windows::Win32::Graphics::Dxgi::Common::DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: usage, BindFlags: bind, CPUAccessFlags: cpu, MiscFlags: 0 };
        let init = data.map(|(d, pitch)| D3D11_SUBRESOURCE_DATA { pSysMem: d.as_ptr() as _, SysMemPitch: pitch, SysMemSlicePitch: 0 });
        let mut t = None;
        unsafe { self.device.CreateTexture2D(&desc, init.as_ref().map(|d| d as *const _), Some(&mut t))?; }
        t.ok_or_else(|| E_FAIL.into())
    }
}

unsafe fn create(adapter: Option<&IDXGIAdapter>, kind: D3D_DRIVER_TYPE) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
    let mut last = windows::core::Error::from(E_FAIL);
    // The driver's helper threads and their memory gain nothing at a handful of calls a picture. Without a video engine (a
    // virtual machine, WARP) the device still converts and draws.
    let (video, quiet) = (D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS);
    for more in [video | quiet, video, D3D11_CREATE_DEVICE_FLAG(0)] {
        let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT | more;
        let (mut device, mut context) = (None, None);
        match unsafe { D3D11CreateDevice(adapter, kind, HMODULE::default(), flags, Some(&levels), D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context)) } {
            Ok(()) => if let (Some(d), Some(c)) = (device, context) { return Ok((d, c)); },
            Err(e) => { rune_core::info!("graphics device with flags 0x{:X}: {e}", flags.0); last = e; }
        }
    }
    Err(last)
}
