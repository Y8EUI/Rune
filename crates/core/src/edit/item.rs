//! What is laid over the clip: texts, drawings, pictures, videos, effects and sounds, with their keys.
use super::*;
use serde::{Deserialize, Serialize};

fn one() -> f64 { 1. }
fn is_one(v: &f64) -> bool { *v == 1. }
fn is_zero(v: &f64) -> bool { *v == 0. }
fn default<T: Default + PartialEq>(v: &T) -> bool { *v == T::default() }

/// Something on a track for a while: source seconds, but edit seconds for a sound.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub id: Id,
    pub start: f64,
    pub end: f64,
    /// The track it is on.
    #[serde(default)]
    pub track: Id,
    /// Its size about its middle, degrees clockwise and how much of it shows, where no key sets them.
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub scale: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: f64,
    #[serde(default = "one", skip_serializing_if = "is_one")]
    pub opacity: f64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<Key>,
    #[serde(default, skip_serializing_if = "default")]
    pub blend: Blend,
    pub what: What,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What { Text(Text), Stroke(Stroke), Shape(Shape), Blur(BlurBox), Image(Image), Video(Video), Effect(Effect), Sound(Sound) }

/// How an item mixes with the picture under it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Blend { #[default] Normal, Screen, Multiply, Add, Overlay }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Prop { Position, Scale, Rotation, Opacity, Volume }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Ease { Linear, #[default] Smooth, In, Out }
impl Ease {
    pub fn at(self, u: f64) -> f64 {
        let u = lim(u, 0., 1.);
        match self { Ease::Linear => u, Ease::Smooth => smooth(u), Ease::In => u * u, Ease::Out => 1. - (1. - u) * (1. - u) }
    }
}

/// A value at a moment. Between two keys of a property the value follows the first one's ease; it holds outside them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Key {
    /// Seconds after the item's start.
    pub at: f64,
    pub prop: Prop,
    /// Position: right of its place (share of the width); Scale: the factor; Rotation: degrees; Opacity: 0..1; Volume: 0..2.
    pub a: f64,
    /// Position only: below its place (share of the height).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub b: f64,
    #[serde(default, skip_serializing_if = "default")]
    pub ease: Ease,
}
/// Two keys of one property closer than this are one moment (half a picture at 60 a second).
pub const KEY_NEAR: f64 = 1. / 120.;

/// Where an item is at a moment, off its place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose { pub dx: f64, pub dy: f64, pub scale: f64, pub rotation: f64, pub opacity: f64 }
impl Pose {
    pub const REST: Pose = Pose { dx: 0., dy: 0., scale: 1., rotation: 0., opacity: 1. };
    pub fn is_rest(&self) -> bool {
        [self.dx, self.dy, self.scale - 1., self.rotation, self.opacity - 1.].iter().all(|v| v.abs() < 1e-9)
    }
}

impl Item {
    pub fn new(start: f64, end: f64, what: What) -> Item {
        Item { id: new_id(), start, end, track: 0, scale: 1., rotation: 0., opacity: 1., keys: vec![], blend: Blend::Normal, what }
    }
    pub fn length(&self) -> f64 { (self.end - self.start).max(0.) }
    pub fn is_sound(&self) -> bool { matches!(self.what, What::Sound(_)) }
    pub fn text(&self) -> Option<&Text> { if let What::Text(t) = &self.what { Some(t) } else { None } }
    pub fn sound(&self) -> Option<&Sound> { if let What::Sound(s) = &self.what { Some(s) } else { None } }
    pub fn video(&self) -> Option<&Video> { if let What::Video(v) = &self.what { Some(v) } else { None } }
    pub fn effect(&self) -> Option<&Effect> { if let What::Effect(e) = &self.what { Some(e) } else { None } }

