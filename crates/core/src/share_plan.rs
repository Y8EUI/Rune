//! What each place takes and how a clip is made to fit it: length, size, picture, bitrate, crop, caption and file names.
//! Pure decisions; `rune-share` carries them out.
use crate::packet::Codec;
use crate::settings::SharePlatform;
use std::path::{Path, PathBuf};

/// Bitrate that already looks clean for 1080p60 H.264; more only makes the upload bigger. Other sizes get the same bits per pixel.
pub const QUALITY_CAP: u64 = 12_000_000;
const FULL_HD: f64 = 1920.0 * 1080.0;
/// Share of a size limit the estimate may use: room for the file's own overhead and an encoder that overshoots.
pub const SIZE_MARGIN: f64 = 0.92;
/// Below this many bits per pixel H.264 turns to blocks in fast games, so a smaller picture wins.
const MIN_BITS_PER_PIXEL: f64 = 0.035;
/// A 9:16 share's width: the sites' own 1080x1920. A narrower cut is enlarged, a wider one keeps its size.
pub const VERTICAL_WIDTH: u32 = 1080;
/// Shortest part that can be shared.
pub const MIN_TRIM: f64 = 1.0;
/// The longest 9:16 cut YouTube takes as a Short.
pub const SHORTS_SECONDS: f64 = 180.0;
/// Copy's sizes in MB (0: no limit) and what each is for: Discord free, Nitro Basic, Nitro.
pub const COPY_SIZES: [(u32, &str); 4] = [(0, ""), (20, "Discord"), (50, "Nitro Basic"), (500, "Nitro")];
/// The sound's bitrates when a size makes it smaller, biggest first.
const AUDIO_STEPS: [u64; 4] = [192_000, 128_000, 96_000, 64_000];
const SIDES: [u32; 5] = [480, 720, 1080, 1440, 2160];
/// The sites a post everywhere goes to (YouTube is posted on its own).
pub const EVERYWHERE: [SharePlatform; 3] = [SharePlatform::X, SharePlatform::TikTok, SharePlatform::Instagram];

/// What a platform accepts; no limit: `u64::MAX` bytes, infinite seconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spec { pub bytes: u64, pub seconds: f64, pub short_side: u32, pub fps: f64 }

/// What a clip is.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    /// None: something Rune does not write (VP9...).
    pub video: Option<Codec>,
    pub hdr: bool,
    /// How many sound tracks.
    pub tracks: usize,
    /// They are AAC.
    pub aac: bool,
    /// The first one's bitrate; 0: not known.
    pub audio_bps: u64,
    pub bytes: u64,
}
impl Clip {
    /// The sound's bitrate a plan starts from: 192 kb/s when the clip does not say, none without sound.
    pub fn sound_bps(&self) -> u64 { if self.tracks == 0 { 0 } else if self.audio_bps > 0 { self.audio_bps } else { 192_000 } }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rect { pub x: u32, pub y: u32, pub w: u32, pub h: u32 }
impl Rect { pub fn new(x: u32, y: u32, w: u32, h: u32) -> Rect { Rect { x, y, w, h } } }

/// How the picture is framed.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Shape {
    /// The clip's own.
    #[default] Whole,
    /// A 9:16 window at 0 (left) to 1 (right).
    Crop(f64),
    /// 9:16 with the whole picture over a blurred mirror of itself.
    Blurred,
}
impl Shape { pub fn vertical(self) -> bool { self != Shape::Whole } }

/// Everything the maker of the file needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub start: f64,
    pub seconds: f64,
    pub width: u32,
    pub height: u32,
    /// The part of the source picture taken; None: all of it.
    pub crop: Option<Rect>,
    pub blurred: bool,
    pub fps: f64,
    pub video_bps: u64,
    /// The sound made at this bitrate to fit; 0: as good as the clip's own.
    pub audio_bps: u64,
}

/// One stop of the size choice: the picture's short side; `own`: the clip's own size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step { pub side: u32, pub own: bool }

