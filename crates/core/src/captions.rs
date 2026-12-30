//! What auto captions know without listening: which tracks are heard, where the speech is, which language it may be in, what a model
//! writes that nobody said, and how spoken lines become lines on the picture (their breaks, times and rows) and subtitle files.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// A word and when it is said, seconds of the clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Word { pub start: f64, pub end: f64, pub text: String }

/// One spoken line.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Caption {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Empty: not known, the line's time is shared by the words' lengths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<Word>,
    /// Where it was heard (`Source::key`, or `CHARACTERS`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

// ---------------------------------------------------------------- the tracks

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Role { Mix, Game, Discord, Microphone, Other, Shared, App, System }
impl Role {
    const NAMES: [(Role, &str); 7] = [(Role::Mix, "Mix"), (Role::Game, "Game"), (Role::Discord, "Discord"), (Role::Microphone, "Microphone"),
        (Role::Other, "Other sounds"), (Role::Shared, "Shared"), (Role::System, "System")];
    /// The name Rune writes into the file for its own tracks; an app's track carries the app's name.
    pub fn name(self) -> &'static str { Self::NAMES.iter().find(|n| n.0 == self).map_or("App", |n| n.1) }
    fn of(name: &str) -> Role { Self::NAMES.iter().find(|n| n.1.eq_ignore_ascii_case(name)).map_or(Role::App, |n| n.0) }
}

/// A sound track that can be heard alone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Source {
    /// The n-th sound track of the file, from 0.
    pub track: usize,
    pub role: Role,
    pub label: String,
    /// Heard without being asked.
    pub on: bool,
}
/// The source of game lines taken for the game's own characters, not players.
pub const CHARACTERS: &str = "Game.Characters";
impl Source {
    /// What a line remembers of where it was heard: two apps stay two sources.
    pub fn key(&self) -> String { if self.role == Role::App { format!("App:{}", self.label) } else { format!("{:?}", self.role) } }
    /// For the log: never an app's or a device's name.
    pub fn log_name(&self) -> String { if self.role == Role::App { format!("App {}", self.track) } else { format!("{:?}", self.role) } }
}

/// Apps that play a show or a song (a file cuts names to 12 letters): not heard unless asked.
const NOT_VOICES: [&str; 12] = ["brave", "chrom", "msedge", "microsoft ed", "firefox", "opera", "vivaldi", "spotify", "vlc", "itunes", "music", "youtube"];

/// The tracks captions can hear, from the names of the file's sound tracks in their order: every track after the mix, or the mix when
/// nothing else is known. A file without names and with three tracks is one of Rune 1.0's: the mix, the PC's sound, the microphone.
pub fn sources(names: &[String]) -> Vec<Source> {
    let tracks: Vec<(Role, String)> = match names {
        [first, ..] if Role::of(first) == Role::Mix => names.iter().map(|n| (Role::of(n), n.clone())).collect(),
        [_, _, _] => [Role::Mix, Role::System, Role::Microphone].map(|r| (r, r.name().into())).into(),
        _ => vec![],
    };
    let mic = tracks.iter().any(|t| t.0 == Role::Microphone);
    let own: Vec<Source> = tracks.into_iter().enumerate().filter(|(_, t)| t.0 != Role::Mix).map(|(track, (role, label))| {
        let low = label.to_lowercase();
        let on = match role {
            // Without a track of its own the microphone talks in the shared one.
            Role::Shared => !mic,
            Role::Other => false,
            Role::App => !NOT_VOICES.iter().any(|n| low.contains(n)),
            _ => true,
        };
        Source { track, role, label, on }
    }).collect();
    if own.is_empty() { vec![Source { track: 0, role: Role::Mix, label: Role::Mix.name().into(), on: true }] } else { own }
}

/// Voice chat is sent narrow: nothing above 8 kHz. A line of the game's own characters is full-band, and short.
/// `share`: the part of its energy above 8 kHz.
pub fn is_character(share: f64, seconds: f64) -> bool { seconds < CHARACTER_SECONDS && share >= 0.003 }
/// Longer talk is somebody talking.
pub const CHARACTER_SECONDS: f64 = 5.0;

// ---------------------------------------------------------------- the languages

pub const AUTO: &str = "auto";
/// Whisper's codes for Rune's own languages.
pub const LANGUAGES: [&str; 8] = ["ar", "en", "zh", "ru", "es", "pt", "de", "fr"];
/// How likely a piece is to be in each language.
pub type Chances = HashMap<String, f32>;

/// A known code as it is, anything else is "auto".
pub fn language(code: &str) -> &'static str { LANGUAGES.iter().find(|l| **l == code).copied().unwrap_or(AUTO) }

