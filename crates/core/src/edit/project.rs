//! The edit itself: the clip's kept parts in order, what is laid over them, and the rules of time between them.
use super::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const MIN_SPEED: f64 = 0.25;
pub const MAX_SPEED: f64 = 4.;
/// The loudest a level goes (1: as recorded).
pub const MAX_LEVEL: f64 = 2.;
/// A cut nearer than this to another (or to an end) is ignored: less than a frame at 60 a second.
pub const MIN_PIECE: f64 = 1. / 60.;
pub const MIN_HOLD: f64 = 0.2;
pub const MAX_HOLD: f64 = 30.;
/// The sound tracks of a clip that have levels of their own (Rune records the mix and at most five more).
pub const LEVELS: usize = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Transition { #[default] None, Fade, FadeBlack, Wipe, Slide }

/// Levels (0..2) and mutes of a clip's own sound tracks, the ones after the mix (a one-track clip: its sound in the first).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Levels { pub level: [f64; LEVELS], pub muted: [bool; LEVELS] }
impl Default for Levels { fn default() -> Self { Levels { level: [1.; LEVELS], muted: [false; LEVELS] } } }
impl Levels {
    pub fn is_plain(&self) -> bool { *self == Levels::default() }
    pub fn heard(&self, track: usize) -> f64 {
        match self.level.get(track) { Some(l) if !self.muted[track] => *l, Some(_) => 0., None => 1. }
    }
}

/// A kept part of the source, in source seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Part {
    pub start: f64,
    pub end: f64,
    pub speed: f64,
    /// Its speed eases from the part before and to the part after ([`Ramp::of`]).
    pub ramp: bool,
    /// Plays backwards, without sound.
    pub reversed: bool,
    /// Seconds it stands still as one picture, without sound; 0: it plays.
    pub hold: f64,
    pub levels: Levels,
    /// Its own sound was taken off as an added sound ([`Project::detach_sound`]).
    pub detached: bool,
    /// Its own look (none: the clip's), at `look_strength`.
    pub look: Option<Look>,
    pub look_strength: f64,
    /// The area of the frame it zooms into, and whether that follows the pointer.
    pub zoom: Option<Rect>,
    pub follow: bool,
    /// How it goes over to the next part, half in this one and half in the next.
    pub transition: Transition,
    pub transition_seconds: f64,
}
impl Default for Part {
    fn default() -> Self {
        Part { start: 0., end: 0., speed: 1., ramp: false, reversed: false, hold: 0., levels: Levels::default(), detached: false, look: None, look_strength: 1.,
            zoom: None, follow: false, transition: Transition::None, transition_seconds: 0.6 }
    }
}
impl Part {
    pub fn of(start: f64, end: f64) -> Part { Part { start, end, ..Part::default() } }
    pub fn length(&self) -> f64 { self.end - self.start }
    pub fn is_plain(&self) -> bool { *self == Part { transition_seconds: self.transition_seconds, look_strength: self.look_strength, ..Part::of(self.start, self.end) } }
    fn limited(mut self) -> Part {
        self.speed = lim(self.speed, MIN_SPEED, MAX_SPEED);
        self.levels.level = self.levels.level.map(|l| lim(l, 0., MAX_LEVEL));
        self.look_strength = lim(self.look_strength, 0., 1.);
        self.transition_seconds = lim(self.transition_seconds, 0.1, 3.);
        if self.hold != 0. { self.hold = lim(self.hold, MIN_HOLD, MAX_HOLD); }
        self.zoom = self.zoom.filter(|z| z.w < 1. - 1e-6 && z.w > 0. && z.h > 0.).map(|z| zoom::about(z.middle(), lim(z.w, zoom::MIN, 1.), lim(z.h, zoom::MIN, 1.)));
        self
    }
}

/// One file of the source: the files lie end to end on the source's time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Source {
    pub file: String,
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// Its sound tracks' names; with more than one, the first is the mix of the others.
    pub tracks: Vec<String>,
    pub hdr: bool,
    /// A picture that stands still for `seconds`.
    pub still: bool,
}
impl Source {
    /// The file's sound tracks that are mixed into the edit, and which level each has.
    pub fn own_tracks(&self) -> std::ops::Range<usize> { if self.tracks.len() > 1 { 1..self.tracks.len() } else { 0..self.tracks.len() } }
}

/// The whole clip's sound.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ClipSound {
    pub levels: Levels,
    pub clean: [Clean; LEVELS],
    /// Quiet stretches brought up towards the loud ones.
    pub even: bool,
    /// Seconds the whole edit's sound rises over at its start and falls over at its end.
    pub fade_in: f64,
    pub fade_out: f64,
}
impl Default for ClipSound {
    fn default() -> Self { ClipSound { levels: Levels::default(), clean: [Clean::Off; LEVELS], even: false, fade_in: 0., fade_out: 0. } }
}

