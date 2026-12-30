//! Drawing over the picture: pen, marker and eraser, shapes, blur boxes, and the press that picks the colour to take out.
use super::inspector::parts::{self, Slide, choices, head};
use super::state::{EditorState, Page, Tool, View};
use super::{Job, inspector};
use rune_core::edit::*;
use rune_core::text::t;
use rune_uikit::{Cursor, Painter, Rect as Area, Sense, Ui, Vec2, lay, vec2};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Pen { #[default] Pen, Marker, Eraser }
#[derive(Default)]
pub struct State {
    pub pen: Pen,
    /// How long what is drawn shows; none: the whole clip.
    span: Span,
    /// The line or shape under the pointer, in the frame.
    line: Vec<Point>, from: Option<Point>, to: Option<Point>,
    /// The drawing the next line goes on: as long as the pen, its colour and width stay and the playhead too.
    going: Option<(Id, Pen, String, u64, f64)>,
    /// The pixel that was pressed for its colour.
    picking: Option<(Job<Option<String>>, Id)>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Span { Seconds(u32), Rest, Whole }
impl Default for Span { fn default() -> Self { Span::Seconds(5) } }

/// A marker's line: wide, and what is under it shows through.
const MARKER: (f64, f64) = (3.5, 0.45);

fn time(st: &EditorState) -> (f64, f64) {
    let p = st.p();
    match st.draw.span {
        _ if st.is_picture() => (0., 0.),
        Span::Seconds(s) => p.new_item_time(st.playhead, s as f64),
        Span::Rest => { let (a, _) = p.new_item_time(st.playhead, 0.5); (a, p.duration()) }
        Span::Whole => (0., p.duration()),
    }
}

// ---------------------------------------------------------------- the brush's own settings

/// The pen's or the shape's colour, width and time: of what is chosen, else of what is drawn next.
pub fn brush(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let drawing = matches!(st.tool, Tool::Draw | Tool::Shape(_));
    let shape = st.page() == Page::Shape;
    if st.tool == Tool::Draw {
        if let Some(p) = choices(ui, 3, Some(st.draw.pen), &[(Pen::Pen, "pen-nib", t("editor.draw.pen")), (Pen::Marker, "scribble", t("editor.draw.marker")), (Pen::Eraser, "eraser", t("editor.draw.eraser"))]) { st.draw.pen = p; }
        if st.draw.pen == Pen::Eraser { return parts::hint(ui, &t("editor.draw.eraser.tip")); }
    }
    if shape {
        let now = if let Tool::Shape(k) = st.tool { Some(k) } else { items.iter().find_map(|i| if let What::Shape(s) = &i.what { Some(s.kind) } else { None }) };
        if let Some(k) = choices(ui, 3, now, &[(ShapeKind::Arrow, "arrow-up-right", t("editor.arrow")), (ShapeKind::Ellipse, "circle", t("editor.ellipse")), (ShapeKind::Rectangle, "square", t("editor.rectangle"))]) {
            if drawing { st.tool = Tool::Shape(k); } else { st.change_items("shape", |i| if let What::Shape(s) = &mut i.what { s.kind = k }); st.settle(); }
        }
    }
    let b = &st.memory.brush;
    let (mut color, mut width) = if shape { (b.shape_color.clone(), b.shape_width) } else { (b.pen_color.clone(), b.pen_width) };
    if !drawing {
        let Some(own) = items.iter().find_map(|i| match &i.what { What::Shape(s) => Some((s.color.clone(), s.width)), What::Stroke(s) => Some((s.color.clone(), s.width)), _ => None }) else { return };
        (color, width) = own;
    }
    head(ui, &t("editor.color"), false);
    let late = st.memory.recent_colors.clone();
    if let Some((hex, done)) = parts::colours(ui, &color, &late) {
        if !drawing { st.change_items("color", |i| match &mut i.what { What::Shape(s) => s.color = hex.clone(), What::Stroke(s) => s.color = hex.clone(), _ => {} }); }
        let b = &mut st.memory.brush;
        if shape { b.shape_color = hex.clone(); } else { b.pen_color = hex.clone(); }
        if done { st.used_color(&hex); st.settle(); }
    }
    let show = |v: f64| format!("{}", (v * 1000.).round());
    let r = Slide::new(&t("editor.thickness"), 0.002, 0.04, 0.008).show_as(&show).show(ui, &mut width);
    if r.changed {
        if !drawing { st.change_items("width", |i| match &mut i.what { What::Shape(s) => s.width = width, What::Stroke(s) => s.width = width, _ => {} }); }
        let b = &mut st.memory.brush;
        if shape { b.shape_width = width; } else { b.pen_width = width; }
    }
    if r.settled() { st.settle(); }
    if drawing { span(ui, st); }
}
/// How long the next drawing shows.
pub fn span(ui: &mut Ui, st: &mut EditorState) {
    if st.is_picture() { return; }
    head(ui, &t("editor.draw.time"), false);
    let s = |n: u32| (Span::Seconds(n), "", parts::seconds(n as f64).replace(".0", ""));
    if let Some(v) = choices(ui, 3, Some(st.draw.span), &[s(2), s(5), s(10), (Span::Rest, "", t("editor.draw.rest")), (Span::Whole, "", t("editor.wholeClip"))]) { st.draw.span = v; }
}

// ---------------------------------------------------------------- on the picture

/// The tools that draw: they lie over the whole picture while one is held.
pub fn overlay(ui: &mut Ui, st: &mut EditorState, view: &View) {
    picked(st);
    if !matches!(st.tool, Tool::Draw | Tool::Shape(_) | Tool::Blur | Tool::Chroma) || st.playing { st.draw.line.clear(); st.draw.from = None; return; }
    let color = |c: &str| rune_uikit::Color::parse(c).unwrap_or(rune_uikit::Color::WHITE);
    let (tool, b, pen) = (st.tool, st.memory.brush.clone(), st.draw.pen);
    let tall = view.picture.h;
    let accent = ui.theme.on_video_accent;
    let mut state = std::mem::take(&mut st.draw);
    let r = ui.canvas(lay().over(), Sense::DRAG | Sense::CLICK | Sense::MOVE, |p, r| {
        let at = r.local();
        // What is being drawn, until the player shows it.
        let line: Vec<Vec2> = state.line.iter().map(|q| view.place(*q)).collect();
        match tool {
            Tool::Draw if pen != Pen::Eraser => {
                let (k, a) = if pen == Pen::Marker { MARKER } else { (1., 1.) };
                let (w, c) = ((b.pen_width * k) as f32 * tall, color(&b.pen_color).fade(a as f32));
                stroke(p, &line, w, c);
                if r.hovered { p.circle(at, (w / 2.0).max(1.5), c); p.ring(at, (w / 2.0).max(1.5) + 1.0, 1.0, rune_uikit::Color::BLACK.fade(0.5)); }
            }
            Tool::Draw => if r.hovered { let w = eraser(&b.pen_width) as f32 * tall; p.ring(at, w, 1.5, accent); p.ring(at, w + 1.5, 1.0, rune_uikit::Color::BLACK.fade(0.5)); },
            Tool::Shape(k) => if let (Some(a), Some(z)) = (state.from, state.to) { shape(p, k, view.place(a), view.place(z), (b.shape_width as f32 * tall).max(1.0), color(&b.shape_color)); },
            Tool::Blur => if let (Some(a), Some(z)) = (state.from, state.to) { let q = Area::from_ends(view.place(a), view.place(z)); p.fill(q, 0.0, rune_uikit::Color::WHITE.fade(0.14)); p.stroke(q, 0.0, 1.5, accent); },
            _ => {}
        }
    });
    if r.hovered || r.dragged { ui.cursor(if tool == Tool::Draw { Cursor::Hidden } else { Cursor::Cross }); }
    let inside = |v: Vec2| { let q = view.point(v); Point { x: lim(q.x, 0., 1.), y: lim(q.y, 0., 1.) } };
    let here = inside(r.local());
    let down = r.pressed || r.dragged;
    match tool {
        Tool::Draw if pen == Pen::Eraser => {
            if down { st.draw = state; erase(st, here, eraser(&b.pen_width), view); state = std::mem::take(&mut st.draw); }
            if r.drag_ended || r.clicked { st.settle(); }
        }
        Tool::Draw => {
            if r.pressed { state.line.clear(); }
            // Points closer than a pixel or so say nothing new.
            if down && state.line.last().is_none_or(|l| { let d = view.place(*l) - view.place(here); d.len() > 1.5 }) { state.line.push(here); }
            if r.drag_ended || r.clicked { let line = std::mem::take(&mut state.line); st.draw = state; add_line(st, line, pen); state = std::mem::take(&mut st.draw); }
        }
        Tool::Shape(_) | Tool::Blur => {
            if r.pressed { (state.from, state.to) = (Some(here), Some(here)); }
            if r.dragged || r.drag_ended {
                // With Shift: a circle, a square, an arrow at right angles or half of them.
                state.to = Some(match state.from { Some(a) if ui.mods().shift => straight(a, here, view, tool), _ => here });
            }
            if (r.drag_ended || r.clicked) && let (Some(a), Some(z)) = (state.from.take(), state.to.take()) && (view.place(a) - view.place(z)).len() > 6.0 { st.draw = state; add_shape(st, tool, a, z); state = std::mem::take(&mut st.draw); }
        }
        Tool::Chroma => if r.clicked { st.draw = state; pick(st, view.point(r.local()), view); state = std::mem::take(&mut st.draw); },
        _ => {}
    }
    st.draw = state;
}
fn eraser(pen: &f64) -> f64 { (pen * 1.5).max(0.012) }

fn stroke(p: &mut Painter, line: &[Vec2], width: f32, c: rune_uikit::Color) {
    match line { [] => {} [one] => p.circle(*one, width / 2.0, c), _ => if let Some(g) = p.polygon(line, false) { p.path_stroke(&g, vec2(0.0, 0.0), 1.0, width.max(1.0), c); } }
}
fn shape(p: &mut Painter, k: ShapeKind, a: Vec2, z: Vec2, w: f32, c: rune_uikit::Color) {
    let q = Area::from_ends(a, z);
    match k {
        ShapeKind::Rectangle => p.stroke(q.grow(w / 2.0), w / 2.0, w, c),
        ShapeKind::Ellipse => { let d = format!("M{},{} A{},{} 0 1 1 {},{} A{},{} 0 1 1 {},{} Z", q.x, q.center().y, q.w / 2.0, q.h / 2.0, q.right(), q.center().y, q.w / 2.0, q.h / 2.0, q.x, q.center().y); if let Some(g) = p.svg(&d) { p.path_stroke(&g, vec2(0.0, 0.0), 1.0, w, c); } }
        ShapeKind::Arrow => {
            let (d, long) = (z - a, (z - a).len());
            if long < 1.0 { return; }
            let (u, head) = (vec2(d.x / long, d.y / long), (w * 5.0).min(long));
            let base = vec2(z.x - u.x * head, z.y - u.y * head);
            p.line(a, base, w, c);
            let side = vec2(-u.y * head * 0.6, u.x * head * 0.6);
            if let Some(g) = p.polygon(&[z, base + side, base - side], true) { p.path(&g, vec2(0.0, 0.0), 1.0, c); }
        }
    }
}
fn straight(a: Point, b: Point, view: &View, tool: Tool) -> Point {
    let (w, h) = view.frame;
    let (dx, dy) = ((b.x - a.x) * w, (b.y - a.y) * h);
    if tool == Tool::Shape(ShapeKind::Arrow) {
        let (long, turn) = (dx.hypot(dy), (dy.atan2(dx) / std::f64::consts::FRAC_PI_4).round() * std::f64::consts::FRAC_PI_4);
        return Point { x: a.x + long * turn.cos() / w, y: a.y + long * turn.sin() / h };
    }
    let side = dx.abs().max(dy.abs());
    Point { x: a.x + side.copysign(dx) / w, y: a.y + side.copysign(dy) / h }
}

fn add_line(st: &mut EditorState, line: Vec<Point>, pen: Pen) {
    if line.is_empty() { return; }
    let b = st.memory.brush.clone();
    let (k, opacity) = if pen == Pen::Marker { MARKER } else { (1., 1.) };
    let width = b.pen_width * k;
    let same = (pen, b.pen_color.clone(), width.to_bits(), st.playhead);
    // Lines made while the pen stays as it is are one drawing.
    if let Some((id, p, c, w, at)) = st.draw.going.clone() && (p, c, w, at) == same && st.p().item(id).is_some() {
        return st.edit(|p| p.changed(id, |i| if let What::Stroke(s) = &mut i.what { s.strokes.push(line) }));
    }
    let (a, z) = time(st);
    let item = Item { opacity, ..Item::new(a, z, What::Stroke(Stroke { strokes: vec![line], color: b.pen_color.clone(), width })) };
    let id = item.id;
    st.edit(|p| p.with(item));
    st.used_color(&b.pen_color);
    st.draw.going = Some((id, same.0, same.1, same.2, same.3));
}
fn add_shape(st: &mut EditorState, tool: Tool, a: Point, z: Point) {
    let b = st.memory.brush.clone();
    let what = match tool {
        Tool::Shape(kind) => { st.used_color(&b.shape_color); What::Shape(Shape { kind, from: a, to: z, color: b.shape_color, width: b.shape_width }) }
        _ => What::Blur(BlurBox { rect: Rect::of(a, z) }),
    };
    let (from, to) = time(st);
    // Drawn, it is chosen to be moved and changed, as anything new is.
    st.add(Item::new(from, to, what));
    st.tool = Tool::Select;
}

/// Lines lose what the eraser goes over; one cut in the middle is two.
fn erase(st: &mut EditorState, at: Point, reach: f64, view: &View) {
    let p = st.p();
    let (w, h) = view.frame;
    let mut next = None;
    for i in p.items.iter().filter(|i| p.shows(i, view.source) && !p.is_locked(i)) {
        let What::Stroke(s) = &i.what else { continue };
        let Some(q) = i.unposed(view.source, at, view.frame) else { continue };
        let near = |a: &Point| ((a.x - q.x) * w).hypot((a.y - q.y) * h) <= (reach + s.width / 2.) * h;
        if !s.strokes.iter().flatten().any(near) { continue; }
        let mut left: Vec<Vec<Point>> = vec![];
        for line in &s.strokes { for piece in line.split(near) { if piece.len() > 1 || (piece.len() == 1 && line.len() == 1) { left.push(piece.to_vec()); } } }
        let was = next.unwrap_or_else(|| (*p).clone());
        next = Some(if left.is_empty() { was.without(&[i.id]) } else { was.changed(i.id, |i| if let What::Stroke(s) = &mut i.what { s.strokes = left }) });
    }
    if let Some(n) = next { st.amend("erase", |_| n); }
}

/// The colour of the chosen picture or video under a point, read from its own file: what the key takes out is measured there.
fn pick(st: &mut EditorState, at: Point, view: &View) {
    let Some(item) = st.items().into_iter().find(|i| matches!(i.what, What::Image(_) | What::Video(_))) else { return st.use_tool(Tool::Select) };
    let (Some(q), Some(b)) = (item.unposed(view.source, at, view.frame), item.bounds()) else { return };
    let (x, y) = ((q.x - b.x) / b.w.max(1e-6), (q.y - b.y) / b.h.max(1e-6));
    if !(0. ..=1.).contains(&x) || !(0. ..=1.).contains(&y) { return; }
    let (id, source, i) = (item.id, view.source, Arc::clone(&item));
    let job = Job::run(&st.waker, move || {
        let picture = match &i.what {
            What::Image(m) => rune_media::load_image(&resolve(&m.file)).ok()?,
            What::Video(v) => rune_media::thumbnail(&resolve(&v.file), ((v.from + source - i.start) * rune_core::packet::SECOND as f64) as i64, 1280).ok()?,
            _ => return None,
        };
        // A few pixels around it: a camera's green is never one colour.
        let (w, h) = (picture.width as i64, picture.height as i64);
        let (cx, cy) = ((x * w as f64) as i64, (y * h as f64) as i64);
        let (mut sum, mut n) = ([0u32; 3], 0);
        for dy in -2..=2 { for dx in -2..=2 {
            let (px, py) = (cx + dx, cy + dy);
            if px < 0 || py < 0 || px >= w || py >= h { continue; }
            let o = ((py * w + px) * 4) as usize;
            for c in 0..3 { sum[c] += picture.pixels[o + 2 - c] as u32; }
            n += 1;
        } }
        (n > 0).then(|| format!("#{:02X}{:02X}{:02X}", sum[0] / n, sum[1] / n, sum[2] / n))
    });
    st.draw.picking = Some((job, id));
    st.tool = Tool::Select;
}
fn picked(st: &mut EditorState) {
    let Some((mut job, id)) = st.draw.picking.take() else { return };
    match job.take() {
        Some(Some(hex)) => {
            if st.chosen.items.contains(&id) { inspector::change_key(st, &hex); }
        }
        Some(None) => {}
        None if !job.over() => st.draw.picking = Some((job, id)),
        None => {}
    }
}