/// The languages a piece may be in: the chosen one ("auto": Rune's own), English, and with "auto" what the clip mostly speaks. Left
/// free, Whisper hears a short "GG" as Icelandic.
pub fn candidates(chosen: &str, ui: &str, dominant: Option<&str>) -> Vec<String> {
    let auto = language(chosen) == AUTO;
    let own = language(ui.split('-').next().unwrap_or(""));
    let mut all: Vec<String> = vec![];
    for c in [if !auto { chosen } else if own == AUTO { "en" } else { own }, "en", if auto { dominant.unwrap_or("en") } else { "en" }] {
        if !all.iter().any(|a| a == c) { all.push(c.into()); }
    }
    all
}
/// What a clip mostly speaks, of every language Whisper knows: each piece's chances by how long it talks.
pub fn dominant<'a>(pieces: impl IntoIterator<Item = (f64, &'a Chances)>) -> Option<String> {
    let mut sum: HashMap<&str, f64> = HashMap::new();
    for (seconds, chances) in pieces { for (code, c) in chances { *sum.entry(code).or_default() += seconds * *c as f64; } }
    sum.into_iter().filter(|s| s.1 > 0.0).max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(a.0))).map(|s| s.0.into())
}
/// The likeliest of the candidates, the first when none is.
pub fn likeliest<'a>(candidates: &'a [String], chances: &Chances) -> &'a str {
    let chance = |c: &String| chances.get(c).copied().unwrap_or(0.0);
    let mut best = candidates.first();
    for c in candidates { if best.is_some_and(|b| chance(c) > chance(b)) { best = Some(c); } }
    best.map_or("en", |b| b)
}
/// Arabic may be spoken in a run with these settings: its own model is wanted.
pub fn needs_arabic(chosen: &str, ui: &str) -> bool { candidates(chosen, ui, None).iter().any(|c| c == "ar") }

// ---------------------------------------------------------------- where the speech is

/// Room kept around speech, so that its first and last sounds are not cut.
pub const BEFORE: f64 = 0.25;
pub const AFTER: f64 = 0.35;

/// The spoken parts (seconds) from the detector's chance of speech in each `frame` seconds. Short pauses stay inside a part, clicks are
/// none, and talk that goes on past 24 s is cut at its weakest moment in the last six.
pub fn regions(chances: &[f32], frame: f64) -> Vec<(f64, f64)> {
    let mut runs: Vec<(usize, usize, usize)> = vec![];
    for (i, _) in chances.iter().enumerate().filter(|c| *c.1 >= 0.5) {
        match runs.last_mut() {
            Some(r) if ((i - r.1 - 1) as f64) * frame < 0.8 => (r.1, r.2) = (i, r.2 + 1),
            _ => runs.push((i, i, 1)),
        }
    }
    let length = chances.len() as f64 * frame;
    let (most, within) = (((24.0 / frame) as usize).max(2), (6.0 / frame) as usize);
    let mut parts = vec![];
    for (mut first, last, _) in runs.into_iter().filter(|r| r.2 as f64 * frame >= 0.25) {
        let mut start = (first as f64 * frame - BEFORE).max(0.0);
        while last - first + 1 > most {
            let from = first + (most - within.min(most - 1));
            let mut cut = from;
            for i in from..=(first + most).min(last) { if chances[i] <= chances[cut] { cut = i; } }
            // No room around a cut: the next part starts right here.
            parts.push((start, cut as f64 * frame));
            (first, start) = (cut, cut as f64 * frame);
        }
        parts.push((start, ((last + 1) as f64 * frame + AFTER).min(length)));
    }
    parts
}
/// The parts as pieces a model hears in one go: 25 s at most, parts under a second apart together.
pub fn pieces(regions: &[(f64, f64)]) -> Vec<(f64, f64)> {
    const MOST: f64 = 25.0;
    let mut out: Vec<(f64, f64)> = vec![];
    for &(start, end) in regions {
        let mut at = start;
        while at < end {
            let to = end.min(at + MOST);
            match out.last_mut() {
                Some(p) if at - p.1 < 1.0 && to - p.0 <= MOST => p.1 = to,
                _ => out.push((at, to)),
            }
            at += MOST;
        }
    }
    out
}

// ---------------------------------------------------------------- what a model writes

/// The most tokens a model may write for each second of a piece, and never fewer than the second: a loop ends early.
pub const TOKENS_PER_SECOND: f32 = 16.0;
pub const MIN_TOKENS: i32 = 24;
/// Whisper's own "no speech here" from this on leaves a line out.
pub const NO_SPEECH: f32 = 0.8;

