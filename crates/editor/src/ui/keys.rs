//! The keyboard, and the sheet that shows it.
use super::state::{EditorState, Mode, Tab, Tile, Tool};
use rune_core::edit::ShapeKind;
use rune_core::text::t;
use rune_uikit::{Align, Mods, ModalOptions, Text, Ui, lay, vk};

// Keys the toolkit has no name for: / and ?, \, and the number pad's + and -.
const SLASH: u16 = 0xBF;
const BACKSLASH: u16 = 0xDC;
const ADD: u16 = 0x6B;
const SUBTRACT: u16 = 0x6D;
const FINE: f64 = 0.1;
const STEP: f64 = 1.0;
const ALT_SHIFT: Mods = Mods { ctrl: false, shift: true, alt: true };

/// Whether any was pressed.
struct Hit(bool);
impl Hit { fn on(&mut self, ui: &mut Ui, vk: u16, mods: Mods) -> bool { let r = ui.shortcut(vk, mods); self.0 |= r; r } }

/// Before anything is written: Space plays, though a button pressed last still has the keyboard.
pub fn first(ui: &mut Ui, st: &mut EditorState) { if st.typing.is_none() && !st.is_picture() && ui.shortcut(vk::SPACE, Mods::NONE) { st.toggle_play(); } }
/// Every other shortcut, after the window is written: an open menu, a list and a focused slider took theirs by then, and a
/// field that is typed in keeps its plain keys (`Ui::shortcut`).
pub fn run(ui: &mut Ui, st: &mut EditorState) {
    let mut k = Hit(false);
    all(ui, st, &mut k);
    if k.0 { ui.repaint(); }
}
fn all(ui: &mut Ui, st: &mut EditorState, k: &mut Hit) {
    let clip = !st.is_picture();
    if k.on(ui, vk::ESCAPE, Mods::NONE) {
        // One step back each time; it never leaves the editor.
        if st.full { st.full = false; } else if st.typing.is_some() { super::text_edit::stop(st); } else if st.tool == Tool::Chroma { st.tool = Tool::Select; } else if st.tile.is_some() { super::simple::close(st); }
        else if st.tool != Tool::Select { st.use_tool(st.tool); } else { st.clear_choice(); }
    }
    if k.on(ui, b'Z' as u16, Mods::CTRL) { st.undo(); }
    if k.on(ui, b'Y' as u16, Mods::CTRL) || k.on(ui, b'Z' as u16, Mods::CTRL_SHIFT) { st.redo(); }
    if k.on(ui, b'S' as u16, Mods::CTRL) { super::export::open(st); }
    if k.on(ui, SLASH, Mods::SHIFT) || k.on(ui, vk::F1, Mods::NONE) { st.show_keys = true; }
    if ui.typing() || st.typing.is_some() { return; }
    if k.on(ui, b'A' as u16, Mods::CTRL) { st.choose_all(); }
    if k.on(ui, b'C' as u16, Mods::CTRL) { st.copy(); }
    if k.on(ui, b'X' as u16, Mods::CTRL) && !st.chosen.items.is_empty() { st.copy(); st.delete(false); }
    if k.on(ui, b'V' as u16, Mods::CTRL) { st.paste(); }
    if k.on(ui, b'D' as u16, Mods::CTRL) { st.duplicate(); }
    if k.on(ui, vk::RETURN, Mods::NONE) && let Some(i) = st.one().filter(|i| i.text().is_some()) { super::text_edit::start(st, i.id); }
    if k.on(ui, vk::DELETE, Mods::NONE) || k.on(ui, vk::BACK, Mods::NONE) { if st.can_delete() { st.delete(false); } }
    if k.on(ui, vk::DELETE, Mods::SHIFT) && st.can_delete() { st.delete(true); }
    if k.on(ui, b'V' as u16, Mods::NONE) { st.use_tool(Tool::Select); }
    if k.on(ui, b'T' as u16, Mods::NONE) { super::text_edit::add(st, None); }
    for (key, tool, tile) in [(b'U', Tool::Shape(ShapeKind::Arrow), Tile::Shapes), (b'P', Tool::Draw, Tile::Draw), (b'B', Tool::Blur, Tile::Blur), (b'C', Tool::Crop, Tile::Crop), (b'Z', Tool::Zoom, Tile::Zoom)] {
        if k.on(ui, key as u16, Mods::NONE) {
            if tool == Tool::Crop && clip || tool == Tool::Zoom && !clip { continue; }
            if st.memory.mode == Mode::Advanced && matches!(tool, Tool::Draw | Tool::Shape(_)) { (st.memory.tab, st.memory.drawer) = (Tab::Draw, true); }
            if st.memory.mode == Mode::Simple && super::simple::tiles(!clip).contains(&tile) { super::simple::press(st, tile); } else { st.use_tool(tool); }
        }
    }
    let (next, back) = (ui.take_key(vk::TAB, Mods::CTRL), ui.take_key(vk::TAB, Mods::CTRL_SHIFT));
    k.0 |= next || back;
    if (next || back) && st.memory.mode == Mode::Advanced {
        let all = Tab::all(!clip);
        let at = all.iter().position(|t| *t == st.memory.tab).unwrap_or(0);
        // The first press opens the one shown last.
        if st.memory.drawer { st.memory.tab = all[(at + if next { 1 } else { all.len() - 1 }) % all.len()]; }
        st.memory.drawer = true;
    }
    if !clip { return; }

    if k.on(ui, b'K' as u16, Mods::NONE) { st.pause(); }
    if k.on(ui, b'L' as u16, Mods::NONE) { st.play(); }
    let was = st.playhead;
    let mut to = None;
    let (left, right) = (k.on(ui, vk::LEFT, Mods::NONE) || k.on(ui, b'J' as u16, Mods::NONE), k.on(ui, vk::RIGHT, Mods::NONE));
    if left { to = Some(was - STEP); }
    if right { to = Some(was + STEP); }
    if k.on(ui, vk::LEFT, Mods::SHIFT) { to = Some(was - FINE); }
    if k.on(ui, vk::RIGHT, Mods::SHIFT) { to = Some(was + FINE); }
    if k.on(ui, vk::HOME, Mods::NONE) { to = Some(0.); }
    if k.on(ui, vk::END, Mods::NONE) { to = Some(f64::MAX); }
    if k.on(ui, vk::UP, Mods::NONE) { to = st.p().jump(was, false); }
    if k.on(ui, vk::DOWN, Mods::NONE) { to = st.p().jump(was, true); }
    if let Some(to) = to { st.seek(to); st.timeline.follow(); }
    if k.on(ui, vk::OEM_COMMA, Mods::NONE) { st.step(-1); st.timeline.follow(); }
    if k.on(ui, vk::OEM_PERIOD, Mods::NONE) { st.step(1); st.timeline.follow(); }
    if k.on(ui, vk::LEFT, Mods::ALT) { st.nudge(-FINE); }
    if k.on(ui, vk::RIGHT, Mods::ALT) { st.nudge(FINE); }
    if k.on(ui, vk::LEFT, ALT_SHIFT) { st.nudge(-STEP); }
    if k.on(ui, vk::RIGHT, ALT_SHIFT) { st.nudge(STEP); }
    if k.on(ui, b'S' as u16, Mods::NONE) || k.on(ui, b'B' as u16, Mods::CTRL) { st.split(); }
    if k.on(ui, b'Q' as u16, Mods::NONE) { st.trim(true); }
    if k.on(ui, b'W' as u16, Mods::NONE) { st.trim(false); }
    if k.on(ui, b'M' as u16, Mods::NONE) { if st.chosen.track.is_some() { st.delete(false); } else if st.memory.mode == Mode::Advanced { st.mark(); } }
    if k.on(ui, b'N' as u16, Mods::NONE) { st.memory.snap = !st.memory.snap; }
    if k.on(ui, b'F' as u16, Mods::NONE) { st.full = !st.full; }
    if k.on(ui, vk::OEM_PLUS, Mods::CTRL) || k.on(ui, ADD, Mods::CTRL) { st.timeline.zoom_by(1.25); }
    if k.on(ui, vk::OEM_MINUS, Mods::CTRL) || k.on(ui, SUBTRACT, Mods::CTRL) { st.timeline.zoom_by(0.8); }
    if k.on(ui, BACKSLASH, Mods::NONE) { st.timeline.fit(); }
}

