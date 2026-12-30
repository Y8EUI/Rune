//! AMD's saturation through ADL (atiadlxx.dll, installed with AMD's driver).
use super::Level;
use std::ffi::{CStr, c_char, c_void};
use windows::Win32::System::Com::{CoTaskMemAlloc, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::*;
use windows::core::{PCSTR, s, w};

const SATURATION: i32 = 1 << 2;
#[repr(C)]
#[derive(Clone)]
struct Adapter {
    size: i32, index: i32, udid: [c_char; 256], bus: i32, device: i32, function: i32, vendor: i32, name: [c_char; 256], display: [c_char; 256],
    present: i32, exist: i32, driver: [c_char; 256], driver_ext: [c_char; 256], pnp: [c_char; 256], os_display: i32,
}
#[repr(C)]
struct Display {
    logical: i32, physical: i32, logical_adapter: i32, physical_adapter: i32, controller: i32, name: [c_char; 256], maker: [c_char; 256],
    kind: i32, output: i32, connector: i32, mask: i32, value: i32,
}
type Alloc = unsafe extern "system" fn(i32) -> *mut c_void;
unsafe extern "system" fn alloc(n: i32) -> *mut c_void { unsafe { CoTaskMemAlloc(n.max(0) as usize) } }

type Count = unsafe extern "C" fn(*mut i32) -> i32;
type Adapters = unsafe extern "C" fn(*mut Adapter, i32) -> i32;
type Displays = unsafe extern "C" fn(i32, *mut i32, *mut *mut Display, i32) -> i32;
type Get = unsafe extern "C" fn(i32, i32, i32, *mut i32, *mut i32, *mut i32, *mut i32, *mut i32) -> i32;
type Set = unsafe extern "C" fn(i32, i32, i32, i32) -> i32;

pub struct Amd { count: Count, adapters: Adapters, displays: Displays, get: Get, set: Set, screens: Vec<(String, Option<(i32, i32)>)> }
impl Amd {
    /// None: no AMD driver.
    pub fn load() -> Option<Amd> {
        // SAFETY: the types are ADL's own headers'.
        unsafe {
            let lib = LoadLibraryExW(w!("atiadlxx.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let find = |name: PCSTR| GetProcAddress(lib, name).map(|f| f as *const c_void);
            let create: unsafe extern "C" fn(Alloc, i32) -> i32 = std::mem::transmute(find(s!("ADL_Main_Control_Create"))?);
            let me = Amd {
                count: std::mem::transmute::<*const c_void, Count>(find(s!("ADL_Adapter_NumberOfAdapters_Get"))?),
                adapters: std::mem::transmute::<*const c_void, Adapters>(find(s!("ADL_Adapter_AdapterInfo_Get"))?),
                displays: std::mem::transmute::<*const c_void, Displays>(find(s!("ADL_Display_DisplayInfo_Get"))?),
                get: std::mem::transmute::<*const c_void, Get>(find(s!("ADL_Display_Color_Get"))?), set: std::mem::transmute::<*const c_void, Set>(find(s!("ADL_Display_Color_Set"))?),
                screens: vec![],
            };
            (create(alloc, 1) == 0).then_some(me)
        }
    }
    /// The adapter and display behind a screen's device name.
    fn find(&mut self, device: &str) -> Option<(i32, i32)> {
        if let Some((_, s)) = self.screens.iter().find(|s| s.0 == device) { return *s; }
        let found = self.look_up(device);
        self.screens.push((device.into(), found));
        found
    }
    fn look_up(&self, device: &str) -> Option<(i32, i32)> {
        // SAFETY: ADL fills at most the size it is told; its own list comes from `alloc` and is freed once.
        unsafe {
            let mut n = 0;
            if (self.count)(&mut n) != 0 || !(1..=1024).contains(&n) { return None; }
            let mut list: Vec<Adapter> = vec![std::mem::zeroed(); n as usize];
            list.iter_mut().for_each(|a| a.size = size_of::<Adapter>() as i32);
            if (self.adapters)(list.as_mut_ptr(), size_of_val(list.as_slice()) as i32) != 0 { return None; }
            let same = |a: &&Adapter| CStr::from_bytes_until_nul(std::slice::from_raw_parts(a.display.as_ptr() as *const u8, 256)).is_ok_and(|d| d.to_bytes().eq_ignore_ascii_case(device.as_bytes()));
            list.iter().filter(same).find_map(|a| {
                let (mut n, mut all) = (0, std::ptr::null_mut());
                if (self.displays)(a.index, &mut n, &mut all, 0) != 0 || all.is_null() { return None; }
                // Connected and shown.
                let found = std::slice::from_raw_parts(all, n.max(0) as usize).iter().find(|d| d.value & 3 == 3 && d.logical_adapter == a.index).map(|d| (a.index, d.logical));
                CoTaskMemFree(Some(all as _));
                found
            })
        }
    }
    pub fn read(&mut self, device: &str) -> Option<Level> {
        let (adapter, display) = self.find(device)?;
        let (mut now, mut default, mut least, mut most, mut step) = (0, 0, 0, 0, 0);
        (unsafe { (self.get)(adapter, display, SATURATION, &mut now, &mut default, &mut least, &mut most, &mut step) } == 0 && most > default).then_some(Level { now, default, most })
    }
    pub fn write(&mut self, device: &str, level: i32) -> bool { self.find(device).is_some_and(|(a, d)| unsafe { (self.set)(a, d, SATURATION, level) } == 0) }
    pub fn forget(&mut self) { self.screens.clear(); }
}
