//! The camera, through Media Foundation on the card. It opens on a thread of its own (a camera takes seconds) and gives its
//! newest picture; one that stays black is asked for smaller pictures, then again every few minutes.
use rune_core::ipc::Named;
use rune_core::settings::{self, CameraLayout, CameraShape};
use rune_core::{info, warn};
use rune_media::Gpu;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_TEXTURE2D;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::core::*;

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
/// The largest picture asked for; the separate file has the same size.
const MOST: (u32, u32) = (1920, 1080);

fn devices() -> Result<Vec<IMFActivate>> {
    unsafe {
        let mut a = None;
        MFCreateAttributes(&mut a, 1)?;
        let a = a.ok_or_else(|| Error::from(E_FAIL))?;
        a.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
        let (mut list, mut n) = (std::ptr::null_mut(), 0);
        MFEnumDeviceSources(&a, &mut list, &mut n)?;
        let v = (0..n as usize).filter_map(|i| (*list.add(i)).take()).collect();
        CoTaskMemFree(Some(list as _));
        Ok(v)
    }
}
fn text(a: &IMFActivate, key: &GUID) -> String {
    unsafe {
        let (mut p, mut n) = (PWSTR::null(), 0);
        if a.GetAllocatedString(key, &mut p, &mut n).is_err() { return String::new(); }
        crate::sound::devices::take(p)
    }
}
fn named(a: &IMFActivate) -> Named { Named { id: text(a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK), name: text(a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME) } }
pub fn list() -> Vec<Named> {
    if rune_media::startup().is_err() { return vec![]; }
    let v = devices().map(|v| v.iter().map(named).collect()).unwrap_or_default();
    rune_media::shutdown();
    v
}
/// The camera a setting means (the original keeps "name:path" with DirectShow's path); none like it: the first.
fn chosen(want: &str, all: &[Named]) -> usize {
    let plain = |s: &str| s.to_lowercase().replace("#22", "#").chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    all.iter().position(|d| d.id.eq_ignore_ascii_case(want)).or_else(|| if want.is_empty() { None } else {
        let w = plain(want);
        all.iter().position(|d| { let hardware = plain(d.id.split('{').next().unwrap_or("")); hardware.len() > 8 && w.contains(&hardware) })
            .or_else(|| all.iter().position(|d| !d.name.is_empty() && want.starts_with(&d.name)))
    }).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Mode { index: u32, w: u32, h: u32, fps: f64, packed: bool }
/// The modes to try, one per size, the best first: near 1080p, then a rate of 60 at most, then one that needs no decoding.
fn ladder(mut all: Vec<Mode>, fps: u32) -> Vec<Mode> {
    let most = fps.min(60) as f64 + 1.0;
    all.retain(|m| m.w.max(m.h) <= MOST.0 && m.w.min(m.h) <= MOST.1 && m.w > 0 && m.h > 0);
    let slow = |m: &Mode| m.fps < 24.0;
    let near = |m: &Mode| if m.fps <= most { m.fps } else { most * 2.0 - m.fps };
    all.sort_by(|a, b| slow(a).cmp(&slow(b)).then((b.w * b.h).cmp(&(a.w * a.h))).then(near(b).total_cmp(&near(a))).then(a.packed.cmp(&b.packed)));
    let mut v: Vec<Mode> = vec![];
    for box_ in [MOST, (1280, 720), (854, 480)] {
        if let Some(m) = all.iter().find(|m| m.w.max(m.h) <= box_.0 && m.w.min(m.h) <= box_.1) && !v.iter().any(|x| (x.w, x.h) == (m.w, m.h)) { v.push(*m); }
    }
    v
}

struct Sample(IMFSample);
// Media Foundation's samples go between threads freely.
unsafe impl Send for Sample {}
#[derive(Default)]
struct Shared { newest: Mutex<Option<Sample>>, count: AtomicU64, size: Mutex<(u32, u32)>, silent: AtomicBool, failed: AtomicBool, reader: Mutex<Option<Reader>> }
struct Reader(IMFSourceReader);
unsafe impl Send for Reader {}

#[implement(IMFSourceReaderCallback)]
struct Callback(Arc<Shared>);
impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(&self, status: HRESULT, _: u32, flags: u32, _: i64, sample: Ref<IMFSample>) -> Result<()> {
        let ended = MF_SOURCE_READERF_ERROR.0 as u32 | MF_SOURCE_READERF_ENDOFSTREAM.0 as u32;
        if status.is_err() || flags & ended != 0 { self.0.failed.store(true, Relaxed); return Ok(()); }
        if let Some(s) = sample.as_ref() {
            *self.0.newest.lock().unwrap_or_else(|e| e.into_inner()) = Some(Sample(s.clone()));
            self.0.count.fetch_add(1, Relaxed);
        }
        if let Some(r) = &*self.0.reader.lock().unwrap_or_else(|e| e.into_inner()) && unsafe { r.0.ReadSample(VIDEO, 0, None, None, None, None) }.is_err() { self.0.failed.store(true, Relaxed); }
        Ok(())
    }
    fn OnFlush(&self, _: u32) -> Result<()> { Ok(()) }
    fn OnEvent(&self, _: u32, _: Ref<IMFMediaEvent>) -> Result<()> { Ok(()) }
}

