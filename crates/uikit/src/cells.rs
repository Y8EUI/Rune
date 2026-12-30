//! Where each character of a laid out text stands: for the caret, the selection and the pointer of a text field. Read
//! once from the glyph runs, so both directions, ligatures and wrapped lines are as they are drawn.
use crate::geom::*;
use std::sync::Mutex;
use windows::Win32::Graphics::DirectWrite::*;
use windows::core::{BOOL, IUnknown, Result};
use windows_core::{Ref, implement};

/// One shown character: its UTF-16 place, its edges, its line.
#[derive(Clone, Copy, Debug)]
struct Cell { at: u32, len: u32, left: f32, right: f32, rtl: bool, line: u32 }
pub(crate) struct Cells { cells: Vec<Cell>, /** Each line's first and last (before its break) place. */ lines: Vec<(u32, u32)>, line_h: f32, empty_x: f32 }

/// A character that is shown on the one before it: marks, joiners, what turns an emoji's skin or shape.
pub(crate) fn joins(c: char) -> bool { matches!(c as u32, 0x300..=0x36F | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6ED | 0x200D | 0xFE00..=0xFE0F | 0x1F3FB..=0x1F3FF | 0x20E3) }

#[implement(IDWriteTextRenderer)]
struct Reader { out: Mutex<Vec<Cell>>, starts: Vec<bool>, line_h: f32 }
impl IDWritePixelSnapping_Impl for Reader_Impl {
    fn IsPixelSnappingDisabled(&self, _: *const core::ffi::c_void) -> Result<BOOL> { Ok(true.into()) }
    fn GetCurrentTransform(&self, _: *const core::ffi::c_void, m: *mut DWRITE_MATRIX) -> Result<()> { unsafe { *m = DWRITE_MATRIX { m11: 1.0, m22: 1.0, ..Default::default() }; } Ok(()) }
    fn GetPixelsPerDip(&self, _: *const core::ffi::c_void) -> Result<f32> { Ok(1.0) }
}
impl IDWriteTextRenderer_Impl for Reader_Impl {
    fn DrawGlyphRun(&self, _: *const core::ffi::c_void, x: f32, y: f32, _: DWRITE_MEASURING_MODE, run: *const DWRITE_GLYPH_RUN, about: *const DWRITE_GLYPH_RUN_DESCRIPTION, _: Ref<IUnknown>) -> Result<()> {
        if run.is_null() || about.is_null() { return Ok(()); }
        // SAFETY: DirectWrite's own structures, valid for the call; the counts are theirs.
        unsafe {
            let (run, about) = (&*run, &*about);
            let (glyphs, chars) = (run.glyphCount as usize, about.stringLength as usize);
            if glyphs == 0 || chars == 0 || run.glyphAdvances.is_null() || about.clusterMap.is_null() { return Ok(()); }
            let advances = std::slice::from_raw_parts(run.glyphAdvances, glyphs);
            let map = std::slice::from_raw_parts(about.clusterMap, chars);
            let rtl = run.bidiLevel & 1 == 1;
            let line = (y / self.line_h).floor().max(0.0) as u32;
            let mut pen = 0.0;
            let mut c = 0;
            let mut out = self.out.lock().unwrap();
            while c < chars {
                let end = (c + 1..chars).find(|&i| map[i] != map[c]).unwrap_or(chars);
                let last = if end < chars { map[end] as usize } else { glyphs };
                let wide: f32 = advances[(map[c] as usize).min(glyphs)..last.clamp(map[c] as usize, glyphs)].iter().sum();
                // A ligature's letters share its width.
                let first = about.textPosition as usize + c;
                let parts: Vec<usize> = (first..about.textPosition as usize + end).filter(|&i| i == first || self.starts.get(i).copied().unwrap_or(false)).collect();
                let each = wide / parts.len() as f32;
                for (n, &at) in parts.iter().enumerate() {
                    let stop = parts.get(n + 1).copied().unwrap_or(about.textPosition as usize + end);
                    let (a, b) = (pen + each * n as f32, pen + each * (n + 1) as f32);
                    let (left, right) = if rtl { (x - b, x - a) } else { (x + a, x + b) };
                    out.push(Cell { at: at as u32, len: (stop - at) as u32, left, right, rtl, line });
                }
                pen += wide;
                c = end;
            }
        }
        Ok(())
    }
    fn DrawUnderline(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_UNDERLINE, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn DrawStrikethrough(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: *const DWRITE_STRIKETHROUGH, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
    fn DrawInlineObject(&self, _: *const core::ffi::c_void, _: f32, _: f32, _: Ref<IDWriteInlineObject>, _: BOOL, _: BOOL, _: Ref<IUnknown>) -> Result<()> { Ok(()) }
}

impl Cells {
    /// `empty_x`: where a line with nothing on it starts.
    pub fn of(l: &IDWriteTextLayout, text: &str, line_h: f32, empty_x: f32) -> Cells {
        let mut starts = Vec::with_capacity(text.len());
        let mut before = ' ';
        for c in text.chars() { starts.push(!joins(c) && before != '\u{200D}'); if c.len_utf16() == 2 { starts.push(false); } before = c; }
        let total = starts.len() as u32;
        // Kept on the outside of the COM wrapper: read back through its own interface.
        let reader = windows_core::ComObject::new(Reader { out: Mutex::new(vec![]), starts, line_h });
        let r: IDWriteTextRenderer = reader.to_interface();
        let mut lines = vec![];
        unsafe {
            let _ = l.Draw(None, &r, 0.0, 0.0);
            let mut n = 0;
            let _ = l.GetLineMetrics(None, &mut n);
            let mut m = vec![DWRITE_LINE_METRICS::default(); n as usize];
            if l.GetLineMetrics(Some(&mut m), &mut n).is_ok() { let mut at = 0; for m in &m { lines.push((at, at + m.length.saturating_sub(m.newlineLength))); at += m.length; } }
        }
        if lines.is_empty() { lines.push((0, total)); }
        let mut cells = std::mem::take(&mut *reader.out.lock().unwrap());
        cells.sort_by_key(|c| (c.at, c.len));
        // A text that ends in a break has one more, empty line.
        if text.ends_with('\n') && lines.last().is_some_and(|l| l.0 < total) { lines.push((total, total)); }
        Cells { cells, lines, line_h, empty_x }
    }
    fn line_of(&self, at: u32) -> usize { self.lines.iter().rposition(|l| l.0 <= at).unwrap_or(0) }
    fn cell(&self, at: u32) -> Option<&Cell> { let i = self.cells.partition_point(|c| c.at <= at); self.cells[..i].last().filter(|c| at < c.at + c.len) }
    /// The caret before the character at a place (behind the last one, at the end of a line).
    pub fn caret(&self, at: u32) -> Rect {
        let line = self.line_of(at);
        let (from, to) = self.lines[line];
        let x = if at < to && let Some(c) = self.cell(at) { if c.rtl { c.right } else { c.left } }
            else if at > from && let Some(c) = self.cell(at.min(to).saturating_sub(1)) { if c.rtl { c.left } else { c.right } }
            else { self.empty_x };
        rect(x, line as f32 * self.line_h, 0.0, self.line_h)
    }
    /// The place nearest a point.
    pub fn hit(&self, p: Vec2) -> u32 {
        let line = ((p.y / self.line_h).floor().max(0.0) as usize).min(self.lines.len() - 1);
        let (from, to) = self.lines[line];
        let away = |c: &Cell| (c.left - p.x).max(p.x - c.right).max(0.0);
        let Some(c) = self.cells.iter().filter(|c| c.at >= from && c.at < to).min_by(|a, b| away(a).total_cmp(&away(b))) else { return from };
        if (p.x > (c.left + c.right) / 2.0) != c.rtl { c.at + c.len } else { c.at }
    }
    /// The boxes behind a range, one for each run of it.
    pub fn boxes(&self, from: u32, to: u32) -> Vec<Rect> {
        let mut out: Vec<Rect> = vec![];
        for c in self.cells.iter().filter(|c| c.at < to && c.at + c.len > from) {
            let b = rect(c.left, c.line as f32 * self.line_h, c.right - c.left, self.line_h);
            match out.last_mut() { Some(l) if l.y == b.y && ((l.right() - b.x).abs() < 0.1 || (b.right() - l.x).abs() < 0.1) => *l = l.union(b), _ => out.push(b) }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::{Fonts, Text};
    fn cells(s: &'static str, width: f32, rtl: bool) -> (Cells, f32) { let l = Fonts::new().unwrap().lay(&Text::new(s).wrap(), width, rtl); (l.cells(s), l.size.x) }
    #[test]
    fn both_directions_in_one_line() {
        let (c, w) = cells("حفظ GTA", f32::INFINITY, true);
        assert_eq!(c.cells.len(), 7);
        // The Arabic word is on the right and goes left, the Latin one after it on the left and goes right.
        assert!((c.caret(0).x - w).abs() < 1.5, "{} {w}", c.caret(0).x);
        assert!(c.caret(2).x < c.caret(1).x);
        assert!(c.caret(5).x > c.caret(4).x);
        assert!(c.caret(4).x < 1.5);
        assert_eq!(c.hit(vec2(w - 1.0, 5.0)), 0);
        assert_eq!(c.boxes(0, 7).len(), 2);
    }
    #[test]
    fn a_ligature_has_two_places() {
        let (c, _) = cells("لا", f32::INFINITY, true);
        assert_eq!(c.cells.len(), 2);
        assert!(c.caret(1).x < c.caret(0).x && c.caret(1).x > c.caret(2).x);
    }
    #[test]
    fn lines() {
        let (c, _) = cells("one\n\ntwo\n", 300.0, false);
        assert_eq!(c.lines.len(), 4);
        assert_eq!(c.caret(4).y, c.line_h);
        assert_eq!(c.caret(9).y, 3.0 * c.line_h);
        assert_eq!(c.hit(vec2(500.0, c.line_h * 2.5)), 8);
    }
}
