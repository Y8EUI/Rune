//! `Ui`: what a frame is written with. Every call adds a box to this frame's tree; what the user did is answered from
//! where that box stood on the screen a frame ago, so an answer is there at once and nothing is kept by the program.
use crate::geom::*;
use crate::gpu::Op;
use crate::icons;
use crate::image::{Image, Pixels, Thumbs};
use crate::input::*;
use crate::layout::*;
use crate::paint::Painter;
use crate::text::{Fonts, Text};
use crate::theme::Theme;
use crate::window::{Cmd, Waker, WinState};
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::panic::Location;
use std::path::PathBuf;

/// What the user did with a widget, and where it stands. `Copy`: keep it and ask later in the frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    pub id: Id,
    /// Where it was drawn last (window DIPs); empty the first time.
    pub rect: Rect,
    /// The pointer is on it (and not busy with something else).
    pub hovered: bool,
    /// Held down.
    pub down: bool,
    /// Went down on it this frame.
    pub pressed: bool,
    pub clicked: bool,
    pub double_clicked: bool,
    pub right_clicked: bool,
    pub drag_started: bool,
    pub dragged: bool,
    pub drag_ended: bool,
    /// How far the pointer went since the last frame, while dragged.
    pub delta: Vec2,
    /// The pointer, in window DIPs.
    pub pointer: Vec2,
    /// The pointer is over it, whatever is going on (a drop target asks this).
    pub over: bool,
    /// Wheel notches over it (up is positive), for `Sense::WHEEL`.
    pub wheel: Vec2,
    pub focused: bool,
    /// Its value changed.
    pub changed: bool,
    /// Enter was pressed in it (a text field).
    pub entered: bool,
}
impl Response {
    /// Its value changed and the change is over (not in the middle of a drag): the time to save it.
    pub fn settled(&self) -> bool { self.drag_ended || (self.changed && !self.dragged && !self.down) || (self.clicked && !self.dragged) }
    /// The pointer inside it, from its top left corner.
    pub fn local(&self) -> Vec2 { self.pointer - self.rect.pos() }
    /// Words shown after a short rest on it.
    pub fn tip(self, ui: &mut Ui, words: impl Into<String>) -> Response { ui.tip(&self, words); self }
    /// `Ui::mark`, in passing.
    pub fn marked(self, ui: &mut Ui, name: &str) -> Response { ui.mark(self.id, name); self }
}

#[derive(Clone, Copy)]
struct Anim { from: f32, to: f32, start: f64, ms: f32, seen: u64 }
#[derive(Clone, Copy)]
struct Spring { at: f32, v: f32, to: f32, seen: u64 }
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ScrollState { pub at: f32, pub to: f32, pub content: f32, pub view: f32, pub moved: f64, pub seen: u64, pub wide: bool }
impl ScrollState { pub fn most(&self) -> f32 { (self.content - self.view).max(0.0) } }

/// A pressed button of the mouse: on what, since when.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Press { pub id: Id, pub drag: Id, pub at: Vec2, pub last: Vec2, pub moved: bool }
/// What happened since the last frame.
#[derive(Default, Debug)]
pub(crate) struct Acts {
    pub pressed: Id, pub press_layer: Option<usize>, pub clicked: Id, pub double: bool, pub right: Id,
    pub drag_started: Id, pub drag_ended: Id, pub delta: Vec2, pub wheel: Vec2, pub wheel_id: Id,
    pub keys: Vec<Key>, pub text: String, pub released: bool, pub any: bool,
}
pub(crate) struct Dragged { pub what: Box<dyn Any>, pub label: String }

/// A short notice at the window's bottom.
#[derive(Clone, Debug)]
pub struct Toast { pub words: String, pub kind: ToastKind, pub action: Option<(String, u64)>, pub ms: u32 }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind { Info, Good, Warning, Bad }
impl Toast {
    pub fn new(words: impl Into<String>) -> Toast { Toast { words: words.into(), kind: ToastKind::Info, action: None, ms: 3500 } }
    pub fn good(words: impl Into<String>) -> Toast { Toast { kind: ToastKind::Good, ..Toast::new(words) } }
    pub fn warning(words: impl Into<String>) -> Toast { Toast { kind: ToastKind::Warning, ms: 5000, ..Toast::new(words) } }
    pub fn bad(words: impl Into<String>) -> Toast { Toast { kind: ToastKind::Bad, ms: 6000, ..Toast::new(words) } }
    /// A button on it; `Ui::toast_action` gives `code` back when it is pressed.
    pub fn action(mut self, words: impl Into<String>, code: u64) -> Toast { self.action = Some((words.into(), code)); self.ms = self.ms.max(6000); self }
}

pub struct Ui {
    /// The colours; set it (`ui.theme = Theme::from(..)`) and the next frame is in them.
    pub theme: Theme,
    pub(crate) rtl: bool,
    pub(crate) f: windows::Win32::Graphics::Direct2D::ID2D1Factory1,
    pub(crate) fonts: Fonts,
    pub(crate) glyphs: HashMap<String, Option<icons::Glyph>>,
    pub(crate) thumbs: Thumbs,
    pub(crate) assets: HashMap<String, Option<Image>>,
    pub(crate) tree: Tree,
    pub(crate) prev: Tree,
    seen: HashMap<Id, u32>,
    counts: HashMap<u64, u32>,
    pub(crate) cur: u32,
    pub(crate) off: bool,
    state: HashMap<(Id, TypeId), Box<dyn Any>>,
    anims: HashMap<Id, Anim>,
    springs: HashMap<Id, Spring>,
    pub(crate) scrolls: HashMap<Id, ScrollState>,
    /// The things that can be explained on what shows, by name; gathered only while something asks (`marks`).
    marked: Vec<(String, Id)>, marking: u64,
    /// Sizes and places taken from the last frame: when they turn out different, the frame is written again before it shows.
    deps: Vec<(Id, Rect, bool)>,
    pub(crate) rows: Vec<(Id, usize, usize, usize, f32)>,
    pub(crate) now: f64,
    dt: f32,
    frame: u64,
    pub(crate) moving: bool,
    pub(crate) again: bool,
    pub(crate) wake_in: Option<f64>,
    /// How often (seconds) a drawing that changes by itself is looked at, and how.
    pub(crate) live: Option<(f64, std::rc::Rc<dyn Fn() -> bool>)>,
    /// The pointer's shape this frame asks for.
    wish: Option<Cursor>,
    /// The last frame a menu had a line lit: Enter and Space are that line's, not the focused widget's under it.
    pub(crate) menu_lit: Option<u64>,
    /// The menu or popup open in the last frame, and the one written so far: Escape and the tooltips are not the page's under it.
    pub(crate) floats: (Option<Id>, Option<Id>),
    pub(crate) in_float: u32,
    pub(crate) scale: f32,
    pub(crate) size: Vec2,
    pub(crate) pos: Vec2,
    pub(crate) inside: bool,
    pub(crate) hot: Vec<Id>,
    pub(crate) above: f32,
    pub(crate) press: Option<Press>,
    pub(crate) acts: Acts,
    pub(crate) mods: Mods,
    last_click: (f64, Vec2, Id),
    pub(crate) focus: Option<Id>,
    pub(crate) focus_shown: bool,
    focus_ask: Option<Id>,
    show_focus: bool,
    tip: Option<(Id, Rect, String)>,
    tip_since: (Id, f64),
    pub(crate) drag: Option<Dragged>,
    pub(crate) files_over: bool,
    pub(crate) files: Option<Vec<PathBuf>>,
    pub(crate) files_out: Option<Vec<PathBuf>>,
    pub(crate) toasts: Vec<(Toast, f64, u64)>,
    toast_next: u64,
    pub(crate) toast_hit: Option<u64>,
    /// The caret of the focused text field: where Windows puts its word lists; no field, no input method.
    pub(crate) caret: Option<Rect>,
    pub(crate) ime: Option<(String, usize)>,
    pub(crate) cmds: Vec<Cmd>,
    pub(crate) win: WinState,
    pub(crate) waker: Waker,
    pub(crate) d3d: Option<windows::Win32::Graphics::Direct3D11::ID3D11Device>,
    pub(crate) device_epoch: u64,
    settled: bool,
    was_moving: bool,
}

