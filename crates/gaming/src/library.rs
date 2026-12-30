//! The games installed on this PC, read from the launchers' own files and registry keys; nothing is started or asked online.
use crate::steam;
use crate::util::{file_name, file_stem, files};
use rune_win::reg;
use std::path::{Path, PathBuf};
use windows::Win32::Storage::FileSystem::GetLogicalDrives;
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;

/// An installed game: the program that draws it, and its picture (Steam's header) when there is one.
#[derive(Clone, Debug, PartialEq)]
pub struct Game { pub name: String, pub folder: PathBuf, pub exe: PathBuf, pub picture: Option<PathBuf> }

/// Every installed game, by name. Reads many folders: call it off the window's thread.
pub fn games() -> Vec<Game> {
    let mut all = steam_games();
    all.extend(gog());
    all.extend(epic());
    all.extend(by_install_keys());
    all.extend(xbox());
    let mut seen = std::collections::HashSet::new();
    all.retain(|g| seen.insert(g.exe.to_string_lossy().to_lowercase()));
    all.sort_by_cached_key(|g| g.name.to_lowercase());
    all
}

/// Steam's own runtimes and tools that land in steamapps\common like games.
const STEAM_TOOLS: [u32; 10] = [228980, 1070560, 1391110, 1628350, 250820, 431960, 1493710, 2180100, 2805730, 961940];

/// An installed Steam app: its id, name, and folder (which may be gone).
pub struct SteamApp { pub id: u32, pub name: String, pub folder: PathBuf }