    fn keyed(&self, prop: Prop, at: f64) -> Option<(f64, f64)> {
        let mut before: Option<&Key> = None;
        for k in self.keys.iter().filter(|k| k.prop == prop) {
            if k.at > at {
                let Some(b) = before else { return Some((k.a, k.b)) };
                let u = b.ease.at((at - b.at) / (k.at - b.at));
                return Some((b.a + (k.a - b.a) * u, b.b + (k.b - b.b) * u));
            }
            before = Some(k);
        }
        before.map(|k| (k.a, k.b))
    }
    /// Its pose by its own values and keys alone.
    pub fn own_pose_at(&self, source: f64) -> Pose {
        if self.keys.is_empty() { return Pose { dx: 0., dy: 0., scale: self.scale, rotation: self.rotation, opacity: self.opacity }; }
        let at = source - self.start;
        let (dx, dy) = self.keyed(Prop::Position, at).unwrap_or_default();
        let one = |p, own| self.keyed(p, at).map_or(own, |v| v.0);
        Pose { dx, dy, scale: one(Prop::Scale, self.scale), rotation: one(Prop::Rotation, self.rotation), opacity: one(Prop::Opacity, self.opacity) }
    }
    /// How it shows at a source moment: its keys, with a text's coming in and going out on top.
    pub fn pose_at(&self, source: f64) -> Pose {
        let own = self.own_pose_at(source);
        let What::Text(t) = &self.what else { return own };
        if t.come == Motion::None && t.go == Motion::None { return own; }
        let m = t.motion(self.start, self.end, source);
        Pose { dx: own.dx + m.dx, dy: own.dy + m.dy, scale: own.scale * m.scale, rotation: own.rotation, opacity: own.opacity * m.opacity }
    }
    /// The biggest it gets: drawn once at this size, then only shrunk.
    pub fn max_scale(&self) -> f64 {
        self.keys.iter().filter(|k| k.prop == Prop::Scale).map(|k| k.a).reduce(f64::max).unwrap_or(self.scale)
    }
    /// Its sound's level `at` seconds after its start: its volume keys, else its own level.
    pub fn volume_at(&self, at: f64) -> f64 {
        let own = match &self.what { What::Sound(s) => s.level, What::Video(v) => v.level, _ => 0. };
        lim(self.keyed(Prop::Volume, at).map_or(own, |v| v.0), 0., MAX_LEVEL)
    }
    pub fn has_volume_keys(&self) -> bool { self.keys.iter().any(|k| k.prop == Prop::Volume) }

    /// With the key, in place of one of its property at the same moment.
    pub fn with_key(&self, key: Key) -> Item {
        let mut i = self.clone();
        i.keys.retain(|k| k.prop != key.prop || (k.at - key.at).abs() > KEY_NEAR);
        let to = i.keys.partition_point(|k| k.at <= key.at);
        i.keys.insert(to, key);
        i
    }
    pub fn without_key(&self, prop: Prop, at: f64) -> Item {
        let mut i = self.clone();
        if let Some(n) = i.keys.iter().position(|k| k.prop == prop && (k.at - at).abs() <= KEY_NEAR) { i.keys.remove(n); }
        i
    }
    pub fn key_near(&self, prop: Prop, at: f64) -> Option<&Key> { self.keys.iter().find(|k| k.prop == prop && (k.at - at).abs() <= KEY_NEAR) }
    /// The key whose ease the value is following.
    pub fn key_before(&self, prop: Prop, at: f64) -> Option<&Key> { self.keys.iter().rev().find(|k| k.prop == prop && k.at <= at + KEY_NEAR) }

    /// Its start moved to `start` with what it shows staying where it is in time: a video or a sound skips into its file, a
    /// caption's words stay where they are said.
    pub fn starting_at(&self, start: f64) -> Item {
        let mut i = self.clone();
        let mut start = start;
        match &mut i.what {
            What::Sound(Sound { from, .. }) | What::Video(Video { from, .. }) => { start = start.max(self.start - *from); *from += start - self.start; }
            What::Text(Text { words: Some(w), .. }) => w.iter_mut().for_each(|s| *s = (*s - (start - self.start)).max(0.)),
            _ => {}
        }
        for k in &mut i.keys { k.at -= start - self.start; }
        i.start = start;
        i.refit()
    }
    /// Its end moved, a video or a sound no further than its file.
    pub fn ending_at(&self, end: f64) -> Item {
        let mut i = self.clone();
        let most = match &self.what {
            What::Sound(Sound { from, file_seconds, .. }) | What::Video(Video { from, file_seconds, .. }) if *file_seconds > 0. => self.start + file_seconds - from,
            _ => f64::INFINITY,
        };
        i.end = end.min(most);
        i.refit()
    }
    /// Its fades within its length: the fade out takes what the fade in leaves.
    fn refit(mut self) -> Item {
        let length = self.length();
        if let What::Sound(Sound { fade_in, fade_out, .. }) | What::Video(Video { fade_in, fade_out, .. }) = &mut self.what {
            *fade_in = lim(*fade_in, 0., length);
            *fade_out = lim(*fade_out, 0., length - *fade_in);
        }
        self
    }
    pub fn faded(&self, rise: f64, fall: f64) -> Item {
        let mut i = self.clone();
        if let What::Sound(Sound { fade_in, fade_out, .. }) | What::Video(Video { fade_in, fade_out, .. }) = &mut i.what { (*fade_in, *fade_out) = (rise, fall); }
        i.refit()
    }
}

