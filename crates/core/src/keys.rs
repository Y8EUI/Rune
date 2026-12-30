//! Hotkeys by the names the settings keep: keys and mouse buttons ("Alt+F8", "Ctrl+Mouse4") and controller buttons
//! ("Pad+View+RB"); and which of them fire from one look at the keys or the controllers.
use std::fmt;

pub const CTRL: u8 = 1;
pub const ALT: u8 = 2;
pub const SHIFT: u8 = 4;
pub const WIN: u8 = 8;

/// A key with its modifiers (`pad` is 0), or a controller's buttons (`vk` and `mods` are 0).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Combo { pub mods: u8, pub vk: u8, pub pad: u32 }

/// The first name is the one written; every name is read, in any case. The same names as the original's settings.
const KEYS: &[(u8, &[&str])] = &[
    (0x03, &["Cancel"]), (0x04, &["MouseMiddle", "MButton"]), (0x05, &["Mouse4", "XButton1"]), (0x06, &["Mouse5", "XButton2"]),
    (0x08, &["Back"]), (0x09, &["Tab"]), (0x0a, &["LineFeed"]), (0x0c, &["Clear"]), (0x0d, &["Return", "Enter"]), (0x13, &["Pause"]),
    (0x14, &["Capital", "CapsLock"]), (0x15, &["KanaMode", "HanguelMode", "HangulMode"]), (0x17, &["JunjaMode"]), (0x18, &["FinalMode"]), (0x19, &["HanjaMode", "KanjiMode"]),
    (0x1b, &["Escape"]), (0x1c, &["IMEConvert"]), (0x1d, &["IMENonconvert"]), (0x1e, &["IMEAccept", "IMEAceept"]), (0x1f, &["IMEModeChange"]),
    (0x20, &["Space"]), (0x21, &["PageUp", "Prior"]), (0x22, &["PageDown", "Next"]), (0x23, &["End"]), (0x24, &["Home"]),
    (0x25, &["Left"]), (0x26, &["Up"]), (0x27, &["Right"]), (0x28, &["Down"]), (0x29, &["Select"]), (0x2a, &["Print"]), (0x2b, &["Execute"]),
    (0x2c, &["PrintScreen", "Snapshot"]), (0x2d, &["Insert"]), (0x2e, &["Delete"]), (0x2f, &["Help"]), (0x5d, &["Apps"]), (0x5f, &["Sleep"]),
    (0x6a, &["Multiply"]), (0x6b, &["Add"]), (0x6c, &["Separator"]), (0x6d, &["Subtract"]), (0x6e, &["Decimal"]), (0x6f, &["Divide"]),
    (0x90, &["NumLock"]), (0x91, &["Scroll"]),
    (0xa6, &["BrowserBack"]), (0xa7, &["BrowserForward"]), (0xa8, &["BrowserRefresh"]), (0xa9, &["BrowserStop"]), (0xaa, &["BrowserSearch"]),
    (0xab, &["BrowserFavorites"]), (0xac, &["BrowserHome"]), (0xad, &["VolumeMute"]), (0xae, &["VolumeDown"]), (0xaf, &["VolumeUp"]),
    (0xb0, &["MediaNextTrack"]), (0xb1, &["MediaPreviousTrack"]), (0xb2, &["MediaStop"]), (0xb3, &["MediaPlayPause"]), (0xb4, &["LaunchMail"]),
    (0xb5, &["SelectMedia"]), (0xb6, &["LaunchApplication1"]), (0xb7, &["LaunchApplication2"]),
    (0xba, &["OemSemicolon", "Oem1"]), (0xbb, &["Oemplus"]), (0xbc, &["Oemcomma"]), (0xbd, &["OemMinus"]), (0xbe, &["OemPeriod"]),
    (0xbf, &["OemQuestion", "Oem2"]), (0xc0, &["Oemtilde", "Oem3"]), (0xdb, &["OemOpenBrackets", "Oem4"]), (0xdc, &["OemPipe", "Oem5"]),
    (0xdd, &["OemCloseBrackets", "Oem6"]), (0xde, &["OemQuotes", "Oem7"]), (0xdf, &["Oem8"]), (0xe2, &["OemBackslash", "Oem102"]),
    (0xe5, &["ProcessKey"]), (0xe7, &["Packet"]), (0xf6, &["Attn"]), (0xf7, &["Crsel"]), (0xf8, &["Exsel"]), (0xf9, &["EraseEof"]),
    (0xfa, &["Play"]), (0xfb, &["Zoom"]), (0xfc, &["NoName"]), (0xfd, &["Pa1"]), (0xfe, &["OemClear"]),
];
/// XInput's own bits, and the triggers pressed past half way as two more.
pub const LEFT_TRIGGER: u32 = 0x1_0000;
pub const RIGHT_TRIGGER: u32 = 0x2_0000;
const PAD: [(&str, u32); 16] = [
    ("View", 0x20), ("Menu", 0x10), ("LB", 0x100), ("RB", 0x200), ("LT", LEFT_TRIGGER), ("RT", RIGHT_TRIGGER), ("LS", 0x40), ("RS", 0x80),
    ("Up", 1), ("Down", 2), ("Left", 4), ("Right", 8), ("A", 0x1000), ("B", 0x2000), ("X", 0x4000), ("Y", 0x8000),
];

