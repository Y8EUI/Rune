//! Direct3D 11, as little of it as the compositor needs: shaders compiled once and kept, targets used again, one quad a draw.
use rune_media::Gpu;
use std::collections::HashMap;
use std::sync::Arc;
use windows::Win32::Foundation::{E_FAIL, HANDLE};
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::IDXGIResource;
use windows::core::{Interface, PCSTR, Result, s};

const SOURCE: &str = include_str!("picture.hlsl");
/// Colours between passes: ten bits each, so that steps on steps do not band.
pub const WORK: DXGI_FORMAT = DXGI_FORMAT_R10G10B10A2_UNORM;
pub const BGRA: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;

/// A texture that is drawn on and then read.
pub struct Target {
    pub texture: ID3D11Texture2D,
    pub rtv: ID3D11RenderTargetView,
    pub srv: ID3D11ShaderResourceView,
    pub width: u32,
    pub height: u32,
    pub format: DXGI_FORMAT,
}
// Views and textures are free-threaded; only the context is not, and that one is behind its lock.
unsafe impl Send for Target {}
unsafe impl Sync for Target {}
impl Target {
    /// `shared`: another device on the same card may open it (see [`Target::handle`]).
    pub fn new(gpu: &Gpu, width: u32, height: u32, format: DXGI_FORMAT, shared: bool) -> Result<Target> {
        let desc = D3D11_TEXTURE2D_DESC { Width: width.max(1), Height: height.max(1), MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32, CPUAccessFlags: 0, MiscFlags: if shared { D3D11_RESOURCE_MISC_SHARED.0 as u32 } else { 0 } };
        unsafe {
            let (mut t, mut rtv, mut srv) = (None, None, None);
            gpu.device.CreateTexture2D(&desc, None, Some(&mut t))?;
            let texture: ID3D11Texture2D = t.ok_or(E_FAIL)?;
            gpu.device.CreateRenderTargetView(&texture, None, Some(&mut rtv))?;
            gpu.device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
            Ok(Target { texture, rtv: rtv.ok_or(E_FAIL)?, srv: srv.ok_or(E_FAIL)?, width: desc.Width, height: desc.Height, format })
        }
    }
    /// For `ID3D11Device::OpenSharedResource` on another device.
    pub fn handle(&self) -> Result<HANDLE> { unsafe { self.texture.cast::<IDXGIResource>()?.GetSharedHandle() } }
    /// Its pixels (BGRA targets), rows from the top. Waits for the card.
    pub fn pixels(&self, gpu: &Gpu) -> Result<Vec<u8>> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            self.texture.GetDesc(&mut desc);
            (desc.Usage, desc.BindFlags, desc.CPUAccessFlags, desc.MiscFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32, 0);
            let mut t = None;
            gpu.device.CreateTexture2D(&desc, None, Some(&mut t))?;
            let t: ID3D11Texture2D = t.ok_or(E_FAIL)?;
            gpu.context.CopyResource(&t, &self.texture);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context.Map(&t, 0, D3D11_MAP_READ, 0, Some(&mut m))?;
            let row = self.width as usize * 4;
            let mut out = Vec::with_capacity(row * self.height as usize);
            for y in 0..self.height as usize { out.extend_from_slice(std::slice::from_raw_parts((m.pData as *const u8).add(y * m.RowPitch as usize), row)); }
            gpu.context.Unmap(&t, 0);
            Ok(out)
        }
    }
}

