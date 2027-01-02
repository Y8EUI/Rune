//! The timeline: names beside the lanes, the ruler, the clip's parts with their pictures and sound, and a bar for everything laid
//! over it. Only what shows is drawn, and drawn only when something changed.
use super::lanes::*;
use super::library::{self, Drag};
use super::state::{EditorState, Mode, Place, Tool};
use super::names;
use rune_core::edit::dsp::Peaks;
use rune_core::edit::{Family, Id, Item, Look, Project, Prop, SoundKind, Transition, What, lim, snap, snap_delta};
use rune_core::text::t;
use rune_uikit::{Color, Cursor, Mods, Painter, Path, Rect, Response, Sense, Text, TextField, Ui, Vec2, lay, rect, vec2, vk};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// How near the pointer grabs an edge, a cut, a key.
const GRIP: f32 = 7.0;
const SNAP: f32 = 7.0;
const NAMES: f32 = 208.0;
const SWITCH: f32 = 26.0;

/// Where a dragged bar lands besides its own track.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Land { Own, On(usize), Above, Under }
enum Grab {
    /// The playhead follows the pointer; it plays on after when it was playing.
    Seek { was: bool },
    /// Along or down, by the scroll bars.
    Along { from: f64, x: f32 }, Down { from: f32, y: f32 },
    Bars { base: Arc<Project>, ids: Vec<Id>, at: f64, row: usize, land: Land, slid: bool, next: Option<Project>, alone: bool },
    Edge { base: Arc<Project>, ids: Vec<Id>, start: bool, off: f64, next: Option<Project> },
    PartEdge { base: Arc<Project>, part: usize, start: bool, at: f64, scale: f64 },
    Part { part: usize, to: usize },
    Key { base: Arc<Project>, id: Id, at: f64, now: f64 },
    Fade { base: Arc<Project>, id: Id, out: bool },
    Marker { base: Arc<Project>, at: f64 },
    /// From a place in the content; what was chosen before (Ctrl or Shift).
    Box { from: Vec2, before: Vec<Id> },
    Track { id: Id, from: usize, to: usize },
}
/// What lies under a place in the lanes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot { Ruler, Marker(f64), Cut(usize), PartEdge(usize, bool), Part(usize), Own(usize, f64), Key(f64), Fade(bool), Bar(Id, Option<bool>), Room(usize), Nothing }

#[derive(Default)]
pub struct State {
    /// 1 (or less): the whole edit fits.
    zoom: f64,
    scroll: f64,
    down: f32,
    /// The clip's own sound tracks show under it.
    pub open: bool,
    rows: Rows,
    grab: Option<Grab>,
    /// See [`Scale::slip`].
    slip: f64,
    /// A cut edge was let go: from this scale and this offset the lanes glide to where they belong, since when, how far.
    rest: Option<(f64, f64, f64, f64)>,
    guide: Option<f64>,
    boxed: Option<Rect>,
    /// A track's name being typed; true: the field has had the keyboard.
    naming: Option<(Id, String, bool)>,
    menu: Option<(Spot, f64)>,
    /// What is chosen, to look up.
    chosen: HashSet<Id>,
    waves: HashMap<u64, (Option<Path>, u64)>,
    tick: u64,
    lane: Rect,
    asked: Option<Ask>,
}
/// What the toolbar and the keys ask of it before it is drawn.
#[derive(Clone, Copy)]
enum Ask { Zoom(f64), ZoomTo(f64), Fit, Follow }

impl State {
    pub fn zoom_by(&mut self, k: f64) { self.asked = Some(Ask::Zoom(k)); }
    pub fn fit(&mut self) { self.asked = Some(Ask::Fit); }
    /// The playhead was moved by a key: it comes into sight.
    pub fn follow(&mut self) { self.asked = self.asked.or(Some(Ask::Follow)); }
    /// The clip's own sound tracks, opened and in sight.
    pub fn show_tracks(&mut self) { self.open = true; self.down = f32::MAX; }
    /// 0..1 for the slider: each step of it magnifies as much.
    pub fn zoom_step(&self, st: &EditorState) -> f32 { (self.zoom.max(1.).ln() / most_zoom(st, self.lane.w).ln()) as f32 }
    pub fn zoom_to_step(&mut self, st: &EditorState, k: f32) { self.asked = Some(Ask::ZoomTo(most_zoom(st, self.lane.w).powf(k as f64))); }
    /// A row's top under the ruler, scrolled. The clip's own row never leaves: it waits at the edge the others go past.
    fn top(&self, row: usize, view: f32) -> f32 {
        let r = &self.rows.all[row];
        if row == self.rows.video { (r.y - self.down).clamp(0., (view - r.h).max(0.)) } else { r.y - self.down }
    }
    /// How tall Simple's timeline wants to be.
    pub fn simple_height(&self) -> f32 { self.rows.simple_height() }
    /// Ctrl and the wheel: the time under the pointer stays under it.
    pub(super) fn zoom_at(&mut self, x: f32, notches: f32, most: f64) {
        let at = scale(self, self.lane.w).inside(x);
        self.zoom = lim(self.zoom.max(1.) * 1.25f64.powf(notches as f64), 1., most);
        self.scroll = PAD as f64 + at * scale(self, self.lane.w).per_second - x as f64;
    }
    /// Where an item's bar, or a part, stands in the window.
    #[cfg(test)]
    pub(super) fn place(&self, of: Result<Id, usize>) -> Rect {
        let s = scale(self, self.lane.w);
        let (row, a, b) = match of {
            Ok(id) => self.rows.all.iter().enumerate().find_map(|(n, r)| r.bars.iter().find(|b| b.id == id || b.set.contains(&id)).map(|b| (n, b.a, b.b))).unwrap(),
            Err(i) => (self.rows.video, self.rows.starts[i], self.rows.starts[i + 1]),
        };
        rect(self.lane.x + s.x(a), self.lane.y + RULER + self.top(row, self.lane.h - RULER) + 3., s.x(b) - s.x(a), self.rows.all[row].h - 6.)
    }
    #[cfg(test)]
    pub(super) fn ruler_at(&self, t: f64) -> Vec2 { vec2(self.lane.x + scale(self, self.lane.w).x(t), self.lane.y + RULER - 3.) }
    /// Something is being dragged on it.
    pub fn busy(&self) -> bool { self.grab.is_some() }
    fn look_up(&mut self, st: &EditorState) {
        if self.chosen.len() != st.chosen.items.len() || st.chosen.items.iter().any(|i| !self.chosen.contains(i)) { self.chosen = st.chosen.items.iter().copied().collect(); }
    }
    /// A shape made before; it stays while it is asked for.
    fn known(&mut self, key: u64) -> Option<Option<Path>> { let tick = self.tick; self.waves.get_mut(&key).map(|p| { p.1 = tick; p.0.clone() }) }
}
/// So near that a picture is 8 pixels wide.
fn most_zoom(st: &EditorState, wide: f32) -> f64 { let p = st.history.now(); (p.output() * p.fps() * 8. / (wide as f64 - 2. * PAD as f64).max(100.)).max(20.) }

pub fn show(ui: &mut Ui, st: &mut EditorState) {
    let mut tl = std::mem::take(&mut st.timeline);
    tl.tick += 1;
    let simple = st.memory.mode == Mode::Simple;
    let p = st.p();
    let view = (tl.lane.h - RULER).max(0.);
    tl.look_up(st);
    if !matches!(tl.grab, Some(Grab::Bars { .. } | Grab::Edge { .. } | Grab::Track { .. })) { tl.rows.make(&p, st.history.version, simple, tl.open, view); }
    tl.down = tl.down.clamp(0., (tl.rows.height - view).max(0.));
    ui.row(lay().fill(), |ui| {
        if !simple { heads(ui, st, &mut tl); }
        ui.ltr(|ui| lanes(ui, st, &mut tl));
    });
    let tick = tl.tick;
    tl.waves.retain(|_, w| w.1 + 30 > tick);
    st.timeline = tl;
}

// ---------------------------------------------------------------- the names

