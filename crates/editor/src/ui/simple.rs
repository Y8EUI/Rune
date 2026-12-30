//! Simple: one row of tiles under the picture, the open tile's sheet beside it.
use super::state::{EditorState, Page, Pick, Place, Tile, Tool};
use super::{inspector, text_edit};
use rune_core::edit::ShapeKind;
use rune_core::text::t;
use rune_uikit::{Color, Response, Role, Sense, Text, Ui, lay};

/// A screenshot has no time: its own tiles.
pub fn tiles(picture: bool) -> &'static [Tile] {
    use Tile::*;
    if picture { &[Crop, Text, Draw, Shapes, Blur, Colours] } else { &[Trim, Speed, Text, Captions, Zoom, Frame, Colours, Blur, Sound, Transitions] }
}
fn look(t: Tile) -> (&'static str, &'static str) {
    match t {
        Tile::Trim => ("scissors", "editor.tile.trim"), Tile::Speed => ("gauge", "editor.tile.speed"), Tile::Text => ("text-t", "editor.tile.text"), Tile::Captions => ("closed-captioning", "editor.tile.captions"),
        Tile::Zoom => ("magnifying-glass-plus", "editor.tile.zoom"), Tile::Frame => ("device-mobile", "editor.tile.frame"), Tile::Colours => ("palette", "editor.tile.colors"), Tile::Blur => ("drop-half", "editor.tile.blur"),
        Tile::Sound => ("speaker-high", "editor.tile.sound"), Tile::Transitions => ("intersect-three", "editor.tile.transitions"), Tile::Crop => ("crop", "editor.tile.crop"), Tile::Draw => ("pen-nib", "editor.tile.draw"),
        Tile::Shapes => ("shapes", "editor.tile.shapes"), Tile::Item => ("stack", "editor.page.mixed"),
    }
}
fn tool(t: Tile) -> Tool {
    match t { Tile::Zoom => Tool::Zoom, Tile::Blur => Tool::Blur, Tile::Transitions => Tool::Transitions, Tile::Crop => Tool::Crop, Tile::Draw => Tool::Draw, Tile::Shapes => Tool::Shape(ShapeKind::Arrow), _ => Tool::Select }
}

/// One press on a tile: cutting and adding a text happen at once, the others open their sheet.
pub fn press(st: &mut EditorState, tile: Tile) {
    if tile == Tile::Trim { return st.split(); }
    if st.tile == Some(tile) && !(tile == Tile::Text && st.page() != Page::Text) { return close(st); }
    let to = tool(tile);
    if tile == Tile::Text { if st.page() != Page::Text { st.use_tool(Tool::Select); text_edit::add(st, None); } }
    else if st.tool != to { if to == Tool::Select { st.tool = to; } else { st.use_tool(to); } }
    // A sheet for the clip's parts: other things chosen are let go of.
    if matches!(tile, Tile::Speed | Tile::Colours | Tile::Sound | Tile::Frame | Tile::Zoom) && !st.chosen.items.is_empty() { st.chosen = Default::default(); }
    st.tile = Some(tile);
    st.settle();
}
pub fn close(st: &mut EditorState) {
    st.tile = None;
    if st.tool != Tool::Select { st.tool = Tool::Select; st.settle(); }
}