/// A key's name as the settings write it; "" for a modifier, the left and right mouse buttons and unknown keys.
pub fn name(vk: u8) -> String {
    match vk {
        b'0'..=b'9' | b'A'..=b'Z' => (vk as char).to_string(),
        0x60..=0x69 => format!("NumPad{}", vk - 0x60),
        0x70..=0x87 => format!("F{}", vk - 0x6f),
        _ => KEYS.iter().find(|k| k.0 == vk).map_or(String::new(), |k| k.1[0].into()),
    }
}
/// The key of a name, in any case ("D5" and "5" are the same).
pub fn code(name: &str) -> Option<u8> {
    let b = name.as_bytes();
    if b.len() == 1 && b[0].is_ascii_alphanumeric() { return Some(b[0].to_ascii_uppercase()); }
    let number = |head: &str| -> Option<u8> {
        let rest = name.get(head.len()..).filter(|_| name.get(..head.len()).is_some_and(|h| h.eq_ignore_ascii_case(head)))?;
        if rest.starts_with('0') && rest.len() > 1 || !rest.bytes().all(|c| c.is_ascii_digit()) { return None; }
        rest.parse().ok()
    };
    if let Some(n) = number("NumPad").filter(|n| *n < 10) { return Some(0x60 + n); }
    if let Some(n) = number("F").filter(|n| (1..=24).contains(n)) { return Some(0x6f + n); }
    if let Some(n) = number("D").filter(|n| *n < 10) { return Some(b'0' + n); }
    KEYS.iter().find(|k| k.1.iter().any(|n| n.eq_ignore_ascii_case(name))).map(|k| k.0)
}
/// The mouse's middle and side buttons: Windows's own hotkeys take none, the looks do.
pub fn is_mouse(vk: u8) -> bool { matches!(vk, 4..=6) }
/// Any modifier's key, left or right or either.
pub fn is_modifier(vk: u8) -> bool { matches!(vk, 0x10..=0x12 | 0x5b | 0x5c | 0xa0..=0xa5) }

impl Combo {
    pub fn parse(s: &str) -> Option<Combo> {
        let s = s.trim();
        if let Some(rest) = s.get(..4).filter(|h| h.eq_ignore_ascii_case("pad+") || h.eq_ignore_ascii_case("pad:")).map(|_| &s[4..]) {
            let pad = rest.split('+').try_fold(0, |all, part| PAD.iter().find(|p| p.0.eq_ignore_ascii_case(part.trim())).map(|p| all | p.1))?;
            return Some(Combo { pad, ..Default::default() });
        }
        let (mut mods, mut vk) = (0, None);
        for part in s.split('+').map(str::trim) {
            mods |= match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => CTRL,
                "alt" => ALT,
                "shift" => SHIFT,
                "win" | "windows" => WIN,
                _ => { if vk.is_some() { return None; } vk = Some(code(part)?); 0 }
            };
        }
        Some(Combo { mods, vk: vk?, pad: 0 })
    }
    pub fn is_pad(self) -> bool { self.pad != 0 }
    /// F13 to F24, which only mouse and keyboard software sends for a side button, also fire with Shift or Ctrl held:
    /// a game's run or crouch.
    pub fn allows_held(self) -> bool { matches!(self.vk, 0x7c..=0x87) }
    /// A key games use too, alone or with Shift: pressed for the game, it would run its action as well.
    pub fn used_in_games(self) -> bool {
        self.vk != 0 && self.mods & (CTRL | ALT | WIN) == 0
            && matches!(self.vk, b'A'..=b'Z' | b'0'..=b'9' | 0x60..=0x7b | 0x08 | 0x09 | 0x0d | 0x20..=0x28 | 0x2d | 0x2e | 0xba..=0xc0 | 0xdb..=0xdf | 0xe2)
    }
    /// Given to Windows as a hotkey of its own (heard over a game run as administrator); others are only looked for, so
    /// the game keeps them.
    pub fn for_windows(self) -> bool { self.vk != 0 && !is_mouse(self.vk) && !self.used_in_games() }
}
impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.pad != 0 {
            f.write_str("Pad")?;
            return PAD.iter().filter(|p| self.pad & p.1 != 0).try_for_each(|p| write!(f, "+{}", p.0));
        }
        for (bit, name) in [(CTRL, "Ctrl+"), (ALT, "Alt+"), (SHIFT, "Shift+"), (WIN, "Win+")] { if self.mods & bit != 0 { f.write_str(name)?; } }
        f.write_str(&name(self.vk))
    }
}

