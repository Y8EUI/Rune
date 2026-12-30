//! Files, one web request and a picture writer, shared by this crate's parts.
use rune_win::wide;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::core::{PCWSTR, w};

/// A Windows handle, closed when dropped.
pub struct Handle(HANDLE);
// SAFETY: a kernel handle is used from any thread.
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Handle {
    pub fn new(h: HANDLE) -> Handle { Handle(h) }
    /// An event nobody set yet; `manual`: it stays set.
    pub fn event(manual: bool) -> windows::core::Result<Handle> { unsafe { CreateEventW(None, manual, false, None).map(Handle) } }
    pub fn get(&self) -> HANDLE { self.0 }
    pub fn set(&self) { unsafe { let _ = SetEvent(self.0); } }
}
impl Drop for Handle { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }

/// Another program has the file open (a sharing or lock violation) or runs it (a mapped section).
pub fn held(e: &io::Error) -> bool { matches!(e.raw_os_error(), Some(32 | 33 | 1224)) }

/// Runs `act` again, a little later each time, up to 3 s while the file is held (an antivirus reading what was just written).
pub fn retry<T>(mut act: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    let (mut wait, mut waited) = (10, 0);
    loop {
        match act() {
            Err(e) if held(&e) && waited < 3000 => {
                std::thread::sleep(Duration::from_millis(wait));
                waited += wait;
                wait = (wait * 2).min(200);
            }
            r => return r,
        }
    }
}

/// Written beside and swapped in: a reader sees the old file or the new one, never half of one.
pub fn write_whole(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let part = PathBuf::from(name);
    let done = std::fs::write(&part, bytes).and_then(|()| retry(|| std::fs::rename(&part, path)));
    if done.is_err() { let _ = std::fs::remove_file(&part); }
    done
}

pub fn sha256(path: &Path) -> io::Result<String> {
    let (bytes, mut hash) = (std::fs::read(path)?, [0u8; 32]);
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, &bytes, &mut hash).ok()?; }
    Ok(hash.iter().map(|b| format!("{b:02X}")).collect())
}

/// Files under `folder` for which `want` holds, `depth` folders down at most; links are not followed, unreadable folders skipped.
pub fn files(folder: &Path, depth: u32, want: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let (mut found, mut left) = (vec![], vec![(folder.to_path_buf(), depth)]);
    while let Some((at, depth)) = left.pop() {
        for e in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            match e.file_type() {
                Ok(t) if t.is_dir() => if depth > 0 { left.push((e.path(), depth - 1)) },
                Ok(t) if t.is_file() && want(&e.file_name().to_string_lossy().to_lowercase()) => found.push(e.path()),
                _ => {}
            }
        }
    }
    found
}

pub fn file_name(p: &Path) -> String { p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
pub fn file_stem(p: &Path) -> String { p.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
pub fn same(a: &str, b: &str) -> bool { a == b || a.to_lowercase() == b.to_lowercase() }

/// What an https address gives, when it answers 200 with at most `max` bytes. Blocks (15 s a step at most).
pub fn get(url: &str, max: usize) -> Option<Vec<u8>> {
    struct Web(*mut core::ffi::c_void);
    impl Drop for Web { fn drop(&mut self) { unsafe { let _ = WinHttpCloseHandle(self.0); } } }
    let own = |h: *mut core::ffi::c_void| (!h.is_null()).then_some(Web(h));
    let (host, path) = url.strip_prefix("https://")?.split_once('/')?;
    let (host, path) = (wide(host), wide(format!("/{path}")));
    unsafe {
        let session = own(WinHttpOpen(w!("Rune"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0))?;
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 15_000, 15_000).ok()?;
        let server = own(WinHttpConnect(session.0, PCWSTR(host.as_ptr()), 443, 0))?;
        let request = own(WinHttpOpenRequest(server.0, w!("GET"), PCWSTR(path.as_ptr()), None, None, std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).ok()?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).ok()?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, None, Some(&mut status as *mut _ as _), &mut size, std::ptr::null_mut()).ok()?;
        if status != 200 { return None; }
        let (mut all, mut block) = (vec![], vec![0u8; 16 << 10]);
        loop {
            let mut n = 0;
            WinHttpReadData(request.0, block.as_mut_ptr() as _, block.len() as u32, &mut n).ok()?;
            if n == 0 { return Some(all); }
            all.extend_from_slice(&block[..n as usize]);
            if all.len() > max { return None; }
        }
    }
}
/// A JPEG or PNG (a page sent in its place is not kept as one).
pub fn is_picture(b: &[u8]) -> bool { b.starts_with(&[0xFF, 0xD8, 0xFF]) || b.starts_with(b"\x89PNG") }

/// RGBA pixels as a PNG file's bytes (stored, not squeezed: Steam's icons are 64 to 256 points wide).
pub fn png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut crcs = [0u32; 256];
    for (i, c) in crcs.iter_mut().enumerate() { *c = (0..8).fold(i as u32, |c, _| if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }); }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let from = out.len();
        out.extend(kind);
        out.extend(data);
        let crc = !out[from..].iter().fold(!0u32, |c, b| crcs[((c ^ *b as u32) & 255) as usize] ^ (c >> 8));
        out.extend(crc.to_be_bytes());
    };
    let mut head = vec![];
    head.extend(width.to_be_bytes());
    head.extend(height.to_be_bytes());
    head.extend([8, 6, 0, 0, 0]);
    chunk(b"IHDR", &head);
    let raw: Vec<u8> = rgba.chunks_exact(width.max(1) as usize * 4).flat_map(|row| std::iter::once(0).chain(row.iter().copied())).collect();
    let mut z = vec![0x78, 0x01];
    let blocks = raw.chunks(0xFFFF).count();
    for (i, b) in raw.chunks(0xFFFF).enumerate() {
        z.push((i + 1 == blocks) as u8);
        z.extend((b.len() as u16).to_le_bytes());
        z.extend((!(b.len() as u16)).to_le_bytes());
        z.extend(b);
    }
    let (a, b) = raw.iter().fold((1u32, 0u32), |(a, b), x| { let a = (a + *x as u32) % 65521; (a, (b + a) % 65521) });
    z.extend((b << 16 | a).to_be_bytes());
    chunk(b"IDAT", &z);
    chunk(b"IEND", &[]);
    out
}

/// A folder of its own for a test, under Windows's temporary one.
#[cfg(test)]
pub fn temp(name: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    let p = std::env::temp_dir().join("rune-tests").join(format!("{name}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&p).unwrap();
    p
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_png_is_whole() {
        let p = png(2, 1, &[255, 0, 0, 255, 0, 255, 0, 128]);
        assert!(is_picture(&p) && p.ends_with(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]), "the end mark's known checksum");
    }
    #[test]
    fn a_file_is_swapped_in_and_hashed() {
        let f = temp("util").join("a.txt");
        write_whole(&f, b"one").unwrap();
        write_whole(&f, b"abc").unwrap();
        assert_eq!(sha256(&f).unwrap(), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
    }
}