// ---------------------------------------------------------------- texts

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextStyle {
    #[default] Plain, Band, Lift, Edge, Halo, Tube, Tag, Follow,
    // Those of 1.0, for edits saved with them.
    Box, Shadow, Outline, Glow, Neon, Pill, Words,
}
impl TextStyle {
    /// The one that took the place of an older one, for a text written now.
    pub fn now(self) -> TextStyle {
        use TextStyle::*;
        match self { Box => Band, Shadow => Lift, Outline => Edge, Glow => Halo, Neon => Tube, Pill => Tag, Words => Follow, x => x }
    }
    /// Each word lights up as it is said.
    pub fn follows(self) -> bool { matches!(self, TextStyle::Follow | TextStyle::Words) }
}
/// Where a text's lines stand in its box: its start is the right for one written right to left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextAlign { #[default] Center, Start, End }
/// How a text comes in or goes out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Motion { #[default] None, Fade, Rise, Side, Pop, Type, Bounce }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub text: String,
    #[serde(rename = "box")]
    pub rect: Rect,
    /// "#RRGGBB".
    pub color: String,
    /// Letter height as a share of the picture's.
    pub size: f64,
    #[serde(default, skip_serializing_if = "default")]
    pub style: TextStyle,
    /// The colour of its style's other part: the box or pill, the outline, the shadow, the word being said. None: the style's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second: Option<String>,
    #[serde(default, skip_serializing_if = "default")]
    pub align: TextAlign,
    /// The key of one of [`FONTS`].
    #[serde(default)]
    pub font: String,
    #[serde(default, skip_serializing_if = "default")]
    pub come: Motion,
    #[serde(default, skip_serializing_if = "default")]
    pub go: Motion,
    /// Captions made together share one: their style changes together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Id>,
    /// When each word is said, seconds after the item's start (none: shared by the words' lengths).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub words: Option<Vec<f64>>,
    /// The sound track a caption was heard in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

impl Default for Text {
    fn default() -> Text {
        Text { text: String::new(), rect: Rect::default(), color: "#FFFFFF".into(), size: 0.08, style: TextStyle::Plain, second: None, align: TextAlign::Center, font: String::new(),
            come: Motion::None, go: Motion::None, group: None, words: None, source: None }
    }
}

/// What a text's coming in and going out make of it: to multiply (opacity, scale) and to add (dx, dy).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionNow { pub opacity: f64, pub dx: f64, pub dy: f64, pub scale: f64 }

/// A character that is drawn with the one before it (marks, joiners, variation selectors, skin tones): never typed alone.
fn joins(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5bd}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{670}'
        | '\u{6d6}'..='\u{6dc}' | '\u{6df}'..='\u{6e4}' | '\u{6e7}' | '\u{6e8}' | '\u{6ea}'..='\u{6ed}' | '\u{8d3}'..='\u{8ff}' | '\u{200c}'..='\u{200f}'
        | '\u{20d0}'..='\u{20ff}' | '\u{fe00}'..='\u{fe0f}' | '\u{1f3fb}'..='\u{1f3ff}' | '\u{e0020}'..='\u{e007f}')
}

impl Text {
    pub const MOTION_SECONDS: f64 = 0.4;
    /// How far it travels, a share of the picture's side.
    const TRAVEL: f64 = 0.06;
    const POP_FROM: f64 = 0.6;
    const LETTER_SECONDS: f64 = 0.04;

