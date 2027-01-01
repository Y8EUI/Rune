//! What the open editor knows: the edit and its history, what is chosen, the playhead and the player, and the commands every
//! button, key and menu calls. The parts of the window (`viewer`, `timeline`, `library`, ...) only draw it and call it.
use super::pictures::{Pictures, Waves};
use super::{Out, captions, draw, export, inspector, library, text_edit, voice};
use crate::export::About;
use crate::files;
use crate::playback::Player;
use rune_core::edit::*;
use rune_core::settings::Settings;
use rune_core::text::t;
use rune_media::Gpu;
use rune_uikit::{Toast, Ui, Waker};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// How it is laid out: tiles and a sheet beside the picture, or a library, layers and properties. One edit under both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode { #[default] Simple, Advanced }

/// A tab of Advanced's library.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Tab { #[default] Media, Sound, Text, Captions, Effects, Transitions, Colour, #[serde(alias = "Stickers")] Draw }
impl Tab {
    pub fn all(picture: bool) -> &'static [Tab] {
        use Tab::*;
        if picture { &[Text, Colour, Draw] } else { &[Media, Sound, Text, Captions, Effects, Transitions, Colour, Draw] }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Tab::Media => "film-strip", Tab::Sound => "music-notes", Tab::Text => "text-t", Tab::Captions => "closed-captioning",
            Tab::Effects => "sparkle", Tab::Transitions => "intersect-three", Tab::Colour => "palette", Tab::Draw => "pen-nib",
        }
    }
    pub fn name(self) -> String {
        t(match self {
            Tab::Media => "editor.lib.media", Tab::Sound => "editor.tile.sound", Tab::Text => "editor.tile.text", Tab::Captions => "editor.tile.captions",
            Tab::Effects => "editor.lib.effects", Tab::Transitions => "editor.tile.transitions", Tab::Colour => "editor.tile.colors", Tab::Draw => "editor.tile.draw",
        })
    }
}

/// Simple's tiles; `Item` is the sheet of a drawing, a picture or several kinds chosen, which have no tile of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tile { Trim, Speed, Text, Captions, Zoom, Frame, Colours, Blur, Sound, Transitions, Crop, Draw, Shapes, Item }

/// What a press or a drag on the picture does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    /// Chooses and moves what is on the picture.
    #[default]
    Select,
    Draw, Shape(ShapeKind), Blur,
    /// The crop box of the picture; the area the chosen parts zoom into (both drawn by `viewer`).
    Crop, Zoom,
    /// The page of transitions is open: it sets the cut nearest the playhead.
    Transitions,
    /// The next press on the picture picks the colour that goes see-through.
    Chroma,
}

/// What the properties are about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page { Facts, Clip, Part, Track, Transition, Text, Line, Shape, Blur, Crop, Image, Effect, Video, Mixed }

/// What is chosen: items, or parts of the clip, or one of the clip's sound tracks (all of it, or the stretch around a moment).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chosen {
    pub items: Vec<Id>,
    pub parts: Vec<usize>,
    pub track: Option<(usize, Option<f64>)>,
    /// A marker, in source seconds.
    pub marker: Option<f64>,
    /// A cut between two parts (the first one's place).
    pub cut: Option<usize>,
    /// Where a Shift-click starts from.
    anchor: Option<Id>,
    part_anchor: Option<usize>,
}

/// What a new text or drawing starts with: the last used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brush {
    pub text_color: String, pub text_size: f64, pub text_style: TextStyle, pub text_font: String,
    pub pen_color: String, pub pen_width: f64, pub shape_color: String, pub shape_width: f64,
}
impl Default for Brush {
    fn default() -> Brush {
        Brush { text_color: "#FFFFFF".into(), text_size: 0.08, text_style: TextStyle::Plain, text_font: String::new(), pen_color: "#FFB45C".into(), pen_width: 0.008, shape_color: "#FFB45C".into(), shape_width: 0.008 }
    }
}

