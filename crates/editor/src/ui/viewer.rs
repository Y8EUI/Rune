//! The picture: the player's newest frame, and on it what is chosen with its handles, the crop box and the zoom's area.
use super::library::{self, Drag};
use super::state::{EditorState, Mode, Place, Tool, View};
use rune_core::edit::{Corner, Frame, FrameKind, Id, Item, Matrix, Part, Point, Project, Prop, Rect as Share, What, cover, lim, resize, turned, zoom};
use rune_core::text::t;
use rune_uikit::{Align, Color, Cursor, Dropdown, Id as Name, Painter, Rect, Response, Sense, Text, Texture, Ui, Vec2, lay, rect, vec2};
use crate::render::Target;
use std::sync::{Arc, Weak};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;

const HANDLE: f32 = 10.0;
/// How far over the box its turning handle is.
const REACH: f32 = 26.0;
const NEAR: f32 = 6.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Move, Corner(Corner), Turn,
    /// The crop box or the zoom's area: moved, by a corner, by a side (0 left, 1 top, 2 right, 3 bottom), or drawn anew.
    Box, BoxCorner(Corner), BoxSide(u8), BoxNew,
    /// Where the 9:16 window sits across the clip.
    Slide,
    Pan,
}
struct Grab { hold: Hold, base: Arc<Project>, ids: Vec<Id>, at: Vec2, pan: Vec2 }

#[derive(Default)]
pub struct State {
    /// The picture's size on the screen, in pixels: what the player draws.
    pub pixels: (u32, u32),
    /// Times the size that fits (0 or 1: it fits), and how far it is moved.
    pub zoom: f32,
    pan: Vec2,
    /// What platforms lay over a 9:16 clip is marked.
    pub safe: bool,
    /// The player's textures opened on the window's device; which device that was. (A weak hold keeps another texture from
    /// getting a gone one's address.)
    opened: Vec<(Weak<Target>, ID3D11Texture2D)>,
    epoch: u64,
    /// Held while they are on the screen (and the one before, which the card may still be reading).
    held: [Option<crate::playback::Shown>; 2],
    still: Option<rune_uikit::Image>,
    /// The window's card cannot open the player's textures.
    copies: bool,
    grab: Option<Grab>,
    guides: (Option<f32>, Option<f32>),
    last: Rect,
    /// Where the picture lies in the window.
    #[cfg(test)]
    pub(super) at: Rect,
    camera: std::cell::OnceCell<bool>,
    /// The picture being saved beside the clip.
    pub(super) saving: Option<super::state::Job<Option<std::path::PathBuf>>>,
}

impl State {
    #[cfg(test)]
    pub(super) fn shows(&self) -> bool { self.held[0].as_ref().is_some_and(|s| self.still.is_some() || self.opened.iter().any(|o| o.0.as_ptr() == Arc::as_ptr(&s.target))) }
    /// Everything of the player's is let go of.
    pub fn let_go(&mut self) { self.held = [None, None]; self.opened.clear(); self.still = None; }
}
impl EditorState {
    /// The edit as the picture shows it now: while it is cropped, or a zoom's area is drawn, all of the picture.
    pub fn shown(&self) -> Arc<Project> {
        let p = self.history.now();
        match self.tool {
            Tool::Crop if p.crop.is_some() || p.frame.is_some() => Arc::new(Project { crop: None, frame: None, items: vec![], ..(**p).clone() }),
            Tool::Zoom if p.parts.iter().any(|k| k.zoom.is_some()) => Arc::new(p.with_parts(&(0..p.parts.len()).collect::<Vec<_>>(), |k: &mut Part| k.zoom = None)),
            _ => p.clone(),
        }
    }
    /// The frame the clip is shown in: its own shape, or 9:16 filled in one of three ways. What is drawn stays on its picture.
    pub fn set_frame(&mut self, kind: Option<FrameKind>) {
        let camera = rune_core::library::camera_of(&self.clip);
        self.edit(|p| p.reframed(|p| p.frame = kind.map(|k| {
            let mut f = p.frame.take().map_or_else(|| Frame::vertical(k), |f| Frame { kind: k, ..f });
            f.camera = (k == FrameKind::Camera && camera.is_file()).then(|| camera.to_string_lossy().into_owned());
            f
        })));
    }
    /// Looked for once: the disk is not asked in every frame.
    pub fn has_camera(&self) -> bool { !self.demo && *self.viewer.camera.get_or_init(|| rune_core::library::camera_of(&self.clip).is_file()) }
}

