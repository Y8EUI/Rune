//! The helper process: connected to Steam as the running game, it tells what only Steam knows of an achievement just unlocked
//! (`details`), and changes nothing. Its own process because Steam's library takes one app per process, stays loaded for good,
//! and must not take Rune down with it.
use super::client::{Client, Source};
use super::icon_folder;
use crate::util::{png, write_whole};
use rune_core::{info, paths};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};
use windows::Win32::System::Diagnostics::Debug::*;
use windows::Win32::System::Threading::{BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW};

/// The window's program run with this as its first argument is the helper: `helper_main` gets the arguments after it.
pub const FLAG: &str = "--steam-helper";

/// The line the helper writes: the achievement as Steam has it now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Line { pub api: Option<String>, pub percent: Option<f32>, /** Its icon, as a PNG file. */ pub icon: Option<PathBuf> }

/// This program's hidden helper mode, below normal priority and without a window.
fn helper(args: &[&str]) -> Command {
    let mut c = Command::new(paths::program().join(info::UI_EXE));
    c.arg(FLAG).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(CREATE_NO_WINDOW.0 | BELOW_NORMAL_PRIORITY_CLASS.0);
    c
}
/// One still there a second later is ended.
fn finish(mut child: Child) {
    let until = Instant::now() + Duration::from_secs(1);
    while matches!(child.try_wait(), Ok(None)) {
        if Instant::now() >= until { let _ = child.kill(); let _ = child.wait(); return; }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `--steam-helper details <app> <achievement>`; the process's exit code.
pub fn helper_main(args: &[String]) -> i32 {
    // Steam's library crashing in here ends this process only, never with Windows's error box over the game.
    unsafe { SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX); }
    let [what, app, api] = args else { return 2 };
    let Some(app) = app.parse::<u32>().ok().filter(|_| what == "details") else { return 2 };
    let steam = match Client::open(app) { Ok(s) => s, Err(why) => { eprintln!("{why}"); return 3 } };
    if let Some(l) = tell(&steam, api, &icon_folder(app), &std::thread::sleep) && let Ok(l) = serde_json::to_string(&l) { let _ = writeln!(std::io::stdout(), "{l}"); }
    0
}

/// The game's achievements once Steam knows every one's state (none for a game without any), asked again less and less often while
/// it does not; None: `go_on` said no first.
fn wait_for_stats(steam: &dyn Source, go_on: &mut dyn FnMut() -> bool, sleep: &dyn Fn(Duration)) -> Option<Vec<String>> {
    let (mut wait, mut since, mut asked) = (10_000, 10_000, false);
    while go_on() {
        if since >= wait { steam.request_stats(); since = 0; if asked { wait = (wait * 2).min(60_000); } asked = true; }
        let arrived = steam.callbacks();
        let names = steam.names();
        if !names.is_empty() && names.iter().all(|n| steam.achieved(n).is_some()) || arrived && names.is_empty() { return Some(names); }
        sleep(Duration::from_millis(250));
        since += 250;
    }
    None
}
fn wait_for_shares(steam: &dyn Source, sleep: &dyn Fn(Duration)) {
    let call = steam.request_shares();
    for _ in 0..30 {
        steam.callbacks();
        if call == 0 || steam.done(call) { break; }
        sleep(Duration::from_millis(100));
    }
}
/// An achievement's icon kept as a picture file; None while Steam fetches it.
fn keep_icon(steam: &dyn Source, api: &str, folder: &Path) -> Option<PathBuf> {
    let (w, h, rgba) = steam.icon(api)?;
    // An achievement's key can hold anything: only plain letters go into the name, and its hash keeps two apart.
    let hash = api.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3));
    let plain: String = api.chars().filter(|c| c.is_ascii_alphanumeric()).take(24).collect();
    let path = folder.join(format!("{plain}-{hash:016x}.png"));
    std::fs::create_dir_all(folder).ok()?;
    write_whole(&path, &png(w, h, &rgba)).ok()?;
    Some(path)
}

