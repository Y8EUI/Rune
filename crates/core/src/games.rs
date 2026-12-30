//! Which programs are games, by positive signs: a game library's folder, a short list of games installed elsewhere, an
//! engine's build, or Windows's own list. Browsers, players, editors and apps on a browser engine are none, and that is
//! asked first. Nothing is looked up online.
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Game,
    /// No sign either way: in full screen it still counts as playing.
    Unknown,
    /// Over a game: one in front means its game is.
    Overlay,
    NotGame,
}

/// Programs that fill the screen without being games, launchers inside the libraries' folders, menus of games.
const NOT_GAMES: &[&str] = &[
    "runerecorder", "runestudio", "kairos", "kairosstudio", "explorer", "steam", "steamwebhelper", "battle.net", "galaxyclient", "skype", "uplay", "origin", "devenv", "taskmgr",
    "systemsettings", "applicationframehost", "shellexperiencehost", "searchui", "searchhost", "lockapp", "textinputhost",
    "chrome", "msedge", "firefox", "brave", "opera", "opera_gx", "vivaldi", "arc", "discord", "obs64", "vlc", "mpc-hc64", "mpc-be64",
    "potplayermini64", "wmplayer", "microsoft.media.player", "mpv", "powerpnt", "wwahost", "msedgewebview2", "netflix", "video.ui", "plex", "kodi",
    "pickerhost", "consent", "credentialuibroker", "powershell", "powershell_ise", "pwsh", "cmd", "conhost", "windowsterminal", "openconsole", "mintty",
    "startmenuexperiencehost", "screenclippinghost", "snippingtool", "claude", "code", "cursor", "slack", "ms-teams", "teams", "whatsapp",
    "telegram", "spotify", "notion", "zoom", "epicgameslauncher", "riotclientservices", "riotclientux", "riotclientuxrender", "leagueclient",
    "leagueclientux", "leagueclientuxrender", "launcher", "socialclubhelper", "bsglauncher", "rsi launcher", "ffxivboot", "ffxivboot64",
    "ffxivlauncher", "ffxivlauncher64", "minecraft", "minecraftlauncher", "resolve", "adobe premiere pro", "afterfx", "photoshop", "illustrator",
    "blender", "unity", "unity hub", "unrealeditor", "ue4editor", "maya", "3dsmax", "acad", "sldworks", "krita", "clipstudiopaint", "capcut", "obs32",
    "streamlabs obs", "anydesk", "teamviewer", "vmware", "virtualboxvm", "mstsc", "figma", "emulationstation", "retrobat", "es-de", "launchbox",
    "bigbox", "playnite.fullscreenapp", "playnite.desktopapp", "pegasus-fe", "wallpaper32", "wallpaper64", "wallpaperui",
];
const OVERLAYS: &[&str] = &["nvidia overlay", "nvidia share", "radeonsoftware", "gamebar", "gamebarftserver", "overwolf", "losslessscaling"];
/// Sure games whose clips are named after what they run.
const EMULATORS: &[&str] = &[
    "retroarch", "dolphin", "pcsx2-qt", "pcsx2-qtx64", "rpcs3", "ryujinx", "cemu", "ppssppwindows64", "eden", "duckstation", "duckstation-qt-x64-releaseltcg",
    "xemu", "xenia", "xenia_canary", "azahar", "lime3ds", "citra-qt", "melonds", "shadps4", "vita3k", "yuzu", "sudachi", "citron", "flycast", "redream", "mame",
];
/// Often installed outside the libraries, or guarded by an anti-cheat: known by name alone.
const KNOWN: &[&str] = &[
    "overwatch", "wow", "diablo iv", "cod", "robloxplayerbeta", "minecraft.windows", "osu!", "genshinimpact", "starrail", "zenlesszonezero", "wowclassic",
    "hearthstone", "sc2_x64", "d2r", "diablo iii64", "escapefromtarkov", "starcitizen", "aces", "worldoftanks", "pathofexile", "pathofexile_x64",
    "ffxiv_dx11", "blackdesert64", "gw2-64", "eso64",
];
/// The folders game libraries install into, on any drive.
const LIBRARIES: &[&str] = &[
    r"\steamapps\common\", r"\epic games\", r"\gog galaxy\games\", r"\gog games\", r"\ea games\", r"\origin games\", r"\ubisoft game launcher\games\",
    r"\xboxgames\", r"\riot games\", r"\rockstar games\", r"\hoyoplay\games\", r"\amazon games\library\", r"\itch\apps\", r"\battlestate games\",
    r"\roberts space industries\", r"\grinding gear games\", r"\squareenix\", r"\nexon\library\",
];
/// Beside a program on Electron, Chromium, CEF or Firefox.
const BROWSER_FILES: &[&str] = &["icudtl.dat", "chrome_100_percent.pak", r"resources\app.asar", "xul.dll"];
const PAK: &str = "chrome_100_percent.pak";