/// `premium`: the X account has Premium (longer and bigger videos).
pub fn spec(p: SharePlatform, premium: bool) -> Spec {
    const ANY: u64 = u64::MAX;
    let s = |bytes, seconds, short_side| Spec { bytes, seconds, short_side, fps: 60.0 };
    match p {
        SharePlatform::Copy => s(ANY, f64::INFINITY, 2160),
        // Up to 1920x1200; 2:20 and 512 MB, or with Premium 3 hours and 8 GB from a computer.
        SharePlatform::X => if premium { s(8_000_000_000, 10_800.0, 1080) } else { s(512_000_000, 140.0, 1080) },
        SharePlatform::TikTok => s(ANY, 600.0, 2160),
        SharePlatform::Instagram => s(ANY, 180.0, 2160),
        // A guest's clip: 10 minutes and 250 MB, kept two days.
        SharePlatform::Streamable => s(250_000_000, 600.0, 1080),
        // 15 minutes for an account that has not verified a phone.
        SharePlatform::YouTube => s(ANY, 900.0, 2160),
        // One cut that every site takes; each still gets its own picture size.
        SharePlatform::All => EVERYWHERE.iter().map(|&p| spec(p, premium)).reduce(|a, b| Spec {
            bytes: a.bytes.min(b.bytes), seconds: a.seconds.min(b.seconds), short_side: a.short_side.min(b.short_side), fps: a.fps.min(b.fps),
        }).unwrap_or(s(ANY, f64::INFINITY, 2160)),
    }
}
/// Copy made to fit `mb` MB (0: no limit).
pub fn copy_spec(mb: u32) -> Spec {
    let s = spec(SharePlatform::Copy, false);
    if mb > 0 { Spec { bytes: mb as u64 * 1_000_000, ..s } } else { s }
}

/// The biggest picture (PNG or JPEG) a site takes; over it a screenshot goes as a JPEG copy.
pub fn picture_limit(p: SharePlatform) -> u64 {
    match p { SharePlatform::X => 5_000_000, SharePlatform::Instagram => 8_000_000, SharePlatform::TikTok => 50_000_000, _ => u64::MAX }
}

/// A clip that may be dragged out as it is: HEVC plays neither in Discord nor on a Windows without its extension; HDR looks washed out.
pub fn plays_everywhere(c: &Clip) -> bool { !c.hdr && matches!(c.video, Some(Codec::H264 | Codec::Av1)) && (c.tracks == 0 || c.aac) }
/// ...and on any phone or chat app: H.264 only.
pub fn plays_on_phones(c: &Clip) -> bool { !c.hdr && c.video == Some(Codec::H264) && (c.tracks == 0 || c.aac) }

// ---------------------------------------------------------------- length

/// The first cut: as much as the platform takes, up to the clip's end (that is where the moment is).
pub fn default_trim(clip: f64, most: f64) -> (f64, f64) { clamp_trim(0.0, clip, clip, most) }

/// Keeps a cut inside the clip, a second long at least and no longer than the platform takes (then the end stays, the start moves).
pub fn clamp_trim(start: f64, end: f64, clip: f64, most: f64) -> (f64, f64) {
    let clip = if clip.is_finite() { clip.max(0.0) } else { 0.0 };
    let inside = |v: f64, or: f64| if v.is_nan() { or } else { v.clamp(0.0, clip) };
    let (mut start, mut end) = (inside(start, 0.0), inside(end, clip));
    let least = MIN_TRIM.min(clip);
    if end - start < least {
        end = clip.min(start + least);
        start = end - least;
    }
    if end - start > most { start = end - most; }
    (start, end)
}

/// The longest part that fits the size at all: the smallest picture at 30 fps with the lowest sound.
pub fn seconds_that_fit(s: &Spec, w: u32, h: u32, vertical: bool) -> f64 {
    if s.bytes == u64::MAX { return f64::INFINITY; }
    let shape = if vertical { Shape::Crop(0.5) } else { Shape::Whole };
    let side = steps(source_side(w, h, vertical), s.short_side).first().map_or(480, |x| x.side);
    let (fw, fh, _) = frame(w, h, shape, side);
    s.bytes as f64 * SIZE_MARGIN * 8.0 / (fw as f64 * fh as f64 * 30.0 * MIN_BITS_PER_PIXEL + AUDIO_STEPS[3] as f64)
}

// ---------------------------------------------------------------- picture