type Group = (&'static str, &'static [(&'static str, &'static [&'static str])]);
const LEFT: [Group; 3] = [
    ("keys.play", &[("keys.playPause", &["Space"]), ("keys.move", &["←", "→"]), ("keys.fine", &["Shift", "←", "→"]), ("keys.frame", &[",", "."]), ("keys.jump", &["↑", "↓"]), ("keys.ends", &["Home", "End"]), ("keys.jkl", &["J", "K", "L"]), ("editor.marker.add", &["M"]), ("viewer.fullScreen", &["F"])]),
    ("keys.parts", &[("keys.split", &["S"]), ("keys.splitOr", &["Ctrl", "B"]), ("keys.cutBefore", &["Q"]), ("keys.cutAfter", &["W"]), ("keys.ripple", &["Shift", "Delete"])]),
    ("keys.tools", &[("keys.select", &["V"]), ("keys.textTool", &["T"]), ("keys.shapesTool", &["U"]), ("keys.drawTool", &["P"]), ("keys.blurTool", &["B"]), ("keys.zoomTool", &["Z"])]),
];
const RIGHT: [Group; 3] = [
    ("keys.choose", &[("keys.all", &["Ctrl", "A"]), ("keys.addOne", &["Ctrl", "t:keys.click"]), ("keys.range", &["Shift", "t:keys.click"]), ("keys.box", &["t:keys.dragBox"]), ("keys.row", &["t:keys.clickName"]), ("keys.none", &["Esc"]), ("keys.nextTab", &["Ctrl", "Tab"]), ("keys.prevTab", &["Ctrl", "Shift", "Tab"])]),
    ("keys.change", &[("keys.nudge", &["Alt", "←", "→"]), ("keys.copy", &["Ctrl", "C", "V"]), ("keys.duplicate", &["Ctrl", "D"]), ("keys.type", &["Enter"]), ("keys.delete", &["Delete"]), ("keys.undo", &["Ctrl", "Z", "Y"]), ("keys.redo", &["Ctrl", "Shift", "Z"])]),
    ("keys.timeline", &[("keys.zoom", &["Ctrl", "+", "−"]), ("keys.fit", &["\\"]), ("editor.snap", &["N"]), ("keys.shortcuts", &["?"]), ("keys.export", &["Ctrl", "S"])]),
];

pub fn sheet(ui: &mut Ui, st: &mut EditorState) {
    let mut open = st.show_keys;
    if open && ui.shortcut(SLASH, Mods::SHIFT) { open = false; }
    let mut shut = false;
    ui.modal(&mut open, ModalOptions { width: 780., ..Default::default() }, |ui| {
        ui.row(lay().gap(10.), |ui| { ui.text(Text::new(t("editor.shortcuts")).size(17.).semi()); ui.spacer(); shut = ui.icon_button("x", &t("editor.close")).clicked; });
        ui.scroll(lay().h((ui.size().y - 150.).min(740.)), |ui| ui.row(lay().gap(34.).align(Align::Start), |ui| for side in [&LEFT, &RIGHT] {
            ui.col(lay().grow().gap(16.), |ui| for (title, lines) in side.iter() {
                ui.col(lay().gap(1.), |ui| {
                    ui.text_in(Text::new(t(title)).size(11.).semi().muted(), lay().pads(0., 0., 0., 5.));
                    for (what, keys) in lines.iter() {
                        ui.row(lay().h(28.).gap(4.), |ui| {
                            ui.text_in(Text::new(t(what)).size(13.), lay().grow());
                            // Keys are pressed from left to right, whatever the language.
                            ui.ltr(|ui| ui.row(lay().gap(4.), |ui| for k in keys.iter() { cap(ui, k); }));
                        });
                    }
                });
            });
        }));
    });
    if shut { open = false; }
    st.show_keys = open;
}
fn cap(ui: &mut Ui, key: &str) {
    let (bg, line, quiet) = (ui.theme.field, ui.theme.stroke, ui.theme.text2);
    if let Some(words) = key.strip_prefix("t:") { ui.text(Text::new(t(words)).size(12.).color(quiet)); return; }
    ui.row(lay().h(22.).min_w(22.).pad_xy(6., 0.).radius(6.).bg(bg).stroke(line, 1.).center(), |ui| { ui.text(Text::new(key).size(11.).semi().ltr()); });
}