/// Fills its box. `bare`: the picture alone, nothing chosen on it (full screen).
pub fn show(ui: &mut Ui, st: &mut EditorState, bare: bool) {
    let mut v = std::mem::take(&mut st.viewer);
    let dark = if bare { Color::BLACK } else if st.memory.mode == Mode::Simple { ui.theme.player } else { Color::CLEAR };
    ui.ltr(|ui| ui.stack(lay().fill().clip().bg(dark), |ui| {
        let id = ui.id();
        let sense = Sense::DRAG | Sense::MOVE | Sense::WHEEL | Sense::FILES | Sense::DROP;
        let r = ui.respond(id, sense);
        let area = r.rect.size();
        let shown = st.shown();
        let margin = if bare || st.memory.mode == Mode::Simple { 0. } else { 6. };
        let fit = rect(0., 0., area.x, area.y).shrink(margin).fit(shown.aspect() as f32, false);
        let picture = |v: &State| if bare || v.zoom <= 1. { fit } else { Rect::around(fit.center() + v.pan, fit.w * v.zoom, fit.h * v.zoom) };
        if area.x > 1. && !bare { looked(ui, &mut v, &r, fit); }
        let picture = picture(&v);
        #[cfg(test)]
        { v.at = picture.offset(r.rect.pos()); }
        let (w, h) = shown.size();
        let view = View { picture, area, frame: (w as f64, h as f64), source: st.source() };
        if area.x > 1. {
            size(ui, st, &mut v, picture, &shown);
            newest(ui, st, &mut v, &shown);
            if !bare {
                hand(ui, st, &mut v, &r, &view);
                if let Some(d) = ui.dropped::<Drag>(&r) { let at = st.playhead; library::drop(st, d, at, Some(view.point(r.local()))); }
                if let Some(f) = ui.files_dropped(&r) { st.add_files(f, Place::Over); }
            } else if r.double_clicked { st.full = false; } else if r.clicked { st.toggle_play(); }
        }
        let carried = !bare && (ui.drag_over::<Drag>(&r) || ui.files_over(&r));
        ui.canvas_id(id, lay().over(), sense, |q, r| {
            let round = if bare || v.zoom > 1. { 0. } else { 8. };
            let whole = Rect::of_size(q.size());
            if let Some(s) = &v.held[0] && let Some((_, x)) = v.opened.iter().find(|o| o.0.as_ptr() == Arc::as_ptr(&s.target)) {
                q.video(&Texture { texture: x.clone(), slice: 0, serial: s.serial, hdr: false }, None, picture, round);
            } else if let Some(i) = &v.still { q.image(i, picture, round, 1.); } else { q.fill(picture, round, Color::BLACK); }
            if bare { return; }
            let view = View { source: st.source(), ..view };
            if v.safe && shown.aspect() < 0.8 { safe(q, picture); }
            match st.tool {
                Tool::Crop => framed(q, &view, st.history.now().crop.unwrap_or(Share::FULL), true),
                Tool::Zoom => if let Some(z) = st.part().and_then(|k| k.1.zoom) { framed(q, &view, z, false) },
                _ => chosen(q, st, &view, r, &v),
            }
            let c = q.theme().on_video_accent;
            if let Some(x) = v.guides.0 { q.fill(rect(x - 0.75, picture.y, 1.5, picture.h), 0., c); }
            if let Some(y) = v.guides.1 { q.fill(rect(picture.x, y - 0.75, picture.w, 1.5), 0., c); }
            if carried { q.stroke(whole.shrink(3.), 10., 2., c); }
        });
        if bare { return; }
        menu(ui, st, &r);
        super::draw::overlay(ui, st, &view);
        super::text_edit::overlay(ui, st, &view);
        if v.zoom > 1.01 {
            let words = format!("{}%", (v.zoom * 100.).round());
            ui.row(lay().float(Align::End, Align::Start).pads(0., 10., 10., 0.), |ui| if ui.button(&words).tip(ui, t("editor.view.fit")).clicked { (v.zoom, v.pan) = (1., Vec2::ZERO); });
        }
        if st.gpu.is_none() && !st.demo { ui.row(lay().over().center(), |ui| { ui.text(Text::new(t("editor.view.none")).muted()); }); }
    }));
    st.viewer = v;
}