/// The sizes offered, smallest first: the standard ones up to `most`, with the clip's own among them when the platform takes it.
pub fn steps(own: u32, most: u32) -> Vec<Step> {
    let mut v: Vec<Step> = SIDES.iter().filter(|&&s| s <= most && s != own).map(|&side| Step { side, own: false }).collect();
    if own <= most && own > 0 { v.push(Step { side: own, own: true }); }
    v.sort_by_key(|s| s.side);
    v
}
/// The picture's short side before any scaling: the frame's, or the 9:16 window's width.
pub fn source_side(w: u32, h: u32, vertical: bool) -> u32 {
    let (w, h, _) = frame(w, h, if vertical { Shape::Crop(0.5) } else { Shape::Whole }, 0);
    w.min(h)
}
/// The picture's final size with its short side at `side` (0: as it is), and the window it is cut from. All even (4:2:0).
pub fn frame(w: u32, h: u32, shape: Shape, side: u32) -> (u32, u32, Option<Rect>) {
    // A broken file's sizes never overflow what follows.
    let (sw, sh) = (w.clamp(2, 16384), h.clamp(2, 16384));
    let (mut w, mut h, mut crop) = (sw, sh, None);
    if shape.vertical() {
        let wide = sh * 9 / 16 <= sw;
        let cw = (if wide { sh * 9 / 16 } else { sw }).max(2) & !1;
        let ch = (if wide { sh } else { sh.min(cw * 16 / 9) }).max(2) & !1;
        if let Shape::Crop(at) = shape {
            let at = if at.is_finite() { at.clamp(0.0, 1.0) } else { 0.5 };
            // Half to even, as the preview's frame is placed.
            crop = Some(Rect::new((((sw - cw) as f64 * at).round_ties_even() as u32) & !1, ((sh - ch) / 2) & !1, cw, ch));
        }
        (w, h) = (cw, ch);
    }
    let short = w.min(h);
    if side > 0 && side != short {
        let scale = side as f64 / short as f64;
        w = (w as f64 * scale).round() as u32;
        // Exactly 9:16 (1080x1920, not 1080x1924): the cut itself is so only within 2 pixels.
        h = if shape.vertical() { (side as f64 * 16.0 / 9.0).round() as u32 } else { (h as f64 * scale).round() as u32 };
    }
    ((w & !1).max(2), (h & !1).max(2), crop)
}
/// Where a blurred background's parts go: the source window that fills the frame behind (mirrored, blurred), the place of the
/// whole picture in front, and the blur's radius in output pixels.
pub fn background(src_w: u32, src_h: u32, w: u32, h: u32) -> (Rect, Rect, u32) {
    let (sw, sh, w, h) = (src_w.max(2) as u64, src_h.max(2) as u64, w.max(2) as u64, h.max(2) as u64);
    let behind = if sw * h >= sh * w {
        let cw = (sh * w / h).max(2) & !1;
        Rect::new((((sw - cw) / 2) & !1) as u32, 0, cw as u32, sh as u32)
    } else {
        let ch = (sw * h / w).max(2) & !1;
        Rect::new(0, (((sh - ch) / 2) & !1) as u32, sw as u32, ch as u32)
    };
    let (fw, fh) = if sw * h >= sh * w { (w, (sh * w / sw).max(2) & !1) } else { ((sw * h / sh).max(2) & !1, h) };
    (behind, Rect::new((((w - fw) / 2) & !1) as u32, (((h - fh) / 2) & !1) as u32, fw as u32, fh as u32), (w.min(h) / 40).max(2) as u32)
}

/// The size a share starts at: the clip's own (a 9:16 one 1080 wide at least) or the platform's top, stepping down while a size
/// limit would leave too few bits for a clean picture at the full frame rate.
pub fn default_size(s: &Spec, seconds: f64, c: &Clip, shape: Shape) -> Step {
    let all = steps(source_side(c.width, c.height, shape.vertical()), s.short_side);
    let Some(last) = all.len().checked_sub(1) else { return Step { side: s.short_side, own: false } };
    let mut top = all.iter().position(|x| x.own).unwrap_or(last);
    if shape.vertical() { top = top.max(all.iter().rposition(|x| x.side <= VERTICAL_WIDTH.min(s.short_side)).unwrap_or(0)); }
    let fast = full_rate(s, c.fps);
    all[..=top].iter().rev().copied().find(|x| plan(s, 0.0, seconds, c, shape, x.side).fps == fast).unwrap_or(all[0])
}
fn full_rate(s: &Spec, fps: f64) -> f64 { (if fps > 0.0 && fps.is_finite() { fps } else { 60.0 }).min(s.fps) }

/// The sound's bitrate for a size: 0 (as it is) when it takes no more than a tenth of what the size leaves each second,
/// else the biggest step that does, never below 64 kb/s.
pub fn audio_for(s: &Spec, seconds: f64, own: u64) -> u64 {
    if s.bytes == u64::MAX || seconds <= 0.0 { return 0; }
    let share = s.bytes as f64 * SIZE_MARGIN * 8.0 / seconds * 0.10;
    if own > 0 && own as f64 <= share { return 0; }
    let step = AUDIO_STEPS.into_iter().find(|&a| a as f64 <= share).unwrap_or(AUDIO_STEPS[3]);
    if own > 0 && step >= own { 0 } else { step }
}

