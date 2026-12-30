//! NVIDIA's digital vibrance, through nvapi64.dll's query interface (the vibrance calls' ids are the long-known ones: NVIDIA's
//! public header leaves them out).
use super::Level;
use std::ffi::c_void;
use windows::Win32::System::LibraryLoader::*;
use windows::core::{s, w};

const INITIALIZE: u32 = 0x0150_E828;
const DISPLAY_HANDLE: u32 = 0x35C2_9134;
const GET_DVC_INFO: u32 = 0x4085_DE45;
const SET_DVC_LEVEL: u32 = 0x1724_09B4;

#[repr(C)]
struct DvcInfo { version: u32, now: i32, least: i32, most: i32 }
type HandleOf = unsafe extern "C" fn(*const u8, *mut usize) -> i32;
type GetInfo = unsafe extern "C" fn(usize, u32, *mut DvcInfo) -> i32;
type SetLevel = unsafe extern "C" fn(usize, u32, i32) -> i32;

pub struct Nvidia { handle_of: HandleOf, info: GetInfo, set: SetLevel, handles: Vec<(String, Option<usize>)> }
impl Nvidia {
    /// None: no NVIDIA driver, or one without these calls.
    pub fn load() -> Option<Nvidia> {
        // SAFETY: each id gives the function of the type beside it, or none.
        unsafe {
            let lib = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let query: unsafe extern "C" fn(u32) -> *const c_void = std::mem::transmute(GetProcAddress(lib, s!("nvapi_QueryInterface"))?);
            let find = |id| Some(query(id)).filter(|p| !p.is_null());
            let start: unsafe extern "C" fn() -> i32 = std::mem::transmute(find(INITIALIZE)?);
            let me = Nvidia {
                handle_of: std::mem::transmute::<*const c_void, HandleOf>(find(DISPLAY_HANDLE)?), info: std::mem::transmute::<*const c_void, GetInfo>(find(GET_DVC_INFO)?),
                set: std::mem::transmute::<*const c_void, SetLevel>(find(SET_DVC_LEVEL)?), handles: vec![],
            };
            (start() == 0).then_some(me)
        }
    }
    /// None: not a screen of NVIDIA's (a laptop's own panel on the other graphics chip).
    fn handle(&mut self, device: &str) -> Option<usize> {
        if let Some((_, h)) = self.handles.iter().find(|h| h.0 == device) { return *h; }
        let (name, mut h) = (format!("{device}\0"), 0usize);
        let found = (unsafe { (self.handle_of)(name.as_ptr(), &mut h) } == 0 && h != 0).then_some(h);
        self.handles.push((device.into(), found));
        found
    }
    pub fn read(&mut self, device: &str) -> Option<Level> {
        let h = self.handle(device)?;
        let mut i = DvcInfo { version: size_of::<DvcInfo>() as u32 | 1 << 16, now: 0, least: 0, most: 0 };
        // The driver's least is the screen's plain colours (50 %).
        (unsafe { (self.info)(h, 0, &mut i) } == 0 && i.most > i.least).then_some(Level { now: i.now, default: i.least, most: i.most })
    }
    pub fn write(&mut self, device: &str, level: i32) -> bool { self.handle(device).is_some_and(|h| unsafe { (self.set)(h, 0, level) } == 0) }
    pub fn forget(&mut self) { self.handles.clear(); }
}