/// A stretch of one sound track at a level of its own, in source seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct TrackCut { pub track: usize, pub start: f64, pub end: f64, pub level: f64 }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub sources: Vec<Source>,
    pub parts: Vec<Part>,
    #[serde(with = "super::draft::items")]
    pub items: Vec<Arc<Item>>,
    /// The first is on top.
    pub tracks: Vec<Track>,
    pub sound: ClipSound,
    /// Where one sound track alone is cut (track, source second), and its stretches not at full level.
    pub track_splits: Vec<(usize, f64)>,
    pub track_cuts: Vec<TrackCut>,
    pub look: Look,
    pub look_strength: f64,
    pub adjust: Adjust,
    pub turn: Turn,
    /// The part of the (turned) picture that is kept.
    pub crop: Option<Rect>,
    /// None: the clip's own shape.
    pub frame: Option<Frame>,
    /// Moments to come back to, in source seconds, in order. Never in the saved clip.
    pub markers: Vec<f64>,
    /// Captions whose sound track is turned off: kept to come back, never drawn.
    #[serde(with = "super::draft::items")]
    pub off_captions: Vec<Arc<Item>>,
    /// The sound tracks captions were made from, also one where nobody talked.
    pub heard_sources: Vec<String>,
    /// Where the pointer was; read again from the clip's own file when it opens.
    #[serde(skip)]
    pub pointer: Option<Arc<Pointer>>,
}
impl Default for Project {
    fn default() -> Self {
        Project { sources: vec![], parts: vec![], items: vec![], tracks: vec![], sound: ClipSound::default(), track_splits: vec![], track_cuts: vec![],
            look: Look::None, look_strength: 1., adjust: Adjust::default(), turn: Turn::default(), crop: None, frame: None, markers: vec![],
            off_captions: vec![], heard_sources: vec![], pointer: None }
    }
}

/// Which picture of the source shows, and of which part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot { pub part: usize, pub source: f64 }
/// What an edit moment shows: one shot, or two while a part goes over to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The part playing (what is drawn over the picture follows this one).
    pub now: Shot,
    /// The two shots, how they meet and how far along (0..1).
    pub cross: Option<(Shot, Shot, Transition, f64)>,
}

/// How two parts meet: `part` and the next, at edit second `at`, for `seconds` around it (0: a plain cut).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Meeting { pub part: usize, pub at: f64, pub kind: Transition, pub seconds: f64 }

impl Project {
    pub fn new(sources: Vec<Source>) -> Project {
        let mut p = Project::default();
        for s in sources { p = p.with_source(s); }
        p
    }
    /// The source with one more file at its end, and a part that shows it all at the end of the edit.
    pub fn with_source(&self, s: Source) -> Project {
        let mut p = self.clone();
        let at = p.duration();
        p.parts.push(Part::of(at, at + s.seconds.max(0.)));
        p.sources.push(s);
        p
    }
    /// The length of the source, all its files.
    pub fn duration(&self) -> f64 { self.sources.iter().fold(0., |a, s| a + s.seconds) }
    /// A picture is being edited, not a clip: no time at all.
    pub fn is_picture(&self) -> bool { self.duration() <= 0. }
    /// The file that holds a source moment, and where it starts on the source's time.
    pub fn file_at(&self, source: f64) -> Option<(usize, f64)> {
        let mut at = 0.;
        for (i, s) in self.sources.iter().enumerate() {
            if source < at + s.seconds || i + 1 == self.sources.len() { return Some((i, at)); }
            at += s.seconds;
        }
        None
    }
    /// The file part `i` is from (a part never crosses files).
    pub fn file_of(&self, i: usize) -> Option<(usize, f64)> { self.parts.get(i).and_then(|k| self.file_at((k.start + k.end) / 2.)) }

    // ------------------------------------------------------------ time

    pub fn ramp_at(&self, i: usize) -> Option<Ramp> {
        let k = self.parts.get(i).filter(|k| k.ramp)?;
        Ramp::of(k, i.checked_sub(1).map(|b| &self.parts[b]), self.parts.get(i + 1))
    }
    /// How long part `i` plays in the edit.
    pub fn part_seconds(&self, i: usize) -> f64 {
        let k = &self.parts[i];
        if k.hold > 0. { k.hold } else { self.ramp_at(i).map_or(k.length() / k.speed, |r| r.output()) }
    }
    /// Where part `i` starts in the edit (one past the last: the edit's end).
    pub fn part_at_output(&self, i: usize) -> f64 { (0..i.min(self.parts.len())).fold(0., |a, n| a + self.part_seconds(n)) }
    /// The edit's length.
    pub fn output(&self) -> f64 { self.part_at_output(usize::MAX) }

