use crate::cells::{Cells, joins};
use crate::geom::*;
use crate::input::{Mods, vk};
use crate::layout::*;
use crate::text::{LaidRef, Text};
use crate::ui::{Response, Ui};
use rune_core::text::t;

/// A place to type: one line, or several that grow. Selection, clipboard, undo, the input methods of Windows, and both
/// directions in one line. `Response::changed` while typing, `entered` on Enter.
pub struct TextField<'a> {
    v: &'a mut String, hint: &'a str, icon: Option<&'a str>, w: Option<f32>, h: f32, rows: Option<(u32, u32)>, secret: bool, ltr: bool, most: usize, number: bool, on: bool, clear: bool, bare: bool, size: f32, name: &'a str, ready: bool,
}
#[derive(Default)]
struct Edit { caret: usize, anchor: usize, undo: Vec<(String, usize)>, redo: Vec<(String, usize)>, typing: bool, off: Vec2, blink: f64, clicks: (f64, u32), want_x: Option<f32>, tall: f32, ask: Option<(usize, usize)> }
/// Puts the selection of a field before it is shown.
pub(crate) fn select(ui: &mut Ui, id: Id, from: usize, to: usize) { ui.state::<Edit>(id).ask = Some((from, to)); }

/// The place one shown character on.
fn next(s: &str, at: usize) -> usize {
    let mut it = s[at..].char_indices();
    let Some((_, first)) = it.next() else { return at };
    let mut before = first;
    for (i, c) in it { if !joins(c) && before != '\u{200D}' { return at + i; } before = c; }
    s.len()
}
fn prev(s: &str, at: usize) -> usize {
    let mut i = at;
    while let Some((j, c)) = s[..i].char_indices().next_back() { i = j; if !joins(c) && !s[..j].ends_with('\u{200D}') { break; } }
    i
}
fn kind(c: char) -> u8 { if c.is_whitespace() { 0 } else if c.is_alphanumeric() || c == '_' || joins(c) { 1 } else { 2 } }
fn word_next(s: &str, at: usize) -> usize {
    let mut it = s[at..].char_indices().peekable();
    let Some(k) = it.peek().map(|c| kind(c.1)) else { return at };
    while it.next_if(|c| kind(c.1) == k).is_some() {}
    while it.next_if(|c| kind(c.1) == 0 && c.1 != '\n').is_some() {}
    it.peek().map_or(s.len(), |c| at + c.0)
}
fn word_prev(s: &str, at: usize) -> usize {
    let mut i = s[..at].trim_end_matches(|c: char| kind(c) == 0 && c != '\n').len();
    let Some(k) = s[..i].chars().next_back().map(kind) else { return 0 };
    while let Some(c) = s[..i].chars().next_back() { if kind(c) != k { break; } i -= c.len_utf8(); }
    i
}
fn to16(s: &str, at: usize) -> u32 { s[..at.min(s.len())].encode_utf16().count() as u32 }
fn from16(s: &str, at: u32) -> usize { let mut n = 0; for (i, c) in s.char_indices() { if n >= at { return i; } n += c.len_utf16() as u32; } s.len() }

