//! What recording costs a game that fills the card: a window that draws as fast as it can, its pictures a second without Rune
//! and with it.
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Interface, PCSTR, Result, s, w};

const SHADER: &str = "cbuffer C:register(b0){float t;float n;float2 s;}
float4 v(uint i:SV_VertexID):SV_Position{return float4(float2(i>>1,i&1)*4-1,0,1);}
float4 p(float4 at:SV_Position):SV_Target{float2 u=at.xy/s*3;float3 c=0;float a=t;
[loop]for(int i=0;i<(int)n;i++){u=float2(u.x*cos(a)-u.y*sin(a),u.x*sin(a)+u.y*cos(a))+sin(u.yx*1.7+t);c+=0.5+0.5*cos(float3(0,2,4)+u.x+u.y*1.3);a+=0.31;}
return float4(frac(c/max(n,1)*3),1);}";

fn compile(entry: PCSTR, target: PCSTR) -> Result<Vec<u8>> {
    type F = unsafe extern "system" fn(*const u8, usize, PCSTR, *const u8, *const u8, PCSTR, PCSTR, u32, u32, *mut Option<ID3DBlob>, *mut Option<ID3DBlob>) -> windows::core::HRESULT;
    unsafe {
        let m = LoadLibraryExW(w!("d3dcompiler_47.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)?;
        let f: F = std::mem::transmute(GetProcAddress(m, s!("D3DCompile")).ok_or(E_FAIL)?);
        let (mut out, mut bad) = (None, None);
        f(SHADER.as_ptr(), SHADER.len(), PCSTR::null(), std::ptr::null(), std::ptr::null(), entry, target, 0, 0, &mut out, &mut bad).ok()?;
        let b: ID3DBlob = out.ok_or(E_FAIL)?;
        Ok(std::slice::from_raw_parts(b.GetBufferPointer() as *const u8, b.GetBufferSize()).to_vec())
    }
}

/// The game: tells its pictures and the longest wait for one, four times a second.
pub fn load(parent: u32) -> i32 { match draw(parent) { Ok(()) => 0, Err(e) => { println!("bad {e}"); 1 } } }
fn draw(parent: u32) -> Result<()> {
    unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT { unsafe { DefWindowProcW(h, m, w, l) } }
    unsafe {
        let parent = OpenProcess(PROCESS_SYNCHRONIZE, false, parent)?;
        let c = WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: w!("RuneLoad"), ..Default::default() };
        RegisterClassW(&c);
        let (width, height) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
        let h = CreateWindowExW(WS_EX_TOPMOST, w!("RuneLoad"), w!("Rune load"), WS_POPUP | WS_VISIBLE, 0, 0, width, height, None, None, None, None)?;
        let _ = SetForegroundWindow(h);
        let d = DXGI_SWAP_CHAIN_DESC1 { Width: width as u32, Height: height as u32, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 3,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, Flags: DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING.0 as u32, ..Default::default() };
        let (mut device, mut context) = (None, None);
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut device), None, Some(&mut context))?;
        let (device, context): (ID3D11Device, ID3D11DeviceContext) = (device.ok_or(E_FAIL)?, context.ok_or(E_FAIL)?);
        let f: IDXGIFactory2 = device.cast::<IDXGIDevice>()?.GetAdapter()?.GetParent()?;
        let swap = f.CreateSwapChainForHwnd(&device, h, &d, None, None)?;
        device.cast::<IDXGIDevice1>()?.SetMaximumFrameLatency(1)?;
        let (vs, ps) = (compile(s!("v"), s!("vs_5_0"))?, compile(s!("p"), s!("ps_5_0"))?);
        let (mut v, mut p, mut b) = (None, None, None);
        device.CreateVertexShader(&vs, None, Some(&mut v))?;
        device.CreatePixelShader(&ps, None, Some(&mut p))?;
        device.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: 16, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut b))?;
        let b = b.ok_or(E_FAIL)?;
        let view = |i: u32| -> Result<ID3D11RenderTargetView> { let t: ID3D11Texture2D = swap.GetBuffer(i)?; let mut v = None; device.CreateRenderTargetView(&t, None, Some(&mut v))?; v.ok_or(E_FAIL.into()) };
        let target = view(0)?;
        let begun = Instant::now();
        let (mut n, mut frames, mut then, mut last, mut worst) = (20f32, 0u32, Instant::now(), Instant::now(), 0f64);
        let mut settled = 0;
        while WaitForSingleObject(parent, 0) == WAIT_TIMEOUT {
            let mut m = MSG::default();
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { DispatchMessageW(&m); }
            let data = [begun.elapsed().as_secs_f32() * 0.2, n, width as f32, height as f32];
            context.UpdateSubresource(&b, 0, None, data.as_ptr() as _, 0, 0);
            context.OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT { TopLeftX: 0.0, TopLeftY: 0.0, Width: width as f32, Height: height as f32, MinDepth: 0.0, MaxDepth: 1.0 }]));
            context.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(v.as_ref(), None);
            context.PSSetShader(p.as_ref(), None);
            context.PSSetConstantBuffers(0, Some(&[Some(b.clone())]));
            context.Draw(3, 0);
            swap.Present(0, DXGI_PRESENT_ALLOW_TEARING).ok()?;
            frames += 1;
            worst = worst.max(last.elapsed().as_secs_f64() * 1000.0);
            last = Instant::now();
            let took = then.elapsed().as_secs_f64();
            if took >= 0.25 {
                let fps = frames as f64 / took;
                // As heavy as a game that runs at some 200 pictures a second.
                if settled < 12 { settled += 1; n = (n * (fps / 200.0) as f32).clamp(2.0, 100_000.0); } else { println!("{frames} {took:.4} {worst:.2}"); let _ = std::io::stdout().flush(); }
                (frames, worst, then) = (0, 0.0, Instant::now());
            }
        }
    }
    Ok(())
}

