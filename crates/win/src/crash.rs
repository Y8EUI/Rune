//! What is written down of a crash: which program part it was in, and the way there, as "part+offset" (the build of the same commit
//! with its symbols says which line that is).
use crate::from_wide;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::Diagnostics::Debug::RtlCaptureStackBackTrace;
use windows::Win32::System::LibraryLoader::*;
use windows::core::PCWSTR;

/// "RuneRecorder.exe+0x1a2b3".
pub fn place(address: usize) -> String {
    unsafe {
        let mut m = HMODULE::default();
        let found = GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, PCWSTR(address as _), &mut m);
        let Some(offset) = found.ok().and_then(|_| address.checked_sub(m.0 as usize)) else { return format!("0x{address:x}") };
        let mut name = [0u16; 512];
        let n = GetModuleFileNameW(Some(m), &mut name) as usize;
        let name = from_wide(&name[..n]);
        format!("{}+0x{:x}", name.rsplit('\\').next().unwrap_or(&name), offset)
    }
}
/// The calls this thread is in, the latest first.
pub fn way() -> String {
    let mut at = [std::ptr::null_mut(); 40];
    let n = unsafe { RtlCaptureStackBackTrace(1, &mut at, None) } as usize;
    at[..n].iter().map(|a| place(*a as usize)).collect::<Vec<_>>().join(" ")
}

/// An exception's record, as far as it is read here.
#[repr(C)]
pub struct Fault { code: u32, flags: u32, next: usize, address: usize }
pub type Filter = unsafe extern "system" fn(*const *const Fault) -> i32;
#[link(name = "kernel32")]
unsafe extern "system" { fn SetUnhandledExceptionFilter(f: Option<Filter>) -> Option<Filter>; }
/// Calls `f` when the program is about to end by a fault.
pub fn on_fault(f: Filter) { unsafe { SetUnhandledExceptionFilter(Some(f)); } }
/// For such an `f`: writes the fault down.
/// # Safety
/// `p` is what Windows gave.
pub unsafe fn tell(p: *const *const Fault) {
    if let Some(r) = unsafe { p.as_ref().and_then(|p| p.as_ref()) } { rune_core::warn!("crash: 0x{:08X} in {}; the way there: {}", r.code, place(r.address), way()); }
}
unsafe extern "system" fn only_tell(p: *const *const Fault) -> i32 { unsafe { tell(p); } 0 }
/// Writes down what ends this program from now on.
pub fn watch() {
    on_fault(only_tell);
    let log = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |p| { log(p); rune_core::warn!("the way there: {}", way()); }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_address_has_its_program() {
        let p = super::place(super::way as *const () as usize);
        assert!(p.contains(".exe+0x"), "{p}");
        assert!(super::way().contains(".exe+0x"));
        assert_eq!(super::place(16), "0x10");
    }
}