impl Ui {
    pub(crate) fn new(theme: Theme, waker: Waker) -> windows::core::Result<Ui> {
        Ok(Ui {
            theme, rtl: rune_core::text::rtl(), f: crate::gpu::factory()?, fonts: Fonts::new()?, glyphs: HashMap::new(), thumbs: Thumbs::new(waker.clone()), assets: HashMap::new(),
            tree: Tree::default(), prev: Tree::default(), seen: HashMap::new(), counts: HashMap::new(), cur: NONE, off: false,
            state: HashMap::new(), anims: HashMap::new(), springs: HashMap::new(), scrolls: HashMap::new(), marked: vec![], marking: 0, deps: vec![], rows: vec![],
            now: 0.0, dt: 0.0, frame: 0, moving: false, again: false, wake_in: None, live: None, wish: None, menu_lit: None, floats: (None, None), in_float: 0, scale: 1.0, size: Vec2::ZERO,
            pos: vec2(-1.0, -1.0), inside: false, hot: vec![], above: 0.0, press: None, acts: Acts::default(), mods: Mods::NONE, last_click: (-9.0, Vec2::ZERO, Id(0)),
            focus: None, focus_shown: false, focus_ask: None, show_focus: false, tip: None, tip_since: (Id(0), 0.0), drag: None, files_over: false, files: None, files_out: None,
            toasts: vec![], toast_next: 1, toast_hit: None, caret: None, ime: None, cmds: vec![], win: WinState::default(), waker, d3d: None, device_epoch: 0, settled: false, was_moving: false,
        })
    }

    // ---- The frame ----

    /// Writes one frame: as many passes as it takes until what it shows agrees with what it was written from.
    pub(crate) fn run(&mut self, now: f64, frame: &mut dyn FnMut(&mut Ui)) {
        // The first frame of a motion starts it; what passed while nothing moved does not count.
        self.dt = if self.was_moving { ((now - self.now) as f32).clamp(0.0, 0.05) } else { 0.004 };
        self.now = now;
        self.frame += 1;
        self.again = false;
        self.fonts.new_frame();
        self.thumbs.new_frame();
        self.move_focus();
        for pass in 0..5 {
            self.moving = false;
            self.floats = (self.floats.1.take(), None);
            self.wake_in = None;
            self.live = None;
            self.wish = None;
            self.caret = None;
            self.tip = None;
            self.settled = true;
            self.tree.clear();
            self.counts.clear();
            self.deps.clear();
            self.marked.clear();
            self.rows.clear();
            let root = Id::new("root");
            let mut n = Node::new(root, NONE, Kind::Col, lay(), self.rtl);
            n.lay.bg = Some(self.theme.window_fill());
            self.cur = self.tree.add(n);
            self.tree.layers.push((self.cur, Place::Window, false));
            frame(self);
            self.over_all();
            self.cur = NONE;
            self.tree.layout(&mut self.fonts, self.size, self.scale);
            let mut again = !self.settled || std::mem::take(&mut self.acts.any);
            std::mem::swap(&mut self.tree, &mut self.prev);
            self.seen.clear();
            for (i, n) in self.prev.nodes.iter().enumerate() { self.seen.insert(n.id, i as u32); }
            again |= self.scrolls_settle();
            again |= self.deps.iter().any(|&(id, r, whole)| { let n = self.place_of(id).unwrap_or_default(); if whole { !n.near(r) } else { !Rect::of_size(n.size()).near(Rect::of_size(r.size())) } });
            again |= self.rows_short();
            again |= self.focus_ask.is_some_and(|f| self.focus != Some(f));
            if let Some(f) = self.focus_ask.take() { self.focus = Some(f); self.show_focus = true; }
            if self.show_focus { self.show_focus = false; self.bring_focus_in(); }
            let hot = self.hit_chain(self.pos);
            if hot != self.hot { self.hot = hot; again = true; }
            if self.acts.released { self.drag = None; }
            again |= self.keys_left();
            self.acts = Acts::default();
            // The toasts are drawn after the page: a pressed button is handed to the page in the pass after.
            again |= self.toast_hit.is_some();
            self.files = None;
            if !again || pass == 4 { break; }
        }
        self.toast_hit = None;
        if self.press.is_none() { self.drag = None; }
        let f = self.frame;
        self.anims.retain(|_, a| a.seen + 1 >= f);
        self.springs.retain(|_, s| s.seen + 1 >= f);
        if f.is_multiple_of(256) { self.scrolls.retain(|_, s| s.seen + 20000 > f); }
        self.was_moving = self.moving;
    }
    /// Content sizes learnt from the layout; true when an offset has to give way.
    fn scrolls_settle(&mut self) -> bool {
        let mut again = false;
        for n in &self.prev.nodes {
            if n.scroll.is_none() { continue; }
            let Some(s) = self.scrolls.get_mut(&n.id) else { continue };
            let (content, view) = if n.scroll_x { (n.content.x, n.rect.w) } else { (n.content.y, n.rect.h) };
            if (s.content - content).abs() > 0.3 || (s.view - view).abs() > 0.3 { s.content = content; s.view = view; again = true; }
            let most = s.most();
            if s.to > most { s.to = most; }
            if s.at > most { s.at = most; again = true; }
        }
        again
    }
    /// Keys nobody took scroll the page.
    fn keys_left(&mut self) -> bool {
        let Some(k) = self.acts.keys.iter().find(|k| k.mods == Mods::NONE && matches!(k.vk, vk::PRIOR | vk::NEXT | vk::HOME | vk::END | vk::UP | vk::DOWN)).copied() else { return false };
        let from = self.prev.layers.iter().rposition(|l| l.2).map_or(0, |l| self.prev.layers[l].0);
        let id = self.prev.nodes[from as usize..].iter().filter(|n| n.scroll.is_some() && !n.scroll_x && n.content.y > n.rect.h + 1.0).max_by(|a, b| (a.rect.w * a.rect.h).total_cmp(&(b.rect.w * b.rect.h))).map(|n| n.id);
        let Some(s) = id.and_then(|id| self.scrolls.get_mut(&id)) else { return false };
        s.to = match k.vk { vk::PRIOR => s.to - s.view * 0.9, vk::NEXT => s.to + s.view * 0.9, vk::HOME => 0.0, vk::END => s.most(), vk::UP => s.to - 60.0, _ => s.to + 60.0 }.clamp(0.0, s.most());
        s.moved = self.now;
        true
    }
    /// A virtual list wrote too few rows for where it ended up.
    fn rows_short(&self) -> bool {
        self.rows.iter().any(|&(id, from, to, count, pitch)| {
            let Some(&i) = self.seen.get(&id) else { return false };
            let n = &self.prev.nodes[i as usize];
            let view = n.rect.intersect(n.clip);
            if view.is_empty() || pitch <= 0.0 { return false; }
            let (a, b) = (((view.y - n.rect.y) / pitch) as usize, (((view.bottom() - n.rect.y) / pitch).ceil() as usize).min(count));
            a < from || b > to
        })
    }