fn spoken(word: &str) -> bool { word.chars().any(char::is_alphanumeric) }
/// A word without its case and punctuation.
fn key(word: &str) -> String { word.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect() }
/// A letter held five times or more is kept three times (digits are left: 100000).
fn held(word: &str) -> String {
    let c: Vec<char> = word.chars().collect();
    let mut out = String::with_capacity(word.len());
    for run in c.chunk_by(|a, b| a == b) { out.extend(&run[..if run.len() > 4 && !run[0].is_numeric() { 3 } else { run.len() }]); }
    out
}
/// Two words or more said again and again in a row stay twice.
fn loops<T>(mut items: Vec<T>, text: impl Fn(&T) -> &str) -> Vec<T> {
    const KEPT: usize = 2;
    let mut keys: Vec<String> = items.iter().map(|i| key(text(i))).collect();
    let mut n = 2;
    while n <= items.len() / (KEPT + 1) {
        let mut at = 0;
        while at + (KEPT + 1) * n <= items.len() {
            let mut times = 1;
            while at + (times + 1) * n <= items.len() && keys[at..at + n] == keys[at + times * n..at + (times + 1) * n] { times += 1; }
            if times > KEPT {
                let gone = at + KEPT * n..at + times * n;
                items.drain(gone.clone());
                keys.drain(gone);
            }
            at += 1;
        }
        n += 1;
    }
    items
}
/// A model's line without held letters, loops and what is no word at all; empty: nothing was said.
pub fn tidy(text: &str) -> String {
    let words = text.split_whitespace().map(held).filter(|w| spoken(w)).collect();
    loops(words, |w: &String| w).join(" ")
}
/// The same for a line's words; those that stay keep their times.
pub fn tidy_words(words: Vec<Word>) -> Vec<Word> {
    let words = words.into_iter().map(|w| Word { text: held(&w.text), ..w }).filter(|w| spoken(&w.text)).collect();
    loops(words, |w: &Word| &w.text)
}
/// A model's tokens (their bytes, start, end) made into words: a space starts a new one, and a letter may be split between two tokens.
pub fn join(tokens: impl IntoIterator<Item = (Vec<u8>, f64, f64)>) -> Vec<Word> {
    let mut words = vec![];
    let (mut bytes, mut from, mut to) = (vec![], 0.0, 0.0);
    let mut flush = |bytes: &mut Vec<u8>, start: f64, end: f64| {
        let text = String::from_utf8_lossy(bytes).trim().to_string();
        if !text.is_empty() { words.push(Word { start, end: end.max(start), text }); }
        bytes.clear();
    };
    for (token, start, end) in tokens {
        if token.is_empty() { continue; }
        if token[0] == b' ' || bytes.is_empty() { flush(&mut bytes, from, to); from = start; }
        bytes.extend(token);
        to = end;
    }
    flush(&mut bytes, from, to);
    words
}
/// What a model heard in a piece, in the clip's time: the piece starts at `start` and is `seconds` long.
pub fn placed(heard: Vec<Caption>, start: f64, seconds: f64, source: &str) -> Vec<Caption> {
    let within = |t: f64| start + if t.is_finite() { t.clamp(0.0, seconds) } else { 0.0 };
    heard.into_iter().filter_map(|c| {
        let text = tidy(&c.text);
        if text.is_empty() { return None; }
        let from = within(c.start).max(0.0);
        let to = within(c.end).max(from);
        let words = tidy_words(c.words).into_iter().map(|w| { let s = within(w.start).clamp(from, to); Word { start: s, end: within(w.end).clamp(s, to), text: w.text } }).collect();
        Some(Caption { start: from, end: to, text, words, source: Some(source.into()) })
    }).collect()
}

// ---------------------------------------------------------------- lines on the picture

/// The longest line, in letters (a Chinese sign counts as two, a vowel mark as none).
pub const MAX_LINE: usize = 42;
/// The widest one, as a share of the picture's width.
pub const MAX_WIDTH: f64 = 0.92;
/// The space under captions, as a share of the picture's height; on a 9:16 picture they stay above the sites' own buttons.
pub const BOTTOM: f64 = 0.08;
pub const TALL_BOTTOM: f64 = 0.22;
/// Between two rows.
pub const ROW_GAP: f64 = 0.01;
/// A line that had to wait for a row is left out when less of it than this (seconds) would show.
pub const MIN_SHOWN: f64 = 0.4;

/// A line as it is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// When each word (between spaces) is said, seconds after `start`.
    pub words: Option<Vec<f64>>,
    pub source: Option<String>,
    /// 0: the bottom row; 1: the one above it, while another is said.
    pub row: u8,
}