    /// The part playing at an edit moment, and where it starts in the edit.
    pub fn playing(&self, output: f64) -> Option<(usize, f64)> {
        if !(output >= 0.) { return None; }
        let mut at = 0.;
        for i in 0..self.parts.len() {
            let s = self.part_seconds(i);
            if output < at + s || (i + 1 == self.parts.len() && output <= at + s + 1e-9) { return Some((i, at)); }
            at += s;
        }
        None
    }
    pub fn part_playing(&self, output: f64) -> Option<usize> { self.playing(output).map(|p| p.0) }

    /// The source moment `u` edit seconds into part `i`, inside it.
    fn source_in(&self, i: usize, u: f64) -> f64 {
        let k = &self.parts[i];
        let x = if k.hold > 0. { 0. } else if let Some(r) = self.ramp_at(i) { r.source_at(u) } else if k.reversed { k.length() - u * k.speed } else { u * k.speed };
        lim(k.start + x, k.start, k.end)
    }
    /// The same going on past the part's cuts as far as its file has pictures (a transition borrows them); a still, a backwards
    /// or a ramped part stands still past its ends.
    fn source_past(&self, i: usize, u: f64) -> f64 {
        let k = &self.parts[i];
        if k.hold > 0. || k.reversed || self.ramp_at(i).is_some() { return self.source_in(i, u); }
        let (n, from) = self.file_of(i).unwrap_or((0, 0.));
        lim(k.start + u * k.speed, from, from + self.sources.get(n).map_or(0., |s| s.seconds))
    }
    /// The source moment that plays at an edit moment; none outside the edit.
    pub fn to_source(&self, output: f64) -> Option<f64> { self.playing(output).map(|(i, at)| self.source_in(i, output - at)) }
    /// When a source moment plays (one that was cut out: where the next kept part starts).
    pub fn to_output(&self, source: f64) -> f64 {
        let mut at = 0.;
        // Parts may be out of the source's order: the one that holds it, else the first that starts after it.
        let holds = |k: &Part| source >= k.start - 1e-9 && source <= k.end + 1e-9;
        let i = self.part_holding(source).or_else(|| self.parts.iter().position(holds));
        let next = i.or_else(|| self.parts.iter().enumerate().filter(|(_, k)| k.start > source).min_by(|a, b| a.1.start.total_cmp(&b.1.start)).map(|p| p.0));
        let Some(n) = next else { return self.output() };
        at += self.part_at_output(n);
        if i.is_none() { return at; }
        let k = &self.parts[n];
        let x = lim(source - k.start, 0., k.length());
        at + if k.hold > 0. { x / k.length().max(1e-9) * k.hold }
            else if let Some(r) = self.ramp_at(n) { r.output_at(x) }
            else if k.reversed { (k.length() - x) / k.speed } else { x / k.speed }
    }
    /// The part a source moment is in; none: it was cut out.
    pub fn part_holding(&self, source: f64) -> Option<usize> {
        self.parts.iter().position(|k| source >= k.start && source < k.end)
            .or_else(|| self.parts.iter().position(|k| source == k.end && source >= self.duration() - 1e-9))
    }

    /// How long part `i` and the next take to meet, around their cut (0: a plain one).
    pub fn crossing(&self, i: usize) -> f64 {
        match self.parts.get(i) {
            Some(k) if k.transition != Transition::None && i + 1 < self.parts.len() => k.transition_seconds.min(0.8 * self.part_seconds(i).min(self.part_seconds(i + 1))),
            _ => 0.,
        }
    }
    pub fn meetings(&self) -> Vec<Meeting> {
        let mut at = 0.;
        (0..self.parts.len().saturating_sub(1)).map(|i| {
            at += self.part_seconds(i);
            Meeting { part: i, at, kind: self.parts[i].transition, seconds: self.crossing(i) }
        }).collect()
    }
    /// What shows at an edit moment.
    pub fn moment(&self, output: f64) -> Option<Moment> {
        let (i, at) = self.playing(lim(output, 0., self.output()))?;
        let u = output - at;
        let now = Shot { part: i, source: self.source_in(i, u) };
        let own = self.part_seconds(i);
        let cross = |a: usize, from_cut: f64, seconds: f64| {
            let b = a + 1;
            let first = Shot { part: a, source: self.source_past(a, self.part_seconds(a) + from_cut) };
            (first, Shot { part: b, source: self.source_past(b, from_cut) }, self.parts[a].transition, lim(0.5 + from_cut / seconds, 0., 1.))
        };
        let mut m = Moment { now, cross: None };
        if i + 1 < self.parts.len() { let s = self.crossing(i); if s > 0. && own - u < s / 2. { m.cross = Some(cross(i, u - own, s)); } }
        if m.cross.is_none() && i > 0 { let s = self.crossing(i - 1); if s > 0. && u < s / 2. { m.cross = Some(cross(i - 1, u, s)); } }
        Some(m)
    }