/// The shader's constants, in its order.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Draw {
    pub place: [[f32; 4]; 2],
    pub tex: [[f32; 4]; 2],
    pub bounds: [f32; 4],
    pub size: [f32; 4],
    pub kind: [f32; 4],
    pub yuv: [f32; 4],
    pub a: [f32; 4],
    pub b: [f32; 4],
    pub c: [f32; 4],
    pub d: [f32; 4],
    pub ops: [[f32; 4]; 24],
}
impl Default for Draw {
    /// The whole texture over the whole target.
    fn default() -> Self {
        Draw { place: [[2., 0., -1., 0.], [0., -2., 1., 0.]], tex: [[1., 0., 0., 0.], [0., 1., 0., 0.]], bounds: [0., 0., 1., 1.], size: [1.; 4], kind: [0., 1., 0., 0.],
            yuv: [0.2126, 0.0722, 0., 0.], a: [0.; 4], b: [0.; 4], c: [0.; 4], d: [0., 0., 0., -1.], ops: [[0.; 4]; 24] }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Pass { Picture, Filter, Small, Soft, Mix, Layer, LayerMultiply, LayerOverlay, Box }
impl Pass {
    #[cfg(test)]
    pub const ALL: [Pass; 9] = [Pass::Picture, Pass::Filter, Pass::Small, Pass::Soft, Pass::Mix, Pass::Layer, Pass::LayerMultiply, Pass::LayerOverlay, Pass::Box];
    pub fn name(self) -> &'static str {
        match self {
            Pass::Picture => "Picture", Pass::Filter => "Filter", Pass::Small => "Small", Pass::Soft => "Soft", Pass::Mix => "Mix", Pass::Layer => "Layer",
            Pass::LayerMultiply => "LayerMultiply", Pass::LayerOverlay => "LayerOverlay", Pass::Box => "Box",
        }
    }
}
/// How a pass's colours (alpha multiplied in) meet what is there.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Over { Replace, Cover, Screen, Add, Multiply }

pub struct Card {
    pub gpu: Arc<Gpu>,
    vertex: ID3D11VertexShader,
    pixel: HashMap<Pass, ID3D11PixelShader>,
    sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,
    blends: [ID3D11BlendState; 5],
    constants: ID3D11Buffer,
    /// Work targets: one is free while only this list holds it.
    targets: Vec<(Arc<Target>, u64)>,
    now: u64,
}

fn fnv(parts: &[&[u8]]) -> u64 { parts.iter().flat_map(|p| p.iter()).fold(0xcbf29ce484222325, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3)) }