/// The player draws at the size the picture has on the screen (its own size at most), told once the size rests.
fn size(ui: &mut Ui, st: &EditorState, v: &mut State, picture: Rect, shown: &Project) {
    let k = ui.scale();
    let own = shown.size();
    let (w, h) = ((picture.w * k).round().max(16.), (picture.h * k).round().max(16.));
    let less = (own.0 as f32 / w).min(own.1 as f32 / h).min(1.);
    let px = ((w * less) as u32 & !1, (h * less) as u32 & !1);
    if px == v.pixels || v.grab.is_some() || dragging_pane(ui) { return; }
    // Growing or shrinking (a sheet opens, the window is resized): once it rests.
    if picture != v.last { v.last = picture; return ui.repaint(); }
    v.pixels = px;
    if let Some(p) = &st.player { p.set_size(px.0, px.1); }
}
/// A pane beside the picture is being dragged: every size on the way would be drawn for nothing.
fn dragging_pane(ui: &mut Ui) -> bool { *ui.state::<bool>(Name::new("editor-pane")) }

fn newest(ui: &mut Ui, st: &mut EditorState, v: &mut State, shown: &Arc<Project>) {
    if st.player.is_none() {
        // A picture of the window: a still of the edit, made with the same compositor.
        let (at, version, px) = (st.playhead, st.history.version, v.pixels);
        if px.0 > 0 && let Some(i) = st.pictures.still(("viewer", version, (at * 1000.) as i64, st.tool == Tool::Crop, st.tool == Tool::Zoom), px, || (shown.clone(), at)) { v.still = Some(i); }
        return;
    }
    if v.epoch != ui.device_epoch() { v.opened.clear(); v.copies = false; v.held = [None, None]; v.epoch = ui.device_epoch(); }
    let Some(s) = st.player.as_ref().and_then(|p| p.shown()) else { return };
    if v.held[0].as_ref().is_some_and(|h| h.serial == s.serial && Arc::ptr_eq(&h.target, &s.target)) { return; }
    // What the player let go of is let go here, too.
    v.opened.retain(|o| o.0.strong_count() > 0);
    if !v.copies && !v.opened.iter().any(|o| o.0.as_ptr() == Arc::as_ptr(&s.target)) {
        let mut x: Option<ID3D11Texture2D> = None;
        let made = s.target.handle().and_then(|h| match ui.d3d() { Some(d) => unsafe { d.OpenSharedResource(h, &mut x) }, None => Ok(()) });
        match (made, x) {
            (Ok(()), Some(x)) => v.opened.push((Arc::downgrade(&s.target), x)),
            // The window is drawn by another graphics card than the player's: its pictures come through memory.
            (e, _) => { rune_core::warn!("the preview's pictures are copied: {e:?}"); v.copies = true; }
        }
    }
    if v.copies {
        let Some(px) = st.gpu.as_ref().and_then(|g| s.target.pixels(g).ok()) else { return };
        v.still = rune_uikit::Image::from_bgra(s.target.width, s.target.height, px);
    }
    v.held.swap(0, 1);
    v.held[0] = Some(s);
}

/// Ctrl and the wheel: nearer, round the pointer. Zoomed in, the wheel moves it.
fn looked(ui: &mut Ui, v: &mut State, r: &Response, fit: Rect) {
    if r.wheel == Vec2::ZERO { return; }
    let was = v.zoom.max(1.);
    if ui.mods().ctrl {
        let now = (was * 1.2f32.powf(r.wheel.y)).clamp(1., 8.);
        let off = r.local() - fit.center() - v.pan;
        v.pan = v.pan - off * (now / was - 1.);
        v.zoom = now;
    } else if was > 1. { v.pan = v.pan + vec2(r.wheel.x, r.wheel.y) * 48.; } else { return; }
    let most = vec2(fit.w * (v.zoom - 1.) / 2., fit.h * (v.zoom - 1.) / 2.);
    v.pan = vec2(v.pan.x.clamp(-most.x, most.x), v.pan.y.clamp(-most.y, most.y));
    ui.repaint();
}

// ---------------------------------------------------------------- handles

/// The chosen item's corners and its turning handle.
fn handles(view: &View, i: &Item) -> Option<([Vec2; 4], Vec2)> {
    let c = view.corners(i)?;
    let top = (c[0] + c[1]) * 0.5;
    let mid = (c[0] + c[2]) * 0.5;
    let up = top - mid;
    let up = if up.len() < 1. { vec2(0., -1.) } else { up * (1. / up.len()) };
    // No room over it: the handle goes under it.
    let at = top + up * REACH;
    let at = if at.y < 8. { (c[2] + c[3]) * 0.5 - up * REACH } else { at };
    Some((c, at))
}
fn turns(i: &Item) -> bool { !matches!(i.what, What::Blur(_) | What::Sound(_) | What::Effect(_)) }
const CORNERS: [Corner; 4] = [Corner::TopLeft, Corner::TopRight, Corner::BottomRight, Corner::BottomLeft];