    // ------------------------------------------------------------ the picture

    /// The shape of the clip's picture as shown (turned and cropped); the first file's sets the edit's.
    pub fn source_aspect(&self, file: usize) -> f64 {
        let s = self.sources.get(file).filter(|s| s.width > 0 && s.height > 0);
        let (w, h) = s.map_or((16., 9.), |s| (s.width as f64, s.height as f64));
        let c = self.crop.unwrap_or(Rect::FULL);
        (if self.turn.quarter() { h / w } else { w / h }) * c.w / c.h.max(1e-6)
    }
    /// Width / height of the edit.
    pub fn aspect(&self) -> f64 { self.frame.as_ref().map_or_else(|| self.source_aspect(0), |f| f.aspect) }
    /// The edit's size in its own pixels, even: the clip's, or its frame as tall as fits the clip's shorter side.
    pub fn size(&self) -> (u32, u32) {
        let (w, h) = self.sources.first().map_or((1920, 1080), |s| (s.width.max(2), s.height.max(2)));
        let c = self.crop.unwrap_or(Rect::FULL);
        let (w, h) = if self.turn.quarter() { (h, w) } else { (w, h) };
        let (w, h) = ((w as f64 * c.w).max(2.), (h as f64 * c.h).max(2.));
        let (w, h) = match &self.frame {
            Some(f) => { let short = w.min(h); if f.aspect < 1. { (short, short / f.aspect) } else { (short * f.aspect, short) } }
            None => (w, h),
        };
        let even = |v: f64| ((v / 2.).round() as u32 * 2).clamp(2, 16384);
        (even(w), even(h))
    }
    /// Where file `file`'s picture lies in the frame, and which part of its (turned) picture that shows.
    pub fn placed(&self, file: usize) -> (Rect, Rect) {
        let aspect = self.source_aspect(file);
        let (b, window) = match &self.frame {
            Some(f) => (f.picture_box(aspect), f.window(aspect)),
            None => (Rect::FULL.fit(aspect, self.aspect()), Rect::FULL),
        };
        // A hair off the frame's shape (rounded sizes) is no reason for a black line.
        let snap = |b: Rect| if b.w > 0.995 && b.h > 0.995 { Rect::FULL } else { b };
        (snap(b), self.crop.unwrap_or(Rect::FULL).within(window))
    }
    /// A point of the stored picture as a point of the frame.
    fn on_frame(&self, file: usize, p: Point) -> Point {
        let ((b, w), p) = (self.placed(file), self.turn.shown(p));
        Point { x: b.x + (p.x - w.x) / w.w.max(1e-9) * b.w, y: b.y + (p.y - w.y) / w.h.max(1e-9) * b.h }
    }
    fn zoom_area(&self, i: usize, source: f64) -> Rect {
        let k = &self.parts[i];
        let Some(z) = k.zoom else { return Rect::FULL };
        let at = if k.follow { self.pointer.as_ref().and_then(|p| p.at(source)) } else { None };
        at.map_or(z, |p| zoom::about(self.on_frame(self.file_at(source).map_or(0, |f| f.0), p), z.w, z.h))
    }
    /// The area of the frame a shot shows: its part's zoom, eased from the part before and out to the whole picture before a
    /// part without one, and inside it what a shake or a zoom punch shows.
    pub fn zoom_at(&self, shot: Shot) -> Rect {
        let i = shot.part;
        let Some(k) = self.parts.get(i) else { return Rect::FULL };
        let source = lim(shot.source, k.start, k.end);
        let mut area = Rect::FULL;
        if k.zoom.is_some() {
            let own = self.zoom_area(i, source);
            let before = match i.checked_sub(1).map(|b| &self.parts[b]) { Some(b) if b.zoom.is_some() => self.zoom_area(i - 1, lim(source, b.start, b.end)), _ => Rect::FULL };
            let x = source - k.start;
            let total = self.part_seconds(i);
            let u = if k.hold > 0. { total / 2. } else if let Some(r) = self.ramp_at(i) { r.output_at(x) } else if k.reversed { total - x / k.speed } else { x / k.speed };
            area = if before == own { own } else { before.lerp(own, zoom::ease(u)) };
            if self.parts.get(i + 1).is_none_or(|n| n.zoom.is_none()) { area = Rect::FULL.lerp(area, zoom::ease(total - u)); }
        }
        for item in self.effects_at(shot.source) { area = area.within(item.effect_area(shot.source)); }
        area
    }
    /// The effects on at a source moment, the bottom track's first.
    pub fn effects_at(&self, source: f64) -> impl DoubleEndedIterator<Item = &Arc<Item>> {
        let mut on: Vec<_> = self.items.iter().filter(|i| i.effect().is_some() && source >= i.start && source <= i.end && self.is_shown(i)).collect();
        on.sort_by_key(|i| std::cmp::Reverse(self.tracks.iter().position(|t| t.id == i.track)));
        on.into_iter()
    }
    /// The colour steps of a part: the sliders, then its look or the clip's.
    pub fn tones(&self, part: usize) -> Vec<Tone> {
        let own = self.parts.get(part).and_then(|k| k.look.map(|l| (l, k.look_strength)));
        let (look, strength) = own.unwrap_or((self.look, self.look_strength));
        tones_of(&self.adjust, look, strength)
    }
    /// One look for the whole clip: every part's own goes.
    pub fn with_look(&self, look: Look) -> Project {
        let mut p = self.clone();
        (p.look, p.look_strength) = (look, 1.);
        for k in &mut p.parts { (k.look, k.look_strength) = (None, 1.); }
        p
    }
    /// The frame, turn or crop changed: what is drawn stays on the pictures it was on.
    pub fn reframed(&self, change: impl FnOnce(&mut Project)) -> Project {
        let mut p = self.clone();
        change(&mut p);
        let (old, new) = (self.placed(0), p.placed(0));
        // A frame point as a point of the stored picture and back, under each layout.
        let map = |at: Point| -> Point {
            let inside = Point { x: old.1.x + (at.x - old.0.x) / old.0.w * old.1.w, y: old.1.y + (at.y - old.0.y) / old.0.h * old.1.h };
            let s = p.turn.shown(self.turn.stored(inside));
            Point { x: new.0.x + (s.x - new.1.x) / new.1.w * new.0.w, y: new.0.y + (s.y - new.1.y) / new.1.h * new.0.h }
        };
        let boxed = |r: Rect| Rect::of(map(Point { x: r.x, y: r.y }), map(Point { x: r.right(), y: r.bottom() }));
        let ratio = self.aspect() / p.aspect();
        for item in &mut p.items {
            let Some(b) = item.bounds() else { continue };
            let to = boxed(b);
            let mut next = match &item.what {
                What::Blur(_) => (**item).clone().with_bounds(to),
                // Letters and pictures keep their size on the screen and their shape: only their middle moves.
                What::Text(_) | What::Image(_) | What::Video(_) => {
                    let m = to.middle();
                    let (w, h) = if ratio > 1. { (b.w, b.h / ratio) } else { (b.w * ratio, b.h) };
                    let r = Rect::new(lim(m.x - w / 2., 0., 1. - w), lim(m.y - h / 2., 0., 1. - h), w, h);
                    item.with_bounds(r)
                }
                _ => item.with_bounds(to),
            };
            next.track = item.track;
            *item = Arc::new(next);
        }
        for k in &mut p.parts { if let Some(z) = k.zoom { k.zoom = Some(zoom::fit(boxed(z))); } }
        p
    }

