//! Where everything lies on the timeline: rows from the top, bars by edit seconds. Worked out once for each change of the edit;
//! drawing and pressing only look things up.
use rune_core::edit::*;

pub const RULER: f32 = 24.0;
/// Room before the first second and after the last.
pub const PAD: f32 = 12.0;
pub const PART_GAP: f32 = 6.0;
const ITEM: f32 = 30.0;
const VIDEO: f32 = 58.0;
const VIDEO_MOST: f32 = 84.0;
const OWN: f32 = 30.0;
const CHIP: f32 = 25.0;
const PARTS: f32 = 60.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RowKind { Track(Id, Family), Video, /** One of the clip's own sound tracks. */ Own(usize), /** Simple: bars of any kind, packed. */ Chips }
#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub id: Id,
    /// Simple shows a set of captions as one bar: all of them.
    pub set: Vec<Id>,
    pub a: f64,
    pub b: f64,
    /// Its place among the project's items.
    pub n: usize,
}
#[derive(Clone, Debug)]
pub struct Row { pub kind: RowKind, /** From the first row's top. */ pub y: f32, pub h: f32, /** In time, none over another. */ pub bars: Vec<Bar> }

#[derive(Default)]
pub struct Rows {
    pub all: Vec<Row>,
    /// Where each part starts, and the edit's end.
    pub starts: Vec<f64>,
    pub height: f32,
    pub video: usize,
    made: Option<(u64, bool, bool, u32)>,
}
impl Rows {
    pub fn make(&mut self, p: &Project, version: u64, simple: bool, open: bool, view: f32) {
        let key = (version, simple, open, view.to_bits());
        if self.made == Some(key) { return; }
        self.made = Some(key);
        self.starts = p.starts();
        let mut bars: Vec<(Id, Bar)> = p.items.iter().enumerate().filter_map(|(n, i)| p.bar_on(i, &self.starts).map(|(a, b)| (i.track, Bar { id: i.id, set: vec![], a, b, n }))).collect();
        bars.sort_by(|x, y| x.1.a.total_cmp(&y.1.a));
        self.all.clear();
        let row = |kind, h, bars| Row { kind, y: 0., h, bars };
        if simple {
            self.all.push(row(RowKind::Video, PARTS, vec![]));
            let mut rows: Vec<Vec<Bar>> = vec![];
            for b in pack(p, bars) {
                match rows.iter_mut().find(|r| r.last().is_none_or(|l| l.b <= b.a + 1e-9)) { Some(r) => r.push(b), None => rows.push(vec![b]) }
            }
            self.all.extend(rows.into_iter().map(|r| row(RowKind::Chips, CHIP, r)));
        } else {
            let mut by: std::collections::HashMap<Id, Vec<Bar>> = Default::default();
            for (t, b) in bars { by.entry(t).or_default().push(b); }
            let mut of = |sound: bool| p.tracks.iter().filter(move |t| (t.family == Family::Sound) == sound).map(|t| row(RowKind::Track(t.id, t.family), ITEM, by.remove(&t.id).unwrap_or_default())).collect::<Vec<_>>();
            let (seen, heard) = (of(false), of(true));
            self.all.extend(seen);
            self.all.push(row(RowKind::Video, VIDEO, vec![]));
            if open { self.all.extend((0..own_tracks(p)).map(|n| row(RowKind::Own(n), OWN, vec![]))); }
            self.all.extend(heard);
        }
        self.video = self.all.iter().position(|r| r.kind == RowKind::Video).unwrap_or(0);
        // The video's row grows into the room the others leave.
        let sum: f32 = self.all.iter().map(|r| r.h).sum();
        if !simple { let h = &mut self.all[self.video].h; *h = (*h + (view - sum - 4.)).clamp(VIDEO, VIDEO_MOST); }
        let mut y = 0.;
        for r in &mut self.all { r.y = y; y += r.h; }
        self.height = y + 4.;
    }
    pub fn at(&self, y: f32) -> Option<usize> { if y < 0. { None } else { self.all.iter().position(|r| y < r.y + r.h) } }
    /// How tall Simple's timeline wants to be: its parts and three rows of chips at most, more of them scroll.
    pub fn simple_height(&self) -> f32 { RULER + PARTS + CHIP * (self.all.len().saturating_sub(1)).min(3) as f32 + 6. }
    pub fn total(&self) -> f64 { self.starts.last().copied().unwrap_or(0.) }
    pub fn parts(&self) -> usize { self.starts.len().saturating_sub(1) }
    /// The bars of a row that show between two edit moments.
    pub fn shown(&self, row: usize, from: f64, to: f64) -> &[Bar] {
        let b = &self.all[row].bars;
        let a = b.partition_point(|x| x.b < from);
        &b[a..a + b[a..].partition_point(|x| x.a <= to)]
    }
    /// The parts that show between two edit moments.
    pub fn parts_shown(&self, from: f64, to: f64) -> std::ops::Range<usize> {
        let n = self.parts();
        let a = self.starts.partition_point(|s| *s <= from).saturating_sub(1).min(n);
        a..self.starts[..n].partition_point(|s| *s <= to).max(a)
    }
    pub fn part_at(&self, t: f64) -> Option<usize> { let n = self.parts(); (n > 0 && t >= 0. && t <= self.total()).then(|| (self.starts.partition_point(|s| *s <= t).max(1) - 1).min(n - 1)) }
}
/// A clip has as many as its richest file.
pub fn own_tracks(p: &Project) -> usize { p.sources.iter().map(|s| s.own_tracks().len()).max().unwrap_or(0).min(LEVELS) }

