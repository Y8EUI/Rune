//! What a hand on the timeline does: snapping, dragging bars and edges, copies. Times here are edit seconds.
use super::*;
use std::sync::Arc;

pub const MIN_ITEM_SECONDS: f64 = 0.1;
pub const NEW_ITEM_SECONDS: f64 = 5.;

/// The nearest mark within `tolerance` of `t`, else `t`.
pub fn snap(t: f64, marks: &[f64], tolerance: f64) -> f64 { t + snap_delta(&[t], 0., marks, tolerance) }
/// A move of `delta` changed so that one of the moving edges lands on a mark within `tolerance`.
pub fn snap_delta(moving: &[f64], delta: f64, marks: &[f64], tolerance: f64) -> f64 {
    let (mut best, mut distance) = (delta, tolerance);
    for e in moving { for m in marks {
        let d = (e + delta - m).abs();
        if d <= distance { (best, distance) = (m - e, d); }
    } }
    best
}

impl Project {
    /// Where an item's bar lies in the edit; none while all of it is cut out.
    pub fn bar(&self, item: &Item) -> Option<(f64, f64)> { self.bar_on(item, &self.starts()) }
    /// Where each part starts in the edit, and the edit's end: for `bar_on`, when many bars are asked for.
    pub fn starts(&self) -> Vec<f64> {
        let mut at = 0.;
        let mut all = Vec::with_capacity(self.parts.len() + 1);
        for i in 0..self.parts.len() { all.push(at); at += self.part_seconds(i); }
        all.push(at);
        all
    }
    pub fn bar_on(&self, item: &Item, starts: &[f64]) -> Option<(f64, f64)> {
        if item.is_sound() {
            let end = starts.last().copied().unwrap_or(0.);
            return (item.start < end).then_some((item.start, item.end.min(end)));
        }
        // Backwards, its end plays first; parts may be out of the source's order.
        self.parts.iter().enumerate().filter_map(|(i, k)| {
            let (a, b) = (k.start.max(item.start), k.end.min(item.end));
            if b - a <= 1e-9 { return None; }
            let at = starts[i];
            let of = |s: f64| if k.hold > 0. { (s - k.start) / k.length() * k.hold } else if let Some(r) = self.ramp_at(i) { r.output_at(s - k.start) }
                else if k.reversed { (k.end - s) / k.speed } else { (s - k.start) / k.speed };
            let (x, y) = (at + of(a), at + of(b));
            Some((x.min(y), x.max(y)))
        }).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }
    /// What a dragged edge may land on: the ends, the cuts, the playhead, the shown markers and the other bars' edges.
    pub fn snap_marks(&self, moving: &[Id], playhead: f64) -> Vec<f64> {
        let starts = self.starts();
        let mut marks = vec![playhead];
        marks.extend(&starts);
        marks.extend(self.markers.iter().filter(|m| self.part_holding(**m).is_some()).map(|m| self.to_output(*m)));
        marks.extend(self.items.iter().filter(|i| !moving.contains(&i.id)).filter_map(|i| self.bar_on(i, &starts)).flat_map(|(a, b)| [a, b]));
        marks
    }
    /// The nearest edge before or after the playhead (the Up and Down keys).
    pub fn jump(&self, playhead: f64, forward: bool) -> Option<f64> {
        let points = (0..=self.parts.len()).map(|i| self.part_at_output(i)).chain(self.items.iter().filter_map(|i| self.bar(i)).flat_map(|(a, b)| [a, b]));
        if forward { points.filter(|p| *p > playhead + 1e-6).reduce(f64::min) } else { points.filter(|p| *p < playhead - 1e-6).reduce(f64::max) }
    }