    // ------------------------------------------------------------ parts

    /// Cuts the part playing at an edit moment in two; both halves keep how it plays. None within a frame of a cut, in a still or
    /// in a backwards part.
    pub fn split_at(&self, output: f64) -> Option<Project> {
        let (i, at) = self.playing(output)?;
        let s = self.source_in(i, output - at);
        let k = &self.parts[i];
        if k.hold > 0. || k.reversed || s - k.start < MIN_PIECE || k.end - s < MIN_PIECE { return None; }
        let mut p = self.clone();
        p.parts[i].end = s;
        p.parts[i].transition = Transition::None; // the way to the next part stays on the half that reaches it
        p.parts.insert(i + 1, Part { start: s, ..k.clone() });
        Some(p)
    }
    /// The playhead's picture standing still for `seconds`, the clip going on after it.
    pub fn freeze_at(&self, output: f64, seconds: f64) -> Option<Project> {
        let (i, at) = self.playing(output)?;
        let k = &self.parts[i];
        if k.hold > 0. || k.reversed { return None; }
        let fps = self.file_of(i).and_then(|f| self.sources.get(f.0)).map_or(60., |s| if s.fps > 1. { s.fps } else { 60. });
        let piece = 2. / fps; // two frames, so it always holds a picture
        let end = k.end.min(self.source_in(i, output - at) + piece);
        let start = k.start.max(end - piece);
        if end - start < piece / 2. { return None; }
        let mut made = vec![];
        if start - k.start >= MIN_PIECE { made.push(Part { end: start, transition: Transition::None, ..k.clone() }); }
        made.push(Part { hold: lim(seconds, MIN_HOLD, MAX_HOLD), look: k.look, look_strength: k.look_strength, zoom: k.zoom, ..Part::of(start, end) });
        if k.end - end >= MIN_PIECE { made.push(Part { start: end, ..k.clone() }); }
        let mut p = self.clone();
        p.parts.splice(i..=i, made);
        Some(p)
    }
    /// The part under the playhead loses what plays before it (`start`) or after it.
    pub fn trim_at(&self, output: f64, start: bool) -> Option<Project> {
        let (i, at) = self.playing(output)?;
        let (s, k) = (self.source_in(i, output - at), &self.parts[i]);
        if k.hold > 0. || s - k.start < MIN_PIECE || k.end - s < MIN_PIECE { return None; }
        let mut p = self.clone();
        if start != k.reversed { p.parts[i].start = s } else { p.parts[i].end = s }
        Some(p)
    }
    /// These parts changed, their values kept in their ranges.
    pub fn with_parts(&self, which: &[usize], change: impl Fn(&mut Part)) -> Project {
        let mut p = self.clone();
        for &i in which { if let Some(k) = p.parts.get_mut(i) { change(k); *k = k.clone().limited(); } }
        p
    }
    /// How one cut (none: every cut) is crossed.
    pub fn with_transition(&self, cut: Option<usize>, kind: Transition) -> Project {
        let last = self.parts.len().saturating_sub(1);
        let which: Vec<_> = cut.map_or((0..last).collect(), |c| vec![c]);
        self.with_parts(&which.into_iter().filter(|i| *i < last).collect::<Vec<_>>(), |k| k.transition = kind)
    }
    /// Without these parts, the rest closing up (`ripple`: added sounds after them move with it). None when nothing would be left.
    pub fn without_parts(&self, gone: &[usize], ripple: bool) -> Option<Project> {
        let left = (0..self.parts.len()).filter(|i| !gone.contains(i)).count();
        if left == 0 || left == self.parts.len() { return None; }
        let mut p = self.clone();
        if ripple {
            for i in (0..self.parts.len()).rev().filter(|i| gone.contains(i)) {
                let (at, len) = (self.part_at_output(i), self.part_seconds(i));
                p.shift_sounds(at + len, -len);
            }
        }
        let mut i = 0;
        p.parts.retain(|_| { i += 1; !gone.contains(&(i - 1)) });
        Some(p)
    }
    /// Added sounds that start from `from` on, moved by `by` edit seconds.
    fn shift_sounds(&mut self, from: f64, by: f64) {
        for s in self.items.iter_mut().filter(|i| i.is_sound() && i.start >= from - 1e-6) {
            let s = Arc::make_mut(s);
            let to = (s.start + by).max(0.);
            s.end += to - s.start;
            s.start = to;
        }
    }
    /// Part `from` at place `to` among the parts.
    pub fn part_moved(&self, from: usize, to: usize) -> Option<Project> {
        if from >= self.parts.len() || to >= self.parts.len() || from == to { return None; }
        let mut p = self.clone();
        let k = p.parts.remove(from);
        p.parts.insert(to, k);
        Some(p)
    }
    /// The parts' items' time that is kept, in source seconds.
    pub fn visible(&self, item: &Item) -> Vec<(f64, f64)> {
        self.parts.iter().map(|k| (k.start.max(item.start), k.end.min(item.end))).filter(|(a, b)| b - a > 1e-9).collect()
    }