/// Kept from one clip to the next, in a small file of the editor's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Memory {
    pub mode: Mode,
    pub tab: Tab,
    /// The panes' sizes as last dragged; 0: what suits the window.
    pub library: f32, pub inspector: f32, pub timeline: f32,
    /// The library is open; the whole clip's properties are, while nothing is chosen.
    pub drawer: bool, pub about: bool,
    pub snap: bool,
    /// The preview's loudness, 0..1.
    pub volume: f32,
    pub brush: Brush,
    /// The folder files were last added from, by kind.
    pub folders: HashMap<String, PathBuf>,
    pub recent_colors: Vec<String>,
}
impl Default for Memory {
    fn default() -> Memory {
        Memory { mode: Mode::Simple, tab: Tab::Media, library: 0., inspector: 0., timeline: 0., drawer: false, about: false, snap: true, volume: 1., brush: Brush::default(), folders: HashMap::new(), recent_colors: vec![] }
    }
}
impl Memory {
    fn file() -> PathBuf { rune_core::paths::local().join("editor.json") }
    pub fn load() -> Memory {
        let mut m: Memory = std::fs::read(Self::file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let sane = |v: f32| if v.is_finite() { v.clamp(0., 2000.) } else { 0. };
        m.brush.text_style = m.brush.text_style.now();
        (m.library, m.inspector, m.timeline, m.volume) = (sane(m.library), sane(m.inspector), sane(m.timeline), sane(m.volume).min(1.));
        m
    }
    pub fn save(&self) {
        let file = Self::file();
        if let Some(d) = file.parent() { let _ = std::fs::create_dir_all(d); }
        let new = file.with_extension("new");
        if let Ok(b) = serde_json::to_vec_pretty(self) && std::fs::write(&new, b).is_ok() { let _ = std::fs::rename(&new, &file); }
    }
}

/// Work on another thread whose answer the window picks up in a later frame.
pub struct Job<T> { got: std::sync::mpsc::Receiver<T>, over: bool }
impl<T: Send + 'static> Job<T> {
    pub fn run(waker: &Waker, work: impl FnOnce() -> T + Send + 'static) -> Job<T> {
        let (tell, got) = std::sync::mpsc::channel();
        let w = waker.clone();
        let _ = std::thread::Builder::new().name("editor work".into()).spawn(move || {
            rune_win::com(true);
            let media = rune_media::startup().is_ok();
            let _ = tell.send(work());
            if media { rune_media::shutdown(); }
            w.wake();
        });
        Job { got, over: false }
    }
    /// Its answer, once, when it is there.
    pub fn take(&mut self) -> Option<T> {
        match self.got.try_recv() {
            Ok(v) => { self.over = true; Some(v) }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.over = true; None }
            Err(_) => None,
        }
    }
    /// It ended (its answer was taken, or it broke off).
    pub fn over(&self) -> bool { self.over }
}

/// The picture on the screen, as the overlays on it see it. Points are in the viewer's box (what `Painter` and `Response::local`
/// give in a canvas that is `lay().over()` there).
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Where the edit's frame lies.
    pub picture: rune_uikit::Rect,
    /// The viewer's whole box.
    pub area: rune_uikit::Vec2,
    /// The edit's size in its own pixels (what `Item::unposed` and `Matrix::pose` want).
    pub frame: (f64, f64),
    /// The source moment under the playhead.
    pub source: f64,
}
impl View {
    /// A place in the viewer as a point of the frame (0..1; outside it past them).
    pub fn point(&self, at: rune_uikit::Vec2) -> Point { Point { x: ((at.x - self.picture.x) / self.picture.w.max(1.)) as f64, y: ((at.y - self.picture.y) / self.picture.h.max(1.)) as f64 } }
    pub fn place(&self, p: Point) -> rune_uikit::Vec2 { rune_uikit::vec2(self.picture.x + p.x as f32 * self.picture.w, self.picture.y + p.y as f32 * self.picture.h) }
    pub fn rect(&self, r: Rect) -> rune_uikit::Rect { rune_uikit::rect(self.picture.x + r.x as f32 * self.picture.w, self.picture.y + r.y as f32 * self.picture.h, r.w as f32 * self.picture.w, r.h as f32 * self.picture.h) }
    /// An item's box as it stands under its pose: its four corners from the top left, clockwise.
    pub fn corners(&self, item: &Item) -> Option<[rune_uikit::Vec2; 4]> {
        let b = item.bounds()?;
        let m = Matrix::pose(&item.pose_at(self.source), b.middle(), self.frame.0, self.frame.1);
        Some([(b.x, b.y), (b.right(), b.y), (b.right(), b.bottom()), (b.x, b.bottom())].map(|(x, y)| {
            let p = m.on(Point { x: x * self.frame.0, y: y * self.frame.1 });
            self.place(Point { x: p.x / self.frame.0, y: p.y / self.frame.1 })
        }))
    }
}

/// Where files that are added go.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Videos after the clip's last part; sounds and pictures at the playhead.
    End,
    /// Videos over the picture, at the playhead.
    Over,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pick { Any, Video, Sound, Image }

enum Loaded { Video(Source), Sound(String, f64), Image(String, u32, u32) }

pub struct EditorState {
    pub clip: PathBuf,
    pub about: About,
    pub history: History,
    /// The edit as it was opened (Reset goes back to it).
    pub opened: Arc<Project>,
    pub chosen: Chosen,
    /// Edit seconds.
    pub playhead: f64,
    pub playing: bool,
    pub tool: Tool,
    /// The text that is being typed in place, on the picture.
    pub typing: Option<Id>,
    /// Simple's open sheet.
    pub tile: Option<Tile>,
    pub memory: Memory,
    pub settings: Settings,
    pub waker: Waker,
    /// None in a picture of the window made without a graphics card.
    pub gpu: Option<Arc<Gpu>>,
    pub player: Option<Player>,
    /// Frames of files and finished stills of the edit, made on a thread of their own.
    pub pictures: Pictures,
    pub waves: Waves,
    pub drafts: Drafts,
    pub outs: Vec<Out>,
    /// A picture of the window with made-up media: nothing is written, read or played.
    pub demo: bool,
    /// The keyboard sheet, and the questions that are open.
    pub show_keys: bool, pub ask_leave: bool, pub ask_reset: bool, pub ask_draft: bool,
    pub full: bool,
    pub library: library::State, pub inspector: inspector::State, pub captions: captions::State, pub draw: draw::State, pub text_edit: text_edit::State,
    pub export: export::State, pub voice: voice::State,
    pub timeline: super::timeline::State, pub viewer: super::viewer::State,
    /// The small picture that lights the window, and what it is of.
    pub light: Option<(u64, rune_uikit::Image)>,
    pub(super) draft: Option<Project>,
    clipboard: Vec<Arc<Item>>,
    looked_up: RefCell<(u64, Vec<Id>, Vec<Arc<Item>>)>,
    /// The version whose choice was looked through, and the one that is in a saved file (with its draft's file).
    tidied: u64, exported: Option<(u64, PathBuf)>, /** The draft of a clip that was replaced since. */ over: Option<PathBuf>,
    adding: Vec<(Job<Vec<Result<Loaded, String>>>, Place, f64)>,
    picking: Option<(Job<Vec<PathBuf>>, Pick, Place)>,
    toasts: Vec<Toast>,
    /// The version the player has, the one the draft waits for, and when it is written.
    sent: u64, sent_tool: bool, waiting: u64, due: f64,
    saving: Option<Job<bool>>,
    kept: Memory,
}

