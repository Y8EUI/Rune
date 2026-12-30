//! Earlier versions could put a look (a ReShade copy) beside a game's program. Rune does so no more: this takes off what is still
//! there and puts back what was moved aside, so the folder is as it was. The names are those of the version that wrote them.
use crate::util::{file_name, file_stem, same, sha256, write_whole};
use rune_core::{info, warn};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};

const CONFIG: &str = "KairosFilters.ini";
const PRESET: &str = "KairosFilters.preset.ini";
const LIST: &str = "kairos-filters.json";
const FOLDER: &str = "kairos-filters";
const EFFECT: &str = r"kairos-filters\Kairos.fx";
const NEW: &str = r"kairos-filters\new.dll";
const LOG: &str = "kairosfilters.log";
const BACKUP: &str = ".kairos-backup";
const PROXIES: [&str; 7] = ["dxgi.dll", "d3d9.dll", "d3d10.dll", "d3d11.dll", "d3d12.dll", "opengl32.dll", "dinput8.dll"];
/// The builds placed before the list kept their hash.
const BEFORE_HASHES: [&str; 2] = ["818CF3BC5EF000E2D32A1591B410ADFB4AA2EC8438FC03E27A42D3F0B795AFED", "3022E7572136C2E8B1B12661FE1D0C33621D8E6B79B51EA95A79F89A286A85E6"];

/// The list beside the game: the files put, those moved aside, and the hash of the DLL written: one that no longer has it is
/// another mod's since, never deleted.
#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Placed { files: Vec<String>, moved_aside: Vec<String>, #[serde(default)] wrote: Option<String> }
fn is_proxy(name: &str) -> bool { PROXIES.iter().any(|p| p.eq_ignore_ascii_case(name)) }
impl Placed {
    /// Only names that were written are taken from it: a list naming a file elsewhere never has it moved or deleted.
    fn read(folder: &Path) -> Option<Placed> {
        let mut p: Placed = serde_json::from_slice(&std::fs::read(folder.join(LIST)).ok()?).ok()?;
        p.files.retain(|f| is_proxy(f) || [CONFIG, PRESET, EFFECT].iter().any(|o| o.eq_ignore_ascii_case(f)));
        p.moved_aside.retain(|f| is_proxy(f));
        Some(p)
    }
    fn ours(&self, path: &Path) -> bool { !path.exists() || sha256(path).is_ok_and(|h| match &self.wrote { Some(w) => *w == h, None => BEFORE_HASHES.contains(&h.as_str()) }) }
}
/// Gone, or was never there.
fn delete(path: &Path) -> bool { match std::fs::remove_file(path) { Ok(()) => true, Err(e) => e.kind() == io::ErrorKind::NotFound } }

/// Ok(false): the game holds a file; the rest waits for the next try.
fn remove(exe: &Path) -> io::Result<bool> {
    let folder = exe.parent().unwrap_or(Path::new(""));
    let Some(mut placed) = Placed::read(folder) else { return Ok(true) };
    let theirs: Vec<String> = placed.files.iter().filter(|f| is_proxy(f) && !placed.ours(&folder.join(f))).cloned().collect();
    placed.files.retain(|f| !theirs.contains(f) && !delete(&folder.join(f)));
    let mut all = placed.files.is_empty();
    delete(&folder.join(NEW));
    for log in crate::util::files(folder, 0, &|n| n.starts_with(LOG)) { all &= delete(&log); }
    let _ = std::fs::remove_dir(folder.join(FOLDER));
    if !all { write_whole(&folder.join(LIST), &serde_json::to_vec_pretty(&placed)?)?; return Ok(false); }
    for name in &placed.moved_aside {
        let (aside, back) = (folder.join(format!("{name}{BACKUP}")), folder.join(name));
        if aside.exists() && !back.exists() { std::fs::rename(aside, back)?; }
    }
    std::fs::remove_file(folder.join(LIST))?;
    Ok(true)
}

