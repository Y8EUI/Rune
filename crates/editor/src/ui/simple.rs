//! Simple: the tools on the sun's path under the picture, the open tile's sheet beside it.
use super::state::{EditorState, Page, Pick, Place, Tile, Tool};
use super::{inspector, text_edit};
use rune_core::edit::ShapeKind;
use rune_core::text::t;
use rune_uikit::{Orbit, Rect, Sense, Text, Ui, lay};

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

/// How high the names under the tools are, where there is room for them.
fn words(ui: &Ui) -> bool { ui.size().y >= 560. }
/// The path the tools stand on: they, then for a clip more media, and Delete.
pub fn bow(ui: &Ui, st: &EditorState) -> Orbit {
    let (picture, size) = (st.is_picture(), ui.size());
    let n = tiles(picture).len() + if picture { 1 } else { 2 };
    let big = size.y >= 700.;
    Orbit::new((size.x - 16.).min(1360.), n, 104., if big { 46. } else { 16. }, if big { (46., 60.) } else { (38., 48.) }, if words(ui) { 32. } else { 0. })
}
pub fn tools(ui: &mut Ui, st: &mut EditorState, o: &Orbit) {
    let picture = st.is_picture();
    let all = tiles(picture);
    let named = words(ui);
    let (add, trash) = (t("editor.lib.media"), t("editor.delete"));
    // The longest single word says how small they are all written.
    let names: Vec<String> = all.iter().map(|x| t(look(*x).1)).collect();
    let long = names.iter().chain([&add, &trash]).flat_map(|n| n.split(' ')).map(|n| ui.measure(Text::new(n).size(12.5).medium()).x).fold(1., f32::max);
    let font = (12.5 * (o.step() - 4.) / long).clamp(8.5, 12.5);
    let mut hit = None;
    let one = |ui: &mut Ui, n: usize, icon: &str, name: &str, short: &str, on: bool, can: bool| {
        let r = ui.enabled(can, |ui| o.one(ui, n, name, short, font, on, |ui, z, k| {
            let (rest, gold, ink, dark, line) = (ui.theme.flyout, ui.theme.accent, ui.theme.text, ui.theme.on_accent, ui.theme.stroke_strong);
            ui.canvas(lay().size(z, z), Sense::NONE, |p, _| {
                let c = p.rect().center();
                p.circle(c, z / 2., rest.mix(gold, k));
                if k < 1. { p.ring(c, z / 2. - 0.5, 1., line.fade(1. - k)); }
                p.icon_as(icon, Rect::around(c, z * 0.46, z * 0.46), ink.mix(dark, k), on);
            });
        }));
        if !named || name != short { ui.tip(&r, name); }
        r.clicked
    };
    o.show(ui, |ui| {
        for (n, (&x, name)) in all.iter().zip(&names).enumerate() { if one(ui, n, look(x).0, name, name, st.tile == Some(x), true) { hit = Some(x); } }
        let mut n = all.len();
        if !picture { if one(ui, n, "plus", &t("editor.addMedia"), &add, st.busy_adding(), true) { st.pick(Pick::Any, Place::End); } n += 1; }
        if one(ui, n, "trash", &trash, &trash, false, st.can_delete()) { st.delete(true); }
    });
    if let Some(x) = hit { press(st, x); }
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