    /// Only the edit's last `seconds`: the part playing there is cut, a still or a backwards one stays whole; added sounds keep
    /// their place in what is left.
    pub fn keep_last(&self, seconds: f64) -> Project {
        let cut = self.output() - seconds;
        if !(seconds > 0.) || cut <= 1e-9 { return self.clone(); }
        let mut p = self.split_at(cut).unwrap_or_else(|| self.clone());
        let (mut first, mut shift) = (0, 0.);
        while first + 1 < p.parts.len() && shift + p.part_seconds(first) <= cut + 1e-6 { shift += p.part_seconds(first); first += 1; }
        p.parts.drain(..first);
        p.items.retain(|i| !i.is_sound() || i.end > shift);
        for s in p.items.iter_mut().filter(|i| i.is_sound()) {
            let mut next = if s.start < shift { s.starting_at(shift) } else { (**s).clone() };
            next.start -= shift;
            next.end -= shift;
            *s = Arc::new(next);
        }
        p
    }

    /// The parts' own sound as added sounds under them, to move and trim apart from the picture. Only a part that plays forward at
    /// its recorded speed keeps in step.
    pub fn detach_sound(&self, which: &[usize]) -> Project {
        let mut p = self.clone();
        for &i in which {
            let Some(k) = self.parts.get(i).filter(|k| !k.detached && k.hold == 0. && !k.reversed && k.speed == 1. && self.ramp_at(i).is_none()) else { continue };
            let Some((n, from)) = self.file_of(i) else { continue };
            let (s, at) = (&self.sources[n], self.part_at_output(i));
            if s.tracks.is_empty() { continue; }
            for (level, stream) in s.own_tracks().enumerate() {
                let loud = self.sound.levels.heard(level) * k.levels.heard(level);
                if loud <= 0. { continue; }
                p = p.with(Item::new(at, at + k.length(), What::Sound(Sound { file: s.file.clone(), stream: stream as u32, from: k.start - from, level: lim(loud, 0., MAX_LEVEL),
                    file_seconds: s.seconds, clean: self.sound.clean.get(level).copied().unwrap_or_default(), kind: SoundKind::Clip, ..Sound::default() })));
            }
            p.parts[i].detached = true;
        }
        p
    }
    /// The parts' own sound back on them; the sounds taken off them go.
    pub fn attach_sound(&self, which: &[usize]) -> Project {
        let mut p = self.clone();
        let mut gone = vec![];
        for &i in which.iter().filter(|i| self.parts.get(**i).is_some_and(|k| k.detached)) {
            let Some((n, from)) = self.file_of(i) else { continue };
            let k = &self.parts[i];
            gone.extend(self.items.iter().filter(|x| x.sound().is_some_and(|s| s.kind == SoundKind::Clip && s.file == self.sources[n].file
                && s.from + x.length() / 2. > k.start - from && s.from + x.length() / 2. < k.end - from)).map(|x| x.id));
            p.parts[i].detached = false;
        }
        p.without(&gone)
    }