fn heads(ui: &mut Ui, st: &mut EditorState, tl: &mut State) {
    let p = st.p();
    let (line, seen) = (ui.theme.stroke, ui.theme.text2);
    ui.col(lay().w(NAMES).tall(), |ui| {
        ui.row(lay().h(RULER).pad_xy(14., 0.).gap(6.), |ui| { ui.icon("stack", 13., seen); ui.text(Text::new(t("editor.layers")).size(11.).semi().muted()); });
        let mut field = None;
        let r = ui.canvas(lay().grow().wide(), Sense::DRAG | Sense::MOVE | Sense::WHEEL, |q, r| {
            let size = q.size();
            q.fill(q.flip(rect(size.x - 1., -RULER, 1., size.y + RULER)), 0., line);
            // The video's row last: it lies over the ones that go past it.
            let order = (0..tl.rows.all.len()).filter(|n| *n != tl.rows.video).chain([tl.rows.video]);
            q.clip(q.rect(), 0., |q| for n in order {
                let row = &tl.rows.all[n];
                let y = tl.top(n, size.y);
                if y + row.h < 0. || y > size.y { continue; }
                if n == tl.rows.video && y != row.y - tl.down { let c = card(q.theme()); q.fill(rect(0., y - 1., size.x - 1., row.h + 1.), 0., c); }
                let over = r.hovered && r.local().y >= y && r.local().y < y + row.h;
                if let Some(f) = head(q, st, tl, &p, n, rect(0., y, size.x - 1., row.h), over, r) { field = Some(f); }
            });
        });
        if let Some(at) = field && let Some((id, mut name, begun)) = tl.naming.take() {
            // The name typed in place, over the one it had: Enter or a press elsewhere keeps it, Esc does not.
            let (mut done, mut had) = (false, begun);
            ui.col(lay().float(rune_uikit::Align::Start, rune_uikit::Align::Start).shift(at.x, RULER + at.y).size(at.w, at.h), |ui| {
                let f = TextField::new(&mut name).size(13.).max(40).show(ui);
                if f.focused { had = true; } else if !begun { ui.focus(f.id); ui.repaint(); }
                done = f.entered || begun && !f.focused;
            });
            if ui.take_key(vk::ESCAPE, Mods::NONE) {} else if !done { tl.naming = Some((id, name, had)); } else {
                let name = name.trim().to_string();
                if p.track(id).is_some_and(|t| names::track(&p, t) != name) { st.edit(|p| p.with_track(id, |t| t.name = (!name.is_empty()).then_some(name))); }
            }
        }
        head_pressed(ui, st, tl, &r);
    });
}
/// One row's name; gives the place of the name when it is being typed.
#[allow(clippy::too_many_arguments)]
fn head(q: &mut Painter, st: &EditorState, tl: &State, p: &Project, n: usize, b: Rect, over: bool, r: &Response) -> Option<Rect> {
    let t = q.theme().clone();
    let row = &tl.rows.all[n];
    let mid = b.y + b.h / 2.;
    let at = |q: &Painter, x: f32, w: f32, h: f32| q.flip(rect(x, mid - h / 2., w, h));
    let chosen = match row.kind {
        RowKind::Track(..) => !row.bars.is_empty() && tl.chosen.len() >= row.bars.len() && row.bars.iter().all(|b| tl.chosen.contains(&b.id)),
        RowKind::Video => !st.chosen.parts.is_empty() && st.chosen.parts.len() == p.parts.len(),
        RowKind::Own(k) => st.chosen.track == Some((k, None)),
        RowKind::Chips => false,
    };
    if chosen || over { let f = q.flip(rect(b.x + 6., b.y + 2., b.w - 12., b.h - 4.)); q.fill(f, 8., if chosen { t.timeline_chosen.fade(0.7) } else { t.hover_fill }); }
    q.fill(rect(b.x, b.bottom() - 1., b.w, 1.), 0., t.stroke.fade(0.55));
    let (name, icon, color, indent) = match row.kind {
        RowKind::Track(id, f) => (p.track(id).map(|t| names::track(p, t)).unwrap_or_default(), names::family_icon(f), row.bars.first().map_or(names::family_color(f), |b| names::color(&p.items[b.n])), 0.),
        RowKind::Own(k) => { let (n, i) = names::own_track(p, k); (n, i, names::SOUND, 14.) }
        _ => (t_("editor.row.video"), "film-strip", names::VIDEO, 0.),
    };
    if indent == 0. { let m = at(q, 12., 4., 16.); q.fill(m, 2., color); }
    let i = at(q, 25. + indent, 14., 14.);
    q.icon(icon, i, t.text2);
    let (track, mute) = match row.kind { RowKind::Track(id, _) => (p.track(id), None), RowKind::Own(k) => (None, Some(p.sound.levels.muted[k])), _ => (None, None) };
    let dim = track.is_some_and(|t| t.hidden || t.locked || t.muted) || mute == Some(true);
    let opens = row.kind == RowKind::Video && own_tracks(p) > 0;
    let room = at(q, 46. + indent, b.w - 46. - indent - if track.is_some() { 2. * SWITCH + 12. } else if mute.is_some() || opens { SWITCH + 12. } else { 10. }, b.h);
    let naming = matches!((&tl.naming, row.kind), (Some((id, ..)), RowKind::Track(x, _)) if *id == x);
    if !naming { q.text(room, Text::new(name).size(13.).color(if dim { t.text2 } else { t.text })); }
    let mut switch = |k: usize, icon: &str, set: bool| {
        let s = at(q, b.w - 6. - SWITCH * (k + 1) as f32, SWITCH, SWITCH);
        let lit = r.hovered && s.contains(r.local());
        if lit { q.fill(s.shrink(1.), 7., t.icon_hover); }
        q.icon(icon, s.shrink(5.5), if set || lit || over { t.text } else { t.text2.fade(0.75) });
    };
    if let Some(x) = track {
        switch(0, if x.locked { "lock" } else { "lock-open" }, x.locked);
        if x.family == Family::Sound { switch(1, if x.muted { "speaker-slash" } else { "speaker-high" }, x.muted) } else { switch(1, if x.hidden { "eye-slash" } else { "eye" }, x.hidden) }
    }
    // The clip's own sound tracks open under it.
    if opens { switch(0, if tl.open { "caret-down" } else { "caret-right" }, tl.open); }
    if let Some(m) = mute { switch(0, if m { "speaker-slash" } else { "speaker-high" }, m); }
    if let Some(Grab::Track { from, to, .. }) = tl.grab && to == n && from != to { q.fill(rect(b.x, if to > from { b.bottom() - 2. } else { b.y }, b.w, 2.5), 1., t.accent_text); }
    naming.then(|| rect(42. + indent, b.y + 1., b.w - 44. - 2. * SWITCH - 12., b.h - 2.))
}
/// The card's own colour as it stands over the window, for what must cover what scrolls under it.
pub(super) fn card(t: &rune_uikit::Theme) -> Color { t.panel.over(t.bg) }
fn t_(k: &str) -> String { t(k) }

fn head_pressed(ui: &mut Ui, st: &mut EditorState, tl: &mut State, r: &Response) {
    let p = st.p();
    let l = r.local();
    let x = if ui.rtl() { r.rect.w - l.x } else { l.x };
    let v = tl.rows.video;
    let vt = tl.top(v, r.rect.h);
    let row = if l.y >= vt && l.y < vt + tl.rows.all[v].h { Some(v) } else { tl.rows.at(l.y + tl.down) };
    if r.wheel.y != 0. { tl.down -= r.wheel.y * 48.; ui.repaint(); }
    let on = |k: usize| { let a = r.rect.w - 7. - SWITCH * (k + 1) as f32; x >= a && x < a + SWITCH };
    if r.hovered && let Some(n) = row {
        let sound = matches!(tl.rows.all[n].kind, RowKind::Track(_, Family::Sound) | RowKind::Own(_));
        match tl.rows.all[n].kind {
            RowKind::Track(..) if on(0) => ui.tip(r, t("editor.track.lock")),
            RowKind::Track(..) if on(1) => ui.tip(r, t(if sound { "editor.track.mute" } else { "editor.track.eye" })),
            RowKind::Own(_) if on(0) => ui.tip(r, t("editor.track.mute")),
            RowKind::Video if on(0) && own_tracks(&p) > 0 => ui.tip(r, t("editor.clipSound")),
            _ => {}
        }
    }
    if r.pressed && let Some(n) = row {
        let add = ui.mods().ctrl || ui.mods().shift;
        match tl.rows.all[n].kind {
            RowKind::Track(id, family) => {
                if on(0) { return st.edit(|p| p.with_track(id, |t| t.locked = !t.locked)); }
                if on(1) { return st.edit(|p| p.with_track(id, |t| if family == Family::Sound { t.muted = !t.muted } else { t.hidden = !t.hidden })); }
                if p.track(id).is_some_and(|t| t.locked) { return; }
                let mut items: Vec<Id> = tl.rows.all[n].bars.iter().map(|b| b.id).collect();
                if add { let mut all = st.chosen.items.clone(); all.retain(|i| !items.contains(i)); all.extend(items); items = all; }
                st.choose_items(items);
                if family != Family::Sound { tl.grab = Some(Grab::Track { id, from: n, to: n }); }
            }
            RowKind::Video if on(0) && own_tracks(&p) > 0 => {
                tl.open = !tl.open;
                // Its tracks open under it: they come into sight.
                if tl.open { tl.down = tl.rows.all[tl.rows.video].y; }
            }
            RowKind::Video => st.choose_all_parts(),
            RowKind::Own(k) if on(0) => st.edit(|p| { let mut p = p.clone(); p.sound.levels.muted[k] = !p.sound.levels.muted[k]; p }),
            RowKind::Own(k) => st.choose_track(k, None),
            RowKind::Chips => {}
        }
        ui.repaint();
    }
    if r.double_clicked && let Some(n) = row && let RowKind::Track(id, _) = tl.rows.all[n].kind && !on(0) && !on(1) {
        tl.naming = p.track(id).map(|t| (id, names::track(&p, t), false));
        tl.grab = None;
        ui.repaint();
    }
    if let Some(Grab::Track { id, from, to }) = &mut tl.grab {
        if r.dragged && let Some(n) = tl.rows.at((l.y + tl.down).max(0.)) { *to = n.min(tl.rows.video.saturating_sub(1)); }
        if !r.down {
            let (id, from, to) = (*id, *from, *to);
            tl.grab = None;
            if from != to && r.drag_ended && let RowKind::Track(onto, _) = tl.rows.all[to].kind && let Some(place) = p.tracks.iter().position(|t| t.id == onto) { st.edit(|p| p.reordered(id, place)); }
        }
    }
}

// ---------------------------------------------------------------- the lanes

struct Lane<'a> { st: &'a mut EditorState, tl: &'a mut State, p: Arc<Project>, s: Scale, size: Vec2, simple: bool }

fn scale(tl: &State, wide: f32) -> Scale {
    let total = tl.rows.total().max(1e-3);
    let fit = (wide as f64 - 2. * PAD as f64).max(1.) / total;
    let per_second = if let Some(Grab::PartEdge { scale, .. }) = &tl.grab { *scale } else { fit * tl.zoom.max(1.) };
    let mut s = Scale { per_second, scroll: tl.scroll, slip: 0., wide, total };
    // While an edge is held nothing but it moves: what is shorter now does not pull the rest along.
    if matches!(tl.grab, Some(Grab::PartEdge { .. })) { s.slip = tl.slip; return s; }
    s.scroll = lim(s.scroll, 0., s.most());
    if let Some((scale, off, _, k)) = tl.rest {
        s.per_second = scale + (s.per_second - scale) * k;
        s.slip = (s.scroll - off) * (1. - k);
    }
    s
}

fn lanes(ui: &mut Ui, st: &mut EditorState, tl: &mut State) {
    let simple = st.memory.mode == Mode::Simple;
    let id = ui.id();
    let r = ui.respond(id, Sense::DRAG | Sense::MOVE | Sense::WHEEL | Sense::FILES | Sense::DROP);
    let size = r.rect.size();
    if r.rect != tl.lane && size.x > 0. { if size != tl.lane.size() { ui.repaint(); } tl.lane = r.rect; }
    if size.x > 0. && tl.rows.total() > 0. {
        if let Some((.., since, k)) = &mut tl.rest {
            let u = lim((ui.time() - *since) / 0.24, 0., 1.);
            *k = if rune_win::animations() { 1. - (1. - u).powi(3) } else { 1. };
            if *k >= 1. || r.pressed { tl.rest = None; } else { ui.repaint(); }
        }
        asked(st, tl, size.x);
        wheel(ui, st, tl, &r);
        let p = st.p();
        let s = scale(tl, size.x);
        tl.scroll = s.scroll;
        let mut l = Lane { st, tl, p, s, size, simple };
        l.pressed(ui, &r);
        l.dragged(ui, &r);
        l.dropped(ui, &r);
        l.p = l.st.p();
        l.tl.look_up(l.st);
        if !matches!(l.tl.grab, Some(Grab::Bars { .. } | Grab::Edge { .. } | Grab::Track { .. })) { l.tl.rows.make(&l.p, l.st.history.version, simple, l.tl.open, (size.y - RULER).max(0.)); }
        if l.st.playing && l.tl.grab.is_none() { follow(l.st, l.tl, size.x); }
        l.s = scale(l.tl, size.x);
        if r.hovered && !r.down { let c = l.cursor(r.local()); ui.cursor(c); } else if r.down { ui.cursor(l.held()); }
    }
    let carried = ui.drag_over::<Drag>(&r) || ui.files_over(&r);
    ui.canvas_id(id, lay().grow().tall(), Sense::DRAG | Sense::MOVE | Sense::WHEEL | Sense::FILES | Sense::DROP, |q, r| {
        if st.history.now().output() <= 0. { return; }
        let p = st.p();
        let s = scale(tl, q.size().x);
        let mut l = Lane { size: q.size(), st, tl, p, s, simple };
        l.paint(q, r, carried);
    });
    menu(ui, st, tl, &r);
}