fn hold_at(st: &EditorState, view: &View, at: Vec2) -> Option<Hold> {
    match st.tool {
        Tool::Crop | Tool::Zoom => {
            let b = if st.tool == Tool::Crop { st.history.now().crop.unwrap_or(Share::FULL) } else { st.part().and_then(|k| k.1.zoom)? };
            let r = view.rect(b);
            let c = [r.pos(), vec2(r.right(), r.y), vec2(r.right(), r.bottom()), vec2(r.x, r.bottom())];
            if let Some(n) = c.iter().position(|c| (*c - at).len() <= HANDLE + 2.) { return Some(Hold::BoxCorner(CORNERS[n])); }
            if st.tool == Tool::Crop {
                let on = |a: f32, b: f32| (a - b).abs() <= 7.;
                let (dx, dy) = (at.x > r.x && at.x < r.right(), at.y > r.y && at.y < r.bottom());
                if dy && on(at.x, r.x) { return Some(Hold::BoxSide(0)); }
                if dx && on(at.y, r.y) { return Some(Hold::BoxSide(1)); }
                if dy && on(at.x, r.right()) { return Some(Hold::BoxSide(2)); }
                if dx && on(at.y, r.bottom()) { return Some(Hold::BoxSide(3)); }
            }
            (r.contains(at) && b != Share::FULL).then_some(Hold::Box)
        }
        Tool::Select | Tool::Transitions => {
            let i = st.one()?;
            let p = st.history.now();
            if p.is_locked(&i) || !p.shows(&i, view.source) { return None; }
            let (c, turn) = handles(view, &i)?;
            if turns(&i) && (turn - at).len() <= HANDLE { return Some(Hold::Turn); }
            c.iter().position(|c| (*c - at).len() <= HANDLE).map(|n| Hold::Corner(CORNERS[n]))
        }
        _ => None,
    }
}
fn cursor(st: &EditorState, view: &View, at: Vec2) -> Cursor {
    let corner = |c: Corner| if matches!(c, Corner::TopLeft | Corner::BottomRight) { Cursor::SizeDiag } else { Cursor::SizeDiag2 };
    match hold_at(st, view, at) {
        Some(Hold::Corner(c) | Hold::BoxCorner(c)) => corner(c),
        Some(Hold::BoxSide(s)) => if s % 2 == 0 { Cursor::SizeX } else { Cursor::SizeY },
        Some(Hold::Turn) => Cursor::Hand,
        Some(Hold::Box) => Cursor::SizeAll,
        _ => match st.tool {
            Tool::Zoom if view.picture.contains(at) => Cursor::Cross,
            Tool::Select | Tool::Transitions if under(st, view, at).is_some() => Cursor::SizeAll,
            _ => Cursor::Arrow,
        },
    }
}
/// The topmost thing there that may be chosen: a press goes through what is locked.
fn under(st: &EditorState, view: &View, at: Vec2) -> Option<Id> {
    let p = st.history.now();
    if !view.picture.grow(8.).contains(at) { return None; }
    let margin = 6. / view.picture.w.max(1.) as f64;
    let free = if p.tracks.iter().any(|t| t.locked) { Arc::new(Project { items: p.items.iter().filter(|i| !p.is_locked(i)).cloned().collect(), ..(**p).clone() }) } else { p.clone() };
    // What is chosen comes first, so it can be moved from under another.
    let mine = st.chosen.items.iter().filter_map(|i| free.item(*i)).find(|i| free.shows(i, view.source) && i.bounds().is_some_and(|b| i.unposed(view.source, view.point(at), view.frame).is_some_and(|p| b.holds(p))));
    mine.map(|i| i.id).or_else(|| free.item_at(view.point(at), margin, view.source, view.frame))
}

