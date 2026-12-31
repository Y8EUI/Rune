//! The replay's file on a drive: whole megabytes straight to the disk, past Windows's cache (which would fill the game's
//! memory with them). The replay's own outlives a crash, for `recover`; any other goes with the process whatever ends it.
use crate::recover::Notes;
use rune_core::ring::{ENTRY, RingStore};
use rune_win::wide;
use std::io;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use windows::Win32::Foundation::*;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::{OVERLAPPED, OVERLAPPED_0, OVERLAPPED_0_0};
use windows::core::PCWSTR;

/// What a replay that can outlive a crash consists of, by extension.
pub const PARTS: [&str; 4] = ["note", "new", "ring", "map"];
/// Beside the blocks: their index, and the note with their key.
struct Kept { ring: PathBuf, map: Option<std::fs::File>, notes: Arc<Notes> }
pub struct WinStore { file: HANDLE, capacity: u64, folder: Option<PathBuf>, kept: Option<Kept> }
/// Tests: what closes now was a crash.
#[cfg(test)]
pub static ABANDON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
unsafe impl Send for WinStore {}

fn io(e: windows::core::Error) -> io::Error { io::Error::from_raw_os_error(if e.code().0 as u32 >> 16 == 0x8007 { e.code().0 & 0xFFFF } else { e.code().0 }) }

