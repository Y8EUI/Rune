//! Which programs each row records. A capture takes a process and its children, so a row gets the top process of its app;
//! "other sounds" gets every other process with sound. Nothing is ever recorded twice.
use super::plan::Row;
use rune_core::settings::AudioSourceKind;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Proc { pub pid: u32, pub parent: u32, pub name: String }

/// What the rules ask Windows about single processes; asked only along the lines the rules walk.
pub trait Look {
    /// When it started: a parent younger than its child is a reused id.
    fn started(&self, _pid: u32) -> Option<u64> { None }
    fn path(&self, _pid: u32) -> Option<PathBuf> { None }
    /// The folder a game is installed in, from its program.
    fn install_folder(&self, exe: &Path) -> Option<PathBuf> { exe.parent().map(Path::to_path_buf) }
}

pub struct Input<'a> {
    /// The game's process; 0: none.
    pub game: u32,
    pub rows: &'a [Row],
    /// Added apps' program names by row id.
    pub targets: &'a HashMap<String, String>,
    /// Processes heard from a playback device that is a row itself.
    pub on_outputs: &'a HashSet<u32>,
    /// A program "other sounds" does not record.
    pub left_out: &'a dyn Fn(&str) -> bool,
    pub own_name: &'a str,
}

pub use rune_core::mixers::is_program as is_mixer;

/// Windows's own and game libraries: their tree holds far more than the game.
const NEVER_LAUNCHERS: [&str; 27] = [
    "explorer", "svchost", "services", "wininit", "winlogon", "userinit", "sihost", "dwm", "csrss", "smss", "system", "runtimebroker", "steam",
    "steamwebhelper", "epicgameslauncher", "epicwebhelper", "galaxyclient", "galaxyclientservice", "upc", "ubisoftconnect", "eadesktop",
    "eabackgroundservice", "origin", "xboxpcapp", "gamelaunchhelper", "playnite.desktopapp", "playnite.fullscreenapp",
];

struct Tree<'a> { by: HashMap<u32, &'a Proc>, children: HashMap<u32, Vec<u32>>, look: &'a dyn Look }
impl<'a> Tree<'a> {
    fn new(procs: &'a [Proc], look: &'a dyn Look) -> Self {
        let mut t = Tree { by: HashMap::new(), children: HashMap::new(), look };
        for p in procs {
            t.by.entry(p.pid).or_insert(p);
            if p.parent != p.pid { t.children.entry(p.parent).or_default().push(p.pid); }
        }
        t
    }
    /// The process that started this one, when it still runs.
    fn parent(&self, pid: u32) -> Option<&'a Proc> {
        let p = self.by.get(&pid)?;
        if p.parent == pid { return None; }
        let up = *self.by.get(&p.parent)?;
        match (self.look.started(up.pid), self.look.started(pid)) { (Some(a), Some(b)) if a > b => None, _ => Some(up) }
    }
    fn above(&self, pid: u32) -> Vec<u32> {
        let (mut v, mut at) = (vec![], pid);
        while let Some(p) = self.parent(at) { if v.len() > 63 || v.contains(&p.pid) { break; } v.push(p.pid); at = p.pid; }
        v
    }
    /// The top of a run of processes of one name.
    fn top(&self, mut pid: u32) -> u32 {
        for _ in 0..64 {
            match self.parent(pid) { Some(p) if p.name.eq_ignore_ascii_case(&self.by[&pid].name) => pid = p.pid, _ => break }
        }
        pid
    }
    fn tops(&self, procs: &[Proc], named: impl Fn(&str) -> bool) -> Vec<u32> {
        let mut v = vec![];
        for p in procs.iter().filter(|p| named(&p.name)) { let t = self.top(p.pid); if !v.contains(&t) { v.push(t); } }
        v
    }
    /// The top of the game's own processes: through parents of its name or from its install folder.
    fn game_root(&self, game: u32) -> u32 {
        let folder = self.look.path(game).and_then(|p| self.look.install_folder(&p));
        let inside = |pid| match (&folder, self.look.path(pid)) {
            (Some(f), Some(p)) => p.to_string_lossy().to_lowercase().starts_with(&(f.to_string_lossy().to_lowercase() + "\\")),
            _ => false,
        };
        let mut pid = game;
        for _ in 0..64 {
            match self.parent(pid) { Some(p) if p.name.eq_ignore_ascii_case(&self.by[&pid].name) || inside(p.pid) => pid = p.pid, _ => break }
        }
        pid
    }
}