/// The plan for a part of the clip (already within the platform's length) with its picture's short side at `side` (0: its own).
pub fn plan(s: &Spec, start: f64, seconds: f64, c: &Clip, shape: Shape, side: u32) -> Plan {
    let (width, height, crop) = frame(c.width, c.height, shape, side);
    let pixels = width as f64 * height as f64;
    let mut video = QUALITY_CAP as f64 * pixels / FULL_HD;
    let own = c.sound_bps();
    let audio_bps = if own == 0 { 0 } else { audio_for(s, seconds, own) };
    if s.bytes != u64::MAX && seconds > 0.0 {
        video = video.min((s.bytes as f64 * SIZE_MARGIN * 8.0 / seconds).floor() - (if audio_bps > 0 { audio_bps } else { own }) as f64);
    }
    let video = video.max(100_000.0);
    // The full frame rate while the picture stays clean, else 30 so each picture gets more bits.
    let fast = full_rate(s, c.fps);
    let fps = if video / (pixels * fast) >= MIN_BITS_PER_PIXEL { fast } else { fast.min(30.0) };
    Plan { start, seconds, width, height, crop, blurred: shape == Shape::Blurred, fps, video_bps: video as u64, audio_bps }
}
/// A copy of a part at Copy's size.
pub fn copy_plan(mb: u32, c: &Clip, start: f64, seconds: f64) -> Plan {
    let s = copy_spec(mb);
    plan(&s, start, seconds, c, Shape::Whole, default_size(&s, seconds, c, Shape::Whole).side)
}

/// The cut can go as it is, without a second encoding: H.264 with AAC sound at the plan's picture and rate, no more bits each
/// second than an encoding would send (15 % over at most), its part of the file within the size. It must also start on a key picture.
pub fn copies_as_it_is(p: &Plan, c: &Clip, most: u64) -> bool {
    plays_on_phones(c) && c.bytes > 0 && c.seconds > 0.0
        && p.crop.is_none() && !p.blurred && p.audio_bps == 0 && (p.width, p.height) == (c.width, c.height) && (p.fps - c.fps).abs() <= 0.5
        && c.bytes as f64 * 8.0 / c.seconds <= p.video_bps as f64 * 1.15 + (c.sound_bps() * c.tracks.max(1) as u64) as f64
        && p.seconds / c.seconds * c.bytes as f64 <= most as f64 * SIZE_MARGIN
}

/// The bitrate for one more try when a file came out over its size (`tried`: tries so far, two at most); None: it does not fit.
pub fn retry(bps: u64, file: u64, video: u64, most: u64, tried: u32, seconds: f64) -> Option<u64> {
    let room = most.checked_sub(file.saturating_sub(video))? as f64;
    let mut next = bps as f64 * (0.95 * room / video.max(1) as f64).min(0.9);
    // A calm picture that stayed under its bitrate gets the room's own rate, not a cut of the rate it did not use.
    if seconds > 0.0 { next = next.min(0.95 * room * 8.0 / (seconds + 1.0)); }
    (tried < 2 && next >= 50_000.0).then_some(next as u64)
}

// ---------------------------------------------------------------- words

/// A caption's length against what a site takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CaptionFit { pub used: usize, pub most: usize, pub tags: usize, pub most_tags: usize }
impl CaptionFit { pub fn fits(&self) -> bool { self.used <= self.most && self.tags <= self.most_tags } }

