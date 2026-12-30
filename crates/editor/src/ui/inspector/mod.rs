//! The properties of what is chosen: its page's tabs, and the groups of the open one. Simple's sheets show the same groups.
mod item;
pub mod parts;
mod part;
mod sound;
mod text;

use super::state::{EditorState, Mode, Page, Tile, Tool};
use super::{captions, draw, library, names, text_edit};
use rune_core::edit::*;
use rune_core::edit::{Id, Image, Key, Rect};
use rune_core::text::{t, tf};
use rune_uikit::*;
use rune_uikit::{Id as Name, Rect as Area, Text};
use parts::{Slide, choices, head, hint, small_icon, switch, wide_button};
use std::collections::HashMap;
use std::sync::Arc;

pub use item::{change_key, colour_group, transition_group};
pub use text::restyle;

enum Copied { Item(Arc<Item>), Part(Box<Part>) }
#[derive(Default)]
pub struct State {
    tabs: HashMap<Page, usize>,
    copied: Option<Copied>,
    /// The clip's own camera file, looked for once.
    camera: Option<Option<String>>,
}

/// What an item's own values may be set for: a blur box, an effect and a sound have no pose.
fn poses(i: &Item) -> bool { !matches!(i.what, What::Blur(_) | What::Effect(_) | What::Sound(_)) }
fn captions_only(items: &[Arc<Item>]) -> bool { !items.is_empty() && items.iter().all(|i| i.text().is_some_and(|x| x.group.is_some())) }

pub fn show(ui: &mut Ui, st: &mut EditorState) {
    st.library.looks.rest(ui, st.playing, st.playhead);
    let page = st.page();
    ui.col(lay().fill().pads(14.0, 12.0, 14.0, 0.0).gap(10.0), |ui| {
        header(ui, st, page);
        let tabs: Vec<(&str, String)> = match page {
            Page::Part => vec![("gauge", t("editor.tab.speed")), ("palette", t("editor.tab.colour")), ("speaker-high", t("editor.tab.sound")), ("frame-corners", t("editor.page.picture"))],
            Page::Text if !st.is_picture() => vec![("text-t", t("editor.tab.text")), ("sparkle", t("editor.tab.motion")), ("arrows-out-cardinal", t("editor.tab.place"))],
            Page::Text => vec![("text-t", t("editor.tab.text")), ("arrows-out-cardinal", t("editor.tab.place"))],
            _ => vec![],
        };
        let mut tab = st.inspector.tabs.get(&page).copied().unwrap_or(0).min(tabs.len().saturating_sub(1));
        if !tabs.is_empty() && let Some(n) = strip(ui, tab, &tabs) { tab = n; st.inspector.tabs.insert(page, n); }
        ui.scroll_id(Name::new(("inspector", page, tab)), lay().grow().pads(0.0, 0.0, 0.0, 18.0).gap(4.0), |ui| ui.key((page, tab), |ui| groups(ui, st, page, tab)));
    });
}
/// The page's tabs side by side.
fn strip(ui: &mut Ui, now: usize, tabs: &[(&str, String)]) -> Option<usize> {
    let mut picked = None;
    let id = ui.id();
    let each = ui.rect_of(id).map_or(66.0, |r| r.w / tabs.len() as f32) - 10.0;
    ui.canvas_id(id, lay().h(0.0).wide(), Sense::NONE, |_, _| {});
    // The icons stand beside all the words or beside none; a word that is still too long is written smaller.
    let icons = tabs.iter().all(|x| ui.measure(Text::new(x.1.as_str()).size(12.0).medium()).x + 20.0 < each);
    ui.row(lay().h(32.0).gap(4.0), |ui| for (i, (icon, words)) in tabs.iter().enumerate() {
        let on = i == now;
        let r = ui.key(i, |ui| {
            let (lit, over, accent, quiet, ink) = (ui.theme.accent_chosen, ui.theme.ghost_hover, ui.theme.accent_text, ui.theme.text2, ui.theme.text);
            let size = (12.0 * each / ui.measure(Text::new(words.as_str()).size(12.0).medium()).x.max(1.0)).clamp(9.5, 12.0);
            ui.sensed_row(lay().grow().tall().radius(9.0).center().gap(5.0).pad_xy(3.0, 0.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
                let h = ui.fade(r.id.with("h"), r.hovered);
                ui.under(|p| { let b = p.rect(); p.fill(b, 9.0, if on { lit } else { over.fade(over.a() as f32 / 255.0 * h * 0.7) }); });
                let c = if on { accent } else { quiet.mix(ink, h) };
                if icons { ui.icon(icon, 15.0, c); }
                ui.text(Text::new(words.as_str()).size(size).medium().color(c));
            })
        });
        ui.name(r.id, words, Role::Choice);
        if r.clicked { picked = Some(i); }
    });
    picked
}