fn hand(ui: &mut Ui, st: &mut EditorState, v: &mut State, r: &Response, view: &View) {
    if !matches!(st.tool, Tool::Select | Tool::Transitions | Tool::Crop | Tool::Zoom) || st.typing.is_some() && !r.pressed && !r.right_clicked { return; }
    let at = r.local();
    if r.hovered && !r.down { ui.cursor(cursor(st, view, at)); }
    if r.right_clicked && let Some(id) = under(st, view, at) && !st.chosen.items.contains(&id) { st.choose(id, false); }
    if r.pressed {
        let (ctrl, shift) = (ui.mods().ctrl, ui.mods().shift);
        super::text_edit::stop(st);
        let mut hold = hold_at(st, view, at);
        if hold.is_none() {
            hold = match st.tool {
                Tool::Zoom | Tool::Crop => view.picture.contains(at).then_some(Hold::BoxNew),
                _ => match under(st, view, at) {
                    Some(id) if ctrl || shift => { st.choose(id, true); None }
                    Some(id) => { if !st.chosen.items.contains(&id) { st.choose(id, false); } Some(Hold::Move) }
                    None => {
                        if !ctrl && !shift && st.tool == Tool::Select { st.clear_choice(); }
                        let slides = st.history.now().frame.as_ref().is_some_and(|f| f.kind != FrameKind::Blur) && view.picture.contains(at);
                        if v.zoom > 1. { Some(Hold::Pan) } else if slides { Some(Hold::Slide) } else { None }
                    }
                },
            };
        }
        if st.playing && hold.is_some_and(|h| !matches!(h, Hold::Pan)) { st.pause(); }
        v.grab = hold.map(|hold| Grab { hold, base: st.p(), ids: st.chosen.items.clone(), at, pan: v.pan });
    }
    if r.double_clicked && st.tool == Tool::Select {
        match under(st, view, at) {
            Some(id) if st.history.now().item(id).is_some_and(|i| i.text().is_some()) => { st.choose(id, false); super::text_edit::start(st, id); }
            Some(_) => {}
            None => st.full = true,
        }
        v.grab = None;
    }
    let Some(g) = v.grab.take() else { return };
    (v.guides.0, v.guides.1) = (None, None);
    if r.dragged {
        drag(ui, st, v, &g, view, at);
        ui.cursor(match g.hold { Hold::Move | Hold::Box | Hold::Pan => Cursor::SizeAll, Hold::Slide => Cursor::SizeX, Hold::BoxNew => Cursor::Cross, _ => cursor(st, view, g.at) });
    }
    if r.down { v.grab = Some(g); } else { st.settle(); (v.guides.0, v.guides.1) = (None, None); ui.repaint(); }
}