/// A key at one look: down now; pressed since the last look (Windows keeps that, so a macro's quick press still counts).
pub const DOWN: u8 = 1;
pub const TAPPED: u8 = 2;
/// What a look reads besides the hotkeys' own keys: Ctrl, Alt, Shift, both Windows keys.
pub const MODIFIERS: [u8; 5] = [0x11, 0x12, 0x10, 0x5b, 0x5c];

struct Key { id: usize, vk: u8, want: u8, may: u8, down: bool }
/// Which key combos fire: once as the key goes down with exactly its modifiers held, not again until it is let go.
#[derive(Default)]
pub struct Matcher { keys: Vec<Key>, watched: Vec<u8> }
impl Matcher {
    /// The combos, by any numbers of the caller's (controller combos are left out; of two alike the first counts).
    pub fn new(combos: impl IntoIterator<Item = (usize, Combo)>) -> Matcher {
        let mut all: Vec<(usize, Combo)> = vec![];
        for c in combos { if c.1.vk != 0 && !all.iter().any(|a| a.1 == c.1) { all.push(c); } }
        let keys = all.iter().map(|&(id, c)| {
            // F13 and Ctrl+F13 both set: each only as it is.
            let alone = all.iter().filter(|o| o.1.vk == c.vk).count() == 1;
            Key { id, vk: c.vk, want: c.mods, may: if alone && c.allows_held() { CTRL | SHIFT } else { 0 }, down: false }
        }).collect();
        let mut watched: Vec<u8> = all.iter().map(|c| c.1.vk).collect();
        watched.sort_unstable();
        watched.dedup();
        Matcher { keys, watched }
    }
    /// The keys a look has to read, with `MODIFIERS`; none: no look is needed.
    pub fn watched(&self) -> &[u8] { &self.watched }
    /// One look; `states` by key code. Calls `fire` with the number of each combo that fires.
    pub fn look(&mut self, states: &[u8; 256], mut fire: impl FnMut(usize)) {
        let mods = |bits: u8| {
            let on = |vk: u8, m: u8| if states[vk as usize] & bits != 0 { m } else { 0 };
            on(0x11, CTRL) | on(0x12, ALT) | on(0x10, SHIFT) | on(0x5b, WIN) | on(0x5c, WIN)
        };
        let (held, pressed) = (mods(DOWN), mods(DOWN | TAPPED));
        for k in &mut self.keys {
            let state = states[k.vk as usize];
            // A key held now wants its modifiers held now; one let go already takes them tapped too.
            let have = if state & DOWN != 0 { held } else { pressed };
            if state != 0 && !k.down && k.want & !have == 0 && held & !(k.want | k.may) == 0 { k.down = true; fire(k.id); }
            if state & DOWN == 0 { k.down = false; }
        }
    }
    /// What is held as watching starts (a combo just typed into a hotkey box) fires only when pressed anew.
    pub fn prime(&mut self, states: &[u8; 256]) {
        self.keys.iter_mut().for_each(|k| k.down = false);
        self.look(states, |_| {});
    }
}

