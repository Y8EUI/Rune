//! Words: DirectWrite layouts in the program's own fonts, measured once and kept while they are shown.
//! Alexandria where the program speaks Arabic or Urdu; else Inter for Latin and IBM Plex Sans Arabic for Arabic runs. Geist Mono for
//! times; Windows fills in every other script.
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{HSTRING, Interface, Result, w};

use crate::geom::{Color, Vec2, vec2};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Weight { #[default] Regular, Medium, Semi, Bold }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Font { #[default] Ui, Mono }
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextAlign { #[default] Start, Center, End }

/// Words and how they look. Any `&str` or `String` is one too, 13 DIPs in the theme's text colour.
#[derive(Clone, Debug)]
pub struct Text<'a> {
    pub(crate) s: Cow<'a, str>,
    pub(crate) size: f32,
    pub(crate) weight: Weight,
    pub(crate) font: Font,
    pub(crate) color: Option<Color>,
    /// Most lines; more ends in "…". 0: as many as it needs.
    pub(crate) lines: u32,
    pub(crate) align: TextAlign,
    pub(crate) ltr: bool,
    pub(crate) underline: bool,
    pub(crate) line_h: f32,
    pub(crate) muted: bool,
    pub(crate) raw: bool,
}
impl<'a> Text<'a> {
    pub fn new(s: impl Into<Cow<'a, str>>) -> Text<'a> {
        Text { s: s.into(), size: 13.0, weight: Weight::Regular, font: Font::Ui, color: None, lines: 1, align: TextAlign::Start, ltr: false, underline: false, line_h: 0.0, muted: false, raw: false }
    }
    pub fn size(mut self, px: f32) -> Self { self.size = px; self }
    pub fn weight(mut self, w: Weight) -> Self { self.weight = w; self }
    pub fn medium(self) -> Self { self.weight(Weight::Medium) }
    pub fn semi(self) -> Self { self.weight(Weight::Semi) }
    pub fn bold(self) -> Self { self.weight(Weight::Bold) }
    /// Geist Mono: times, sizes that change in place.
    pub fn mono(mut self) -> Self { self.font = Font::Mono; self }
    pub fn color(mut self, c: Color) -> Self { self.color = Some(c); self }
    /// The theme's secondary text colour.
    pub fn muted(mut self) -> Self { self.muted = true; self }
    /// Wraps onto as many lines as it needs (one line with "…" otherwise).
    pub fn wrap(mut self) -> Self { self.lines = 0; self }
    /// Wraps onto `n` lines at most.
    pub fn lines(mut self, n: u32) -> Self { self.lines = n; self }
    pub fn align(mut self, a: TextAlign) -> Self { self.align = a; self }
    pub fn center(self) -> Self { self.align(TextAlign::Center) }
    /// Left-to-right order whatever it holds (a path, a combo, "2560×1440"); it still sits at the layout's start.
    pub fn ltr(mut self) -> Self { self.ltr = true; self }
    /// Exactly these characters: a field finds the caret by them.
    pub(crate) fn raw(mut self) -> Self { self.raw = true; self }
    pub fn underline(mut self) -> Self { self.underline = true; self }
    /// The height of a line (1.5 times the size otherwise).
    pub fn line_height(mut self, px: f32) -> Self { self.line_h = px; self }
    pub(crate) fn lh(&self) -> f32 { if self.line_h > 0.0 { self.line_h } else { (self.size * 1.5).round() } }
}
impl<'a> From<&'a str> for Text<'a> { fn from(s: &'a str) -> Self { Text::new(s) } }
impl<'a> From<&'a String> for Text<'a> { fn from(s: &'a String) -> Self { Text::new(s.as_str()) } }
impl From<String> for Text<'_> { fn from(s: String) -> Self { Text::new(s) } }