/// The tiles, then for a clip more media, and Delete. Their words stand under them wherever there is room for them.
pub fn row(ui: &mut Ui, st: &mut EditorState) {
    let (picture, size) = (st.is_picture(), ui.size());
    let all = tiles(picture);
    let (add, trash) = (t("editor.lib.media"), t("editor.delete"));
    let count = all.len() + if picture { 1 } else { 2 };
    let w = ((size.x - 28.) / count as f32 - 4.).clamp(52., 88.);
    // The longest single word says how small they are all written.
    let names: Vec<String> = all.iter().map(|x| t(look(*x).1)).collect();
    let long = names.iter().chain([&add, &trash]).flat_map(|n| n.split(' ')).map(|n| ui.measure(Text::new(n).size(12.).medium()).x).fold(1., f32::max);
    let font = (12. * (w - 4.) / long).min(12.);
    let words = (size.y >= 600. && font >= 9.5).then_some(font);
    let w = if words.is_some() { w } else { w.min(60.) };
    let mut hit = None;
    ui.row(lay().h(if words.is_some() { 78. } else { 58. }).wide().center().gap(4.), |ui| {
        for (&x, name) in all.iter().zip(&names) {
            if ui.key(x, |ui| tile(ui, look(x).0, name, name, st.tile == Some(x), true, false, w, words)).clicked { hit = Some(x); }
        }
        if !picture && tile(ui, "plus", &t("editor.addMedia"), &add, st.busy_adding(), true, true, w, words).clicked { st.pick(Pick::Any, Place::End); }
        if tile(ui, "trash", &trash, &trash, false, st.can_delete(), false, w, words).clicked { st.delete(true); }
    });
    if let Some(x) = hit { press(st, x); }
}
/// `words`: its short name under it, that big; else its name is its tip.
#[allow(clippy::too_many_arguments)]
fn tile(ui: &mut Ui, icon: &str, name: &str, short: &str, on: bool, can: bool, dashed: bool, w: f32, words: Option<f32>) -> Response {
    let (lit, over, accent, quiet, ink, line) = (ui.theme.accent_chosen, ui.theme.ghost_hover, ui.theme.accent_text, ui.theme.text2, ui.theme.text, ui.theme.control_stroke);
    let h = if words.is_some() { 64. } else { 48. };
    let r = ui.enabled(can, |ui| ui.sensed_col(lay().size(w, h).radius(14.).center().gap(5.), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let (k, v) = (ui.fade(r.id.with("on"), on), ui.fade(r.id.with("h"), r.hovered));
        ui.under(|p| {
            let b = p.rect();
            p.fill(b, 14., lit.fade(k));
            if k < 1. { p.fill(b, 14., Color::CLEAR.mix(over, v * (1. - k) * 0.7)); }
            if dashed { dashes(p, b.shrink(0.75), line.fade(0.7)); }
        });
        let c = quiet.mix(ink, v.max(0.55)).mix(accent, k);
        ui.canvas(lay().size(21., 21.), Sense::NONE, |p, _| { let b = p.rect(); p.icon_as(icon, b, c, on); });
        if let Some(size) = words { ui.text(Text::new(short).size(size).line_height(size + 2.5).medium().lines(2).color(c).center()); }
    }));
    ui.name(r.id, name, Role::Button);
    if words.is_none() || name != short { ui.tip(&r, name); }
    r
}
/// A dashed outline with round corners.
fn dashes(p: &mut rune_uikit::Painter, b: rune_uikit::Rect, c: Color) {
    use rune_uikit::vec2;
    const R: f32 = 13.;
    let mut along = |a: rune_uikit::Vec2, z: rune_uikit::Vec2| {
        let (d, long) = (z - a, (z - a).len());
        let n = (long / 8.).round().max(1.);
        for i in 0..n as u32 { let (s, e) = (i as f32 / n, (i as f32 + 0.55) / n); p.line(a + d * s, a + d * e, 1.2, c); }
    };
    along(vec2(b.x + R, b.y), vec2(b.right() - R, b.y));
    along(vec2(b.right(), b.y + R), vec2(b.right(), b.bottom() - R));
    along(vec2(b.right() - R, b.bottom()), vec2(b.x + R, b.bottom()));
    along(vec2(b.x, b.bottom() - R), vec2(b.x, b.y + R));
    for (x, y, from) in [(b.right() - R, b.y + R, 0.), (b.right() - R, b.bottom() - R, 0.25), (b.x + R, b.bottom() - R, 0.5), (b.x + R, b.y + R, 0.75)] { for k in 0..2 { p.arc(vec2(x, y), R, from + 0.02 + k as f32 * 0.13, 0.07, 1.2, c); } }
}

/// Whether the open tile has anything to show for what is chosen.
pub fn has_sheet(st: &EditorState) -> bool { st.tile.is_some_and(|t| t != Tile::Trim && (t != Tile::Item || !matches!(st.page(), Page::Clip | Page::Facts | Page::Part))) }

/// The open tile's sheet: a card beside the picture.
pub fn sheet(ui: &mut Ui, st: &mut EditorState) {
    let Some(x) = st.tile else { return };
    let (icon, name) = look(x);
    let accent = ui.theme.accent_text;
    ui.col(lay().fill().pads(16., 12., 10., 0.).gap(8.), |ui| {
        ui.row(lay().h(32.).gap(8.), |ui| {
            ui.icon(icon, 17., accent);
            let title = if x == Tile::Item && st.chosen.items.len() == 1 { st.one().map(|i| super::names::item(&i)).unwrap_or_default() } else { t(name) };
            ui.text_in(Text::new(title).size(15.).semi(), lay().grow());
            if x == Tile::Item && ui.link(&t("editor.editInAdvanced")).clicked { st.set_mode(super::state::Mode::Advanced); }
            if !st.is_picture() && !st.chosen.parts.is_empty() && matches!(x, Tile::Speed | Tile::Colours | Tile::Sound) && ui.link(&t("editor.wholeClip")).clicked { st.chosen = Default::default(); }
            if ui.icon_toggle("x", &t("editor.close"), 30., false).clicked { close(st); }
        });
        ui.scroll(lay().grow().pads(0., 0., 6., 14.), |ui| ui.key(x, |ui| inspector::sheet(ui, st, x)));
    });
}
