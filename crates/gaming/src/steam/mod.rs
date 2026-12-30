//! Steam's games and achievements, read from its own files on this PC without connecting to it. Rune changes none. Only what
//! Steam alone knows of one just unlocked is asked of it, in a helper process of its own (`helper_main`).
mod client;
mod helper;
pub mod kv;
pub mod schema;

pub use helper::{FLAG as HELPER_FLAG, helper_main};
pub(crate) use helper::{Line, details};

use crate::library;
use crate::util::{files, get, is_picture, write_whole};
use rune_win::reg;
use schema::{Schema, Unlocked};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use windows::Win32::System::Registry::HKEY_CURRENT_USER;

pub(crate) const KEY: &str = r"Software\Valve\Steam";
pub(crate) const ACTIVE: &str = r"Software\Valve\Steam\ActiveProcess";

/// Steam's own folder, when it is installed.
pub fn folder() -> Option<PathBuf> {
    let p = reg::read_string(HKEY_CURRENT_USER, KEY, "SteamPath").filter(|p| !p.is_empty())?;
    Some(PathBuf::from(p.replace('/', r"\"))).filter(|p| p.is_dir())
}
pub(crate) fn active_account() -> u32 { reg::read_u32(HKEY_CURRENT_USER, ACTIVE, "ActiveUser").unwrap_or(0) }
/// The language Steam shows ("english", "arabic").
pub fn language() -> String { reg::read_string(HKEY_CURRENT_USER, KEY, "Language").filter(|l| !l.is_empty()).unwrap_or_else(|| "english".into()) }
/// The app Steam says is running (0: none).
pub fn running_app() -> u32 { reg::read_u32(HKEY_CURRENT_USER, KEY, "RunningAppID").unwrap_or(0) }

/// The signed-in account, else, Steam closed, the one whose settings Steam wrote last (0: none).
pub fn account(steam: &Path) -> u32 { match active_account() { 0 => last_account(steam), a => a } }
fn last_account(steam: &Path) -> u32 {
    std::fs::read_dir(steam.join("userdata")).into_iter().flatten().flatten().filter_map(|u| {
        let id: u32 = u.file_name().to_str()?.parse().ok()?;
        Some((std::fs::metadata(u.path().join(r"config\localconfig.vdf")).ok()?.modified().ok()?, id))
    }).max().map_or(0, |(_, id)| id)
}

/// A game with achievements the account played on this PC, installed or not.
#[derive(Clone, Debug, PartialEq)]
pub struct Game { pub app: u32, pub name: String, pub total: u32, pub unlocked: u32, pub picture: Option<PathBuf> }

/// The signed-in account's games with achievements, newest played first. Reads many files: call it off the window's thread.
pub fn games() -> Vec<Game> { folder().map(|s| games_of(&s, account(&s))).unwrap_or_default() }
pub fn games_of(steam: &Path, account: u32) -> Vec<Game> {
    if account == 0 { return vec![]; }
    let config = std::fs::read(steam.join(format!(r"userdata\{account}\config\localconfig.vdf"))).unwrap_or_default();
    let played = kv::last_played(&String::from_utf8_lossy(&config));
    let mut found: Vec<(Game, String)> = files(&schema::stats_folder(steam), 0, &|n| n.starts_with("usergamestatsschema_") && n.ends_with(".bin")).iter().filter_map(|f| {
        let app: u32 = f.file_stem()?.to_str()?.rsplit('_').next()?.parse().ok()?;
        // The schemas are shared by every account on this PC.
        let state = schema::state_file(steam, account, app);
        if !played.contains_key(&app) && !state.exists() { return None; }
        let s = Schema::read(steam, app, "english").filter(|s| !s.entries.is_empty())?;
        let has = Unlocked::read(&state).unwrap_or_default();
        let unlocked = s.entries.iter().filter(|e| has.has(e).is_some()).count() as u32;
        Some((Game { app, name: String::new(), total: s.entries.len() as u32, unlocked, picture: library::steam_picture(steam, app) }, s.name))
    }).collect();
    // Named as Steam names them: a schema's own name is often the studio's code name.
    let mut names = store_names(steam, &found.iter().map(|g| g.0.app).collect());
    for (g, own) in &mut found {
        g.name = names.remove(&g.app).or_else(|| library::steam_app(steam, g.app).map(|a| a.name)).or_else(|| Some(std::mem::take(own)).filter(|n| !n.is_empty())).unwrap_or_else(|| format!("App {}", g.app));
    }
    let mut games: Vec<Game> = found.into_iter().map(|g| g.0).collect();
    games.sort_by_cached_key(|g| (-played.get(&g.app).copied().unwrap_or(0), g.name.to_lowercase()));
    games
}
/// One game's name as Steam shows it.
pub fn game_name(steam: &Path, app: u32) -> Option<String> { library::steam_app(steam, app).map(|a| a.name).or_else(|| store_names(steam, &HashSet::from([app])).remove(&app)) }

/// Names from Steam's appcache\appinfo.vdf (formats 27 to 29), reading only the wanted apps' entries: the file is large.
fn store_names(steam: &Path, apps: &HashSet<u32>) -> HashMap<u32, String> {
    let mut names = HashMap::new();
    if !apps.is_empty() { let _ = read_names(steam, apps, &mut names); }
    names
}
fn read_names(steam: &Path, apps: &HashSet<u32>, names: &mut HashMap<u32, String>) -> std::io::Result<()> {
    let mut f = BufReader::new(std::fs::File::open(steam.join(r"appcache\appinfo.vdf"))?);
    let u32_of = |f: &mut BufReader<std::fs::File>| { let mut b = [0; 4]; f.read_exact(&mut b).map(|()| u32::from_le_bytes(b)) };
    let format = u32_of(&mut f)?;
    if !(0x0756_4427..=0x0756_4429).contains(&format) { return Ok(()); }
    u32_of(&mut f)?;
    let mut keys: Option<Vec<Vec<u8>>> = None;
    if format == 0x0756_4429 {
        // Format 29: the keys are numbers into a table at the end.
        let mut b = [0; 8];
        f.read_exact(&mut b)?;
        let entries = f.stream_position()?;
        f.seek(SeekFrom::Start(u64::from_le_bytes(b)))?;
        let count = u32_of(&mut f)?;
        if count > 1_000_000 { return Ok(()); }
        let mut all = vec![];
        for _ in 0..count {
            let mut k = vec![];
            f.read_until(0, &mut k)?;
            k.pop();
            all.push(k);
        }
        keys = Some(all);
        f.seek(SeekFrom::Start(entries))?;
    }
    // Each entry's state, dates, token and checksums come before its values.
    let head = if format == 0x0756_4427 { 40 } else { 60 };
    while names.len() < apps.len() {
        let app = u32_of(&mut f)?;
        if app == 0 { break; }
        let size = u32_of(&mut f)?;
        if apps.contains(&app) && size > head {
            let mut b = vec![];
            f.by_ref().take(size as u64).read_to_end(&mut b)?;
            if let Some(name) = b.get(head as usize..).and_then(|b| common_name(b, keys.as_deref())).filter(|n| !n.is_empty()) { names.insert(app, name); }
        } else {
            f.seek_relative(size as i64)?;
        }
    }
    Ok(())
}
/// appinfo/common/name in one app's binary KeyValues.
fn common_name(b: &[u8], keys: Option<&[Vec<u8>]>) -> Option<String> {
    let (mut at, mut path): (usize, Vec<&[u8]>) = (0, vec![]);
    loop {
        let kind = *b.get(at)?;
        at += 1;
        if kind == 8 { path.pop()?; continue; }
        let key = match keys {
            Some(k) => { let i = u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?); at += 4; k.get(i as usize)?.as_slice() }
            None => kv::zero(b, &mut at)?,
        };
        match kind {
            0 => path.push(key),
            1 => { let v = kv::zero(b, &mut at)?; if key == b"name" && path == [b"appinfo".as_slice(), b"common"] { return Some(String::from_utf8_lossy(v).into_owned()); } }
            2 | 3 | 4 | 6 => at += 4,
            7 | 10 => at += 8,
            _ => return None,
        }
    }
}

/// One achievement of a game as this PC knows it now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Achievement {
    pub api: String,
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub unlocked: bool,
    /// Unix seconds; 0: locked, or not said.
    pub time: u32,
    /// The share of players who have it, 0 to 100, when Steam's library page has shown it on this PC.
    pub percent: Option<f32>,
    /// Its icons' names for `icon`, unlocked and locked.
    pub icon: String,
    pub icon_locked: String,
}
/// A game's achievements in its own order, named in Steam's language.
pub fn achievements(app: u32) -> Vec<Achievement> { folder().map(|s| achievements_of(&s, account(&s), app, &language())).unwrap_or_default() }
pub fn achievements_of(steam: &Path, account: u32, app: u32, language: &str) -> Vec<Achievement> {
    let Some(s) = Schema::read(steam, app, language) else { return vec![] };
    let has = Unlocked::read(&schema::state_file(steam, account, app)).unwrap_or_default();
    let shares = shares(steam, account, app);
    s.entries.iter().map(|e| Achievement {
        unlocked: has.has(e).is_some(), time: has.has(e).unwrap_or(0), percent: shares.get(&e.api).copied(),
        api: e.api.clone(), name: if e.name.is_empty() { e.api.clone() } else { e.name.clone() }, description: e.description.clone(), hidden: e.hidden,
        icon: e.icon.clone(), icon_locked: e.icon_locked.clone(),
    }).collect()
}
/// Each achievement's share of players, as Steam's library page last kept them (userdata\<account>\config\librarycache\<app>.json).
pub(crate) fn shares(steam: &Path, account: u32, app: u32) -> HashMap<String, f32> {
    // Its shape changes with Steam's versions (lists of rows, or JSON inside a text): any object with a row's two fields counts.
    fn walk(v: &serde_json::Value, depth: u32, all: &mut HashMap<String, f32>) {
        use serde_json::Value::*;
        match v {
            Object(o) => {
                if let (Some(id), Some(p)) = (o.get("strID").and_then(|i| i.as_str()), o.get("flAchieved").and_then(|p| p.as_f64())) && p > 0.0 && p <= 100.0 { all.insert(id.into(), p as f32); }
                o.values().for_each(|v| walk(v, depth, all));
            }
            Array(a) => a.iter().for_each(|v| walk(v, depth, all)),
            String(s) if depth < 2 && s.starts_with(['[', '{']) => if let Ok(v) = serde_json::from_str(s) { walk(&v, depth + 1, all) },
            _ => {}
        }
    }
    let mut all = HashMap::new();
    let file = std::fs::read(steam.join(format!(r"userdata\{account}\config\librarycache\{app}.json"))).unwrap_or_default();
    if let Ok(v) = serde_json::from_slice(&file) { walk(&v, 0, &mut all); }
    all
}

/// Where Rune keeps the icons it got: `<local>\steam-icons\<app>`.
pub(crate) fn icon_folder(app: u32) -> PathBuf { rune_core::paths::local().join("steam-icons").join(app.to_string()) }
/// An achievement icon's file (`Achievement::icon` or `icon_locked`): kept here, else in Steam's cache, else, with `fetch`, got
/// once from Steam's servers (only the game's id and the icon's name are sent; it blocks).
pub fn icon(app: u32, name: &str, fetch: bool) -> Option<PathBuf> {
    // The name goes into a path and an address: only a plain file name is taken.
    let hash = name.strip_suffix(".jpg").or_else(|| name.strip_suffix(".png")).unwrap_or(name);
    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_alphanumeric()) { return None; }
    let file = format!("{hash}.jpg");
    let kept = icon_folder(app).join(&file);
    if kept.exists() { return Some(kept); }
    if let Some(p) = folder().map(|s| s.join(format!(r"appcache\librarycache\{app}\{file}"))).filter(|p| p.exists()) { return Some(p); }
    if !fetch { return None; }
    let bytes = get(&format!("https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/{app}/{file}"), 2_000_000).filter(|b| is_picture(b))?;
    std::fs::create_dir_all(kept.parent()?).ok()?;
    write_whole(&kept, &bytes).ok()?;
    Some(kept)
}

