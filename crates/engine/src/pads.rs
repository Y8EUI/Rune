//! Controller buttons as hotkeys: Xbox pads through XInput, PlayStation's own through HID. The thread is there only while a
//! controller key is set, sleeps while no pad is connected, and looks thirty times a second while one is.
use rune_core::keys::{Combo, LEFT_TRIGGER, PADS, PadMatcher, RIGHT_TRIGGER};
use rune_win::{from_wide, wide};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::JoinHandle;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::XboxController::XINPUT_STATE;
use windows::Win32::UI::Input::*;
use windows::core::{PCWSTR, s, w};

const EVERY_MS: u32 = 33;

struct Shared { wake: HANDLE, find: AtomicBool, stop: AtomicBool }
unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}
impl Drop for Shared { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.wake); } } }

pub struct Pads { shared: Arc<Shared>, thread: Option<JoinHandle<()>> }
impl Pads {
    /// `combos`: each one's number and buttons; `hit` runs on the pads' thread when all of one's buttons are down.
    pub fn start(combos: Vec<(usize, Combo)>, hit: impl Fn(usize) + Send + 'static) -> Option<Pads> {
        let shared = Arc::new(Shared { wake: unsafe { CreateEventW(None, false, false, None).ok()? }, find: AtomicBool::new(true), stop: AtomicBool::new(false) });
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("Controller".into()).stack_size(128 << 10).spawn(move || run(&s, combos, hit)).ok()?;
        Some(Pads { shared, thread: Some(thread) })
    }
    /// A device came or went.
    pub fn changed(&self) { self.shared.find.store(true, Relaxed); unsafe { let _ = SetEvent(self.shared.wake); } }
}
impl Drop for Pads {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        unsafe { let _ = SetEvent(self.shared.wake); }
        if let Some(t) = self.thread.take() { let _ = t.join(); }
    }
}

type GetState = unsafe extern "system" fn(u32, *mut XINPUT_STATE) -> u32;
fn run(s: &Shared, combos: Vec<(usize, Combo)>, hit: impl Fn(usize)) {
    let get: Option<GetState> = unsafe {
        LoadLibraryExW(w!("xinput1_4.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).or_else(|_| LoadLibraryExW(w!("xinput9_1_0.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)).ok()
            .and_then(|m| GetProcAddress(m, s!("XInputGetState"))).map(|f| std::mem::transmute(f))
    };
    let mut slots = [false; PADS];
    let mut sony: Vec<Sony> = vec![];
    let mut m = PadMatcher::new(combos);
    let mut found = false;
    loop {
        if s.stop.load(Relaxed) { return; }
        let find = s.find.swap(false, Relaxed);
        if find {
            // Asking an empty slot is slow: only when a device came or went.
            for (i, on) in slots.iter_mut().enumerate() { *on = get.is_some_and(|g| xinput(g, i as u32).is_some()); }
            sony = Sony::find();
            found = slots.contains(&true) || !sony.is_empty();
        }
        // PlayStation pads take the places XInput has free.
        let mut own = sony.iter_mut();
        let held: [u32; PADS] = std::array::from_fn(|i| if slots[i] { get.and_then(|g| xinput(g, i as u32)) } else { own.next().and_then(Sony::read) }.unwrap_or(0));
        if find { m.prime(&held); } else { m.look(&held, &hit); }
        let woken = unsafe { WaitForSingleObject(s.wake, if found { EVERY_MS } else { INFINITE }) } == WAIT_OBJECT_0;
        // A pad takes a moment to answer after it was plugged in.
        if woken && !s.stop.load(Relaxed) { unsafe { Sleep(700); } }
    }
}
fn xinput(get: GetState, slot: u32) -> Option<u32> {
    let mut x = XINPUT_STATE::default();
    if unsafe { get(slot, &mut x) } != 0 { return None; }
    let g = x.Gamepad;
    Some(g.wButtons.0 as u32 & 0xF3FF | if g.bLeftTrigger > 128 { LEFT_TRIGGER } else { 0 } | if g.bRightTrigger > 128 { RIGHT_TRIGGER } else { 0 })
}