fn title(st: &EditorState, page: Page) -> String {
    let (items, p) = (st.items(), st.p());
    if let [one] = &items[..] && !matches!(page, Page::Crop | Page::Transition) { return names::item(one); }
    let many = |one: &str, all: &str| t(if items.len() == 1 { one } else { all });
    match page {
        Page::Track => st.chosen.track.map_or_else(|| t("editor.allSound"), |(n, _)| names::own_track(&p, n).0),
        Page::Transition => t("editor.add.transitions"),
        Page::Facts => st.clip.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        Page::Clip => t(if st.is_picture() { "editor.page.picture" } else { "editor.wholeClip" }),
        Page::Part if p.parts.len() == 1 => t("editor.page.video"),
        Page::Part if st.chosen.parts.len() == p.parts.len() => t("editor.page.allParts"),
        Page::Part if st.chosen.parts.len() == 1 => tf("editor.page.part", &[&(st.chosen.parts[0] + 1).to_string()]),
        Page::Part => t("editor.page.parts"),
        Page::Text if captions_only(&items) => t("editor.page.captions"),
        Page::Text => many("editor.page.text", "editor.page.texts"),
        Page::Line if st.tool == Tool::Draw => t("editor.page.draw"),
        Page::Line => t("editor.page.lines"),
        Page::Shape if matches!(st.tool, Tool::Shape(_)) => t("editor.page.newShape"),
        Page::Shape => t("editor.page.shapes"),
        Page::Blur => t("editor.page.blur"),
        Page::Crop => t("editor.page.crop"),
        Page::Image => t("editor.page.images"),
        Page::Effect => t("editor.lib.effects"),
        Page::Video => t("editor.page.video"),
        Page::Mixed => t("editor.page.mixed"),
    }
}
/// When it shows, from the edit's start: read left to right in every language.
fn span(a: f64, b: f64) -> String { format!("\u{200e}{} – {}\u{200e}", names::clock(a, true), names::clock(b, true)) }
fn note(st: &EditorState, page: Page) -> String {
    let (items, p) = (st.items(), st.p());
    let count = if page == Page::Part { st.chosen.parts.len() } else { items.len() };
    match page {
        Page::Part if count == 1 => { let i = st.chosen.parts[0]; let a = p.part_at_output(i); span(a, a + p.part_seconds(i)) }
        Page::Line if st.tool == Tool::Draw => t("editor.note.nextLine"),
        Page::Shape if matches!(st.tool, Tool::Shape(_)) => t("editor.note.drag"),
        Page::Blur if st.tool == Tool::Blur => t("editor.note.dragBlur"),
        Page::Facts => t("editor.page.addNote"),
        Page::Clip | Page::Crop | Page::Transition => String::new(),
        _ if items.len() == 1 => if st.is_picture() { String::new() } else { p.bar(&items[0]).map_or(String::new(), |(a, b)| span(a, b)) },
        _ if count > 1 => tf("editor.note.chosen", &[&count.to_string()]),
        _ => String::new(),
    }
}
fn header(ui: &mut Ui, st: &mut EditorState, page: Page) {
    let items = st.items();
    let (icon, ink) = match (&items[..], page) {
        ([one], _) => (names::icon(one), names::color(one)),
        (_, Page::Facts | Page::Part) => ("film-strip", names::VIDEO), (_, Page::Clip) => (if st.is_picture() { "image" } else { "film-strip" }, names::VIDEO),
        (_, Page::Track) => ("speaker-high", names::SOUND), (_, Page::Transition) => ("intersect-three", names::VIDEO),
        (all, Page::Text) => if captions_only(all) { ("closed-captioning", names::family_color(Family::Captions)) } else { ("text-t", names::family_color(Family::Text)) },
        (_, Page::Line) => ("pen-nib", names::family_color(Family::Effects)), (_, Page::Shape) => ("shapes", names::family_color(Family::Captions)), (_, Page::Blur) => ("drop-half", names::family_color(Family::Blur)),
        (_, Page::Crop) => ("crop", names::VIDEO), (_, Page::Image) => ("image", names::family_color(Family::Over)), (_, Page::Effect) => ("sparkle", names::family_color(Family::Effects)),
        (_, Page::Video) => ("video", names::family_color(Family::Over)), (_, Page::Mixed) => ("stack", names::family_color(Family::Over)),
    };
    let (title, note) = (title(st, page), note(st, page));
    ui.row(lay().min_h(38.0).gap(10.0), |ui| {
        ui.canvas(lay().size(30.0, 30.0), Sense::NONE, |p, _| { let b = p.rect(); p.fill(b, 9.0, ink.fade(0.22)); p.icon(icon, b.shrink(7.0), ink); });
        ui.col(lay().grow().min_w(0.0), |ui| {
            ui.text(Text::new(title).size(14.0).semi());
            if !note.is_empty() { ui.text(Text::new(note).size(11.5).muted().lines(2)); }
        });
        if let ([_], _) | (_, Page::Part) = (&items[..], page) {
            if small_icon(ui, "copy", &t("editor.settings.copy")).clicked { copy(st); }
            let can = match &st.inspector.copied { Some(Copied::Item(_)) => !items.is_empty(), Some(Copied::Part(_)) => page == Page::Part, None => false };
            if can && small_icon(ui, "download-simple", &t("editor.settings.paste")).clicked { paste(st); }
        } else if items.len() > 1 && matches!(st.inspector.copied, Some(Copied::Item(_))) && small_icon(ui, "download-simple", &t("editor.settings.paste")).clicked { paste(st); }
        if matches!(st.tool, Tool::Draw | Tool::Crop | Tool::Zoom | Tool::Shape(_) | Tool::Blur | Tool::Chroma) && Button::new(&t("editor.done")).small().primary().show(ui).clicked { let tool = st.tool; st.use_tool(tool); }
    });
}