impl EditorState {
    pub fn new(clip: &Path, project: Project, about: About, settings: Settings, waker: Waker, gpu: Option<Arc<Gpu>>) -> EditorState {
        let wake: Arc<dyn Fn() + Send + Sync> = { let w = waker.clone(); Arc::new(move || w.wake()) };
        let memory = Memory::load();
        let history = History::new(project);
        let player = gpu.as_ref().and_then(|g| Player::new(g, history.now().clone(), (1280, 720), wake.clone()).inspect_err(|e| rune_core::warn!("the editor's player: {e}")).ok());
        if let Some(p) = &player { p.set_volume(memory.volume); }
        EditorState {
            clip: clip.into(), about, opened: history.now().clone(), history, chosen: Chosen::default(), playhead: 0., playing: false, tool: Tool::Select, typing: None, tile: None,
            kept: memory.clone(), memory, settings, waker, pictures: Pictures::new(gpu.clone(), wake.clone()), gpu, player, waves: Waves::new(wake), drafts: Drafts::standard(), outs: vec![],
            demo: false, show_keys: false, ask_leave: false, ask_reset: false, ask_draft: false, full: false,
            library: Default::default(), inspector: Default::default(), captions: Default::default(), draw: Default::default(), text_edit: Default::default(), export: Default::default(), voice: Default::default(),
            timeline: Default::default(), viewer: Default::default(), light: None,
            draft: None, clipboard: vec![], looked_up: Default::default(), tidied: 0, exported: None, over: None, adding: vec![], picking: None, toasts: vec![], sent: 1, sent_tool: false, waiting: 1, due: 0., saving: None,
        }
    }

    // ------------------------------------------------------------ the edit

    /// The edit as it is now.
    pub fn p(&self) -> Arc<Project> { self.history.now().clone() }
    /// A finished change: one step to undo.
    pub fn edit(&mut self, f: impl FnOnce(&Project) -> Project) { let next = f(self.history.now()); self.history.push(next); }
    /// The same where it may not be possible; false: nothing changed.
    pub fn try_edit(&mut self, f: impl FnOnce(&Project) -> Option<Project>) -> bool {
        let Some(next) = f(self.history.now()) else { return false };
        let before = self.history.version;
        self.history.push(next);
        self.history.version != before
    }
    /// A change that goes on (a slider, a drag): the ones with the same `tag` are one step until [`EditorState::settle`].
    pub fn amend(&mut self, tag: &str, f: impl FnOnce(&Project) -> Project) { let next = f(self.history.now()); self.history.amend(tag, next); }
    /// The hand let go (`Response::settled`): the next change is a step of its own.
    pub fn settle(&mut self) { self.history.settle(); }
    pub fn undo(&mut self) { if self.history.undo() { self.stepped(); } }
    pub fn redo(&mut self) { if self.history.redo() { self.stepped(); } }
    fn stepped(&mut self) { super::text_edit::stop(self); self.tidy_choice(); self.playhead = lim(self.playhead, 0., self.p().output()); }

    /// The chosen items (or parts) changed, as part of one step per `tag`.
    pub fn change_items(&mut self, tag: &str, f: impl Fn(&mut Item)) {
        let ids = self.chosen.items.clone();
        let mine: HashSet<Id> = ids.into_iter().collect();
        self.amend(tag, |p| { let mut n = p.clone(); for i in n.items.iter_mut().filter(|i| mine.contains(&i.id) && !p.is_locked(i)) { f(Arc::make_mut(i)); } n });
    }
    pub fn change_parts(&mut self, tag: &str, f: impl Fn(&mut Part)) { let parts = self.chosen.parts.clone(); self.amend(tag, |p| p.with_parts(&parts, f)); }

    // ------------------------------------------------------------ what is chosen

