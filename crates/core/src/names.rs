//! What clips are called and where they go: "<clips>\ELDEN RING\ELDEN RING 2026-10-12 18-30-05.mp4".
use crate::games::{install_folder, last, parent};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Where what belongs to no game goes.
pub const DESKTOP: &str = "Desktop";
const MAX: usize = 60;
const SHELL: &[&str] = &["explorer", "shellexperiencehost", "startmenuexperiencehost", "searchhost", "searchapp", "lockapp", "textinputhost", "runerecorder", "runestudio", "kairos", "kairosstudio"];
/// Folders that name no game: where a game keeps its program.
const GENERIC: &[&str] = &["game", "games", "bin", "binaries", "win32", "win64", "x86", "x64", "data", "retail"];
/// What an emulator is given beside its game.
const NOT_ROMS: &[&str] = &["exe", "dll", "cfg", "ini", "json", "xml", "txt", "lua", "yml", "yaml", "conf", "opt", "bat", "cmd", "ps1", "lnk"];

fn one_of(list: &[&str], s: &str) -> bool { list.iter().any(|x| x.eq_ignore_ascii_case(s)) }

/// What is known of the program a clip is of; empty or None: not known.
#[derive(Clone, Copy, Debug, Default)]
pub struct App<'a> {
    /// Its name without ".exe".
    pub exe: &'a str,
    /// Its file; None when Windows keeps it.
    pub path: Option<&'a str>,
    /// Its file's product name (or description).
    pub product: Option<&'a str>,
    pub title: Option<&'a str>,
}

/// The folder (and name) of a game's clips: its product name, its install folder's, its program's, its window's title.
/// Ask `games::names_folder` first; what is no game goes to `DESKTOP`.
pub fn folder_for(app: &App) -> String {
    if app.exe.trim().is_empty() || one_of(SHELL, app.exe) { return DESKTOP.into(); }
    let product = app.product.filter(|p| { let p = p.to_ascii_lowercase(); !(p.contains("windows") && p.contains("operating system")) });
    let project = without_build(app.exe);
    let install = app.path.and_then(install_name);
    // An Unreal game without a product name: its window names it better than "Client-Win64-Shipping". A guarded one: too.
    let order: [Option<&str>; 4] = if project != app.exe { [product, app.title, Some(project), None] }
        else if app.path.is_none() { [product, app.title, Some(app.exe), None] }
        else { [product, install.as_deref(), Some(app.exe), app.title] };
    order.into_iter().flatten().map(sanitize).find(|n| !n.is_empty()).map_or_else(|| DESKTOP.into(), unreserved)
}
/// The exe without the build words Unreal adds ("VALORANT-Win64-Shipping").
fn without_build(exe: &str) -> &str {
    let cut = |s: &'_ str, words: &[&str]| words.iter().find_map(|w| {
        let at = s.len().checked_sub(w.len() + 1)?;
        (s.is_char_boundary(at) && s.as_bytes()[at] == b'-' && s[at + 1..].eq_ignore_ascii_case(w)).then_some(at)
    });
    cut(exe, &["Shipping", "Test", "Development", "DebugGame"]).and_then(|at| cut(&exe[..at], &["Win64", "Win32", "WinGDK"])).map_or(exe, |at| &exe[..at])
}
/// The install folder's name, past the folders a game keeps its program in; None when only such lead to the drive.
pub fn install_name(exe: &str) -> Option<String> {
    let mut folder = install_folder(exe)?;
    loop {
        let name = last(folder);
        if name.is_empty() || name.ends_with(':') { return None; }
        if !one_of(GENERIC, name) { return Some(sanitize(name)).filter(|n| !n.is_empty()); }
        folder = parent(folder)?;
    }
}
/// The game an emulator was started with: the last argument that is a file and no setting, without its tags.
pub fn rom_name(args: &[String], is_file: &dyn Fn(&str) -> bool) -> Option<String> {
    let file = args.iter().skip(1).rev().find(|a| !last(a).rsplit_once('.').is_some_and(|e| one_of(NOT_ROMS, e.1)) && is_file(a))?;
    let name = last(file);
    Some(sanitize(&untagged(name.rsplit_once('.').map_or(name, |n| n.0)))).filter(|n| !n.is_empty())
}
/// "Final Fantasy X (USA) [!]": "Final Fantasy X".
pub fn untagged(name: &str) -> String {
    let (mut out, mut rest) = (String::new(), name);
    while let Some(at) = rest.find(['(', '[']) {
        let close = if rest.as_bytes()[at] == b'(' { ')' } else { ']' };
        let Some(end) = rest[at..].find(close) else { break };
        out.push_str(rest[..at].trim_end());
        rest = &rest[at + end + 1..];
    }
    out.push_str(rest);
    let out = out.trim();
    if out.is_empty() { name.into() } else { out.into() }
}