/// Lower case, letter for letter: a place found in it is the same place in the text it came from.
fn lower(s: &str) -> String { s.replace('/', "\\").to_ascii_lowercase() }
/// A Windows path's folder; None at its root.
pub(crate) fn parent(path: &str) -> Option<&str> { path.trim_end_matches(['\\', '/']).rfind(['\\', '/']).map(|i| &path[..i]).filter(|p| !p.is_empty()) }
pub(crate) fn last(path: &str) -> &str { path.trim_end_matches(['\\', '/']).rsplit(['\\', '/']).next().unwrap_or("") }

/// What has to be looked at on the PC to tell.
pub trait Look {
    fn exists(&self, file: &Path) -> bool;
    /// The names of a folder's folders.
    fn folders(&self, folder: &Path) -> Vec<String>;
    /// Windows lists this very file as a game (HKCU\System\GameConfigStore\Children\*\MatchedExeFullPath).
    fn listed(&self, _exe: &Path) -> bool { false }
}
struct Only<'a>(&'a dyn Fn(&Path) -> bool);
impl Look for Only<'_> {
    fn exists(&self, p: &Path) -> bool { (self.0)(p) }
    fn folders(&self, p: &Path) -> Vec<String> { sub_folders(p) }
}
pub fn sub_folders(p: &Path) -> Vec<String> {
    std::fs::read_dir(p).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| e.file_name().to_string_lossy().into_owned()).collect()
}

