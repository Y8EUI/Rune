//! Auto captions: whose voices and which language, the download that is asked about first, the listening, and the lines it gives.
mod lines;
#[cfg(test)]
mod tests;

use super::state::EditorState;
use super::text_edit::measure;
use super::Job;
use rune_captions::{self as engine, Ask, Event, Part};
use rune_core::captions::{self as rules, CHARACTERS, Caption, Role, Source};
use rune_core::edit::*;
use rune_core::edit::{Id, Rect, Text as Line};
use rune_core::text::{LANGUAGES, language, t, tf};
use rune_uikit::*;
use rune_uikit::{Id as Name, Role as Kind, Text};
use rune_win::http::{self, Cancel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};

pub use lines::pane;

/// What the thread that downloads or listens tells.
enum Told { Fetched(f64), Ready, Failed(&'static str, String), Heard(Event) }
/// One file of the clip to listen to, where it starts on the source's time, and its tracks.
struct Piece { clip: PathBuf, from: f64, seconds: f64, sources: Vec<Source> }
struct Run {
    told: Receiver<Told>, tell: Sender<Told>,
    cancel: Cancel, job: Option<engine::Job>,
    fetching: bool, along: f64,
    /// What is still to be heard, the first one now; what was heard so far.
    pieces: Vec<Piece>, done: f64, total: f64,
    lines: Vec<Caption>, heard: Vec<String>,
    /// One voice alone, to join the captions there are.
    only: bool,
}
#[derive(Default)]
pub struct State {
    pub open: bool, asking: bool, removing: bool,
    /// Making them again was agreed.
    again: bool,
    language: Option<&'static str>,
    /// What this language still needs, and what of it is here already in part.
    missing: Option<(Vec<(Part, u64)>, u64)>, looking: Option<Job<(Vec<(Part, u64)>, u64)>>,
    choice: HashMap<String, bool>,
    run: Option<Run>,
    pub(super) list: lines::State,
}

/// Opens the dialog.
pub fn open(st: &mut EditorState) { st.captions.open = true; st.captions.again = false; st.captions.missing = None; st.captions.looking = None; }
pub fn busy(st: &EditorState) -> bool { st.captions.run.is_some() }
/// Ends a download or a listening; what was fetched stays for the next time.
pub fn cancel(st: &mut EditorState) { if let Some(r) = st.captions.run.take() { r.cancel.cancel(); if let Some(j) = &r.job { j.cancel(); } } st.captions.missing = None; }

fn is_caption(i: &Item) -> bool { i.text().is_some_and(|x| x.group.is_some()) }
fn made(p: &Project) -> bool { p.items.iter().chain(&p.off_captions).any(|i| is_caption(i)) }
fn margin(p: &Project) -> f64 { if p.frame.as_ref().is_some_and(|f| f.aspect < 1.) { rules::TALL_BOTTOM } else { rules::BOTTOM } }
fn key_of(i: &Item) -> Option<&str> { i.text().and_then(|x| x.source.as_deref()) }

/// The voices of all the clip's files, each once.
fn voices(p: &Project) -> Vec<Source> {
    let mut all: Vec<Source> = vec![];
    for s in p.sources.iter().filter(|s| !s.tracks.is_empty()) {
        for v in rules::sources(&s.tracks) { if !all.iter().any(|a| a.key() == v.key()) { all.push(v); } }
    }
    all
}
fn voice_name(s: &Source) -> (String, &'static str) {
    match s.role {
        Role::Game | Role::System => (t("audio.game"), "game-controller"), Role::Discord => ("Discord".into(), "chats-circle"), Role::Microphone => (t("audio.mic"), "microphone"),
        Role::Other => (t("audio.otherSounds"), "speaker-high"), Role::Shared => (t("audio.shared"), "speaker-high"), Role::Mix => (t("editor.allSound"), "speaker-high"), Role::App => (s.label.clone(), "app-window"),
    }
}
/// A voice by the key its lines keep.
pub(super) fn name_of(p: &Project, key: &str) -> (String, &'static str) {
    if key == CHARACTERS { return (t("editor.captions.source.characters"), "game-controller"); }
    voices(p).iter().find(|v| v.key() == key).map_or_else(|| (key.trim_start_matches("App:").to_string(), "waveform"), voice_name)
}

// ---------------------------------------------------------------- a run

fn spoken(st: &mut EditorState) -> &'static str { let demo = st.demo; *st.captions.language.get_or_insert_with(|| if demo { rules::AUTO } else { engine::language() }) }

/// Downloads what is missing (only after the button that names its size), then listens. `only`: this voice alone.
fn begin(st: &mut EditorState, only: Option<&str>) {
    if st.captions.run.is_some() || st.demo { return; }
    let p = st.p();
    let language_ = spoken(st);
    let mut from = 0.;
    let (mut pieces, mut heard) = (vec![], vec![]);
    for s in &p.sources {
        let sources: Vec<Source> = if s.tracks.is_empty() { vec![] } else {
            rules::sources(&s.tracks).into_iter().filter(|v| only.map_or_else(|| *st.captions.choice.get(&v.key()).unwrap_or(&v.on), |o| v.key() == o)).collect()
        };
        for v in &sources { if !heard.contains(&v.key()) { heard.push(v.key()); if v.role == Role::Game { heard.push(CHARACTERS.into()); } } }
        if !sources.is_empty() { pieces.push(Piece { clip: resolve(&s.file), from, seconds: s.seconds, sources }); }
        from += s.seconds;
    }
    if pieces.is_empty() { return st.say(Toast::new(t("editor.captions.none"))); }
    let (tell, told) = channel();
    let cancel = Cancel::default();
    let total = pieces.iter().map(|x| x.seconds).sum::<f64>().max(0.1);
    let run = Run { told, tell: tell.clone(), cancel: cancel.clone(), job: None, fetching: true, along: 0., pieces, done: 0., total, lines: vec![], heard, only: only.is_some() };
    let w = st.waker.clone();
    let ui_language = language();
    let started = std::thread::Builder::new().name("captions files".into()).spawn(move || {
        let parts = engine::missing(language_, ui_language);
        let r = if parts.is_empty() { Ok(()) } else { let (tell, w) = (tell.clone(), w.clone()); engine::download(&parts, &cancel, move |k| { let _ = tell.send(Told::Fetched(k)); w.wake(); }) };
        let _ = tell.send(match r {
            Ok(()) => Told::Ready,
            Err(http::Error::Cancelled) => return,
            Err(e) => Told::Failed(engine::DOWNLOAD, e.to_string()),
        });
        w.wake();
    });
    if started.is_err() { return st.say(Toast::bad(t("editor.captions.failed"))); }
    st.pause();
    st.captions.run = Some(run);
}
/// The next file's turn.
fn listen(st: &mut EditorState) {
    let (language_, w) = (spoken(st), st.waker.clone());
    let Some(run) = &mut st.captions.run else { return };
    let Some(x) = run.pieces.first() else { return };
    let ask = Ask { clip: x.clip.clone(), sources: x.sources.clone(), language: language_.into(), ui: language().into() };
    let tell = run.tell.clone();
    run.job = Some(engine::Job::start(&ask, move |e| { let _ = tell.send(Told::Heard(e)); w.wake(); }));
}
fn follow(st: &mut EditorState) {
    while let Some(told) = st.captions.run.as_ref().and_then(|r| r.told.try_recv().ok()) {
        let Some(run) = &mut st.captions.run else { return };
        match told {
            Told::Fetched(k) => run.along = k,
            Told::Ready => { (run.fetching, run.along) = (false, 0.); st.captions.missing = None; listen(st); }
            Told::Failed(key, why) => { rune_core::warn!("captions: {why}"); st.captions.run = None; st.captions.missing = None; st.say(Toast::bad(t(key))); }
            Told::Heard(Event::Progress(k)) => { let long = run.pieces.first().map_or(0., |x| x.seconds); run.along = ((run.done + k * long) / run.total).min(1.); }
            Told::Heard(Event::Lines(new)) => {
                let from = run.pieces.first().map_or(0., |x| x.from);
                run.lines.extend(new.into_iter().map(|mut c| { c.start += from; c.end += from; for w in &mut c.words { w.start += from; w.end += from; } c }));
            }
            Told::Heard(Event::Done) => {
                let x = run.pieces.remove(0);
                run.done += x.seconds;
                run.job = None;
                if !run.pieces.is_empty() { listen(st); } else if let Some(run) = st.captions.run.take() { finish(st, run); }
            }
            Told::Heard(Event::Failed(f)) => {
                // The lines that came until then are good.
                if let Some(run) = st.captions.run.take().filter(|r| !r.lines.is_empty()) { finish(st, run); }
                st.captions.missing = None;
                st.say(Toast::bad(t(f.key)));
            }
        }
    }
}

/// The lines take the place of the captions there were (one voice alone: they join them), and are chosen, so that one change
/// restyles them all. Texts typed by hand stay.
fn finish(st: &mut EditorState, mut run: Run) {
    run.lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    let p = st.p();
    // The look of the captions there are, else of the last text.
    let like = p.items.iter().chain(&p.off_captions).find(|i| is_caption(i)).and_then(|i| i.text().cloned());
    let b = st.memory.brush.clone();
    let mut look = like.clone().unwrap_or_else(|| Line { color: b.text_color, size: 0.055, style: if b.text_style == TextStyle::Plain { TextStyle::Outline } else { b.text_style }, font: if b.text_font.is_empty() { default_font(language()).into() } else { b.text_font }, ..Line::default() });
    let group = like.as_ref().and_then(|x| x.group).unwrap_or_else(new_id);
    (look.group, look.words, look.source) = (Some(group), None, None);
    let shown = |st: &EditorState| st.captions.choice.get(CHARACTERS).copied().unwrap_or(false);
    let apart = !shown(st);

    // Every voice's lines are cut alike; the game's own characters stay aside until they are asked for.
    let (aside, said): (Vec<Caption>, Vec<Caption>) = run.lines.into_iter().partition(|c| apart && c.source.as_deref() == Some(CHARACTERS));
    let (said, aside) = {
        let me = std::cell::RefCell::new(&mut *st);
        // Too wide: it was broken into two lines to fit, so it is taller than its first word.
        let tall = |s: &str| measure(&mut me.borrow_mut(), &Line { text: s.into(), ..look.clone() }).map_or(0., |m| m.1);
        let wide = |s: &str| s.contains(' ') && tall(s) > tall(s.split(' ').next().unwrap_or(s)) * 1.45;
        (rules::lines(&said, &wide), rules::lines(&aside, &wide))
    };
    let item = |st: &mut EditorState, l: rules::Line| {
        let mut x = Line { text: l.text, words: l.words, source: l.source, ..look.clone() };
        let (w, h) = measure(st, &x).unwrap_or((0.6, 0.08));
        x.rect = Rect::new((1. - w) / 2., lim(1. - margin(&p) - h, 0., 1.), w, h);
        Item::new(l.start, l.end, What::Text(x))
    };
    let said: Vec<Item> = said.into_iter().map(|l| item(st, l)).collect();
    let aside: Vec<Arc<Item>> = aside.into_iter().map(|l| Arc::new(item(st, l))).collect();
    let ids: Vec<Id> = said.iter().map(|i| i.id).collect();
    if said.is_empty() { st.say(Toast::new(t("editor.captions.none"))); }
    if said.is_empty() && aside.is_empty() && !run.only { return; }
    let first = said.first().map(|i| i.start);
    let mut next = (*p).clone();
    if run.only {
        next.heard_sources.extend(run.heard.into_iter().filter(|h| !p.heard_sources.contains(h)));
        next.off_captions.extend(aside);
    } else {
        let old: Vec<Id> = p.items.iter().filter(|i| is_caption(i)).map(|i| i.id).collect();
        next = next.without(&old);
        (next.heard_sources, next.off_captions) = (run.heard, aside);
    }
    let next = stacked(next, said);
    st.edit(|_| next);
    st.captions.open = false;
    if ids.is_empty() { return; }
    st.say(Toast::good(tf("editor.captions.added", &[&ids.len().to_string()])));
    if !run.only { st.choose_items(ids); }
    if let Some(s) = first { let to = st.p().to_output(s); st.seek(to); }
}
/// The captions on their rows again, `more` among them: two said at once show over each other, each row on a track of its own.
fn stacked(mut p: Project, more: Vec<Item>) -> Project {
    let mut all: Vec<Item> = p.items.iter().filter(|i| is_caption(i)).map(|i| (**i).clone()).chain(more).collect();
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    let margin = margin(&p);
    // What was moved by hand, away from the rows, stays where it is.
    let on_row = |i: &Item| i.bounds().is_some_and(|b| { let from = 1. - margin - b.bottom(); from.abs() < 0.004 || (from - b.h - rules::ROW_GAP).abs() < 0.012 });
    let places = rules::place(&all.iter().map(|i| (i.start, i.end)).collect::<Vec<_>>());
    let mut rows = [0; 2];
    let old: Vec<Id> = all.iter().map(|i| i.id).collect();
    let tracks = p.tracks.clone();
    p = p.without(&old);
    // Their tracks stay, with their names and locks, when lines go on them again.
    for (n, k) in tracks.iter().enumerate() { if k.family == Family::Captions && p.track(k.id).is_none() { p.tracks.insert(n.min(p.tracks.len()), k.clone()); } }
    for (mut i, place) in all.into_iter().zip(places) {
        let row = place.map_or(0, |x| x.row as usize);
        if let Some(x) = place && x.start > i.start { i = i.starting_at(x.start); }
        if on_row(&i) && let What::Text(x) = &mut i.what { x.rect.y = lim(1. - margin - x.rect.h - row as f64 * (x.rect.h + rules::ROW_GAP), 0., 1.); }
        if rows[row] != 0 || i.track == 0 { i.track = rows[row]; }
        let id = i.id;
        p = p.with(i);
        if rows[row] == 0 { rows[row] = p.item(id).map_or(0, |i| i.track); }
    }
    let empty: Vec<Id> = p.tracks.iter().filter(|t| !p.items.iter().any(|i| i.track == t.id)).map(|t| t.id).collect();
    p.tracks.retain(|t| !empty.contains(&t.id));
    p
}
/// Before the first run: whether it will be heard. After: whether its lines show; a voice not heard yet is off.
fn voice_on(st: &EditorState, key: &str, unasked: bool) -> bool {
    let p = st.p();
    if p.heard_sources.is_empty() { st.captions.choice.get(key).copied().unwrap_or(unasked) } else { p.heard_sources.iter().any(|h| h == key) && !p.off_captions.iter().any(|i| key_of(i) == Some(key)) }
}
/// Its lines go off the video, and come back as they were but looking like the captions shown now; one not heard yet is listened to alone.
fn turn(st: &mut EditorState, key: &str, unasked: bool) {
    let (p, on) = (st.p(), voice_on(st, key, unasked));
    if p.heard_sources.is_empty() { st.captions.choice.insert(key.into(), !on); return; }
    if !p.heard_sources.iter().any(|h| h == key) { return begin(st, Some(key)); }
    let mut next = (*p).clone();
    if on {
        let off: Vec<Arc<Item>> = p.items.iter().filter(|i| is_caption(i) && key_of(i) == Some(key)).cloned().collect();
        next = next.without(&off.iter().map(|i| i.id).collect::<Vec<_>>());
        next.off_captions.extend(off);
        next = stacked(next, vec![]);
    } else {
        let like = p.items.iter().find(|i| is_caption(i)).and_then(|i| i.text().cloned());
        let back: Vec<Arc<Item>> = p.off_captions.iter().filter(|i| key_of(i) == Some(key)).cloned().collect();
        next.off_captions.retain(|i| key_of(i) != Some(key));
        let mut lines = vec![];
        for i in back {
            let mut i = (*i).clone();
            if let (Some(l), What::Text(x)) = (&like, &mut i.what) {
                let old = x.clone();
                (x.color, x.size, x.style, x.second, x.align, x.font, x.group, x.come, x.go) = (l.color.clone(), l.size, l.style, l.second.clone(), l.align, l.font.clone(), l.group, l.come, l.go);
                super::text_edit::refit(st, x, &old);
            }
            lines.push(i);
        }
        next = stacked(next, lines);
    }
    st.edit(|_| next);
}

// ---------------------------------------------------------------- the dialog

/// The dialog, the strip that tells how far it is while the dialog is away, and the questions. Once a frame.
pub fn show(ui: &mut Ui, st: &mut EditorState) {
    follow(st);
    if busy(st) && !st.captions.open { strip(ui, st); }
    let mut open = st.captions.open;
    ui.modal(&mut open, ModalOptions { width: 420.0, ..Default::default() }, |ui| ui.col(lay().gap(12.0), |ui| {
        let accent = ui.theme.accent_text;
        ui.row(lay().gap(9.0), |ui| { ui.icon("closed-captioning", 20.0, accent); ui.text_in(Text::new(t("editor.captions")).size(16.0).semi(), lay().grow()); });
        ui.col(lay().gap(2.0), |ui| { ui.text(Text::new(t("editor.intro.what")).wrap()); ui.text(Text::new(t("editor.intro.where")).wrap()); });
        panel(ui, st);
    }));
    st.captions.open &= open;
    let mut ask = st.captions.asking;
    if ui.ask(&mut ask, Question { title: &t("editor.recaption.title"), text: &t("editor.recaption.body"), yes: &t("editor.recaption.yes"), no: &t("editor.recaption.no"), danger: false }) { st.captions.again = true; st.captions.open = true; if st.captions.missing.as_ref().is_some_and(|m| m.0.is_empty()) { begin(st, None); st.captions.again = false; } }
    st.captions.asking = ask;
    let mut remove = st.captions.removing;
    if ui.ask(&mut remove, Question { title: &t("editor.captions.remove.title"), text: &t("editor.captions.remove.body"), yes: &t("general.captionsRemove"), no: &t("editor.cancel"), danger: true }) {
        st.captions.missing = None;
        st.captions.looking = Some(Job::run(&st.waker, || { for p in PARTS { let _ = p.remove(); } look(engine::language()) }));
    }
    st.captions.removing = remove;
}
const PARTS: [Part; 3] = [Part::Engine, Part::Whisper, Part::Arabic];
/// What is missing for a language, with what lies here of each, and all that lies here.
fn look(spoken: &str) -> (Vec<(Part, u64)>, u64) { (engine::missing(spoken, language()).into_iter().map(|p| (p, p.on_disk())).collect(), PARTS.iter().map(|p| p.on_disk()).sum()) }
fn size(bytes: u64) -> String { if bytes >= 1 << 30 { format!("{:.1} {}", bytes as f64 / (1u64 << 30) as f64, t("unit.gb")) } else { format!("{} {}", (bytes >> 20).max(1), t("unit.mb")) } }

/// The voices, the language, the download and the button that starts: in the dialog and in Simple's sheet.
pub fn panel(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let voices = voices(&p);
    if voices.is_empty() { return ui.notice(ToastKind::Info, &t("editor.sound.none")); }
    if st.captions.missing.is_none() && st.captions.looking.is_none() {
        let spoken = spoken(st);
        if st.demo { st.captions.missing = Some((vec![(Part::Engine, 0), (Part::Whisper, 210 << 20)], 210 << 20)); } else { st.captions.looking = Some(Job::run(&st.waker, move || { engine::clean_up(); look(spoken) })); }
    }
    if let Some(j) = &mut st.captions.looking { match j.take() { Some(m) => { st.captions.missing = Some(m); st.captions.looking = None; } None if j.over() => { st.captions.missing = Some((vec![], 0)); st.captions.looking = None; } None => {} } }
    ui.col(lay().gap(12.0), |ui| {
        if busy(st) { return progress(ui, st); }
        let wide = st.captions.open;
        let mut language = |ui: &mut Ui| {
            let mut now = spoken(st);
            let mut all = vec![(rules::AUTO, t("editor.captions.languageAuto"))];
            all.extend(LANGUAGES.iter().map(|l| (rules::language(l.code.split('-').next().unwrap_or("")), l.name.to_string())));
            if { let d = Dropdown::new(&mut now, &all); if wide { d.width(214.0) } else { d } }.show(ui).changed {
                st.captions.language = Some(now);
                (st.captions.missing, st.captions.looking) = (None, None);
                if !st.demo { engine::remember_language(now); }
            }
        };
        let name = Text::new(t("editor.captions.language")).size(12.5).muted();
        // The editor's side pane is too narrow for both in one line.
        if wide { ui.row(lay().gap(10.0), |ui| { ui.text_in(name, lay().grow()); language(ui); }); } else { ui.col(lay().gap(6.0), |ui| { ui.text(name); language(ui); }); }
        ui.col(lay().gap(7.0), |ui| { ui.text(Text::new(t("editor.captions.sourcesTip")).size(12.5).muted().wrap()); chips(ui, st, &voices); });
        let (missing, here) = st.captions.missing.clone().unwrap_or_default();
        let known = st.captions.missing.is_some();
        let start = !made(&p) || st.captions.again;
        if start && !missing.is_empty() { wanted(ui, &missing); }
        else if here > 0 && known {
            let gone = ui.row(lay().gap(8.0), |ui| { ui.text_in(Text::new(tf("general.captionsSize", &[&(here >> 20).to_string()])).size(12.0).muted(), lay().grow()); ui.link(&t("general.captionsRemove")).clicked });
            if gone { st.captions.removing = true; }
        }
        ui.row(lay().gap(10.0).justify(Justify::End), |ui| if start {
            if st.captions.open && ui.ghost(&t("editor.captions.notNow")).clicked { st.captions.open = false; }
            let words = t(if missing.is_empty() { "editor.captions.start" } else { "editor.captions.download" });
            let any = voices.iter().any(|v| st.captions.choice.get(&v.key()).copied().unwrap_or(v.on));
            if Button::new(&words).primary().busy(!known).enabled(any && known).show(ui).clicked { st.captions.again = false; begin(st, None); }
        } else {
            if ui.button(&t("editor.recaption.yes")).clicked { st.captions.asking = true; }
            if st.captions.open && ui.primary(&t("editor.done")).clicked { st.captions.open = false; }
        });
    });
}
/// What is downloaded once, each with its size; what lies here from a stopped one is not fetched again.
fn wanted(ui: &mut Ui, missing: &[(Part, u64)]) {
    let (all, here): (u64, u64) = missing.iter().fold((0, 0), |s, (p, h)| (s.0 + p.bytes(), s.1 + (*h).min(p.bytes())));
    let (bg, quiet) = (ui.theme.box_fill, ui.theme.text2);
    ui.col(lay().bg(bg).radius(14.0).pad_xy(14.0, 11.0).gap(6.0), |ui| {
        ui.row(lay().gap(8.0), |ui| { ui.icon("download-simple", 16.0, quiet); ui.text_in(Text::new(t("editor.captions.once")).size(12.5).semi(), lay().grow()); ui.text(Text::new(size(all - here)).size(12.5).semi().ltr()); });
        for (part, _) in missing {
            let name = t(match part { Part::Engine => "editor.captions.part.engine", Part::Whisper => "editor.captions.part.speech", Part::Arabic => "editor.captions.part.arabic" });
            ui.key(name.clone(), |ui| ui.row(lay().gap(8.0).pads(24.0, 0.0, 0.0, 0.0), |ui| { ui.text_in(Text::new(name).size(12.0).muted(), lay().grow()); ui.text(Text::new(size(part.bytes())).size(12.0).muted().ltr()); }));
        }
        if here > 0 { ui.progress(here as f32 / all.max(1) as f32); ui.text(Text::new(tf("editor.captions.resumes", &[&size(here)])).size(11.5).muted().wrap()); }
    });
}
fn chips(ui: &mut Ui, st: &mut EditorState, voices: &[Source]) {
    let p = st.p();
    let count = |key: &str| p.items.iter().chain(&p.off_captions).filter(|i| is_caption(i) && key_of(i) == Some(key)).count();
    let heard = |key: &str| p.heard_sources.iter().any(|h| h == key);
    let missing = st.captions.missing.as_ref().is_none_or(|m| !m.0.is_empty());
    let mut all: Vec<(String, String, &'static str, bool)> = voices.iter().map(|v| { let (n, i) = voice_name(v); (v.key(), n, i, v.on) }).collect();
    // The game's own characters: once some of its lines were taken for theirs.
    if heard(CHARACTERS) && count(CHARACTERS) > 0 { let (n, i) = name_of(&p, CHARACTERS); all.push((CHARACTERS.into(), n, i, false)); }
    let mut pressed = None;
    ui.wrap(lay().gap(7.0), |ui| for (key, name, icon, unasked) in &all {
        let on = voice_on(st, key, *unasked);
        let words = if p.heard_sources.is_empty() { name.clone() } else if heard(key) { tf("editor.captions.sourceCount", &[name, &count(key).to_string()]) } else { tf("editor.captions.notHeard", &[name]) };
        // A voice not heard yet cannot be listened to while something has to be downloaded: only the button that names the size starts that.
        let can = p.heard_sources.is_empty() || heard(key) || !missing;
        let r = ui.key(key, |ui| ui.enabled(can, |ui| voice_chip(ui, icon, &words, on)));
        if r.clicked { pressed = Some((key.clone(), *unasked)); }
    });
    if let Some((k, u)) = pressed { turn(st, &k, u); }
}
fn voice_chip(ui: &mut Ui, icon: &str, words: &str, on: bool) -> Response {
    let (soft, fill, accent, quiet, over) = (ui.theme.accent_soft, ui.theme.box_fill, ui.theme.accent_text, ui.theme.text2, ui.theme.ghost_hover);
    let r = ui.sensed_row(lay().h(32.0).fit_w().pad_xy(12.0, 0.0).gap(7.0).radius(16.0).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        ui.under(|p| { let b = p.rect(); p.fill(b, 16.0, if on { soft } else { fill }); p.fill(b, 16.0, over.fade(over.a() as f32 / 255.0 * h * 0.6)); if on { p.stroke(b, 16.0, 1.0, accent.fade(0.45)); } });
        ui.icon(icon, 15.0, if on { accent } else { quiet });
        ui.text(Text::new(words).size(12.5).medium().color(if on { accent } else { quiet }));
    });
    ui.name(r.id, words, Kind::Toggle);
    r
}
fn words_of(run: &Run) -> String { tf(if run.fetching { "editor.captions.downloading" } else { "editor.captions.listening" }, &[&((run.along * 100.) as i32).to_string()]) }
fn progress(ui: &mut Ui, st: &mut EditorState) {
    let Some(run) = &st.captions.run else { return };
    let (words, along, found) = (words_of(run), run.along as f32, run.lines.len());
    let last = run.lines.iter().max_by(|a, b| a.end.total_cmp(&b.end)).map(|c| c.text.clone());
    ui.text(Text::new(words).medium());
    ui.progress(along);
    if let Some(l) = last { let bg = ui.theme.box_fill; ui.row(lay().bg(bg).radius(12.0).pad_xy(12.0, 9.0).gap(8.0), |ui| { ui.text_in(Text::new(l).size(12.5).lines(2), lay().grow()); ui.text(Text::new(found.to_string()).size(11.0).mono().muted()); }); }
    ui.row(lay().gap(10.0).justify(Justify::End), |ui| {
        if ui.ghost(&t("editor.cancel")).clicked { cancel(st); }
        if st.captions.open && ui.button(&t("editor.captions.hide")).clicked { st.captions.open = false; }
    });
}
/// How far it is, over the window's foot, while the editor goes on being used.
fn strip(ui: &mut Ui, st: &mut EditorState) {
    let Some(run) = &st.captions.run else { return };
    let (words, along) = (words_of(run), run.along as f32);
    let (bg, line) = (ui.theme.flyout, ui.theme.flyout_stroke);
    let mut stop = false;
    let r = ui.sensed_row(lay().h(46.0).w(360.0).float(Align::Center, Align::End).shift(0.0, -18.0).pads(8.0, 0.0, 6.0, 0.0).gap(12.0).radius(23.0).bg(bg).stroke(line, 1.0).shadow(20.0), Sense::CLICK, |ui, _| {
        ui.progress_ring(along, 30.0);
        ui.text_in(Text::new(words).size(12.5).medium(), lay().grow());
        stop = ui.icon_toggle("x", &t("editor.cancel"), 32.0, false).clicked;
    });
    if stop { cancel(st); } else if r.clicked { st.captions.open = true; }
}