/// A PlayStation pad's HID device. Windows keeps its reports; only the next one after each look is read.
struct Sony { file: HANDLE, ready: HANDLE, dualsense: bool, flush: Option<unsafe extern "system" fn(HANDLE) -> u8> }
impl Drop for Sony { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.file); let _ = CloseHandle(self.ready); } } }
impl Sony {
    fn find() -> Vec<Sony> {
        unsafe {
            let mut n = 0;
            let size = size_of::<RAWINPUTDEVICELIST>() as u32;
            GetRawInputDeviceList(None, &mut n, size);
            let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize + 4];
            let mut room = list.len() as u32;
            let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut room, size);
            if got == u32::MAX { return vec![]; }
            let flush = LoadLibraryExW(w!("hid.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok().and_then(|m| GetProcAddress(m, s!("HidD_FlushQueue"))).map(|f| std::mem::transmute(f));
            list[..got as usize].iter().filter(|d| d.dwType == RIM_TYPEHID).filter_map(|d| {
                let mut i = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
                let mut size = i.cbSize;
                if GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICEINFO, Some(&mut i as *mut _ as _), &mut size) == u32::MAX { return None; }
                let hid = i.Anonymous.hid;
                let dualsense = matches!(hid.dwProductId, 0x0CE6 | 0x0DF2);
                if hid.dwVendorId != 0x054C || !dualsense && !matches!(hid.dwProductId, 0x05C4 | 0x09CC | 0x0BA0) || hid.usUsagePage != 1 || hid.usUsage != 5 { return None; }
                let mut name = [0u16; 512];
                let mut size = 512;
                if GetRawInputDeviceInfoW(Some(d.hDevice), RIDI_DEVICENAME, Some(name.as_mut_ptr() as _), &mut size) == u32::MAX { return None; }
                let path = wide(from_wide(&name));
                let file = CreateFileW(PCWSTR(path.as_ptr()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAG_OVERLAPPED, None).ok()?;
                match CreateEventW(None, true, false, None) { Ok(ready) => Some(Sony { file, ready, dualsense, flush }), Err(_) => { let _ = CloseHandle(file); None } }
            }).collect()
        }
    }
    fn read(&mut self) -> Option<u32> {
        unsafe {
            if let Some(f) = self.flush { f(self.file); }
            let mut b = [0u8; 547];
            let mut o = OVERLAPPED { hEvent: self.ready, ..Default::default() };
            let mut n = 0;
            if let Err(e) = ReadFile(self.file, Some(&mut b), None, Some(&mut o)) {
                if e.code() != ERROR_IO_PENDING.to_hresult() { return None; }
                if WaitForSingleObject(self.ready, 30) != WAIT_OBJECT_0 { let _ = CancelIo(self.file); let _ = GetOverlappedResult(self.file, &o, &mut n, true); return None; }
            }
            GetOverlappedResult(self.file, &o, &mut n, true).ok()?;
            buttons(self.dualsense, &b[..n as usize])
        }
    }
}
/// The buttons of a report, as an Xbox pad's in the same places.
fn buttons(dualsense: bool, r: &[u8]) -> Option<u32> {
    // By cable, over Bluetooth, and Bluetooth's short form.
    let at = match (dualsense, *r.first()?, r.len()) { (true, 0x01, 60..) => 8, (true, 0x31, _) => 9, (_, 0x01, _) => 5, (false, 0x11..=0x19, _) => 7, _ => return None };
    let (a, b) = (*r.get(at)?, *r.get(at + 1)?);
    let bit = |on: bool, v: u32| if on { v } else { 0 };
    let way = [0x1, 0x9, 0x8, 0xA, 0x2, 0x6, 0x4, 0x5].get((a & 15) as usize).copied().unwrap_or(0);
    Some(way | bit(a & 0x20 != 0, 0x1000) | bit(a & 0x40 != 0, 0x2000) | bit(a & 0x10 != 0, 0x4000) | bit(a & 0x80 != 0, 0x8000)
        | bit(b & 1 != 0, 0x100) | bit(b & 2 != 0, 0x200) | bit(b & 4 != 0, LEFT_TRIGGER) | bit(b & 8 != 0, RIGHT_TRIGGER)
        | bit(b & 0x10 != 0, 0x20) | bit(b & 0x20 != 0, 0x10) | bit(b & 0x40 != 0, 0x40) | bit(b & 0x80 != 0, 0x80))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playstation_reports() {
        let mut r = [0u8; 64];
        r[0] = 1;
        r[8] = 0x28; // cross, no direction
        r[9] = 0x03; // L1 R1
        assert_eq!(buttons(true, &r), Some(0x1300));
        r[8] = 0;
        r[5] = 0x12; // DualShock: square, right
        r[6] = 0x20; // options
        assert_eq!(buttons(false, &r), Some(0x4000 | 8 | 0x10));
        assert_eq!(buttons(false, &[]), None);
        assert_eq!(buttons(true, &[0x31]), None);
    }
}