    // ------------------------------------------------------------ the clip's own sound tracks

    /// The stretch of a sound track between its cuts around a source moment.
    pub fn track_piece(&self, track: usize, at: f64) -> (f64, f64) {
        let mine = || self.track_splits.iter().filter(move |s| s.0 == track).map(|s| s.1);
        (mine().filter(|s| *s <= at).fold(0., f64::max), mine().filter(|s| *s > at).fold(self.duration(), f64::min))
    }
    pub fn split_track(&self, track: usize, at: f64) -> Option<Project> {
        let (a, b) = self.track_piece(track, at);
        if at - a < MIN_PIECE || b - at < MIN_PIECE { return None; }
        let mut p = self.clone();
        p.track_splits.push((track, at));
        if let Some(n) = p.track_cuts.iter().position(|c| c.track == track && c.start == a && c.end == b) {
            let second = TrackCut { start: at, ..p.track_cuts[n] };
            p.track_cuts[n].end = at;
            p.track_cuts.push(second);
        }
        Some(p)
    }
    /// The stretch around a moment at a level (1: as recorded).
    pub fn with_piece_level(&self, track: usize, at: f64, level: f64) -> Project {
        let (start, end) = self.track_piece(track, at);
        let mut p = self.clone();
        p.track_cuts.retain(|c| !(c.track == track && c.start == start && c.end == end));
        if (level - 1.).abs() > 1e-9 { p.track_cuts.push(TrackCut { track, start, end, level: lim(level, 0., MAX_LEVEL) }); }
        p
    }
    pub fn piece_level(&self, track: usize, at: f64) -> f64 { self.track_cuts.iter().find(|c| c.track == track && at >= c.start && at < c.end).map_or(1., |c| c.level) }

    // ------------------------------------------------------------ what changed