/// Spoken lines (in the order they are said) as lines on the picture. `wide`: this text is wider than `MAX_WIDTH` in the chosen font.
pub fn lines(captions: &[Caption], wide: &dyn Fn(&str) -> bool) -> Vec<Line> {
    let mut out: Vec<Line> = vec![];
    // Each track's line before, and where it is.
    let mut last: HashMap<&str, (String, usize)> = HashMap::new();
    for c in captions {
        let mut text = said(&c.text);
        if text.is_empty() || !(c.end > c.start) { continue; }
        // The same line again right after: it stays up. Only its own track's: two people saying the same are two lines.
        let (this, track) = (phrase_key(&text), c.source.as_deref().unwrap_or(""));
        if let Some((before, at)) = last.get(track) && *before == this && c.start - out[*at].end < 1.0 {
            out[*at].end = out[*at].end.max(c.end);
            continue;
        }
        let words = said_words(&c.words);
        if !words.is_empty() { text = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "); }
        let (parts, whole) = split(&text, wide);
        let total: f64 = parts.iter().map(|p| letters(p) as f64).sum::<f64>().max(1.0);
        let (mut at, mut word) = (c.start, 0);
        for (i, part) in parts.iter().enumerate() {
            let count = part.split(' ').filter(|w| !w.is_empty()).count();
            let own = words.get(word..word + count).filter(|_| whole && !words.is_empty());
            word += count;
            let end = if i + 1 == parts.len() { c.end }
                else if let (Some(_), Some(next)) = (own, words.get(word)) { next.start.max(at).min(c.end) }
                else { at + (c.end - c.start) * letters(part) as f64 / total };
            out.push(Line { start: at, end, text: part.clone(), words: own.map(|w| w.iter().map(|w| (w.start - at).max(0.0).min(end - at)).collect()), source: c.source.clone(), row: 0 });
            at = end;
        }
        if !parts.is_empty() { last.insert(track, (this, out.len() - 1)); }
    }
    let places = place(&out.iter().map(|l| (l.start, l.end)).collect::<Vec<_>>());
    let mut out: Vec<Line> = out.into_iter().zip(places).filter_map(|(mut l, p)| {
        let p = p?;
        if let Some(w) = &mut l.words { for s in w { *s = (*s - (p.start - l.start)).max(0.0); } }
        (l.start, l.row) = (p.start, p.row);
        Some(l)
    }).collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place { pub start: f64, pub row: u8 }
/// A row for each line (start, end; any order), so that two said at once both show: the one that starts while another is up goes above it.
/// A third waits for the first row to be free (its words stay where they are said); None: too little of it would be left. Lines placed
/// again (a voice turned on or off) that get none stay as they are.
pub fn place(lines: &[(f64, f64)]) -> Vec<Option<Place>> {
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| lines[*a].0.total_cmp(&lines[*b].0));
    let mut until = [f64::NEG_INFINITY; 2];
    let mut out = vec![None; lines.len()];
    for i in order {
        let (mut start, end) = lines[i];
        let row = match until.iter().position(|u| *u <= start + 1e-9) {
            Some(r) => r,
            None => {
                let r = (until[1] < until[0]) as usize;
                start = until[r];
                if end - start < MIN_SHOWN { continue; }
                r
            }
        };
        until[row] = end;
        out[i] = Some(Place { start, row: row as u8 });
    }
    out
}

/// Case and punctuation gone, words kept apart: to tell a repeated line.
fn phrase_key(text: &str) -> String {
    let s: String = text.chars().flat_map(|c| if c.is_alphanumeric() { c.to_lowercase().collect::<Vec<_>>() } else { vec![' '] }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Without what a model writes for sounds: "[Music]", "(laughs)", "*sighs*", "♪".
fn without_sounds(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let close = match c { '[' => Some(']'), '(' => Some(')'), '*' => Some('*'), _ => None };
        rest = match close.and_then(|e| after.find(e)) {
            Some(n) => { out.push(' '); &after[n + 1..] }
            None => { out.push(if matches!(c, '♪' | '♫' | '\u{fffd}') { ' ' } else { c }); after }
        };
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}
/// Lines nobody says that Whisper learnt from subtitle files.
const CREDITS: [&str; 10] = ["نانسي قنقر", "amara org", "dimatorzok", "редактор субтитров", "untertitel im auftrag des zdf", "zdf für funk",
    "sous titrage st 501", "castingwords", "明镜与点点栏目", "優優獨播劇場"];
fn said(text: &str) -> String {
    let text = without_sounds(text);
    let k = phrase_key(&text);
    if k.is_empty() || CREDITS.iter().any(|c| k.contains(c)) { return String::new(); }
    thrice(text.split(' '), |w| w).join(" ")
}
fn said_words(words: &[Word]) -> Vec<Word> {
    let words = words.iter().map(|w| Word { text: without_sounds(&w.text).replace(' ', ""), ..w.clone() }).filter(|w| spoken(&w.text));
    thrice(words, |w| &w.text)
}
/// A word said more than three times in a row is kept three times: a model's loop goes, a real "no no no" stays.
fn thrice<T>(words: impl Iterator<Item = T>, text: impl Fn(&T) -> &str) -> Vec<T> {
    let mut kept: Vec<T> = vec![];
    let mut run = 0;
    for w in words {
        run = if kept.last().is_some_and(|k| key(text(k)) == key(text(&w))) { run + 1 } else { 1 };
        if run <= 3 { kept.push(w); }
    }
    kept
}

/// Written without spaces: a line may break after any sign.
fn ideograph(c: char) -> bool { matches!(c, '\u{2e80}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ff60}' | '\u{20000}'..='\u{3ffff}') }
fn letters(text: &str) -> usize {
    text.chars().map(|c| match c {
        '\u{300}'..='\u{36f}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}' | '\u{6d6}'..='\u{6ed}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' => 0,
        c if ideograph(c) => 2,
        _ => 1,
    }).sum()
}
/// Small words that belong to the next one: no line ends on them.
const CLING: [&str; 34] = ["و", "يا", "في", "من", "على", "الى", "إلى", "عن", "ما", "لا", "لم", "لن", "ان", "أن", "إن", "هل", "او", "أو", "اللي", "الي", "عشان", "مع", "كل",
    "a", "an", "the", "to", "of", "in", "on", "at", "for", "my", "your"];

/// The text in as few lines as fit, of even lengths; false: a line begins inside a word (Chinese), so words' times no longer fit.
fn split(text: &str, wide: &dyn Fn(&str) -> bool) -> (Vec<String>, bool) {
    let length = letters(text);
    if length <= MAX_LINE && !wide(text) { return (vec![text.into()], true); }
    // What may not be broken, and whether a space goes before it.
    let mut atoms: Vec<(String, bool)> = vec![];
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let mut before = ' ';
        for c in word.chars() {
            let sign = |c: char| ideograph(c) && c.is_alphanumeric();
            // Closing signs stay with what they close.
            if before == ' ' || sign(c) || sign(before) && c.is_alphanumeric() { atoms.push((String::new(), before == ' ')); }
            if let Some(a) = atoms.last_mut() { a.0.push(c); }
            before = c;
        }
    }
    let count = length.div_ceil(MAX_LINE).max(1);
    let target = length as f64 / count as f64;
    let mut lines: Vec<String> = vec![];
    let (mut line, mut whole) = (String::new(), true);
    for (atom, space) in atoms {
        let longer = if line.is_empty() { atom.clone() } else { format!("{line}{}{atom}", if space { " " } else { "" }) };
        // A new line once this one has its share, or when the word would not fit.
        let full = lines.len() + 1 < count && (letters(&longer) as f64 - target).abs() > (letters(&line) as f64 - target).abs();
        if !line.is_empty() && (letters(&longer) > MAX_LINE || full || wide(&longer)) {
            lines.push(std::mem::replace(&mut line, atom));
            whole &= space;
        } else { line = longer; }
    }
    lines.push(line);
    for i in 1..lines.len() {
        let Some((rest, word)) = lines[i - 1].rsplit_once(' ') else { continue };
        if !whole || !CLING.contains(&word.to_lowercase().as_str()) { continue; }
        let next = format!("{word} {}", lines[i]);
        if letters(&next) <= MAX_LINE && !wide(&next) { (lines[i - 1], lines[i]) = (rest.to_string(), next); }
    }
    (lines, whole)
}

// ---------------------------------------------------------------- subtitle files

/// Right-to-left lines carry their direction, so that a full stop or a Latin name does not jump to the wrong end in a player.
fn cue(text: &str) -> String {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let rtl = text.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fefc}'));
    if rtl { format!("\u{200f}{text}\u{200f}") } else { text }
}
fn stamp(t: f64, point: char) -> String {
    let ms = if t.is_finite() { (t.max(0.0) * 1000.0).round() as u64 } else { 0 };
    format!("{:02}:{:02}:{:02}{point}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}
fn in_order<'a>(cues: impl IntoIterator<Item = (f64, f64, &'a str)>) -> Vec<(f64, f64, &'a str)> {
    let mut all: Vec<_> = cues.into_iter().filter(|c| c.1 > c.0 && c.1 > 0.0 && !c.2.trim().is_empty()).collect();
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all
}
/// SubRip from lines (start, end, text) in the finished video's seconds. Two said at once are two cues over each other.
pub fn srt<'a>(cues: impl IntoIterator<Item = (f64, f64, &'a str)>) -> String {
    in_order(cues).iter().enumerate().map(|(i, c)| format!("{}\r\n{} --> {}\r\n{}\r\n\r\n", i + 1, stamp(c.0, ','), stamp(c.1, ','), cue(c.2))).collect()
}
/// WebVTT.
pub fn vtt<'a>(cues: impl IntoIterator<Item = (f64, f64, &'a str)>) -> String {
    let body: String = in_order(cues).iter().map(|c| {
        let text = cue(c.2).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        format!("{} --> {}\n{text}\n\n", stamp(c.0, '.'), stamp(c.1, '.'))
    }).collect();
    format!("WEBVTT\n\n{body}")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn cap(start: f64, end: f64, text: &str) -> Caption { Caption { start, end, text: text.into(), ..Default::default() } }
    fn from(source: &str, start: f64, end: f64, text: &str) -> Caption { Caption { source: Some(source.into()), ..cap(start, end, text) } }
    fn w(start: f64, end: f64, text: &str) -> Word { Word { start, end, text: text.into() } }
    fn made(c: &[Caption]) -> Vec<Line> { lines(c, &|t| t.chars().count() as f64 * 0.015 > MAX_WIDTH) }
    fn texts(c: &[Caption]) -> String { made(c).iter().map(|l| l.text.clone()).collect::<Vec<_>>().join("|") }
    fn near(a: f64, b: f64) { assert!((a - b).abs() < 1e-6, "{a} is not {b}"); }

    #[test]
    fn tracks_and_which_are_heard() {
        let of = |names: &[&str]| sources(&names.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let show = |s: &[Source]| s.iter().map(|s| format!("{}{}{}", s.track, if s.on { "+" } else { "-" }, s.key())).collect::<Vec<_>>().join(" ");
        assert_eq!(show(&of(&["Mix", "Game", "Discord", "Microphone", "Other sounds", "Shared"])), "1+Game 2+Discord 3+Microphone 4-Other 5-Shared");
        assert_eq!(show(&of(&["Mix", "Game", "Shared"])), "1+Game 2+Shared");
        assert_eq!(show(&of(&["Mix", "Google Chrom", "TeamSpeak"])), "1-App:Google Chrom 2+App:TeamSpeak");
        assert_eq!(show(&of(&["SoundHandler", "SoundHandler", "SoundHandler"])), "1+System 2+Microphone");
        for n in [&[][..], &["Mix"], &["x", "y"]] { assert_eq!(show(&of(n)), "0+Mix"); }
        assert_eq!(of(&["Mix", "My Mic"])[0].log_name(), "App 1");
        assert!(is_character(0.01, 2.0) && !is_character(0.01, 5.0) && !is_character(0.001, 2.0));
    }

    #[test]
    fn languages_are_held_to_a_few() {
        let c = |a, b, d| candidates(a, b, d).join(",");
        assert_eq!([c("ar", "en", None), c("auto", "ar", None), c("en", "ar", None)], ["ar,en", "ar,en", "en"]);
        assert_eq!([c("auto", "en", Some("fr")), c("ru", "ar", Some("fr")), c("auto", "pt-BR", None), c("junk", "xx", None)], ["en,fr", "ru,en", "pt,en", "en"]);
        let ch = |v: &[(&str, f32)]| -> Chances { v.iter().map(|(a, b)| (a.to_string(), *b)).collect() };
        let (is, en, fr) = (ch(&[("is", 0.6), ("en", 0.2)]), ch(&[("en", 0.9)]), ch(&[("fr", 0.9)]));
        assert_eq!(dominant([(10.0, &fr), (2.0, &en)]).as_deref(), Some("fr"));
        assert_eq!(dominant([(1.0, &is), (20.0, &en)]).as_deref(), Some("en"));
        assert_eq!(dominant([]), None);
        let two = ["ar".to_string(), "en".to_string()];
        assert_eq!((likeliest(&two, &is), likeliest(&two, &ch(&[])), likeliest(&two[..1], &en)), ("en", "ar", "ar"));
        assert!(needs_arabic("ar", "en") && needs_arabic("auto", "ar") && !needs_arabic("en", "ar") && !needs_arabic("auto", "en"));
    }

    #[test]
    fn speech_is_found_between_silences() {
        let f = 0.032;
        let mut c = vec![];
        for (n, p) in [(100, 0.02), (40, 0.9), (10, 0.1), (30, 0.9), (150, 0.05), (3, 0.95), (150, 0.05), (60, 0.8), (20, 0.0)] { c.extend(vec![p; n]); }
        let r = regions(&c, f);
        assert_eq!(r.len(), 2, "the breath joins, the click is no speech");
        near(r[0].0, 100.0 * f - BEFORE);
        near(r[0].1, 180.0 * f + AFTER);
        near(r[1].0, 483.0 * f - BEFORE);
        let mut long = vec![0.95; (40.0 / f) as usize];
        let weak = (21.0 / f) as usize;
        long[weak] = 0.55;
        let r = regions(&long, f);
        assert_eq!((r.len(), pieces(&r).len()), (2, 2));
        near(r[0].1, weak as f64 * f);
        near(r[1].0, r[0].1);
        assert!(regions(&vec![0.9; 9000], f).iter().all(|p| p.1 - p.0 <= 25.0) && regions(&[], f).is_empty());
        assert_eq!(pieces(&[(0.0, 2.0), (2.5, 4.0)]), [(0.0, 4.0)]);
        assert_eq!(pieces(&[(0.0, 2.0), (3.5, 4.0)]).len(), 2);
        assert_eq!(pieces(&[(0.0, 60.0)]), [(0.0, 25.0), (25.0, 50.0), (50.0, 60.0)]);
        assert_eq!(pieces(&[(0.0, 20.0), (20.5, 30.0)]).len(), 2);
    }

    #[test]
    fn loops_and_held_letters_are_cut() {
        for (a, b) in [("نووووووووو", "نووو"), ("ههههههه", "ههه"), ("Haaaaaaaa", "Haaa"), ("yeees", "yeees"), ("100000 points", "100000 points"), ("((((((", ""), (" ... ", ""), ("ok.", "ok."),
            ("no no no", "no no no"), ("push left push left", "push left push left"), ("go go go push left, push left, Push left push left now", "go go go push left, push left, now")] {
            assert_eq!(tidy(a), b);
        }
        assert_eq!(tidy(&"اتصلت بنا. ".repeat(40)), "اتصلت بنا. اتصلت بنا.");
        let words = ["Haaaaaaaa", "(((((", "push", "left", "push", "left", "push", "left", "now"].iter().enumerate().map(|(i, t)| w(i as f64, i as f64 + 1.0, t)).collect();
        let kept = tidy_words(words);
        assert_eq!(kept.iter().map(|w| format!("{}{}", w.start, w.text)).collect::<Vec<_>>().join(" "), "0Haaa 2push 3left 4push 5left 8now");
        let yalla = " يلا".as_bytes();
        let t = join([(b" Ok".to_vec(), 0.1, 0.2), (b"ay,".to_vec(), 0.2, 0.4), (yalla[..4].to_vec(), 0.5, 0.6), (yalla[4..].to_vec(), 0.6, 0.8), (b" go".to_vec(), 0.9, 1.0)]);
        assert_eq!(t.iter().map(|w| w.text.as_str()).collect::<Vec<_>>(), ["Okay,", "يلا", "go"]);
        assert_eq!((t[1].start, t[1].end), (0.5, 0.8));
        let p = placed(vec![Caption { words: vec![w(0.1, 9.0, "hi")], ..cap(0.0, 7.0, "hi") }, cap(1.0, 2.0, "((((")], 10.0, 2.0, "Game");
        assert_eq!((p.len(), p[0].start, p[0].end, p[0].words[0].start, p[0].words[0].end), (1, 10.0, 12.0, 10.1, 12.0));
    }

    #[test]
    fn real_lines_stay_and_what_nobody_said_goes() {
        assert_eq!(texts(&[cap(0.0, 1.0, " Hello there "), cap(1.0, 2.0, "[Music]"), cap(2.0, 3.0, "♪♪"), cap(3.0, 4.0, "(laughs) GG *sighs*"), cap(4.0, 5.0, "ترجمة نانسي قنقر"), cap(6.0, 6.0, "no time")]), "Hello there|GG");
        let real = ["no no no", "Thanks for watching", "باقي له طلقة وحدة", "go go go, push", "Nice shot, Sam!"];
        assert_eq!(texts(&real.iter().enumerate().map(|(i, t)| cap(i as f64 * 2.0, i as f64 * 2.0 + 1.0, t)).collect::<Vec<_>>()), real.join("|"));
        assert_eq!(texts(&[cap(0.0, 1.0, "No, no, no, no, he's there")]), "No, no, no, he's there");
        assert_eq!(texts(&[cap(0.0, 1.0, "لا لا لا لا لا")]), "لا لا لا");
        let l = made(&[cap(0.0, 1.0, "push left"), cap(1.2, 3.0, "Push left."), cap(4.0, 5.0, "he is one shot"), cap(6.0, 7.0, "push left")]);
        assert_eq!(l.len(), 3);
        near(l[0].end, 3.0);
        assert_eq!(made(&[from("Game", 0.0, 1.0, "gg"), from("Microphone", 1.0, 2.0, "gg")]).len(), 2);
    }

    #[test]
    fn long_lines_break_evenly_with_their_words() {
        let text = "this is a rather long spoken line that keeps on going";
        let l = made(&[cap(10.0, 16.0, text)]);
        assert_eq!(l.len(), 2);
        assert!(l.iter().all(|l| l.text.len() <= MAX_LINE) && format!("{} {}", l[0].text, l[1].text) == text);
        near(l[0].end, l[1].start);
        near(l[0].end, 10.0 + 6.0 * l[0].text.len() as f64 / (text.len() - 1) as f64);
        let words: Vec<Word> = text.split(' ').enumerate().map(|(i, t)| w(1.0 + i as f64 * 0.5, 1.4 + i as f64 * 0.5, t)).collect();
        let l = made(&[Caption { words, ..cap(1.0, 7.5, text) }]);
        let first = l[0].text.split(' ').count();
        near(l[1].start, 1.0 + first as f64 * 0.5);
        assert!(l.iter().all(|l| l.words.as_ref().unwrap().len() == l.text.split(' ').count() && l.words.as_ref().unwrap()[0] == 0.0));
        near(l[0].words.as_ref().unwrap()[1], 0.5);
        // Marks above letters take no room; a line never ends on "in" or "the".
        let marked = "السَّلَامُ عَلَيْكُمْ وَرَحْمَةُ اللَّهِ يَا شَبَابْ";
        assert_eq!(texts(&[cap(0.0, 2.0, marked)]), marked);
        let l = made(&[cap(0.0, 4.0, "انتبه وراك واحد جاي من الجهة الثانية يا شباب لا تخلونه يدخل في البيت")]);
        assert!(l.len() == 2 && l.iter().all(|l| letters(&l.text) <= MAX_LINE && !CLING.contains(&l.text.rsplit(' ').next().unwrap())), "{l:?}");
        // Chinese has no spaces to break at.
        let l = made(&[cap(0.0, 6.0, "他在左边的房子里面我们快点过去把他打掉然后再去拿空投，不要让别人先拿到")]);
        assert!(l.len() == 2 && l.iter().all(|l| letters(&l.text) <= MAX_LINE + 2) && !l[1].text.starts_with('，'), "{l:?}");
        assert!(lines(&[cap(0.0, 6.0, "一二三四")], &|t| t.chars().count() > 2).len() == 2);
        // A frame too narrow for any word still shows them all.
        assert_eq!(lines(&[cap(0.0, 6.0, "one two three")], &|_| true).len(), 3);
    }

    #[test]
    fn two_at_once_stand_on_two_rows() {
        let p = |l: &[(f64, f64)]| place(l).iter().map(|p| p.map(|p| (p.start, p.row))).collect::<Vec<_>>();
        assert_eq!(p(&[(1.0, 2.0), (2.0, 3.0), (5.0, 6.0)]), [Some((1.0, 0)), Some((2.0, 0)), Some((5.0, 0))]);
        assert_eq!(p(&[(1.0, 4.0), (2.0, 5.0), (4.5, 6.0)]), [Some((1.0, 0)), Some((2.0, 1)), Some((4.5, 0))]);
        assert_eq!(p(&[(2.0, 5.0), (1.0, 4.0)]), [Some((2.0, 1)), Some((1.0, 0))]);
        assert_eq!(p(&[(1.0, 4.0), (2.0, 6.0), (3.0, 4.3)])[2], None);
        let mut third = Caption { words: vec![w(3.0, 3.5, "one"), w(5.0, 5.5, "two")], ..from("Discord", 3.0, 7.0, "one two") };
        let l = made(&[from("Microphone", 1.0, 4.0, "a b"), from("Game", 2.0, 6.0, "c d"), third.clone()]);
        assert_eq!((l[2].start, l[2].end, l[2].row, l[2].words.clone()), (4.0, 7.0, 0, Some(vec![0.0, 1.0])));
        third.end = f64::NAN;
        assert!(made(&[third]).is_empty());
    }

    #[test]
    fn subtitle_files() {
        let cues = [(3661.5, 3662.0, "b <i> & c"), (1.0, 2.0004, "مرحبا\n\nGG."), (5.0, 5.0, "x")];
        assert_eq!(srt(cues), "1\r\n00:00:01,000 --> 00:00:02,000\r\n\u{200f}مرحبا GG.\u{200f}\r\n\r\n2\r\n01:01:01,500 --> 01:01:02,000\r\nb <i> & c\r\n\r\n");
        assert_eq!(vtt([cues[0]]), "WEBVTT\n\n01:01:01.500 --> 01:01:02.000\nb &lt;i&gt; &amp; c\n\n");
        assert_eq!(srt([]), "");
    }
}