/// Captions made together are one bar, where the first of them is.
fn pack(p: &Project, bars: Vec<(Id, Bar)>) -> Vec<Bar> {
    let mut out: Vec<Bar> = vec![];
    let mut sets: std::collections::HashMap<Id, usize> = Default::default();
    for (_, b) in bars {
        let Some(g) = p.items[b.n].text().and_then(|t| t.group) else { out.push(b); continue };
        match sets.get(&g) {
            Some(&n) => { let o: &mut Bar = &mut out[n]; o.b = o.b.max(b.b); o.set.push(b.id); }
            None => { sets.insert(g, out.len()); out.push(Bar { set: vec![b.id], ..b }); }
        }
    }
    out
}

/// Seconds and places across.
#[derive(Clone, Copy, Debug)]
pub struct Scale { pub per_second: f64, pub scroll: f64, /** Pixels everything stands further right than its time says: a start that is being cut follows the hand. */ pub slip: f64, pub wide: f32, pub total: f64 }
impl Scale {
    pub fn x(&self, t: f64) -> f32 { (PAD as f64 + t * self.per_second - self.scroll + self.slip) as f32 }
    pub fn t(&self, x: f32) -> f64 { (x as f64 - PAD as f64 + self.scroll - self.slip) / self.per_second.max(1e-9) }
    pub fn inside(&self, x: f32) -> f64 { lim(self.t(x), 0., self.total) }
    pub fn content(&self) -> f64 { self.total * self.per_second + 2. * PAD as f64 }
    pub fn most(&self) -> f64 { (self.content() - self.wide as f64).max(0.) }
}
/// Seconds between the ruler's times, at least 100 pixels from each other.
pub fn ruler_step(per_second: f64) -> f64 {
    [0.1, 0.2, 0.5, 1., 2., 5., 10., 15., 30., 60., 120., 300., 600., 1800.].into_iter().find(|s| s * per_second >= 88.).unwrap_or(3600.)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clip() -> Project { Project::new(vec![Source { file: "a".into(), seconds: 100., width: 1920, height: 1080, fps: 60., tracks: vec!["mix".into(), "Game".into(), "Mic".into()], ..Source::default() }]) }
    fn text(a: f64, b: f64, group: Option<Id>) -> Item {
        Item::new(a, b, What::Text(serde_json::from_value(serde_json::json!({ "text": "x", "box": [0, 0, 1, 1], "color": "#FFFFFF", "size": 0.1, "group": group })).unwrap()))
    }
    #[test]
    fn rows_in_their_order_and_only_what_shows() {
        let mut p = clip();
        for i in 0..50 { p = p.with(text(i as f64, i as f64 + 0.9, Some(7))); }
        p = p.with(text(3., 5., None));
        let mut r = Rows::default();
        r.make(&p, 1, false, true, 400.);
        assert_eq!(r.all.iter().map(|r| r.kind).collect::<Vec<_>>()[2..], [RowKind::Video, RowKind::Own(0), RowKind::Own(1)]);
        let captions = r.all.iter().position(|r| matches!(r.kind, RowKind::Track(_, Family::Captions))).unwrap();
        assert_eq!(r.shown(captions, 10.5, 12.5).len(), 3);
        assert_eq!(r.shown(captions, 60., 70.).len(), 0);
        // Simple: the captions are one bar, the text under them.
        r.make(&p, 1, true, false, 400.);
        assert_eq!(r.all.len(), 3);
        assert_eq!(r.all[1].bars[0].set.len(), 50);
    }
    #[test]
    fn parts_by_time() {
        let p = clip().split_at(40.).unwrap().split_at(70.).unwrap();
        let mut r = Rows::default();
        r.make(&p, 1, false, false, 100.);
        assert_eq!((r.parts(), r.total()), (3, 100.));
        assert_eq!((r.parts_shown(10., 20.), r.parts_shown(39., 41.), r.parts_shown(75., 300.)), (0..1, 0..2, 2..3));
        assert_eq!((r.part_at(0.), r.part_at(40.), r.part_at(100.), r.part_at(101.)), (Some(0), Some(1), Some(2), None));
    }
}
