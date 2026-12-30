//! What draws on the picture: tools, not things.
use super::*;
use crate::ui::Pick;

pub fn pane(ui: &mut Ui, st: &mut EditorState) {
    let picture = st.is_picture();
    let mut tools = vec![(Tool::Draw, "pen-nib", "editor.tile.draw"), (Tool::Shape(ShapeKind::Arrow), "arrow-up-right", "editor.arrow"), (Tool::Shape(ShapeKind::Ellipse), "circle", "editor.ellipse"),
        (Tool::Shape(ShapeKind::Rectangle), "square", "editor.rectangle"), (Tool::Blur, "drop-half", "editor.tile.blur")];
    if !picture { tools.push((Tool::Zoom, "magnifying-glass-plus", "editor.tile.zoom")); }
    if picture || st.p().frame.is_none() { tools.push((Tool::Crop, "crop", "editor.tile.crop")); }
    ui.scroll(lay().grow().pads(0.0, 2.0, 0.0, 12.0).gap(12.0), |ui| {
        ui.grid(3, lay().gaps(8.0, 8.0), |ui| for (tool, icon, key) in tools {
            if ui.key(key, |ui| icon_tile(ui, icon, &t(key), st.tool == tool)).clicked { st.use_tool(tool); }
        });
        // A clip's pictures come from the Media tab; a picture has none.
        if picture && crate::ui::inspector::parts::wide_button(ui, "image", &t("editor.image.own"), false).clicked { st.pick(Pick::Image, Place::End); }
        let help = match st.tool { Tool::Draw => "editor.hint.draw", Tool::Shape(_) => "editor.note.drag", Tool::Blur => "editor.note.dragBlur", Tool::Zoom => "editor.hint.zoom", _ => "" };
        if !help.is_empty() { ui.text(Text::new(t(help)).size(12.0).muted().wrap()); }
    });
}