/// Controllers XInput knows.
pub const PADS: usize = 4;
/// Which controller combos fire: once when all its buttons are down on one controller and one of them just went down,
/// whatever else is held.
#[derive(Default)]
pub struct PadMatcher { combos: Vec<(usize, u32, bool)>, before: [u32; PADS] }
impl PadMatcher {
    pub fn new(combos: impl IntoIterator<Item = (usize, Combo)>) -> PadMatcher {
        let mut all: Vec<(usize, u32, bool)> = vec![];
        for (id, c) in combos { if c.pad != 0 && !all.iter().any(|a| a.1 == c.pad) { all.push((id, c.pad, false)); } }
        PadMatcher { combos: all, before: [0; PADS] }
    }
    /// No combo: the controllers need not be read at all.
    pub fn is_empty(&self) -> bool { self.combos.is_empty() }
    pub fn look(&mut self, pads: &[u32; PADS], mut fire: impl FnMut(usize)) {
        for (id, want, down) in &mut self.combos {
            let (mut held, mut fresh) = (false, false);
            for (now, before) in pads.iter().zip(&self.before) {
                if now & *want == *want { held = true; fresh |= now & !before & *want != 0; }
            }
            if held && fresh && !*down { fire(*id); }
            *down = held;
        }
        self.before = *pads;
    }
    pub fn prime(&mut self, pads: &[u32; PADS]) {
        self.before = *pads;
        self.look(pads, |_| {});
    }
}