    pub fn items(&self) -> Vec<Arc<Item>> {
        let (p, ids) = (self.history.now(), &self.chosen.items);
        if ids.len() < 9 { return ids.iter().filter_map(|id| p.item(*id).cloned()).collect(); }
        // Hundreds of captions chosen, asked for many times a frame: looked up once.
        let mut had = self.looked_up.borrow_mut();
        if had.0 != self.history.version || had.1 != *ids {
            let all: HashMap<Id, &Arc<Item>> = p.items.iter().map(|i| (i.id, i)).collect();
            *had = (self.history.version, ids.clone(), ids.iter().filter_map(|i| all.get(i).map(|i| (*i).clone())).collect());
        }
        had.2.clone()
    }
    /// The item, when one alone is chosen.
    pub fn one(&self) -> Option<Arc<Item>> { if let [id] = self.chosen.items[..] { self.history.now().item(id).cloned() } else { None } }
    /// The first chosen part.
    pub fn part(&self) -> Option<(usize, Part)> { self.chosen.parts.first().and_then(|i| self.history.now().parts.get(*i).map(|k| (*i, k.clone()))) }
    pub fn is_picture(&self) -> bool { self.history.now().is_picture() }
    pub fn clear_choice(&mut self) { self.chosen = Chosen::default(); self.leave_tool(); }
    fn leave_tool(&mut self) { if self.tool != Tool::Crop { self.tool = Tool::Select; } self.settle(); }
    /// `add`: with Ctrl, taken out again when it is chosen already.
    pub fn choose(&mut self, id: Id, add: bool) {
        let mut items = if add { std::mem::take(&mut self.chosen.items) } else { vec![] };
        if let Some(n) = items.iter().position(|i| *i == id) { items.remove(n); } else { items.push(id); }
        self.chosen = Chosen { items, anchor: Some(id), ..Chosen::default() };
        self.leave_tool();
        self.follow_choice();
    }
    pub fn choose_items(&mut self, items: Vec<Id>) { self.chosen = Chosen { anchor: items.last().copied(), items, ..Chosen::default() }; self.leave_tool(); self.follow_choice(); }
    /// Shift-click: every bar of the track from the one chosen last to this one.
    pub fn choose_range(&mut self, id: Id) {
        let p = self.p();
        let (Some(a), Some(b)) = (self.chosen.anchor.and_then(|a| p.item(a)), p.item(id)) else { return self.choose(id, false) };
        if a.track != b.track { return self.choose(id, false); }
        let (from, to) = (a.start.min(b.start) - 1e-9, a.start.max(b.start) + 1e-9);
        let mut all: Vec<_> = p.items.iter().filter(|i| i.track == b.track && i.start >= from && i.start <= to).collect();
        all.sort_by(|x, y| x.start.total_cmp(&y.start));
        self.chosen = Chosen { items: all.iter().map(|i| i.id).collect(), anchor: Some(a.id), ..Chosen::default() };
        self.leave_tool();
        self.follow_choice();
    }
    pub fn choose_part(&mut self, i: usize, add: bool) {
        let mut parts = if add { std::mem::take(&mut self.chosen.parts) } else { vec![] };
        if let Some(n) = parts.iter().position(|p| *p == i) { parts.remove(n); } else { parts.push(i); }
        self.chosen = Chosen { parts, part_anchor: Some(i), ..Chosen::default() };
        if self.tool != Tool::Zoom { self.leave_tool(); } // zoom works on parts: choosing another keeps it
        self.follow_choice();
    }
    pub fn choose_part_range(&mut self, i: usize) {
        let Some(a) = self.chosen.part_anchor else { return self.choose_part(i, false) };
        self.chosen = Chosen { parts: (a.min(i)..=a.max(i)).collect(), part_anchor: Some(a), ..Chosen::default() };
        self.follow_choice();
    }
    pub fn choose_all_parts(&mut self) { self.chosen = Chosen { parts: (0..self.p().parts.len()).collect(), ..Chosen::default() }; self.follow_choice(); }
    /// One of the clip's own sound tracks: all of it, or the stretch between its cuts around a source moment.
    pub fn choose_track(&mut self, track: usize, at: Option<f64>) {
        let at = at.filter(|_| self.history.now().track_splits.iter().any(|s| s.0 == track));
        self.chosen = Chosen { track: Some((track, at)), ..Chosen::default() };
        self.leave_tool();
        self.follow_choice();
    }
    pub fn choose_cut(&mut self, cut: usize) { self.chosen = Chosen { cut: Some(cut), ..Chosen::default() }; self.tool = Tool::Transitions; self.settle(); self.follow_choice(); }
    pub fn choose_all(&mut self) {
        let items: Vec<Id> = { let p = self.history.now(); p.items.iter().filter(|i| !p.is_locked(i)).map(|i| i.id).collect() };
        if items.is_empty() { self.choose_all_parts() } else { self.choose_items(items) }
    }
    fn tidy_choice(&mut self) {
        let p = self.history.now().clone();
        if self.tidied != self.history.version {
            self.tidied = self.history.version;
            let all: HashSet<Id> = p.items.iter().map(|i| i.id).collect();
            self.chosen.items.retain(|i| all.contains(i));
        }
        self.chosen.parts.retain(|i| *i < p.parts.len());
        if self.chosen.marker.is_some_and(|m| !p.markers.contains(&m)) { self.chosen.marker = None; }
        if self.chosen.cut.is_some_and(|c| c + 1 >= p.parts.len()) { self.chosen.cut = None; }
    }

