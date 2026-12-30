//! The layout: a frame's boxes as a tree, sized like flexbox. Everything is said in start and end; a right-to-left box
//! puts its start on the right when it is placed.
use crate::geom::*;
use crate::gpu::Op;
use crate::text::{Fonts, Text};

/// A stable name for a widget from one frame to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Id(pub u64);
impl Id {
    pub fn new(of: impl std::hash::Hash) -> Id { Id(0).with(of) }
    pub fn with(self, of: impl std::hash::Hash) -> Id {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.0.hash(&mut h);
        of.hash(&mut h);
        Id(h.finish() | 1)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Len {
    /// As big as its content; across its parent's direction it stretches when the parent stretches.
    #[default] Auto,
    /// As big as its content, never stretched.
    Fit,
    Px(f32),
    /// A share of what is left.
    Grow(f32),
    /// A part (0..1) of the parent's inside.
    Pct(f32),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align { Start, Center, End, Stretch }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Justify { #[default] Start, Center, End, Between }

/// How a box is sized, how it places what is inside, and how it looks. Start one with `lay()`.
#[derive(Clone, Copy, Debug)]
pub struct Lay {
    pub(crate) w: Len, pub(crate) h: Len, pub(crate) flex: f32,
    pub(crate) min: Vec2, pub(crate) max: Vec2, pub(crate) aspect: f32,
    pub(crate) gap: Vec2, pub(crate) pad: [f32; 4],
    pub(crate) align: Option<Align>, pub(crate) justify: Justify, pub(crate) me: Option<Align>,
    pub(crate) bg: Option<Fill>, pub(crate) radius: f32, pub(crate) stroke: Option<(Color, f32)>, pub(crate) shadow: f32,
    pub(crate) clip: bool, pub(crate) fade: f32, pub(crate) zoom: f32, pub(crate) shift: Vec2,
    pub(crate) float: Option<(Align, Align)>, pub(crate) drag_window: bool,
}
pub fn lay() -> Lay {
    Lay { w: Len::Auto, h: Len::Auto, flex: 0.0, min: Vec2::ZERO, max: vec2(f32::INFINITY, f32::INFINITY), aspect: 0.0, gap: Vec2::ZERO, pad: [0.0; 4], align: None, justify: Justify::Start, me: None,
        bg: None, radius: 0.0, stroke: None, shadow: 0.0, clip: false, fade: 1.0, zoom: 1.0, shift: Vec2::ZERO, float: None, drag_window: false }
}
impl Default for Lay { fn default() -> Lay { lay() } }
impl Lay {
    pub fn w(mut self, px: f32) -> Lay { self.w = Len::Px(px); self }
    pub fn h(mut self, px: f32) -> Lay { self.h = Len::Px(px); self }
    pub fn size(self, w: f32, h: f32) -> Lay { self.w(w).h(h) }
    pub fn width(mut self, l: Len) -> Lay { self.w = l; self }
    pub fn height(mut self, l: Len) -> Lay { self.h = l; self }
    /// Takes what is left along the parent's direction (shared by weight with the others that grow).
    pub fn grow(self) -> Lay { self.weight(1.0) }
    pub fn weight(mut self, share: f32) -> Lay { self.flex = share; self }
    /// All of the parent's width / height.
    pub fn wide(mut self) -> Lay { self.w = Len::Grow(1.0); self }
    pub fn tall(mut self) -> Lay { self.h = Len::Grow(1.0); self }
    pub fn fill(self) -> Lay { self.wide().tall() }
    /// Only as big as its content.
    pub fn fit(mut self) -> Lay { self.w = Len::Fit; self.h = Len::Fit; self }
    pub fn fit_w(mut self) -> Lay { self.w = Len::Fit; self }
    pub fn min_w(mut self, px: f32) -> Lay { self.min.x = px; self }
    pub fn min_h(mut self, px: f32) -> Lay { self.min.y = px; self }
    pub fn max_w(mut self, px: f32) -> Lay { self.max.x = px; self }
    pub fn max_h(mut self, px: f32) -> Lay { self.max.y = px; self }
    /// Its height from its width (`w / h`).
    pub fn aspect(mut self, w_by_h: f32) -> Lay { self.aspect = w_by_h; self }
    /// Between children (between lines too, in a wrap or a grid).
    pub fn gap(mut self, px: f32) -> Lay { self.gap = vec2(px, px); self }
    pub fn gaps(mut self, x: f32, y: f32) -> Lay { self.gap = vec2(x, y); self }
    pub fn pad(mut self, px: f32) -> Lay { self.pad = [px; 4]; self }
    pub fn pad_xy(mut self, x: f32, y: f32) -> Lay { self.pad = [x, y, x, y]; self }
    /// Start, top, end, bottom.
    pub fn pads(mut self, start: f32, top: f32, end: f32, bottom: f32) -> Lay { self.pad = [start, top, end, bottom]; self }
    /// Where children sit across the direction. A row centres, a column stretches, unless told.
    pub fn align(mut self, a: Align) -> Lay { self.align = Some(a); self }
    /// Where children sit along the direction.
    pub fn justify(mut self, j: Justify) -> Lay { self.justify = j; self }
    pub fn center(self) -> Lay { self.align(Align::Center).justify(Justify::Center) }
    /// This box's own place across its parent's direction.
    pub fn me(mut self, a: Align) -> Lay { self.me = Some(a); self }
    pub fn bg(mut self, f: impl Into<Fill>) -> Lay { self.bg = Some(f.into()); self }
    pub fn radius(mut self, px: f32) -> Lay { self.radius = px; self }
    pub fn stroke(mut self, c: Color, w: f32) -> Lay { self.stroke = Some((c, w)); self }
    /// A soft shadow, `px` how far it spreads.
    pub fn shadow(mut self, px: f32) -> Lay { self.shadow = px; self }
    /// Nothing inside shows outside it (by its rounded corners).
    pub fn clip(mut self) -> Lay { self.clip = true; self }
    pub fn fade(mut self, opacity: f32) -> Lay { self.fade = opacity; self }
    /// Drawn bigger or smaller round its middle; the layout does not change.
    pub fn zoom(mut self, k: f32) -> Lay { self.zoom = k; self }
    /// Drawn (and pressed) this far from its place, towards the end and down.
    pub fn shift(mut self, x: f32, y: f32) -> Lay { self.shift = vec2(x, y); self }
    /// Out of the flow, over the parent's whole box (its padding too): at these edges, `Stretch` fills.
    pub fn float(mut self, x: Align, y: Align) -> Lay { self.float = Some((x, y)); self }
    pub fn over(self) -> Lay { self.float(Align::Stretch, Align::Stretch) }
    /// Dragging it moves the window, a double click maximises it.
    pub fn drag_window(mut self) -> Lay { self.drag_window = true; self }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum Kind { #[default] Row, Col, Stack, Wrap, /** So many columns; or 0 and the narrowest a column may be. */ Grid(u32, f32), /** Children are at fixed places: `Node::fixed`. */ Free }

/// What a widget listens to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sense(pub(crate) u16);
impl Sense {
    pub const NONE: Sense = Sense(0);
    pub const HOVER: Sense = Sense(1);
    pub const CLICK: Sense = Sense(1 | 2);
    pub const DRAG: Sense = Sense(1 | 4);
    /// Tab stops here; Enter and Space press it.
    pub const FOCUS: Sense = Sense(8);
    /// A frame for every move of the pointer over it (others only learn that it came and went).
    pub const MOVE: Sense = Sense(1 | 16);
    /// Takes the wheel (`Response::wheel`) instead of what scrolls around it.
    pub const WHEEL: Sense = Sense(1 | 32);
    /// Files dragged from Windows may be dropped on it.
    pub const FILES: Sense = Sense(64);
    /// Something dragged inside the window may be dropped on it.
    pub const DROP: Sense = Sense(128);
    pub(crate) const SCROLL: Sense = Sense(256);
    /// Only stops the pointer: nothing under it is reached.
    pub const BLOCK: Sense = Sense(512);
    pub(crate) const TEXT: Sense = Sense(1024);
    pub fn has(self, o: Sense) -> bool { self.0 & o.0 == o.0 }
    pub(crate) fn any(self, o: Sense) -> bool { self.0 & o.0 & !1 != 0 }
}
impl std::ops::BitOr for Sense { type Output = Sense; fn bitor(self, o: Sense) -> Sense { Sense(self.0 | o.0) } }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor { #[default] Arrow, Hand, Text, SizeX, SizeY, SizeAll, SizeDiag, SizeDiag2, Cross, No, Grab, Hidden }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Caption { Drag, Min, Max, Close }

pub(crate) const NONE: u32 = u32::MAX;
pub(crate) struct Node {
    pub id: Id, pub parent: u32, pub first: u32, pub last: u32, pub next: u32,
    pub lay: Lay, pub kind: Kind, pub rtl: bool, pub off: bool,
    pub sense: Sense, pub cursor: Option<Cursor>, pub caption: Option<Caption>,
    pub text: Option<Box<(Text<'static>, Color)>>, pub laid: Option<crate::text::LaidRef>,
    pub fixed: Rect,
    /// Drawn right after its own fill, under its children.
    pub ops: std::ops::Range<u32>,
    /// How far the content is scrolled; None: does not scroll.
    pub scroll: Option<Vec2>, pub scroll_x: bool,
    /// Stays put while its scrolling parent moves (its bar).
    pub still: bool,
    pub name: Option<Box<str>>, pub role: Role,
    // What the layout works out.
    pub rect: Rect, pub clip: Rect, pub content: Vec2,
    min_w: f32, pref_w: f32, pref_h: f32,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role { #[default] Group, Button, Toggle, Slider, Field, Choice, Link, Image, Text, Dialog }

impl Node {
    pub fn new(id: Id, parent: u32, kind: Kind, lay: Lay, rtl: bool) -> Node {
        Node { id, parent, first: NONE, last: NONE, next: NONE, lay, kind, rtl, off: false, sense: Sense::NONE, cursor: None, caption: None, text: None, laid: None, fixed: Rect::ZERO, ops: 0..0, scroll: None, scroll_x: false,
            still: false, name: None, role: Role::Group, rect: Rect::ZERO, clip: Rect::ZERO, content: Vec2::ZERO, min_w: 0.0, pref_w: 0.0, pref_h: 0.0 }
    }
    fn wlen(&self, parent: Kind) -> Len { if self.lay.flex > 0.0 && parent == Kind::Row { Len::Grow(self.lay.flex) } else { self.lay.w } }
    fn hlen(&self, parent: Kind) -> Len { if self.lay.flex > 0.0 && parent == Kind::Col { Len::Grow(self.lay.flex) } else { self.lay.h } }
    fn align(&self) -> Align { self.lay.align.unwrap_or(match self.kind { Kind::Row | Kind::Wrap => Align::Center, _ => Align::Stretch }) }
}

/// Where a floating layer goes.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Place {
    Window,
    /// Beside a box: below (or above when there is no room), start edges together, moved in to fit.
    Beside { anchor: Rect, side: Side, gap: f32, match_w: bool },
    At(Vec2),
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Side { /** Start edges together. */ #[default] Below, /** Centred. */ BelowCenter, BelowEnd, Above, AboveCenter, /** Beside it, towards the end. */ End }

#[derive(Default)]
pub(crate) struct Tree { pub nodes: Vec<Node>, pub layers: Vec<(u32, Place, /* modal */ bool)>, pub ops: Vec<Op> }

struct Kids<'a>(&'a [Node], u32);
impl Iterator for Kids<'_> { type Item = u32; fn next(&mut self) -> Option<u32> { let i = self.1; if i == NONE { None } else { self.1 = self.0[i as usize].next; Some(i) } } }

impl Tree {
    pub fn clear(&mut self) { self.nodes.clear(); self.layers.clear(); self.ops.clear(); }
    pub fn add(&mut self, n: Node) -> u32 {
        let (i, p) = (self.nodes.len() as u32, n.parent);
        self.nodes.push(n);
        if p != NONE {
            let last = self.nodes[p as usize].last;
            if last == NONE { self.nodes[p as usize].first = i } else { self.nodes[last as usize].next = i }
            self.nodes[p as usize].last = i;
        }
        i
    }
    pub fn kids(&self, i: u32) -> impl Iterator<Item = u32> + '_ { Kids(&self.nodes, self.nodes[i as usize].first) }
    fn flow(&self, i: u32) -> Vec<u32> { self.kids(i).filter(|&k| self.nodes[k as usize].lay.float.is_none()).collect() }

    pub fn layout(&mut self, f: &mut Fonts, window: Vec2, scale: f32) {
        for l in 0..self.layers.len() {
            let (root, place, _) = self.layers[l];
            self.measure_w(root, f);
            let edge = if matches!(place, Place::Window) { 0.0 } else { 8.0 };
            let room = window - vec2(2.0 * edge, 2.0 * edge);
            let n = &self.nodes[root as usize];
            let (rtl, lw, lh) = (n.rtl, n.lay.w, n.lay.h);
            let (mut w, tall) = match place { Place::Window => (room.x, true), _ => (n.pref_w, false) };
            if let Len::Px(px) = lw { w = px; }
            if let Place::Beside { anchor, match_w: true, .. } = place { w = w.max(anchor.w); }
            self.set_w(root, w.min(room.x).ceil(), f);
            let mut h = self.measure_h(root, f);
            if let Len::Px(px) = lh { h = px; }
            if tall { h = room.y; }
            h = h.min(room.y);
            let size = vec2(self.nodes[root as usize].rect.w, h);
            let (pos, h) = spot(place, size, window, edge, rtl);
            self.set_h(root, h, f);
            self.place(root, pos, Rect::of_size(window), scale);
        }
    }

    /// The narrowest and the natural width of each box, from the inside out.
    fn measure_w(&mut self, i: u32, f: &mut Fonts) {
        let mut k = self.nodes[i as usize].first;
        while k != NONE { self.measure_w(k, f); k = self.nodes[k as usize].next; }
        let n = &self.nodes[i as usize];
        let (mut min, mut pref) = (0.0f32, 0.0f32);
        if let Some(t) = &n.text {
            pref = f.lay(&t.0, f32::INFINITY, n.rtl).size.x;
            min = if t.0.lines == 1 { pref.min(t.0.size * 1.6) } else { pref.min(t.0.size * 5.0) };
        } else {
            let mut count = 0.0;
            for k in self.kids(i) {
                let c = &self.nodes[k as usize];
                if c.lay.float.is_some() { continue; }
                count += 1.0;
                if n.kind == Kind::Row || n.kind == Kind::Wrap { pref += c.pref_w; if n.kind == Kind::Row { min += c.min_w } else { min = min.max(c.min_w) } } else { min = min.max(c.min_w); pref = pref.max(c.pref_w); }
            }
            let gaps = n.lay.gap.x * (count - 1.0f32).max(0.0);
            match n.kind {
                Kind::Row => { min += gaps; pref += gaps; }
                Kind::Wrap => pref += gaps,
                Kind::Grid(0, least) => { min = least; pref = pref.max(least) * count.max(1.0) + gaps; }
                Kind::Grid(c, _) => { let c = c as f32; let g = n.lay.gap.x * (c - 1.0); min = min * c + g; pref = pref * c + g; }
                Kind::Free => { pref = n.fixed.w; min = 0.0; }
                _ => {}
            }
        }
        let pad = n.lay.pad[0] + n.lay.pad[2];
        (min, pref) = (min + pad, pref + pad);
        if n.scroll_x { min = pad; }
        if let Len::Px(w) = n.lay.w { (min, pref) = (w, w); }
        if n.lay.aspect > 0.0 && let Len::Px(h) = n.lay.h { pref = pref.max(h * n.lay.aspect); }
        let hold = |v: f32| v.max(n.lay.min.x).min(n.lay.max.x);
        (min, pref) = (hold(min), hold(pref));
        let n = &mut self.nodes[i as usize];
        (n.min_w, n.pref_w) = (min.min(pref), pref);
    }

    fn set_w(&mut self, i: u32, w: f32, f: &mut Fonts) {
        let n = &mut self.nodes[i as usize];
        n.rect.w = w.max(0.0);
        let (kind, l, align) = (n.kind, n.lay, n.align());
        let mut inner = (w - l.pad[0] - l.pad[2]).max(0.0);
        if n.scroll_x { inner = inner.max(n.pref_w - l.pad[0] - l.pad[2]); }
        n.content.x = inner + l.pad[0] + l.pad[2];
        let kids = self.flow(i);
        match kind {
            Kind::Row => {
                let items: Vec<Item> = kids.iter().map(|&k| { let c = &self.nodes[k as usize]; Item::new(c.wlen(kind), c.min_w, c.pref_w, c.lay.min.x, c.lay.max.x, inner) }).collect();
                for (&k, w) in kids.iter().zip(share(items, inner - l.gap.x * (kids.len() as f32 - 1.0).max(0.0))) { self.set_w(k, w, f); }
            }
            Kind::Grid(..) => {
                let cols = self.cols(i, inner);
                let cw = (inner - l.gap.x * (cols as f32 - 1.0)) / cols as f32;
                for k in kids {
                    let c = &self.nodes[k as usize];
                    let w = match c.lay.w { Len::Px(p) => p.min(cw), Len::Fit => c.pref_w.min(cw), Len::Pct(p) => cw * p, _ => cw }.min(c.lay.max.x);
                    self.set_w(k, w, f);
                }
            }
            Kind::Free => for k in kids { let w = self.nodes[k as usize].fixed.w; self.set_w(k, w, f); },
            _ => for k in kids {
                let c = &self.nodes[k as usize];
                let stretch = c.lay.me.unwrap_or(align) == Align::Stretch && kind != Kind::Wrap;
                let w = match c.wlen(kind) { Len::Px(p) => p, Len::Pct(p) => inner * p, Len::Grow(_) => inner, Len::Auto if stretch => inner, _ => c.pref_w.min(inner) };
                let w = w.max(c.lay.min.x).min(c.lay.max.x);
                self.set_w(k, w, f);
            },
        }
        let floats: Vec<u32> = self.kids(i).filter(|&k| self.nodes[k as usize].lay.float.is_some()).collect();
        for k in floats {
            let c = &self.nodes[k as usize];
            let fill = c.lay.float.unwrap().0 == Align::Stretch;
            let w = match c.lay.w { Len::Px(p) => p, Len::Pct(p) => w * p, Len::Grow(_) => w, _ if fill => w, _ => c.pref_w.min(w) };
            self.set_w(k, w.max(c.lay.min.x).min(c.lay.max.x), f);
        }
    }
    fn cols(&self, i: u32, inner: f32) -> usize {
        let n = &self.nodes[i as usize];
        match n.kind { Kind::Grid(0, least) => columns(inner, least, n.lay.gap.x), Kind::Grid(c, _) => c.max(1) as usize, _ => 1 }
    }

    /// The natural height, once the widths are set.
    fn measure_h(&mut self, i: u32, f: &mut Fonts) -> f32 {
        let kids = self.flow(i);
        let hs: Vec<f32> = kids.iter().map(|&k| self.measure_h(k, f)).collect();
        let n = &self.nodes[i as usize];
        let (l, w, kind, fixed) = (n.lay, n.rect.w, n.kind, n.fixed);
        let inner = (w - l.pad[0] - l.pad[2]).max(0.0);
        let gaps = |c: usize| l.gap.y * (c as f32 - 1.0).max(0.0);
        let mut h = if let Some(t) = &n.text {
            // On one line when it fits: as it was measured.
            let one = f.lay(&t.0, f32::INFINITY, n.rtl);
            let l = if one.size.x <= inner + 0.5 && !t.0.s.contains('\n') { one } else { f.lay(&t.0, inner, n.rtl) };
            let y = l.size.y;
            self.nodes[i as usize].laid = Some(l);
            y
        } else {
            match kind {
                Kind::Col => hs.iter().sum::<f32>() + gaps(hs.len()),
                Kind::Wrap => { let lines = self.lines(i, &kids); lines.iter().map(|r| hs[r.clone()].iter().fold(0.0f32, |a, &b| a.max(b))).sum::<f32>() + gaps(lines.len()) }
                Kind::Grid(..) => { let c = self.cols(i, inner); hs.chunks(c).map(|r| r.iter().fold(0.0f32, |a, &b| a.max(b))).sum::<f32>() + gaps(hs.len().div_ceil(c)) }
                Kind::Free => fixed.h,
                _ => hs.iter().fold(0.0f32, |a, &b| a.max(b)),
            }
        } + l.pad[1] + l.pad[3];
        if l.aspect > 0.0 { h = w / l.aspect; }
        if let Len::Px(p) = l.h { h = p; }
        h = h.max(l.min.y).min(l.max.y);
        self.nodes[i as usize].pref_h = h;
        h
    }
    /// A wrap's lines, as ranges of its children.
    fn lines(&self, i: u32, kids: &[u32]) -> Vec<std::ops::Range<usize>> {
        let n = &self.nodes[i as usize];
        let inner = n.rect.w - n.lay.pad[0] - n.lay.pad[2];
        let (mut out, mut from, mut x) = (vec![], 0, 0.0);
        for (at, &k) in kids.iter().enumerate() {
            let w = self.nodes[k as usize].rect.w;
            if at > from && x + w > inner + 0.5 { out.push(from..at); from = at; x = 0.0; }
            x += w + n.lay.gap.x;
        }
        if from < kids.len() { out.push(from..kids.len()); }
        out
    }

    fn set_h(&mut self, i: u32, h: f32, f: &mut Fonts) {
        let n = &mut self.nodes[i as usize];
        n.rect.h = h.max(0.0);
        let (kind, l, align) = (n.kind, n.lay, n.align());
        let mut inner = (h - l.pad[1] - l.pad[3]).max(0.0);
        let scroll = n.scroll.is_some() && !n.scroll_x;
        let kids = self.flow(i);
        if kind == Kind::Col {
            let items: Vec<Item> = kids.iter().map(|&k| {
                let c = &self.nodes[k as usize];
                // Only what scrolls gives way when there is no room.
                let least = if c.scroll.is_some() && !c.scroll_x { 0.0 } else { self.least_h(k) };
                Item::new(c.hlen(kind), least, c.pref_h, c.lay.min.y, c.lay.max.y, inner)
            }).collect();
            let room = inner - l.gap.y * (kids.len() as f32 - 1.0).max(0.0);
            if scroll {
                // Inside a scroll area nothing is squeezed; what grows fills the view when there is room to spare.
                let natural: f32 = items.iter().map(|i| i.pref).sum();
                let hs = if natural < room { share(items, room) } else { items.iter().map(|i| i.pref).collect() };
                for (&k, h) in kids.iter().zip(hs) { self.set_h(k, h, f); }
            } else {
                for (&k, h) in kids.iter().zip(share(items, room)) { self.set_h(k, h, f); }
            }
        } else {
            if scroll { inner = inner.max(kids.iter().fold(0.0f32, |a, &k| a.max(self.nodes[k as usize].pref_h))); }
            // In a grid of several rows "tall" is as tall as its own row.
            let cols = if matches!(kind, Kind::Grid(..)) { self.cols(i, (self.nodes[i as usize].rect.w - l.pad[0] - l.pad[2]).max(0.0)) } else { kids.len().max(1) };
            let rows: Vec<f32> = if kids.len() > cols { kids.chunks(cols).map(|r| r.iter().fold(0.0f32, |a, &k| a.max(self.nodes[k as usize].pref_h))).collect() } else { vec![inner] };
            for (n, k) in kids.into_iter().enumerate() {
                let inner = rows[n / cols];
                let c = &self.nodes[k as usize];
                let stretch = c.lay.me.unwrap_or(align) == Align::Stretch && !matches!(kind, Kind::Wrap | Kind::Grid(..) | Kind::Free) && c.lay.aspect <= 0.0;
                let h = match c.hlen(kind) { _ if kind == Kind::Free => c.fixed.h, Len::Px(p) => p, Len::Pct(p) => inner * p, Len::Grow(_) => inner, Len::Auto if stretch => inner, _ => c.pref_h };
                let h = h.max(c.lay.min.y).min(c.lay.max.y);
                self.set_h(k, h, f);
            }
        }
        let floats: Vec<u32> = self.kids(i).filter(|&k| self.nodes[k as usize].lay.float.is_some()).collect();
        for k in floats {
            let want = self.measure_h(k, f);
            let c = &self.nodes[k as usize];
            let fill = c.lay.float.unwrap().1 == Align::Stretch;
            let ch = match c.lay.h { Len::Px(p) => p, Len::Pct(p) => h * p, Len::Grow(_) => h, _ if fill => h, _ => want };
            self.set_h(k, ch, f);
        }
    }
    /// The least height a box can take without cutting what does not scroll.
    fn least_h(&self, i: u32) -> f32 {
        let n = &self.nodes[i as usize];
        if let Len::Px(p) = n.lay.h { return p; }
        if n.scroll.is_some() && !n.scroll_x { return n.lay.min.y; }
        let pad = n.lay.pad[1] + n.lay.pad[3];
        let kids = || self.kids(i).filter(|&k| self.nodes[k as usize].lay.float.is_none());
        let least = match n.kind {
            Kind::Col => { let mut c = 0; kids().map(|k| { c += 1; self.least_h(k) }).sum::<f32>() + pad + n.lay.gap.y * (c as f32 - 1.0).max(0.0) }
            Kind::Row | Kind::Stack if n.first != NONE => kids().map(|k| self.least_h(k)).fold(0.0f32, f32::max) + pad,
            _ => n.pref_h,
        };
        least.max(n.lay.min.y).min(n.pref_h)
    }

    fn place(&mut self, i: u32, at: Vec2, clip: Rect, scale: f32) {
        let snap = |v: f32| (v * scale).round() / scale;
        let n = &mut self.nodes[i as usize];
        let (w, h) = (n.rect.w, n.rect.h);
        let shift = vec2(if n.rtl { -n.lay.shift.x } else { n.lay.shift.x }, n.lay.shift.y);
        let at = at + shift;
        let (x, y) = (snap(at.x), snap(at.y));
        n.rect = rect(x, y, snap(at.x + w) - x, snap(at.y + h) - y);
        n.clip = clip;
        let (kind, l, align, rtl, mine) = (n.kind, n.lay, n.align(), n.rtl, n.rect);
        let clip = if l.clip || n.scroll.is_some() { clip.intersect(mine) } else { clip };
        let off = n.scroll.unwrap_or_default();
        let (iw, ih) = (if n.scroll_x { n.content.x - l.pad[0] - l.pad[2] } else { w - l.pad[0] - l.pad[2] }, h - l.pad[1] - l.pad[3]);
        let mut bottom = 0.0f32;
        // Where a child goes, its place given from the start edge inside the padding.
        let spot = |x: f32, y: f32, cw: f32| {
            let x = x + l.pad[0] - off.x;
            vec2(if rtl { mine.x + w - x - cw } else { mine.x + x }, mine.y + l.pad[1] + y - off.y)
        };
        let across = |a: Align, room: f32, size: f32| match a { Align::Center => (room - size) / 2.0, Align::End => room - size, _ => 0.0 };
        let kids = self.flow(i);
        let size = |t: &Tree, k: u32| t.nodes[k as usize].rect.size();
        let me = |t: &Tree, k: u32| t.nodes[k as usize].lay.me.unwrap_or(align);
        match kind {
            Kind::Row => {
                let sum: f32 = kids.iter().map(|&k| size(self, k).x).sum();
                let (mut x, gap) = start(l.justify, iw, sum, l.gap.x, kids.len());
                for k in kids {
                    let s = size(self, k);
                    let y = across(me(self, k), ih, s.y);
                    self.place(k, spot(x, y, s.x), clip, scale);
                    bottom = bottom.max(y + s.y);
                    x += s.x + gap;
                }
            }
            Kind::Col => {
                let sum: f32 = kids.iter().map(|&k| size(self, k).y).sum();
                let (mut y, gap) = start(l.justify, ih, sum, l.gap.y, kids.len());
                if n_scrolls(self, i) { y = y.max(0.0); }
                for k in kids {
                    let s = size(self, k);
                    self.place(k, spot(across(me(self, k), iw, s.x), y, s.x), clip, scale);
                    bottom = y + s.y;
                    y += s.y + gap;
                }
            }
            Kind::Stack => for k in kids {
                let s = size(self, k);
                self.place(k, spot(across(me(self, k), iw, s.x), across(me(self, k), ih, s.y), s.x), clip, scale);
                bottom = bottom.max(s.y);
            },
            Kind::Wrap => {
                let mut y = 0.0;
                for r in self.lines(i, &kids) {
                    let line = &kids[r];
                    let tall = line.iter().fold(0.0f32, |a, &k| a.max(size(self, k).y));
                    let sum: f32 = line.iter().map(|&k| size(self, k).x).sum();
                    let (mut x, gap) = start(l.justify, iw, sum, l.gap.x, line.len());
                    for &k in line { let s = size(self, k); self.place(k, spot(x, y + across(me(self, k), tall, s.y), s.x), clip, scale); x += s.x + gap; }
                    y += tall + l.gap.y;
                }
                bottom = y - l.gap.y;
            }
            Kind::Grid(..) => {
                let cols = self.cols(i, iw);
                let cw = (iw - l.gap.x * (cols as f32 - 1.0)) / cols as f32;
                let mut y = 0.0;
                for line in kids.chunks(cols) {
                    let tall = line.iter().fold(0.0f32, |a, &k| a.max(size(self, k).y));
                    for (c, &k) in line.iter().enumerate() { let s = size(self, k); self.place(k, spot(c as f32 * (cw + l.gap.x) + across(me(self, k), cw, s.x), y, s.x), clip, scale); }
                    y += tall + l.gap.y;
                }
                bottom = y - l.gap.y;
            }
            Kind::Free => { for k in kids { let r = self.nodes[k as usize].fixed; self.place(k, spot(r.x, r.y, r.w), clip, scale); } bottom = ih; }
        }
        self.nodes[i as usize].content.y = bottom.max(0.0) + l.pad[1] + l.pad[3];
        let floats: Vec<u32> = self.kids(i).filter(|&k| self.nodes[k as usize].lay.float.is_some()).collect();
        for k in floats {
            let c = &self.nodes[k as usize];
            let (ax, ay) = c.lay.float.unwrap();
            let (cw, ch) = (c.rect.w, c.rect.h);
            let x = across(ax, w, cw);
            let moved = if c.still { Vec2::ZERO } else { off };
            let x = if rtl { mine.x + w - x - cw + moved.x } else { mine.x + x - moved.x };
            self.place(k, vec2(x, mine.y + across(ay, h, ch) - moved.y), clip, scale);
        }
    }
}
fn n_scrolls(t: &Tree, i: u32) -> bool { t.nodes[i as usize].scroll.is_some() }
/// How many columns fit when none is narrower than `least`.
pub(crate) fn columns(w: f32, least: f32, gap: f32) -> usize { (((w + gap + 0.5) / (least + gap)) as usize).max(1) }

/// The first child's place and the space between, for what is left over.
fn start(j: Justify, room: f32, sum: f32, gap: f32, n: usize) -> (f32, f32) {
    let left = room - sum - gap * (n as f32 - 1.0).max(0.0);
    match j {
        Justify::Center => (left / 2.0, gap),
        Justify::End => (left, gap),
        Justify::Between if n > 1 && left > 0.0 => (0.0, gap + left / (n as f32 - 1.0)),
        _ => (0.0, gap),
    }
}

struct Item { grow: f32, min: f32, pref: f32, max: f32 }
impl Item {
    fn new(l: Len, min: f32, pref: f32, own_min: f32, own_max: f32, inner: f32) -> Item {
        let fixed = |v: f32| { let v = v.max(own_min).min(own_max); Item { grow: 0.0, min: v, pref: v, max: v } };
        match l {
            Len::Px(p) => fixed(p),
            Len::Pct(p) => fixed(inner * p),
            Len::Grow(g) => Item { grow: g, min: min.max(own_min).min(own_max), pref: pref.max(own_min).min(own_max), max: own_max },
            _ => Item { grow: 0.0, min: min.min(pref), pref, max: own_max },
        }
    }
}
/// Sizes along a direction: what grows shares what is left; when there is too little, what can shrink gives way in proportion.
fn share(items: Vec<Item>, room: f32) -> Vec<f32> {
    let mut out: Vec<f32> = items.iter().map(|i| if i.grow > 0.0 { i.min } else { i.pref }).collect();
    let used: f32 = out.iter().sum();
    if used > room {
        let give: f32 = items.iter().filter(|i| i.grow == 0.0).map(|i| i.pref - i.min).sum();
        let k = if give > 0.0 { ((used - room) / give).min(1.0) } else { 0.0 };
        for (o, i) in out.iter_mut().zip(&items) { if i.grow == 0.0 { *o -= (i.pref - i.min) * k; } }
        return out;
    }
    let mut held = vec![false; items.len()];
    loop {
        let weights: f32 = items.iter().zip(&held).filter(|(i, h)| i.grow > 0.0 && !**h).map(|(i, _)| i.grow).sum();
        if weights <= 0.0 { return out; }
        let taken: f32 = items.iter().zip(&held).zip(&out).filter(|((i, h), _)| i.grow == 0.0 || **h).map(|(_, o)| *o).sum();
        let each = (room - taken).max(0.0) / weights;
        let mut again = false;
        for (n, i) in items.iter().enumerate() {
            if i.grow == 0.0 || held[n] { continue; }
            let want = i.grow * each;
            out[n] = want.max(i.min).min(i.max);
            if out[n] > want { held[n] = true; again = true; }
        }
        if !again {
            for (n, i) in items.iter().enumerate() { if i.grow > 0.0 && !held[n] && out[n] < i.grow * each { held[n] = true; again = true; } }
            if !again { return out; }
        }
    }
}

/// A layer's corner, and its height when it has to give way.
fn spot(p: Place, s: Vec2, window: Vec2, edge: f32, rtl: bool) -> (Vec2, f32) {
    let hold = |v: f32, size: f32, room: f32| v.min(room - edge - size).max(edge);
    match p {
        Place::Window => (Vec2::ZERO, s.y),
        Place::At(p) => {
            let x = if rtl { p.x - s.x } else { p.x };
            (vec2(hold(x, s.x, window.x), hold(if p.y + s.y > window.y - edge { p.y - s.y } else { p.y }, s.y, window.y)), s.y)
        }
        Place::Beside { anchor: a, side, gap, .. } => {
            let (left, right) = (a.x, a.right() - s.x);
            if side == Side::End {
                let (after, before) = (a.right() + gap, a.x - gap - s.x);
                let fits_after = after + s.x <= window.x - edge;
                let x = if rtl { if before >= edge || !fits_after { before } else { after } } else if fits_after || before < edge { after } else { before };
                return (vec2(hold(x, s.x, window.x), hold(a.y - 6.0, s.y, window.y)), s.y);
            }
            let x = match side { Side::BelowCenter | Side::AboveCenter => a.x + (a.w - s.x) / 2.0, Side::BelowEnd => if rtl { left } else { right }, _ => if rtl { right } else { left } };
            let (below, above) = (window.y - edge - a.bottom() - gap, a.y - gap - edge);
            let up = if matches!(side, Side::Above | Side::AboveCenter) { s.y <= above || above >= below } else { s.y > below && above > below };
            let h = s.y.min(if up { above } else { below }).max(0.0);
            (vec2(hold(x, s.x, window.x), if up { a.y - gap - h } else { a.bottom() + gap }), h)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn px(p: f32) -> Item { Item::new(Len::Px(p), 0.0, 0.0, 0.0, f32::INFINITY, 100.0) }
    fn grow(g: f32, min: f32, max: f32) -> Item { Item::new(Len::Grow(g), min, min, 0.0, max, 100.0) }
    fn auto(min: f32, pref: f32) -> Item { Item::new(Len::Auto, min, pref, 0.0, f32::INFINITY, 100.0) }
    #[test]
    fn shares() {
        assert_eq!(share(vec![px(20.0), grow(1.0, 0.0, 1e9), grow(3.0, 0.0, 1e9)], 100.0), [20.0, 20.0, 60.0]);
        assert_eq!(share(vec![grow(1.0, 70.0, 1e9), grow(1.0, 0.0, 1e9)], 100.0), [70.0, 30.0]);
        assert_eq!(share(vec![grow(1.0, 0.0, 10.0), grow(1.0, 0.0, 1e9)], 100.0), [10.0, 90.0]);
        assert_eq!(share(vec![auto(20.0, 80.0), auto(40.0, 40.0)], 100.0), [60.0, 40.0]);
        assert_eq!(share(vec![auto(50.0, 80.0), px(80.0)], 100.0), [50.0, 80.0]);
    }
    #[test]
    fn mirrored_and_floating() {
        let mut t = Tree::default();
        let mut f = Fonts::new().unwrap();
        let root = t.add(Node::new(Id(1), NONE, Kind::Row, lay().pad(10.0).gap(5.0), true));
        t.layers.push((root, Place::Window, false));
        let a = t.add(Node::new(Id(3), root, Kind::Col, lay().size(50.0, 20.0), true));
        let b = t.add(Node::new(Id(5), root, Kind::Col, lay().grow().tall(), true));
        let c = t.add(Node::new(Id(7), root, Kind::Col, lay().size(8.0, 8.0).float(Align::End, Align::End), true));
        t.layout(&mut f, vec2(200.0, 100.0), 1.0);
        let r = |i: u32| t.nodes[i as usize].rect;
        assert_eq!(r(a), rect(140.0, 40.0, 50.0, 20.0));
        assert_eq!(r(b), rect(10.0, 10.0, 125.0, 80.0));
        assert_eq!(r(c), rect(0.0, 92.0, 8.0, 8.0));
    }
    #[test]
    fn popups_stay_in() {
        let p = |side, a: Rect| spot(Place::Beside { anchor: a, side, gap: 4.0, match_w: false }, vec2(100.0, 200.0), vec2(400.0, 300.0), 8.0, false);
        assert_eq!(p(Side::Below, rect(10.0, 10.0, 50.0, 20.0)).0, vec2(10.0, 34.0));
        assert_eq!(p(Side::Below, rect(380.0, 250.0, 10.0, 20.0)).0, vec2(292.0, 46.0));
        assert_eq!(p(Side::Below, rect(10.0, 100.0, 50.0, 60.0)), (vec2(10.0, 164.0), 128.0));
    }
}
