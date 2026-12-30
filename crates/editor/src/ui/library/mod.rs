//! Advanced's library: a rail of tabs, and the open tab's things to press or drag onto the edit.
mod drawing;
mod looks;
mod media;
mod sound;
pub(super) mod texts;

use super::state::{EditorState, Place, Tab, Tool};
use super::{captions, text_edit};
use rune_core::edit::*;
use rune_core::text::t;
use rune_uikit::*;
use rune_uikit::{Id as Name, Image, Rect, Text};
use std::path::{Path, PathBuf};

pub use looks::{cut_at, look_tiles, transition_tiles};
pub use sound::Hear;
pub use texts::{font_picture, style_picture};

/// What a tile of the library is, while it is dragged onto the timeline or the picture.
#[derive(Clone, Debug, PartialEq)]
pub enum Drag { Media(PathBuf), Sound(String), Take(PathBuf), Effect(EffectKind), Transition(Transition), Look(Look), Text(TextStyle) }

#[derive(Default)]
pub struct State {
    /// What is searched for and the chip pressed, by tab.
    find: std::collections::HashMap<Tab, String>,
    chip: std::collections::HashMap<Tab, usize>,
    media: media::State,
    sound: sound::State,
    pub(super) looks: looks::State,
    pub hear: Hear,
}

/// The rail and the open tab beside it.
pub fn show(ui: &mut Ui, st: &mut EditorState) {
    let tabs = Tab::all(st.is_picture());
    if !tabs.contains(&st.memory.tab) { st.memory.tab = tabs[0]; }
    ui.row(lay().fill().align(Align::Stretch), |ui| {
        // Never wider than its box: a tab's longest words would push it out of there.
        let id = ui.id();
        let rail_w = rail(ui, st, tabs);
        let room = ui.rect_of(id).map_or(f32::INFINITY, |r| (r.w - rail_w - 1.0).max(60.0));
        ui.canvas_id(id, lay().over(), Sense::NONE, |_, _| {});
        ui.divider();
        let tab = st.memory.tab;
        ui.col(lay().grow().max_w(room).pads(14.0, 12.0, 14.0, 0.0), |ui| ui.key(tab, |ui| pane(ui, st, tab)));
    });
}
/// Its width.
fn rail(ui: &mut Ui, st: &mut EditorState, tabs: &[Tab]) -> f32 {
    let id = ui.id();
    // Every tab shows in the shortest window: first the words give way (their tips name them), then the tabs close up.
    let each = ui.rect_of(id).map_or(52.0, |r| (r.h - 16.0) / tabs.len() as f32 - 2.0);
    let words = each >= 44.0;
    let tall = each.clamp(22.0, if words { 52.0 } else { 44.0 });
    let bg = ui.theme.nav_bg;
    let wide = if words { 70.0 } else { 52.0 };
    ui.canvas_id(id, lay().w(0.0).tall(), Sense::NONE, |_, _| {});
    ui.col(lay().w(wide).tall().pads(4.0, 8.0, 4.0, 8.0).gap(2.0).bg(bg), |ui| for &tab in tabs {
        let on = st.memory.tab == tab;
        let name = tab.name();
        let r = ui.key(tab, |ui| {
            let (lit, over) = (ui.theme.accent_chosen, ui.theme.ghost_hover);
            let (accent, quiet, ink) = (ui.theme.accent_text, ui.theme.text2, ui.theme.text);
            ui.sensed_col(lay().h(tall).radius(12.0).center().gap(3.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
                let (k, h) = (ui.fade(r.id.with("on"), on), ui.fade(r.id.with("h"), r.hovered));
                ui.under(|p| { let b = p.rect(); p.fill(b, 12.0, lit.fade(k)); if k < 1.0 { p.fill(b, 12.0, over.fade(over.a() as f32 / 255.0 * h * (1.0 - k) * 0.6)); } });
                let c = quiet.mix(ink, h).mix(accent, k);
                ui.canvas(lay().size(20.0, 20.0), Sense::NONE, |p, _| { let b = p.rect(); p.icon_as(tab.icon(), b, c, on); });
                if words { let long = ui.measure(Text::new(name.as_str()).size(10.5).medium()).x > 61.0; ui.text(Text::new(name.as_str()).size(if long { 9.5 } else { 10.5 }).medium().color(c).center()); }
            })
        });
        ui.name(r.id, &name, Role::Choice);
        if !words { ui.tip(&r, name); }
        if r.clicked { st.memory.tab = tab; if matches!(st.tool, Tool::Draw | Tool::Shape(_) | Tool::Blur) && tab != Tab::Draw { st.use_tool(Tool::Select); } }
    });
    wide
}

