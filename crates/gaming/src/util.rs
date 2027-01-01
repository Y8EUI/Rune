//! Files, shared by this crate's parts.
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::Win32::Security::Cryptography::*;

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
    fn a_file_is_swapped_in_and_hashed() {
        let f = temp("util").join("a.txt");
        write_whole(&f, b"one").unwrap();
        write_whole(&f, b"abc").unwrap();
        assert_eq!(sha256(&f).unwrap(), "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
    }
}