    // ---- What is under a point ----

    /// The topmost box at a point that `want` takes, and its layer. A modal layer keeps the pointer from all below it.
    fn hit(&self, p: Vec2, want: impl Fn(&Node) -> bool + Copy) -> Option<(usize, u32)> {
        fn find(t: &Tree, i: u32, p: Vec2, want: impl Fn(&Node) -> bool + Copy) -> Option<u32> {
            let n = &t.nodes[i as usize];
            // Its children may stand outside it only when nothing cuts them.
            if (n.scroll.is_some() || n.lay.clip) && !n.rect.contains(p) { return None; }
            let mut found = None;
            for k in t.kids(i) { if let Some(f) = find(t, k, p, want) { found = Some(f); } }
            found.or_else(|| (want(n) && n.rect.contains(p) && n.clip.contains(p)).then_some(i))
        }
        if !self.inside && self.press.is_none() && !self.files_over { return None; }
        for l in (0..self.prev.layers.len()).rev() {
            let (root, _, modal) = self.prev.layers[l];
            if let Some(i) = find(&self.prev, root, p, want) { return Some((l, i)); }
            if modal { return Some((l, root)); }
        }
        None
    }
    /// The widget under a point and those it lies in.
    pub(crate) fn hit_chain(&self, p: Vec2) -> Vec<Id> {
        let Some((_, mut i)) = self.hit(p, |n| n.sense != Sense::NONE || n.caption.is_some()) else { return vec![] };
        let mut v = vec![];
        while i != NONE {
            let n = &self.prev.nodes[i as usize];
            if n.sense != Sense::NONE || n.caption.is_some() || n.cursor.is_some() { v.push(n.id); }
            i = n.parent;
        }
        v
    }
    /// The part of the window's own frame there: a caption button, or what drags the window.
    pub(crate) fn caption_at(&self, p: Vec2) -> Option<Caption> {
        let (_, mut i) = self.hit_any(p)?;
        while i != NONE {
            let n = &self.prev.nodes[i as usize];
            if n.caption.is_some() { return n.caption; }
            // What only scrolls or lights up under the pointer still lets the window be dragged.
            if n.sense.any(Sense(!(1 | 256 | 512))) { return None; }
            i = n.parent;
        }
        None
    }
    fn hit_any(&self, p: Vec2) -> Option<(usize, u32)> {
        // Asked by Windows before the pointer is known to be inside.
        let l = self.prev.layers.iter().rposition(|l| l.2).unwrap_or(0);
        for l in (l..self.prev.layers.len()).rev() {
            fn find(t: &Tree, i: u32, p: Vec2) -> Option<u32> {
                let n = &t.nodes[i as usize];
                let mut found = None;
                for k in t.kids(i) { if let Some(f) = find(t, k, p) { found = Some(f); } }
                found.or_else(|| ((n.sense != Sense::NONE || n.caption.is_some()) && n.rect.contains(p) && n.clip.contains(p)).then_some(i))
            }
            if let Some(i) = find(&self.prev, self.prev.layers[l].0, p) { return Some((l, i)); }
        }
        None
    }
    pub(crate) fn cursor_now(&self) -> Cursor {
        if self.drag.is_some() { return Cursor::Grab; }
        if let Some(c) = self.wish { return c; }
        let of = |id: Id| self.seen.get(&id).and_then(|&i| { let n = &self.prev.nodes[i as usize]; if n.off { None } else { n.cursor } });
        if let Some(p) = &self.press && let Some(c) = of(p.id).or_else(|| of(p.drag)) { return c; }
        self.hot.iter().find_map(|&id| of(id)).unwrap_or_default()
    }

    // ---- What Windows tells (the window calls these; each says whether a frame is due) ----