/// X counts a link as 23 and most other scripts' signs and emoji as 2; the others count UTF-16 units. None: no caption there.
pub fn caption_fit(p: SharePlatform, premium: bool, text: &str) -> Option<CaptionFit> {
    let plain = text.encode_utf16().count();
    let (used, most, most_tags) = match p {
        SharePlatform::X => (x_length(text), if premium { 25_000 } else { 280 }, usize::MAX),
        SharePlatform::TikTok => (plain, 2200, 5),
        SharePlatform::Instagram => (plain, 2200, 5),
        SharePlatform::YouTube => (plain, 100, usize::MAX),
        SharePlatform::All => {
            let (x, i) = (caption_fit(SharePlatform::X, premium, text)?, caption_fit(SharePlatform::Instagram, premium, text)?);
            let tight = if x.most.saturating_sub(x.used) <= i.most.saturating_sub(i.used) { x } else { i };
            return Some(CaptionFit { tags: i.tags, most_tags: i.most_tags, ..tight });
        }
        SharePlatform::Copy | SharePlatform::Streamable => return None,
    };
    Some(CaptionFit { used, most, tags: hashtags(text).len(), most_tags })
}
fn x_length(text: &str) -> usize {
    let mut n = 0;
    for (i, word) in text.split(char::is_whitespace).enumerate() {
        if i > 0 { n += 1; }
        if word.starts_with("https://") || word.starts_with("http://") { n += 23; continue; }
        let mut joined = false;
        for c in word.chars() {
            let u = c as u32;
            // An emoji's joiners, skin tones and variants belong to it.
            if u == 0x200D { joined = true; continue; }
            if matches!(u, 0xFE0E | 0xFE0F | 0x1F3FB..=0x1F3FF) { continue; }
            if std::mem::take(&mut joined) && u > 0x2000 { continue; }
            n += if matches!(u, 0..=4351 | 8192..=8205 | 8208..=8223 | 8242..=8247) { 1 } else { 2 };
        }
    }
    n
}

/// The words of a hashtag: letters, digits, marks and the underscore.
fn tag_char(c: char) -> bool { c == '_' || word_char(c) }
fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c as u32, 0x300..=0x36F | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6ED | 0x900..=0x903 | 0x93A..=0x94F)
}
/// Every hashtag of a text, in order.
pub fn hashtags(text: &str) -> Vec<&str> {
    let mut v = vec![];
    let mut rest = text;
    while let Some(i) = rest.find('#') {
        rest = &rest[i..];
        let end = rest[1..].find(|c| !tag_char(c)).map_or(rest.len(), |e| e + 1);
        if end > 1 { v.push(&rest[..end]); }
        rest = &rest[end..];
    }
    v
}
/// The game as a hashtag: #EldenRing, or its words kept apart in other scripts (#لعبة_تجريبية); empty for none.
pub fn game_tag(game: &str) -> String {
    if game.trim().is_empty() || game.eq_ignore_ascii_case("Desktop") { return String::new(); }
    let words: Vec<&str> = game.split(|c| !word_char(c)).filter(|w| !w.is_empty()).collect();
    if words.is_empty() { return String::new(); }
    if !words.iter().all(|w| w.chars().all(|c| (c as u32) < 0x250)) { return format!("#{}", words.join("_")); }
    let mut s = String::from("#");
    for w in words {
        // TikTok, YouTube: the name's own capitals stay.
        if w.chars().any(char::is_uppercase) && w.chars().any(char::is_lowercase) { s.push_str(w); continue; }
        let mut c = w.chars();
        if let Some(first) = c.next() { s.extend(first.to_uppercase()); s.push_str(&c.as_str().to_lowercase()); }
    }
    s
}
fn joined<'a>(tags: impl Iterator<Item = &'a str>) -> String {
    let mut kept: Vec<&str> = vec![];
    for t in tags { if !t.is_empty() && !kept.iter().any(|k| k.to_lowercase() == t.to_lowercase()) { kept.push(t); } }
    kept.join(" ")
}
/// The caption a share opens with: the game's hashtag, then the user's own.
pub fn caption(game: &str, saved: &str) -> String {
    let g = game_tag(game);
    joined(std::iter::once(g.as_str()).chain(hashtags(saved)))
}
/// The hashtags to suggest next time: the user's own, not this clip's game.
pub fn remember_tags(caption: &str, game: &str) -> String {
    let g = game_tag(game).to_lowercase();
    joined(hashtags(caption).into_iter().filter(|t| t.to_lowercase() != g))
}
/// The caption as a YouTube title: 100 characters at most, without the two it refuses; a 9:16 cut says #Shorts. Empty stays empty.
pub fn youtube_title(caption: &str, vertical: bool) -> String {
    const TAG: &str = "#Shorts";
    let title: String = caption.chars().filter(|c| !matches!(c, '<' | '>')).collect();
    let title = title.trim();
    let add = vertical && !title.is_empty() && !title.to_lowercase().contains("#shorts");
    let (room, mut units, mut end) = (100 - if add { TAG.len() + 1 } else { 0 }, 0, 0);
    for (i, c) in title.char_indices() {
        units += c.len_utf16();
        if units > room { break; }
        end = i + c.len_utf8();
    }
    let title = title[..end].trim_end();
    if add { format!("{title} {TAG}") } else { title.into() }
}

// ---------------------------------------------------------------- names