    /// What the properties (Advanced's panel, Simple's sheet) are about now.
    pub fn page(&self) -> Page {
        match self.tool { Tool::Draw => return Page::Line, Tool::Shape(_) => return Page::Shape, Tool::Blur => return Page::Blur, Tool::Crop => return Page::Crop, Tool::Transitions => return Page::Transition, _ => {} }
        let items = self.items();
        let all = |f: fn(&What) -> bool| items.iter().all(|i| f(&i.what));
        if items.is_empty() {
            return if self.chosen.track.is_some() { Page::Track } else if self.chosen.cut.is_some() { Page::Transition } else if !self.chosen.parts.is_empty() { Page::Part }
                else if self.memory.mode == Mode::Advanced && !self.is_picture() { Page::Facts } else { Page::Clip };
        }
        if items.len() == 1 && items[0].is_sound() { return Page::Track; }
        if all(|w| matches!(w, What::Text(_))) { Page::Text } else if all(|w| matches!(w, What::Stroke(_))) { Page::Line } else if all(|w| matches!(w, What::Shape(_))) { Page::Shape }
        else if all(|w| matches!(w, What::Blur(_))) { Page::Blur } else if all(|w| matches!(w, What::Image(_))) { Page::Image } else if all(|w| matches!(w, What::Effect(_))) { Page::Effect }
        else if all(|w| matches!(w, What::Video(_))) { Page::Video } else { Page::Mixed }
    }
    /// Simple: the sheet that shows what was just chosen.
    fn follow_choice(&mut self) {
        if self.memory.mode != Mode::Simple { return; }
        self.tile = match self.page() {
            Page::Text => Some(if self.items().iter().all(|i| i.family() == Family::Captions) { Tile::Captions } else { Tile::Text }),
            Page::Blur => Some(Tile::Blur),
            Page::Track => Some(Tile::Sound),
            Page::Part => self.tile.filter(|t| matches!(t, Tile::Speed | Tile::Colours | Tile::Transitions | Tile::Zoom | Tile::Sound)),
            Page::Line if self.tile == Some(Tile::Draw) => Some(Tile::Draw),
            Page::Shape if self.tile == Some(Tile::Shapes) => Some(Tile::Shapes),
            Page::Line | Page::Shape | Page::Image | Page::Video | Page::Effect | Page::Mixed => Some(Tile::Item),
            _ => self.tile,
        };
    }
    /// A tool for the picture; the same again puts it down.
    pub fn use_tool(&mut self, tool: Tool) {
        if self.tool == tool && tool != Tool::Select { self.tool = Tool::Select; return self.settle(); }
        match tool {
            Tool::Zoom => { self.choose_playing(); self.chosen.items.clear(); }
            Tool::Select | Tool::Chroma => {}
            _ => self.chosen = Chosen::default(),
        }
        self.tool = tool;
        self.settle();
    }
    /// The part under the playhead, when none is chosen.
    pub fn choose_playing(&mut self) {
        self.tidy_choice();
        if self.chosen.parts.is_empty() && let Some(i) = self.p().part_playing(self.playhead) { self.chosen = Chosen { parts: vec![i], part_anchor: Some(i), ..Chosen::default() }; }
    }
    pub fn set_mode(&mut self, mode: Mode) {
        if self.memory.mode == mode { return; }
        self.memory.mode = mode;
        self.tile = None;
        self.tool = Tool::Select;
        self.follow_choice();
    }

    // ------------------------------------------------------------ time

    /// The source moment under the playhead.
    pub fn source(&self) -> f64 { let p = self.history.now(); p.to_source(lim(self.playhead, 0., p.output())).unwrap_or(0.) }
    /// Goes to an edit moment; call it for every move of a drag.
    pub fn seek(&mut self, to: f64) {
        let to = lim(to, 0., self.history.now().output());
        if self.voice.recording() { return; }
        self.playhead = to;
        self.send();
        if let Some(p) = &self.player { p.seek(to); }
    }
    pub fn toggle_play(&mut self) { if self.playing { self.pause() } else { self.play() } }
    pub fn play(&mut self) { if self.is_picture() { return; } super::text_edit::stop(self); self.send(); if let Some(p) = &self.player { p.play(); self.playing = p.playing(); } }
    pub fn pause(&mut self) { if let Some(p) = &self.player { p.pause(); self.playing = false; self.playhead = p.time(); } }
    pub fn step(&mut self, pictures: i32) { self.send(); if let Some(p) = &self.player { p.step(pictures); self.playing = false; self.playhead = p.time(); } }
    /// The player gets the newest edit.
    fn send(&mut self) {
        // Cropping and drawing a zoom's area need all of the picture.
        let whole = matches!(self.tool, Tool::Crop | Tool::Zoom);
        if (self.sent, self.sent_tool) != (self.history.version, whole) && let Some(p) = &self.player {
            let shown = self.shown();
            p.set_project(shown);
            (self.sent, self.sent_tool) = (self.history.version, whole);
        }
    }

    // ------------------------------------------------------------ commands

