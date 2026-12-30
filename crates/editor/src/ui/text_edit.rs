//! Typing in a text where it stands on the picture: the picture shows it as it will be saved, in its own font and style, and the
//! words are typed in a small field right under it, with the caret, the selection and Windows's input methods.
use super::state::{EditorState, Mode, Page, Tile, View};
use super::inspector;
use crate::render::Letters;
use rune_core::captions::MAX_WIDTH;
use rune_core::edit::*;
use rune_core::text::{language, t};
use rune_uikit::{Align, Lay, Response, Sense, TextField, Ui, lay, vec2};

#[derive(Default)]
pub struct State {
    letters: Option<Letters>, tried: bool,
    /// The text the field was given the keyboard for, and whether it still had it.
    open: Option<Id>, had: bool,
}

/// Fits a changed text's box to its letters: about the same middle, standing on the same line.
pub fn refit(st: &mut EditorState, new: &mut Text, old: &Text) {
    if new.size == old.size && new.font == old.font && new.text == old.text { return; }
    // A caption's own times belong to its words.
    if new.text != old.text && new.words.as_ref().is_some_and(|w| w.len() != new.word_ranges().len()) { new.words = None; }
    let Some((w, h)) = measure(st, new) else { return };
    let b = old.rect;
    new.rect = Rect::new(lim(b.middle().x - w / 2., 0., 1. - w), lim(b.bottom() - h, 0., 1. - h), w, h);
}
/// The box a text wants, as shares of the frame.
pub fn measure(st: &mut EditorState, text: &Text) -> Option<(f64, f64)> {
    let me = &mut st.text_edit;
    if !me.tried { me.tried = true; me.letters = Letters::new().inspect_err(|e| rune_core::warn!("the editor's letters: {e}")).ok(); }
    let aspect = st.history.now().aspect();
    me.letters.as_ref()?.text_box(text, (aspect * 1000., 1000.), MAX_WIDTH).ok()
}

/// The step typing makes (`inspector::restyle` puts "text:" before its tags).
const WORDS: &str = "text:words";
/// A new text at the playhead in the last used look (or in this style), typed in place at once.
pub fn add(st: &mut EditorState, style: Option<TextStyle>) { let at = st.playhead; add_at(st, style, at, None); }
pub fn add_at(st: &mut EditorState, style: Option<TextStyle>, at: f64, on: Option<Point>) {
    st.pause();
    let b = st.memory.brush.clone();
    if let Some(s) = style { st.memory.brush.text_style = s; }
    let font = if b.text_font.is_empty() { default_font(language()).to_string() } else { b.text_font };
    let mut text = Text { color: b.text_color, size: b.text_size, style: style.unwrap_or(b.text_style), font, ..Text::default() };
    let (w, h) = measure(st, &text).unwrap_or((0.3, 0.12));
    let m = on.unwrap_or(Point { x: 0.5, y: 0.42 });
    text.rect = Rect::new(lim(m.x - w / 2., 0., 1. - w), lim(m.y - h / 2., 0., 1. - h), w, h);
    let (a, z) = st.p().new_item_time(at, NEW_ITEM_SECONDS);
    let item = Item::new(a, z, What::Text(text));
    let id = item.id;
    // Chosen before it is there: the text and the words typed into it are one step to undo.
    st.choose_items(vec![id]);
    st.amend(WORDS, |p| p.with(item));
    if st.memory.mode == Mode::Simple { st.tile = Some(Tile::Text); }
    start(st, id);
}
/// Types in this text.
pub fn start(st: &mut EditorState, id: Id) {
    if st.p().item(id).is_none_or(|i| i.text().is_none() || st.p().is_locked(i)) { return; }
    st.pause();
    if st.chosen.items != [id] { st.choose(id, false); }
    st.typing = Some(id);
    st.text_edit.open = None;
}
/// The typing is over; a text left empty goes.
pub fn stop(st: &mut EditorState) {
    let Some(id) = st.typing.take() else { return };
    st.text_edit.open = None;
    st.settle();
    if st.p().item(id).is_some_and(|i| i.text().is_some_and(|x| x.text.trim().is_empty())) { st.edit(|p| p.without(&[id])); st.clear_choice(); }
}

const FIELD: f32 = 280.0;
pub fn overlay(ui: &mut Ui, st: &mut EditorState, view: &View) {
    let Some(id) = st.typing else { return };
    let p = st.p();
    let Some(item) = p.item(id).cloned() else { st.typing = None; return };
    let Some(text) = item.text().cloned() else { st.typing = None; return };
    if st.chosen.items != [id] || st.playing || st.page() != Page::Text { return stop(st); }
    let Some(corners) = view.corners(&item) else { return };
    let (accent, bg, line) = (ui.theme.on_video_accent, ui.theme.flyout, ui.theme.flyout_stroke);
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for c in corners { left = left.min(c.x); right = right.max(c.x); top = top.min(c.y); bottom = bottom.max(c.y); }

    // Under the text; over it where there is no room, and always whole in the viewer.
    let rows = text.text.matches('\n').count().min(3) as f32;
    let (w, h) = (FIELD.min(view.area.x - 16.0), 58.0 + 20.0 * rows);
    let x = ((left + right - w) / 2.0).clamp(8.0, (view.area.x - w - 8.0).max(8.0));
    let y = if bottom + 14.0 + h < view.area.y - 6.0 { bottom + 14.0 } else if top - 14.0 - h > 6.0 { top - 14.0 - h } else { (view.area.y - h - 8.0).max(6.0) };

    let mut s = text.text.clone();
    let mut field = Response::default();
    let mut done = false;
    ui.ltr(|ui| ui.stack(lay().over(), |ui| {
        ui.under(|p| if let Some(g) = p.polygon(&corners, true) { p.path_stroke(&g, vec2(0.0, 0.0), 1.0, 1.5, accent); });
        let place: Lay = lay().w(w).float(Align::Start, Align::Start).shift(x, y);
        ui.sensed_row(place.pad(8.0).gap(8.0).radius(20.0).bg(bg).stroke(line, 1.0).shadow(18.0), Sense::BLOCK, |ui, _| {
            ui.direction(rune_core::text::rtl(), |ui| {
                ui.row(lay().grow(), |ui| field = TextField::new(&mut s).rows(1, 4).hint(&t("editor.text.hint")).show(ui));
                let r = ui.icon_toggle("check", &t("editor.done"), 34.0, true);
                done = r.clicked;
            });
        });
    }));
    if st.text_edit.open != Some(id) {
        // The first frame gives it the keyboard; a new text's words are chosen whole, so that typing replaces them.
        (st.text_edit.open, st.text_edit.had) = (Some(id), false);
        ui.focus(field.id);
        return ui.repaint();
    }
    if field.changed { inspector::restyle(st, "words", |x| x.text = s.clone()); }
    // Esc, or a press on something else: the typing is over (an empty text waits for its words while it stays chosen).
    let left = st.text_edit.had && !field.focused && !s.trim().is_empty();
    st.text_edit.had = field.focused;
    if done || field.entered || left { stop(st); }
}