    /// The kept stretch when a cut is all that changed (file, from, to in the file's seconds): it can be copied, not encoded.
    pub fn plain_cut(&self) -> Option<(usize, f64, f64)> {
        let [k] = &self.parts[..] else { return None };
        let blank = Project { sources: self.sources.clone(), parts: self.parts.clone(), markers: self.markers.clone(), off_captions: self.off_captions.clone(),
            heard_sources: self.heard_sources.clone(), pointer: self.pointer.clone(), track_splits: self.track_splits.clone(), look_strength: self.look_strength, ..Project::default() };
        let (n, from) = self.file_of(0)?;
        let whole = Project { tracks: vec![], ..self.clone() };
        (k.is_plain() && !self.sources[n].still && whole == blank).then_some((n, k.start - from, k.end - from))
    }
    /// The clip as it was opened.
    pub fn is_unchanged(&self) -> bool {
        self.sources.len() == 1 && (self.plain_cut().is_some_and(|(_, a, b)| a <= 0. && b >= self.duration())
            || self.is_picture() && *self == Project { markers: self.markers.clone(), pointer: self.pointer.clone(), look_strength: self.look_strength, ..Project::new(self.sources.clone()) })
    }
    /// Another video may go over the picture there: fewer than [`Video::MAX`] show at any moment of it.
    pub fn can_add_video(&self, start: f64, end: f64) -> bool {
        let there: Vec<_> = self.items.iter().filter(|i| i.video().is_some() && i.start < end - 1e-9 && start < i.end - 1e-9).collect();
        there.iter().map(|v| v.start.max(start)).all(|at| there.iter().filter(|v| v.start <= at + 1e-9 && at < v.end - 1e-9).count() < Video::MAX)
    }

    /// Whole and fit to work with, whatever a file said: parts inside the source, times and sizes in their ranges. None: beyond repair.
    pub fn checked(mut self) -> Option<Project> {
        let ok = |v: f64| v.is_finite() && v.abs() < 1e7;
        if self.sources.is_empty() || self.parts.is_empty() || self.sources.iter().any(|s| !ok(s.seconds) || s.seconds < 0. || s.width > 32768 || s.height > 32768) { return None; }
        let total = self.duration();
        for i in 0..self.parts.len() {
            let k = &self.parts[i];
            if ![k.start, k.end, k.speed, k.hold].into_iter().all(ok) || k.start < -1e-6 || k.end > total + 1e-6 || k.end < k.start || (k.end == k.start && total > 0.) { return None; }
            let (n, from) = self.file_of(i)?;
            if k.start < from - 1e-3 || k.end > from + self.sources[n].seconds + 1e-3 { return None; }
            self.parts[i] = self.parts[i].clone().limited();
        }
        let sane = |i: &Arc<Item>| {
            let numbers = [i.start, i.end, i.scale, i.rotation, i.opacity].into_iter().chain(i.keys.iter().flat_map(|k| [k.at, k.a, k.b]));
            let own = match &i.what {
                What::Text(t) => t.words.iter().flatten().copied().chain([t.size]).all(ok),
                What::Stroke(s) => ok(s.width) && s.strokes.iter().flatten().all(|p| ok(p.x) && ok(p.y)),
                What::Shape(s) => ok(s.width),
                What::Video(v) => [v.from, v.level, v.fade_in, v.fade_out, v.file_seconds].into_iter().all(ok) && v.from >= 0.,
                What::Sound(s) => [s.from, s.level, s.fade_in, s.fade_out, s.file_seconds].into_iter().all(ok) && s.from >= 0.,
                What::Effect(e) => ok(e.strength) && ok(e.speed),
                What::Blur(_) | What::Image(_) => true,
            };
            let shape = i.bounds().is_none_or(|b| [b.x, b.y, b.w, b.h].into_iter().all(ok));
            i.end >= i.start && own && shape && numbers.into_iter().all(ok)
        };
        self.items.retain(sane);
        self.off_captions.retain(sane);
        for i in &mut self.items { if !i.keys.is_sorted_by(|a, b| a.at <= b.at) { Arc::make_mut(i).keys.sort_by(|a, b| a.at.total_cmp(&b.at)); } }
        self.markers.retain(|m| ok(*m));
        self.markers.sort_by(f64::total_cmp);
        self.track_splits.retain(|s| ok(s.1));
        self.track_cuts.retain(|c| ok(c.start) && ok(c.end) && ok(c.level));
        self.sound.levels.level = self.sound.levels.level.map(|l| lim(l, 0., MAX_LEVEL));
        if self.turn.degrees % 90 != 0 || self.turn.degrees >= 360 { self.turn.degrees = 0; }
        self.crop = self.crop.and_then(|c| c.meet(Rect::FULL)).filter(|c| c.w >= 0.01 && c.h >= 0.01 && *c != Rect::FULL);
        self.frame = self.frame.filter(|f| f.aspect.is_finite() && (0.2..=5.).contains(&f.aspect));
        Some(self.packed())
    }
}
