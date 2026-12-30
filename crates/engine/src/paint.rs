//! The pointer, the camera and stronger colours put on the finished video picture, on the card. The shaders are built the first time one is
//! needed, with Windows's own compiler, and kept for the run.
use crate::capture::PointerImage;
use rune_core::settings::CameraKey;
use rune_media::Gpu;
use std::cell::RefCell;
use std::sync::{Arc, OnceLock};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::System::LibraryLoader::*;
use windows::core::*;

type Compile = unsafe extern "system" fn(*const u8, usize, PCSTR, *const core::ffi::c_void, *mut core::ffi::c_void, PCSTR, PCSTR, u32, u32, *mut *mut core::ffi::c_void, *mut *mut core::ffi::c_void) -> HRESULT;
const ENTRIES: [(PCSTR, PCSTR); 6] = [(s!("vs"), s!("vs_4_0")), (s!("pointer_y"), s!("ps_4_0")), (s!("pointer_c"), s!("ps_4_0")), (s!("camera_y"), s!("ps_4_0")), (s!("camera_c"), s!("ps_4_0")), (s!("flat_colour"), s!("ps_4_0"))];

fn code() -> Result<&'static [Vec<u8>]> {
    static CODE: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    if let Some(c) = CODE.get() { return Ok(c); }
    let source = include_str!("paint.hlsl");
    let made = unsafe {
        let m = LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let compile: Option<Compile> = GetProcAddress(m, s!("D3DCompile")).map(|f| std::mem::transmute(f));
        let all: Result<Vec<Vec<u8>>> = compile.ok_or_else(|| Error::from(E_NOINTERFACE)).and_then(|compile| ENTRIES.iter().map(|(entry, target)| {
            let (mut out, mut errors) = (std::ptr::null_mut(), std::ptr::null_mut());
            let hr = compile(source.as_ptr(), source.len(), s!("paint"), std::ptr::null(), std::ptr::null_mut(), *entry, *target, 1 << 15, 0, &mut out, &mut errors);
            let bytes = |b: ID3DBlob| std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec();
            let errors = (!errors.is_null()).then(|| bytes(ID3DBlob::from_raw(errors)));
            if hr.is_err() { rune_core::warn!("shader: {}", String::from_utf8_lossy(&errors.unwrap_or_default())); return Err(hr.into()); }
            Ok(bytes(ID3DBlob::from_raw(out)))
        }).collect());
        let _ = FreeLibrary(m);
        all?
    };
    Ok(CODE.get_or_init(|| made))
}

fn some<T>(t: Option<T>) -> Result<T> { t.ok_or_else(|| E_FAIL.into()) }

/// How the camera is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraLook { pub round: bool, pub key: Option<CameraKey> }

#[repr(C)]
#[derive(Default)]
struct Constants { place: [f32; 4], from: [f32; 4], how: [f32; 4], key: [f32; 4], size: [f32; 4] }