/// What the toolbar and the keys asked for.
fn asked(st: &EditorState, tl: &mut State, wide: f32) {
    let Some(a) = tl.asked.take() else { return };
    let before = scale(tl, wide);
    let zoom = |tl: &mut State, to: f64| {
        // Round the playhead when it shows, else round the middle.
        let x = before.x(st.playhead);
        let x = if (0. ..=wide).contains(&x) { x } else { wide / 2. };
        let at = before.t(x);
        tl.zoom = lim(to, 1., most_zoom(st, wide));
        let now = scale(tl, wide);
        tl.scroll = PAD as f64 + at * now.per_second - x as f64;
    };
    match a {
        Ask::Zoom(k) => { let to = tl.zoom.max(1.) * k; zoom(tl, to) }
        Ask::ZoomTo(z) => zoom(tl, z),
        Ask::Fit => (tl.zoom, tl.scroll) = (1., 0.),
        Ask::Follow => follow(st, tl, wide),
    }
}
fn follow(st: &EditorState, tl: &mut State, wide: f32) {
    let s = scale(tl, wide);
    let x = s.x(st.playhead);
    if x > wide - 8. { tl.scroll = s.scroll + x as f64 - wide as f64 * 0.1; } else if x < 0. { tl.scroll = s.scroll + x as f64 - wide as f64 * 0.1; }
}
fn wheel(ui: &mut Ui, st: &EditorState, tl: &mut State, r: &Response) {
    if r.wheel == Vec2::ZERO { return; }
    let s = scale(tl, r.rect.w);
    let tall = tl.rows.height > r.rect.h - RULER + 0.5;
    if ui.mods().ctrl {
        tl.zoom_at(r.local().x, r.wheel.y, most_zoom(st, r.rect.w));
    } else if r.wheel.x != 0. { tl.scroll = s.scroll - r.wheel.x as f64 * 60.; }
    else if tall && r.local().y > RULER { tl.down -= r.wheel.y * 48.; }
    else { tl.scroll = s.scroll - r.wheel.y as f64 * 60.; }
    tl.down = tl.down.clamp(0., (tl.rows.height - (r.rect.h - RULER)).max(0.));
    ui.repaint();
}