pub struct Camera { shared: Arc<Shared>, stop: mpsc::Sender<()>, thread: Option<JoinHandle<()>>, seen: u64, gpu: Arc<Gpu>, picture: Option<CameraPicture> }
/// The camera's newest picture, in a texture of the engine's own.
pub struct CameraPicture { pub texture: ID3D11Texture2D, pub views: [Option<ID3D11ShaderResourceView>; 2], pub size: (u32, u32) }

impl Camera {
    pub fn open(gpu: &Arc<Gpu>, device: &str, fps: u32) -> Camera {
        let shared = Arc::new(Shared::default());
        let (stop, stopped) = mpsc::channel();
        let (s, g, d) = (shared.clone(), gpu.clone(), device.to_string());
        let thread = std::thread::Builder::new().name("Camera".into()).stack_size(256 << 10).spawn(move || {
            rune_win::com(true);
            if rune_media::startup().is_ok() { keep(&s, &g, &d, fps, &stopped); rune_media::shutdown(); }
        }).ok();
        Camera { shared, stop, thread, seen: 0, gpu: gpu.clone(), picture: None }
    }
    /// Takes the newest picture, when there is one since the last look.
    pub fn look(&mut self) -> bool {
        let n = self.shared.count.load(Relaxed);
        if n == self.seen { return false; }
        self.seen = n;
        let Some(sample) = self.shared.newest.lock().unwrap_or_else(|e| e.into_inner()).take() else { return false };
        let size = *self.shared.size.lock().unwrap_or_else(|e| e.into_inner());
        if self.picture.as_ref().is_none_or(|p| p.size != size) { self.picture = CameraPicture::new(&self.gpu, size).inspect_err(|e| warn!("camera: no texture: {e}")).ok(); }
        self.picture.as_ref().is_some_and(|p| p.take(&self.gpu, &sample.0).is_ok())
    }
    pub fn picture(&self) -> Option<&CameraPicture> { if self.seen > 0 { self.picture.as_ref() } else { None } }
    /// It gives no picture (another app may have it).
    pub fn silent(&self) -> bool { self.shared.silent.load(Relaxed) }
}
impl Drop for Camera {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

/// Keeps the camera open until told to stop.
fn keep(s: &Arc<Shared>, gpu: &Arc<Gpu>, device: &str, fps: u32, stop: &mpsc::Receiver<()>) {
    let mut step = 0;
    let mut told = false;
    loop {
        s.failed.store(false, Relaxed);
        let opened = start(s, gpu, device, fps, step);
        let steps = match &opened { Ok(o) => o.1, Err(e) => { if !told { warn!("camera: did not open: {e}"); } 0 } };
        let mut last = s.count.load(Relaxed);
        // Eight seconds without a picture: the next size.
        loop {
            if opened.is_err() { break; }
            if stop.recv_timeout(Duration::from_secs(8)) != Err(mpsc::RecvTimeoutError::Timeout) { close(s, opened.ok().map(|o| o.0)); return; }
            let n = s.count.load(Relaxed);
            if n == last || s.failed.load(Relaxed) { break; }
            (last, told) = (n, false);
            s.silent.store(false, Relaxed);
        }
        close(s, opened.ok().map(|o| o.0));
        step += 1;
        let wait = if step < steps { 0 } else { step = 0; s.silent.store(true, Relaxed); if !std::mem::replace(&mut told, true) { warn!("camera: no picture; tried again now and then"); } 60 };
        if stop.recv_timeout(Duration::from_secs(wait)) != Err(mpsc::RecvTimeoutError::Timeout) { return; }
    }
}
fn close(s: &Shared, source: Option<IMFMediaSource>) {
    // Outside the lock: the reader waits for its callback, which takes it.
    let reader = s.reader.lock().unwrap_or_else(|e| e.into_inner()).take();
    drop(reader);
    if let Some(source) = source { unsafe { let _ = source.Shutdown(); } }
    s.newest.lock().unwrap_or_else(|e| e.into_inner()).take();
}
fn start(s: &Arc<Shared>, gpu: &Arc<Gpu>, device: &str, fps: u32, step: usize) -> Result<(IMFMediaSource, usize)> {
    unsafe {
        let all = devices()?;
        let names: Vec<Named> = all.iter().map(named).collect();
        let a = all.get(chosen(device, &names)).ok_or_else(|| Error::from(MF_E_NO_CAPTURE_DEVICES_AVAILABLE))?;
        let source: IMFMediaSource = a.ActivateObject()?;
        let run = || -> Result<usize> {
            let mut o = None;
            MFCreateAttributes(&mut o, 4)?;
            let o = o.ok_or_else(|| Error::from(E_FAIL))?;
            let callback: IMFSourceReaderCallback = Callback(s.clone()).into();
            o.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, &callback)?;
            o.SetUnknown(&MF_SOURCE_READER_D3D_MANAGER, &gpu.manager)?;
            o.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &o)?;
            let mut modes = vec![];
            for index in 0.. {
                let Ok(t) = reader.GetNativeMediaType(VIDEO, index) else { break };
                let (size, rate) = (t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0), t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0));
                let sub = t.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default();
                modes.push(Mode { index, w: (size >> 32) as u32, h: size as u32, fps: (rate >> 32) as f64 / (rate as u32).max(1) as f64, packed: ![MFVideoFormat_NV12, MFVideoFormat_YUY2].contains(&sub) });
            }
            let modes = ladder(modes, fps);
            let size = match modes.get(step) {
                Some(m) => { reader.SetCurrentMediaType(VIDEO, None, &reader.GetNativeMediaType(VIDEO, m.index)?)?; info!("camera: {} {}x{} at {:.0}", names[chosen(device, &names)].name, m.w, m.h, m.fps); (m.w, m.h) }
                None => { let size = reader.GetCurrentMediaType(VIDEO)?.GetUINT64(&MF_MT_FRAME_SIZE)?; ((size >> 32) as u32, size as u32) }
            };
            let size = (size.0 & !1, size.1 & !1);
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            t.SetUINT64(&MF_MT_FRAME_SIZE, (size.0 as u64) << 32 | size.1 as u64)?;
            reader.SetCurrentMediaType(VIDEO, None, &t)?;
            *s.size.lock().unwrap_or_else(|e| e.into_inner()) = size;
            *s.reader.lock().unwrap_or_else(|e| e.into_inner()) = Some(Reader(reader.clone()));
            reader.ReadSample(VIDEO, 0, None, None, None, None)?;
            Ok(modes.len().max(1))
        };
        match run() { Ok(n) => Ok((source, n)), Err(e) => { close(s, Some(source)); Err(e) } }
    }
}

