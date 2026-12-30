//! OneDrive, Dropbox and Google Drive for desktop: their folders on this PC (only read, nothing is opened or changed there), and asking
//! them to keep a file online only.
use crate::{fore, reg, wide};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::core::PCWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider { OneDrive, Dropbox, GoogleDrive }
impl Provider {
    pub fn name(self) -> &'static str { match self { Provider::OneDrive => "OneDrive", Provider::Dropbox => "Dropbox", Provider::GoogleDrive => "Google Drive" } }
    /// Google's streams by itself: there are no local copies to free.
    pub fn frees(self) -> bool { self != Provider::GoogleDrive }
    /// Its app runs: it uploads only then.
    pub fn running(self) -> bool {
        let exe = match self { Provider::OneDrive => "OneDrive", Provider::Dropbox => "Dropbox", Provider::GoogleDrive => "GoogleDriveFS" };
        fore::processes().iter().any(|p| p.2.eq_ignore_ascii_case(exe))
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct Folder { pub provider: Provider, pub path: PathBuf }

/// The providers' folders on this PC, looked for once.
pub fn folders() -> &'static [Folder] {
    static FOUND: OnceLock<Vec<Folder>> = OnceLock::new();
    FOUND.get_or_init(look)
}
/// The same as they are now: one may have been set up since.
pub fn look() -> Vec<Folder> {
    let env = |n: &str| std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from);
    let mut candidates: Vec<(Provider, PathBuf)> = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"].iter().filter_map(|n| env(n)).map(|p| (Provider::OneDrive, p)).collect();
    const ACCOUNTS: &str = r"Software\Microsoft\OneDrive\Accounts";
    for a in reg::subkeys(HKEY_CURRENT_USER, ACCOUNTS) {
        if let Some(f) = reg::read_string(HKEY_CURRENT_USER, &format!(r"{ACCOUNTS}\{a}"), "UserFolder") { candidates.push((Provider::OneDrive, f.into())); }
    }
    for d in ["LOCALAPPDATA", "APPDATA"].iter().filter_map(|n| env(n)) {
        if let Ok(t) = std::fs::read_to_string(d.join("Dropbox").join("info.json")) { candidates.extend(dropbox(&t).into_iter().map(|p| (Provider::Dropbox, p))); }
    }
    candidates.extend(google_drives().into_iter().map(|p| (Provider::GoogleDrive, p)));
    if let Some(h) = env("USERPROFILE") { candidates.push((Provider::GoogleDrive, h.join("My Drive"))); } // mirror mode
    let mut found: Vec<Folder> = vec![];
    for (provider, path) in candidates {
        if path.is_absolute() && !same_or_under_any(&path, &found) && path.is_dir() { found.push(Folder { provider, path }); }
    }
    found
}
fn same_or_under_any(p: &Path, found: &[Folder]) -> bool { found.iter().any(|f| norm(&f.path) == norm(p)) }
fn norm(p: &Path) -> String { p.to_string_lossy().replace('/', "\\").trim_end_matches('\\').to_lowercase() }

/// Each account's folder in Dropbox's info.json.
fn dropbox(json: &str) -> Vec<PathBuf> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    v.as_object().map(|o| o.values().filter_map(|a| a["path"].as_str()).filter(|p| !p.trim().is_empty()).map(PathBuf::from).collect()).unwrap_or_default()
}
/// "My Drive" on Google's own drive letter. Fixed drives only (Google's is one): a network drive can keep the window waiting.
fn google_drives() -> Vec<PathBuf> {
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| letters & 1 << i != 0).filter_map(|i| {
        let root = format!("{}:\\", (b'A' + i) as char);
        let r = wide(&root);
        let mut label = [0u16; 261];
        unsafe {
            if GetDriveTypeW(PCWSTR(r.as_ptr())) != 3 { return None; } // DRIVE_FIXED
            GetVolumeInformationW(PCWSTR(r.as_ptr()), Some(&mut label), None, None, None, None).ok()?;
        }
        crate::from_wide(&label).eq_ignore_ascii_case("Google Drive").then(|| Path::new(&root).join("My Drive"))
    }).collect()
}

/// The provider whose folder holds this one (or is it).
pub fn of(folder: &Path) -> Option<&'static Folder> { under(folder, folders()) }
/// The folder of `found` that holds this one (or is it).
pub fn under<'a>(folder: &Path, found: &'a [Folder]) -> Option<&'a Folder> {
    let p = norm(folder);
    found.iter().find(|f| { let r = norm(&f.path); p == r || p.strip_prefix(&r).is_some_and(|x| x.starts_with('\\')) })
}
/// The files of this folder can be kept online only.
pub fn frees_local(folder: &Path) -> bool { of(folder).is_some_and(|f| f.provider.frees()) }

/// A file was saved: in a OneDrive or Dropbox folder, with the setting on (`output.freeLocalCopies`), only the online copy is kept. Make its
/// thumbnail first: later the file would have to come back for it.
pub fn saved(path: &Path, free_local_copies: bool) {
    if free_local_copies && path.parent().is_some_and(frees_local) { free(path); }
}

const PINNED: u32 = FILE_ATTRIBUTE_PINNED.0;
const UNPINNED: u32 = FILE_ATTRIBUTE_UNPINNED.0;
fn attributes(path: &Path) -> Option<u32> {
    let a = unsafe { GetFileAttributesW(PCWSTR(wide(path).as_ptr())) };
    (a != u32::MAX).then_some(a)
}
fn here(a: u32) -> bool { a & (FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0) == 0 }
fn freed(a: u32) -> u32 { (a | UNPINNED) & !PINNED }
/// Its bytes are here: reading it downloads nothing. One that cannot be asked counts as here.
pub fn is_local(path: &Path) -> bool { attributes(path).is_none_or(here) }
/// Asks the provider to keep the file online only: it lets go of the local copy once it has it all; opening the file brings it back.
pub fn free(path: &Path) {
    if let Some(a) = attributes(path) { unsafe { let _ = SetFileAttributesW(PCWSTR(wide(path).as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(freed(a))); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_and_what_is_in_them() {
        assert_eq!(dropbox(r#"{"personal":{"path":"C:\\D","host":1},"business":{"path":"C:\\B"},"x":3}"#), [PathBuf::from(r"C:\D"), PathBuf::from(r"C:\B")]);
        assert!(dropbox("not json").is_empty() && dropbox("[1]").is_empty());
        let all = [Folder { provider: Provider::OneDrive, path: r"C:\Users\A\OneDrive".into() }];
        assert!(under(Path::new(r"c:\users\a\onedrive\Clips\"), &all).is_some() && under(Path::new(r"C:\Users\A\OneDrive"), &all).is_some());
        assert!(under(Path::new(r"C:\Users\A\OneDrive2\x"), &all).is_none());
        assert!(folders().len() < 10);
    }
    #[test]
    fn attributes_of_the_cloud() {
        assert_eq!(freed(PINNED | 0x20), UNPINNED | 0x20);
        assert!(here(0x20) && !here(FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0) && !here(FILE_ATTRIBUTE_OFFLINE.0));
        assert!(is_local(Path::new(r"C:\nothing\here")));
    }
}