impl Lane<'_> {
    /// A row's top in the box. Simple's parts stay under the ruler while its chips scroll.
    fn top(&self, row: usize) -> f32 { RULER + self.tl.top(row, self.size.y - RULER) }
    fn row(&self, y: f32) -> Option<usize> {
        if y < RULER { return None; }
        let v = self.tl.rows.video;
        if y >= self.top(v) && y < self.top(v) + self.tl.rows.all[v].h { return Some(v); }
        self.tl.rows.at(y - RULER + self.tl.down)
    }
    fn part_box(&self, i: usize) -> Rect {
        let v = self.tl.rows.video;
        let (n, s) = (self.tl.rows.parts(), &self.tl.rows.starts);
        let half = if self.s.per_second * (s[i + 1] - s[i]) > 14. { PART_GAP / 2. } else { 0.5 };
        let (a, b) = (self.s.x(s[i]) + if i > 0 { half } else { 0. }, self.s.x(s[i + 1]) - if i + 1 < n { half } else { 0. });
        rect(a, self.top(v) + 3., (b - a).max(1.), self.tl.rows.all[v].h - 6.)
    }
    fn bar_box(&self, row: usize, a: f64, b: f64) -> Rect { let (x, y) = (self.s.x(a), self.s.x(b)); rect(x, self.top(row) + 3., (y - x).max(3.), self.tl.rows.all[row].h - 6.) }
    /// A bar's times as it is being dragged.
    fn times(&self, b: &Bar) -> (f64, f64) {
        let next = match &self.tl.grab { Some(Grab::Bars { next: Some(p), ids, .. } | Grab::Edge { next: Some(p), ids, .. }) if ids.contains(&b.id) => p, _ => return (b.a, b.b) };
        if b.set.len() > 1 {
            let all: Vec<_> = b.set.iter().filter_map(|i| next.item(*i).and_then(|i| next.bar_on(i, &self.tl.rows.starts))).collect();
            return all.iter().fold((f64::MAX, 0.), |a: (f64, f64), b| (a.0.min(b.0), a.1.max(b.1)));
        }
        next.item(b.id).and_then(|i| next.bar_on(i, &self.tl.rows.starts)).unwrap_or((b.a, b.b))
    }
    fn is_chosen(&self, b: &Bar) -> bool { if b.set.len() > 1 { b.set.iter().all(|i| self.tl.chosen.contains(i)) } else { self.tl.chosen.contains(&b.id) } }
    fn along_bar(&self) -> Option<Rect> {
        let most = self.s.most();
        if most <= 0.5 { return None; }
        let long = (self.size.x as f64 * self.size.x as f64 / self.s.content()).max(32.) as f32;
        Some(rect((self.size.x - long) * (self.s.scroll / most) as f32, self.size.y - 8., long, 5.))
    }
    fn down_bar(&self) -> Option<Rect> {
        let top = RULER + if self.simple { self.tl.rows.all[self.tl.rows.video].h } else { 0. };
        let (view, all) = (self.size.y - top, self.tl.rows.height - (top - RULER));
        if all <= view + 0.5 { return None; }
        let long = (view * view / all).max(24.);
        Some(rect(self.size.x - 7., top + (view - long) * self.tl.down / (all - view), 5., long))
    }
    /// The one chosen item's bar, for its keys and fades.
    fn one(&self) -> Option<(usize, &Bar, Arc<Item>)> {
        if self.simple { return None; }
        let i = self.st.one()?;
        self.tl.rows.all.iter().enumerate().find_map(|(n, r)| r.bars.iter().find(|b| b.id == i.id).map(|b| (n, b))).map(|(n, b)| (n, b, i))
    }
    /// The moments the item has keys at, in edit seconds and seconds after its start.
    fn keys(&self, i: &Item) -> Vec<(f64, f64)> {
        let mut v: Vec<f64> = i.keys.iter().map(|k| k.at).collect();
        v.dedup_by(|a, b| (*a - *b).abs() < rune_core::edit::KEY_NEAR);
        v.into_iter().filter(|k| *k >= -1e-6 && *k <= i.length() + 1e-6).map(|k| (if i.is_sound() { i.start + k } else { self.p.to_output(i.start + k) }, k)).collect()
    }
    fn fades(i: &Item) -> Option<(f64, f64)> { match &i.what { What::Sound(s) => Some((s.fade_in, s.fade_out)), What::Video(v) if v.has_sound => Some((v.fade_in, v.fade_out)), _ => None } }
    fn fade_dots(&self, b: &Bar, row: usize, i: &Item) -> Option<[Vec2; 2]> {
        let (rise, fall) = Self::fades(i)?;
        let (a, z) = self.times(b);
        let r = self.bar_box(row, a, z);
        if r.w < 40. { return None; }
        let k = r.w as f64 / (z - a).max(1e-6);
        Some([vec2(r.x + (rise * k) as f32, r.y + 1.), vec2(r.right() - (fall * k) as f32, r.y + 1.)])
    }

    fn spot(&self, at: Vec2) -> Spot {
        let near = |x: f32, d: f32| (at.x - x).abs() <= d;
        if at.y < RULER {
            let m = self.p.markers.iter().filter(|m| !self.simple && self.p.part_holding(**m).is_some()).map(|m| (*m, (self.s.x(self.p.to_output(*m)) - at.x).abs())).filter(|m| m.1 <= 7. && at.y < 13.).min_by(|a, b| a.1.total_cmp(&b.1));
            return m.map_or(Spot::Ruler, |m| Spot::Marker(m.0));
        }
        let Some(row) = self.row(at.y) else { return Spot::Nothing };
        if row == self.tl.rows.video {
            let time = self.s.t(at.x);
            let Some(i) = self.tl.rows.part_at(lim(time, 0., self.s.total)) else { return Spot::Nothing };
            if at.x > self.s.x(self.s.total) + 4. || at.x < self.s.x(0.) - 4. { return Spot::Nothing; }
            for cut in [i.checked_sub(1), (i + 1 < self.tl.rows.parts()).then_some(i)].into_iter().flatten() {
                let shows = self.p.parts[cut].transition != Transition::None || self.st.tool == Tool::Transitions;
                if shows && near(self.s.x(self.tl.rows.starts[cut + 1]), 10.) { return Spot::Cut(cut); }
            }
            let b = self.part_box(i);
            let reach = GRIP.min(b.w / 3.);
            if at.x - b.x <= reach { return Spot::PartEdge(i, true); }
            if b.right() - at.x <= reach { return Spot::PartEdge(i, false); }
            return Spot::Part(i);
        }
        if let RowKind::Own(k) = self.tl.rows.all[row].kind { let time = self.s.inside(at.x); return self.p.to_source(time).map_or(Spot::Nothing, |s| Spot::Own(k, s)); }
        if let Some((n, b, i)) = self.one() && n == row {
            let r = self.bar_box(n, b.a, b.b);
            if let Some(k) = self.keys(&i).into_iter().find(|k| near(self.s.x(k.0), 6.) && at.y > r.bottom() - 13.) { return Spot::Key(k.1); }
            if let Some(d) = self.fade_dots(b, n, &i) && at.y < r.y + 10. { for (n, d) in d.into_iter().enumerate() { if near(d.x, 6.) { return Spot::Fade(n == 1); } } }
        }
        let reach = GRIP as f64 / self.s.per_second;
        let time = self.s.t(at.x);
        let hit = self.tl.rows.shown(row, time - reach, time + reach).iter().filter_map(|b| {
            let r = self.bar_box(row, b.a, b.b);
            let inside = at.x >= r.x - 3. && at.x <= r.right() + 3.;
            inside.then(|| {
                let grip = GRIP.min(r.w / 3.);
                let edge = if b.set.len() > 1 { None } else if at.x - r.x <= grip { Some(true) } else if r.right() - at.x <= grip { Some(false) } else { None };
                (b, edge, (r.center().x - at.x).abs() - r.w / 2.)
            })
        }).min_by(|a, b| a.2.total_cmp(&b.2));
        hit.map_or(Spot::Room(row), |(b, e, _)| Spot::Bar(b.id, e))
    }
    fn cursor(&self, at: Vec2) -> Cursor {
        if self.along_bar().is_some_and(|b| b.grow(3.).contains(at)) || self.down_bar().is_some_and(|b| b.grow(3.).contains(at)) { return Cursor::Arrow; }
        match self.spot(at) {
            Spot::PartEdge(..) | Spot::Bar(_, Some(_)) | Spot::Key(_) | Spot::Fade(_) | Spot::Marker(_) => Cursor::SizeX,
            Spot::Bar(id, None) if self.p.item(id).is_some_and(|i| !self.p.is_locked(i)) => Cursor::SizeAll,
            _ => Cursor::Arrow,
        }
    }
    fn held(&self) -> Cursor {
        match self.tl.grab { Some(Grab::Bars { .. } | Grab::Part { .. }) => Cursor::SizeAll, Some(Grab::Edge { .. } | Grab::PartEdge { .. } | Grab::Key { .. } | Grab::Fade { .. } | Grab::Marker { .. }) => Cursor::SizeX, _ => Cursor::Arrow }
    }
    fn unit(&self, id: Id) -> Vec<Id> {
        if !self.simple { return vec![id]; }
        self.tl.rows.all.iter().flat_map(|r| &r.bars).find(|b| b.set.contains(&id)).map_or(vec![id], |b| b.set.clone())
    }

    // ------------------------------------------------------------ the hand

    fn pressed(&mut self, ui: &mut Ui, r: &Response) {
        let at = r.local();
        if r.right_clicked {
            let spot = self.spot(at);
            match spot {
                Spot::Bar(id, _) if !self.st.chosen.items.contains(&id) => { let u = self.unit(id); self.st.choose_items(u); }
                Spot::Part(i) | Spot::PartEdge(i, _) if !self.st.chosen.parts.contains(&i) => self.st.choose_part(i, false),
                Spot::Marker(m) => { self.st.clear_choice(); self.st.chosen.marker = Some(m); }
                _ => {}
            }
            self.tl.menu = Some((spot, self.s.inside(at.x)));
        }
        if !r.pressed { return; }
        let m = ui.mods();
        let (ctrl, shift) = (m.ctrl, m.shift);
        let time = self.s.inside(at.x);
        super::text_edit::stop(self.st);
        if let Some(b) = self.along_bar() && b.grow(4.).contains(at) { self.tl.grab = Some(Grab::Along { from: self.s.scroll, x: at.x }); return; }
        if let Some(b) = self.down_bar() && b.grow(3.).contains(at) { self.tl.grab = Some(Grab::Down { from: self.tl.down, y: at.y }); return; }
        let spot = self.spot(at);
        let base = self.p.clone();
        self.tl.grab = match spot {
            Spot::Ruler | Spot::Nothing => { if spot == Spot::Nothing && !ctrl && !shift { self.st.clear_choice(); } Some(self.seek(time)) }
            Spot::Marker(m) => { self.st.clear_choice(); self.st.chosen.marker = Some(m); self.st.seek(base.to_output(m)); Some(Grab::Marker { base, at: m }) }
            Spot::Cut(c) => { self.st.choose_cut(c); None }
            Spot::PartEdge(i, start) if !ctrl && !shift => {
                self.st.choose_part(i, false);
                let s = &self.tl.rows.starts;
                let edge = if start { s[i] } else { s[i + 1] };
                self.st.seek(if start { edge } else { edge - 1. / base.fps() });
                self.tl.slip = 0.;
                Some(Grab::PartEdge { base, part: i, start, at: time, scale: self.s.per_second })
            }
            Spot::Part(i) | Spot::PartEdge(i, _) => {
                if shift { self.st.choose_part_range(i); None }
                // One chosen already is carried to another place among them.
                else if !ctrl && self.st.chosen.parts == [i] && self.tl.rows.parts() > 1 && at.y > RULER { self.st.seek(time); Some(Grab::Part { part: i, to: i }) }
                else {
                    self.st.choose_part(i, ctrl);
                    if ctrl { None } else { Some(self.seek(time)) }
                }
            }
            Spot::Own(k, s) => { self.st.choose_track(k, Some(s)); Some(self.seek(time)) }
            Spot::Key(k) => { let i = self.st.one(); i.map(|i| { let to = if i.is_sound() { i.start + k } else { base.to_output(i.start + k) }; self.st.seek(to); Grab::Key { base, id: i.id, at: k, now: k } }) }
            Spot::Fade(out) => self.st.chosen.items.first().map(|id| Grab::Fade { base, id: *id, out }),
            Spot::Bar(id, edge) => {
                if base.item(id).is_some_and(|i| base.is_locked(i)) { None } else {
                    let unit = self.unit(id);
                    let had = unit.iter().all(|i| self.st.chosen.items.contains(i));
                    if ctrl {
                        if unit.len() > 1 { let mut all = self.st.chosen.items.clone(); if had { all.retain(|i| !unit.contains(i)); } else { all.extend(&unit); } self.st.choose_items(all); } else { self.st.choose(id, true); }
                        None
                    } else if shift { if unit.len() > 1 { let mut all = self.st.chosen.items.clone(); all.extend(&unit); all.dedup(); self.st.choose_items(all); } else { self.st.choose_range(id); } None }
                    else {
                        // A press on one of the chosen drags them all; on another, that one alone.
                        if !had { if unit.len() > 1 { self.st.choose_items(unit) } else { self.st.choose(id, false) } }
                        let ids = self.st.chosen.items.clone();
                        let row = self.row(at.y).unwrap_or(0);
                        match edge {
                            Some(start) => {
                                let e = base.item(id).and_then(|i| base.bar(i)).map_or(time, |b| if start { b.0 } else { b.1 });
                                // The one under the hand leads: the others' edges move as much as its.
                                let mut ids = ids; ids.retain(|i| *i != id); ids.insert(0, id);
                                Some(Grab::Edge { base, ids, start, off: e - time, next: None })
                            }
                            None => { let alone = ids.len() == 1 && !self.simple; Some(Grab::Bars { base, ids, at: time, row, land: Land::Own, slid: false, next: None, alone }) }
                        }
                    }
                }
            }
            // Empty room: a drag chooses with a box, a click moves the playhead.
            Spot::Room(_) => Some(Grab::Box { from: vec2((at.x as f64 + self.s.scroll) as f32, at.y + self.tl.down), before: if ctrl || shift { self.st.chosen.items.clone() } else { vec![] } }),
        };
        ui.repaint();
    }
    fn seek(&mut self, to: f64) -> Grab {
        let was = self.st.playing;
        if was { self.st.pause(); }
        self.st.seek(to);
        Grab::Seek { was }
    }

    fn dragged(&mut self, ui: &mut Ui, r: &Response) {
        let Some(mut grab) = self.tl.grab.take() else { return };
        if matches!(grab, Grab::Track { .. }) { self.tl.grab = Some(grab); return; }
        let at = r.local();
        let over = !r.down;
        let time = self.s.inside(at.x);
        let snaps = self.st.memory.snap != ui.mods().alt;
        let near = SNAP as f64 / self.s.per_second;
        let head = self.st.playhead;
        self.tl.guide = None;
        // Held at a side, it goes on that way.
        if r.dragged && matches!(grab, Grab::Seek { .. } | Grab::Bars { .. } | Grab::Edge { .. } | Grab::Box { .. } | Grab::Marker { .. }) && self.s.most() > 0. {
            let by = if at.x < 16. { at.x - 16. } else if at.x > self.size.x - 16. { at.x - self.size.x + 16. } else { 0. };
            if by != 0. { self.tl.scroll = lim(self.s.scroll + by.clamp(-60., 60.) as f64 * 0.35, 0., self.s.most()); ui.repaint(); }
        }
        match &mut grab {
            Grab::Track { .. } => {}
            Grab::Seek { was } => {
                if r.down && (r.dragged || r.pressed) { if (time - self.st.playhead).abs() > 1e-9 { self.st.seek(time); } }
                if over && *was { self.st.play(); }
            }
            Grab::Along { from, x } => { let long = self.along_bar().map_or(1., |b| b.w); self.tl.scroll = lim(*from + (at.x - *x) as f64 * self.s.most() / (self.size.x - long).max(1.) as f64, 0., self.s.most()); }
            Grab::Down { from, y } => { let view = self.size.y - RULER; self.tl.down = (*from + (at.y - *y) * self.tl.rows.height / view.max(1.)).clamp(0., (self.tl.rows.height - view).max(0.)); }
            Grab::Bars { base, ids, at: from, row, land, slid, next, alone } => {
                if r.dragged {
                    let mut delta = self.s.t(at.x) - *from;
                    *slid |= (delta * self.s.per_second).abs() >= 4.;
                    if !*slid { delta = 0.; }
                    if snaps && *slid {
                        let own: Vec<f64> = { let s = base.starts(); ids.iter().filter_map(|i| base.item(*i).and_then(|i| base.bar_on(i, &s))).flat_map(|(a, b)| [a, b]).collect() };
                        let marks = base.snap_marks(ids, head);
                        let to = snap_delta(&own, delta, &marks, near);
                        if (to - delta).abs() > 1e-12 || own.iter().any(|e| (e + to - head).abs() < 1e-9) { self.tl.guide = own.iter().map(|e| e + to).find(|e| marks.iter().any(|m| (m - e).abs() < 1e-6)); }
                        delta = to;
                    }
                    // Kept apart while it is dragged: the rows stay as they were, the bars find their tracks when they land.
                    let mut p = (**base).clone();
                    if delta != 0. { let free = base.with_bars_moved_loose(ids, delta); p = free; }
                    *next = Some(p);
                    if *alone {
                        let family = self.row_family(*row);
                        let own: Vec<usize> = (0..self.tl.rows.all.len()).filter(|n| self.row_family(*n) == family).collect();
                        let to = if at.y < RULER { None } else { Some(self.tl.rows.at(at.y - RULER + self.tl.down).unwrap_or(self.tl.rows.all.len())) };
                        *land = match to {
                            Some(n) if n == *row => Land::Own,
                            Some(n) if own.contains(&n) => Land::On(n),
                            None => Land::Above,
                            Some(n) => if own.first().is_some_and(|f| n < *f) { Land::Above } else if own.last().is_some_and(|l| n > *l) { Land::Under } else { Land::Own },
                        };
                    }
                }
                if over {
                    if r.drag_ended && let Some(p) = next.take() {
                        let p = p.settled(ids);
                        let to = match *land {
                            Land::On(n) if let RowKind::Track(t, _) = self.tl.rows.all[n].kind => p.moved_to(ids[0], t),
                            Land::Above => p.moved_to_new(ids[0], true),
                            Land::Under => p.moved_to_new(ids[0], false),
                            _ => None,
                        };
                        let to = to.unwrap_or(p);
                        self.st.edit(|_| to);
                    } else if !r.drag_ended { self.st.seek(*from); if self.st.chosen.items.len() > 1 && let Spot::Bar(id, _) = self.spot(at) && r.clicked { let u = self.unit(id); self.st.choose_items(u); } }
                }
            }
            Grab::Edge { base, ids, start, off, next } => {
                if r.dragged {
                    let mut to = self.s.t(at.x) + *off;
                    if snaps { let s = snap(to, &base.snap_marks(ids, head), near); if s != to { self.tl.guide = Some(s); } to = s; }
                    *next = Some(base.with_bar_edges_loose(ids, *start, to));
                }
                if over && r.drag_ended && let Some(p) = next.take() { let p = p.settled(ids); self.st.edit(|_| p); }
            }
            Grab::PartEdge { base, part, start, at: from, .. } => {
                if r.dragged {
                    let edge = base.part_at_output(*part + !*start as usize);
                    let mut to = edge + self.s.t(at.x) + self.tl.slip / self.s.per_second - *from;
                    if snaps { let mut marks = base.snap_marks(&[], head); marks.retain(|m| (m - edge).abs() > 1e-9); let s = snap(to, &marks, near); if s != to { self.tl.guide = Some(if *start { edge } else { s }); } to = s; }
                    let (part, start) = (*part, *start);
                    let p = base.with_part_edge(part, start, to - edge);
                    let shown = p.part_at_output(part + !start as usize);
                    // Cut at its start, the start goes with the hand and the end stays; longer again, no further than there is room.
                    if start { let room = PAD as f64 + edge * self.s.per_second - self.s.scroll; self.tl.slip = ((base.output() - p.output()) * self.s.per_second).max((PAD as f64 - room).min(0.)); }
                    self.st.amend("part-edge", |_| p);
                    self.st.seek(if start { shown } else { shown - 1. / base.fps() });
                }
                if over { self.st.settle(); self.tl.rest = Some((self.s.per_second, self.s.scroll - self.tl.slip, ui.time(), 0.)); self.tl.slip = 0.; ui.repaint(); }
            }
            Grab::Part { part, to } => {
                if r.dragged {
                    let mids: Vec<f64> = (0..self.tl.rows.parts()).map(|i| (self.tl.rows.starts[i] + self.tl.rows.starts[i + 1]) / 2.).collect();
                    *to = mids.iter().filter(|m| **m < time).count();
                }
                if over && r.drag_ended {
                    let (from, to) = (*part, if *to > *part { *to - 1 } else { *to });
                    if self.st.try_edit(|p| p.part_moved(from, to)) { self.st.choose_part(to, false); }
                }
            }
            Grab::Key { base, id, at: from, now } => {
                if r.dragged && let Some(i) = base.item(*id) {
                    let s = if i.is_sound() { time } else { base.to_source(time).unwrap_or(i.start) };
                    let to = lim(s - i.start, 0., i.length());
                    let mut n = (**i).clone();
                    for k in n.keys.iter_mut().filter(|k| (k.at - *from).abs() <= rune_core::edit::KEY_NEAR) { k.at = to; }
                    n.keys.sort_by(|a, b| a.at.total_cmp(&b.at));
                    // Moved onto another key of its property, it takes that one's place.
                    let mut seen: Vec<(Prop, f64)> = vec![];
                    n.keys.retain(|k| { let twice = seen.iter().any(|s| s.0 == k.prop && (s.1 - k.at).abs() <= rune_core::edit::KEY_NEAR); seen.push((k.prop, k.at)); !twice });
                    *now = to;
                    self.st.amend("key", |_| base.with(n));
                }
                if over { self.st.settle(); if r.drag_ended && let Some(i) = base.item(*id) { let to = if i.is_sound() { i.start + *now } else { base.to_output(i.start + *now) }; self.st.seek(to); } }
            }
            Grab::Fade { base, id, out } => {
                if r.dragged && let Some(i) = base.item(*id) && let Some((a, b)) = base.bar(i) && let Some((rise, fall)) = Self::fades(i) {
                    let n = if *out { i.faded(rise, lim(b - time, 0., b - a)) } else { i.faded(lim(time - a, 0., b - a), fall) };
                    self.st.amend("fade", |_| base.with(n));
                }
                if over { self.st.settle(); }
            }
            Grab::Marker { base, at: from } => {
                if r.dragged {
                    let mut to = time;
                    if snaps { let mut m = base.starts(); m.push(head); let s = snap(to, &m, near); if s != to { self.tl.guide = Some(s); } to = s; }
                    if let Some(s) = base.to_source(to) {
                        let mut p = (**base).clone();
                        p.markers.retain(|m| m != from && *m != s);
                        p.markers.push(s);
                        p.markers.sort_by(f64::total_cmp);
                        self.st.amend("marker", |_| p);
                        self.st.chosen.marker = Some(s);
                    }
                }
                if over { self.st.settle(); if r.drag_ended && let Some(m) = self.st.chosen.marker { let to = self.st.p().to_output(m); self.st.seek(to); } }
            }
            Grab::Box { from, before } => {
                if r.dragged {
                    let b = Rect::from_ends(*from, vec2((at.x as f64 + self.s.scroll) as f32, at.y + self.tl.down));
                    self.tl.boxed = Some(b);
                    let shown = rect((b.x as f64 - self.s.scroll) as f32, b.y - self.tl.down, b.w, b.h);
                    let mut ids = before.clone();
                    for n in 0..self.tl.rows.all.len() {
                        if n == self.tl.rows.video { continue; }
                        for x in self.tl.rows.shown(n, self.s.t(shown.x), self.s.t(shown.right())) {
                            let r = self.bar_box(n, x.a, x.b);
                            if !r.intersect(shown).is_empty() && !self.p.is_locked(&self.p.items[x.n]) { if x.set.len() > 1 { ids.extend(&x.set) } else { ids.push(x.id) } }
                        }
                    }
                    let mut seen = std::collections::HashSet::new();
                    ids.retain(|i| seen.insert(*i));
                    if ids != self.st.chosen.items { self.st.choose_items(ids); }
                }
                if over { self.tl.boxed = None; if !r.drag_ended { if before.is_empty() { self.st.clear_choice(); } self.st.seek(time); } }
            }
        }
        if !over { self.tl.grab = Some(grab); } else { self.tl.guide = None; ui.repaint(); }
    }
    fn row_family(&self, n: usize) -> Option<Family> { self.tl.rows.all.get(n).and_then(|r| if let RowKind::Track(_, f) = r.kind { Some(f) } else { None }) }

    fn dropped(&mut self, ui: &mut Ui, r: &Response) {
        let time = self.s.inside(r.local().x);
        if let Some(c) = ui.dropped::<Drag>(r) { library::drop(self.st, c, time, None); }
        if let Some(f) = ui.files_dropped(r) {
            // On the video's row, or in Simple, a video joins the clip; over it, it lies on the picture.
            let over = !self.simple && self.row(r.local().y).is_some_and(|n| n < self.tl.rows.video);
            self.st.add_files_at(f, if over { Place::Over } else { Place::End }, time);
        }
    }

    // ------------------------------------------------------------ the drawing

    fn paint(&mut self, q: &mut Painter, r: &Response, carried: bool) {
        let t = q.theme().clone();
        let (w, h) = (self.size.x, self.size.y);
        let (from, to) = (self.s.t(-60.), self.s.t(w + 60.));
        let label = self.head_label(q);
        self.ruler(q, label.0);
        let video = self.tl.rows.video;
        q.clip(rect(0., RULER, w, (h - RULER).max(0.)), 0., |q| {
            if !self.simple { for n in 0..self.tl.rows.all.len() { let y = self.top(n) + self.tl.rows.all[n].h - 1.; if y > RULER && y < h { q.fill(rect(0., y, w, 1.), 0., t.stroke.fade(0.55)); } } }
            if let Some(Grab::Bars { land, row, .. }) = &self.tl.grab { self.landing(q, *land, *row); }
            for n in 0..self.tl.rows.all.len() {
                let (y, rh) = (self.top(n), self.tl.rows.all[n].h);
                if n == video || y + rh < RULER || y > h { continue; }
                if let RowKind::Own(k) = self.tl.rows.all[n].kind { self.own(q, n, k, from, to); continue; }
                self.bars(q, n, from, to);
            }
            self.extras(q);
            let (y, rh) = (self.top(video), self.tl.rows.all[video].h);
            if self.simple || y != RULER + self.tl.rows.all[video].y - self.tl.down { q.fill(rect(0., y - 1., w, rh + 1.), 0., card(&t)); }
            if !self.simple { for y in [y - 1., y + rh - 1.] { q.fill(rect(0., y, w, 1.), 0., t.stroke.fade(0.55)); } }
            for i in self.tl.rows.parts_shown(from, to) { self.part(q, i); }
            self.cuts(q, from, to);
            if carried && r.over { let x = self.s.x(self.s.inside(r.local().x)); q.fill(rect(x - 1., RULER, 2., h - RULER), 1., t.accent_text); q.circle(vec2(x, RULER + 5.), 5., t.accent); }
            if let Some(b) = self.tl.boxed { let b = rect((b.x as f64 - self.s.scroll) as f32, b.y - self.tl.down, b.w, b.h); q.fill(b, 4., t.accent.fade(0.14)); q.stroke(b, 4., 1., t.accent_text); }
        });
        if let Some(g) = self.tl.guide { let x = self.s.x(g); let mut y = RULER; while y < h { q.fill(rect(x - 0.75, y, 1.5, 5.), 0., t.text); y += 9.; } }
        if let Some(b) = self.along_bar() { q.fill(b, 2.5, t.control_stroke.fade(0.7)); }
        if let Some(b) = self.down_bar() { q.fill(b, 2.5, t.control_stroke.fade(0.7)); }
        self.playhead(q, label);
    }
    fn head_label(&self, q: &mut Painter) -> (Rect, String) {
        let words = names::clock(self.st.playhead, true);
        let w = q.measure(Text::new(words.as_str()).size(11.).semi().mono()).x + 14.;
        let x = self.s.x(self.st.playhead);
        (rect((x - w / 2.).clamp(0., (self.size.x - w).max(0.)), 2., w, 18.), words)
    }
    fn playhead(&self, q: &mut Painter, (b, words): (Rect, String)) {
        let x = self.s.x(self.st.playhead);
        if x < -1. || x > self.size.x + 1. { return; }
        let t = q.theme().clone();
        q.fill(rect(x - 1., 18., 2., self.size.y - 18.), 1., t.accent_text);
        q.fill(b, 9., t.accent);
        q.text(b, Text::new(words).size(11.).semi().mono().center().color(t.on_accent).ltr());
        // A chosen marker under it still shows.
        if let Some(m) = self.st.chosen.marker { let mx = self.s.x(self.p.to_output(m)); if mx > b.x - 6. && mx < b.right() + 6. { flag(q, mx, b.bottom() + 1., t.accent_text); } }
    }
    fn ruler(&self, q: &mut Painter, bubble: Rect) {
        let t = q.theme().clone();
        let w = self.size.x;
        q.fill(rect(0., RULER - 1., w, 1.), 0., t.stroke);
        let step = ruler_step(self.s.per_second);
        let small = if step >= 60. { step / 6. } else { step / if step == 15. || step == 0.2 || step == 2. { 4. } else { 5. } };
        let frame = 1. / self.p.fps();
        // Near enough to tell pictures apart: a tick for each.
        let fine = if frame * self.s.per_second >= 6. { frame } else { small };
        let mut n = (self.s.inside(0.) / fine).floor();
        while n * fine <= self.s.total + 1e-9 {
            let x = self.s.x(n * fine);
            if x > w { break; }
            if fine * self.s.per_second >= 5. { q.fill(rect(x - 0.5, RULER - 5., 1., 4.), 0., t.control_stroke.fade(0.55)); }
            n += 1.;
        }
        let mut n = (self.s.inside(0.) / step).floor();
        while n * step <= self.s.total + 1e-9 {
            let x = self.s.x(n * step);
            if x > w { break; }
            q.fill(rect(x - 0.5, RULER - 8., 1., 7.), 0., t.control_stroke);
            let words = names::clock((n * step * 1000.).round() / 1000., step < 1.);
            let l = Text::new(words).size(11.5).mono().muted().ltr();
            let wide = q.measure(l.clone()).x;
            let b = rect(x + 4., 2., wide, 15.);
            if b.right() < w && b.intersect(bubble.grow(2.)).is_empty() { q.text(b, l); }
            n += 1.;
        }
        if !self.simple { for m in self.p.markers.iter().filter(|m| self.p.part_holding(**m).is_some()) {
            let x = self.s.x(self.p.to_output(*m));
            if x > -8. && x < w + 8. { flag(q, x, 1., if self.st.chosen.marker == Some(*m) { t.accent_text } else { t.text }); }
        } }
    }
    fn landing(&self, q: &mut Painter, land: Land, row: usize) {
        let t = q.theme().clone();
        let family = self.row_family(row);
        let mut own = (0..self.tl.rows.all.len()).filter(|n| self.row_family(*n) == family);
        let (first, last) = { let f = own.next(); (f, own.next_back().or(f)) };
        match land {
            Land::Own => {}
            Land::On(n) => q.fill(rect(0., self.top(n) + 1., self.size.x, self.tl.rows.all[n].h - 2.), 0., t.accent.fade(0.16)),
            Land::Above => if let Some(n) = first { q.fill(rect(0., self.top(n) - 1., self.size.x, 2.5), 1., t.accent_text) },
            Land::Under => if let Some(n) = last { q.fill(rect(0., self.top(n) + self.tl.rows.all[n].h - 1.5, self.size.x, 2.5), 1., t.accent_text) },
        }
    }

    /// The source second under a place of part `i`.
    fn source_in(&self, i: usize, x: f32) -> f64 {
        let k = &self.p.parts[i];
        let u = lim(self.s.t(x) - self.tl.rows.starts[i], 0., self.tl.rows.starts[i + 1] - self.tl.rows.starts[i]);
        if k.hold > 0. { return k.start; }
        let d = if let Some(r) = self.p.ramp_at(i) { r.source_at(u) } else if k.reversed { k.length() - u * k.speed } else { u * k.speed };
        lim(k.start + d, k.start, k.end)
    }
    fn part(&mut self, q: &mut Painter, i: usize) {
        let t = q.theme().clone();
        let b = self.part_box(i);
        if b.right() < 0. || b.x > self.size.x { return; }
        let chosen = self.st.chosen.parts.contains(&i);
        let all = self.whole_clip();
        let radius = 8f32.min(b.w / 2.);
        let p = self.p.clone();
        let k = &p.parts[i];
        let Some((file, from)) = p.file_of(i) else { return };
        let src = &p.sources[file];
        q.clip(b, radius, |q| {
            q.fill(b, 0., t.tile);
            // Pictures side by side, each its own place's; the nearest one read while it is made.
            let aspect = if src.width > 0 && src.height > 0 { (src.width as f32 / src.height as f32).clamp(0.4, 2.6) } else { 16. / 9. };
            let wave = !src.tracks.is_empty() && k.hold == 0. && !k.detached;
            let tall = b.h;
            let wide = tall * aspect;
            let slot = wide as f64 / self.s.per_second * k.speed;
            let fps = if src.fps > 1. { src.fps } else { 60. };
            // They lie on the file's own grid, not on the part's edge: a part cut at its start covers its first pictures, and the others stay.
            let per = self.s.per_second / k.speed;
            let plain = k.hold == 0. && p.ramp_at(i).is_none();
            let before = if !plain { 0. } else if k.reversed { from + src.seconds - k.end } else { k.start - from } * per;
            let left = b.x as f64 - before;
            let mut n = ((0f32.max(b.x) as f64 - left) / wide as f64).floor();
            let px = ((wide * q.scale()).ceil() as u32).next_multiple_of(32).min(256);
            while left + n * (wide as f64) < b.right().min(self.size.x) as f64 {
                let r = rect((left + n * wide as f64) as f32, b.y, wide, tall);
                // Its middle's picture, also while the edge lies over it: it is the same one until it is gone.
                let at = if plain { let t = (n + 0.5) * wide as f64 / per; lim(if k.reversed { src.seconds - t } else { t }, 0., (src.seconds - 0.05).max(0.)) } else { self.source_in(i, (r.x + wide / 2.).min(b.right() - 1.)) - from };
                let (at, exact) = if src.still { (0., false) } else if slot < 1. { ((at * fps).floor() / fps, true) } else { let step = 2f64.powf(slot.log2().floor()); ((at / step).floor() * step, false) };
                if let Some(img) = self.st.pictures.frame_or_near(&src.file, at, px, exact) { q.covered(&img, r, 0., 1.); }
                n += 1.;
            }
            if wave {
                let band = rect(b.x, b.bottom() - 17., b.w, 17.);
                q.fill(band, 0., rune_uikit::Fill::down(Color(0x20000000), Color(0xC0000000)));
                if let Some(peaks) = self.st.waves.get(&src.file, 0) { self.wave(q, &peaks, (&src.file, 0u32, i as u64, k.start.to_bits(), k.end.to_bits(), k.speed.to_bits(), k.reversed), band.x, band.right(), band.center().y + 1., 7., Color(0xA6FFFFFF), |s, x| s.source_in(i, x) - from); }
            }
            if chosen || all { q.fill(b, 0., t.on_video_accent.fade(0.2)); }
            let grip = if chosen { 9f32.min(b.w / 3.) } else { 0. };
            if chosen { for x in [b.x, b.right() - grip] { q.fill(rect(x, b.y, grip, b.h), 0., t.accent_text); q.fill(rect(x + grip / 2. - 1., b.center().y - 8., 2., 16.), 1., if t.light { Color::WHITE } else { t.player }); } }
            // What is special about it: its number, speed, stillness, look and sound.
            let y = b.y + if wave { 5. } else { (b.h - 17.) / 2. };
            let (mut left, end) = (b.x.max(0.) + 5. + grip, b.right().min(self.size.x) - 5. - grip);
            let mut badge = |q: &mut Painter, words: String, icon: &str| {
                let l = Text::new(words).size(11.).semi().color(Color::WHITE).ltr();
                let w = q.measure(l.clone()).x + 10. + if icon.is_empty() { 0. } else { 14. };
                if left + w > end { return; }
                q.fill(rect(left, y, w, 17.), 5., Color(0xB4000000));
                let mut x = left + 5.;
                if !icon.is_empty() { q.icon(icon, rect(x, y + 3., 11., 11.), Color::WHITE); x += 14.; }
                q.text(rect(x, y, w, 17.), l);
                left += w + 4.;
            };
            if self.p.parts.len() > 1 { badge(q, (i + 1).to_string(), ""); }
            if k.hold > 0. { badge(q, names::clock(k.hold, true), "snowflake"); }
            if (k.speed - 1.).abs() > 1e-9 { badge(q, format!("{}×", (k.speed * 100.).round() / 100.), "gauge"); }
            if k.reversed { badge(q, String::new(), "rewind"); }
            if k.zoom.is_some() { badge(q, String::new(), "magnifying-glass-plus"); }
            if let Some(l) = k.look.filter(|l| *l != Look::None) { badge(q, names::look(l), "palette"); }
            if k.detached { badge(q, String::new(), "speaker-slash"); }
            for n in 0..own_tracks(&self.p) { if (k.levels.heard(n) - 1.).abs() > 1e-9 { badge(q, format!("{}%", (k.levels.heard(n) * 100.).round()), names::own_track(&self.p, n).1); } }
        });
        q.stroke(b, radius, if chosen { 2. } else { 1. }, if chosen { t.accent_text } else { t.stroke_strong });
        if let Some(Grab::Part { part, to }) = self.tl.grab && part == i && to != part && to != part + 1 { let x = self.s.x(self.tl.rows.starts[to]); q.fill(rect(x - 1.5, b.y - 2., 3., b.h + 4.), 1.5, t.accent_text); }
    }
    /// Simple's open sheet changes every part: they are all tinted.
    fn whole_clip(&self) -> bool {
        use super::state::{Page, Tile};
        self.simple && self.st.page() == Page::Clip && matches!(self.st.tile, Some(Tile::Speed | Tile::Colours | Tile::Sound))
    }
    fn cuts(&self, q: &mut Painter, from: f64, to: f64) {
        let t = q.theme().clone();
        let v = self.tl.rows.video;
        let mid = self.top(v) + self.tl.rows.all[v].h / 2.;
        let n = self.tl.rows.parts();
        for i in self.tl.rows.parts_shown(from, to) {
            if i + 1 >= n { break; }
            let x = self.s.x(self.tl.rows.starts[i + 1]);
            let kind = self.p.parts[i].transition;
            if kind == Transition::None && self.st.tool != Tool::Transitions { continue; }
            let set = kind != Transition::None;
            if set {
                // How long the two parts meet.
                let half = (self.p.crossing(i) / 2. * self.s.per_second) as f32;
                q.fill(rect(x - half, self.top(v) + 3., 2. * half, 4.), 2., t.on_video);
            }
            let chosen = self.st.chosen.cut == Some(i);
            let c = vec2(x, mid);
            q.circle(c, 11., if set { t.on_video } else { t.player });
            q.ring(c, if chosen { 13. } else { 11. }, if chosen { 2.5 } else { 1.5 }, if chosen { t.on_video_accent } else { t.on_video });
            q.icon("intersect-three", Rect::around(c, 13., 13.), if set { t.player } else { t.on_video });
        }
    }
    /// One of the clip's own sound tracks, part by part, cut where it alone was cut.
    fn own(&mut self, q: &mut Painter, row: usize, track: usize, from: f64, to: f64) {
        let t = q.theme().clone();
        let (top, h) = (self.top(row) + 3., self.tl.rows.all[row].h - 6.);
        let p = self.p.clone();
        for i in self.tl.rows.parts_shown(from, to) {
            let k = &p.parts[i];
            if k.hold > 0. || k.detached { continue; }
            let Some((file, begin)) = p.file_of(i) else { continue };
            let src = &p.sources[file];
            if track >= src.own_tracks().len() { continue; }
            let stream = (src.own_tracks().start + track) as u32;
            let b = self.part_box(i);
            // Its cuts inside this part, as places.
            let mut cuts: Vec<f64> = self.p.track_splits.iter().filter(|s| s.0 == track && s.1 > k.start && s.1 < k.end).map(|s| self.p.to_output(s.1)).collect();
            cuts.push(self.tl.rows.starts[i]);
            cuts.push(self.tl.rows.starts[i + 1]);
            cuts.sort_by(f64::total_cmp);
            for w in cuts.windows(2) {
                let (x0, x1) = (self.s.x(w[0]).max(b.x), self.s.x(w[1]).min(b.right()));
                let piece = rect(x0 + if w[0] > cuts[0] { 1. } else { 0. }, top, (x1 - x0 - 1.).max(1.), h);
                if piece.right() < 0. || piece.x > self.size.x { continue; }
                let mid = self.p.to_source((w[0] + w[1]) / 2.).unwrap_or(k.start);
                let level = self.p.piece_level(track, mid) * self.p.sound.levels.heard(track) * k.levels.heard(track);
                let chosen = matches!(self.st.chosen.track, Some((n, at)) if n == track && at.is_none_or(|a| self.p.track_piece(track, a) == self.p.track_piece(track, mid)));
                q.fill(piece, 5., names::fill(&t, names::SOUND));
                if level > 0. { if let Some(peaks) = self.st.waves.get(&src.file, stream) { self.wave(q, &peaks, (&src.file, stream, i as u64, k.start.to_bits(), k.end.to_bits(), k.speed.to_bits(), w[0].to_bits()), piece.x, piece.right(), top + h / 2., (h / 2. - 1.) * level.min(1.3) as f32, (if t.light { names::SOUND.mix(Color::BLACK, 0.35) } else { names::SOUND }).fade(0.85), |s, x| s.source_in(i, x) - begin); } }
                else { stripes(q, piece, 5., t.bg.opaque().fade(0.5)); }
                q.stroke(piece, 5., if chosen { 2. } else { 1. }, if chosen { t.accent_text } else { names::SOUND.fade(0.4) });
            }
        }
    }
    /// A waveform between two places, as one shape kept while nothing about it changes.
    #[allow(clippy::too_many_arguments)]
    fn wave(&mut self, q: &mut Painter, peaks: &Peaks, key: impl std::hash::Hash, from: f32, to: f32, mid: f32, half: f32, c: Color, second: impl Fn(&Lane, f32) -> f64) {
        const STEP: f32 = 2.;
        // On the content's own grid: scrolled, the shape is the same one moved on. In pieces, so only new ones are made.
        const PIECE: f32 = 256.;
        let scroll = (self.s.scroll - self.s.slip) as f32;
        let (a, b) = ((from.max(0.) + scroll) / PIECE, (to.min(self.size.x) + scroll) / PIECE);
        if a >= b { return; }
        for n in a.floor() as i32..b.ceil() as i32 {
            let left = n as f32 * PIECE - scroll;
            let key = rune_uikit::Id::new((&key, n, self.s.per_second.to_bits(), half.to_bits(), (from + scroll).to_bits(), (to + scroll).to_bits(), scroll.fract().to_bits())).0;
            let path = if let Some(p) = self.tl.known(key) { p } else {
                let (mut up, mut down) = (vec![], vec![]);
                let mut x = 0.;
                while x <= PIECE {
                    let at = left + x;
                    if at >= from - 0.01 && at <= to + 0.01 {
                        let (s0, s1) = (second(self, at), second(self, at + STEP));
                        let v = (peaks.between(s0.min(s1), s0.max(s1).max(s0.min(s1) + 0.02)) * half).max(0.5);
                        up.push(vec2(x, -v));
                        down.push(vec2(x, v));
                    }
                    x += STEP;
                }
                down.reverse();
                up.extend(down);
                let p = if up.len() >= 4 { q.polygon(&up, true) } else { None };
                self.tl.waves.insert(key, (p.clone(), self.tl.tick));
                p
            };
            if let Some(p) = path { q.path(&p, vec2(left, mid), 1., c); }
        }
    }

    fn bars(&mut self, q: &mut Painter, row: usize, from: f64, to: f64) {
        let t = q.theme().clone();
        let dim = match self.tl.rows.all[row].kind { RowKind::Track(id, _) => self.p.track(id).is_some_and(|t| t.hidden || t.muted || t.locked), _ => false };
        let held: Vec<Id> = match &self.tl.grab { Some(Grab::Bars { ids, .. } | Grab::Edge { ids, .. }) => ids.clone(), _ => vec![] };
        let mut last = f32::MIN;
        let mut drawn: Vec<(Bar, Rect, bool)> = vec![];
        let rows = &self.tl.rows;
        // What is being dragged may come from out of sight: it is drawn wherever it is now, over the others.
        let carried = if held.is_empty() { &[][..] } else { &rows.all[row].bars[..] }.iter().filter(|b| held.contains(&b.id));
        for b in rows.shown(row, from, to).iter().filter(|b| !held.contains(&b.id)).chain(carried) {
            let (x, y) = self.times(b);
            let r = self.bar_box(row, x, y);
            if r.right() < 0. || r.x > self.size.x { continue; }
            let chosen = self.is_chosen(b);
            // Thousands of them zoomed out: one that would lie in the last one's pixel is not drawn.
            if !chosen && r.right() - last < 1.5 { continue; }
            last = r.right();
            let r = if let (Some(Grab::Bars { alone: true, land: Land::On(n), .. }), true) = (&self.tl.grab, held.contains(&b.id)) { rect(r.x, self.top(*n) + 3., r.w, r.h) } else { r };
            drawn.push((b.clone(), r, chosen));
        }
        for (b, r, chosen) in &drawn { if dim { q.fade(0.4, |q| self.bar(q, &t, b, *r, *chosen)); } else { self.bar(q, &t, b, *r, *chosen); } }
    }
    fn bar(&mut self, q: &mut Painter, t: &rune_uikit::Theme, b: &Bar, r: Rect, chosen: bool) {
        let item = match &self.tl.grab { Some(Grab::Edge { next: Some(p), .. }) => p.item(b.id).cloned(), _ => None }.or_else(|| self.p.item(b.id).cloned());
        let Some(item) = item else { return };
        let c = names::color(&item);
        let radius = (if self.simple { 8. } else { 6f32 }).min(r.w / 2.);
        q.fill(r, radius, names::fill(t, c));
        if r.w < 5. { if chosen { q.stroke(r.grow(1.), radius, 1.5, t.accent_text); } return; }
        if matches!(item.what, What::Blur(_)) { stripes(q, r, radius, t.bg.opaque().fade(0.45)); }
        let set = b.set.len() > 1;
        let grip = if chosen && !set { 4. } else { 0. };
        // Its picture at the start of a picture's or a video's bar.
        let mut left = r.x.max(0.) + 7. + grip;
        let end = r.right().min(self.size.x) - 6. - grip;
        let pic = match &item.what { What::Image(i) => Some((i.file.clone(), 0.)), What::Video(v) => Some((v.file.clone(), v.from)), _ => None };
        if let Some((f, at)) = pic && r.w > 44. {
            let s = rect(left - 2., r.y + 2., r.h - 4., r.h - 4.);
            if let Some(i) = self.st.pictures.frame(&f, at, 64, false) { if f.starts_with("kairos:") { q.image(&i, s.fit(i.aspect(), false), 0., 1.); } else { q.covered(&i, s, 4., 1.); } } else { q.icon(names::icon(&item), s.shrink(4.), c); }
            left = s.right() + 6.;
        } else if r.w >= 20. { q.icon(names::icon(&item), rect(left, r.center().y - 6.5, 13., 13.), if t.light { t.text } else { c }); left += 18.; }
        let name = if set { t_("editor.layer.captions") } else { names::item(&item) };
        let room = rect(left, r.y, end - left, r.h);
        let words = Text::new(name).size(12.5).semi().color(t.text);
        let mut told = left;
        if room.w > 12. { told = left + q.measure(words.clone()).x.min(room.w) + 8.; }
        // Its sound, after its name.
        let sound = match &item.what { What::Sound(s) => Some((s.file.clone(), s.stream, s.from, s.level)), What::Video(v) if v.has_sound && !v.muted => Some((v.file.clone(), 0, v.from, v.level)), _ => None };
        if let Some((f, stream, begin, level)) = sound && r.w > 24. && let Some(peaks) = self.st.waves.get(&f, stream) {
            let start = self.s.t(r.x);
            let key = (f, stream, begin.to_bits(), item.id, r.w.to_bits());
            let voice = matches!(&item.what, What::Sound(s) if s.kind == SoundKind::Voice);
            self.wave(q, &peaks, key, told.max(r.x), r.right() - grip, r.center().y, (r.h / 2. - 2.) * level.min(1.3) as f32, (if t.light { c.mix(Color::BLACK, 0.35) } else { c }).fade(if voice { 0.9 } else { 0.7 }), |s, x| begin + s.s.t(x) - start);
        }
        if let Some((rise, fall)) = Self::fades(&item) {
            let k = self.s.per_second;
            let shade = t.bg.opaque().fade(0.55);
            for (w, a, z) in [((rise * k) as f32, r.x, true), ((fall * k) as f32, r.right(), false)] {
                if w < 2. { continue; }
                let far = if z { a + w } else { a - w };
                let key = rune_uikit::Id::new(("fade", w.to_bits(), r.h.to_bits(), z)).0;
                let p = if let Some(p) = self.tl.known(key) { p } else {
                    let p = q.polygon(&[Vec2::ZERO, vec2(far - a, 0.), vec2(0., r.h)], true);
                    self.tl.waves.insert(key, (p.clone(), self.tl.tick));
                    p
                };
                if let Some(p) = p { q.path(&p, vec2(a, r.y), 1., shade); }
                q.line(vec2(a, r.bottom()), vec2(far, r.y), 1., c);
            }
        }
        if room.w > 12. { q.text(room, words); }
        // Simple shows no keys, blends or effects: a mark says they are there.
        if self.simple && r.w > 80. && (!item.keys.is_empty() || item.blend != rune_core::edit::Blend::Normal) { q.icon("stack", rect(end - 14., r.center().y - 6., 12., 12.), t.text2); }
        q.stroke(r, radius, 1., c.fade(0.55));
        if chosen {
            q.stroke(r.grow(1.), radius + 1., 2., t.accent_text);
            if !set { for x in [r.x, r.right() - 4.] { q.fill(rect(x, r.y + 1., 4., r.h - 2.), 2., t.accent_text); } }
        }
    }
    /// The chosen bar's keys and fade handles, over everything.
    fn extras(&self, q: &mut Painter) {
        let Some((row, b, i)) = self.one() else { return };
        if matches!(self.tl.grab, Some(Grab::Bars { .. } | Grab::Edge { .. })) { return; }
        let t = q.theme().clone();
        let r = self.bar_box(row, b.a, b.b);
        if r.y < RULER - 20. { return; }
        for (out, at) in self.keys(&i) {
            let c = vec2(self.s.x(out), r.bottom() - 4.);
            let on = (self.st.playhead - out).abs() < rune_core::edit::KEY_NEAR * 1.5 || matches!(self.tl.grab, Some(Grab::Key { now, .. }) if (now - at).abs() < 1e-9);
            let s = if on { 5.5 } else { 4.5 };
            let side = s * std::f32::consts::SQRT_2;
            q.turn(45., c, |q| { let d = Rect::around(c, side, side); q.fill(d.grow(1.), 1.5, t.panel_solid.opaque()); q.fill(d, 1., if on { t.accent_text } else { t.text }); });
        }
        if let Some(d) = self.fade_dots(b, row, &i) { for d in d { q.circle(d, 5., t.text); q.ring(d, 5., 1.5, names::color(&i)); } }
    }
}
/// A marker: a plate with a point under it.
fn flag(q: &mut Painter, x: f32, y: f32, c: Color) {
    q.fill(rect(x - 5.5, y, 11., 5.), 1.5, c);
    q.turn(45., vec2(x, y + 4.5), |q| q.fill(Rect::around(vec2(x, y + 4.5), 6.5, 6.5), 1., c));
}
fn stripes(q: &mut Painter, r: Rect, radius: f32, c: Color) {
    let seen = r.intersect(rect(-20., r.y, 8000., r.h));
    q.clip(r, radius, |q| {
        let mut x = r.x + ((seen.x - r.x) / 8.).floor() * 8. - r.h;
        while x < seen.right() { q.line(vec2(x, r.bottom() + 1.), vec2(x + r.h, r.y - 1.), 2., c); x += 8.; }
    });
}