/// A name any Windows folder takes, 60 letters at most; "" when nothing is left.
pub fn sanitize(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let c = if c.is_control() || matches!(c, '"' | '<' | '>' | '|' | ':' | '*' | '?' | '\\' | '/') { ' ' } else { c };
        if c == ' ' && (out.is_empty() || out.ends_with(' ')) { continue; }
        out.push(c);
    }
    let out = out.trim().trim_end_matches('.').trim();
    // Counted as Windows counts, in UTF-16 units.
    let mut units = 0;
    let end = out.char_indices().find(|(_, c)| { units += c.len_utf16(); units > MAX }).map_or(out.len(), |(i, _)| i);
    out[..end].trim_end_matches([' ', '.']).into()
}
/// CON, NUL, COM1 and the like are devices, not names.
fn unreserved(n: String) -> String {
    let stem = n.split('.').next().unwrap_or("").trim_end();
    let numbered = stem.len() == 4 && stem.get(..3).is_some_and(|h| one_of(&["COM", "LPT"], h)) && matches!(stem.as_bytes()[3], b'1'..=b'9');
    if numbered || one_of(&["CON", "PRN", "AUX", "NUL"], stem) { n + "_" } else { n }
}
/// A name the user typed for a clip, fit for a file; None when nothing is left of it.
pub fn typed(name: &str) -> Option<String> { Some(sanitize(name)).filter(|n| !n.is_empty()).map(unreserved) }

/// The folder of each screen's clips, by its name; screens are given as (id, name). Two of the same name are told apart by a number,
/// the same ones each time.
pub fn screen_folders(screens: &[(&str, &str)]) -> Vec<String> {
    let name = |s: &(&str, &str)| typed(s.1.trim_start_matches(['\\', '.'])).unwrap_or_else(|| "Screen".into());
    screens.iter().map(|s| {
        let n = name(s);
        let before = screens.iter().filter(|o| o.0 < s.0 && name(o).eq_ignore_ascii_case(&n)).count();
        if before == 0 { n } else { format!("{n} ({})", before + 1) }
    }).collect()
}

/// A moment on the user's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stamp { pub year: i32, pub month: u8, pub day: u8, pub hour: u8, pub minute: u8, pub second: u8 }
impl Stamp {
    /// Of seconds since 1970 on a clock `offset` seconds ahead of UTC.
    pub fn new(unix: i64, offset: i64) -> Stamp {
        let t = unix.saturating_add(offset).clamp(-60_000_000_000, 250_000_000_000);
        let (y, m, d) = crate::log::civil(t.div_euclid(86_400));
        let s = t.rem_euclid(86_400);
        Stamp { year: y as i32, month: m as u8, day: d as u8, hour: (s / 3600) as u8, minute: (s / 60 % 60) as u8, second: (s % 60) as u8 }
    }
    pub fn date(self) -> (i32, u8, u8) { (self.year, self.month, self.day) }
}
impl fmt::Display for Stamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02} {:02}-{:02}-{:02}", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}
/// A name in Rune's pattern: what is before the time, and the time; " (2)" or " (edited)" after it is no part of either.
pub fn split(stem: &str) -> Option<(&str, &str)> {
    let timed = |s: &'_ str| -> bool { s.bytes().zip(b"0000-00-00 00-00-00").all(|(c, p)| if *p == b'0' { c.is_ascii_digit() } else { c == *p }) };
    let mut s = stem;
    loop {
        let at = s.len().checked_sub(19).filter(|&a| s.is_char_boundary(a));
        if let Some((head, time)) = at.map(|a| s.split_at(a)) && timed(time) { return head.strip_suffix(' ').filter(|h| !h.is_empty()).map(|h| (h, time)); }
        s = s.strip_suffix(')')?.rsplit_once(" (")?.0;
    }
}
/// What a clip is called in the library: its app, with what was added to the name in words (" (edited)").
pub fn title(stem: &str) -> String {
    let Some((app, time)) = split(stem) else { return stem.into() };
    let mut out = String::from(app);
    for add in stem[app.len() + 1 + time.len()..].split_inclusive(')') { if !add.trim_matches([' ', '(', ')']).bytes().all(|b| b.is_ascii_digit()) { out.push_str(add); } }
    out
}

