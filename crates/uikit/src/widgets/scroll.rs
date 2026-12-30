use crate::geom::*;
use crate::layout::*;
use crate::ui::{Response, Ui};

impl Ui {
    /// A column that scrolls when it is taller than its place (give it `grow` or a height). The wheel glides; a thin bar
    /// shows while it moves.
    #[track_caller]
    pub fn scroll<R>(&mut self, l: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.scroll_id(id, l, f) }
    /// The same under a name of your own (`Id::new("library")`), to move it with `scroll_top`.
    pub fn scroll_id<R>(&mut self, id: Id, l: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { self.scrolling(id, l, false, f) }
    /// A row that scrolls sideways.
    #[track_caller]
    pub fn scroll_row<R>(&mut self, l: Lay, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.scrolling(id, l, true, f) }
    pub fn scroll_offset(&self, id: Id) -> f32 { self.scrolls.get(&id).map_or(0.0, |s| s.at) }
    /// Moves a scroll area there (gliding, or at once).
    pub fn scroll_top(&mut self, id: Id, y: f32, glide: bool) { let s = self.scrolls.entry(id).or_default(); s.to = y.max(0.0); if !glide { s.at = s.to; } self.again = true; }
    /// Scrolls whatever this widget lies in until it shows.
    pub fn show_widget(&mut self, id: Id) { self.scroll_to(id); }

    fn scrolling<R>(&mut self, id: Id, l: Lay, wide: bool, f: impl FnOnce(&mut Ui) -> R) -> R {
        let (now, dt, frame) = (self.now, self.dt(), self.frame_no());
        let s = self.scrolls.entry(id).or_default();
        if s.seen != frame {
            s.seen = frame;
            s.wide = wide;
            if s.at != s.to {
                s.at += (s.to - s.at) * (1.0 - (-dt * 17.0).exp());
                if (s.at - s.to).abs() < 0.4 { s.at = s.to; }
                s.moved = now;
            }
        }
        let s = *s;
        self.moving |= s.at != s.to;
        let bar = id.with("bar");
        self.boxed(id, if wide { Kind::Row } else { Kind::Col }, l, Sense::SCROLL, |ui| {
            let k = ui.scale;
            let at = (s.at * k).round() / k;
            let n = ui.me();
            n.scroll = Some(if wide { vec2(at, 0.0) } else { vec2(0.0, at) });
            n.scroll_x = wide;
            let r = f(ui);
            if s.most() > 1.0 { ui.scroll_bar(id, bar, s, wide); }
            r
        })
    }
    fn scroll_bar(&mut self, id: Id, bar: Id, s: crate::ui::ScrollState, wide: bool) {
        let b = self.respond(bar, Sense::DRAG);
        let over = self.hot.contains(&id);
        let long = if wide { b.rect.w } else { b.rect.h } - 6.0;
        let thumb = (long * s.view / s.content.max(1.0)).max(28.0).min(long.max(28.0));
        let room = (long - thumb).max(1.0);
        if b.down {
            let along = |p: Vec2| if wide { if self.rtl { b.rect.right() - p.x } else { p.x - b.rect.x } } else { p.y - b.rect.y };
            let p = along(b.pointer) - 3.0;
            #[derive(Default)]
            struct Grip(f32);
            if b.pressed { let start = room * s.at / s.most(); let g = if p >= start && p <= start + thumb { p - start } else { thumb / 2.0 }; self.keep(bar, Grip(g)); }
            let g = self.state::<Grip>(bar).0;
            let st = self.scrolls.get_mut(&id).expect("made above");
            st.to = ((p - g) / room * s.most()).clamp(0.0, s.most());
            if st.at != st.to { st.at = st.to; self.again = true; }
        }
        // Shown while it moves and a little after, and while the pointer is near it.
        let left = 0.9 - (self.now - s.moved);
        let awake = s.moved > 0.0 && left > 0.0;
        if awake { self.repaint_after((left * 1000.0) as u32 + 10); }
        let a = self.anim(bar.with("a"), if b.hovered || b.down { 1.0 } else if awake { 0.75 } else if over { 0.35 } else { 0.0 }, 220.0);
        let fat = self.anim(bar.with("w"), (b.hovered || b.down) as u8 as f32, 130.0);
        let c = self.theme.control_stroke.fade(a);
        let l = if wide { lay().h(10.0).float(Align::Stretch, Align::End) } else { lay().w(10.0).float(Align::End, Align::Stretch) };
        self.canvas_id(bar, l, Sense::DRAG, |p, _| {
            if a <= 0.01 { return; }
            let (z, w) = (p.size(), 3.5 + 3.0 * fat);
            let at = 3.0 + room * (s.at / s.most()).clamp(0.0, 1.0);
            let r = if wide { p.flip(rect(at, z.y - w - 1.5, thumb, w)) } else { p.flip(rect(z.x - w - 1.5, at, w, thumb)) };
            p.fill(r, w / 2.0, c);
        });
        if let Some(n) = self.tree.nodes.last_mut() { n.still = true; }
    }

    /// Thousands of rows of one height, of which only the ones in sight are written. Inside any `scroll`.
    #[track_caller]
    pub fn rows(&mut self, count: usize, height: f32, gap: f32, mut f: impl FnMut(&mut Ui, usize)) {
        let id = self.id();
        self.window_rows(id, count, height, gap, lay(), |ui, i, width| { ui.fixed(i as u64, rect(0.0, i as f32 * (height + gap), width, height), |ui| f(ui, i)); });
    }
    /// The same in columns: as many as fit when none is narrower than `least`; `height` from a cell's width.
    #[track_caller]
    pub fn cells(&mut self, count: usize, least: f32, gap: f32, height: impl Fn(f32) -> f32, mut f: impl FnMut(&mut Ui, usize)) {
        let id = self.id();
        let w = self.rect_of(id).map_or(0.0, |r| r.w);
        if w <= 0.0 { self.node(id, Kind::Free, lay(), Sense::NONE); return; }
        let cols = columns(w, least, gap);
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        let h = height(cw);
        self.window_rows(id, count.div_ceil(cols), h, gap, lay(), |ui, row, _| {
            for i in row * cols..((row + 1) * cols).min(count) { ui.fixed(i as u64, rect((i % cols) as f32 * (cw + gap), row as f32 * (h + gap), cw, h), |ui| f(ui, i)); }
        });
    }
    fn fixed(&mut self, n: u64, at: Rect, f: impl FnOnce(&mut Ui)) {
        let id = self.me().id.with(("cell", n));
        self.boxed(id, Kind::Col, lay(), Sense::NONE, |ui| { ui.me().fixed = at; f(ui); });
    }
    fn window_rows(&mut self, id: Id, count: usize, height: f32, gap: f32, l: Lay, mut f: impl FnMut(&mut Ui, usize, f32)) {
        let pitch = height + gap;
        let whole = (count as f32 * pitch - gap).max(0.0);
        // Where it stood, moved by what its scroll area has moved since.
        let (from, to, width) = match self.seen_node(id) {
            Some(n) if n.rect.w > 0.0 => {
                let mut moved = 0.0;
                let (mut i, mut view) = (n.parent, None);
                while i != NONE {
                    let p = &self.prev.nodes[i as usize];
                    if let Some(off) = p.scroll { moved = self.scrolls.get(&p.id).map_or(0.0, |s| s.at) - off.y; view = Some(p.rect); break; }
                    i = p.parent;
                }
                let v = view.unwrap_or(Rect::of_size(self.size));
                let top = v.y - n.rect.y + moved;
                (((top / pitch).floor() as isize - 1).max(0) as usize, (((top + v.h) / pitch).ceil() as isize + 1).max(0) as usize, n.rect.w)
            }
            _ => (0, (self.size.y / pitch.max(1.0)) as usize + 1, 0.0),
        };
        let (from, to) = (from.min(count), to.min(count));
        self.rows.push((id, from, to, count, pitch));
        self.depends_on_size(id);
        self.boxed(id, Kind::Free, l.h(whole), Sense::NONE, |ui| for i in from..to { f(ui, i, width); });
    }

    /// A handle between two parts of a page: drag it and `size` (the part before it, or after it when `after`) follows.
    #[track_caller]
    pub fn splitter(&mut self, size: &mut f32, least: f32, most: f32, after: bool) -> Response {
        let id = self.id();
        let across = self.me().kind != Kind::Row;
        let mut r = self.respond(id, Sense::DRAG);
        if r.dragged || r.drag_ended {
            #[derive(Default)]
            struct From(f32, f32);
            let p = if across { r.pointer.y } else if self.rtl { -r.pointer.x } else { r.pointer.x };
            if r.drag_started { self.keep(id, From(*size, p - if across { r.delta.y } else if self.rtl { -r.delta.x } else { r.delta.x })); }
            let f = self.state::<From>(id);
            let to = (f.0 + (p - f.1) * if after { -1.0 } else { 1.0 }).clamp(least, most.max(least));
            if to != *size { *size = to; r.changed = true; }
        }
        let h = self.fade(id.with("h"), r.hovered || r.down);
        let (rest, lit) = (self.theme.stroke, self.theme.accent);
        self.canvas_id(id, if across { lay().h(9.0).wide() } else { lay().w(9.0).tall() }, Sense::DRAG, |p, _| {
            let (s, c) = (p.size(), rest.mix(lit, h));
            let long = 36.0 + 12.0 * h;
            p.fill(if across { Rect::around(p.rect().center(), long.min(s.x), 3.0) } else { Rect::around(p.rect().center(), 3.0, long.min(s.y)) }, 1.5, c);
        });
        if let Some(n) = self.tree.nodes.last_mut() { n.cursor = Some(if across { Cursor::SizeY } else { Cursor::SizeX }); }
        r
    }
}