pub struct Painter {
    gpu: Arc<Gpu>, size: (u32, u32), hdr: bool, white: f32, vs: ID3D11VertexShader, ps: [ID3D11PixelShader; 5], constants: ID3D11Buffer, blend: ID3D11BlendState, sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState, less: ID3D11BlendState, more: ID3D11BlendState, pointer: Option<(u32, ID3D11ShaderResourceView, u32, u32)>,
    /// The pictures' planes as targets; a view keeps its texture, so an address stays one texture's.
    targets: RefCell<Vec<((usize, u32), ID3D11RenderTargetView)>>,
}
impl Painter {
    /// For video pictures of this size; `hdr`: P010 in BT.2020 PQ, else NV12 in BT.709.
    pub fn new(gpu: &Arc<Gpu>, size: (u32, u32), hdr: bool, white: f32) -> Result<Painter> {
        let c = code()?;
        unsafe {
            let d = &gpu.device;
            let mut vs = None;
            d.CreateVertexShader(&c[0], None, Some(&mut vs))?;
            let ps = |i: usize| { let mut p = None; d.CreatePixelShader(&c[i], None, Some(&mut p))?; some(p) };
            let mut constants = None;
            d.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: size_of::<Constants>() as u32, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut constants))?;
            let blend = |source, old, op| {
                let mut desc = D3D11_BLEND_DESC::default();
                desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC { BlendEnable: true.into(), SrcBlend: source, DestBlend: old, BlendOp: op,
                    SrcBlendAlpha: D3D11_BLEND_ONE, DestBlendAlpha: D3D11_BLEND_ZERO, BlendOpAlpha: D3D11_BLEND_OP_ADD, RenderTargetWriteMask: 15 };
                let mut b = None;
                d.CreateBlendState(&desc, Some(&mut b))?;
                some(b)
            };
            let (less, more) = (blend(D3D11_BLEND_ONE, D3D11_BLEND_ONE, D3D11_BLEND_OP_REV_SUBTRACT)?, blend(D3D11_BLEND_DEST_COLOR, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD)?);
            let blend = blend(D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_OP_ADD)?;
            let mut sampler = None;
            d.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, MaxLOD: f32::MAX, ..Default::default() }, Some(&mut sampler))?;
            let mut raster = None;
            d.CreateRasterizerState(&D3D11_RASTERIZER_DESC { FillMode: D3D11_FILL_SOLID, CullMode: D3D11_CULL_NONE, ..Default::default() }, Some(&mut raster))?;
            Ok(Painter { gpu: gpu.clone(), size, hdr, white, vs: some(vs)?, ps: [ps(1)?, ps(2)?, ps(3)?, ps(4)?, ps(5)?], constants: some(constants)?, blend, less, more, sampler: some(sampler)?, raster: some(raster)?, pointer: None, targets: RefCell::default() })
        }
    }
    /// `to`: left, top, width, height on the picture; `version` counts the images.
    pub fn pointer(&mut self, picture: &ID3D11Texture2D, image: &PointerImage, version: u32, to: (f32, f32, f32, f32)) -> Result<()> {
        if self.pointer.as_ref().is_none_or(|p| p.0 != version) {
            let d = D3D11_TEXTURE2D_DESC { Width: image.width, Height: image.height, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
            let init = D3D11_SUBRESOURCE_DATA { pSysMem: image.pixels.as_ptr() as _, SysMemPitch: image.width * 4, SysMemSlicePitch: 0 };
            let (mut t, mut v) = (None, None);
            unsafe {
                self.gpu.device.CreateTexture2D(&d, Some(&init), Some(&mut t))?;
                self.gpu.device.CreateShaderResourceView(&some(t)?, None, Some(&mut v))?;
            }
            self.pointer = Some((version, some(v)?, image.width, image.height));
        }
        let Some((_, view, ..)) = &self.pointer else { return Ok(()) };
        let view = view.clone();
        self.draw(picture, &[Some(view)], 0, to, [0.0, 0.0, 1.0, 1.0], false, None)
    }
    /// `views`: the camera's brightness and colour; `from`: its part to show (0..1).
    pub fn camera(&mut self, picture: &ID3D11Texture2D, views: &[Option<ID3D11ShaderResourceView>; 2], from: [f32; 4], to: (f32, f32, f32, f32), look: CameraLook) -> Result<()> {
        self.draw(picture, views, 2, to, from, look.round, look.key)
    }
    /// Stronger colours (0: as they are, 1: twice): Cb and Cr moved away from grey, c + (c - grey) k, in two passes over the
    /// small colour plane, first taking grey k / (1 + k) away and then adding k times what is left.
    pub fn saturate(&self, picture: &ID3D11Texture2D, k: f32) -> Result<()> {
        let grey = if self.hdr { 512.0 * 64.0 / 65535.0 } else { 128.0 / 255.0 };
        let mut c = Constants { place: [-1.0, 1.0, 1.0, -1.0], key: [grey * k / (1.0 + k); 4], ..Default::default() };
        self.run(&c, picture, &[(&self.ps[4], &self.less, 1)], &[])?;
        c.key = [k; 4];
        self.run(&c, picture, &[(&self.ps[4], &self.more, 1)], &[])
    }
    #[allow(clippy::too_many_arguments)]
    fn draw(&self, picture: &ID3D11Texture2D, views: &[Option<ID3D11ShaderResourceView>], first: usize, to: (f32, f32, f32, f32), from: [f32; 4], round: bool, key: Option<CameraKey>) -> Result<()> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let (x, y, cw, ch) = to;
        let c = Constants {
            place: [x / w * 2.0 - 1.0, 1.0 - y / h * 2.0, (x + cw) / w * 2.0 - 1.0, 1.0 - (y + ch) / h * 2.0], from,
            how: [round as u8 as f32, key.is_some() as u8 as f32, self.hdr as u8 as f32, self.white],
            // Each colour's own place in Cb, Cr.
            key: match key { Some(CameraKey::Blue) => [0.939, 0.460, 0.40, 0.08], Some(CameraKey::Magenta) => [0.841, 0.901, 0.40, 0.08], _ => [0.167, 0.098, 0.40, 0.08] },
            size: [cw, ch, 0.1, 0.0],
        };
        self.run(&c, picture, &[(&self.ps[first], &self.blend, 0), (&self.ps[first + 1], &self.blend, 1)], views)
    }
    fn target(&self, picture: &ID3D11Texture2D, plane: u32) -> Result<ID3D11RenderTargetView> {
        /// Two for each texture of a pool.
        const MOST: usize = 40;
        let (key, mut all) = ((picture.as_raw() as usize, plane), self.targets.borrow_mut());
        if let Some(t) = all.iter().find(|t| t.0 == key) { return Ok(t.1.clone()); }
        let format = match (self.hdr, plane) { (true, 0) => DXGI_FORMAT_R16_UNORM, (true, _) => DXGI_FORMAT_R16G16_UNORM, (false, 0) => DXGI_FORMAT_R8_UNORM, _ => DXGI_FORMAT_R8G8_UNORM };
        let d = D3D11_RENDER_TARGET_VIEW_DESC { Format: format, ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D, Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 } } };
        let mut t = None;
        unsafe { self.gpu.device.CreateRenderTargetView(picture, Some(&d), Some(&mut t))?; }
        let t = some(t)?;
        if all.len() >= MOST { all.remove(0); }
        all.push((key, t.clone()));
        Ok(t)
    }
    /// Draws the constants' place with each pass's shader and blending on its plane: 0 the brightness, 1 the colour.
    fn run(&self, c: &Constants, picture: &ID3D11Texture2D, passes: &[(&ID3D11PixelShader, &ID3D11BlendState, u32)], views: &[Option<ID3D11ShaderResourceView>]) -> Result<()> {
        unsafe {
            let mut targets: [Option<ID3D11RenderTargetView>; 2] = [None, None];
            for p in passes { targets[p.2 as usize] = Some(self.target(picture, p.2)?); }
            let x = &self.gpu.context;
            // The encoder's thread uses the same context: the whole drawing goes as one.
            let guard: Option<ID3D11Multithread> = x.cast().ok();
            if let Some(g) = &guard { g.Enter(); }
            x.UpdateSubresource(&self.constants, 0, None, c as *const _ as _, 0, 0);
            x.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            x.IASetInputLayout(None);
            x.VSSetShader(&self.vs, None);
            x.VSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            x.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            x.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            if !views.is_empty() { x.PSSetShaderResources(0, Some(views)); }
            x.RSSetState(&self.raster);
            for p in passes {
                let Some(target) = &targets[p.2 as usize] else { continue };
                let k = 1.0 + p.2 as f32;
                x.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: self.size.0 as f32 / k, Height: self.size.1 as f32 / k, MaxDepth: 1.0, ..Default::default() }]));
                x.OMSetBlendState(p.1, None, u32::MAX);
                x.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
                x.PSSetShader(p.0, None);
                x.Draw(4, 0);
            }
            x.OMSetRenderTargets(None, None);
            x.PSSetShaderResources(0, Some(&[None, None]));
            if let Some(g) = &guard { g.Leave(); }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// The colour plane alone: a real video texture needs a driver for it, which Wine's is not.
    #[test]
    fn colours_move_away_from_grey() {
        let gpu = Gpu::new(None).unwrap();
        let p = Painter::new(&gpu, (16, 8), false, 200.0).unwrap();
        let px = [128u8, 128, 138, 108, 250, 4].repeat(16);
        let mut d = D3D11_TEXTURE2D_DESC { Width: 8, Height: 4, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8G8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32, ..Default::default() };
        unsafe {
            let (mut t, mut r) = (None, None);
            gpu.device.CreateTexture2D(&d, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: px.as_ptr() as _, SysMemPitch: 16, SysMemSlicePitch: 0 }), Some(&mut t)).unwrap();
            let t = t.unwrap();
            p.saturate(&t, 0.5).unwrap();
            (d.Usage, d.BindFlags, d.CPUAccessFlags) = (D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ.0 as u32);
            gpu.device.CreateTexture2D(&d, None, Some(&mut r)).unwrap();
            let r = r.unwrap();
            gpu.context.CopyResource(&r, &t);
            let mut m = D3D11_MAPPED_SUBRESOURCE::default();
            gpu.context.Map(&r, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let got = std::slice::from_raw_parts(m.pData as *const u8, 6);
            for (g, want) in got.iter().zip([128i32, 128, 143, 98, 255, 0]) { assert!((*g as i32 - want).abs() <= 1, "{got:?}"); }
        }
    }
}