/// Steam's library folders ("…\steamapps"): its own, then those libraryfolders.vdf lists.
fn steam_libraries(steam: &Path) -> Vec<PathBuf> {
    let mut all = vec![steam.join("steamapps")];
    if let Ok(vdf) = std::fs::read_to_string(all[0].join("libraryfolders.vdf")) {
        for path in steam::kv::fields(&vdf, "path") {
            let apps = Path::new(&path.replace(r"\\", r"\")).join("steamapps");
            if !all.iter().any(|a| a.to_string_lossy().eq_ignore_ascii_case(&apps.to_string_lossy())) { all.push(apps); }
        }
    }
    all.retain(|a| a.is_dir());
    all
}
fn read_manifest(apps: &Path, file: &Path) -> Option<SteamApp> {
    let acf = String::from_utf8_lossy(&std::fs::read(file).ok()?).into_owned();
    let field = |k| steam::kv::fields(&acf, k).next().filter(|v| !v.is_empty());
    Some(SteamApp { id: field("appid")?.parse().ok()?, name: field("name")?.into(), folder: apps.join("common").join(field("installdir")?) })
}
fn manifests(apps: &Path) -> impl Iterator<Item = SteamApp> {
    files(apps, 0, &|n| n.starts_with("appmanifest_") && n.ends_with(".acf")).into_iter().filter_map(move |f| read_manifest(apps, &f))
}
/// One Steam app, from its manifest in whichever library holds it.
pub fn steam_app(steam: &Path, id: u32) -> Option<SteamApp> {
    steam_libraries(steam).iter().find_map(|apps| read_manifest(apps, &apps.join(format!("appmanifest_{id}.acf"))))
}
/// The Steam id of the game a program belongs to (its library's manifest names the game's folder).
pub fn steam_id(exe: &Path) -> Option<u32> {
    let full = exe.to_string_lossy().replace('/', r"\");
    let at = full.to_ascii_lowercase().find(r"\steamapps\common\")?;
    let apps = PathBuf::from(&full[..at + r"\steamapps".len()]);
    let dir = full[at + r"\steamapps\common\".len()..].split('\\').next()?.to_lowercase();
    manifests(&apps).find(|a| file_name(&a.folder).to_lowercase() == dir).map(|a| a.id)
}
/// Steam's header picture for an app, wherever its library cache keeps it (the newer one nests it a folder deeper).
pub fn steam_picture(steam: &Path, id: u32) -> Option<PathBuf> {
    let cache = steam.join(r"appcache\librarycache");
    let old = cache.join(format!("{id}_header.jpg"));
    if old.exists() { return Some(old); }
    let all = files(&cache.join(id.to_string()), 2, &|n| matches!(n, "header.jpg" | "library_header.jpg" | "library_600x900.jpg"));
    ["header.jpg", "library_header.jpg", "library_600x900.jpg"].iter().find_map(|n| all.iter().find(|p| file_name(p).eq_ignore_ascii_case(n)).cloned())
}
/// The header picture of the installed Steam game whose folder holds a program of this name (no ".exe"). Reads every game's folder.
pub fn steam_picture_for(steam: &Path, program: &str) -> Option<PathBuf> {
    let exe = format!("{}.exe", program.to_lowercase());
    steam_libraries(steam).iter().flat_map(|apps| manifests(apps).collect::<Vec<_>>())
        .find(|a| !STEAM_TOOLS.contains(&a.id) && !files(&a.folder, 3, &|n| n == exe).is_empty()).and_then(|a| steam_picture(steam, a.id))
}

fn steam_games() -> Vec<Game> {
    let Some(steam) = steam::folder() else { return vec![] };
    let mut all = vec![];
    for apps in steam_libraries(&steam) {
        for a in manifests(&apps).filter(|a| !STEAM_TOOLS.contains(&a.id)) {
            if let Some(exe) = program(&a.folder, Some(&a.name)) { all.push(Game { picture: steam_picture(&steam, a.id), name: a.name, folder: a.folder, exe }); }
        }
    }
    all
}
fn gog() -> Vec<Game> {
    let root = r"SOFTWARE\WOW6432Node\GOG.com\Games";
    reg::subkeys(HKEY_LOCAL_MACHINE, root).iter().filter_map(|id| {
        let value = |v| reg::read_string(HKEY_LOCAL_MACHINE, &format!(r"{root}\{id}"), v);
        let (name, folder) = (value("gameName")?, PathBuf::from(value("path")?));
        if !folder.is_dir() { return None; }
        let exe = value("exe").map(PathBuf::from).filter(|e| e.is_file()).or_else(|| program(&folder, Some(&name)))?;
        Some(Game { name, folder, exe, picture: None })
    }).collect()
}
fn epic() -> Vec<Game> {
    let Some(data) = std::env::var_os("ProgramData") else { return vec![] };
    files(&Path::new(&data).join(r"Epic\EpicGamesLauncher\Data\Manifests"), 0, &|n| n.ends_with(".item")).iter().filter_map(|f| {
        let item: serde_json::Value = serde_json::from_slice(&std::fs::read(f).ok()?).ok()?;
        let (name, folder) = (item["DisplayName"].as_str()?.to_string(), PathBuf::from(item["InstallLocation"].as_str()?));
        if !folder.is_dir() { return None; }
        let exe = program(&folder, Some(&name)).or_else(|| Some(folder.join(item["LaunchExecutable"].as_str()?)).filter(|e| e.is_file()))?;
        Some(Game { name, folder, exe, picture: None })
    }).collect()
}
/// Ubisoft Connect and the EA app: a key per game with its folder.
fn by_install_keys() -> Vec<Game> {
    [(r"SOFTWARE\WOW6432Node\Ubisoft\Launcher\Installs", "InstallDir"), (r"SOFTWARE\WOW6432Node\EA Games", "Install Dir")].iter().flat_map(|(root, value)| {
        reg::subkeys(HKEY_LOCAL_MACHINE, root).into_iter().filter_map(move |key| {
            let folder = PathBuf::from(reg::read_string(HKEY_LOCAL_MACHINE, &format!(r"{root}\{key}"), value)?.replace('/', r"\").trim_end_matches('\\'));
            let name = file_name(&folder);
            Some(Game { exe: program(&folder, Some(&name))?, name, folder, picture: None })
        })
    }).collect()
}
/// The Xbox app's games: each drive's .GamingRoot names its folder, each game's MicrosoftGame.config its name and program.
fn xbox() -> Vec<Game> {
    let drives = unsafe { GetLogicalDrives() };
    let mut all = vec![];
    for drive in (0..26u8).filter(|i| drives >> i & 1 != 0).map(|i| format!(r"{}:\", (b'A' + i) as char)) {
        let Some(root) = std::fs::read(Path::new(&drive).join(".GamingRoot")).ok().and_then(|b| gaming_root(&b)) else { continue };
        for game in std::fs::read_dir(Path::new(&drive).join(root)).into_iter().flatten().flatten() {
            let folder = game.path().join("Content");
            let config = std::fs::read(folder.join("MicrosoftGame.config")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let name = attribute(&config, "ShellVisuals", "DefaultDisplayName").filter(|n| !n.starts_with("ms-resource")).unwrap_or_else(|| file_name(&game.path()));
            let exe = attribute(&config, "Executable", "Name").map(|e| folder.join(e)).filter(|e| e.is_file() && !is_helper(&file_name(e))).or_else(|| program(&folder, Some(&name)));
            if let Some(exe) = exe { all.push(Game { name, folder, exe, picture: None }); }
        }
    }
    all
}
/// ".GamingRoot": "RGBX", a count, then the folder in UTF-16.
fn gaming_root(b: &[u8]) -> Option<String> {
    let text: Vec<u16> = b.strip_prefix(b"RGBX")?.get(4..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    Some(String::from_utf16_lossy(&text).trim_matches('\\').to_string()).filter(|s| !s.is_empty() && !s.contains(':'))
}
/// An attribute of the first element of this name.
fn attribute(xml: &str, element: &str, name: &str) -> Option<String> {
    let tag = xml.split(&format!("<{element}")).skip(1).find(|t| t.starts_with(char::is_whitespace))?;
    let tag = &tag[..tag.find('>')?];
    let value = tag.split(&format!("{name}=\"")).nth(1)?;
    Some(value[..value.find('"')?].replace("&apos;", "'").replace("&quot;", "\"").replace("&amp;", "&")).filter(|v| !v.is_empty())
}

/// Programs in a game's folder that are not the game: crash reporters, installers, launchers, runtimes, anti-cheats.
fn is_helper(name: &str) -> bool {
    let n = name.to_lowercase();
    ["crash", "unins", "setup", "redist", "launcher", "helper", "report", "dotnet", "prereq", "anticheat", "battleye", "beservice", "start_protected", "installer",
        "cefprocess", "update"].iter().any(|w| n.contains(w))
}
/// The program that draws the game in `folder`, three folders down at most: an Unreal game's shipped one, else the biggest of the
/// shallowest named like the game or its folder, else of those that only start alike, else of any that is no helper.
pub fn program(folder: &Path, name: Option<&str>) -> Option<PathBuf> {
    let exes = files(folder, 3, &|n| n.ends_with(".exe") && !is_helper(n));
    if let Some(shipped) = exes.iter().find(|e| file_name(e).to_lowercase().contains("-win64-shipping")) { return Some(shipped.clone()); }
    let names = [name.map(plain).unwrap_or_default(), plain(&file_name(folder))];
    exes.into_iter().min_by_key(|e| {
        let own = plain(&file_stem(e));
        let named = names.iter().map(|n| alike(&own, n)).max();
        let size = std::fs::metadata(e).map_or(0, |m| m.len());
        (std::cmp::Reverse(named), e.components().count(), std::cmp::Reverse(size))
    })
}
fn plain(s: &str) -> String { s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect() }
/// 2: one name holds the other; 1: they only start alike, for 4 letters or more; 0: neither.
fn alike(exe: &str, game: &str) -> u8 {
    if exe.chars().count() < 3 || game.chars().count() < 3 { 0 } else if game.contains(exe) || exe.contains(game) { 2 } else { (exe.chars().zip(game.chars()).take_while(|(a, b)| a == b).count() >= 4) as u8 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::temp;

    fn fake_exe(folder: &Path, name: &str, more: &str) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(name), format!("MZ{more}")).unwrap();
    }
    #[test]
    fn a_games_program_is_told_from_the_others_in_its_folder() {
        let named = |f: &Path, n: Option<&str>| program(f, n).map(|p| file_name(&p)).unwrap_or_default();
        let big = "x".repeat(9000);
        let d = temp("library");
        fake_exe(&d, "UnityCrashHandler64.exe", &big);
        fake_exe(&d, "Hollow Knight.exe", "");
        assert_eq!(named(&d, None), "Hollow Knight.exe");
        fake_exe(&d.join(r"Proj\Binaries\Win64"), "Proj-Win64-Shipping.exe", "");
        assert_eq!(named(&d, None), "Proj-Win64-Shipping.exe");
        let d = temp("skyrim");
        fake_exe(&d, "SkyrimSE.exe", "");
        fake_exe(&d.join("Tools"), "Pandora Behaviour Engine+.exe", &big);
        assert_eq!(named(&d, Some("Skyrim Special Edition")), "SkyrimSE.exe");
        let d = temp("stardew");
        fake_exe(&d, "Stardew Valley.exe", "");
        fake_exe(&d, "StardewModdingAPI.exe", &big);
        assert_eq!(named(&d, Some("Stardew Valley")), "Stardew Valley.exe");
        let d = temp("rpg");
        fake_exe(&d, "Game.exe", "");
        fake_exe(&d.join(r"www\languages\tool"), "Translator.exe", &big);
        assert_eq!(named(&d, Some("Some Story")), "Game.exe");
        assert_eq!(program(Path::new(r"C:\no such folder"), None), None);
    }
    #[test]
    fn a_program_in_a_steam_game_finds_its_id_and_picture() {
        let steam = temp("steam-picture");
        let game = steam.join(r"steamapps\common\Apex Legends");
        std::fs::create_dir_all(game.join("bin")).unwrap();
        std::fs::write(game.join("r5apex_dx12.exe"), "").unwrap();
        std::fs::write(game.join(r"bin\tool.exe"), "").unwrap();
        std::fs::write(steam.join(r"steamapps\appmanifest_1172470.acf"), "\"AppState\"\n{\n\t\"appid\"\t\t\"1172470\"\n\t\"name\"\t\t\"Apex Legends\"\n\t\"installdir\"\t\t\"Apex Legends\"\n}").unwrap();
        let cache = steam.join(r"appcache\librarycache");
        std::fs::create_dir_all(cache.join(r"1172470\abc")).unwrap();
        std::fs::write(cache.join(r"1172470\abc\library_header.jpg"), "").unwrap();
        assert_eq!(steam_picture_for(&steam, "TOOL"), Some(cache.join(r"1172470\abc\library_header.jpg")), "the newer cache, a program a folder down");
        std::fs::write(cache.join("1172470_header.jpg"), "").unwrap();
        assert_eq!(steam_picture_for(&steam, "r5apex_dx12"), Some(cache.join("1172470_header.jpg")));
        assert_eq!(steam_picture_for(&steam, "r5apex"), None);
        assert_eq!(steam_id(&game.join(r"bin\tool.exe")), Some(1172470));
        assert_eq!(steam_id(Path::new(r"D:\Games\Other\a.exe")), None);
        assert_eq!(steam_app(&steam, 1172470).map(|a| (a.name, a.folder)), Some(("Apex Legends".into(), game)));
    }
    #[test]
    fn the_xbox_apps_files_are_read() {
        let mut root = b"RGBX\x01\0\0\0".to_vec();
        root.extend("XboxGames\0".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(gaming_root(&root).as_deref(), Some("XboxGames"));
        assert_eq!(gaming_root(b"RGBX"), None);
        let config = r#"<Game><ExecutableList><Executable Name="Halo.exe" Id="Game"/></ExecutableList><ShellVisuals DefaultDisplayName="Tom &amp; Co" /></Game>"#;
        assert_eq!((attribute(config, "Executable", "Name").as_deref(), attribute(config, "ShellVisuals", "DefaultDisplayName").as_deref()), (Some("Halo.exe"), Some("Tom & Co")));
        assert_eq!(attribute("<Executable Name=", "Executable", "Name"), None);
    }
}