impl WinStore {
    /// Takes all its room at once. `own_folder`: the folder is Rune's and goes when it is empty. `keep`: a
    /// crash leaves the file, with its index, for the next start.
    pub fn new(path: &Path, capacity: u64, own_folder: bool, keep: bool) -> io::Result<WinStore> {
        let folder = path.parent().unwrap_or(Path::new("."));
        if !folder.is_dir() {
            std::fs::create_dir_all(folder)?;
            if own_folder { unsafe { let _ = SetFileAttributesW(PCWSTR(wide(folder).as_ptr()), FILE_ATTRIBUTE_HIDDEN); } }
        }
        unsafe {
            let file = CreateFileW(PCWSTR(wide(path).as_ptr()), (GENERIC_READ | GENERIC_WRITE).0 | DELETE.0, FILE_SHARE_READ | FILE_SHARE_DELETE, None, CREATE_ALWAYS,
                FILE_FLAG_NO_BUFFERING | if keep { Default::default() } else { FILE_FLAG_DELETE_ON_CLOSE } | FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, None).map_err(io)?;
            let kept = keep.then(|| Kept {
                ring: path.into(),
                map: std::fs::File::create(path.with_extension("map")).inspect_err(|e| rune_core::warn!("replay: no index for a crash: {e}")).ok(),
                notes: Arc::new(Notes::new(path)),
            });
            let s = WinStore { file, capacity, folder: own_folder.then(|| folder.to_path_buf()), kept };
            let size = FILE_END_OF_FILE_INFO { EndOfFile: capacity as i64 };
            SetFileInformationByHandle(file, FileEndOfFileInfo, &size as *const _ as _, size_of_val(&size) as u32).map_err(io)?;
            Ok(s)
        }
    }
    /// The file of a program that ended, to read.
    pub fn left(path: &Path) -> io::Result<WinStore> {
        let capacity = std::fs::metadata(path)?.len();
        let file = unsafe { CreateFileW(PCWSTR(wide(path).as_ptr()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_DELETE, None, OPEN_EXISTING, FILE_FLAG_NO_BUFFERING, None).map_err(io)? };
        Ok(WinStore { file, capacity, folder: None, kept: None })
    }
    pub fn notes(&self) -> Option<Arc<Notes>> { self.kept.as_ref().map(|k| k.notes.clone()) }
    fn at(at: u64) -> OVERLAPPED { OVERLAPPED { Anonymous: OVERLAPPED_0 { Anonymous: OVERLAPPED_0_0 { Offset: at as u32, OffsetHigh: (at >> 32) as u32 } }, ..Default::default() } }
}
impl RingStore for WinStore {
    fn write(&mut self, at: u64, block: &[u8]) -> io::Result<()> {
        let (mut n, mut o) = (0, Self::at(at));
        unsafe { WriteFile(self.file, Some(block), Some(&mut n), Some(&mut o)).map_err(io)?; }
        if n as usize == block.len() { Ok(()) } else { Err(io::ErrorKind::WriteZero.into()) }
    }
    fn read(&mut self, at: u64, buf: &mut [u8]) -> io::Result<()> {
        let (want, mut n, mut o) = (buf.len(), 0, Self::at(at));
        unsafe { ReadFile(self.file, Some(buf), Some(&mut n), Some(&mut o)).map_err(io)?; }
        if n as usize == want { Ok(()) } else { Err(io::ErrorKind::UnexpectedEof.into()) }
    }
    fn capacity(&self) -> u64 { self.capacity }
    /// Through Windows's cache: a crash of Rune loses nothing of it, a power cut the last seconds.
    fn index(&mut self, at: u64, entry: &[u8; ENTRY]) {
        if let Some(k) = &mut self.kept && let Some(m) = &k.map && let Err(e) = m.seek_write(entry, at) { rune_core::warn!("replay: the index ends: {e}"); k.map = None; }
    }
}
impl Drop for WinStore {
    fn drop(&mut self) {
        #[cfg(test)]
        if ABANDON.load(std::sync::atomic::Ordering::Relaxed) { unsafe { let _ = CloseHandle(self.file); } return; }
        if let Some(k) = &mut self.kept {
            // The key first.
            k.notes.close();
            k.map = None;
            let gone = FILE_DISPOSITION_INFO { DeleteFile: true.into() };
            unsafe { let _ = SetFileInformationByHandle(self.file, FileDispositionInfo, &gone as *const _ as _, size_of_val(&gone) as u32); }
        }
        unsafe { let _ = CloseHandle(self.file); }
        if let Some(k) = &self.kept { for e in ["ring", "map"] { let _ = std::fs::remove_file(k.ring.with_extension(e)); } }
        if let Some(f) = &self.folder { let _ = std::fs::remove_dir(f); }
    }
}

/// "D:" of a path, or None (a network folder).
pub fn drive_of(p: &Path) -> Option<String> {
    let s = p.to_str()?;
    (s.as_bytes().get(1) == Some(&b':')).then(|| s[..2].to_uppercase())
}
fn fixed(drive: &str) -> bool { const FIXED: u32 = 3; unsafe { GetDriveTypeW(PCWSTR(wide(format!("{drive}\\")).as_ptr())) == FIXED } }

/// Where the replay's file goes, the best place first: the chosen drive, the clips' own, Rune's folder.
pub fn places(chosen: Option<&str>, clips: &Path) -> Vec<(PathBuf, bool)> {
    let own = rune_core::paths::local().join("replay");
    let mut v = vec![];
    if !rune_core::paths::own_data() {
        let home = drive_of(&own);
        for d in [chosen.map(|d| d.trim_end_matches('\\').to_uppercase()), drive_of(clips)].into_iter().flatten() {
            if Some(&d) == home.as_ref() { break; }
            if fixed(&d) { v.push((PathBuf::from(format!("{d}\\.rune")), true)); }
        }
    }
    v.push((own, true));
    v
}
/// A replay file's name, "replay-1234.ring" and its like: what it is, whose, and which part.
pub fn ours(f: &Path) -> Option<(&str, &str, &str)> {
    let (name, pid) = f.file_stem()?.to_str()?.rsplit_once('-')?;
    let ext = f.extension()?.to_str()?;
    (matches!(name, "replay" | "camera" | "screen" | "left") && !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && PARTS.contains(&ext)).then_some((name, pid, ext))
}
/// Removes replay files an end without a goodbye left, once `recover::take` had its look. One in use stays, with what belongs to it.
pub fn sweep(chosen: Option<&str>, clips: &Path) {
    for (folder, own) in places(chosen, clips) { sweep_in(&folder, own); }
}
fn sweep_in(folder: &Path, own: bool) {
    let mut gone = 0;
    for f in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let f = f.path();
        let Some((name, _, ext)) = ours(&f) else { continue };
        let ring = f.with_extension("ring");
        if name == "left" || ring.exists() && !rune_core::library::unused(&ring) { continue; }
        if std::fs::remove_file(&f).is_ok() && ext == "ring" { gone += 1; }
    }
    if gone > 0 { rune_core::info!("replay: {gone} left files removed in {}", folder.display()); if own { let _ = std::fs::remove_dir(folder); } }
}
/// Opens the file at the first place with room for `bytes` (less, down to 256 MB, where the drive has less) and a
/// gigabyte beside it.
pub fn open(name: &str, chosen: Option<&str>, clips: &Path, bytes: u64, keep: bool) -> Option<WinStore> {
    const LEAST: u64 = 256 << 20;
    // A name of its own: a save may still read the one before.
    static SERIAL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let serial = SERIAL.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 1000;
    for (folder, own) in places(chosen, clips) {
        let room = crate::perf::free_bytes(&folder).unwrap_or(0).saturating_sub(1 << 30);
        let least = bytes.min(LEAST);
        let bytes = bytes.min(room) >> 20 << 20;
        if bytes < least { rune_core::warn!("replay: no room in {}", folder.display()); continue; }
        match WinStore::new(&folder.join(format!("{name}-{}{serial:03}.ring", std::process::id())), bytes, own, keep) {
            Ok(s) => { rune_core::info!("replay: {} MB in {}", bytes >> 20, folder.display()); return Some(s); }
            Err(e) => rune_core::warn!("replay: {} cannot be used: {e}", folder.display()),
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::ring::BLOCK;
    #[repr(align(4096))]
    struct Page([u8; BLOCK]);
    #[test]
    fn blocks_come_back_and_the_file_goes() {
        let dir = std::env::temp_dir().join(format!("rune-store-{}", std::process::id()));
        let path = dir.join("replay-1.ring");
        let mut s = WinStore::new(&path, 4 * BLOCK as u64, true, false).unwrap();
        let mut b: Box<Page> = unsafe { Box::new_zeroed().assume_init() };
        b.0.fill(7);
        s.write(3 * BLOCK as u64, &b.0).unwrap();
        b.0.fill(9);
        s.write(0, &b.0).unwrap();
        s.read(3 * BLOCK as u64, &mut b.0).unwrap();
        assert!(b.0.iter().all(|&x| x == 7));
        assert!(path.exists());
        for n in ["replay-12.ring", "replay-12.map", "replay-13.note", "replay-1.map", "left-9.ring", "mine.ring", "x-1.mp4"] { std::fs::write(dir.join(n), "x").unwrap(); }
        std::fs::rename(dir.join("x-1.mp4"), dir.join("notes.txt")).unwrap();
        sweep_in(&dir, true);
        assert!(path.exists() && !dir.join("replay-12.ring").exists() && dir.join("mine.ring").exists() && dir.join("notes.txt").exists());
        assert!(!dir.join("replay-12.map").exists() && !dir.join("replay-13.note").exists() && dir.join("replay-1.map").exists() && dir.join("left-9.ring").exists());
        for n in ["mine.ring", "notes.txt", "replay-1.map", "left-9.ring"] { std::fs::remove_file(dir.join(n)).unwrap(); }
        drop(s);
        assert!(!path.exists() && !dir.exists());
    }
}