    /// While a stretch plays to show an effect the playhead is not where the user left it: what is added or cut then goes there.
    pub fn at_rest(&mut self) { if let Some((_, back)) = self.library.looks.once.take() { self.pause(); self.seek(back); } }
    /// Adds an item (its times are set already: `Project::new_item_time`) and chooses it.
    pub fn add(&mut self, item: Item) -> Id {
        let id = item.id;
        self.edit(|p| p.with(item));
        self.choose_items(vec![id]);
        id
    }
    /// The same at the playhead, `seconds` long.
    pub fn add_at_playhead(&mut self, seconds: f64, what: What) -> Id {
        self.at_rest();
        let sound = matches!(what, What::Sound(_));
        let (a, b) = if sound { (self.playhead, (self.playhead + seconds).min(self.p().output())) } else { self.p().new_item_time(self.playhead, seconds) };
        self.add(Item::new(a, b, what))
    }
    /// A picture, `wide` of the frame.
    pub fn add_image(&mut self, file: &str, w: u32, h: u32, wide: f64) -> Id { self.at_rest(); let i = self.p().new_image(file, w, h, wide, self.playhead); self.add(i) }
    /// Sounds one after another from the playhead on (what a project keeps for the file, its seconds).
    pub fn add_sounds(&mut self, files: &[(String, f64)]) {
        self.at_rest();
        let (next, ids) = self.p().with_sounds(files, self.playhead);
        if ids.is_empty() { return; }
        self.edit(|_| next);
        self.choose_items(ids);
    }
    /// Files from the PC, read in the background; what cannot be read is told.
    pub fn add_files(&mut self, paths: Vec<PathBuf>, place: Place) { self.at_rest(); self.add_files_at(paths, place, self.playhead) }
    pub fn add_files_at(&mut self, paths: Vec<PathBuf>, place: Place, at: f64) {
        if paths.is_empty() { return; }
        let (gpu, picture) = (self.gpu.clone(), self.is_picture());
        self.adding.push((Job::run(&self.waker, move || paths.iter().filter(|f| !picture || files::is_picture(f)).map(|f| load(gpu.as_ref(), f).ok_or_else(|| f.file_name().unwrap_or_default().to_string_lossy().into_owned())).collect()), place, at));
    }
    /// Files are being read.
    pub fn busy_adding(&self) -> bool { !self.adding.is_empty() }
    fn added(&mut self, all: Vec<Result<Loaded, String>>, place: Place, at: f64) {
        let (mut p, mut ids, mut at_sound) = ((*self.p()).clone(), vec![], at);
        let mut refused = vec![];
        for l in all {
            match l {
                Ok(Loaded::Video(s)) if place == Place::End => p = p.with_source(s),
                Ok(Loaded::Video(s)) => match p.new_video(&s, at) { Some(i) => { ids.push(i.id); p = p.with(i); } None => self.toasts.push(Toast::warning(t("editor.over.max"))) },
                Ok(Loaded::Sound(f, s)) => { let (next, more) = p.with_sounds(&[(f, s)], at_sound); p = next; ids.extend(more); at_sound += s; }
                Ok(Loaded::Image(f, w, h)) => { let i = p.new_image(&f, w, h, 0.3, at); ids.push(i.id); p = p.with(i); }
                Err(name) => refused.push(name),
            }
        }
        let before = self.history.version;
        self.history.push(p);
        if !ids.is_empty() { self.choose_items(ids); } else if self.history.version != before { let last = self.p().parts.len() - 1; self.choose_part(last, false); }
        if !refused.is_empty() { self.toasts.push(Toast::bad(format!("{} {}", t("editor.add.unreadable"), refused.join(", ")))); }
    }
    /// Asks Windows for files and adds them.
    pub fn pick(&mut self, kind: Pick, place: Place) {
        if self.picking.is_some() || self.demo { return; }
        let folder = self.memory.folders.get(&format!("{kind:?}")).cloned();
        self.picking = Some((Job::run(&self.waker, move || super::dialog::open_files(kind, folder.as_deref())), kind, place));
    }

