//! Rune's folders. RUNE_DATA points a test run at a folder of its own.
use std::path::{Path, PathBuf};

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// A run with a data folder of its own never touches what belongs to the installed Rune outside it.
pub fn own_data() -> bool {
    var("RUNE_DATA").is_some()
}
/// Settings: %AppData%\RuneRecorder.
pub fn roaming() -> PathBuf {
    var("RUNE_DATA").unwrap_or_else(|| var("APPDATA").unwrap_or_default().join("RuneRecorder"))
}
/// Big working files (drafts, models, sign-ins, logs): %LocalAppData%\RuneRecorder.
pub fn local() -> PathBuf {
    var("RUNE_DATA").unwrap_or_else(|| var("LOCALAPPDATA").unwrap_or_default().join("RuneRecorder"))
}
pub fn settings_file() -> PathBuf {
    roaming().join("settings.json")
}
/// The original Kairos's settings, read once by a first run.
pub fn original_settings_file() -> Option<PathBuf> {
    if own_data() { None } else { var("APPDATA").map(|d| d.join("Kairos").join("settings.json")) }
}
/// This program's first name was Kairos (KairosRust in its folders): what it kept becomes this one's, once, before anything
/// is read or written here. Its clips stay where they are, the settings say where.
pub fn take_over_first_name() {
    if own_data() { return; }
    let (Some(roaming), Some(local)) = (var("APPDATA"), var("LOCALAPPDATA")) else { return };
    for d in [roaming, local] { take_over(&d.join("KairosRust"), &d.join("RuneRecorder")); }
}
/// What looked for that program's own updates says nothing of this one's; a replay and pictures are made anew.
const NOT_TAKEN: &[&str] = &["update.json", "told.json", "updates", "replay", "logs", "thumbs"];
fn take_over(from: &Path, to: &Path) {
    if !from.is_dir() || to.exists() { return; }
    // In one step when nothing there is open, else file by file.
    if std::fs::rename(from, to).is_err() { copy(from, to, NOT_TAKEN); return; }
    for n in NOT_TAKEN { let p = to.join(n); let _ = if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }; }
}
fn copy(from: &Path, to: &Path, but: &[&str]) {
    if std::fs::create_dir_all(to).is_err() { return; }
    for e in std::fs::read_dir(from).into_iter().flatten().flatten() {
        let n = e.file_name();
        if but.iter().any(|b| n.eq_ignore_ascii_case(b)) { continue; }
        if e.path().is_dir() { copy(&e.path(), &to.join(n), &[]); } else { let _ = std::fs::copy(e.path(), to.join(n)); }
    }
}
pub fn logs() -> PathBuf {
    local().join("logs")
}
/// The folder the program runs from; its shipped files (sounds, fonts...) are under `assets`.
pub fn program() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from)).unwrap_or_default()
}
/// A shipped file: `assets\<sub>` beside the program, or RUNE_ASSETS in development.
pub fn asset(sub: &str) -> PathBuf {
    var("RUNE_ASSETS").unwrap_or_else(|| program().join("assets")).join(sub.replace('/', std::path::MAIN_SEPARATOR_STR))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_first_names_folder_becomes_this_ones_once() {
        let d = std::env::temp_dir().join(format!("rune-first-name-{}", std::process::id()));
        let (old, new) = (d.join("KairosRust"), d.join("RuneRecorder"));
        let put = |p: PathBuf| { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, "x").unwrap(); };
        for copied in [false, true] {
            for f in ["settings.json", "voice/clip-0.wav", "told.json", "updates/setup.exe"] { put(old.join(f)); }
            if copied { copy(&old, &new, NOT_TAKEN); } else { take_over(&old, &new); }
            let there = |f: &str| new.join(f).exists();
            assert!(there("settings.json") && there("voice/clip-0.wav") && !there("told.json") && !there("updates"));
            assert_eq!(old.exists(), copied);
            std::fs::remove_dir_all(&new).unwrap();
        }
        // One that is there already is never written over.
        put(new.join("mine.txt"));
        take_over(&old, &new);
        assert!(old.exists() && !new.join("settings.json").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