fn arabic(c: u32) -> bool { matches!(c, 0x600..=0x6FF | 0x750..=0x77F | 0x870..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF) }
/// It has every letter of these languages.
fn alexandria() -> bool { matches!(rune_core::text::language(), "ar" | "ur") }
fn rtl_letter(c: char) -> bool { let c = c as u32; (arabic(c) && !matches!(c, 0x660..=0x669 | 0x6F0..=0x6F9)) || matches!(c, 0x590..=0x5FF) }
/// Whether a text reads right to left: by its first letter, except that in a right-to-left window any Arabic decides.
pub(crate) fn reads_rtl(s: &str, ui_rtl: bool) -> bool {
    if ui_rtl { s.chars().any(rtl_letter) } else { s.chars().find(|c| c.is_alphabetic()).is_some_and(rtl_letter) }
}

/// In a line that reads right to left "651 MB" would stand as "MB 651": a mark before the number keeps it and its unit in order.
fn units(s: &str) -> Cow<'_, str> {
    const LRM: char = '\u{200E}';
    let mut out = String::new();
    let (mut kept, mut before) = (0, ' ');
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !c.is_ascii_digit() { before = c; continue; }
        let kept_already = before.is_ascii_alphanumeric() || matches!(before, LRM | '\u{2066}');
        before = c;
        while let Some(&(_, d)) = it.peek() { if d.is_ascii_digit() || matches!(d, '.' | ',') { before = d; it.next(); } else { break; } }
        if kept_already { continue; }
        let rest = &s[it.peek().map_or(s.len(), |n| n.0)..];
        if rest.strip_prefix([' ', '\u{A0}']).unwrap_or(rest).starts_with(|c: char| c.is_ascii_alphabetic()) { out.push_str(&s[kept..i]); out.push(LRM); kept = i; }
    }
    if kept == 0 && out.is_empty() { return s.into(); }
    out.push_str(&s[kept..]);
    out.into()
}

/// A laid out text. Its picture starts at `0,0`; aligned inside the width it was laid out for.
pub(crate) struct Laid { pub layout: IDWriteTextLayout, pub size: Vec2, pub line_h: f32, pub start_x: f32, /** Laid out on one endless line. */ pub one: bool }
pub(crate) type LaidRef = Rc<Laid>;

struct Kept { laid: LaidRef, used: u64 }
pub(crate) struct Fonts {
    f: IDWriteFactory,
    own: Option<IDWriteFontCollection>,
    /// The language's own of `own_fonts` are the Arabic ones.
    alexandria: bool,
    formats: HashMap<(u32, Weight, Font), (IDWriteTextFormat, IDWriteInlineObject)>,
    kept: HashMap<u64, Kept>,
    tick: u64,
    locale: HSTRING,
    pub params: Option<IDWriteRenderingParams>,
}
impl Fonts {
    pub fn new() -> Result<Fonts> {
        // Shared: one cache of glyphs for the whole program. Wine's shared one breaks when two threads use it.
        let kind = if crate::gpu::under_wine() { DWRITE_FACTORY_TYPE_ISOLATED } else { DWRITE_FACTORY_TYPE_SHARED };
        let f: IDWriteFactory = unsafe { DWriteCreateFactory(kind)? };
        let own = own_fonts(&f);
        // Grey smoothing with a little more contrast than Windows's default: small light words on dark cards stay crisp.
        let params = f.cast::<IDWriteFactory2>().ok().and_then(|f2| unsafe {
            f2.CreateCustomRenderingParams(1.8, 0.5, 1.0, 0.0, DWRITE_PIXEL_GEOMETRY_FLAT, DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_GRID_FIT_MODE_DEFAULT).ok()?.cast().ok()
        });
        Ok(Fonts { f, own, alexandria: alexandria(), formats: HashMap::new(), kept: HashMap::new(), tick: 0, locale: HSTRING::from(rune_core::text::language()), params })
    }
    /// Layouts not shown for a while go.
    pub fn new_frame(&mut self) {
        self.tick += 1;
        if self.kept.len() > 400 { let t = self.tick; self.kept.retain(|_, k| t - k.used < 8); }
    }
    /// The language is another.
    pub fn clear(&mut self) {
        self.kept.clear();
        self.formats.clear();
        self.locale = HSTRING::from(rune_core::text::language());
        if std::mem::replace(&mut self.alexandria, alexandria()) != alexandria() { self.own = own_fonts(&self.f); }
    }