/// What a card shows of an achievement just unlocked: its share of players and its icon, waited for some seconds at most.
fn tell(steam: &dyn Source, api: &str, icons: &Path, sleep: &dyn Fn(Duration)) -> Option<Line> {
    let mut tries = 0..16;
    wait_for_stats(steam, &mut || tries.next().is_some(), sleep)?;
    wait_for_shares(steam, sleep);
    let mut icon = keep_icon(steam, api, icons);
    for _ in 0..20 {
        if icon.is_some() { break; }
        sleep(Duration::from_millis(100));
        steam.callbacks();
        icon = keep_icon(steam, api, icons);
    }
    Some(Line { api: Some(api.into()), percent: steam.percent(api), icon })
}
/// Asks a helper for `tell`'s line; None when it does not answer within ten seconds. Blocks.
pub(crate) fn details(app: u32, api: &str) -> Option<Line> {
    let mut child = helper(&["details", &app.to_string(), api]).spawn().ok()?;
    let output = child.stdout.take()?;
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let line = BufReader::new(output).lines().map_while(Result::ok).filter(|l| l.starts_with('{')).find_map(|l| serde_json::from_str::<Line>(&l).ok());
        let _ = tx.send(line);
    });
    let line = rx.recv_timeout(Duration::from_secs(10)).ok().flatten();
    if line.is_none() { let _ = child.kill(); }
    finish(child);
    line.filter(|l| l.api.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::temp;
    use std::cell::Cell;

    /// A made-up Steam that knows the stats after so many looks.
    #[derive(Default)]
    struct Fake { names: Vec<String>, looks: Cell<u32>, after: u32, requests: Cell<u32> }
    fn fake(after: u32) -> Fake { Fake { names: vec!["ACH_10".into(), "ACH_50".into()], after, ..Default::default() } }
    impl Source for Fake {
        fn request_stats(&self) { self.requests.set(self.requests.get() + 1); }
        fn request_shares(&self) -> u64 { 2 }
        fn done(&self, _: u64) -> bool { true }
        fn callbacks(&self) -> bool { self.looks.set(self.looks.get() + 1); self.looks.get() >= self.after }
        fn names(&self) -> Vec<String> { self.names.clone() }
        fn achieved(&self, _: &str) -> Option<Option<u32>> { (self.looks.get() >= self.after).then_some(Some(1_700_000_000)) }
        fn percent(&self, _: &str) -> Option<f32> { Some(12.5) }
        fn icon(&self, _: &str) -> Option<(u32, u32, Vec<u8>)> { Some((1, 1, vec![9; 4])) }
    }
    #[test]
    fn it_tells_the_share_and_the_icon_of_one() {
        let l = tell(&fake(3), "ACH_10", &temp("icons"), &|_| {}).unwrap();
        assert_eq!((l.api.as_deref(), l.percent), (Some("ACH_10"), Some(12.5)));
        assert!(l.icon.unwrap().exists());
        assert!(tell(&fake(400), "ACH_10", &temp("icons-late"), &|_| {}).is_none(), "not waited for for ever");
    }
    #[test]
    fn stats_are_asked_for_less_and_less_often_and_a_game_without_any_is_left() {
        let slow = fake(400);
        let mut left = 0..500;
        assert!(wait_for_stats(&slow, &mut || left.next().is_some(), &|_| {}).is_some());
        assert_eq!(slow.requests.get(), 4, "at 0, 10, 30 and 70 s");
        assert_eq!(wait_for_stats(&Fake::default(), &mut || true, &|_| {}), Some(vec![]));
        assert_eq!(wait_for_stats(&fake(9), &mut || false, &|_| {}), None);
    }
    #[test]
    fn it_does_nothing_but_tell() { for a in [vec!["manage", "480"], vec!["manage", "480", "ACH"], vec!["details", "x", "ACH"], vec![]] { assert_eq!(helper_main(&a.into_iter().map(String::from).collect::<Vec<_>>()), 2); } }
}