    /// The items with this edge dragged to an edit moment, each by as much as the first of them.
    pub fn with_bar_edges(&self, ids: &[Id], start: bool, output: f64) -> Project { self.with_bar_edges_loose(ids, start, output).settled(ids) }
    /// The same while they are still dragged: they may lie over another bar of their track.
    pub fn with_bar_edges_loose(&self, ids: &[Id], start: bool, output: f64) -> Project {
        let edge = |i: &Item| { let t = if start { i.start } else { i.end }; if i.is_sound() { t } else { self.to_output(t) } };
        let Some(first) = ids.iter().find_map(|id| self.item(*id)) else { return self.clone() };
        let delta = output - edge(first);
        let mut p = self.clone();
        for item in ids.iter().filter_map(|id| self.item(*id)) {
            if self.is_locked(item) { continue; }
            let to = lim(edge(item) + delta, 0., self.output());
            let t = if item.is_sound() { to } else { self.to_source(to).unwrap_or(if start { item.start } else { item.end }) };
            p = p.with(if start { item.starting_at(t.min(item.end - MIN_ITEM_SECONDS)) } else { item.ending_at(t.max(item.start + MIN_ITEM_SECONDS)) });
        }
        p
    }
    /// The items moved by `delta` edit seconds, keeping their lengths.
    pub fn with_bars_moved(&self, ids: &[Id], delta: f64) -> Project { self.with_bars_moved_loose(ids, delta).settled(ids) }
    pub fn with_bars_moved_loose(&self, ids: &[Id], delta: f64) -> Project {
        let mine: std::collections::HashSet<Id> = ids.iter().copied().collect();
        let (out, all) = (self.output(), self.duration());
        let mut p = self.clone();
        for item in p.items.iter_mut().filter(|i| mine.contains(&i.id) && !self.is_locked(i)) {
            let length = item.length();
            let start = if item.is_sound() { lim(item.start + delta, 0., out - length) }
                else { lim(self.to_source(lim(self.to_output(item.start) + delta, 0., out)).unwrap_or(item.start), 0., all - length) };
            let i = Arc::make_mut(item);
            (i.start, i.end) = (start, start + length);
        }
        p
    }
    /// A part's edge dragged by `delta` edit seconds: no further than its file, nor over footage another part shows; a still
    /// lasts longer or shorter.
    pub fn with_part_edge(&self, part: usize, start: bool, delta: f64) -> Project {
        let Some(k) = self.parts.get(part) else { return self.clone() };
        if k.hold > 0. { return self.with_parts(&[part], |s| s.hold = lim(s.hold + if start { -delta } else { delta }, MIN_HOLD, MAX_HOLD)); }
        let (n, from) = self.file_of(part).unwrap_or((0, 0.));
        let others = || self.parts.iter().enumerate().filter(|(i, _)| *i != part).map(|(_, o)| o);
        let lower = others().filter(|o| o.end <= k.start).map(|o| o.end).fold(from, f64::max).min(k.start);
        let upper = others().filter(|o| o.start >= k.end).map(|o| o.start).fold(from + self.sources[n].seconds, f64::min).max(k.end);
        // Backwards, the part's first picture is its source end.
        let ds = delta * k.speed * if k.reversed { -1. } else { 1. };
        let mut p = self.clone();
        let s = &mut p.parts[part];
        if start != k.reversed { s.start = lim(s.start + ds, lower, k.start.max(k.end - MIN_ITEM_SECONDS)) }
        else { s.end = lim(s.end + ds, k.end.min(k.start + MIN_ITEM_SECONDS), upper) }
        p
    }