/// One tab's things, with its title and how it is used.
pub fn pane(ui: &mut Ui, st: &mut EditorState, tab: Tab) {
    st.library.looks.rest(ui, st.playing, st.playhead);
    ui.col(lay().fill().gap(10.0), |ui| {
        ui.col(lay().gap(1.0), |ui| {
            ui.text(Text::new(tab.name()).size(15.0).semi());
            let hint = match tab {
                Tab::Media => "media", Tab::Sound => "sound", Tab::Text => "text", Tab::Effects => "effects",
                Tab::Transitions => "transitions", Tab::Colour => "colour", Tab::Draw => "draw", Tab::Captions => "",
            };
            let hint = if hint.is_empty() { t("editor.captionsTip") } else { t(&format!("editor.lib.{hint}.hint")) };
            ui.text(Text::new(hint).size(12.0).muted().wrap());
        });
        match tab {
            Tab::Media => media::pane(ui, st),
            Tab::Sound => sound::pane(ui, st),
            Tab::Text => texts::pane(ui, st),
            Tab::Captions => captions::pane(ui, st),
            Tab::Effects => looks::effects(ui, st),
            Tab::Transitions => looks::transitions(ui, st),
            Tab::Colour => looks::colours(ui, st),
            Tab::Draw => drawing::pane(ui, st),
        }
    });
}

// ---------------------------------------------------------------- what tiles do

/// A press on a tile: its thing at the playhead.
pub fn press(st: &mut EditorState, d: Drag) {
    st.at_rest();
    let at = st.playhead;
    match d {
        Drag::Media(f) => st.add_files(vec![f], Place::End),
        Drag::Look(l) => if st.chosen.parts.is_empty() { st.edit(|p| p.with_look(l)) } else { st.change_parts("look", |k| (k.look, k.look_strength) = (Some(l), 1.)); st.settle(); },
        d => drop(st, d, at, None),
    }
}
/// A tile let go over the timeline at an edit second, or over the picture at a point of it.
pub fn drop(st: &mut EditorState, d: Drag, at: f64, on: Option<Point>) {
    let (p, picture) = (st.p(), st.is_picture());
    match d {
        // On the picture it goes over it, on the timeline after the clip.
        Drag::Media(f) => st.add_files_at(vec![f], if on.is_some() { Place::Over } else { Place::End }, at),
        Drag::Sound(name) => add_sound(st, sound_file(&name), at),
        Drag::Take(f) => add_sound(st, f.to_string_lossy().into_owned(), at),
        Drag::Text(style) => { text_edit::add_at(st, Some(style), at, on); }
        Drag::Effect(kind) if !picture => {
            let (a, b) = p.new_item_time(at, looks::effect_seconds(kind));
            st.add(Item::new(a, b, What::Effect(Effect { kind, strength: 1., speed: 1. })));
            // Nothing of these is seen on a picture that stands still: they play once.
            if looks::moves(kind) && !st.playing { show_once(st, p.to_output(a) - 0.3, p.to_output(b.min(a + 2.)) + 0.2); }
        }
        Drag::Transition(kind) => {
            let Some(m) = p.meetings().into_iter().min_by(|a, b| (a.at - at).abs().total_cmp(&(b.at - at).abs())) else { return st.say(Toast::new(t("editor.transition.noCuts"))) };
            st.edit(|p| p.with_transition(Some(m.part), kind));
            st.choose_cut(m.part);
            let s = st.p().crossing(m.part);
            if s > 0. && !st.playing { show_once(st, m.at - s / 2. - 0.5, m.at + s / 2. + 0.5); }
        }
        Drag::Look(l) => match (on, p.part_playing(at)) {
            (None, Some(i)) if p.parts.len() > 1 => { st.edit(|p| p.with_parts(&[i], |k| (k.look, k.look_strength) = (Some(l), 1.))); st.choose_part(i, false); }
            _ => st.edit(|p| p.with_look(l)),
        },
        Drag::Effect(_) => {}
    }
}
/// A sound of ours or a recording: read in a moment, put where it was wished.
fn add_sound(st: &mut EditorState, file: String, at: f64) { st.library.sound.adding.push((super::Job::run(&st.waker, move || crate::files::sound_seconds(&file).ok().map(|s| (file, s))), at)); }

/// Plays a stretch of the edit once and comes back.
fn show_once(st: &mut EditorState, from: f64, to: f64) {
    st.at_rest();
    let to = to.min(st.p().output());
    let back = st.playhead;
    st.seek(from.max(0.));
    st.play();
    if st.playing { st.library.looks.once = Some((to, back)); }
}
/// What goes on whatever tab is open, once a frame: sounds being read, one being heard, a stretch played to show an effect.
pub fn tick(_ui: &mut Ui, st: &mut EditorState) {
    if let Some((to, back)) = st.library.looks.once {
        if !st.playing {
            // Stopped by hand it stays there; at the edit's end by itself it goes back, too.
            st.library.looks.once = None;
            if st.playhead >= to - 0.05 { st.seek(back); }
        } else if st.playhead >= to - 0.02 || st.playhead < back - 3. { st.library.looks.once = None; st.pause(); st.seek(back); }
    }
    for (mut job, at) in std::mem::take(&mut st.library.sound.adding) {
        match job.take() {
            Some(Some((file, seconds))) => {
                let voice = !file.starts_with("kairos:") && Path::new(&file).parent().is_some_and(|d| Some(d.into()) == st.drafts.takes(&st.clip));
                let (mut p, ids) = st.p().with_sounds(&[(file, seconds)], at);
                if voice { for i in &ids { p = p.changed(*i, |i| if let What::Sound(s) = &mut i.what { s.kind = SoundKind::Voice }); } }
                if !ids.is_empty() { st.edit(|_| p); st.choose_items(ids); }
            }
            Some(None) => st.say(Toast::bad(t("editor.over.unreadable"))),
            None if !job.over() => st.library.sound.adding.push((job, at)),
            None => {}
        }
    }
    st.library.hear.tick();
    media::remember(st);
}