    pub(crate) fn on_move(&mut self, p: Vec2) -> bool {
        self.inside = true;
        if p == self.pos { return false; }
        self.pos = p;
        let mut due = self.drag.is_some() || self.files_over;
        if let Some(pr) = &mut self.press {
            if !pr.moved && (p - pr.at).len() > 4.0 { pr.moved = true; pr.last = pr.at; if pr.drag != Id(0) { self.acts.drag_started = pr.drag; self.acts.any = true; } }
            if pr.moved && pr.drag != Id(0) { self.acts.delta = self.acts.delta + (p - pr.last); pr.last = p; self.acts.any = true; due = true; }
        }
        let hot = self.hit_chain(p);
        let watched = |id: &Id| self.seen.get(id).is_some_and(|&i| self.prev.nodes[i as usize].sense.has(Sense::MOVE));
        due |= hot != self.hot || hot.iter().any(watched);
        // A tooltip waits for the pointer to rest.
        if self.tip_since.0 != Id(0) && hot.contains(&self.tip_since.0) && self.now_real() - self.tip_since.1 < TIP { self.tip_since.1 = self.now_real(); }
        self.hot = hot;
        due
    }
    fn now_real(&self) -> f64 { self.waker.clock() }
    pub(crate) fn on_leave(&mut self) -> bool {
        self.inside = false;
        if self.press.is_none() { self.pos = vec2(-1.0, -1.0); }
        !std::mem::take(&mut self.hot).is_empty()
    }
    pub(crate) fn on_press(&mut self, right: bool) {
        self.acts.any = true;
        self.tip_since = (Id(0), 0.0);
        let hit = self.hit(self.pos, |n| n.sense.any(Sense(2 | 4 | 8 | 512 | 1024)) && !n.off);
        self.acts.press_layer = Some(hit.map_or(0, |h| h.0));
        let node = |i: u32| &self.prev.nodes[i as usize];
        let up = |mut i: u32, s: Sense| { while i != NONE { if node(i).sense.any(s) && !node(i).off { return Some(node(i).id); } i = node(i).parent; } None };
        // The keyboard goes where the press goes; a press on nothing takes it away.
        let focus = hit.and_then(|h| up(h.1, Sense::FOCUS));
        if focus != self.focus { self.focus = focus; }
        self.focus_shown = false;
        let Some((_, i)) = hit else { return };
        let id = node(i).id;
        if right { self.acts.right = up(i, Sense::CLICK).unwrap_or(id); return; }
        self.acts.pressed = id;
        self.press = Some(Press { id, drag: if node(i).sense.any(Sense::DRAG) { id } else { Id(0) }, at: self.pos, last: self.pos, moved: false });
    }
    pub(crate) fn on_release(&mut self) {
        self.acts.any = true;
        let Some(p) = self.press.take() else { return };
        self.acts.released = true;
        if p.moved && p.drag != Id(0) { self.acts.drag_ended = p.drag; }
        self.hot = self.hit_chain(self.pos);
        if (!p.moved || p.drag == Id(0)) && self.hot.contains(&p.id) && self.drag.is_none() {
            self.acts.clicked = p.id;
            let now = self.now_real();
            let (t, at, id) = self.last_click;
            self.acts.double = id == p.id && now - t < 0.45 && (at - self.pos).len() < 6.0;
            self.last_click = if self.acts.double { (-9.0, at, id) } else { (now, self.pos, p.id) };
        }
    }
    /// The button went up somewhere that did not tell (Windows took the mouse).
    pub(crate) fn on_cancel(&mut self) {
        if let Some(p) = self.press.take() { if p.moved && p.drag != Id(0) { self.acts.drag_ended = p.drag; } self.acts.any = true; }
        self.drag = None;
    }
    /// `notches`: up is positive.
    pub(crate) fn on_wheel(&mut self, notches: Vec2) {
        let Some((_, mut i)) = self.hit(self.pos, |n| n.sense != Sense::NONE) else { return };
        let mut n = notches;
        if self.mods.shift && n.x == 0.0 { n = vec2(n.y, 0.0); }
        while i != NONE {
            let node = &self.prev.nodes[i as usize];
            if node.sense.any(Sense(32)) { self.acts.wheel_id = node.id; self.acts.wheel = self.acts.wheel + n; self.acts.any = true; return; }
            if node.scroll.is_some() && let Some(s) = self.scrolls.get_mut(&node.id) {
                let by = if node.scroll_x { if n.x != 0.0 { if node.rtl { n.x } else { -n.x } } else { -n.y } } else { -n.y };
                let to = (s.to + by * self.win.wheel_px).clamp(0.0, s.most());
                if (to - s.to).abs() > 0.01 { s.to = to; s.moved = self.now; self.moving = true; return; }
            }
            i = node.parent;
        }
    }
    pub(crate) fn on_key(&mut self, k: Key) { self.acts.keys.push(k); self.acts.any = true; }

    // ---- Keyboard focus ----

    /// What Tab goes through, in the order it is drawn, inside the topmost dialog.
    fn stops(&self) -> Vec<Id> {
        let from = self.prev.layers.iter().rposition(|l| l.2).unwrap_or(0);
        let mut v = vec![];
        for &(root, ..) in &self.prev.layers[from..] { self.stops_in(root, &mut v); }
        v
    }
    #[cfg(test)]
    pub(crate) fn stops_now(&self) -> usize { self.stops().len() }
    fn stops_in(&self, i: u32, v: &mut Vec<Id>) {
        let n = &self.prev.nodes[i as usize];
        if n.off { return; }
        if n.sense.has(Sense::FOCUS) && !n.rect.is_empty() { v.push(n.id); }
        for k in self.prev.kids(i) { self.stops_in(k, v); }
    }
    fn move_focus(&mut self) {
        let Some(at) = self.acts.keys.iter().position(|k| k.vk == vk::TAB && !k.mods.ctrl && !k.mods.alt) else { return };
        // A field that wants Tab for itself takes it as text and never sees it here.
        let back = self.acts.keys.remove(at).mods.shift;
        let stops = self.stops();
        if stops.is_empty() { self.focus = None; return; }
        let now = self.focus.and_then(|f| stops.iter().position(|&s| s == f));
        let n = stops.len();
        self.focus = Some(stops[match (now, back) { (Some(i), false) => (i + 1) % n, (Some(i), true) => (i + n - 1) % n, (None, false) => 0, (None, true) => n - 1 }]);
        self.focus_shown = true;
        self.show_focus = true;
    }
    /// Scrolls whatever the focused widget lies in until it shows.
    fn bring_focus_in(&mut self) { if let Some(f) = self.focus { self.scroll_to(f); } }
    pub(crate) fn scroll_to(&mut self, id: Id) {
        let Some(&at) = self.seen.get(&id) else { return };
        let r = self.prev.nodes[at as usize].rect;
        let mut i = self.prev.nodes[at as usize].parent;
        while i != NONE {
            let n = &self.prev.nodes[i as usize];
            if let (Some(off), Some(s)) = (n.scroll, self.scrolls.get_mut(&n.id)) && !n.scroll_x {
                let (top, bottom) = (r.y - n.rect.y + off.y, r.bottom() - n.rect.y + off.y);
                let to = if top - 24.0 < s.to { top - 24.0 } else if bottom + 24.0 > s.to + s.view { bottom + 24.0 - s.view } else { s.to };
                let to = to.clamp(0.0, s.most());
                if to != s.to { s.to = to; s.moved = self.now; self.moving = true; }
            }
            i = n.parent;
        }
    }
    /// Gives a name to a widget that an explanation points at. Costs nothing while nothing is explained.
    pub fn mark(&mut self, id: Id, name: &str) { if self.marking + 2 > self.frame { self.marked.push((name.into(), id)); } }
    /// The same for the box that is being filled.
    pub fn mark_here(&mut self, name: &str) { let id = self.tree.nodes[self.cur as usize].id; self.mark(id, name); }
    /// What was marked before this in the frame. Asking is what makes the next frames gather it.
    pub fn marks(&mut self) -> &[(String, Id)] {
        if self.marking + 2 <= self.frame { self.again = true; self.settled = false; }
        self.marking = self.frame;
        &self.marked
    }
    /// Scrolls what a widget lies in until it shows.
    pub fn bring(&mut self, id: Id) { self.scroll_to(id); }
    /// Gives a widget the keyboard.
    pub fn focus(&mut self, id: Id) { self.focus_ask = Some(id); }
    /// Whether a widget of this name was there in the last frame.
    pub(crate) fn was_there(&self, id: Id) -> bool { self.seen.contains_key(&id) }
    pub fn unfocus(&mut self) { self.focus = None; }
    /// Whether a text field has the keyboard (a page's plain-letter shortcuts wait then).
    pub fn typing(&self) -> bool { self.focus.and_then(|f| self.seen.get(&f)).is_some_and(|&i| self.prev.nodes[i as usize].sense.any(Sense::TEXT)) }
    /// A key pressed since the last frame, with exactly these modifiers; taken, so nobody else sees it.
    pub fn take_key(&mut self, vk: u16, mods: Mods) -> bool { !(vk == vk::ESCAPE && self.floats.0.is_some() && self.in_float == 0) && self.take_key_first(vk, mods) }
    /// The open menu's own: a page under it asks before it, and must not get its Escape.
    pub(crate) fn take_key_first(&mut self, vk: u16, mods: Mods) -> bool {
        match self.acts.keys.iter().position(|k| k.vk == vk && k.mods == mods) { Some(i) => { self.acts.keys.remove(i); true } None => false }
    }
    /// A shortcut of a page: `take_key`, but a plain one waits while a text field has the keyboard.
    pub fn shortcut(&mut self, vk: u16, mods: Mods) -> bool { if !mods.ctrl && !mods.alt && self.typing() { return false; } self.take_key(vk, mods) }
    pub fn mods(&self) -> Mods { self.mods }