pub struct Load { child: Child, got: Arc<Mutex<Vec<(f64, f64, f64)>>> }
impl Load {
    pub fn start() -> std::result::Result<Load, String> {
        let mut child = std::env::current_exe().and_then(|e| Command::new(e).args(["--self-test", "--step", "load", &std::process::id().to_string()]).stdout(Stdio::piped()).spawn()).map_err(|e| e.to_string())?;
        let got: Arc<Mutex<Vec<(f64, f64, f64)>>> = Arc::default();
        let (out, g) = (child.stdout.take(), got.clone());
        std::thread::spawn(move || for l in out.into_iter().flat_map(|o| BufReader::new(o).lines()).map_while(|l| l.ok()) {
            let v: Vec<f64> = l.split(' ').filter_map(|x| x.parse().ok()).collect();
            if let [a, b, c] = v[..] { g.lock().unwrap_or_else(|e| e.into_inner()).push((a, b, c)); } else { rune_core::warn!("load: {l}"); }
        });
        let l = Load { child, got };
        let begun = Instant::now();
        while l.got.lock().unwrap_or_else(|e| e.into_inner()).is_empty() { if begun.elapsed() > Duration::from_secs(20) { return Err("the test game does not draw".into()); } std::thread::sleep(Duration::from_millis(50)); }
        Ok(l)
    }
    /// Pictures a second over the next seconds, and the mean longest wait for one (ms) in each quarter second.
    pub fn measure(&self, seconds: f64) -> (f64, f64) {
        self.got.lock().unwrap_or_else(|e| e.into_inner()).clear();
        std::thread::sleep(Duration::from_secs_f64(seconds));
        let g = self.got.lock().unwrap_or_else(|e| e.into_inner());
        let (n, t) = g.iter().fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1));
        (n / f64::max(t, 0.001), g.iter().map(|x| x.2).sum::<f64>() / g.len().max(1) as f64)
    }
}
impl Drop for Load { fn drop(&mut self) { let _ = self.child.kill(); let _ = self.child.wait(); } }