// ---------------------------------------------------------------- settings from one to another

fn copy(st: &mut EditorState) {
    st.inspector.copied = match (st.one(), st.part()) { (Some(i), _) => Some(Copied::Item(i)), (_, Some((_, k))) => Some(Copied::Part(Box::new(k))), _ => return };
    st.say(Toast::new(t("editor.settings.copied")));
}
/// How it looks and sounds, never what it is, where it stands or when it shows.
fn paste(st: &mut EditorState) {
    match st.inspector.copied.take() {
        Some(Copied::Part(k)) => {
            st.change_parts("paste", |to| {
                if to.hold == 0. && k.hold == 0. { (to.speed, to.ramp, to.reversed) = (k.speed, k.ramp, k.reversed); }
                (to.levels, to.look, to.look_strength, to.zoom, to.follow) = (k.levels, k.look, k.look_strength, k.zoom, k.follow);
            });
            st.inspector.copied = Some(Copied::Part(k));
        }
        Some(Copied::Item(from)) => {
            if let What::Text(a) = &from.what {
                let a = a.clone();
                restyle(st, "paste", move |x| (x.color, x.size, x.style, x.second, x.align, x.font, x.come, x.go) = (a.color.clone(), a.size, a.style, a.second.clone(), a.align, a.font.clone(), a.come, a.go));
            }
            let f = from.clone();
            st.change_items("paste", move |to| dressed(&f, to));
            st.inspector.copied = Some(Copied::Item(from));
        }
        None => {}
    }
    st.settle();
}
fn dressed(from: &Item, to: &mut Item) {
    if poses(from) && poses(to) { (to.scale, to.rotation, to.opacity, to.blend) = (from.scale, from.rotation, from.opacity, from.blend); }
    match (&from.what, &mut to.what) {
        (What::Stroke(a), What::Stroke(b)) => (b.color, b.width) = (a.color.clone(), a.width),
        (What::Shape(a), What::Shape(b)) => (b.color, b.width) = (a.color.clone(), a.width),
        (What::Image(Image { cut: a, .. }) | What::Video(Video { cut: a, .. }), What::Image(Image { cut: b, .. }) | What::Video(Video { cut: b, .. })) => *b = a.clone(),
        (What::Effect(a), What::Effect(b)) => (b.strength, b.speed) = (a.strength, a.speed),
        (What::Sound(a), What::Sound(b)) => (b.level, b.clean) = (a.level, a.clean),
        _ => {}
    }
    if let (What::Video(a), What::Video(b)) = (&from.what, &mut to.what) { (b.level, b.muted) = (a.level, a.muted); }
    if let What::Sound(Sound { fade_in, fade_out, .. }) | What::Video(Video { fade_in, fade_out, .. }) = &from.what { *to = to.faded(*fade_in, *fade_out); }
}

