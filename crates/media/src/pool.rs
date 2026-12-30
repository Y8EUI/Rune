use std::collections::VecDeque;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, Weak};
use crate::Gpu;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_P010};
use windows::core::Result;

struct Pool { gpu: Arc<Gpu>, width: u32, height: u32, format: DXGI_FORMAT, max: usize, state: Mutex<State> }
#[derive(Default)]
struct State { free: VecDeque<ID3D11Texture2D>, made: usize }

struct Lease { texture: ManuallyDrop<ID3D11Texture2D>, pool: Weak<Pool> }
impl Drop for Lease {
    fn drop(&mut self) {
        let texture = unsafe { ManuallyDrop::take(&mut self.texture) };
        if let Some(pool) = self.pool.upgrade() { pool.state.lock().unwrap_or_else(|e| e.into_inner()).free.push_back(texture); }
    }
}
/// A texture of a pool; back in it when the last clone is dropped (the encoder keeps one while it reads it).
#[derive(Clone)]
pub struct PoolTexture(Arc<Lease>);
impl std::ops::Deref for PoolTexture { type Target = ID3D11Texture2D; fn deref(&self) -> &ID3D11Texture2D { &self.0.texture } }

impl PoolTexture {
    /// Someone else still holds it: an encoder that has not read it to the end.
    pub fn in_use(&self) -> bool { Arc::strong_count(&self.0) > 1 }
}

/// Render-target textures of one size and format, made as needed up to `max` and used again. An encoder may hold some
/// eight at a time (its own depth, its B pictures and the few waiting in line): give it 16.
pub struct TexturePool(Arc<Pool>);
impl TexturePool {
    pub fn new(gpu: &Arc<Gpu>, width: u32, height: u32, format: DXGI_FORMAT, max: usize) -> TexturePool {
        TexturePool(Arc::new(Pool { gpu: gpu.clone(), width, height, format, max, state: Mutex::default() }))
    }
    /// Ok(None): all `max` are in use.
    pub fn get(&self) -> Result<Option<PoolTexture>> {
        let p = &self.0;
        let mut s = p.state.lock().unwrap_or_else(|e| e.into_inner());
        let texture = match s.free.pop_front() { // the one let go longest ago: whoever read it last is surely done
            Some(t) => t,
            None if s.made >= p.max => return Ok(None),
            None => {
                let make = |bind: D3D11_BIND_FLAG| p.gpu.texture(p.width, p.height, p.format, D3D11_USAGE_DEFAULT, bind.0 as u32, 0, None);
                let (target, shown, encoder) = (D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VIDEO_ENCODER);
                // Target: the video processor writes it. Encoder: AMD's and Intel's ask for it. Not every driver gives video formats a shader view.
                let wishes: &[D3D11_BIND_FLAG] = if matches!(p.format, DXGI_FORMAT_NV12 | DXGI_FORMAT_P010) { &[target | shown | encoder, target | encoder, target | shown, target] } else { &[target | shown, target] };
                let mut made = Err(E_INVALIDARG.into());
                for &w in wishes { made = make(w); if made.is_ok() { break; } }
                let t = made.inspect_err(|e| rune_core::warn!("no texture {}x{} of format {}: {e}", p.width, p.height, p.format.0))?;
                s.made += 1;
                t
            }
        };
        Ok(Some(PoolTexture(Arc::new(Lease { texture: ManuallyDrop::new(texture), pool: Arc::downgrade(p) }))))
    }
}

/// What an encoder takes: a pool's texture (held until read) or any other (its owner must not draw on it again).
#[derive(Clone)]
pub enum Picture { Pool(PoolTexture), Raw(ID3D11Texture2D) }
impl std::ops::Deref for Picture {
    type Target = ID3D11Texture2D;
    fn deref(&self) -> &ID3D11Texture2D { match self { Picture::Pool(t) => t, Picture::Raw(t) => t } }
}
impl From<&PoolTexture> for Picture { fn from(t: &PoolTexture) -> Self { Picture::Pool(t.clone()) } }
impl From<PoolTexture> for Picture { fn from(t: PoolTexture) -> Self { Picture::Pool(t) } }
impl From<&ID3D11Texture2D> for Picture { fn from(t: &ID3D11Texture2D) -> Self { Picture::Raw(t.clone()) } }