// ---------------------------------------------------------------- the menu of a right click

fn menu(ui: &mut Ui, st: &mut EditorState, tl: &mut State, r: &Response) {
    let Some((spot, time)) = tl.menu else { return };
    // Cutting and freezing happen at the playhead; when it is somewhere else, where the menu was opened.
    let here = |st: &mut EditorState| {
        let p = st.p();
        let span = match spot { Spot::Part(i) | Spot::PartEdge(i, _) if i < p.parts.len() => { let s = p.starts(); Some((s[i], s[i + 1])) } Spot::Bar(id, _) => p.item(id).and_then(|i| p.bar(i)), _ => None };
        if span.is_some_and(|(a, b)| st.playhead <= a || st.playhead >= b) { st.seek(time); }
    };
    ui.context_menu(r, |m| match spot {
        Spot::Bar(..) | Spot::Key(_) | Spot::Fade(_) => {
            let one = st.one();
            if m.item_keys("scissors", &t("editor.split"), "S", true) { here(st); st.split(); }
            if m.item_keys("copy", &t("editor.menu.copy"), "Ctrl+C", true) { st.copy(); }
            if m.item_keys("copy", &t("keys.duplicate"), "Ctrl+D", true) { st.duplicate(); }
            if let Some(i) = &one && !i.is_sound() && st.memory.mode == Mode::Advanced {
                m.line();
                let id = i.id;
                if m.item("arrow-up", &t("editor.menu.above")) { st.try_edit(|p| p.moved_to_new(id, true)); }
                if m.item("arrow-down", &t("editor.menu.below")) { st.try_edit(|p| p.moved_to_new(id, false)); }
            }
            if let Some(i) = &one && !i.keys.is_empty() && m.item("x", &t("editor.menu.noKeys")) { let id = i.id; st.edit(|p| p.changed(id, |i| i.keys.clear())); }
            m.line();
            if m.danger("trash", &t("editor.delete")) { st.delete(false); }
        }
        Spot::Part(i) | Spot::PartEdge(i, _) => {
            let p = st.p();
            if m.item_keys("scissors", &t("editor.split"), "S", true) { here(st); st.split(); }
            if m.item("snowflake", &t("editor.part.freeze")) { here(st); st.freeze(); }
            if m.item("rewind", &t("editor.part.reverse")) { st.reverse(); }
            if let Some(k) = p.parts.get(i) && !p.sources.iter().all(|s| s.tracks.is_empty()) {
                let parts = st.chosen.parts.clone();
                if k.detached { if m.item("link", &t("editor.menu.attach")) { st.edit(|p| p.attach_sound(&parts)); } }
                else if m.item("waveform", &t("editor.menu.detach")) { let n = p.detach_sound(&parts); if n == *p { st.say(rune_uikit::Toast::new(t("editor.menu.detachNot"))); } else { st.edit(|_| n); } }
            }
            m.line();
            if p.parts.len() > 1 && i > 0 && m.item("arrow-left", &t("editor.menu.earlier")) && st.try_edit(|p| p.part_moved(i, i - 1)) { st.choose_part(i - 1, false); }
            if p.parts.len() > 1 && i + 1 < p.parts.len() && m.item("arrow-right", &t("editor.menu.later")) && st.try_edit(|p| p.part_moved(i, i + 1)) { st.choose_part(i + 1, false); }
            if p.parts.len() > 1 && m.item("check-square", &t("editor.selectAllParts")) { st.choose_all_parts(); }
            if st.can_delete() { m.line(); if m.danger("trash", &t("editor.delete")) { st.delete(true); } }
        }
        Spot::Own(k, s) => {
            if m.item_keys("scissors", &t("editor.split"), "S", true) && st.try_edit(|p| p.split_track(k, s)) { st.choose_track(k, Some(s)); }
            if m.item_keys("speaker-slash", &t("editor.track.mute"), "M", true) { st.choose_track(k, Some(s)); st.delete(false); }
        }
        Spot::Marker(_) => if m.danger("trash", &t("editor.delete")) { st.delete(false); },
        Spot::Cut(c) => if m.danger("trash", &t("editor.transition.none")) { st.edit(|p| p.with_transition(Some(c), Transition::None)); },
        _ => {
            if m.item_keys("copy", &t("editor.menu.paste"), "Ctrl+V", st.can_paste()) { st.seek(time); st.paste(); }
            if st.memory.mode == Mode::Advanced && m.item_keys("flag", &t("editor.marker.add"), "M", true) { st.seek(time); st.mark(); }
            if m.item_keys("check-square", &t("editor.menu.all"), "Ctrl+A", true) { st.choose_all(); }
            if m.item_keys("corners-out", &t("keys.fit"), "\\", true) { tl.fit(); }
        }
    });
}

