//! Things the user should know of once: another program that records beside Rune (both encode all the time, so games
//! stutter), and a newer Rune. Looked for at a few moments, off the main thread; read only.
use crate::games;
use rune_core::games::Kind;
use rune_core::{info, warn};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Registry::HKEY_CURRENT_USER;
use windows::core::{PCSTR, s, w};

/// What was told already, each once ever.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Told { recorders: Vec<String>, update: String, /** The Rune that ran last. */ version: String }
impl Told {
    fn file() -> PathBuf { rune_core::paths::local().join("told.json") }
    fn read() -> Told { std::fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }
    fn write(&self) { if let Ok(b) = serde_json::to_vec(self) && let Err(e) = std::fs::write(Self::file(), b) { warn!("tips: {e}"); } }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Recorder { key: String, pub name: String }
impl Recorder {
    pub fn told(&self) { let mut t = Told::read(); if !t.recorders.contains(&self.key) { t.recorders.push(self.key.clone()); t.write(); } }
}
/// Known by their process alone.
const KNOWN: [(&str, &str, &str); 3] = [("steelseriescapturesvc", "moments", "SteelSeries Moments"), ("medal", "medal", "Medal"), ("medalencoder", "medal", "Medal")];

/// The first recorder that runs now and was not told of. OBS never counts: people run it on purpose.
pub fn recorder() -> Option<Recorder> {
    let told = Told::read().recorders;
    let new = |key: &str, name: &str| (!told.iter().any(|t| t == key)).then(|| Recorder { key: key.into(), name: name.into() });
    // Windows's own "Record what happened".
    const DVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
    let on = |v: &str| rune_win::reg::read_u32(HKEY_CURRENT_USER, DVR, v);
    if on("AppCaptureEnabled") != Some(0) && on("HistoricalCaptureEnabled") == Some(1) && let Some(r) = new("gamebar", "Xbox Game Bar") { return Some(r); }
    let running = rune_win::fore::processes();
    for (exe, key, name) in KNOWN { if running.iter().any(|p| p.2.eq_ignore_ascii_case(exe)) && let Some(r) = new(key, name) { return Some(r); } }
    for pid in encoding() {
        let Some((_, _, exe)) = running.iter().find(|p| p.0 == pid) else { continue };
        let path = rune_win::fore::path_of(pid);
        if let Some((key, name)) = behind_encoder(exe, path.as_deref()) && let Some(r) = new(&key, &name) { return Some(r); }
    }
    None
}
/// The recorder whose process holds an NVIDIA encoder; None: a browser, a call, a player, Windows itself, OBS or Rune.
fn behind_encoder(exe: &str, path: Option<&std::path::Path>) -> Option<(String, String)> {
    let key = exe.to_lowercase();
    if key.starts_with("bcastdvr") { return Some(("gamebar".into(), "Xbox Game Bar".into())); }
    if let Some(k) = KNOWN.iter().find(|k| k.0 == key) { return Some((k.1.into(), k.2.into())); }
    if matches!(key.as_str(), "runerecorder" | "runestudio" | "obs64" | "obs32") { return None; }
    if key.starts_with("nv") { return Some(("nvidia".into(), "NVIDIA app".into())); }
    let windows = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
    if path.is_some_and(|p| p.starts_with(&windows)) { return None; }
    if rune_core::games::kind(exe, path, None, &|p| p.exists()) == Kind::NotGame && key != "steam" { return None; }
    let name = path.and_then(games::product).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| exe.into());
    Some((key, name))
}
/// The processes with an NVIDIA encoder session now, as the driver's own library says; none without it.
fn encoding() -> Vec<u32> {
    type Handle = *mut std::ffi::c_void;
    const MOST: usize = 64;
    /// nvmlEncoderSessionInfo_t: eight numbers, the process the second.
    type Session = [u32; 8];
    let mut pids = vec![];
    unsafe {
        let Ok(m) = LoadLibraryExW(w!("nvml.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32) else { return pids };
        struct Library(HMODULE);
        impl Drop for Library { fn drop(&mut self) { unsafe { let _ = windows::Win32::Foundation::FreeLibrary(self.0); } } }
        let m = Library(m);
        let f = |name: PCSTR| GetProcAddress(m.0, name);
        let (Some(init), Some(end), Some(count), Some(card), Some(sessions)) = (f(s!("nvmlInit_v2")), f(s!("nvmlShutdown")), f(s!("nvmlDeviceGetCount_v2")), f(s!("nvmlDeviceGetHandleByIndex_v2")), f(s!("nvmlDeviceGetEncoderSessions"))) else { return pids };
        let init: unsafe extern "C" fn() -> i32 = std::mem::transmute(init);
        let end: unsafe extern "C" fn() -> i32 = std::mem::transmute(end);
        let count: unsafe extern "C" fn(*mut u32) -> i32 = std::mem::transmute(count);
        let card: unsafe extern "C" fn(u32, *mut Handle) -> i32 = std::mem::transmute(card);
        let sessions: unsafe extern "C" fn(Handle, *mut u32, *mut Session) -> i32 = std::mem::transmute(sessions);
        if init() != 0 { return pids; }
        let mut cards = 0;
        if count(&mut cards) == 0 {
            for i in 0..cards {
                let (mut h, mut n, mut all) = (std::ptr::null_mut(), MOST as u32, [Session::default(); MOST]);
                if card(i, &mut h) == 0 && sessions(h, &mut n, all.as_mut_ptr()) == 0 { pids.extend(all.iter().take((n as usize).min(MOST)).map(|s| s[1]).filter(|&p| p > 0)); }
            }
        }
        end();
    }
    pids
}

/// The newer Rune the last look found, until its card is closed.
pub fn update() -> Option<String> {
    let kept = kept()?;
    let v = kept["found"]["version"].as_str()?;
    (kept["dismissed"] != v && rune_core::info::newer(v, rune_core::info::VERSION)).then(|| v.into())
}
fn kept() -> Option<serde_json::Value> { serde_json::from_slice(&std::fs::read(rune_core::paths::local().join("update.json")).ok()?).ok() }
/// A day went by since the last look (a clock set back never stops them).
pub fn due() -> bool {
    let last = kept().and_then(|k| k["looked"].as_u64()).unwrap_or(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    now < last || now - last >= 24 * 3600
}
/// The daily look, by the window's program without a window (it knows the way there; this one stays small). Some: a version
/// the user was not told of.
pub fn look_for_update() -> Option<String> {
    match rune_win::spawn_beside(rune_core::info::UI_EXE, &["--look-for-update"]) { Ok(mut c) => { let _ = c.wait(); } Err(e) => warn!("update: {e}") }
    let v = update()?;
    if Told::read().update == v { return None; }
    info!("update: {v} is there");
    Some(v)
}
/// Another version ran here last: an update went in since. Once.
pub fn updated() -> bool {
    let mut t = Told::read();
    if t.version == rune_core::info::VERSION { return false; }
    // Before 2.1 it was not written down: whoever looked for updates had one.
    let older = if t.version.is_empty() { kept().is_some() } else { rune_core::info::newer(rune_core::info::VERSION, &t.version) };
    t.version = rune_core::info::VERSION.into();
    t.write();
    older
}
pub fn update_told(v: &str) { let mut t = Told::read(); t.update = v.into(); t.write(); }

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    #[test]
    fn who_records() {
        let of = |exe: &str, path: &str| behind_encoder(exe, Some(Path::new(path))).map(|r| r.0);
        assert_eq!(of("nvcontainer", r"C:\Program Files\NVIDIA Corporation\NvContainer\nvcontainer.exe").as_deref(), Some("nvidia"));
        assert_eq!(of("Medal", r"C:\Users\x\AppData\Local\Medal\Medal.exe").as_deref(), Some("medal"));
        assert_eq!(of("bcastdvrUserService", r"C:\Windows\System32\bcastdvr.exe").as_deref(), Some("gamebar"));
        for (exe, path) in [("obs64", r"C:\Program Files\obs-studio\bin\64bit\obs64.exe"), ("RuneRecorder", r"C:\K\RuneRecorder.exe"), ("chrome", r"C:\Program Files\Google\Chrome\Application\chrome.exe"), ("Discord", r"C:\Users\x\AppData\Local\Discord\app-1\Discord.exe")] { assert_eq!(of(exe, path), None, "{exe}"); }
        // No NVIDIA card here: nothing, and no crash.
        let _ = encoding();
        let _ = recorder();
    }
}