    // ---- Boxes ----

    /// A name for the widget written here: its parent, its place in the code, and which turn of a loop it is.
    pub(crate) fn auto_id(&mut self, l: &Location) -> Id {
        let id = self.tree.nodes[self.cur as usize].id.with((l.file().as_ptr() as usize, l.line(), l.column()));
        let n = self.counts.entry(id.0).or_insert(0);
        *n += 1;
        if *n == 1 { id } else { id.with(*n) }
    }
    /// The next widget's name when it is written here.
    #[track_caller]
    pub fn id(&mut self) -> Id { self.auto_id(Location::caller()) }

    pub(crate) fn node(&mut self, id: Id, kind: Kind, lay: Lay, sense: Sense) -> &mut Node {
        let mut n = Node::new(id, self.cur, kind, lay, self.rtl);
        n.off = self.off;
        n.sense = sense;
        if lay.drag_window { n.caption = Some(Caption::Drag); }
        let i = self.tree.add(n);
        &mut self.tree.nodes[i as usize]
    }
    /// A column under a name given to it.
    pub fn col_as<R>(&mut self, id: Id, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { self.boxed(id, Kind::Col, lay, Sense::NONE, f) }
    pub(crate) fn boxed<R>(&mut self, id: Id, kind: Kind, lay: Lay, sense: Sense, f: impl FnOnce(&mut Ui) -> R) -> R {
        self.node(id, kind, lay, sense);
        let was = std::mem::replace(&mut self.cur, self.tree.nodes.len() as u32 - 1);
        let r = f(self);
        self.cur = was;
        r
    }
    pub(crate) fn me(&mut self) -> &mut Node { &mut self.tree.nodes[self.cur as usize] }

    /// Children side by side from the start, centred across.
    #[track_caller]
    pub fn row<R>(&mut self, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.boxed(id, Kind::Row, lay, Sense::NONE, f) }
    /// Children one under another, as wide as the column.
    #[track_caller]
    pub fn col<R>(&mut self, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.boxed(id, Kind::Col, lay, Sense::NONE, f) }
    /// Children on top of each other.
    #[track_caller]
    pub fn stack<R>(&mut self, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.boxed(id, Kind::Stack, lay, Sense::NONE, f) }
    /// A row that goes on in a new line when it is full.
    #[track_caller]
    pub fn wrap<R>(&mut self, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.boxed(id, Kind::Wrap, lay, Sense::NONE, f) }
    /// So many equal columns.
    #[track_caller]
    pub fn grid<R>(&mut self, columns: u32, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.boxed(id, Kind::Grid(columns.max(1), 0.0), lay, Sense::NONE, f) }
    /// As many equal columns as fit, none narrower than `least`.
    #[track_caller]
    pub fn auto_grid<R>(&mut self, least: f32, lay: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.boxed(id, Kind::Grid(0, least.max(1.0)), lay, Sense::NONE, f) }
    /// A row that is pressed, dragged or dropped on as one; `f` sees its state (to draw a hover).
    #[track_caller]
    pub fn sensed_row<R>(&mut self, lay: Lay, sense: Sense, f: impl FnOnce(&mut Ui, &Response) -> R) -> Response { let id = self.id(); self.sensed(id, Kind::Row, lay, sense, f) }
    #[track_caller]
    pub fn sensed_col<R>(&mut self, lay: Lay, sense: Sense, f: impl FnOnce(&mut Ui, &Response) -> R) -> Response { let id = self.id(); self.sensed(id, Kind::Col, lay, sense, f) }
    fn sensed<R>(&mut self, id: Id, kind: Kind, lay: Lay, sense: Sense, f: impl FnOnce(&mut Ui, &Response) -> R) -> Response {
        let r = self.respond(id, sense);
        self.boxed(id, kind, lay, sense, |ui| {
            if sense.any(Sense::CLICK) { ui.me().cursor = Some(Cursor::Hand); }
            f(ui, &r);
        });
        r
    }

    /// Everything in `f` gets names of its own under `key`: for items of a list that come, go and change places.
    pub fn key<R>(&mut self, key: impl std::hash::Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
        let me = self.cur as usize;
        let was = self.tree.nodes[me].id;
        self.tree.nodes[me].id = was.with(&key);
        let r = f(self);
        self.tree.nodes[me].id = was;
        r
    }
    /// Left to right inside, whatever the language: a timeline, a player's bar, a number with its unit.
    pub fn ltr<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R { self.direction(false, f) }
    pub fn direction<R>(&mut self, rtl: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
        let was = std::mem::replace(&mut self.rtl, rtl);
        let r = f(self);
        self.rtl = was;
        r
    }
    /// The box being filled lays its own children out this way.
    pub fn rtl(&self) -> bool { self.rtl }
    /// Faded and deaf inside when not `on`.
    #[track_caller]
    pub fn enabled<R>(&mut self, on: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
        if on || self.off { return f(self); }
        let from = self.tree.nodes.len();
        self.off = true;
        let r = f(self);
        self.off = false;
        // Only the outermost boxes fade, so nothing fades twice.
        for i in from..self.tree.nodes.len() { if self.tree.nodes[i].parent < from as u32 { self.tree.nodes[i].lay.fade *= 0.42; } }
        r
    }
    /// Takes the room that is left.
    #[track_caller]
    pub fn spacer(&mut self) { let id = self.id(); self.node(id, Kind::Row, lay().grow(), Sense::NONE); }
    /// An empty place of so many DIPs along the direction.
    #[track_caller]
    pub fn space(&mut self, px: f32) { let id = self.id(); let l = if self.me().kind == Kind::Row { lay().w(px) } else { lay().h(px) }; self.node(id, Kind::Row, l, Sense::NONE); }

    /// A box you draw yourself. `f` gets a `Painter` whose `0,0` is the box's left top corner.
    #[track_caller]
    pub fn canvas(&mut self, lay: Lay, sense: Sense, f: impl FnOnce(&mut Painter, &Response)) -> Response { let id = self.id(); self.canvas_id(id, lay, sense, f) }
    pub fn canvas_id(&mut self, id: Id, lay: Lay, sense: Sense, f: impl FnOnce(&mut Painter, &Response)) -> Response {
        let r = self.respond(id, sense);
        let size = match (lay.w, lay.h) { (Len::Px(w), Len::Px(h)) => vec2(w, h), _ => { self.deps.push((id, r.rect, false)); r.rect.size() } };
        let from = self.tree.ops.len() as u32;
        if size.x > 0.0 && size.y > 0.0 { f(&mut Painter::new(self, size), &r); }
        let ops = from..self.tree.ops.len() as u32;
        let n = self.node(id, Kind::Free, lay, sense);
        n.ops = ops;
        if sense.any(Sense::CLICK) { n.cursor = Some(Cursor::Hand); }
        r
    }
    /// Draws over the whole box being filled, under what comes after.
    #[track_caller]
    pub fn under(&mut self, f: impl FnOnce(&mut Painter)) { let id = self.id(); self.canvas_id(id, lay().over(), Sense::NONE, |p, _| f(p)); }

    // ---- Words and icons ----

    #[track_caller]
    pub fn text<'a>(&mut self, t: impl Into<Text<'a>>) -> Response { let id = self.id(); self.text_id(id, t.into(), lay()) }
    /// Words with a layout of their own (a width, `me`, `grow`...).
    #[track_caller]
    pub fn text_in<'a>(&mut self, t: impl Into<Text<'a>>, lay: Lay) -> Response { let id = self.id(); self.text_id(id, t.into(), lay) }
    pub(crate) fn text_id(&mut self, id: Id, t: Text, lay: Lay) -> Response {
        let c = t.color.unwrap_or(if t.muted { self.theme.text2 } else { self.theme.text });
        let t = Text { s: std::borrow::Cow::Owned(t.s.into_owned()), ..t };
        let n = self.node(id, Kind::Row, lay, Sense::NONE);
        n.text = Some(Box::new((t, c)));
        n.role = Role::Text;
        self.respond(id, Sense::NONE)
    }
    /// 28, bold: a page's name.
    #[track_caller]
    pub fn title(&mut self, s: &str) -> Response { let id = self.id(); self.text_id(id, Text::new(s).size(28.0).bold(), lay()) }
    /// 15, semibold: a card's or section's name.
    #[track_caller]
    pub fn heading(&mut self, s: &str) -> Response { let id = self.id(); self.text_id(id, Text::new(s).size(15.0).semi(), lay()) }
    /// 12, quiet, wraps: an explanation.
    #[track_caller]
    pub fn caption(&mut self, s: &str) -> Response { let id = self.id(); self.text_id(id, Text::new(s).size(12.0).muted().wrap(), lay()) }
    #[track_caller]
    pub fn icon(&mut self, name: &str, size: f32, c: Color) -> Response { let id = self.id(); self.canvas_id(id, lay().size(size, size), Sense::NONE, |p, _| p.icon(name, p.rect(), c)) }
    /// How big words are on one line.
    pub fn measure<'a>(&mut self, t: impl Into<Text<'a>>) -> Vec2 { let rtl = self.rtl; self.fonts.lay(&t.into(), f32::INFINITY, rtl).size }

    // ---- Answers ----

    pub(crate) fn place_of(&self, id: Id) -> Option<Rect> { self.seen.get(&id).map(|&i| self.prev.nodes[i as usize].rect) }
    pub(crate) fn seen_node(&self, id: Id) -> Option<&Node> { self.seen.get(&id).map(|&i| &self.prev.nodes[i as usize]) }
    /// Where a widget stands. The frame is written again before it shows when that turns out to change.
    pub fn rect_of(&mut self, id: Id) -> Option<Rect> { let r = self.place_of(id); self.deps.push((id, r.unwrap_or_default(), true)); r }

    pub(crate) fn depends_on_size(&mut self, id: Id) { let r = self.place_of(id).unwrap_or_default(); self.deps.push((id, r, false)); }
    pub(crate) fn frame_no(&self) -> u64 { self.frame }

    /// What the user did with the widget of this name.
    pub fn respond(&mut self, id: Id, sense: Sense) -> Response {
        let rect = self.place_of(id).unwrap_or_default();
        let mut r = Response { id, rect, pointer: self.pos, ..Default::default() };
        if self.off || sense == Sense::NONE { return r; }
        r.over = self.hot.contains(&id);
        r.down = self.press.is_some_and(|p| p.id == id);
        r.hovered = r.over && (self.press.is_none() || r.down || self.press.is_some_and(|p| p.drag == id)) && self.drag.is_none() && !self.files_over;
        r.focused = self.focus == Some(id);
        let a = &self.acts;
        r.pressed = a.pressed == id;
        r.clicked = a.clicked == id;
        r.double_clicked = r.clicked && a.double;
        r.right_clicked = a.right == id;
        r.drag_started = a.drag_started == id;
        r.dragged = self.press.is_some_and(|p| p.moved && p.drag == id);
        r.drag_ended = a.drag_ended == id;
        if r.dragged || r.drag_ended { r.delta = a.delta; }
        if a.wheel_id == id { r.wheel = a.wheel; }
        if r.focused && sense.any(Sense::CLICK) && !sense.any(Sense::TEXT) && self.menu_lit.is_none_or(|f| f + 1 < self.frame) && (self.take_key(vk::RETURN, Mods::NONE) || self.take_key(vk::SPACE, Mods::NONE)) { r.clicked = true; }
        if r.focused && self.take_key(vk::APPS, Mods::NONE) { r.right_clicked = true; }
        r
    }

    /// Kept from frame to frame for a widget of this name (made with `Default` the first time).
    pub fn state<T: Default + 'static>(&mut self, id: Id) -> &mut T {
        self.state.entry((id, TypeId::of::<T>())).or_insert_with(|| Box::<T>::default()).downcast_mut().expect("kept under its own type")
    }
    /// The same, taken out so `Ui` stays free; give it back with `keep`.
    pub fn take<T: Default + 'static>(&mut self, id: Id) -> T {
        self.state.remove(&(id, TypeId::of::<T>())).and_then(|b| b.downcast::<T>().ok()).map(|b| *b).unwrap_or_default()
    }
    pub fn keep<T: 'static>(&mut self, id: Id, v: T) { self.state.insert((id, TypeId::of::<T>()), Box::new(v)); }
    pub(crate) fn has<T: 'static>(&self, id: Id) -> bool { self.state.contains_key(&(id, TypeId::of::<T>())) }

    // ---- Motion ----

    /// A value that eases to `to` in `ms`. The first time it is there at once.
    pub fn anim(&mut self, id: Id, to: f32, ms: f32) -> f32 { self.anim_from(id, to, to, ms) }
    /// The same, starting at `first` the first time (an entrance).
    pub fn anim_from(&mut self, id: Id, first: f32, to: f32, ms: f32) -> f32 {
        let (now, frame) = (self.now, self.frame);
        let a = self.anims.entry(id).or_insert(Anim { from: first, to: first, start: now, ms, seen: frame });
        a.seen = frame;
        let at = |a: &Anim| { let t = (((now - a.start) * 1000.0) as f32 / a.ms.max(1.0)).clamp(0.0, 1.0); let e = 1.0 - (1.0 - t).powi(3); (a.from + (a.to - a.from) * e, t < 1.0 && a.from != a.to) };
        if a.to != to { let v = at(a).0; *a = Anim { from: v, to, start: now, ms, seen: frame }; }
        let (v, moving) = at(a);
        self.moving |= moving;
        v
    }
    /// 0 to 1 and back as `on` changes, in 140 ms.
    pub fn fade(&mut self, id: Id, on: bool) -> f32 { self.anim(id, on as u8 as f32, 140.0) }
    /// A value that follows `to` like on a spring, a hair of overshoot at most: for things that slide.
    pub fn spring(&mut self, id: Id, to: f32) -> f32 {
        let (dt, frame) = (self.dt, self.frame);
        let s = self.springs.entry(id).or_insert(Spring { at: to, v: 0.0, to, seen: frame });
        if s.seen != frame {
            s.seen = frame;
            s.to = to;
            let steps = (dt / 0.004).ceil().max(1.0);
            for _ in 0..steps as u32 { let h = dt / steps; s.v += (520.0 * (to - s.at) - 41.0 * s.v) * h; s.at += s.v * h; }
            if (s.at - to).abs() < 0.2 && s.v.abs() < 4.0 { s.at = to; s.v = 0.0; }
        }
        self.moving |= s.at != to;
        s.at
    }
    /// Seconds on the frame's clock.
    pub fn time(&self) -> f64 { self.now }
    /// Seconds since the last frame (never more than 0.05).
    pub fn dt(&self) -> f32 { self.dt }
    /// Another frame right after this one.
    pub fn repaint(&mut self) { self.again = true; }
    /// Something this frame draws changes by itself (a texture another program fills): every so many milliseconds, while the window can be
    /// seen, `look` brings it up to date and says whether it is another now. Then the frame is drawn again just as it was written; nothing
    /// is written anew. Say it again each frame; the last one counts.
    pub fn live(&mut self, ms: u32, look: impl Fn() -> bool + 'static) { self.live = Some((ms as f64 / 1000.0, std::rc::Rc::new(look))); }
    /// Another frame in so many milliseconds, unless something asks for one sooner. Say it again each frame.
    pub fn repaint_after(&mut self, ms: u32) { self.repaint_in(ms as f64 / 1000.0); }
    /// The same in seconds, to a fraction of a millisecond: a video's next picture.
    pub fn repaint_in(&mut self, seconds: f64) { let t = seconds.max(0.0); self.wake_in = Some(self.wake_in.map_or(t, |w| w.min(t))); }
    /// The pointer's shape over the window until the next frame, for a canvas whose places differ: say it in each frame while
    /// it is hovered or dragged. (Widgets have their own by themselves.)
    pub fn cursor(&mut self, c: Cursor) { self.wish = Some(c); }
    /// For other threads: `wake()` brings a frame (and `App::woken`).
    pub fn waker(&self) -> Waker { self.waker.clone() }

    // ---- Layers ----

    pub(crate) fn layer<R>(&mut self, id: Id, place: Place, modal: bool, kind: Kind, lay: Lay, sense: Sense, f: impl FnOnce(&mut Ui) -> R) -> R {
        let (cur, off) = (self.cur, std::mem::take(&mut self.off));
        self.cur = NONE;
        self.node(id, kind, lay, sense);
        let i = self.tree.nodes.len() as u32 - 1;
        self.tree.layers.push((i, place, modal));
        self.cur = i;
        let r = f(self);
        self.cur = cur;
        self.off = off;
        r
    }
    /// Writing the page itself, not a menu, popup or dialog over it.
    pub(crate) fn on_page(&self) -> bool { let mut i = self.cur; while i != NONE && self.tree.nodes[i as usize].parent != NONE { i = self.tree.nodes[i as usize].parent; } i == 0 }
    /// Pressed this frame in a layer below this one (an open menu closes), or nowhere.
    pub(crate) fn pressed_below(&self, id: Id) -> bool {
        let Some(at) = self.acts.press_layer else { return false };
        let Some(mine) = self.prev.layers.iter().position(|l| self.prev.nodes[l.0 as usize].id == id) else { return false };
        at < mine
    }
    pub(crate) fn pressed_on(&self, id: Id) -> bool { self.acts.pressed == id || (self.acts.pressed != Id(0) && self.hot.contains(&id)) }

    /// Words beside a widget the pointer rests on.
    pub fn tip(&mut self, r: &Response, words: impl Into<String>) {
        let under = self.in_float == 0 && self.floats.0.is_some();
        if under || !r.hovered || r.down || self.press.is_some() { if self.tip_since.0 == r.id && (under || !r.hovered) { self.tip_since = (Id(0), 0.0); } return; }
        if self.tip_since.0 != r.id {
            // Going from one to the next while one shows, the next is there at once.
            let warm = self.tip_since.0 != Id(0) && self.now - self.tip_since.1 > TIP;
            self.tip_since = (r.id, if warm { self.now - TIP - 1.0 } else { self.now });
        }
        let left = TIP - (self.now - self.tip_since.1);
        if left > 0.0 { self.repaint_after((left * 1000.0) as u32 + 8); return; }
        self.tip = Some((r.id, r.rect, words.into()));
    }
    /// What lies over everything: the toasts, the tooltip, what is being dragged.
    fn over_all(&mut self) {
        self.cur = 0;
        self.off = false;
        if self.tip_since.0 != Id(0) && !self.hot.contains(&self.tip_since.0) { self.tip_since = (Id(0), 0.0); }
        self.show_toasts();
        if let Some((id, r, words)) = self.tip.take() { self.show_tip(id, r, &words); }
        if self.drag.is_some() && self.press.is_some_and(|p| p.moved) { self.show_dragged(); }
    }
    pub fn toast(&mut self, t: Toast) {
        if let Some(last) = self.toasts.last_mut() && last.0.words == t.words { last.1 = self.now; return; }
        self.toasts.push((t, self.now, self.toast_next));
        self.toast_next += 1;
        if self.toasts.len() > 3 { self.toasts.remove(0); }
        self.again = true;
    }
    /// The code of a toast's button pressed since the last frame.
    pub fn toast_action(&mut self) -> Option<u64> { self.toast_hit.take() }

    // ---- Dragging ----

    /// Starts dragging `what` when this widget's drag starts (`Sense::DRAG`); `label` follows the pointer.
    pub fn drag<T: 'static>(&mut self, r: &Response, label: &str, what: impl FnOnce() -> T) { if r.drag_started { self.drag = Some(Dragged { what: Box::new(what()), label: label.into() }); } }
    /// What is being dragged, if it is a `T`.
    pub fn dragging<T: 'static>(&self) -> Option<&T> { self.drag.as_ref()?.what.downcast_ref() }
    /// A `T` is held over this widget (`Sense::DROP`).
    pub fn drag_over<T: 'static>(&self, r: &Response) -> bool { r.over && self.press.is_some_and(|p| p.moved) && self.dragging::<T>().is_some() }
    /// A `T` was let go over this widget.
    pub fn dropped<T: 'static>(&mut self, r: &Response) -> Option<T> {
        if !(self.acts.released && r.over && self.dragging::<T>().is_some()) { return None; }
        self.drag.take()?.what.downcast().ok().map(|b| *b)
    }
    /// Files from Windows are held over this widget (`Sense::FILES`).
    pub fn files_over(&self, r: &Response) -> bool { self.files_over && r.over }
    pub(crate) fn takes_files(&self) -> bool { self.hot.iter().any(|id| self.seen_node(*id).is_some_and(|n| n.sense.any(Sense::FILES) && !n.off)) }
    pub fn files_dropped(&mut self, r: &Response) -> Option<Vec<PathBuf>> { if self.files.is_some() && r.over { self.files.take() } else { None } }
    /// Hands files to Windows as a drag that is under way (into Discord, a folder...). Call it on `drag_started`.
    pub fn drag_files_out(&mut self, files: Vec<PathBuf>) { if !files.is_empty() { self.files_out = Some(files); } }

    // ---- Pictures ----

    /// A thumbnail by key: read by `load` on a background thread the first time it is asked for (and again once it had to
    /// make room). None while it is read; the second value: it could not be.
    pub fn thumb(&mut self, key: impl std::hash::Hash, load: impl FnOnce() -> Option<Pixels> + Send + 'static) -> (Option<Image>, bool) { self.thumbs.get(Id::new(key).0, load) }
    /// Reads it again next time (its file changed).
    pub fn forget_thumb(&mut self, key: impl std::hash::Hash) { self.thumbs.forget(Id::new(key).0); }
    /// A shipped picture (`brand/x.png`), no wider than `max_w` pixels; kept.
    pub fn asset(&mut self, sub: &str, max_w: u32) -> Option<Image> {
        let key = format!("{sub}@{max_w}");
        if let Some(i) = self.assets.get(&key) { return i.clone(); }
        let i = Image::load(rune_core::paths::asset(sub), max_w);
        self.assets.insert(key, i.clone());
        i
    }
    pub(crate) fn glyph(&mut self, name: &str) -> Option<icons::Glyph> {
        if let Some(g) = self.glyphs.get(name) { return g.clone(); }
        let g = icons::load(&self.f, name);
        debug_assert!(g.is_some(), "no icon named {name}");
        self.glyphs.insert(name.into(), g.clone());
        g
    }
    pub(crate) fn push(&mut self, op: Op) { self.tree.ops.push(op); }

    // ---- The window ----

    /// The window's inside, in DIPs.
    /// The room there is: the window, or what is left of it (see `below`).
    pub fn size(&self) -> Vec2 { vec2(self.size.x, self.size.y - self.above) }
    /// What `f` writes stands under a bar this high that is the window's own: it has that much less room, and no window buttons.
    pub fn below<R>(&mut self, h: f32, f: impl FnOnce(&mut Ui) -> R) -> R { let was = std::mem::replace(&mut self.above, h); let r = f(self); self.above = was; r }
    /// Pixels in a DIP.
    pub fn scale(&self) -> f32 { self.scale }
    pub fn window(&self) -> &WinState { &self.win }
    /// Minimise, maximise, close, full screen...; done after the frame.
    pub fn command(&mut self, c: Cmd) { self.cmds.push(c); }
    /// The window's Direct3D device, for textures drawn with `Painter::video` (made on it, or shared). Another one after a
    /// lost device: `device_epoch` counts them.
    pub fn d3d(&self) -> Option<&windows::Win32::Graphics::Direct3D11::ID3D11Device> { self.d3d.as_ref() }
    pub fn device_epoch(&self) -> u64 { self.device_epoch }
    /// After the language changed: directions and words follow.
    pub fn language_changed(&mut self) { self.rtl = rune_core::text::rtl(); self.fonts.clear(); self.again = true; }
    pub(crate) fn unsettled(&mut self) { self.settled = false; }

    /// The accessible name and kind of the widget written last.
    pub fn name(&mut self, id: Id, name: &str, role: Role) {
        if let Some(n) = self.tree.nodes.iter_mut().rev().find(|n| n.id == id) { n.name = Some(name.into()); n.role = role; }
    }
}
const TIP: f64 = 0.45;