    /// Where each letter (as a reader counts them) starts, in UTF-8 bytes.
    pub fn letters(&self) -> Vec<usize> {
        let mut out = Vec::with_capacity(self.text.len());
        let mut glued = false;
        for (i, c) in self.text.char_indices() {
            if !(glued || joins(c)) || i == 0 { out.push(i); }
            glued = c == '\u{200d}';
        }
        out
    }
    /// Seconds a coming in or going out takes: never more than half of the text's time.
    pub fn motion_seconds(&self, kind: Motion, length: f64) -> f64 {
        let own = if kind == Motion::Type { Self::MOTION_SECONDS.max(self.letters().len() as f64 * Self::LETTER_SECONDS) } else { Self::MOTION_SECONDS };
        own.min(length / 2.)
    }
    /// How far in it has come and how far out it has gone, each 0..1.
    fn along(&self, start: f64, end: f64, at: f64) -> (f64, f64) {
        let of = |kind, from: &dyn Fn(f64) -> f64, none| {
            if kind == Motion::None { return none; }
            let s = self.motion_seconds(kind, end - start);
            if s > 0. { lim((at - from(s)) / s, 0., 1.) } else { none }
        };
        (of(self.come, &|_| start, 1.), of(self.go, &|s| end - s, 0.))
    }
    pub fn motion(&self, start: f64, end: f64, at: f64) -> MotionNow {
        let (come, go) = self.along(start, end, at);
        let mut m = MotionNow { opacity: 1., dx: 0., dy: 0., scale: 1. };
        match self.come {
            Motion::None | Motion::Type => {}
            Motion::Bounce => {
                // Drops from above, touches its place at a fifth and three fifths of the way, lands at the end.
                m.opacity = (3. * come).min(1.);
                m.dy = -Self::TRAVEL * (1. - come) * (2.5 * std::f64::consts::PI * come).cos().abs();
            }
            kind => {
                m.opacity = come;
                match kind {
                    Motion::Rise => m.dy = Self::TRAVEL * (1. - come),
                    Motion::Side => m.dx = Self::TRAVEL * (1. - come),
                    Motion::Pop => m.scale = Self::POP_FROM + (1. - Self::POP_FROM) * come,
                    _ => {}
                }
            }
        }
        if !matches!(self.go, Motion::None | Motion::Type) {
            m.opacity *= 1. - go;
            match self.go {
                Motion::Rise => m.dy -= Self::TRAVEL * go,
                Motion::Side => m.dx -= Self::TRAVEL * go,
                Motion::Pop => m.scale *= 1. - (1. - Self::POP_FROM) * go,
                Motion::Bounce => m.dy += Self::TRAVEL * go * go,
                _ => {}
            }
        }
        m
    }
    /// How many bytes of the text are typed at a moment (all of it, unless it is typed in or out).
    pub fn typed(&self, start: f64, end: f64, at: f64) -> usize {
        if self.come != Motion::Type && self.go != Motion::Type { return self.text.len(); }
        let letters = self.letters();
        let (come, go) = self.along(start, end, at);
        let all = letters.len() as f64;
        let mut n = if self.come == Motion::Type { (all * come + 1e-9).floor() } else { all };
        if self.go == Motion::Type { n = n.min((all * (1. - go) - 1e-9).ceil()); }
        letters.get(n.max(0.) as usize).copied().unwrap_or(self.text.len())
    }

    /// Each word's bytes.
    pub fn word_ranges(&self) -> Vec<std::ops::Range<usize>> {
        let mut out = vec![];
        let mut start = None;
        for (i, c) in self.text.char_indices().chain([(self.text.len(), ' ')]) {
            match (c.is_whitespace(), start) {
                (true, Some(s)) => { out.push(s..i); start = None; }
                (false, None) => start = Some(i),
                _ => {}
            }
        }
        out
    }
    /// When each word starts, seconds after the item's start: a caption's own times while they fit its words.
    pub fn word_starts(&self, length: f64) -> Vec<f64> {
        let ranges = self.word_ranges();
        if let Some(own) = &self.words && own.len() == ranges.len() { return own.clone(); }
        let count = |r: &std::ops::Range<usize>| self.text[r.clone()].chars().count() as f64;
        let all = ranges.iter().map(count).sum::<f64>().max(1.);
        let mut at = 0.;
        ranges.iter().map(|r| { let s = at; at += length.max(0.) * count(r) / all; s }).collect()
    }
    /// The word being said `at` seconds after the start: its bytes (the first word before any is said).
    pub fn lit(&self, length: f64, at: f64) -> Option<std::ops::Range<usize>> {
        let starts = self.word_starts(length);
        let n = starts.iter().skip(1).rposition(|s| *s <= at + 1e-9).map_or(0, |i| i + 1);
        self.word_ranges().get(n).cloned()
    }
    /// Written right to left (Arabic, Hebrew).
    pub fn rtl(&self) -> bool { self.text.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fefc}')) }
}