/// The shader's byte code: kept on the disk after the first time, so the compiler (a 4 MB library) is hardly ever loaded.
pub(super) fn compiled(entry: &str, profile: &str) -> Result<Vec<u8>> {
    let folder = rune_core::paths::local().join("Shaders");
    let file = folder.join(format!("{entry}-{:016x}.cso", fnv(&[SOURCE.as_bytes(), entry.as_bytes(), profile.as_bytes()])));
    if let Ok(b) = std::fs::read(&file) && b.starts_with(b"DXBC") && b.len() > 32 && u32::from_le_bytes([b[24], b[25], b[26], b[27]]) as usize == b.len() { return Ok(b); }
    let code = fresh(entry, profile)?;
    if std::fs::create_dir_all(&folder).is_ok() { let _ = std::fs::write(&file, &code); }
    Ok(code)
}
pub(super) fn fresh(entry: &str, profile: &str) -> Result<Vec<u8>> {
    use windows::Win32::System::LibraryLoader::*;
    type Compile = unsafe extern "system" fn(*const u8, usize, PCSTR, *const u8, *const u8, PCSTR, PCSTR, u32, u32, *mut Option<ID3DBlob>, *mut Option<ID3DBlob>) -> windows::core::HRESULT;
    let bytes = |b: &ID3DBlob| unsafe { std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec() };
    let c = |s: &str| [s.as_bytes(), &[0]].concat();
    unsafe {
        let lib = LoadLibraryExW(windows::core::w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let f: Compile = std::mem::transmute(GetProcAddress(lib, s!("D3DCompile")).ok_or(E_FAIL)?);
        let (mut code, mut errors) = (None, None);
        const OPTIMIZE_3: u32 = 1 << 15;
        let made = f(SOURCE.as_ptr(), SOURCE.len(), s!("picture.hlsl"), std::ptr::null(), std::ptr::null(), PCSTR(c(entry).as_ptr()), PCSTR(c(profile).as_ptr()), OPTIMIZE_3, 0, &mut code, &mut errors);
        if let (Err(_), Some(e)) = (made.ok(), &errors) { rune_core::warn!("shader {entry}: {}", String::from_utf8_lossy(&bytes(e))); }
        let out = made.ok().and_then(|_| code.as_ref().map(bytes).ok_or(E_FAIL.into()));
        drop((code, errors));
        let _ = windows::Win32::Foundation::FreeLibrary(lib);
        out
    }
}

impl Card {
    pub fn new(gpu: &Arc<Gpu>) -> Result<Card> {
        let d = &gpu.device;
        unsafe {
            let mut vertex = None;
            d.CreateVertexShader(&compiled("Quad", "vs_4_0")?, None, Some(&mut vertex))?;
            let mut sampler = None;
            d.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
                MaxAnisotropy: 1, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut sampler))?;
            let mut raster = None;
            d.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, DepthClipEnable: true.into(), ..Default::default() }, Some(&mut raster))?;
            let blend = |over: Over| -> Result<ID3D11BlendState> {
                let (from, to) = match over {
                    Over::Replace => (D3D11_BLEND_ONE, D3D11_BLEND_ZERO),
                    Over::Cover => (D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA),
                    Over::Screen => (D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_COLOR),
                    Over::Add => (D3D11_BLEND_ONE, D3D11_BLEND_ONE),
                    Over::Multiply => (D3D11_BLEND_ZERO, D3D11_BLEND_SRC_COLOR),
                };
                let mut desc = D3D11_BLEND_DESC::default();
                desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: (over != Over::Replace).into(), SrcBlend: from, DestBlend: to, BlendOp: D3D11_BLEND_OP_ADD,
                    SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_ONE, BlendOpAlpha: D3D11_BLEND_OP_MAX, RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8 };
                let mut b = None;
                d.CreateBlendState(&desc, Some(&mut b))?;
                b.ok_or_else(|| E_FAIL.into())
            };
            let blends = [blend(Over::Replace)?, blend(Over::Cover)?, blend(Over::Screen)?, blend(Over::Add)?, blend(Over::Multiply)?];
            let mut constants = None;
            d.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of::<Draw>() as u32, Usage: D3D11_USAGE_DYNAMIC, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32, ..Default::default() }, None, Some(&mut constants))?;
            Ok(Card { gpu: gpu.clone(), vertex: vertex.ok_or(E_FAIL)?, pixel: HashMap::new(), sampler: sampler.ok_or(E_FAIL)?, raster: raster.ok_or(E_FAIL)?, blends, constants: constants.ok_or(E_FAIL)?, targets: vec![], now: 0 })
        }
    }

    /// Keeps the context for one frame: no other thread's calls come between this one's.
    pub fn enter(&mut self) -> Entered {
        self.now += 1;
        let now = self.now;
        // What the last couple of seconds did not need goes back to the card.
        self.targets.retain(|(t, used)| now - used < 120 || Arc::strong_count(t) > 1);
        let lock = self.gpu.context.cast::<ID3D11Multithread>().ok();
        if let Some(l) = &lock { unsafe { l.Enter() } }
        Entered(lock)
    }

    pub fn work(&mut self, width: u32, height: u32, format: DXGI_FORMAT) -> Result<Arc<Target>> {
        let now = self.now;
        if let Some((t, used)) = self.targets.iter_mut().find(|(t, _)| Arc::strong_count(t) == 1 && t.width == width && t.height == height && t.format == format) {
            *used = now;
            return Ok(t.clone());
        }
        let t = Arc::new(Target::new(&self.gpu, width, height, format, false)?);
        self.targets.push((t.clone(), now));
        Ok(t)
    }
    pub fn forget(&mut self) { self.targets.clear(); }

    pub fn clear(&self, to: &Target, c: [f32; 4]) { unsafe { self.gpu.context.ClearRenderTargetView(&to.rtv, &c) } }

    /// One quad. `area`: only this part of the target (left, top, right, bottom).
    pub fn draw(&mut self, pass: Pass, over: Over, to: &Target, draw: &Draw, textures: [Option<&ID3D11ShaderResourceView>; 3]) -> Result<()> {
        if !self.pixel.contains_key(&pass) {
            let mut p = None;
            unsafe { self.gpu.device.CreatePixelShader(&compiled(pass.name(), "ps_4_0")?, None, Some(&mut p))?; }
            self.pixel.insert(pass, p.ok_or(E_FAIL)?);
        }
        let c = &self.gpu.context;
        unsafe {
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&self.constants, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut m))?;
            std::ptr::copy_nonoverlapping(draw, m.pData as *mut Draw, 1);
            c.Unmap(&self.constants, 0);
            let none = [None, None, None];
            c.PSSetShaderResources(0, Some(&none)); // a target may still be bound as a picture
            c.OMSetRenderTargets(Some(&[Some(to.rtv.clone())]), None);
            c.OMSetBlendState(&self.blends[over as usize], None, u32::MAX);
            c.OMSetDepthStencilState(None, 0);
            c.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0., TopLeftY: 0., Width: to.width as f32, Height: to.height as f32, MinDepth: 0., MaxDepth: 1. }]));
            c.RSSetState(&self.raster);
            c.IASetInputLayout(None);
            c.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            c.VSSetShader(&self.vertex, None);
            c.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.GSSetShader(None, None);
            c.HSSetShader(None, None);
            c.DSSetShader(None, None);
            c.PSSetShader(&self.pixel[&pass], None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            c.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            c.PSSetShaderResources(0, Some(&textures.map(|t| t.cloned())));
            c.Draw(4, 0);
            c.PSSetShaderResources(0, Some(&none));
            c.OMSetRenderTargets(None, None);
        }
        Ok(())
    }
}
pub struct Entered(Option<ID3D11Multithread>);
impl Drop for Entered { fn drop(&mut self) { if let Some(l) = &self.0 { unsafe { l.Leave() } } } }