/// Windows paths, also where the tests run.
fn parts(p: &Path) -> (String, String) {
    let s = p.to_string_lossy();
    let s = s.trim_end_matches(['/', '\\']);
    let (dir, file) = s.rsplit_once(['/', '\\']).unwrap_or(("", s));
    let stem = file.rsplit_once('.').filter(|x| !x.0.is_empty()).map_or(file, |x| x.0);
    (dir.rsplit(['/', '\\']).next().unwrap_or("").trim_end_matches(':').into(), stem.into())
}
/// The game's name in front of the date in a clip's file name ("ELDEN RING 2026-10-12 21-04-55 (2).mp4"), or a renamed file's whole name.
pub fn game_of_file(path: &Path) -> String {
    let stem = parts(path).1;
    crate::names::split(&stem).map(|s| s.0.to_string()).unwrap_or(stem)
}
/// The clips folder's "Shared", where Copy keeps what it makes.
pub fn shared_folder(clips: &Path) -> PathBuf { clips.join("Shared") }
/// A copy named after its clip, its part and size: "Game 2026-10-12 21-04-55 (4.30-5.00, 20 MB).mp4"; a clip outside its game's
/// folder has its folder's name in it too, so one of the same name elsewhere never takes its copy.
pub fn copy_file(shared: &Path, clip: &Path, start: f64, end: f64, mb: u32) -> PathBuf {
    let (folder, name) = parts(clip);
    let from = if folder.is_empty() || name.to_lowercase().starts_with(&folder.to_lowercase()) { String::new() } else { format!("{folder}, ") };
    let size = if mb > 0 { format!(", {mb} MB") } else { String::new() };
    shared.join(format!("{name} ({from}{}-{}{size}).mp4", stamp(start), stamp(end)))
}
fn stamp(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    if s >= 3600 { format!("{}.{:02}.{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}.{:02}", s / 60, s % 60) }
}
/// A prepared upload: the clip's own name (the upload then shows the game and the date), one folder per platform.
pub fn upload_file(folder: &Path, p: SharePlatform, clip: &Path, ext: &str) -> PathBuf {
    folder.join(p.id()).join(format!("{}.{ext}", parts(clip).1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use SharePlatform::*;

    fn clip(w: u32, h: u32) -> Clip {
        Clip { seconds: 30.0, width: w, height: h, fps: 60.0, video: Some(Codec::H264), hdr: false, tracks: 1, aac: true, audio_bps: 192_000, bytes: 30_000_000 }
    }
    const CROP: Shape = Shape::Crop(0.5);
    fn own(side: u32) -> Step { Step { side, own: true } }
    fn std(side: u32) -> Step { Step { side, own: false } }

    #[test]
    fn trims() {
        assert_eq!(default_trim(300.0, f64::INFINITY), (0.0, 300.0));
        assert_eq!(default_trim(300.0, 140.0), (160.0, 300.0));
        assert_eq!(default_trim(12.0, 140.0), (0.0, 12.0));
        assert_eq!(clamp_trim(-5.0, 400.0, 300.0, f64::INFINITY), (0.0, 300.0));
        assert_eq!(clamp_trim(100.0, 100.2, 300.0, f64::INFINITY), (100.0, 101.0));
        assert_eq!(clamp_trim(300.0, 300.0, 300.0, f64::INFINITY), (299.0, 300.0));
        assert_eq!(clamp_trim(f64::NAN, f64::NAN, f64::NAN, 10.0), (0.0, 0.0));
    }
    #[test]
    fn specs() {
        assert_eq!(spec(X, false).seconds, 140.0);
        assert!(spec(X, true).seconds >= 3600.0 && spec(X, true).bytes > spec(X, false).bytes);
        assert_eq!(spec(All, false).seconds, 140.0);
        assert_eq!((spec(X, false).short_side, spec(TikTok, false).short_side), (1080, 2160));
        assert_eq!(copy_spec(0).bytes, u64::MAX);
        assert_eq!(copy_spec(20).bytes, 20_000_000);
    }
    #[test]
    fn sizes_offered() {
        let show = |own, most| steps(own, most).iter().map(|s| if s.own { format!("[{}]", s.side) } else { s.side.to_string() }).collect::<Vec<_>>().join(" ");
        assert_eq!(show(1440, 2160), "480 720 1080 [1440] 2160");
        assert_eq!(show(1440, 1080), "480 720 1080");
        assert_eq!(show(810, 1080), "480 720 [810] 1080");
        assert_eq!(show(360, 1080), "[360] 480 720 1080");
    }
    #[test]
    fn frames() {
        assert_eq!(frame(2560, 1440, Shape::Whole, 1080), (1920, 1080, None));
        assert_eq!(frame(2560, 1440, Shape::Whole, 2160), (3840, 2160, None));
        assert_eq!(frame(2560, 1440, CROP, 0), (810, 1440, Some(Rect::new(874, 0, 810, 1440))));
        assert_eq!(frame(1920, 1080, CROP, 1080).0, 1080);
        assert_eq!(frame(1920, 1080, CROP, 1080).1, 1920);
        assert_eq!(frame(1920, 1080, Shape::Crop(1.0), 0), (606, 1080, Some(Rect::new(1314, 0, 606, 1080))));
        assert_eq!(frame(1920, 1080, Shape::Blurred, 1080), (1080, 1920, None));
        let (w, h, _) = frame(1366, 768, Shape::Whole, 720);
        assert!(w % 2 == 0 && h % 2 == 0);
        for (w, h) in [(0, 0), (1, 1), (u32::MAX, 3), (3, u32::MAX)] {
            for s in [Shape::Whole, Shape::Crop(f64::NAN), Shape::Blurred] { let f = frame(w, h, s, 1080); assert!(f.0 >= 2 && f.1 >= 2); }
        }
    }
    #[test]
    fn backgrounds() {
        let (behind, front, blur) = background(1920, 1080, 1080, 1920);
        assert_eq!(behind, Rect::new(656, 0, 606, 1080));
        assert_eq!(front, Rect::new(0, 656, 1080, 606));
        assert_eq!(blur, 27);
        let (behind, front, _) = background(1080, 2400, 1080, 1920);
        assert_eq!((behind.w, behind.h, front.h), (1080, 1920, 1920));
    }
    #[test]
    fn a_limit_steps_the_picture_down() {
        let s = copy_spec(20);
        let c = clip(2560, 1440);
        assert_eq!(default_size(&s, 30.0, &c, Shape::Whole), std(1080));
        let p = plan(&s, 270.0, 30.0, &c, Shape::Whole, 1080);
        assert!((p.video_bps + 192_000) as f64 * 30.0 / 8.0 <= 19e6 && p.video_bps > 3_000_000);
        let side = default_size(&s, 300.0, &c, Shape::Whole).side;
        let p = plan(&s, 0.0, 300.0, &c, Shape::Whole, side);
        assert_eq!((p.height, p.fps, p.audio_bps), (480, 30.0, 64_000));
        assert!((p.video_bps + p.audio_bps) as f64 * 300.0 / 8.0 <= 19e6);
        assert!((100.0..200.0).contains(&seconds_that_fit(&copy_spec(10), 2560, 1440, false)));
        assert_eq!(seconds_that_fit(&copy_spec(0), 2560, 1440, false), f64::INFINITY);
    }
    #[test]
    fn the_size_a_share_starts_at() {
        let d = |p, w, h, shape| default_size(&spec(p, false), 30.0, &clip(w, h), shape);
        assert_eq!(d(Copy, 2560, 1440, Shape::Whole), own(1440));
        assert_eq!(d(X, 2560, 1440, Shape::Whole), std(1080));
        assert_eq!(d(X, 1920, 1080, Shape::Whole), own(1080));
        assert_eq!(d(TikTok, 1920, 1080, CROP), std(1080));
        assert_eq!(d(TikTok, 3840, 2160, CROP), own(1214));
        assert_eq!(d(X, 3840, 2160, CROP), std(1080));
    }
    #[test]
    fn bitrates() {
        let c = clip(2560, 1440);
        let p = |platform, shape, side| plan(&spec(platform, false), 0.0, 30.0, &c, shape, side);
        assert_eq!(p(Copy, Shape::Whole, 2160).video_bps, 48_000_000);
        assert_eq!(p(Copy, Shape::Whole, 720).video_bps, 5_333_333);
        assert_eq!(p(TikTok, CROP, 0).video_bps, 6_750_000);
        assert_eq!(p(Instagram, CROP, 1080).video_bps, 12_000_000);
        assert_eq!(audio_for(&copy_spec(10), 60.0, 192_000), 96_000);
        assert_eq!(audio_for(&copy_spec(10), 120.0, 192_000), 64_000);
        assert_eq!(audio_for(&copy_spec(50), 60.0, 192_000), 0);
        assert_eq!(audio_for(&spec(X, false), 140.0, 192_000), 0);
        let silent = Clip { tracks: 0, ..clip(1920, 1080) };
        assert_eq!(plan(&copy_spec(10), 0.0, 60.0, &silent, Shape::Whole, 0).audio_bps, 0);
    }
    #[test]
    fn as_it_is() {
        let c = Clip { audio_bps: 160_000, ..clip(1920, 1080) };
        let p = |platform, c: &Clip, shape| plan(&spec(platform, false), 0.0, 30.0, c, shape, 1080);
        let t = p(TikTok, &c, Shape::Whole);
        assert!(copies_as_it_is(&t, &c, u64::MAX));
        assert!(!copies_as_it_is(&t, &Clip { video: Some(Codec::Av1), ..c.clone() }, u64::MAX));
        assert!(!copies_as_it_is(&t, &Clip { hdr: true, ..c.clone() }, u64::MAX));
        assert!(!copies_as_it_is(&p(TikTok, &c, CROP), &c, u64::MAX));
        assert!(!copies_as_it_is(&p(TikTok, &c, Shape::Blurred), &c, u64::MAX));
        assert!(!copies_as_it_is(&t, &Clip { bytes: 225_000_000, ..c.clone() }, u64::MAX));
        assert!(!copies_as_it_is(&t, &c, 20_000_000));
        assert!(!copies_as_it_is(&t, &Clip { bytes: 0, ..c.clone() }, u64::MAX));
        assert!(plays_on_phones(&c) && plays_everywhere(&Clip { video: Some(Codec::Av1), ..c.clone() }) && !plays_everywhere(&Clip { video: Some(Codec::Hevc), ..c }));
    }
    #[test]
    fn one_more_try() {
        let next = retry(5_000_000, 22_000_000, 21_000_000, 20_000_000, 1, 30.0).unwrap();
        assert!(next < 5_000_000 && (next as f64 * 31.0 / 8.0) <= 19_000_000.0);
        assert_eq!(retry(5_000_000, 22_000_000, 21_000_000, 20_000_000, 2, 30.0), None);
        assert_eq!(retry(60_000, 22_000_000, 100, 20_000_000, 1, 30.0), None);
    }
    #[test]
    fn captions() {
        assert_eq!(caption("ELDEN RING™", "#gaming"), "#EldenRing #gaming");
        assert_eq!(caption("لعبة تجريبية", "#clips"), "#لعبة_تجريبية #clips");
        assert_eq!(caption("Desktop", "#gaming #Gaming"), "#gaming");
        assert_eq!(remember_tags("What a clutch #Valorant #gaming #fps", "Valorant"), "#gaming #fps");
        assert_eq!(hashtags("a #b, ##c # d#e"), ["#b", "#c", "#e"]);
        assert_eq!(youtube_title(" #EldenRing #gaming ", true), "#EldenRing #gaming #Shorts");
        assert_eq!(youtube_title("Sam's #shorts", true), "Sam's #shorts");
        assert_eq!(youtube_title("a <b>", false), "a b");
        assert_eq!(youtube_title("", true), "");
        let long = youtube_title(&format!("{}😀", "x".repeat(91)), true);
        assert_eq!(long, format!("{} #Shorts", "x".repeat(91)));
        let x = |t| caption_fit(X, false, t).unwrap().used;
        assert_eq!((x("abc"), x("你好"), x("👨‍👩‍👧"), x("a https://example.com/very/long/address/indeed/yes")), (3, 4, 2, 25));
        assert!(!caption_fit(Instagram, false, "#1a #2a #3a #4a #5a #6a").unwrap().fits());
        assert!(caption_fit(Copy, false, "x").is_none());
    }
    #[test]
    fn names() {
        let g = |p: &str| game_of_file(Path::new(p));
        assert_eq!(g(r"D:\Clips\ELDEN RING\ELDEN RING 2026-10-12 21-04-55.mp4"), "ELDEN RING");
        assert_eq!(g(r"D:\Clips\Valorant 2026-10-12 21-04-55 (2).mp4"), "Valorant");
        assert_eq!(g(r"D:\Clips\my clip.mp4"), "my clip");
        assert_eq!(g("لقطة.mp4"), "لقطة");
        let c = |p: &str, mb| copy_file(Path::new("S"), Path::new(p), 270.0, 300.4, mb).file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(c(r"D:\Clips\Game\Game 2026-10-12 21-04-55.mp4", 20), "Game 2026-10-12 21-04-55 (4.30-5.00, 20 MB).mp4");
        assert_eq!(c(r"D:\Rune\Game 2026-10-12 21-04-55.mp4", 0), "Game 2026-10-12 21-04-55 (Rune, 4.30-5.00).mp4");
    }
}