    /// Cuts at the playhead: the chosen items there, else the chosen sound track, else the part playing.
    pub fn split(&mut self) {
        self.at_rest();
        let at = self.playhead;
        if let Some((track, _)) = self.chosen.track { let s = self.source(); if self.try_edit(|p| p.split_track(track, s)) { self.choose_track(track, Some(s)); } return; }
        let ids = self.chosen.items.clone();
        let cut = ids.iter().fold((*self.p()).clone(), |p, id| p.split_item(*id, at).unwrap_or(p));
        if cut != *self.p() { return self.edit(|_| cut); }
        if self.try_edit(|p| p.split_at(at)) { self.chosen.parts.clear(); }
    }
    /// Deletes what is chosen; `ripple`: added sounds after a deleted part close up with it.
    pub fn delete(&mut self, ripple: bool) {
        if let Some(m) = self.chosen.marker.take() { return self.edit(|p| { let mut p = p.clone(); p.markers.retain(|x| *x != m); p }); }
        if let Some((track, at)) = self.chosen.track {
            return self.edit(|p| match at {
                Some(at) => p.with_piece_level(track, at, if p.piece_level(track, at) > 0. { 0. } else { 1. }),
                None => { let mut p = p.clone(); if let Some(m) = p.sound.levels.muted.get_mut(track) { *m = !*m; } p }
            });
        }
        if let Some(cut) = self.chosen.cut { return self.edit(|p| p.with_transition(Some(cut), Transition::None)); }
        if !self.chosen.items.is_empty() {
            let ids: Vec<Id> = self.items().iter().filter(|i| !self.p().is_locked(i)).map(|i| i.id).collect();
            self.edit(|p| p.without(&ids));
        } else if !self.chosen.parts.is_empty() {
            let (parts, first) = (self.chosen.parts.clone(), self.chosen.parts.iter().copied().min().unwrap_or(0));
            let at = self.p().part_at_output(first);
            if !self.try_edit(|p| p.without_parts(&parts, ripple)) { return self.toasts.push(Toast::new(t("editor.keepOnePart"))); }
            self.seek(at);
        }
        self.clear_choice();
    }
    pub fn can_delete(&self) -> bool {
        let c = &self.chosen;
        c.marker.is_some() || c.track.is_some() || !c.items.is_empty() || (!c.parts.is_empty() && c.parts.len() < self.history.now().parts.len()) || c.cut.is_some_and(|c| self.history.now().crossing(c) > 0.)
    }
    /// The chosen items (else the part playing) start or end at the playhead (Q, W).
    pub fn trim(&mut self, start: bool) {
        self.at_rest();
        let at = self.playhead;
        if !self.chosen.items.is_empty() {
            let ids = self.chosen.items.clone();
            return self.edit(|p| ids.iter().fold(p.clone(), |p, id| {
                let inside = p.item(*id).and_then(|i| p.bar(i)).is_some_and(|(a, b)| if start { at < b - MIN_ITEM_SECONDS } else { at > a + MIN_ITEM_SECONDS });
                if inside { p.with_bar_edges(&[*id], start, at) } else { p }
            }));
        }
        let begins = self.p().playing(at).map(|p| p.1);
        if self.try_edit(|p| p.trim_at(at, start)) { self.chosen.parts.clear(); if start && let Some(b) = begins { self.seek(b); } }
    }
    pub fn copy(&mut self) { let i = self.items(); if !i.is_empty() { self.clipboard = i; } }
    pub fn can_paste(&self) -> bool { !self.clipboard.is_empty() }
    pub fn paste(&mut self) { if self.clipboard.is_empty() { return; } self.at_rest(); let (p, ids) = self.p().pasted(&self.clipboard, self.playhead); self.put_copies(p, ids); }
    pub fn duplicate(&mut self) { if self.chosen.items.is_empty() { return; } let (p, ids) = self.p().duplicated(&self.chosen.items); self.put_copies(p, ids); }
    fn put_copies(&mut self, p: Project, ids: Vec<Id>) { if ids.is_empty() { return; } self.edit(|_| p); self.choose_items(ids); }
    /// The chosen items a little earlier or later.
    pub fn nudge(&mut self, by: f64) { let ids = self.chosen.items.clone(); if !ids.is_empty() { self.edit(|p| p.with_bars_moved(&ids, by)); } }
    pub fn mark(&mut self) { self.at_rest(); let s = self.source(); if !self.is_picture() { self.edit(|p| p.with_marker(s)); } }
    pub fn freeze(&mut self) {
        self.at_rest();
        let at = self.playhead;
        if self.try_edit(|p| p.freeze_at(at, 2.)) { let i = self.p().parts.iter().position(|k| k.hold > 0. && (k.start - self.source()).abs() < 0.2); if let Some(i) = i { self.choose_part(i, false); } }
    }
    pub fn reverse(&mut self) { self.choose_playing(); let back = self.part().is_none_or(|k| !k.1.reversed); self.change_parts("reverse", |k| if k.hold == 0. { k.reversed = back }); self.settle(); }
    /// Everything as it was opened, in one step; the markers stay.
    pub fn reset(&mut self) {
        let first = self.opened.sources.first().cloned();
        self.edit(|p| Project { markers: p.markers.clone(), pointer: p.pointer.clone(), ..Project::new(first.into_iter().collect()) });
        self.clear_choice();
        self.tile = None;
        self.seek(0.);
    }
    /// The edit now holds nothing that a draft would be for.
    pub fn nothing_to_keep(&self) -> bool { let p = self.history.now(); p.is_unchanged() && p.markers == self.opened.markers && p.off_captions.is_empty() }

    pub fn say(&mut self, t: Toast) { self.toasts.push(t); }
    /// The colour just used first among the recent ones.
    pub fn used_color(&mut self, hex: &str) { let r = &mut self.memory.recent_colors; r.retain(|c| !c.eq_ignore_ascii_case(hex)); r.insert(0, hex.to_ascii_uppercase()); r.truncate(12); }

    // ------------------------------------------------------------ every frame