// ---------------------------------------------------------------- drawings, pictures, videos

/// A pen drawing: every stroke made while the pen stayed chosen.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub strokes: Vec<Vec<Point>>,
    pub color: String,
    /// Line width as a share of the picture's height.
    pub width: f64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShapeKind { Arrow, Ellipse, Rectangle }
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shape { pub kind: ShapeKind, pub from: Point, pub to: Point, pub color: String, pub width: f64 }
/// A box whose content is blurred (names, a chat).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlurBox { #[serde(rename = "box")] pub rect: Rect }

/// The shape a picture or a video is cut to inside its box.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Mask { #[default] None, Rounded, Circle }

/// A colour made see-through (a green screen).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColourKey {
    pub color: String,
    /// 0..1: how far from the colour still goes.
    pub tolerance: f64,
    /// 0..1: how wide the edge between gone and whole is.
    pub softness: f64,
}
impl Default for ColourKey { fn default() -> Self { ColourKey { color: "#00FF00".into(), tolerance: 0.3, softness: 0.1 } } }
impl ColourKey {
    /// The distance on the colour plane under which a pixel goes, and over how much more it comes back.
    pub fn reach(&self) -> (f64, f64) { (lim(self.tolerance, 0.01, 1.) / 2., lim(self.softness, 0., 1.) / 2.) }
    /// The key's place on the colour plane (U and V, 0..1).
    pub fn uv(&self) -> (f64, f64) {
        let [r, g, b] = parse_color(&self.color).unwrap_or([0, 255, 0]).map(|v| v as f64 / 255.);
        (0.5 - 0.168736 * r - 0.331264 * g + 0.5 * b, 0.5 + 0.5 * r - 0.418688 * g - 0.081312 * b)
    }
}

/// What a picture and a video over the clip share.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<ColourKey>,
    #[serde(default, skip_serializing_if = "default")]
    pub mask: Mask,
    /// 0..1: how soft the mask's edge is.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub feather: f64,
}

/// A picture or playing GIF.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Image { pub file: String, #[serde(rename = "box")] pub rect: Rect, #[serde(default, flatten)] pub cut: Cut }

/// A video over the clip. It follows the footage under it (cut, faster, backwards or still with it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    pub file: String,
    /// Seconds into its file at the item's start.
    #[serde(default)]
    pub from: f64,
    #[serde(rename = "box")]
    pub rect: Rect,
    #[serde(default, flatten)]
    pub cut: Cut,
    #[serde(default = "one")]
    pub level: f64,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    /// Its file's length; 0: not known.
    #[serde(default)]
    pub file_seconds: f64,
    #[serde(default)]
    pub has_sound: bool,
}
impl Video {
    /// How many show at one time: each is a decoder of its own.
    pub const MAX: usize = 4;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Clean { #[default] Off, Light, Strong }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SoundKind {
    #[default]
    File,
    /// One of Rune's sound effects.
    Kairos,
    Voice,
    /// The clip's own sound, taken off a part ([`Project::detach_sound`]).
    Clip,
}

/// A sound on the edit's time: it plays on through cuts and speeds at its own pace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sound {
    pub file: String,
    /// Which of the file's sound tracks.
    #[serde(default, skip_serializing_if = "default")]
    pub stream: u32,
    #[serde(default)]
    pub from: f64,
    #[serde(default = "one")]
    pub level: f64,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    #[serde(default)]
    pub file_seconds: f64,
    #[serde(default, skip_serializing_if = "default")]
    pub clean: Clean,
    #[serde(default)]
    pub kind: SoundKind,
}
impl Default for Sound {
    fn default() -> Self { Sound { file: String::new(), stream: 0, from: 0., level: 1., fade_in: 0., fade_out: 0., file_seconds: 0., clean: Clean::Off, kind: SoundKind::File } }
}

/// "#RRGGBB" (or "#AARRGGBB") as red, green, blue.
pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#')?;
    if !matches!(h.len(), 6 | 8) { return None; }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}
/// A light colour: its edge is drawn dark (else light).
pub fn is_light(c: [u8; 3]) -> bool { 0.2126 * c[0] as f64 + 0.7152 * c[1] as f64 + 0.0722 * c[2] as f64 > 110. }
