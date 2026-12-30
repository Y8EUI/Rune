//! Reading and writing the current user's registry values.
use super::wide;
use windows::Win32::System::Registry::*;
use windows::core::PCWSTR;

pub fn read_string(root: HKEY, key: &str, value: &str) -> Option<String> {
    let (k, v) = (wide(key), wide(value));
    let mut size = 0u32;
    unsafe {
        RegGetValueW(root, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, None, Some(&mut size)).ok().ok()?;
        let mut b = vec![0u16; size as usize / 2 + 1];
        RegGetValueW(root, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut size)).ok().ok()?;
        Some(super::from_wide(&b))
    }
}
pub fn read_u32(root: HKEY, key: &str, value: &str) -> Option<u32> {
    let (k, v) = (wide(key), wide(value));
    let (mut n, mut size) = (0u32, 4u32);
    unsafe { RegGetValueW(root, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), RRF_RT_REG_DWORD, None, Some(&mut n as *mut _ as _), Some(&mut size)).ok().ok()?; }
    Some(n)
}
pub fn write_string(key: &str, value: &str, data: &str) -> bool {
    let (k, v, d) = (wide(key), wide(value), wide(data));
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr()), REG_SZ.0, Some(d.as_ptr() as _), d.len() as u32 * 2).is_ok() }
}
pub fn delete_value(key: &str, value: &str) -> bool {
    let (k, v) = (wide(key), wide(value));
    unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(k.as_ptr()), PCWSTR(v.as_ptr())).is_ok() }
}
/// The names of a key's subkeys.
pub fn subkeys(root: HKEY, key: &str) -> Vec<String> {
    let (k, mut h, mut all) = (wide(key), HKEY::default(), vec![]);
    unsafe {
        if RegOpenKeyExW(root, PCWSTR(k.as_ptr()), None, KEY_READ, &mut h).is_err() { return all; }
        let mut b = [0u16; 256];
        loop {
            let mut n = b.len() as u32;
            if RegEnumKeyExW(h, all.len() as u32, Some(windows::core::PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None).is_err() { break; }
            all.push(String::from_utf16_lossy(&b[..n as usize]));
        }
        let _ = RegCloseKey(h);
    }
    all
}