    /// What other threads finished, where the player is, and what is due to be written. First thing in a frame.
    pub fn tick(&mut self, ui: &mut Ui) {
        if self.player.as_ref().is_some_and(|p| p.lost()) { self.new_device(); }
        if let Some(p) = &self.player {
            self.playing = p.playing();
            if self.playing || self.voice.recording() { self.playhead = p.time(); }
        }
        for (mut job, place, at) in std::mem::take(&mut self.adding) {
            match job.take() { Some(all) => self.added(all, place, at), None if !job.over() => self.adding.push((job, place, at)), None => {} }
        }
        if let Some((mut job, kind, place)) = self.picking.take() {
            match job.take() {
                Some(f) => { if let Some(d) = f.first().and_then(|f| f.parent()) { self.memory.folders.insert(format!("{kind:?}"), d.into()); } self.add_files(f, place); }
                None if !job.over() => self.picking = Some((job, kind, place)),
                None => {}
            }
        }
        self.pictures.new_frame();
        for t in self.toasts.drain(..) { ui.toast(t); }
    }
    /// Last thing in a frame: the player gets what changed, the draft and the memory are written when it has been quiet.
    pub fn end_frame(&mut self, ui: &mut Ui) {
        self.tidy_choice();
        self.send();
        if self.demo { return; }
        if self.saving.as_mut().is_some_and(|j| j.take().is_some() || j.over()) { self.saving = None; }
        let waits = self.history.unsaved() || self.memory != self.kept;
        if !waits || self.ask_draft { return; }
        let v = self.history.version;
        if self.waiting != v || self.due == 0. { (self.waiting, self.due) = (v, ui.time() + 1.); }
        let left = self.due - ui.time();
        if left > 0. { ui.repaint_after((left * 1000.) as u32 + 5); } else if self.saving.is_none() { self.save_draft(false); self.due = 0.; }
    }
    /// `now`: before this returns (the window closes).
    pub fn save_draft(&mut self, now: bool) {
        if self.demo { return; }
        if self.memory != self.kept { self.memory.save(); self.kept = self.memory.clone(); }
        if self.draft.is_some() || !self.history.unsaved() { return; }
        self.write_draft(now);
    }
    /// Waits for the draft that is being written: what comes after it is not overtaken, and the program does not end meanwhile.
    fn written(&mut self) {
        let from = std::time::Instant::now();
        while let Some(j) = &mut self.saving { if j.take().is_some() || j.over() || from.elapsed().as_secs() > 3 { self.saving = None; } else { std::thread::sleep(std::time::Duration::from_millis(2)); } }
    }
    fn write_draft(&mut self, now: bool) {
        self.history.mark_saved();
        let (clip, p, nothing, folder) = (self.clip.clone(), self.p(), self.nothing_to_keep(), self.drafts.folder.clone());
        let made = self.exported.as_ref().filter(|_| self.is_exported()).map(|e| e.1.clone());
        let work = move || {
            let d = Drafts::new(folder);
            // A take that was undone can be redone while the editor is open: only the draft's own file is emptied then.
            let ok = if nothing && d.takes(&clip).is_none_or(|t| !t.exists()) { d.delete(&clip); Ok(()) } else { d.save_made(&clip, &p, made.as_deref()) };
            ok.inspect_err(|e| rune_core::warn!("the draft was not written: {e}")).is_ok()
        };
        if now { self.written(); work(); } else { self.saving = Some(Job::run(&self.waker, work)); }
    }
    /// The edit as it is now is in a finished file. It stays among the edits and says so; one whose clip was replaced is in the clip itself
    /// now, and its draft goes when the editor closes: its voice-over is still played from there.
    pub fn was_exported(&mut self, draft: Option<PathBuf>, file: &Path) {
        self.saving = None;
        self.history.mark_saved();
        self.over = draft.filter(|d| self.drafts.file(&self.clip).as_ref() != Some(d));
        self.exported = Some((self.history.version, file.into()));
        if self.over.is_none() && !self.demo && self.draft.is_none() { self.write_draft(false); }
    }
    pub fn is_exported(&self) -> bool { self.exported.as_ref().is_some_and(|e| e.0 == self.history.version) }
    /// The editor closes: everything is written.
    pub fn finish(&mut self) {
        super::voice::stop(self);
        super::text_edit::stop(self);
        self.save_draft(true);
        self.written();
        if !self.demo && let Some(f) = self.over.take() { self.player = None; Drafts::remove(&f); }
    }
    /// A draft as it is today: the pointer read again, the camera's file where it is now.
    fn as_today(&self, mut d: Project) -> Project {
        d.pointer = self.opened.pointer.clone();
        if let Some(f) = d.frame.as_mut().filter(|f| f.kind == FrameKind::Camera) {
            match Some(rune_core::library::camera_of(&self.clip)).filter(|c| c.is_file()) { Some(c) => f.camera = Some(c.to_string_lossy().into_owned()), None => d = d.reframed(|p| if let Some(f) = &mut p.frame { f.kind = FrameKind::Fill }) }
        }
        d
    }
    /// Goes on with the draft that was found.
    pub fn take_draft(&mut self) {
        let Some(d) = self.draft.take() else { return };
        self.ask_draft = false;
        let d = self.as_today(d);
        self.edit(|_| d);
    }
    /// Starts from an edit that was chosen: what it did is where undoing ends.
    pub fn go_on(&mut self, d: Project) {
        self.history = History::new(self.as_today(d));
        self.sent = 0;
    }
    pub fn refuse_draft(&mut self) { self.draft = None; self.ask_draft = false; self.drafts.delete(&self.clip); }

    /// The graphics card's driver started again: everything on it is made anew.
    fn new_device(&mut self) {
        self.player = None;
        let Ok(gpu) = Gpu::new(None) else { self.gpu = None; return self.toasts.push(Toast::bad(t("error.generic"))) };
        let w = self.waker.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(move || w.wake());
        self.pictures = Pictures::new(Some(gpu.clone()), wake.clone());
        self.player = Player::new(&gpu, self.p(), self.viewer.pixels, wake).ok();
        if let Some(p) = &self.player { p.set_volume(self.memory.volume); p.seek(self.playhead); }
        self.sent = 0;
        self.gpu = Some(gpu);
    }
}
fn load(gpu: Option<&Arc<Gpu>>, f: &Path) -> Option<Loaded> {
    let name = f.to_string_lossy().into_owned();
    if files::is_picture(f) { let i = rune_media::load_image(f).ok()?; return Some(Loaded::Image(name, i.width, i.height)); }
    if let Ok((s, _)) = files::source(gpu?, f, 0.) && s.seconds > 0. { return Some(Loaded::Video(s)); }
    files::sound_seconds(&name).ok().filter(|s| *s > 0.).map(|s| Loaded::Sound(name, s))
}