fn drag(ui: &mut Ui, st: &mut EditorState, v: &mut State, g: &Grab, view: &View, at: Vec2) {
    let snaps = st.memory.snap != ui.mods().alt;
    let shift = ui.mods().shift;
    let pic = view.picture;
    let mut by = at - g.at;
    match g.hold {
        Hold::Pan => { v.pan = g.pan + by; let most = vec2(pic.w * (1. - 1. / v.zoom) / 2., pic.h * (1. - 1. / v.zoom) / 2.); v.pan = vec2(v.pan.x.clamp(-most.x, most.x), v.pan.y.clamp(-most.y, most.y)); }
        Hold::Move => {
            if shift { if by.x.abs() > by.y.abs() { by.y = 0. } else { by.x = 0. } }
            let items: Vec<_> = g.ids.iter().filter_map(|i| g.base.item(*i)).filter(|i| i.bounds().is_some() && !g.base.is_locked(i)).cloned().collect();
            if items.is_empty() { return; }
            if snaps {
                // The box of all that moves: its sides and its middle, to the frame's and the other items'.
                let of = |i: &Item| view.corners(i).map(|c| { let (a, b) = c.iter().fold((c[0], c[0]), |(a, b), p| (vec2(a.x.min(p.x), a.y.min(p.y)), vec2(b.x.max(p.x), b.y.max(p.y)))); Rect::from_ends(a, b) });
                let all = items.iter().filter_map(|i| of(i)).reduce(|a, b| a.union(b)).unwrap_or(Rect::ZERO).offset(by);
                let mut xs = vec![pic.x, pic.center().x, pic.right()];
                let mut ys = vec![pic.y, pic.center().y, pic.bottom()];
                for o in g.base.items.iter().filter(|i| !g.ids.contains(&i.id) && g.base.shows(i, view.source) && g.base.is_shown(i)) { if let Some(r) = of(o) { xs.extend([r.x, r.center().x, r.right()]); ys.extend([r.y, r.center().y, r.bottom()]); } }
                let near = |mine: [f32; 3], marks: &[f32]| mine.iter().flat_map(|m| marks.iter().map(move |k| (k - m, *k))).filter(|d| d.0.abs() <= NEAR).min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
                if let Some((d, x)) = near([all.center().x, all.x, all.right()], &xs) { by.x += d; v.guides.0 = Some(x); }
                if let Some((d, y)) = near([all.center().y, all.y, all.bottom()], &ys) { by.y += d; v.guides.1 = Some(y); }
            }
            let (dx, dy) = ((by.x / pic.w) as f64, (by.y / pic.h) as f64);
            let s = view.source;
            st.amend("move-on-picture", |_| items.iter().fold((*g.base).clone(), |p, i| {
                let keyed = i.keys.iter().any(|k| k.prop == Prop::Position);
                let pose = i.own_pose_at(s);
                p.with(if keyed { i.with_pose(Prop::Position, pose.dx + dx, pose.dy + dy, s) } else { i.moved(dx, dy) })
            }));
        }
        Hold::Corner(c) => {
            let Some(i) = g.ids.first().and_then(|i| g.base.item(*i)) else { return };
            let Some(b) = i.bounds() else { return };
            let pose = i.pose_at(view.source);
            // A blur box and a drawing are stretched; letters and pictures keep their shape.
            let free = matches!(i.what, What::Blur(_) | What::Shape(_) | What::Stroke(_)) != shift;
            let next = if free && pose.rotation == 0. {
                let Some(m) = Matrix::pose(&pose, b.middle(), view.frame.0, view.frame.1).inverse() else { return };
                let on = |at: Vec2| { let p = view.point(at); let q = m.on(Point { x: p.x * view.frame.0, y: p.y * view.frame.1 }); Point { x: q.x / view.frame.0, y: q.y / view.frame.1 } };
                i.with_bounds(resize(b, c, on(at)))
            } else {
                let mid = { let c = view.corners(i).unwrap_or_default(); (c[0] + c[2]) * 0.5 };
                let k = ((at - mid).len() / (g.at - mid).len().max(1.)) as f64;
                let plain = pose.rotation == 0. && i.scale == 1. && !i.keys.iter().any(|k| k.prop == Prop::Scale);
                if plain && !matches!(i.what, What::Blur(_)) {
                    // About its middle, and its box itself: a text's letters stay as sharp as they are.
                    let k = lim(k, 0.02 / b.w.max(1e-6), 4. / b.w.max(1e-6).max(b.h));
                    i.with_bounds(Share::new(b.x + b.w * (1. - k) / 2., b.y + b.h * (1. - k) / 2., b.w * k, b.h * k))
                } else { i.with_pose(Prop::Scale, i.own_pose_at(view.source).scale * k, 0., view.source) }
            };
            st.amend("size-on-picture", |_| g.base.with(next));
        }
        Hold::Turn => {
            let Some(i) = g.ids.first().and_then(|i| g.base.item(*i)) else { return };
            let c = view.corners(i).unwrap_or_default();
            let mid = (c[0] + c[2]) * 0.5;
            let angle = |p: Vec2| ((p.y - mid.y) as f64).atan2((p.x - mid.x) as f64).to_degrees();
            let mut to = turned(i.own_pose_at(view.source).rotation + angle(at) - angle(g.at));
            if shift { to = (to / 15.).round() * 15.; } else if snaps { let q = (to / 45.).round() * 45.; if (to - q).abs() < 3. { to = q; } }
            st.amend("turn-on-picture", |_| g.base.with(i.with_pose(Prop::Rotation, turned(to), 0., view.source)));
        }
        Hold::Slide => {
            let Some(f) = g.base.frame.clone() else { return };
            let source = g.base.source_aspect(0);
            let w = f.window(source);
            // The picture follows the hand.
            let room = 1. - w.w;
            if room > 1e-6 { let to = lim(f.position - (by.x / pic.w) as f64 * w.w / room, 0., 1.); let to = if snaps && (to - 0.5).abs() < 0.02 { 0.5 } else { to }; st.amend("frame-position", |_| g.base.reframed(|p| if let Some(f) = &mut p.frame { f.position = to; })); }
        }
        Hold::Box | Hold::BoxCorner(_) | Hold::BoxSide(_) | Hold::BoxNew => {
            let crop = st.tool == Tool::Crop;
            let b = if crop { g.base.crop.unwrap_or(Share::FULL) } else { st.chosen.parts.first().and_then(|i| g.base.parts.get(*i)).and_then(|k| k.zoom).unwrap_or(Share::FULL) };
            let (from, to) = (view.point(g.at), view.point(at));
            let (dx, dy) = (to.x - from.x, to.y - from.y);
            let inside = |p: Point| Point { x: lim(p.x, 0., 1.), y: lim(p.y, 0., 1.) };
            let mut n = match g.hold {
                Hold::Box => Share::new(lim(b.x + dx, 0., 1. - b.w), lim(b.y + dy, 0., 1. - b.h), b.w, b.h),
                Hold::BoxCorner(c) => resize(b, c, to),
                Hold::BoxSide(s) => { let c = if s < 2 { Corner::TopLeft } else { Corner::BottomRight }; let full = resize(b, c, match s { 0 => Point { x: to.x, y: b.y }, 1 => Point { x: b.x, y: to.y }, 2 => Point { x: to.x, y: b.bottom() }, _ => Point { x: b.right(), y: to.y } }); full }
                _ => Share::of(inside(from), inside(to)),
            };
            if crop && shift && !matches!(g.hold, Hold::Box) { n = n.fit(b.w / b.h * view.frame.0 / view.frame.1, view.frame.0 / view.frame.1); }
            if n.w < 0.02 || n.h < 0.02 { return; }
            if crop {
                let n = (n.w < 0.999 || n.h < 0.999).then_some(n);
                st.amend("crop", |_| g.base.reframed(|p| p.crop = n));
            } else {
                let n = if matches!(g.hold, Hold::Box) { n } else { zoom::fit(n) };
                if st.chosen.parts.is_empty() { st.choose_playing(); }
                let parts = st.chosen.parts.clone();
                st.amend("zoom-area", |_| g.base.with_parts(&parts, |k| k.zoom = Some(n)));
            }
        }
    }
}