impl<'a> TextField<'a> {
    pub fn new(v: &'a mut String) -> TextField<'a> {
        TextField { v, hint: "", icon: None, w: None, h: 36.0, rows: None, secret: false, ltr: false, most: 0, number: false, on: true, clear: false, bare: false, size: 13.0, name: "", ready: false }
    }
    /// Quiet words while it is empty.
    pub fn hint(mut self, s: &'a str) -> Self { self.hint = s; self }
    pub fn icon(mut self, name: &'a str) -> Self { self.icon = Some(name); self }
    /// Has the keyboard as soon as it shows, with its words selected (a list's search, a name to change).
    pub fn ready(mut self) -> Self { self.ready = true; self }
    /// A magnifier, and a cross that empties it.
    pub fn search(mut self) -> Self { self.icon = Some("magnifying-glass"); self.clear = true; self }
    pub fn width(mut self, px: f32) -> Self { self.w = Some(px); self }
    pub(crate) fn height(mut self, px: f32) -> Self { self.h = px; self }
    /// Several lines: `least` rows high, growing to `most`, then it scrolls.
    pub fn rows(mut self, least: u32, most: u32) -> Self { self.rows = Some((least.max(1), most.max(least).max(1))); self }
    /// Dots instead of the letters; not copied.
    pub fn secret(mut self) -> Self { self.secret = true; self }
    /// Always left to right: a path, an address.
    pub fn ltr(mut self) -> Self { self.ltr = true; self }
    /// So many characters at most.
    pub fn max(mut self, n: usize) -> Self { self.most = n; self }
    pub fn enabled(mut self, on: bool) -> Self { self.on = on; self }
    /// Only the words: no box of its own.
    pub fn bare(mut self) -> Self { self.bare = true; self }
    pub fn size(mut self, px: f32) -> Self { self.size = px; self }
    pub fn name(mut self, s: &'a str) -> Self { self.name = s; self }
    pub(crate) fn number(mut self) -> Self { self.number = true; self }

    #[track_caller]
    pub fn show(self, ui: &mut Ui) -> Response { let id = ui.id(); self.show_id(ui, id) }
    pub(crate) fn show_id(self, ui: &mut Ui, id: Id) -> Response { let on = self.on; ui.enabled(on, |ui| self.draw(ui, id)) }

    fn clean(&self, s: &str) -> String {
        s.chars().filter(|&c| if c == '\n' { self.rows.is_some() } else { !c.is_control() || c == '\t' && self.rows.is_some() }).collect()
    }
    fn draw(mut self, ui: &mut Ui, id: Id) -> Response {
        let sense = Sense::CLICK | Sense::DRAG | Sense::FOCUS | Sense::TEXT;
        if self.ready && !ui.was_there(id) { ui.focus(id); select(ui, id, 0, self.v.len()); }
        let mut r = ui.respond(id, sense);
        let mut e: Edit = ui.take(id);
        let before = self.v.clone();
        if let Some((a, b)) = e.ask.take() { e.anchor = a; e.caret = b; }
        let fix = |s: &str, i: usize| { let mut i = i.min(s.len()); while !s.is_char_boundary(i) { i -= 1; } i };
        (e.caret, e.anchor) = (fix(self.v, e.caret), fix(self.v, e.anchor));

        let (pad_s, pad_e) = if self.bare { (0.0, 0.0) } else if self.number { (9.0, 9.0) } else { (if self.icon.is_some() { 36.0 } else { 13.0 }, if self.clear { 34.0 } else { 13.0 }) };
        let pad_y = if self.bare { 0.0 } else { 8.0 };
        let multi = self.rows.is_some();
        let rtl = ui.rtl;
        let menu = ui.has_menu(id);
        if r.focused || menu { self.keys(ui, &mut e, &mut r, multi); }

        // What is shown: the words, with what an input method is composing put in at the caret.
        let ime = if r.focused { ui.ime.clone() } else { None };
        let shown = |s: &str, e: &Edit| -> (String, usize, usize) {
            let base = if self.secret { s.chars().map(|_| '•').collect() } else { s.to_string() };
            let at = |i: usize| if self.secret { s[..i].chars().count() * '•'.len_utf8() } else { i };
            match &ime { Some((c, _)) => { let i = at(e.caret); (format!("{}{}{}", &base[..i], c, &base[i..]), i, i) } None => (base, at(e.anchor), at(e.caret)) }
        };
        let inner_w = (r.rect.w - pad_s - pad_e).max(1.0);
        let style = |s: String| { let mut t = Text::new(s).size(self.size).raw(); if multi { t = t.wrap(); } if self.ltr || self.number { t = t.ltr(); } t };
        let lay_out = |ui: &mut Ui, s: String| -> LaidRef { ui.fonts.lay(&style(s), if multi { inner_w } else { f32::INFINITY }, rtl) };
        let (s, _, _) = shown(self.v, &e);
        let mut l = lay_out(ui, s.clone());
        // Where each letter stands: only for a field that is being used.
        let used = r.focused || r.pressed || r.dragged || r.right_clicked || menu;
        let mut cells: Option<Cells> = used.then(|| l.cells(&s));
        let lh = l.line_h;
        let view_h = r.rect.h - 2.0 * pad_y;
        // The words' corner inside the box.
        let origin = |l: &LaidRef, off: Vec2| {
            if multi { return vec2(if rtl { pad_e } else { pad_s }, pad_y - off.y); }
            let y = (r.rect.h - lh) / 2.0;
            if self.number { return vec2((r.rect.w - l.size.x) / 2.0, y); }
            vec2(if rtl { r.rect.w - pad_s - l.size.x + off.x } else { pad_s - off.x }, y)
        };
        let hit = |l: &LaidRef, cells: &Option<Cells>, v: &str, off: Vec2, p: Vec2| {
            let at = cells.as_ref().map_or(0, |c| c.hit(p - origin(l, off)));
            if self.secret { v.char_indices().nth(at as usize).map_or(v.len(), |c| c.0) } else { from16(v, at) }
        };
        if ime.is_none() && (r.pressed || r.dragged) && r.rect.w > 0.0 {
            let at = hit(&l, &cells, self.v, e.off, r.local());
            if r.pressed {
                let near = ui.now - e.clicks.0 < 0.45;
                e.clicks = (ui.now, if near { e.clicks.1 + 1 } else { 1 });
                match e.clicks.1 {
                    1 => { e.caret = at; if !ui.mods().shift { e.anchor = at; } }
                    2 => { let end = word_next(self.v, at); let w = self.v[..end].trim_end().len().max(at); e.anchor = word_prev(self.v, w); e.caret = w; }
                    _ => { e.anchor = 0; e.caret = self.v.len(); }
                }
            } else if e.clicks.1 <= 1 { e.caret = at; }
            e.blink = ui.now;
            e.want_x = None;
            e.typing = false;
        }
        if r.right_clicked && e.caret == e.anchor { let at = hit(&l, &cells, self.v, e.off, r.local()); e.caret = at; e.anchor = at; ui.focus(id); }

        // Up and down go by lines, keeping the column.
        if multi && r.focused && ime.is_none() {
            for (key, by) in [(vk::UP, -1.0), (vk::DOWN, 1.0), (vk::PRIOR, -8.0), (vk::NEXT, 8.0)] {
                for m in [Mods::NONE, Mods::SHIFT] {
                    if !ui.take_key(key, m) { continue; }
                    let Some(cells) = &cells else { continue };
                    let c = cells.caret(to16(self.v, e.caret));
                    let x = *e.want_x.get_or_insert(c.x);
                    let y = c.y + lh * (by + 0.5);
                    e.caret = if y < 0.0 { 0 } else if y > l.size.y { self.v.len() } else { from16(self.v, cells.hit(vec2(x, y))) };
                    if !m.shift { e.anchor = e.caret; }
                    e.blink = ui.now;
                }
            }
        }

        if *self.v != before { r.changed = true; }
        let (s, a, c) = shown(self.v, &e);
        let caret16 = to16(&s, c) + ime.as_ref().map_or(0, |i| i.1 as u32);
        let sel = (to16(&s, a.min(c)), to16(&s, a.max(c)));
        let new = lay_out(ui, s.clone());
        if used && !std::rc::Rc::ptr_eq(&new, &l) { cells = Some(new.cells(&s)); }
        l = new;
        let caret = cells.as_ref().map_or(Rect::ZERO, |c| c.caret(caret16));

        // Keeps the caret in sight.
        if r.rect.w > 0.0 {
            if multi {
                let most = (l.size.y - view_h).max(0.0);
                if r.focused && (r.changed || e.blink == ui.now) { if caret.y < e.off.y { e.off.y = caret.y; } if caret.bottom() > e.off.y + view_h { e.off.y = caret.bottom() - view_h; } }
                e.off.y = (e.off.y - r.wheel.y * lh * 3.0).clamp(0.0, most);
            } else if !self.number {
                let most = (l.size.x - inner_w + 2.0).max(0.0);
                let x = if rtl { l.size.x - caret.x } else { caret.x };
                if r.focused { if x < e.off.x { e.off.x = x; } if x > e.off.x + inner_w - 2.0 { e.off.x = x - inner_w + 2.0; } } else { e.off.x = 0.0; }
                e.off.x = e.off.x.clamp(0.0, most);
            }
        }
        let o = origin(&l, e.off);
        if r.focused { ui.caret = Some(caret.offset(r.rect.pos() + o)); }

        let h = match self.rows {
            Some((least, most)) => {
                let tall = (l.size.y / lh).round().clamp(least as f32, most as f32) * lh + 2.0 * pad_y;
                if (tall - e.tall).abs() > 0.5 { e.tall = tall; if r.rect.w <= 0.0 { ui.unsettled(); } }
                tall
            }
            None => self.h,
        };
        let (hv, fo) = (ui.fade(id.with("h"), r.hovered), ui.fade(id.with("f"), r.focused));
        let th = &ui.theme;
        let (bg, line) = (th.field.mix(th.field_hover, hv), th.stroke_strong.mix(th.control_stroke, hv).mix(th.accent, fo));
        let (ink, quiet, chosen, bar) = (th.text, th.text2, th.accent.fade(0.34), th.accent_text);
        let lit = r.focused && ui.win.active && ((ui.now - e.blink) % 1.06) < 0.53;
        if r.focused { let left = 0.53 - (ui.now - e.blink) % 0.53; ui.repaint_after((left * 1000.0) as u32 + 5); }
        let empty = self.v.is_empty() && ime.is_none();
        let under = ime.as_ref().map(|i| (to16(&s, c), i.0.encode_utf16().count() as u32));
        let mut b = lay().h(h).radius(if self.bare { 4.0 } else if self.number { 10.0 } else if multi { 14.0 } else { h / 2.0 });
        b = match self.w { Some(w) => b.w(w), None => b.wide().min_w(60.0) };
        if !self.bare { b = b.bg(bg).stroke(line, 1.0 + 0.5 * fo); }
        let sense = if multi && l.size.y > view_h + 1.0 { sense | Sense::WHEEL } else { sense };
        let focus = r.focused;
        ui.canvas_id(id, b, sense, |p, _| {
            let size = p.size();
            let win = if multi { rect(0.0, pad_y - 2.0, size.x, size.y - 2.0 * pad_y + 4.0) } else { let q = p.flip(rect(pad_s - 2.0, 0.0, size.x - pad_s - pad_e + 4.0, size.y)); rect(q.x, q.y, q.w, q.h) };
            if let Some(i) = self.icon { let q = p.flip(rect(12.0, (size.y - 17.0) / 2.0, 17.0, 17.0)); p.icon(i, q, quiet); }
            p.clip(win, 0.0, |p| {
                if let Some(cells) = &cells && focus && sel.0 != sel.1 { for b in cells.boxes(sel.0, sel.1) { p.fill(b.offset(o), 3.0, chosen); } }
                if empty && !self.hint.is_empty() {
                    let q = p.flip(rect(pad_s, if multi { pad_y } else { 0.0 }, size.x - pad_s - pad_e, if multi { lh } else { size.y }));
                    p.text(q, Text::new(self.hint).size(self.size).color(quiet.fade(0.85)));
                }
                if !empty { p.laid(l.clone(), o, ink); }
                if let Some(cells) = &cells && let Some((from, n)) = under { for b in cells.boxes(from, from + n) { let b = b.offset(o); p.fill(rect(b.x, b.bottom() - 2.5, b.w, 1.5), 0.0, bar); } }
                if lit { let c = caret.offset(o); p.fill(rect(c.x - 0.75, c.y + 1.5, 1.5, lh - 3.0), 0.75, bar); }
            });
        });
        if let Some(n) = ui.tree.nodes.last_mut() { (n.cursor, n.role, n.name) = (Some(Cursor::Text), Role::Field, Some(if self.name.is_empty() { self.hint } else { self.name }.into())); }
        if self.clear && !self.v.is_empty() {
            // Laid over the field's end; the field itself is one drawn box.
            let x = id.with("clear");
            let n = ui.tree.nodes.len() - 1;
            let was = std::mem::replace(&mut ui.cur, n as u32);
            let cr = ui.respond(x, Sense::CLICK);
            if cr.clicked { self.v.clear(); r.changed = true; (e.caret, e.anchor) = (0, 0); ui.focus(id); }
            let ink = ui.theme.text2.mix(ui.theme.text, cr.hovered as u8 as f32);
            ui.canvas_id(x, lay().size(30.0, 30.0).float(Align::End, Align::Center).shift(-3.0, 0.0), Sense::CLICK, |p, _| { let c = p.rect().center(); p.icon("x", Rect::around(c, 13.0, 13.0), ink); });
            ui.cur = was;
        }
        self.menu(ui, &mut e, &mut r);
        ui.keep(id, e);
        r
    }

    fn put(&mut self, e: &mut Edit, s: &str, typed: bool) {
        let s = self.clean(s);
        let (a, b) = (e.anchor.min(e.caret), e.anchor.max(e.caret));
        if s.is_empty() && a == b { return; }
        // Letters typed one after another are one step back.
        if !(typed && e.typing && a == b) { e.undo.push((self.v.clone(), e.caret)); if e.undo.len() > 100 { e.undo.remove(0); } }
        e.redo.clear();
        let mut s = s;
        if self.most > 0 {
            let room = self.most.saturating_sub(self.v.chars().count() - self.v[a..b].chars().count());
            if s.chars().count() > room { s = s.chars().take(room).collect(); }
        }
        self.v.replace_range(a..b, &s);
        e.caret = a + s.len();
        e.anchor = e.caret;
        e.typing = typed && !s.ends_with(' ');
    }
    fn keys(&mut self, ui: &mut Ui, e: &mut Edit, r: &mut Response, multi: bool) {
        let mut acted = false;
        let composing = ui.ime.is_some();
        let typed = std::mem::take(&mut ui.acts.text);
        let reads_rtl = !self.ltr && !self.number && crate::text::reads_rtl(self.v, ui.rtl);
        let mut i = 0;
        // Keys come before the letters typed after them (the window answers in between when it matters).
        while !composing && i < ui.acts.keys.len() {
            let k = ui.acts.keys[i];
            let (c, s) = (k.mods.ctrl && !k.mods.alt, k.mods.shift);
            let mut to = None;
            let ahead = if k.vk == vk::RIGHT { !reads_rtl } else { reads_rtl };
            let mut took = true;
            match k.vk {
                _ if k.mods.alt => took = false,
                vk::LEFT | vk::RIGHT => {
                    let (a, b) = (e.anchor.min(e.caret), e.anchor.max(e.caret));
                    to = Some(match (c, ahead) { (true, true) => word_next(self.v, e.caret), (true, false) => word_prev(self.v, e.caret), _ if a != b && !s => if ahead { b } else { a }, (_, true) => next(self.v, e.caret), _ => prev(self.v, e.caret) });
                }
                vk::HOME => to = Some(if multi && !c { self.v[..e.caret].rfind('\n').map_or(0, |i| i + 1) } else { 0 }),
                vk::END => to = Some(if multi && !c { self.v[e.caret..].find('\n').map_or(self.v.len(), |i| e.caret + i) } else { self.v.len() }),
                vk::BACK | vk::DELETE => {
                    if e.anchor == e.caret {
                        e.anchor = match (k.vk == vk::BACK, c) {
                            (true, true) => word_prev(self.v, e.caret), (false, true) => word_next(self.v, e.caret), (false, false) => next(self.v, e.caret),
                            // One mark at a time from an Arabic letter, a whole emoji at once.
                            (true, false) => { let p = prev(self.v, e.caret); match self.v[..e.caret].chars().next_back() { Some(m) if joins(m) && (m as u32) < 0x700 => e.caret - m.len_utf8(), _ => p } }
                        };
                    }
                    self.put(e, "", false);
                }
                vk::RETURN if multi && !c => self.put(e, "\n", false),
                vk::RETURN => r.entered = true,
                // In a menu or a dialog Esc is theirs too: it closes them.
                vk::ESCAPE => { ui.focus = None; r.focused = false; took = ui.on_page(); }
                0x41 if c => { e.anchor = 0; e.caret = self.v.len(); }
                0x43 | 0x58 if c => { self.copy(e); if k.vk == 0x58 && !self.secret { self.put(e, "", false); } }
                0x56 if c => if let Some(p) = crate::window::paste_text() { self.put(e, &if multi { p } else { p.replace('\n', " ") }, false) },
                0x5A if c && !s => { if let Some((t, at)) = e.undo.pop() { e.redo.push((std::mem::replace(self.v, t), e.caret)); e.caret = at.min(self.v.len()); e.anchor = e.caret; e.typing = false; } }
                0x59 | 0x5A if c => { if let Some((t, at)) = e.redo.pop() { e.undo.push((std::mem::replace(self.v, t), e.caret)); e.caret = at.min(self.v.len()); e.anchor = e.caret; e.typing = false; } }
                // Plain keys are letters on their way: the page must not take them for its own. Function keys go by.
                _ => took = !c && k.vk >= 0x20 && !(0x70..=0x87).contains(&k.vk) && !matches!(k.vk, vk::UP | vk::DOWN | vk::PRIOR | vk::NEXT | vk::APPS),
            }
            if let Some(to) = to { e.caret = to; if !s { e.anchor = to; } e.typing = false; }
            if took { ui.acts.keys.remove(i); acted = true; if !matches!(k.vk, vk::UP | vk::DOWN) { e.want_x = None; } } else { i += 1; }
        }
        if !typed.is_empty() { self.put(e, &typed, true); acted = true; }
        if acted { e.blink = ui.now; }
    }
    fn copy(&self, e: &Edit) { let (a, b) = (e.anchor.min(e.caret), e.anchor.max(e.caret)); if a != b && !self.secret { crate::window::copy_text(&self.v[a..b]); } }
    fn menu(&mut self, ui: &mut Ui, e: &mut Edit, r: &mut Response) {
        let (some, secret, empty) = (e.anchor != e.caret, self.secret, self.v.is_empty());
        let mut did = 0;
        ui.context_menu(r, |m| {
            if m.item_keys("scissors", &t("uikit.cut"), "Ctrl+X", some && !secret) { did = 1; }
            if m.item_keys("copy", &t("viewer.copy"), "Ctrl+C", some && !secret) { did = 2; }
            if m.item_keys("file-text", &t("uikit.paste"), "Ctrl+V", true) { did = 3; }
            m.line();
            if m.item_keys("cursor", &t("clips.selectAll"), "Ctrl+A", !empty) { did = 4; }
        });
        if did == 0 { return; }
        let id = r.id;
        ui.focus(id);
        let before = self.v.clone();
        match did { 1 => { self.copy(e); self.put(e, "", false); } 2 => self.copy(e), 3 => if let Some(p) = crate::window::paste_text() { self.put(e, &if self.rows.is_some() { p } else { p.replace('\n', " ") }, false) }, _ => { e.anchor = 0; e.caret = self.v.len(); } }
        r.changed |= *self.v != before;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn moves_by_shown_characters() {
        let s = "aé👍🏽ب\u{64E}ت";
        let mut at = 0;
        let mut stops = vec![];
        while at < s.len() { at = next(s, at); stops.push(at); }
        assert_eq!(stops, [1, 3, 11, 15, 17]);
        let mut back = vec![];
        while at > 0 { at = prev(s, at); back.push(at); }
        assert_eq!(back, [15, 11, 3, 1, 0]);
    }
    #[test]
    fn moves_by_words() {
        let s = "حفظ المقطع, now  ok";
        let a = word_next(s, 0);
        assert_eq!(&s[a..], "المقطع, now  ok");
        assert_eq!(word_prev(s, s.len()), s.len() - 2);
        assert_eq!(word_prev(s, s.len() - 2), s.len() - 7);
        assert_eq!(from16("a👍b", to16("a👍b", 5)), 5);
    }
}