    fn format(&mut self, size: f32, weight: Weight, font: Font) -> Result<(IDWriteTextFormat, IDWriteInlineObject)> {
        if let Some(f) = self.formats.get(&(size.to_bits(), weight, font)) { return Ok(f.clone()); }
        let w = match weight { Weight::Regular => DWRITE_FONT_WEIGHT_NORMAL, Weight::Medium => DWRITE_FONT_WEIGHT_MEDIUM, Weight::Semi => DWRITE_FONT_WEIGHT_SEMI_BOLD, Weight::Bold => DWRITE_FONT_WEIGHT_BOLD };
        let family = match font { Font::Ui => if alexandria() { w!("Alexandria") } else { w!("Inter") }, Font::Mono => w!("Geist Mono") };
        let r = unsafe {
            let f = self.f.CreateTextFormat(family, self.own.as_ref(), w, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size, &self.locale)?;
            let dots = self.f.CreateEllipsisTrimmingSign(&f)?;
            (f, dots)
        };
        self.formats.insert((size.to_bits(), weight, font), r.clone());
        Ok(r)
    }

    /// Laid out in `width` (infinite: on one line, drawn from its left edge). `rtl`: the layout's direction.
    pub fn lay(&mut self, t: &Text, width: f32, rtl: bool) -> LaidRef {
        let one = !width.is_finite();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (&t.s, t.size.to_bits(), t.weight, t.font, t.lines, t.align, t.ltr, t.underline, t.line_h.to_bits(), t.raw, rtl, if one { u32::MAX } else { width.to_bits() }).hash(&mut h);
        let key = h.finish();
        if let Some(k) = self.kept.get_mut(&key) { k.used = self.tick; return k.laid.clone(); }
        let s = if t.raw || t.ltr || !reads_rtl(&t.s, rtl) { Cow::Borrowed(&*t.s) } else { units(&t.s) };
        let wide: Vec<u16> = s.encode_utf16().collect();
        let laid = Rc::new(self.build(t, &wide, width, rtl).or_else(|_| self.build(t, &[], width, rtl)).expect("DirectWrite lays out an empty text"));
        self.kept.insert(key, Kept { laid: laid.clone(), used: self.tick });
        laid
    }
    fn build(&mut self, t: &Text, wide: &[u16], width: f32, rtl: bool) -> Result<Laid> {
        let one = !width.is_finite();
        let (format, dots) = self.format(t.size, t.weight, t.font)?;
        let lh = t.lh();
        unsafe {
            let tall = if t.lines > 1 && !one { lh * t.lines as f32 + 0.5 } else { 1e5 };
            let l = self.f.CreateTextLayout(wide, &format, if one { 16384.0 } else { width.max(1.0) }, tall)?;
            // The same line height for every font in it, its capitals centred in the line.
            l.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, lh, ((lh + t.size * 0.72) / 2.0).round())?;
            let reads = !t.ltr && reads_rtl(&t.s, rtl);
            l.SetReadingDirection(if reads { DWRITE_READING_DIRECTION_RIGHT_TO_LEFT } else { DWRITE_READING_DIRECTION_LEFT_TO_RIGHT })?;
            let right = !one && match t.align { TextAlign::Start => rtl, TextAlign::End => !rtl, TextAlign::Center => false };
            l.SetTextAlignment(if !one && t.align == TextAlign::Center { DWRITE_TEXT_ALIGNMENT_CENTER } else if right == reads { DWRITE_TEXT_ALIGNMENT_LEADING } else { DWRITE_TEXT_ALIGNMENT_TRAILING })?;
            l.SetWordWrapping(if one || t.lines == 1 { DWRITE_WORD_WRAPPING_NO_WRAP } else { DWRITE_WORD_WRAPPING_WRAP })?;
            if !one && t.lines > 0 { l.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, ..Default::default() }, &dots)?; }
            self.dress(&l, wide, t);
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            let lines = if t.lines > 0 { m.lineCount.min(t.lines) } else { m.lineCount }.max(1);
            Ok(Laid { size: vec2(if one { m.widthIncludingTrailingWhitespace } else { m.widthIncludingTrailingWhitespace.min(width) }.ceil(), lines as f32 * lh), layout: l, line_h: lh, start_x: if one { 0.0 } else if t.align == TextAlign::Center { width / 2.0 } else if right { width } else { 0.0 }, one })
        }
    }
    /// The Arabic font on Arabic runs (the marks and spaces between its words with them).
    unsafe fn dress(&self, l: &IDWriteTextLayout, wide: &[u16], t: &Text) {
        let mut i = 0;
        while i < wide.len() {
            if !arabic(wide[i] as u32) { i += 1; continue; }
            let from = i;
            let mut end = i + 1;
            while i < wide.len() {
                let c = wide[i] as u32;
                if arabic(c) { end = i + 1; } else if !matches!(c, 0x20 | 0xA0 | 0x200C..=0x200F) { break; }
                i += 1;
            }
            i = end;
            let range = DWRITE_TEXT_RANGE { startPosition: from as u32, length: (end - from) as u32 };
            // Plex's letters are smaller than Inter's at the same size.
            unsafe { if alexandria() { let _ = l.SetFontFamilyName(w!("Alexandria"), range); } else { let _ = l.SetFontFamilyName(w!("IBM Plex Sans Arabic"), range); let _ = l.SetFontSize(t.size * 1.1, range); } }
        }
        if t.underline { unsafe { let _ = l.SetUnderline(true, DWRITE_TEXT_RANGE { startPosition: 0, length: wide.len() as u32 }); } }
    }
}