// ---------------------------------------------------------------- the drawing

fn chosen(q: &mut Painter, st: &EditorState, view: &View, r: &Response, v: &State) {
    let t = q.theme().clone();
    let p = st.history.now();
    let c = t.on_video_accent;
    if v.grab.is_none() && !st.playing && r.hovered && st.tool == Tool::Select && let Some(id) = under(st, view, r.local()) && !st.chosen.items.contains(&id) && let Some(k) = p.item(id).and_then(|i| view.corners(i)) {
        outline(q, &k, 1.5, c.fade(0.6));
    }
    let many = st.chosen.items.len() > 1;
    for i in st.items().iter().filter(|i| p.shows(i, view.source) && p.is_shown(i) && st.typing != Some(i.id)) {
        let Some((k, turn)) = handles(view, i) else { continue };
        outline(q, &k, 3., Color(0x50000000));
        outline(q, &k, 1.5, c);
        if many || p.is_locked(i) || st.playing { continue; }
        for a in k { q.circle(a, 6., Color(0x60000000)); q.circle(a, 5., Color::WHITE); q.ring(a, 5., 1.5, c); }
        if turns(i) {
            q.circle(turn, 10., t.floating_bar.opaque());
            q.ring(turn, 10., 1., c);
            q.icon("arrow-clockwise", Rect::around(turn, 12., 12.), Color::WHITE);
        }
    }
}
fn outline(q: &mut Painter, k: &[Vec2; 4], width: f32, c: Color) { for i in 0..4 { q.line(k[i], k[(i + 1) % 4], width, c); } }
/// A box over the picture with all outside it dark: the crop's (in thirds), the zoom's.
fn framed(q: &mut Painter, view: &View, b: Share, crop: bool) {
    let (pic, r, c) = (view.picture, view.rect(b), q.theme().on_video_accent);
    let dark = Color(if crop { 0xA8000000 } else { 0x78000000 });
    q.fill(rect(pic.x, pic.y, pic.w, r.y - pic.y), 0., dark);
    q.fill(rect(pic.x, r.bottom(), pic.w, pic.bottom() - r.bottom()), 0., dark);
    q.fill(rect(pic.x, r.y, r.x - pic.x, r.h), 0., dark);
    q.fill(rect(r.right(), r.y, pic.right() - r.right(), r.h), 0., dark);
    if crop { for k in [1. / 3., 2. / 3.] { q.fill(rect(r.x + r.w * k, r.y, 1., r.h), 0., Color(0x50FFFFFF)); q.fill(rect(r.x, r.y + r.h * k, r.w, 1.), 0., Color(0x50FFFFFF)); } }
    q.stroke(r, 2., 2., c);
    for a in [r.pos(), vec2(r.right(), r.y), vec2(r.right(), r.bottom()), vec2(r.x, r.bottom())] { q.circle(a, 7., Color(0x60000000)); q.circle(a, 6., Color::WHITE); q.ring(a, 6., 1.5, c); }
    if crop { for a in [vec2(r.center().x, r.y), vec2(r.center().x, r.bottom())] { q.fill(Rect::around(a, 24., 5.), 2.5, Color::WHITE); } for a in [vec2(r.x, r.center().y), vec2(r.right(), r.center().y)] { q.fill(Rect::around(a, 5., 24.), 2.5, Color::WHITE); } }
}
/// Where TikTok, Reels and Shorts lay their own words and buttons over a clip.
fn safe(q: &mut Painter, r: Rect) {
    let c = q.theme().danger.fade(0.22);
    q.fill(rect(r.x, r.y, r.w, r.h * 0.08), 0., c);
    q.fill(rect(r.x, r.bottom() - r.h * 0.2, r.w, r.h * 0.2), 0., c);
    q.fill(rect(r.right() - r.w * 0.14, r.y + r.h * 0.4, r.w * 0.14, r.h * 0.4), 0., c);
    q.stroke(rect(r.x, r.y + r.h * 0.08, r.w, r.h * 0.72), 0., 1., Color(0x90FFFFFF));
}

