//! One window at a time: a second start hands its arguments to the first and ends.
use rune_core::info;
use rune_win::wide;
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR};

const MARK: usize = 0x4B52_5549;
/// What tells our window from others: a property of the lock's own name (a test run has its own).
fn mark() -> Vec<u16> { let own = std::env::var("RUNE_PIPE").unwrap_or_default(); wide(format!("{}.{own}", info::UI_MUTEX.replace('\\', "."))) }
pub fn claim(hwnd: HWND) { unsafe { let _ = SetPropW(hwnd, PCWSTR(mark().as_ptr()), Some(HANDLE(MARK as _))); } }

fn find() -> Option<HWND> {
    struct Look { mark: Vec<u16>, found: Option<HWND> }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        let look = unsafe { &mut *(l.0 as *mut Look) };
        if unsafe { GetPropW(h, PCWSTR(look.mark.as_ptr())) }.0 as usize == MARK { look.found = Some(h); }
        look.found.is_none().into()
    }
    let mut l = Look { mark: mark(), found: None };
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut l as *mut _ as isize)); }
    l.found
}
/// Gives the running window these arguments and brings it to the front; false: it does not answer.
pub fn hand_over(args: &[String]) -> bool {
    let words = args.join("\u{1}");
    // It may still be opening, or in the middle of a frame.
    for _ in 0..40 {
        if let Some(h) = find() {
            unsafe {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                let _ = AllowSetForegroundWindow(pid);
                let data = COPYDATASTRUCT { dwData: MARK, cbData: words.len() as u32, lpData: words.as_ptr() as _ };
                let mut answer = 0usize;
                SendMessageTimeoutW(h, WM_COPYDATA, WPARAM(0), LPARAM(&data as *const _ as isize), SMTO_ABORTIFHUNG, 2000, Some(&mut answer));
                if answer == 1 {
                    if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
                    let _ = SetForegroundWindow(h);
                    return true;
                }
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}
/// The arguments in a message from `hand_over`.
pub fn received(msg: u32, l: LPARAM) -> Option<Vec<String>> {
    if msg != WM_COPYDATA || l.0 == 0 { return None; }
    unsafe {
        let d = &*(l.0 as *const COPYDATASTRUCT);
        if d.dwData != MARK || d.cbData > 1 << 16 { return None; }
        let b = if d.cbData == 0 || d.lpData.is_null() { &[][..] } else { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) };
        Some(String::from_utf8_lossy(b).split('\u{1}').filter(|a| !a.is_empty()).map(String::from).collect())
    }
}