impl Laid {
    /// Where its characters stand (`text`: what it was laid out from).
    pub fn cells(&self, text: &str) -> crate::cells::Cells { crate::cells::Cells::of(&self.layout, text, self.line_h, self.start_x) }
}

/// Whether a shipped font's file is for the language spoken now: the rest is not opened.
fn spoken(file: &str) -> bool { if alexandria() { !file.starts_with("Inter") && !file.starts_with("IBMPlex") } else { !file.starts_with("Alexandria") } }
fn own_fonts(f: &IDWriteFactory) -> Option<IDWriteFontCollection> { collection(f).inspect_err(|e| rune_core::warn!("own fonts: {e}")).ok() }
/// The shipped fonts as a private collection: nothing is installed.
fn collection(f: &IDWriteFactory) -> Result<IDWriteFontCollection> {
    let f5: IDWriteFactory5 = f.cast()?;
    unsafe {
        let b = f5.CreateFontSetBuilder()?;
        let mut files: Vec<_> = std::fs::read_dir(rune_core::paths::asset("uifonts")).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("ttf")) && p.file_name().and_then(|n| n.to_str()).is_some_and(spoken)).collect();
        files.sort();
        for p in files {
            let file = f.CreateFontFileReference(windows::core::PCWSTR(rune_win::wide(&p).as_ptr()), None)?;
            if let Err(e) = b.AddFontFile(&file) { rune_core::warn!("font {}: {e}", p.display()); }
        }
        let set = b.CreateFontSet()?;
        f5.CreateFontCollectionFromFontSet(&set)?.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_the_language_s_fonts_are_opened() {
        assert!(spoken("Inter-Regular.ttf") && spoken("IBMPlexSansArabic-Bold.ttf") && spoken("GeistMono-Medium.ttf") && !spoken("Alexandria-Bold.ttf"), "the tests speak English");
    }
    #[test]
    fn directions() {
        assert!(!reads_rtl("37 MB", true));
        assert!(reads_rtl("حفظ 30 s", true));
        assert!(reads_rtl("GTA V: مقطع", true));
        assert!(!reads_rtl("GTA V: مقطع", false));
        assert!(reads_rtl("12 مقطع", false));
    }
    #[test]
    fn a_number_stays_before_its_unit() {
        assert_eq!(units("حتى 37.5 Mbps، 60fps"), "حتى \u{200E}37.5 Mbps، \u{200E}60fps");
        assert_eq!(units("611 MB على جهازك"), "\u{200E}611 MB على جهازك");
        for same in ["12 مقطع", "HDR10 مع HEVC", "أصغر بـ 25%", "\u{2066}30%\u{2069} من", "حتى \u{2066}37.5 Mbps\u{2069}", ""] { assert_eq!(units(same), same); }
    }
}