/// The programs an earlier version's settings name (`Settings::more`, where what this version does not know stays).
pub fn programs(more: &serde_json::Map<String, serde_json::Value>) -> Vec<PathBuf> {
    let Some(f) = more.get("filters") else { return vec![] };
    let list = |name: &str| f[name].as_array().cloned().unwrap_or_default();
    list("games").iter().filter_map(|g| g["exe"].as_str()).chain(list("leftovers").iter().filter_map(|l| l.as_str())).map(PathBuf::from).filter(|p| p.is_absolute()).collect()
}
/// Takes it off every one of these games; one that runs now waits for the next start. Costs a look at a file for each.
pub fn clean(programs: &[PathBuf]) {
    let mut running: Option<Vec<String>> = None;
    for exe in programs {
        if !exe.parent().is_some_and(|d| d.join(LIST).is_file()) { continue; }
        if running.get_or_insert_with(|| rune_win::fore::processes().into_iter().map(|p| p.2).collect()).iter().any(|p| same(p, &file_stem(exe))) { continue; }
        match remove(exe) { Ok(true) => info!("an old look was taken off {}", file_name(exe)), Ok(false) => {} Err(e) => warn!("an old look stays at {}: {e}", file_name(exe)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::temp;
    fn put(d: &Path, hash_of: &str) -> PathBuf {
        std::fs::create_dir_all(d.join(FOLDER)).unwrap();
        for (f, t) in [("Game.exe", "game"), ("save.dat", "the game's own"), ("dxgi.dll", "our copy"), (CONFIG, "c"), (PRESET, "p"), (EFFECT, "e"), (NEW, "half"), ("KairosFilters.log", "l"), ("dxgi.dll.kairos-backup", "someone else's mod")] { std::fs::write(d.join(f), t).unwrap(); }
        let sum = d.join("sum");
        std::fs::write(&sum, hash_of).unwrap();
        let hash = sha256(&sum).unwrap();
        std::fs::remove_file(sum).unwrap();
        std::fs::write(d.join(LIST), serde_json::json!({ "Files": ["dxgi.dll", CONFIG, PRESET, EFFECT, r"..\outside.txt"], "MovedAside": ["dxgi.dll"], "Wrote": hash }).to_string()).unwrap();
        d.join("Game.exe")
    }
    fn names(d: &Path) -> Vec<String> { let mut v: Vec<String> = std::fs::read_dir(d).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect(); v.sort(); v }

    #[test]
    fn the_games_folder_is_as_it_was() {
        let d = temp("old-look");
        std::fs::write(d.parent().unwrap().join("outside.txt"), "not the game's").unwrap();
        let exe = put(&d, "our copy");
        clean(&[exe, d.join(r"none\x.exe")]);
        assert_eq!(names(&d), ["Game.exe", "dxgi.dll", "save.dat"]);
        assert_eq!(std::fs::read_to_string(d.join("dxgi.dll")).unwrap(), "someone else's mod");
        assert!(d.parent().unwrap().join("outside.txt").exists());
    }
    #[test]
    fn a_mod_that_took_the_name_since_stays_and_a_held_file_waits() {
        let d = temp("old-look-mod");
        put(&d, "what was written");
        assert!(remove(&d.join("Game.exe")).unwrap());
        assert_eq!(std::fs::read_to_string(d.join("dxgi.dll")).unwrap(), "our copy", "no longer the one that was written");
        let d = temp("old-look-held");
        let exe = put(&d, "our copy");
        {
            use std::os::windows::fs::OpenOptionsExt;
            let _game = std::fs::OpenOptions::new().read(true).share_mode(1).open(d.join("dxgi.dll")).unwrap();
            assert!(!remove(&exe).unwrap() && d.join(LIST).exists() && !d.join(CONFIG).exists());
        }
        assert!(remove(&exe).unwrap() && !d.join(LIST).exists());
    }
    #[test]
    fn the_old_settings_name_the_games() {
        let more: serde_json::Map<String, serde_json::Value> = serde_json::from_str(r#"{"filters":{"games":[{"exe":"C:\\g\\a.exe","on":true},{"exe":""}],"leftovers":["D:\\b.exe","b.exe"]}}"#).unwrap();
        assert_eq!(programs(&more), [PathBuf::from(r"C:\g\a.exe"), PathBuf::from(r"D:\b.exe")]);
        assert!(programs(&Default::default()).is_empty());
    }
}
