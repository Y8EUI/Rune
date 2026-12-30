//! Handing files to other programs: the clipboard, a drag, Explorer.
use rune_win::{com, wide};
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::{BI_RGB, BITMAPINFOHEADER};
use windows::Win32::System::DataExchange::*;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT, DROPEFFECT_COPY};
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::*;

/// The files on the clipboard, as Explorer's Copy: pasted in Discord, a chat or a folder. False: another app holds the clipboard.
pub fn copy_files(files: &[PathBuf]) -> bool { !files.is_empty() && put(&[(CF_HDROP.0 as u32, drop_list(files)), effect()]) }
/// A screenshot both as a picture (Paint, a chat) and as its file.
pub fn copy_picture(path: &Path) -> bool {
    let mut all = vec![];
    if let Ok(i) = rune_media::load_image(path) {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("png")) && let Ok(b) = std::fs::read(path) {
            all.push((unsafe { RegisterClipboardFormatW(w!("PNG")) }, b));
        }
        if let Some(d) = dib(i.width, i.height, &i.pixels) { all.push((CF_DIB.0 as u32, d)); }
    }
    all.push((CF_HDROP.0 as u32, drop_list(&[path.into()])));
    all.push(effect());
    put(&all)
}
pub fn copy_text(text: &str) -> bool { put(&[(CF_UNICODETEXT.0 as u32, bytes(&wide(text)))]) }

fn effect() -> (u32, Vec<u8>) { (unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) }, DROPEFFECT_COPY.0.to_le_bytes().to_vec()) }
fn bytes(w: &[u16]) -> Vec<u8> { w.iter().flat_map(|c| c.to_le_bytes()).collect() }
/// A DROPFILES: its 20 byte head (where the names start, no point, wide names), then the names.
fn drop_list(files: &[PathBuf]) -> Vec<u8> {
    let mut v = vec![0u8; 20];
    v[0] = 20;
    v[16] = 1;
    for f in files { v.extend(bytes(&wide(f))); }
    v.extend([0, 0]);
    v
}
/// 24 bit, bottom row first: what every program reads. Pixels come as BGRA.
fn dib(w: u32, h: u32, bgra: &[u8]) -> Option<Vec<u8>> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || bgra.len() < w * h * 4 { return None; }
    let row = (w * 3 + 3) & !3;
    let head = BITMAPINFOHEADER { biSize: 40, biWidth: w as i32, biHeight: h as i32, biPlanes: 1, biBitCount: 24, biCompression: BI_RGB.0, biSizeImage: (row * h) as u32, ..Default::default() };
    let mut v = Vec::with_capacity(40 + row * h);
    v.extend(unsafe { std::slice::from_raw_parts(&head as *const _ as *const u8, 40) });
    for y in (0..h).rev() {
        let start = v.len();
        for p in bgra[y * w * 4..(y + 1) * w * 4].chunks_exact(4) { v.extend_from_slice(&p[..3]); }
        v.resize(start + row, 0);
    }
    Some(v)
}

fn put(all: &[(u32, Vec<u8>)]) -> bool {
    unsafe {
        // The clipboard wants an owner; what is put there stays when it goes.
        let Ok(owner) = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), None, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None) else { return false };
        let mut ok = false;
        // Another app can hold it for a moment.
        for i in 0..6 {
            if i > 0 { std::thread::sleep(Duration::from_millis(50)); }
            if OpenClipboard(Some(owner)).is_ok() { ok = true; break; }
        }
        if ok {
            ok = EmptyClipboard().is_ok();
            for (format, data) in all {
                let Ok(h) = GlobalAlloc(GMEM_MOVEABLE, data.len()) else { ok = false; break };
                let p = GlobalLock(h) as *mut u8;
                if !p.is_null() { std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len()); let _ = GlobalUnlock(h); }
                if p.is_null() || SetClipboardData(*format, Some(HANDLE(h.0))).is_err() { let _ = GlobalFree(Some(h)); ok = false; }
            }
            let _ = CloseClipboard();
        }
        let _ = DestroyWindow(owner);
        if !ok { rune_core::warn!("clipboard: held by another app, nothing copied"); }
        ok
    }
}

/// Opens Explorer with the file selected (its folder when the file is gone). Returns at once.
pub fn reveal(path: &Path) {
    let path = path.to_path_buf();
    let _ = std::thread::Builder::new().name("reveal".into()).spawn(move || unsafe {
        com(false);
        let shown = with_id(&path, |id| SHOpenFolderAndSelectItems(id, None, 0).is_ok()).unwrap_or(false);
        if !shown && let Some(d) = path.parent().filter(|d| d.is_dir()) { rune_win::open(d); }
        windows::Win32::System::Com::CoUninitialize();
    });
}
unsafe fn with_id<R>(path: &Path, f: impl FnOnce(*const ITEMIDLIST) -> R) -> Option<R> {
    unsafe {
        let id = ILCreateFromPathW(PCWSTR(wide(path).as_ptr()));
        if id.is_null() { return None; }
        let r = f(id);
        ILFree(Some(id));
        Some(r)
    }
}

/// Drags the files out of `window` (call it on its thread, with OLE started, once the mouse moved with the button down): into Discord,
/// a folder, an editor. Returns when they are dropped.
pub fn drag(window: HWND, files: &[PathBuf]) {
    unsafe {
        let ids: Vec<*const ITEMIDLIST> = files.iter().map(|f| ILCreateFromPathW(PCWSTR(wide(f).as_ptr())) as *const ITEMIDLIST).filter(|p| !p.is_null()).collect();
        if !ids.is_empty() && let Ok(data) = SHCreateDataObject::<_, windows::Win32::System::Com::IDataObject>(None, Some(&ids), None) {
            let _ = SHDoDragDrop(Some(window), &data, None, DROPEFFECT_COPY);
        }
        for id in ids { ILFree(Some(id)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_clipboard_takes_files_and_words() {
        let f = std::env::temp_dir().join("لقطة.mp4");
        assert!(copy_files(&[f.clone(), f.clone()]));
        unsafe {
            assert!(IsClipboardFormatAvailable(CF_HDROP.0 as u32).is_ok());
            OpenClipboard(None).unwrap();
            let h = HDROP(GetClipboardData(CF_HDROP.0 as u32).unwrap().0);
            assert_eq!(DragQueryFileW(h, u32::MAX, None), 2);
            let mut b = [0u16; 300];
            DragQueryFileW(h, 1, Some(&mut b));
            assert_eq!(rune_win::from_wide(&b), f.to_string_lossy());
            CloseClipboard().unwrap();
        }
        assert!(copy_text("https://streamable.com/x"));
    }
    #[test]
    fn a_picture_for_paint() {
        let d = dib(1, 2, &[1, 2, 3, 255, 4, 5, 6, 255]).unwrap();
        assert_eq!(&d[40..], &[4, 5, 6, 0, 1, 2, 3, 0]);
        assert!(dib(2, 2, &[0; 4]).is_none());
    }
}