#[cfg(test)]
mod tests {
    use super::kv::Maker;
    use super::*;
    use crate::util::temp;

    fn game(id: u32, name: &str, count: u32) -> Vec<u8> {
        let mut m = Maker(vec![]);
        m.node(&id.to_string(), |app| {
            if !name.is_empty() { app.text("gamename", name); }
            app.node("stats", |s| { s.node("4", |s| { s.text("type", "ACHIEVEMENTS").node("bits", |b| for i in 0..count { b.node(&i.to_string(), |a| { a.text("name", &format!("A{i}")); }); }); }); });
        });
        m.done()
    }
    fn put(p: PathBuf, b: &[u8]) { std::fs::create_dir_all(p.parent().unwrap()).unwrap(); std::fs::write(p, b).unwrap(); }

    #[test]
    fn the_games_are_the_accounts_newest_played_first() {
        let steam = temp("steam");
        for (id, name, n) in [(10, "Zeta", 2), (20, "Alpha", 1), (30, "Empty", 0), (40, "Other's", 1), (50, "", 1), (60, "Never", 1)] { put(schema::schema_file(&steam, id), &game(id, name, n)); }
        for (a, id) in [(7, 10), (7, 20), (7, 30), (9, 40)] { put(schema::state_file(&steam, a, id), &schema::tests::state(&[(0, 5)])); }
        put(steam.join(r"userdata\7\config\localconfig.vdf"), br#""S" { "apps" { "10" { "LastPlayed" "100" } "20" { "LastPlayed" "300" } "50" { "LastPlayed" "200" } } }"#);
        let g = games_of(&steam, 7);
        assert_eq!(g.iter().map(|g| (g.app, g.name.as_str(), g.total, g.unlocked)).collect::<Vec<_>>(), [(20, "Alpha", 1, 1), (50, "App 50", 1, 0), (10, "Zeta", 2, 1)]);
        assert_eq!((last_account(&steam), games_of(&steam, 0).len()), (7, 0));
    }
    /// appinfo.vdf with each app's name: format 29 (keys in a table at the end) or 28.
    fn app_info(v29: bool, apps: &[(u32, &str)]) -> Vec<u8> {
        let table = ["appinfo", "common", "name", "type"];
        let mut out = vec![];
        out.extend((if v29 { 0x0756_4429u32 } else { 0x0756_4428 }).to_le_bytes());
        out.extend(1u32.to_le_bytes());
        if v29 { out.extend([0; 8]); }
        for (app, name) in apps {
            let mut kv = vec![];
            for (kind, key) in [(0, 0), (0, 1), (2, 3), (1, 2usize)] {
                kv.push(kind);
                if v29 { kv.extend((key as u32).to_le_bytes()); } else { kv.extend(table[key].as_bytes()); kv.push(0); }
                match key { 3 => kv.extend([1, 0, 0, 0]), 2 => { kv.extend(name.as_bytes()); kv.push(0); } _ => {} }
            }
            kv.extend([8, 8, 8]);
            out.extend(app.to_le_bytes());
            out.extend((60 + kv.len() as u32).to_le_bytes());
            out.extend([0; 60]);
            out.extend(kv);
        }
        out.extend([0; 4]);
        if v29 {
            let at = out.len() as u64;
            out[8..16].copy_from_slice(&at.to_le_bytes());
            out.extend(4u32.to_le_bytes());
            for k in table { out.extend(k.as_bytes()); out.push(0); }
        }
        out
    }
    #[test]
    fn each_game_is_named_as_steam_names_it_not_by_its_code_name() {
        for v29 in [true, false] {
            let steam = temp("names");
            for (id, name) in [(570940, "Youka"), (374320, "Solstice"), (480, "Spacewar")] { put(schema::schema_file(&steam, id), &game(id, name, 1)); put(schema::state_file(&steam, 7, id), &schema::tests::state(&[])); }
            let info = app_info(v29, &[(100, "Another"), (570940, "DARK SOULS™: REMASTERED"), (374320, "DARK SOULS™ III")]);
            put(steam.join(r"appcache\appinfo.vdf"), &info);
            let name = |id| games_of(&steam, 7).into_iter().find(|g| g.app == id).unwrap().name;
            assert_eq!((name(570940).as_str(), name(374320).as_str(), name(480).as_str()), ("DARK SOULS™: REMASTERED", "DARK SOULS™ III", "Spacewar"));
            for cut in [40, info.len() / 2, 10] { put(steam.join(r"appcache\appinfo.vdf"), &info[..info.len() - cut]); assert_eq!(name(480), "Spacewar", "a cut file: still listed"); }
        }
    }
    #[test]
    fn a_games_achievements_are_read_with_their_state_and_shares() {
        let steam = temp("achievements");
        put(schema::schema_file(&steam, 480), &schema::tests::schema(false));
        put(schema::state_file(&steam, 7, 480), &schema::tests::state(&[(0, 1_700_000_000)]));
        put(steam.join(r"userdata\7\config\librarycache\480.json"),
            br#"[["achievements",{"data":{"vecHighlight":[{"strID":"ACH_10","flAchieved":56.5}]}}],["achievementmap",{"data":"[[\"ACH_50\",{\"strID\":\"ACH_50\",\"flAchieved\":4.5}]]"}]]"#);
        let a = achievements_of(&steam, 7, 480, "arabic");
        assert_eq!((a.len(), a[0].name.as_str(), a[0].unlocked, a[0].time, a[0].percent), (6, "عشرة", true, 1_700_000_000, Some(56.5)));
        assert_eq!((a[1].percent, a[1].unlocked, a[1].name.as_str()), (Some(4.5), false, "ACH_50"));
        assert!(achievements_of(&steam, 7, 481, "english").is_empty());
        for bad in ["", "..\\x.jpg", "a/b.jpg", ".jpg"] { assert_eq!(icon(480, bad, true), None); }
    }
}