// ---------------------------------------------------------------- a picture's layers

/// A screenshot has no time: what lies on it in one list, the top first.
pub fn layers(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let quiet = ui.theme.text2;
    ui.row(lay().h(44.).pad_xy(14., 0.).gap(7.), |ui| { ui.icon("stack", 14., quiet); ui.text(Text::new(t("editor.layers")).size(11.).semi().muted()); });
    let mut all: Vec<Arc<Item>> = vec![];
    for tr in &p.tracks { all.extend(p.items.iter().filter(|i| i.track == tr.id).rev().cloned()); }
    ui.scroll(lay().grow().pad_xy(6., 0.).gap(2.), |ui| for i in &all {
        ui.key(i.id, |ui| {
            let (lit, over, ink, line) = (ui.theme.accent_soft, ui.theme.hover_fill, ui.theme.text, names::color(i));
            let on = st.chosen.items.contains(&i.id);
            let Some(track) = p.track(i.track).cloned() else { return };
            let mut did = 0;
            let r = ui.sensed_row(lay().h(34.).pads(8., 0., 2., 0.).gap(7.).radius(9.), Sense::DRAG | Sense::FOCUS, |ui, r| {
                ui.under(|q| { let b = q.rect(); if on || r.hovered { q.fill(b, 9., if on { lit } else { over }); } });
                ui.icon(names::icon(i), 14., line);
                ui.text_in(Text::new(names::item(i)).size(13.).color(if track.hidden { quiet } else { ink }), lay().grow());
                if ui.icon_toggle(if track.hidden { "eye-slash" } else { "eye" }, &t("editor.track.eye"), 26., track.hidden).clicked { did = 1; }
                if ui.icon_toggle(if track.locked { "lock" } else { "lock-open" }, &t("editor.track.lock"), 26., track.locked).clicked { did = 2; }
            });
            match did { 1 => st.edit(|p| p.with_track(track.id, |t| t.hidden = !t.hidden)), 2 => st.edit(|p| p.with_track(track.id, |t| t.locked = !t.locked)), _ => {} }
            if r.clicked && !track.locked { let add = ui.mods().ctrl || ui.mods().shift; st.choose(i.id, add); }
        });
    });
}