// ---------------------------------------------------------------- which groups a page shows

fn groups(ui: &mut Ui, st: &mut EditorState, page: Page, tab: usize) {
    let locked = { let p = st.p(); let i = st.items(); !i.is_empty() && i.iter().all(|i| p.is_locked(i)) };
    if locked { ui.notice(ToastKind::Info, &t("editor.locked")); }
    ui.enabled(!locked, |ui| ui.col(lay().gap(4.0), |ui| match page {
        Page::Facts => part::facts(ui, st),
        Page::Clip if st.is_picture() => { item::colour_group(ui, st); part::shape_of_picture(ui, st); }
        Page::Clip => { part::frame(ui, st); sound::whole(ui, st); }
        Page::Part => match tab { 0 => part::speed(ui, st), 1 => item::colour_group(ui, st), 2 => sound::parts(ui, st), _ => { part::zoom(ui, st); part::shape_of_picture(ui, st); part::frame(ui, st); } },
        Page::Track => sound::track(ui, st),
        Page::Transition => item::transition_group(ui, st),
        Page::Text => match (tab, st.is_picture()) {
            (0, _) => text::words(ui, st),
            (1, false) => text::motion(ui, st),
            _ => { text::place(ui, st); item::transform(ui, st); item::blend(ui, st); }
        },
        Page::Line => { draw::brush(ui, st); if st.tool != Tool::Draw { item::transform(ui, st); item::blend(ui, st); } }
        Page::Shape => { draw::brush(ui, st); if !matches!(st.tool, Tool::Shape(_)) { item::transform(ui, st); item::blend(ui, st); } }
        Page::Blur => { if st.tool == Tool::Blur { draw::span(ui, st); } else { hint(ui, &t("editor.hint.blur")); item::transform(ui, st); } }
        Page::Crop => part::crop(ui, st),
        Page::Image => { item::transform(ui, st); item::chroma(ui, st); item::mask(ui, st); item::blend(ui, st); }
        Page::Video => { item::transform(ui, st); sound::over(ui, st); item::chroma(ui, st); item::mask(ui, st); item::blend(ui, st); hint(ui, &t("editor.hint.over")); }
        Page::Effect => item::effect(ui, st),
        Page::Mixed => { item::mixed_colour(ui, st); item::transform(ui, st); item::blend(ui, st); }
    }));
}

/// A Simple tile's sheet: the same groups for what is chosen, else for the whole clip.
pub fn sheet(ui: &mut Ui, st: &mut EditorState, tile: Tile) {
    st.library.looks.rest(ui, st.playing, st.playhead);
    let page = st.page();
    let part = page == Page::Part;
    ui.col(lay().gap(4.0), |ui| match tile {
        Tile::Trim => {}
        Tile::Speed => part::speed(ui, st),
        Tile::Text | Tile::Captions if page == Page::Text => {
            text::words(ui, st);
            if !st.is_picture() { text::motion(ui, st); }
            text::place(ui, st);
        }
        Tile::Text => { if wide_button(ui, "plus", &t("editor.text.new"), false).clicked { text_edit::add(st, None); } }
        Tile::Captions => captions::panel(ui, st),
        Tile::Zoom => { if part { part::zoom(ui, st); } else { hint(ui, &t("editor.hint.zoom")); } }
        Tile::Frame => { part::frame(ui, st); part::shape_of_picture(ui, st); }
        Tile::Colours => item::colour_group(ui, st),
        Tile::Blur => if st.tool == Tool::Blur { hint(ui, &t("editor.note.dragBlur")); draw::span(ui, st); } else { hint(ui, &t("editor.hint.blur")); },
        Tile::Sound => match page { Page::Track => sound::track(ui, st), Page::Part => sound::parts(ui, st), _ => sound::whole(ui, st) },
        Tile::Transitions => item::transition_group(ui, st),
        Tile::Crop => part::crop(ui, st),
        Tile::Draw | Tile::Shapes => draw::brush(ui, st),
        Tile::Item => match page { Page::Clip | Page::Facts | Page::Part => {} page => groups(ui, st, page, 0) },
    });
}
fn advanced(st: &EditorState) -> bool { st.memory.mode == Mode::Advanced }

#[cfg(test)]
mod shots;