/// `exe` without ".exe"; `path` None when Windows keeps it (an anti-cheat guards it); `class` its window's.
pub fn kind(exe: &str, path: Option<&Path>, class: Option<&str>, exists: &dyn Fn(&Path) -> bool) -> Kind {
    kind_with(exe, path, class, &Only(exists))
}
pub fn kind_with(exe: &str, path: Option<&Path>, class: Option<&str>, look: &dyn Look) -> Kind {
    by_name(exe, path.is_some(), class).unwrap_or_else(|| match path { Some(p) => by_path(exe, p, look), None => Kind::Unknown })
}
/// What needs no look at the disk.
fn by_name(exe: &str, has_path: bool, class: Option<&str>) -> Option<Kind> {
    let name = lower(exe);
    let is = |list: &[&str]| list.contains(&name.as_str());
    if is(NOT_GAMES) { return Some(Kind::NotGame); }
    if is(OVERLAYS) { return Some(Kind::Overlay); }
    // An Unreal build, and Minecraft Java by its window (Java's program is every Java app's).
    if name.ends_with("-win64-shipping") || name.ends_with("-wingdk-shipping") || is(&["javaw", "java"]) && matches!(class, Some("GLFW30" | "LWJGL")) { return Some(Kind::Game); }
    (!has_path && (is(KNOWN) || is(EMULATORS))).then_some(Kind::Game)
}
fn by_path(exe: &str, path: &Path, look: &dyn Look) -> Kind {
    let (name, text) = (lower(exe), path.to_string_lossy());
    let place = lower(&text);
    let windows = lower(&std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
    if place.strip_prefix(windows.trim_end_matches('\\')).is_some_and(|rest| rest.starts_with('\\')) { return Kind::NotGame; }
    if LIBRARIES.iter().any(|l| place.contains(l)) || KNOWN.contains(&name.as_str()) || EMULATORS.contains(&name.as_str()) { return Kind::Game; }
    let Some(folder) = parent(&text).map(PathBuf::from) else { return Kind::Unknown };
    // Before Windows's list: an app on a browser engine once marked as a game in the Game Bar is still none.
    let beside = |file: &str| look.exists(&file.split('\\').fold(folder.clone(), |p, part| p.join(part)));
    if BROWSER_FILES.iter().any(|f| beside(f)) { return Kind::NotGame; }
    if beside("UnityPlayer.dll") {
        return if chromium_beside(&folder, look) { Kind::NotGame } else { Kind::Game };
    }
    if chromium_beside(&folder, look) { return Kind::NotGame; }
    if look.listed(path) { Kind::Game } else { Kind::Unknown }
}
/// A Chromium browser keeps its engine in a folder named as its version ("130.0.6723.174").
fn chromium_beside(folder: &Path, look: &dyn Look) -> bool {
    look.folders(folder).iter().any(|f| {
        let parts: Vec<&str> = f.split('.').collect();
        (3..=4).contains(&parts.len()) && parts.iter().all(|p| p.parse::<u32>().is_ok()) && look.exists(&folder.join(f).join(PAK))
    })
}

/// Remembers what each program file was found to be: its folder is looked at once.
pub struct Detector<L: Look> { look: L, known: HashMap<PathBuf, Kind> }
impl<L: Look> Detector<L> {
    pub fn new(look: L) -> Self { Detector { look, known: HashMap::new() } }
    pub fn look_mut(&mut self) -> &mut L { &mut self.look }
    pub fn kind(&mut self, exe: &str, path: Option<&Path>, class: Option<&str>) -> Kind {
        if let Some(k) = by_name(exe, path.is_some(), class) { return k; }
        let Some(path) = path else { return Kind::Unknown };
        match self.known.get(path) {
            // Played for the first time while Rune ran: Windows lists it a little later.
            Some(Kind::Unknown) if self.look.listed(path) => { self.known.insert(path.into(), Kind::Game); Kind::Game }
            Some(&k) => k,
            None => { let k = by_path(exe, path, &self.look); self.known.insert(path.into(), k); k }
        }
    }
}
/// The real disk, and Windows's list as the caller last read it (lower case, `\` between folders).
#[derive(Default)]
pub struct Disk { listed: HashSet<String> }
impl Disk {
    pub fn set_listed(&mut self, paths: impl IntoIterator<Item = String>) { self.listed = paths.into_iter().map(|p| lower(&p)).collect(); }
}
impl Look for Disk {
    fn exists(&self, p: &Path) -> bool { p.exists() }
    fn folders(&self, p: &Path) -> Vec<String> { sub_folders(p) }
    fn listed(&self, exe: &Path) -> bool { !self.listed.is_empty() && self.listed.contains(&lower(&exe.to_string_lossy())) }
}

pub fn is_emulator(exe: &str) -> bool { EMULATORS.contains(&lower(exe).as_str()) }
/// Its clips get a folder of its own: a sure game, or a program Windows keeps closed that is on no list (nearly always a
/// guarded game). Everything else goes to Desktop.
pub fn names_folder(kind: Kind, has_path: bool) -> bool { kind == Kind::Game || kind == Kind::Unknown && !has_path }
/// It counts as playing: a game or an overlay in any window, an unknown program in full screen.
pub fn playing(kind: Kind, full_screen: bool) -> bool { match kind { Kind::Game | Kind::Overlay => true, Kind::Unknown => full_screen, Kind::NotGame => false } }
/// The folder a game is installed in: the one right under its library's, or else its program's.
pub fn install_folder(exe: &str) -> Option<&str> {
    let place = lower(exe);
    for l in LIBRARIES {
        if let Some(at) = place.find(l) && let Some(end) = place[at + l.len()..].find('\\') { return exe.get(..at + l.len() + end); }
    }
    parent(exe)
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake { files: Vec<&'static str>, listed: Vec<&'static str> }
    impl Look for Fake {
        fn exists(&self, p: &Path) -> bool { let p = p.to_string_lossy().replace('/', "\\"); self.files.iter().any(|f| *f == p) }
        fn folders(&self, p: &Path) -> Vec<String> {
            let p = format!("{}\\", p.to_string_lossy());
            self.files.iter().filter_map(|f| f.strip_prefix(&p)).filter_map(|f| f.split_once('\\')).map(|f| f.0.into()).collect()
        }
        fn listed(&self, p: &Path) -> bool { self.listed.iter().any(|l| l.eq_ignore_ascii_case(&p.to_string_lossy())) }
    }
    fn at(path: &str, files: &[&'static str]) -> Kind {
        let exe = last(path).trim_end_matches(".exe");
        kind_with(exe, Some(Path::new(path)), None, &Fake { files: files.to_vec(), listed: vec![] })
    }
    fn named(exe: &str) -> Kind { kind(exe, None, None, &|_| false) }

    #[test]
    fn games_by_their_place_name_or_engine() {
        for p in [r"D:\SteamLibrary\steamapps\common\Apex Legends\r5apex.exe", r"C:\Program Files\Epic Games\Fortnite\Fortnite.exe", r"C:\XboxGames\Starfield\Content\Starfield.exe",
            r"C:\Battlestate Games\EFT\SomeGame.exe", r"C:\Any\RobloxPlayerBeta.exe", r"D:\Emu\eden.exe"] { assert_eq!(at(p, &[]), Kind::Game, "{p}"); }
        assert_eq!(at(r"C:\steamapps\common\Some Game\SomeGame.exe", &[r"C:\steamapps\common\Some Game\icudtl.dat"]), Kind::Game, "made with a browser engine");
        assert_eq!(at(r"D:\Q\SamQuest.exe", &[r"D:\Q\UnityPlayer.dll"]), Kind::Game);
        for n in ["GenshinImpact", "EscapeFromTarkov", "Sam-Win64-Shipping", "Sam-WinGDK-Shipping", "pcsx2-qt"] { assert_eq!(named(n), Kind::Game, "{n}"); }
        assert_eq!(kind("javaw", Some(Path::new(r"C:\j\javaw.exe")), Some("GLFW30"), &|_| false), Kind::Game);
        assert_eq!(kind("javaw", Some(Path::new(r"C:\j\javaw.exe")), Some("SunAwtFrame"), &|_| false), Kind::Unknown);
        assert_eq!(kind("notepad2", None, Some("GLFW30"), &|_| false), Kind::Unknown);
    }
    #[test]
    fn what_is_no_game() {
        for n in ["chrome", "Code", "Spotify", "explorer", "RuneRecorder", "RuneStudio", "EpicGamesLauncher", "Unity Hub", "retrobat"] { assert_eq!(named(n), Kind::NotGame, "{n}"); }
        assert_eq!(at(r"C:\Riot Games\Riot Client\RiotClientServices.exe", &[]), Kind::NotGame);
        assert_eq!(at(r"C:\Windows\System32\SamTool.exe", &[]), Kind::NotGame);
        assert_eq!(at(r"C:\WindowsX\SamTool.exe", &[]), Kind::Unknown);
        assert_eq!(at(r"C:\a\Sam Chat.exe", &[r"C:\a\icudtl.dat"]), Kind::NotGame);
        assert_eq!(at(r"C:\a\Notes.exe", &[r"C:\a\resources\app.asar"]), Kind::NotGame);
        assert_eq!(at(r"C:\a\B.exe", &[r"C:\a\130.0.6723.174\chrome_100_percent.pak"]), Kind::NotGame);
        assert_eq!(at(r"C:\a\B.exe", &[r"C:\a\7.1.3\chrome_100_percent.pak"]), Kind::NotGame);
        for f in [r"C:\a\cef\chrome_100_percent.pak", r"C:\a\2026\chrome_100_percent.pak", r"C:\a\1.2.3\readme.txt"] { assert_eq!(at(r"C:\a\Q.exe", &[f]), Kind::Unknown, "{f}"); }
        for n in ["NVIDIA Overlay", "GameBar", "LosslessScaling"] { assert_eq!(named(n), Kind::Overlay); }
        assert!(playing(Kind::Overlay, false) && playing(Kind::Unknown, true) && !playing(Kind::Unknown, false) && !playing(Kind::NotGame, true));
        assert!(names_folder(named("SamGuarded"), false) && !names_folder(Kind::Unknown, true) && !names_folder(named("brave"), false));
    }
    #[test]
    fn windows_own_list() {
        let bar = Path::new(r"C:\Games\Bar\bar.exe");
        let mut d = Detector::new(Fake { files: vec![r"C:\n\icudtl.dat"], listed: vec![] });
        assert_eq!(d.kind("bar", Some(bar), None), Kind::Unknown);
        d.look_mut().listed = vec![r"C:\GAMES\Bar\bar.exe", r"C:\n\notes.exe", r"C:\r\resolve.exe"];
        assert_eq!(d.kind("bar", Some(bar), None), Kind::Game);
        assert_eq!(d.kind("notes", Some(Path::new(r"C:\n\notes.exe")), None), Kind::NotGame);
        assert_eq!(d.kind("Resolve", Some(Path::new(r"C:\r\resolve.exe")), None), Kind::NotGame);
    }
    #[test]
    fn install_folders() {
        assert_eq!(install_folder(r"D:\SteamLibrary\steamapps\common\Hollow Knight\bin\hk.exe"), Some(r"D:\SteamLibrary\steamapps\common\Hollow Knight"));
        assert_eq!(install_folder(r"D:\Some Game\Game.exe"), Some(r"D:\Some Game"));
        assert_eq!((parent(r"D:\x"), parent("x"), last(r"D:\a\b.exe")), (Some("D:"), None, "b.exe"));
        assert_eq!(install_folder("ألعاب\\لعبة.exe"), Some("ألعاب"));
    }
}