    /// When something new at the playhead shows, in source seconds (a sound: edit seconds from the playhead).
    pub fn new_item_time(&self, playhead: f64, seconds: f64) -> (f64, f64) {
        if self.is_picture() { return (0., 0.); }
        let out = self.output();
        let at = if playhead >= out - MIN_ITEM_SECONDS { (out - seconds).max(0.) } else { playhead };
        let Some((i, _)) = self.playing(at) else { return (0., seconds.min(self.duration())) };
        // In a still only its first picture is asked for: something from later in it would never show.
        let start = if self.parts[i].hold > 0. { self.parts[i].start } else { self.to_source(at).unwrap_or(0.) };
        (start, (start + seconds).min(self.duration()))
    }
    /// Added sounds (what a project keeps for the file, and its length), one after another from the playhead on.
    pub fn with_sounds(&self, files: &[(String, f64)], playhead: f64) -> (Project, Vec<Id>) {
        let (mut p, mut at, mut ids, out) = (self.clone(), playhead.max(0.), vec![], self.output());
        for (file, seconds) in files {
            let end = (at + seconds).min(out);
            if end - at < MIN_PIECE { continue; }
            let kind = if file.starts_with("kairos:") { SoundKind::Kairos } else { SoundKind::File };
            let item = Item::new(at, end, What::Sound(Sound { file: file.clone(), file_seconds: *seconds, kind, ..Sound::default() }));
            ids.push(item.id);
            p = p.with(item);
            at = end;
        }
        (p, ids)
    }
    /// A box `wide` of the frame in its middle for something `w` by `h` pixels big.
    pub fn new_box(&self, w: u32, h: u32, wide: f64) -> Rect {
        let tall = wide * self.aspect() * h.max(1) as f64 / w.max(1) as f64;
        let k = (0.9 / tall).min(1.);
        Rect::new((1. - wide * k) / 2., (1. - tall * k) / 2., wide * k, tall * k)
    }
    /// A picture or GIF at the playhead.
    pub fn new_image(&self, file: &str, w: u32, h: u32, wide: f64, playhead: f64) -> Item {
        let (start, end) = self.new_item_time(playhead, NEW_ITEM_SECONDS);
        Item::new(start, end, What::Image(Image { file: file.into(), rect: self.new_box(w, h, wide), cut: Cut::default() }))
    }
    /// A video over the clip at the playhead, as long as it lasts; none where as many as may be are shown already.
    pub fn new_video(&self, file: &Source, playhead: f64) -> Option<Item> {
        let (start, end) = self.new_item_time(playhead, file.seconds);
        self.can_add_video(start, end).then(|| Item::new(start, end, What::Video(Video { file: file.file.clone(), from: 0., rect: self.new_box(file.width, file.height, 0.4), cut: Cut::default(),
            level: 1., muted: false, fade_in: 0., fade_out: 0., file_seconds: file.seconds, has_sound: !file.tracks.is_empty() })))
    }
    /// Copies of items at new places; a fifth video at one time is left out. The copies' ids, too.
    fn with_copies(&self, items: &[Arc<Item>], shift: impl Fn(bool) -> f64) -> (Project, Vec<Id>) {
        let (mut p, mut ids) = (self.clone(), vec![]);
        for item in items {
            let (sound, length) = (item.is_sound(), item.length());
            let start = lim(item.start + shift(sound), 0., if sound { self.output() } else { self.duration() } - length);
            let mut copy = if self.is_picture() { item.moved(0.03, 0.03) } else { (**item).clone() };
            (copy.id, copy.start, copy.end) = (new_id(), start, start + length);
            if copy.video().is_some() && !p.can_add_video(copy.start, copy.end) { continue; }
            if let What::Text(t) = &mut copy.what { t.group = None; }
            ids.push(copy.id);
            p = p.with(copy);
        }
        (p, ids)
    }
    /// The copied items put at the playhead.
    pub fn pasted(&self, items: &[Arc<Item>], playhead: f64) -> (Project, Vec<Id>) {
        let source = self.to_source(playhead).unwrap_or(0.);
        let first = |sound| items.iter().filter(|i| i.is_sound() == sound).map(|i| i.start).fold(f64::INFINITY, f64::min);
        self.with_copies(items, |sound| if sound { playhead } else { source } - first(sound))
    }
    /// The items again, right after themselves.
    pub fn duplicated(&self, ids: &[Id]) -> (Project, Vec<Id>) {
        let items: Vec<_> = ids.iter().filter_map(|id| self.item(*id).cloned()).collect();
        let span = |sound| {
            let mine = || items.iter().filter(move |i| i.is_sound() == sound);
            mine().map(|i| i.end).fold(f64::NEG_INFINITY, f64::max) - mine().map(|i| i.start).fold(f64::INFINITY, f64::min)
        };
        self.with_copies(&items, span)
    }
    /// The item cut in two at an edit moment (each half keeps its keys' values there); a sound or a video goes on in its file.
    pub fn split_item(&self, id: Id, output: f64) -> Option<Project> {
        let item = self.item(id).filter(|i| !self.is_locked(i))?;
        let at = if item.is_sound() { output } else { self.to_source(output)? };
        if at - item.start < MIN_PIECE || item.end - at < MIN_PIECE { return None; }
        let (mut first, mut second) = ((**item).clone(), item.starting_at(at));
        first.end = at;
        second.id = new_id();
        match (&mut first.what, &mut second.what) {
            (What::Text(a), What::Text(b)) => { a.go = Motion::None; b.come = Motion::None; }
            (What::Sound(Sound { fade_out, .. }) | What::Video(Video { fade_out, .. }), What::Sound(Sound { fade_in, .. }) | What::Video(Video { fade_in, .. })) => (*fade_out, *fade_in) = (0., 0.),
            _ => {}
        }
        Some(self.with(first).with(second))
    }
    /// The topmost item under a point of the frame at a source moment, `margin` around it.
    pub fn item_at(&self, at: Point, margin: f64, source: f64, frame: (f64, f64)) -> Option<Id> {
        self.draw_order().into_iter().rev().find(|i| {
            self.shows(i, source) && i.bounds().is_some_and(|b| i.unposed(source, at, frame).is_some_and(|p| b.grown(margin).holds(p)))
        }).map(|i| i.id)
    }
    pub fn shows(&self, item: &Item, source: f64) -> bool {
        !matches!(item.what, What::Sound(_) | What::Effect(_)) && (self.is_picture() || (source >= item.start && source < item.end.max(item.start + 1e-6)))
    }
    /// A marker added (or, one there already, taken away) at a source moment.
    pub fn with_marker(&self, at: f64) -> Project {
        let mut p = self.clone();
        let n = p.markers.len();
        p.markers.retain(|m| (m - at).abs() > MIN_PIECE);
        if p.markers.len() == n { let i = p.markers.partition_point(|m| *m < at); p.markers.insert(i, at); }
        p
    }
}