// ---------------------------------------------------------------- pieces of a pane

/// The search field of a tab; its words, small.
fn search(ui: &mut Ui, st: &mut EditorState, tab: Tab) -> String {
    let words = st.library.find.entry(tab).or_default();
    TextField::new(words).search().hint(&t("picker.search")).show(ui);
    words.trim().to_lowercase()
}
/// The chips that narrow a tab; the one pressed.
fn chips(ui: &mut Ui, st: &mut EditorState, tab: Tab, words: &[String]) -> usize {
    let now = st.library.chip.entry(tab).or_insert(0);
    *now = (*now).min(words.len().saturating_sub(1));
    ui.wrap(lay().gap(6.0), |ui| for (i, w) in words.iter().enumerate() {
        if ui.key(i, |ui| chip(ui, w, *now == i)).clicked { *now = i; }
    });
    *now
}
pub(super) fn chip(ui: &mut Ui, words: &str, on: bool) -> Response {
    let (fill, over, lit) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen);
    let (accent, quiet, ink) = (ui.theme.accent_text, ui.theme.text2, ui.theme.text);
    let r = ui.sensed_row(lay().h(28.0).fit_w().pad_xy(11.0, 0.0).radius(14.0).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        ui.under(|p| { let b = p.rect(); p.fill(b, 14.0, if on { lit } else { fill.mix(over, h) }); });
        ui.text(Text::new(words).size(12.0).medium().color(if on { accent } else { quiet.mix(ink, h) }));
    });
    ui.name(r.id, words, Role::Choice);
    r
}
/// Nothing is there to show.
fn none(ui: &mut Ui, words: &str) { ui.col(lay().pads(0.0, 26.0, 0.0, 0.0), |ui| { ui.text(Text::new(words).size(12.0).muted().wrap().center()); }); }

/// The room under a tile's picture for its name.
const WORDS: f32 = 22.0;
/// A tile: a picture `tall` high (`draw` fills it) over its name.
fn tile(ui: &mut Ui, words: &str, tall: f32, on: bool, draw: impl FnOnce(&mut Ui, &Response)) -> Response { tile_of(ui, words, 2, tall, on, draw) }
fn tile_of(ui: &mut Ui, words: &str, lines: u32, tall: f32, on: bool, draw: impl FnOnce(&mut Ui, &Response)) -> Response {
    let (accent, ink, quiet) = (ui.theme.accent, ui.theme.text, ui.theme.text2);
    let (fill, over) = (ui.theme.choice_fill, ui.theme.ghost_hover);
    let r = ui.sensed_col(lay().wide().gap(3.0).radius(12.0), Sense::DRAG | Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        ui.stack(lay().h(tall).radius(12.0).clip().bg(fill.mix(over, h)), |ui| {
            draw(ui, r);
            if on || h > 0.0 { ui.canvas(lay().over(), Sense::NONE, |p, _| { let b = p.rect(); if on { p.stroke(b, 12.0, 2.0, accent); } else { p.stroke(b, 12.0, 1.0, ink.fade(0.25 * h)); } }); }
        });
        if !words.is_empty() { 
            let (long, room) = (ui.measure(Text::new(words).size(11.0)).x, r.rect.w);
            let size = if lines > 1 && !words.contains(' ') && room > 20.0 && long > room { (11.0 * room / long).max(8.5) } else { 11.0 };
            ui.text(Text::new(words).size(size).line_height(if lines > 1 { 13.0 } else { 16.0 }).lines(lines).color(if on { ink } else { quiet.mix(ink, h) }).center());
        }
    });
    if !words.is_empty() { ui.name(r.id, words, Role::Button); }
    r
}
/// A tile that is only an icon.
fn icon_tile(ui: &mut Ui, icon: &str, words: &str, on: bool) -> Response {
    let (ink, accent, lit) = (ui.theme.text, ui.theme.accent_text, ui.theme.accent_chosen);
    let r = tile(ui, words, 44.0, on, |ui, _| {
        if on { ui.canvas(lay().over(), Sense::NONE, |p, _| { let b = p.rect(); p.fill(b, 12.0, lit); }); }
        ui.canvas(lay().fill(), Sense::NONE, |p, _| { let b = Rect::around(p.rect().center(), 20.0, 20.0); p.icon(icon, b, if on { accent } else { ink }); });
    });
    r
}
/// Pressed or dragged: what every tile of the library does.
fn acts(ui: &mut Ui, st: &mut EditorState, r: &Response, words: &str, what: impl Fn() -> Drag) {
    ui.drag(r, words, &what);
    if r.clicked { press(st, what()); }
}