/// A controller combo pressed into a hotkey box: the most buttons held together on one controller, known once all are let
/// go. What was held before the box had focus counts after it is let go.
pub struct PadCapture { ignored: [u32; PADS], pad: Option<usize>, most: u32 }
impl PadCapture {
    pub fn new(now: [u32; PADS]) -> PadCapture { PadCapture { ignored: now, pad: None, most: 0 } }
    pub fn look(&mut self, pads: &[u32; PADS]) -> Option<Combo> {
        for (i, p) in self.ignored.iter_mut().zip(pads) { *i &= p; }
        let pad = match self.pad { Some(p) => p, None => { let p = (0..PADS).find(|&p| pads[p] & !self.ignored[p] != 0)?; *self.pad.insert(p) } };
        let now = pads[pad] & !self.ignored[pad];
        if now.count_ones() > self.most.count_ones() { self.most = now; }
        if now != 0 { return None; }
        self.pad = None;
        Some(Combo { pad: std::mem::take(&mut self.most), ..Default::default() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(s: &str) -> Combo { Combo::parse(s).unwrap_or_else(|| panic!("{s}")) }

    #[test]
    fn names_round_trip() {
        for (given, written) in [("ctrl+f8", "Ctrl+F8"), ("shift+alt+win+ctrl+S", "Ctrl+Alt+Shift+Win+S"), ("Alt+1", "Alt+1"), ("Alt+D1", "Alt+1"), ("Control + Enter", "Ctrl+Return"),
            ("Next", "PageDown"), ("mouse5", "Mouse5"), ("XButton1", "Mouse4"), ("Ctrl+MouseMiddle", "Ctrl+MouseMiddle"), ("numpad5", "NumPad5"), ("oem102", "OemBackslash"),
            ("pad+rb+view", "Pad+View+RB"), ("Pad:LB+RB", "Pad+LB+RB"), ("Pad+LT+RT+A", "Pad+LT+RT+A")] {
            assert_eq!(c(given).to_string(), written);
            assert_eq!(c(written), c(given));
        }
        for s in ["", "   ", "Ctrl+", "Foo", "Ctrl+Shift", "Ctrl+ControlKey", "Ctrl+F8+F9", "LButton", "RButton", "MouseLeft", "F25", "F0", "F01", "12", "Pad", "Pad+", "Pad+Q", "NumPad10", "ع", "Padع", "KeyCode"] {
            assert_eq!(Combo::parse(s), None, "{s}");
        }
        for vk in 0..=255u8 { let n = name(vk); if !n.is_empty() { assert_eq!(code(&n), Some(vk), "{n}"); assert!(!is_modifier(vk)); } }
        for k in crate::settings::Settings::default().hotkeys.by_action(&Default::default()) { assert!(k.1.is_empty() || Combo::parse(&k.1).is_some()); }
    }
    #[test]
    fn keys_of_games() {
        for k in ["W", "Shift+W", "Space", "F5", "Shift+F1", "Enter", "Tab", "1", "NumPad5", "Add", "Oemcomma", "Up", "Insert", "PageDown"] { assert!(c(k).used_in_games() && !c(k).for_windows(), "{k}"); }
        for k in ["Alt+F8", "Alt+Shift+F7", "Ctrl+W", "Win+G", "F13", "Shift+F17", "PrintScreen", "Pause", "Scroll"] { assert!(!c(k).used_in_games() && c(k).for_windows(), "{k}"); }
        assert!(!c("Mouse4").used_in_games() && !c("Mouse4").for_windows() && !c("Pad+A").for_windows());
    }

    const ALT_KEY: u8 = 0x12;
    const F8: u8 = 0x77;
    fn matcher(k: &[&str]) -> Matcher { Matcher::new(k.iter().map(|s| c(s)).enumerate()) }
    fn look(m: &mut Matcher, down: &[u8], tapped: &[u8]) -> Vec<usize> {
        let mut s = [0; 256];
        down.iter().for_each(|&k| s[k as usize] |= DOWN);
        tapped.iter().for_each(|&k| s[k as usize] |= TAPPED);
        let mut v = vec![];
        m.look(&s, |i| v.push(i));
        v
    }
    #[test]
    fn a_hotkey_fires_once_a_press_with_exactly_its_modifiers() {
        let mut m = matcher(&["Alt+F8", "Ctrl+Alt+F8", "Alt+F8"]);
        assert_eq!(m.watched(), [F8]);
        assert!(look(&mut m, &[ALT_KEY], &[]).is_empty());
        assert_eq!(look(&mut m, &[ALT_KEY, F8], &[]), [0]);
        assert!(look(&mut m, &[ALT_KEY, F8], &[]).is_empty());
        look(&mut m, &[ALT_KEY], &[]);
        assert_eq!(look(&mut m, &[0x11, ALT_KEY, F8], &[]), [1]);
        look(&mut m, &[], &[]);
        assert!(look(&mut m, &[0x5b, ALT_KEY, F8], &[]).is_empty());
        look(&mut m, &[], &[]);
        assert_eq!(look(&mut m, &[], &[ALT_KEY, F8]), [0], "a macro between two looks");
        assert!(look(&mut m, &[0x10], &[ALT_KEY, F8]).is_empty());
        let mut m = matcher(&["Alt+F7", "Alt+Shift+F7"]);
        assert_eq!(look(&mut m, &[ALT_KEY, 0x76], &[0x10]), [0], "Shift let go just before");
        assert_eq!(look(&mut matcher(&["F17"]), &[0x10, 0x11, 0x80], &[]), [0]);
        assert!(look(&mut matcher(&["F17"]), &[ALT_KEY, 0x80], &[]).is_empty());
        assert_eq!(look(&mut matcher(&["F17", "Shift+F17"]), &[0x10, 0x80], &[]), [1]);
        assert_eq!(look(&mut matcher(&["Mouse4"]), &[1, 5], &[]), [0]);
        let mut m = matcher(&["Alt+F8"]);
        let mut s = [0; 256];
        (s[ALT_KEY as usize], s[F8 as usize]) = (DOWN, DOWN);
        m.prime(&s);
        assert!(look(&mut m, &[ALT_KEY, F8], &[]).is_empty());
    }
    #[test]
    fn controllers() {
        let mut m = PadMatcher::new([(7, c("Pad+View+RB")), (8, c("Alt+F8"))]);
        let mut at = |a: u32, b: u32| { let mut v = vec![]; m.look(&[a, b, 0, 0], |i| v.push(i)); v };
        assert!(at(0x20, 0x200).is_empty(), "two controllers are not one");
        assert_eq!(at(0x20 | 0x200 | 0x1000, 0), [7], "a game's buttons held too");
        assert!(at(0x20 | 0x200, 0).is_empty());
        assert!(at(0x20, 0).is_empty());
        assert_eq!(at(0x20 | 0x200, 0), [7]);
        let mut p = PadCapture::new([0x1000, 0, 0, 0]);
        assert_eq!(p.look(&[0x1000, 0x20, 0, 0]), None);
        assert_eq!(p.look(&[0x1000, 0x220, 0, 0]), None);
        assert_eq!(p.look(&[0, 0x200, 0, 0]), None);
        assert_eq!(p.look(&[0; 4]).unwrap().to_string(), "Pad+View+RB");
        assert_eq!(p.look(&[0x1000, 0, 0, 0]), None);
        assert_eq!(p.look(&[0; 4]).unwrap().to_string(), "Pad+A");
    }
}