impl CameraPicture {
    fn new(gpu: &Gpu, size: (u32, u32)) -> Result<CameraPicture> {
        let d = D3D11_TEXTURE2D_DESC { Width: size.0, Height: size.1, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_NV12, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
        unsafe {
            let mut t = None;
            gpu.device.CreateTexture2D(&d, None, Some(&mut t))?;
            let texture = t.ok_or_else(|| Error::from(E_FAIL))?;
            let view = |f| {
                let d = D3D11_SHADER_RESOURCE_VIEW_DESC { Format: f, ViewDimension: D3D11_SRV_DIMENSION_TEXTURE2D, Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 { Texture2D: D3D11_TEX2D_SRV { MostDetailedMip: 0, MipLevels: 1 } } };
                let mut v = None;
                gpu.device.CreateShaderResourceView(&texture, Some(&d), Some(&mut v)).map(|_| v)
            };
            let views = [view(DXGI_FORMAT_R8_UNORM)?, view(DXGI_FORMAT_R8G8_UNORM)?];
            Ok(CameraPicture { texture, views, size })
        }
    }
    fn take(&self, gpu: &Gpu, sample: &IMFSample) -> Result<()> {
        unsafe {
            let buffer = sample.GetBufferByIndex(0)?;
            let all = D3D11_BOX { left: 0, top: 0, front: 0, right: self.size.0, bottom: self.size.1, back: 1 };
            if let Ok(d) = buffer.cast::<IMFDXGIBuffer>() {
                let mut p: *mut core::ffi::c_void = std::ptr::null_mut();
                d.GetResource(&ID3D11Texture2D::IID, &mut p)?;
                let from = ID3D11Texture2D::from_raw(p);
                gpu.context.CopySubresourceRegion(&self.texture, 0, 0, 0, 0, &from, d.GetSubresourceIndex()?, Some(&all));
                return Ok(());
            }
            let b: IMF2DBuffer = buffer.cast()?;
            let (mut p, mut pitch) = (std::ptr::null_mut(), 0);
            b.Lock2D(&mut p, &mut pitch)?;
            if pitch >= self.size.0 as i32 { gpu.context.UpdateSubresource(&self.texture, 0, None, p as _, pitch as u32, 0); }
            b.Unlock2D()
        }
    }
}

/// Where the camera goes on a `w` x `h` picture (left, top, width, height), and the part of it to show (0..1) so that it
/// covers that place, its middle kept.
pub fn place(c: &settings::Camera, (w, h): (u32, u32), camera: (u32, u32)) -> ((f32, f32, f32, f32), [f32; 4]) {
    let (w, h, aspect) = (w as f64, h as f64, camera.0.max(1) as f64 / camera.1.max(1) as f64);
    let (x, y, bw, bh) = if c.layout == CameraLayout::Vertical { (0.0, 0.0, w, band(h as u32) as f64) } else {
        let mut bw = (c.size * w).round();
        let mut bh = if c.shape == CameraShape::Round { bw } else { (bw / aspect).round() };
        if bh > h { bw = (bw * h / bh).round(); bh = h; }
        ((c.x * w).round().clamp(0.0, w - bw), (c.y * h).round().clamp(0.0, h - bh), bw, bh)
    };
    let (part_w, part_h) = if bw / bh.max(1.0) < aspect { (bw / bh.max(1.0) / aspect, 1.0) } else { (1.0, aspect / (bw / bh.max(1.0))) };
    let (u, v) = ((1.0 - part_w) / 2.0, (1.0 - part_h) / 2.0);
    ((x as f32, y as f32, bw as f32, bh as f32), [u as f32, v as f32, (u + part_w) as f32, (v + part_h) as f32])
}
/// The camera's height in the 9:16 layout; the game is under it.
pub fn band(h: u32) -> u32 { (h as f64 * 0.35).round() as u32 & !1 }
/// The 9:16 picture's size for a resolution that is `height` tall.
pub fn vertical_size(height: u32) -> (u32, u32) {
    let w = height.min(1440) & !1;
    (w, (w as f64 * 16.0 / 9.0).round() as u32 & !1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_best_modes_first() {
        let m = |w, h, fps, packed| Mode { index: 0, w, h, fps, packed };
        let v = ladder(vec![m(640, 480, 30.0, false), m(1920, 1080, 5.0, false), m(1920, 1080, 30.0, true), m(1920, 1080, 60.0, true), m(1280, 720, 30.0, false), m(1280, 720, 30.0, true), m(3840, 2160, 30.0, true)], 60);
        assert_eq!(v, [m(1920, 1080, 60.0, true), m(1280, 720, 30.0, false), m(640, 480, 30.0, false)]);
        assert!(ladder(vec![], 60).is_empty());
    }
    #[test]
    fn the_camera_covers_its_box() {
        let mut c = settings::Camera { size: 0.25, x: 1.0, y: 1.0, ..Default::default() };
        let (at, part) = place(&c, (1920, 1080), (1280, 720));
        assert_eq!((at, part), ((1440.0, 810.0, 480.0, 270.0), [0.0, 0.0, 1.0, 1.0]));
        c.shape = CameraShape::Round;
        assert_eq!(place(&c, (1920, 1080), (1280, 720)).1, [0.21875, 0.0, 0.78125, 1.0]);
        c.layout = CameraLayout::Vertical;
        assert_eq!(place(&c, vertical_size(1080), (1920, 1080)).0, (0.0, 0.0, 1080.0, 672.0));
    }
    #[test]
    fn the_original_settings_camera_is_found() {
        let all = [Named { id: r"\\?\usb#vid_1111&pid_2222&mi_00#6&aa#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".into(), name: "One".into() },
            Named { id: r"\\?\usb#vid_046d&pid_0825&mi_00#7&bb#{e5323777-f976-4f5b-9b55-b94699c46e44}\global".into(), name: "Two".into() }];
        assert_eq!(chosen(r"Two:\\?\usb#22vid_046d&pid_0825&mi_00#227&bb#22{65e8773d-8f56-11d0-a3b9-00a0c9223196}\global", &all), 1);
        assert_eq!(chosen("", &all), 0);
        assert_eq!(chosen("Two", &all), 1);
    }
}