fn menu(ui: &mut Ui, st: &mut EditorState, r: &Response) {
    if !matches!(st.tool, Tool::Select | Tool::Transitions) { return; }
    ui.context_menu(r, |m| {
        if st.chosen.items.is_empty() {
            if m.item_keys("copy", &t("editor.menu.paste"), "Ctrl+V", st.can_paste()) { st.paste(); }
            if m.item_keys("text-t", &t("keys.textTool"), "T", true) { super::text_edit::add(st, None); }
            if m.item("corners-out", &t("viewer.fullScreen")) { st.full = true; }
            return;
        }
        if let Some(i) = st.one() {
            if i.text().is_some() && m.item_keys("pencil-simple", &t("keys.type"), "Enter", true) { super::text_edit::start(st, i.id); }
            if i.bounds().is_some() && m.item("arrows-out-cardinal", &t("editor.menu.center")) {
                let s = st.source();
                st.edit(|p| p.with(if i.keys.iter().any(|k| k.prop == Prop::Position) { let b = i.middle(); i.with_pose(Prop::Position, 0.5 - b.x, 0.5 - b.y, s) } else { let b = i.middle(); i.moved(0.5 - b.x, 0.5 - b.y) }));
            }
            if !i.is_sound() && m.item("arrow-up", &t("editor.menu.front")) { let id = i.id; st.try_edit(|p| p.moved_to_new(id, true)); }
        }
        if m.item_keys("copy", &t("editor.menu.copy"), "Ctrl+C", true) { st.copy(); }
        if m.item_keys("copy", &t("keys.duplicate"), "Ctrl+D", true) { st.duplicate(); }
        m.line();
        if m.danger("trash", &t("editor.delete")) { st.delete(false); }
    });
}

/// Advanced's strip over the picture: the frame's shape, where it sits, the platforms' own places.
pub fn shape(ui: &mut Ui, st: &mut EditorState) {
    if st.is_picture() { return; }
    let p = st.p();
    let mut kind = p.frame.as_ref().map(|f| f.kind);
    let before = kind;
    let mut items = vec![(None, t("editor.shape.original")), (Some(FrameKind::Fill), t("editor.shape.fill")), (Some(FrameKind::Blur), t("editor.shape.blur"))];
    if st.has_camera() || kind == Some(FrameKind::Camera) { items.push((Some(FrameKind::Camera), t("editor.shape.camera"))); }
    Dropdown::new(&mut kind, &items).width(190.).show(ui).tip(ui, t("editor.frameShape"));
    if kind != before { st.set_frame(kind); }
    if let Some(f) = p.frame.as_ref().filter(|f| f.kind != FrameKind::Blur && cover(f.picture_box(1.).w / f.picture_box(1.).h * f.aspect, p.source_aspect(0), 0.5).w < 0.999) {
        let mut at = f.position as f32;
        let muted = ui.theme.text2;
        ui.icon("arrows-horizontal", 16., muted);
        ui.ltr(|ui| {
            let r = rune_uikit::Slider::new(&mut at, 0.0..=1.0).default(0.5).no_bubble().width(120.).show(ui);
            if r.changed { st.amend("frame-position", |p| p.reframed(|p| if let Some(f) = &mut p.frame { f.position = at as f64; })); }
            if r.settled() { st.settle(); }
            ui.tip(&r, t("editor.shape.position"));
        });
    }
    if p.aspect() < 0.8 {
        let on = st.viewer.safe;
        if ui.icon_toggle("device-mobile", &t("editor.view.safe"), 32., on).clicked { st.viewer.safe = !on; }
    }
}