/// Where a clip of `app` goes; ask `free` before writing it. `ext` without its dot.
pub fn clip_file(root: &Path, app: &str, at: Stamp, per_app: bool, ext: &str) -> PathBuf {
    let file = format!("{app} {at}.{ext}");
    if per_app { root.join(app).join(file) } else { root.join(file) }
}
/// The same place, or with " (2)" and on when it is taken: by a file, or by one still being written.
pub fn free(target: &Path, taken: Option<&Path>) -> PathBuf {
    let busy = |p: &Path| p.exists() || taken.is_some_and(|t| t.to_string_lossy().to_lowercase() == p.to_string_lossy().to_lowercase());
    if !busy(target) { return target.into(); }
    let stem = target.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = target.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy()));
    (2u32..).map(|n| target.with_file_name(format!("{stem} ({n}){ext}"))).find(|p| !busy(p)).expect("a free number")
}
/// Moves a finished file to a free name at `target`, making its folder. A file held for a moment (a virus scanner, a
/// thumbnail) is tried again for up to `patience`.
pub fn settle(source: &Path, target: &Path, patience: Duration) -> std::io::Result<PathBuf> {
    if let Some(folder) = target.parent() { std::fs::create_dir_all(folder)?; }
    let until = std::time::Instant::now() + patience;
    loop {
        let to = free(target, None);
        match std::fs::rename(source, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound || std::time::Instant::now() >= until => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}
/// A file while it is written: never taken for a clip. Beside its target, so the move at the end is instant.
pub fn part(target: &Path) -> PathBuf {
    let mut name = target.file_name().unwrap_or_default().to_os_string();
    let n = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    name.push(format!(".{:032x}.part", n ^ (std::process::id() as u128) << 96));
    target.with_file_name(name)
}
/// "<clip>.mp4.<32 hex>.part": left by a program that ended while it wrote one.
pub fn is_part(name: &str) -> bool {
    !name.starts_with('.') && name.strip_suffix(".part").and_then(|n| n.rsplit_once('.')).is_some_and(|(clip, id)| {
        id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && [".mp4", ".mp4.faststart", ".png"].iter().any(|e| clip.ends_with(e))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn name(exe: &str, product: Option<&str>, title: Option<&str>) -> String { folder_for(&App { exe, path: Some(""), product, title }) }

    #[test]
    fn a_folder_for_each_screen() {
        assert_eq!(screen_folders(&[("b", "Odyssey G7"), ("a", "LG: Ultra/Gear"), (r"c", r"\\.\DISPLAY3"), ("d", "")]), ["Odyssey G7", "LG Ultra Gear", "DISPLAY3", "Screen"]);
        assert_eq!(screen_folders(&[("b", "Odyssey G7"), ("a", "Odyssey G7")]), ["Odyssey G7 (2)", "Odyssey G7"]);
        assert_eq!(screen_folders(&[("a", "Odyssey G7"), ("b", "Odyssey G7")]), ["Odyssey G7", "Odyssey G7 (2)"], "whatever order Windows tells them in");
    }
    #[test]
    fn folders() {
        assert_eq!(name("eldenring", Some("ELDEN RING™"), Some("x")), "ELDEN RING™");
        assert_eq!(name("VALORANT-Win64-Shipping", None, Some("VALORANT  ")), "VALORANT");
        assert_eq!(name("Client-Win64-Shipping", Some(""), Some("Wuthering Waves")), "Wuthering Waves");
        assert_eq!(name("Palia-WinGDK-Shipping", None, None), "Palia");
        assert_eq!(name("PioneerGame", Some("ARC Raiders"), Some("x")), "ARC Raiders");
        assert_eq!(name("notepad", Some("Microsoft® Windows® Operating System"), Some("Untitled - Notepad")), "notepad");
        assert_eq!((name("explorer", None, None), name("", None, None)), ("Desktop".into(), "Desktop".into()));
        assert_eq!(name("game", Some("My:Game/2 *Ultimate*"), None), "My Game 2 Ultimate");
        assert_eq!(name("x", Some("\\/:*?\"<>|"), None), "x");
        assert_eq!(name("game", Some(&"A".repeat(100)), None).len(), 60);
        assert_eq!((name("con", None, None), name("x", Some("NUL"), None), name("com7", None, None), name("com", None, None)), ("con_".into(), "NUL_".into(), "com7_".into(), "com".into()));
        assert_eq!(folder_for(&App { exe: "GenshinImpact", path: None, product: None, title: Some("Genshin Impact") }), "Genshin Impact");
        assert_eq!(folder_for(&App { exe: "Game", path: Some(r"D:\Games\Some Game\bin\x64\Game.exe"), ..Default::default() }), "Some Game");
        assert_eq!(install_name(r"D:\SteamLibrary\steamapps\common\Hollow Knight\hollow_knight.exe").unwrap(), "Hollow Knight");
        assert_eq!(install_name(r"D:\x64\Game.exe"), None);
        assert_eq!(install_name("Game.exe"), None);
        assert_eq!(sanitize(&"🎮".repeat(40)).chars().count(), 30);
        assert_eq!(typed(" ... "), None);
    }
    #[test]
    fn roms() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(rom_name(&args(&["retroarch.exe", "-L", r"cores\x.dll", r"D:\Roms\Final Fantasy X (USA) [!].iso", "a.cfg"]), &|_| true).unwrap(), "Final Fantasy X");
        assert_eq!(rom_name(&args(&["emu.exe", "--full"]), &|_| false), None);
        assert_eq!(rom_name(&args(&["emu.exe"]), &|_| true), None);
        assert_eq!((untagged("(USA)"), untagged("A (x"), untagged("A (x) B")), ("(USA)".into(), "A (x".into(), "A B".into()));
    }
    #[test]
    fn files() {
        let at = Stamp::new(1_791_829_805, 0);
        assert_eq!(at.to_string(), "2026-10-12 18-30-05");
        assert_eq!(Stamp::new(-1, 0).to_string(), "1969-12-31 23-59-59");
        let _ = Stamp::new(i64::MAX, i64::MAX);
        let root = std::env::temp_dir().join(format!("rune-names-{}", std::process::id()));
        let p = clip_file(&root, "ELDEN RING", at, true, "mp4");
        assert_eq!(p, root.join("ELDEN RING").join("ELDEN RING 2026-10-12 18-30-05.mp4"));
        assert_eq!(clip_file(&root, "x", at, false, "png"), root.join("x 2026-10-12 18-30-05.png"));
        let temp = part(&p);
        assert!(is_part(&temp.file_name().unwrap().to_string_lossy()));
        assert!(!is_part("holiday.mp4.part") && !is_part("x.part"));
        std::fs::create_dir_all(&root).unwrap();
        for n in ["", " (2)", " (3)"] {
            let source = root.join("raw");
            std::fs::write(&source, "x").unwrap();
            assert_eq!(settle(&source, &p, Duration::ZERO).unwrap().file_stem().unwrap().to_string_lossy(), format!("ELDEN RING 2026-10-12 18-30-05{n}"));
        }
        assert!(settle(&root.join("none"), &p, Duration::from_secs(9)).is_err());
        let next = root.join("Clip.mp4");
        assert_eq!(free(&next, Some(&root.join("CLIP.MP4"))), root.join("Clip (2).mp4"));
        std::fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn patterns() {
        assert_eq!(split("Apex Legends 2026-10-15 20-00-00"), Some(("Apex Legends", "2026-10-15 20-00-00")));
        assert_eq!(split("Apex 2026-10-15 20-00-00 (2)"), Some(("Apex", "2026-10-15 20-00-00")));
        assert_eq!(split("Apex 2026-10-15 20-00-00 (edited) (2)"), Some(("Apex", "2026-10-15 20-00-00")));
        assert_eq!(title("Apex 2026-10-15 20-00-00 (edited) (2)"), "Apex (edited)");
        assert_eq!((title("Apex 2026-10-15 20-00-00 (2)"), title("my clip (edited)")), ("Apex".into(), "my clip (edited)".into()));
        for s in ["2026-10-15 20-00-00", " 2026-10-15 20-00-00", "Apex 2026.10.15 20-00-00", "Apex", "", "ع", "عربي عربي عربي عربي (3)"] { assert_eq!(split(s), None, "{s}"); }
    }
}