/// Processes and all below them, as the parents' ids say.
pub fn under(procs: &[Proc], tops: &[u32]) -> HashSet<u32> {
    let mut all: HashSet<u32> = tops.iter().copied().filter(|&p| p != 0).collect();
    loop {
        let before = all.len();
        for p in procs { if all.contains(&p.parent) { all.insert(p.pid); } }
        if all.len() == before { return all; }
    }
}

/// Each programs row's processes, by row id.
pub fn assign(procs: &[Proc], with_sound: &HashSet<u32>, input: &Input, look: &dyn Look) -> HashMap<String, Vec<u32>> {
    let tree = Tree::new(procs, look);
    let is_self = |n: &str| n.eq_ignore_ascii_case(input.own_name);
    // A tree that plays on a device row is heard from that device.
    let mut on_device: HashSet<u32> = HashSet::new();
    for &pid in input.on_outputs { on_device.insert(pid); on_device.extend(tree.above(pid)); }

    let (mut result, mut inside, mut above) = (HashMap::new(), HashSet::new(), HashSet::new());
    let claim = |top: u32, inside: &mut HashSet<u32>, above: &mut HashSet<u32>| {
        let mut stack = vec![top];
        while let Some(pid) = stack.pop() {
            if inside.insert(pid) {
                stack.extend(tree.children.get(&pid).into_iter().flatten().filter(|&&c| tree.parent(c).is_some()));
            }
        }
        above.extend(tree.above(top));
    };
    // A launcher that plays sound itself (Riot's voice chat) is heard with its game; libraries never.
    let with_launcher = |top: u32, inside: &HashSet<u32>, above: &HashSet<u32>| {
        let mut pid = top;
        for _ in 0..3 {
            let Some(up) = tree.parent(pid) else { break };
            if NEVER_LAUNCHERS.contains(&up.name.to_lowercase().as_str()) || is_self(&up.name) || is_mixer(&up.name)
                || inside.contains(&up.pid) || above.contains(&up.pid) || on_device.contains(&up.pid) { break; }
            pid = up.pid;
            if with_sound.contains(&pid) { return pid; }
        }
        top
    };
    // Apps named outright claim their trees before the game's row.
    let mut rows: Vec<&Row> = input.rows.iter().filter(|r| r.kind != AudioSourceKind::OtherSounds).collect();
    rows.sort_by_key(|r| r.kind == AudioSourceKind::Game);
    let game_own = !input.on_outputs.contains(&input.game);
    for row in rows {
        let game = row.kind == AudioSourceKind::Game;
        let tops = match row.kind {
            AudioSourceKind::Game if input.game != 0 && tree.by.contains_key(&input.game) => {
                let root = tree.game_root(input.game);
                vec![if on_device.contains(&root) && game_own { input.game } else { root }]
            }
            AudioSourceKind::Discord => tree.tops(procs, |n| matches!(n, "Discord" | "DiscordPTB" | "DiscordCanary")),
            AudioSourceKind::App => input.targets.get(&row.id).map(|t| tree.tops(procs, |n| n.eq_ignore_ascii_case(t))).unwrap_or_default(),
            _ => continue,
        };
        // An app can run as several trees (Discord's own voice helper, a second window): its row records them all.
        let mut mine = vec![];
        for mut top in tops {
            if inside.contains(&top) || above.contains(&top) || on_device.contains(&top) && !(game && game_own) { continue; }
            if game { top = with_launcher(top, &inside, &above); }
            claim(top, &mut inside, &mut above);
            mine.push(top);
        }
        if !mine.is_empty() { result.insert(row.id.clone(), mine); }
    }
    let Some(other) = input.rows.iter().find(|r| r.kind == AudioSourceKind::OtherSounds) else { return result };
    let above_self: HashSet<u32> = procs.iter().filter(|p| is_self(&p.name)).flat_map(|p| tree.above(p.pid)).collect();
    let take: HashSet<u32> = with_sound.iter().copied()
        .filter(|p| *p != 0 && !on_device.contains(p) && !above.contains(p) && !above_self.contains(p) && !inside.contains(p))
        .filter(|p| tree.by.get(p).is_some_and(|q| !is_self(&q.name) && !(input.left_out)(&q.name))).collect();
    let mut v: Vec<u32> = take.iter().copied().filter(|&p| !tree.above(p).iter().any(|a| take.contains(a))).collect();
    v.sort();
    if !v.is_empty() { result.insert(other.id.clone(), v); }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune_core::settings::Audio;
    struct No;
    impl Look for No {}
    fn p(pid: u32, parent: u32, name: &str) -> Proc { Proc { pid, parent, name: name.into() } }
    fn run(procs: &[Proc], sound: &[u32], game: u32, on: &[u32]) -> HashMap<String, Vec<u32>> {
        let rows = super::super::plan::plan(&Audio { sources: Audio::built_in(), ..Default::default() }, true, true, false).rows;
        assign(procs, &sound.iter().copied().collect(), &Input { game, rows: &rows, targets: &HashMap::new(), on_outputs: &on.iter().copied().collect(), left_out: &is_mixer, own_name: "Rune" }, &No)
    }
    #[test]
    fn nothing_twice() {
        let procs = [p(1, 0, "explorer"), p(10, 1, "steam"), p(11, 10, "game"), p(12, 11, "helper"), p(20, 1, "Discord"), p(21, 20, "Discord"),
            p(30, 1, "chrome"), p(31, 30, "chrome"), p(40, 1, "Rune"), p(50, 1, "Elgato Wave Link")];
        let r = run(&procs, &[10, 11, 12, 21, 31, 40, 50], 11, &[]);
        assert_eq!(r["game"], [11]);
        assert_eq!(r["discord"], [20]);
        assert_eq!(r["other"], [31]);
    }
    #[test]
    fn an_app_of_several_trees_is_one_row() {
        let procs = [p(1, 0, "explorer"), p(20, 1, "Discord"), p(21, 20, "Discord"), p(25, 1, "Discord"), p(26, 25, "Discord"), p(30, 1, "music")];
        let r = run(&procs, &[21, 26, 30], 0, &[]);
        assert_eq!(r["discord"], [20, 25]);
        assert_eq!(r["other"], [30]);
    }
    #[test]
    fn launcher_with_voice_chat() {
        let procs = [p(1, 0, "explorer"), p(5, 1, "RiotClientServices"), p(6, 5, "VALORANT"), p(7, 6, "VALORANT-Win64-Shipping")];
        assert_eq!(run(&procs, &[5, 7], 7, &[])["game"], [5]);
        assert_eq!(run(&procs, &[7], 7, &[])["game"], [7]);
    }
    #[test]
    fn a_device_row_keeps_its_players() {
        let procs = [p(1, 0, "explorer"), p(20, 1, "Discord"), p(21, 20, "Discord"), p(30, 1, "music")];
        let r = run(&procs, &[21, 30], 0, &[21]);
        assert!(!r.contains_key("discord"));
        assert_eq!(r["other"], [30]);
    }
    #[test]
    fn strange_trees_end() {
        assert!(run(&[p(1, 2, "a"), p(2, 1, "a"), p(3, 3, "b")], &[1, 2, 3], 1, &[]).contains_key("game"));
    }
}
