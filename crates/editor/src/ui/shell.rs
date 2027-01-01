//! The editor's window, a stage: the clip's own light fills it, the picture stands in the middle, and what works on it floats round it:
//! the library and the properties at its sides only while they are wanted, the tools under it, the timeline on a card at the bottom.
use super::state::{EditorState, Job, Mode};
use super::*;
use crate::export::About;
use crate::files;
use rune_core::edit::{Drafts, Project};
use rune_core::text::{count, t, tf};
use rune_media::{Extension, Gpu, missing_extension};
use rune_uikit::{Align, Button, Cmd, Fill, Id, Justify, Kind, Lay, Question, Response, Role, Sense, Side, Text, Theme, lay};
use std::sync::Arc;

struct Opened { gpu: Option<Arc<Gpu>>, project: Project, about: About, draft: Option<Project> }
enum Now { Opening(Job<Result<Opened, (String, Option<Extension>)>>), Ready(Box<EditorState>), Failed(Option<Extension>) }
pub struct Editor { clip: PathBuf, settings: Settings, waker: Waker, go_on: bool, now: Now, front: bool, was_full: bool, moved: f64, at: rune_uikit::Vec2 }

impl Editor {
    pub fn open(clip: &Path, host: Host) -> Editor {
        let file = clip.to_path_buf();
        let job = Job::run(&host.waker, move || {
            let gpu = Gpu::new(None).map_err(|e| (e.to_string(), None))?;
            let (mut project, about) = files::open(&gpu, &file).map_err(|e| (e.to_string(), None))?;
            // Without its pictures there is nothing to edit.
            if let Some(m) = about.codec.and_then(missing_extension) { return Err((format!("no decoder for {}", m.codec), Some(m))); }
            let camera = rune_core::library::camera_of(&file);
            if let Some(f) = project.frame.as_mut() { f.camera = camera.is_file().then(|| camera.to_string_lossy().into_owned()); }
            let draft = Drafts::standard().load(&file, project.duration()).filter(|d| *d != Project { pointer: None, ..project.clone() });
            Ok(Opened { gpu: Some(gpu), project, about, draft })
        });
        Editor::with(clip, host, Now::Opening(job))
    }
    fn with(clip: &Path, host: Host, now: Now) -> Editor {
        Editor { clip: clip.into(), settings: host.settings, waker: host.waker, go_on: host.go_on, now, front: true, was_full: false, moved: 0., at: rune_uikit::Vec2::ZERO }
    }
    /// One that is open already, on made-up media.
    #[cfg(debug_assertions)]
    pub fn on(st: EditorState) -> Editor {
        let host = Host { waker: st.waker.clone(), settings: st.settings.clone(), go_on: false };
        Editor::with(&st.clip.clone(), host, Now::Ready(Box::new(st)))
    }
    #[cfg(debug_assertions)]
    pub fn state(&mut self) -> &mut EditorState { match &mut self.now { Now::Ready(s) => s, _ => unreachable!("only a demo asks") } }
}

impl View for Editor {
    fn show(&mut self, ui: &mut Ui) -> Vec<Out> {
        if let Now::Opening(j) = &mut self.now {
            match j.take() {
                Some(Ok(o)) => {
                    let mut st = EditorState::new(&self.clip, o.project, o.about, self.settings.clone(), self.waker.clone(), o.gpu);
                    match o.draft { Some(d) if self.go_on => st.go_on(d), d => { st.ask_draft = d.is_some(); st.draft = d; } }
                    self.now = Now::Ready(Box::new(st));
                }
                Some(Err((e, m))) => { rune_core::warn!("the editor could not open {}: {e}", self.clip.display()); self.now = Now::Failed(m); }
                None => if j.over() { self.now = Now::Failed(None); },
            }
        }
        // Even and dark: colours are judged here.
        let bg = ui.theme.bg;
        let mut outs = vec![];
        let (front, clip) = (self.front, self.clip.clone());
        match &mut self.now {
            Now::Ready(st) => {
                st.tick(ui);
                library::tick(ui, st);
                transport::tick(st);
                let ours = front && !covered(st);
                if ours { keys::first(ui, st); }
                if st.full != self.was_full { self.was_full = st.full; ui.command(Cmd::Fullscreen(st.full)); }
                if st.full {
                    if ui.window().hwnd != 0 { let p = pointer(ui); if p != self.at { (self.at, self.moved) = (p, ui.time()); } }
                    full(ui, st, ui.time() - self.moved);
                } else {
                    let loud = quieted(ui);
                    // The clip is there, or the other editor was asked for: it comes in, and does not jump.
                    let soft = ui.anim_from(Id::new(("editor-in", st.memory.mode as u8)), 0., 1., 240.);
                    ui.stack(lay().fill().bg(bg), |ui| {
                        light(ui, st);
                        ui.col(lay().over().fade(soft), |ui| match st.memory.mode {
                            Mode::Simple => ui.stack(lay().grow().wide(), |ui| {
                                ui.col(lay().over(), |ui| simple_body(ui, st, &loud));
                                ui.col(lay().float(Align::Stretch, Align::Start), |ui| { head(ui, st, &loud); if st.ask_draft { draft(ui, st); } });
                            }),
                            Mode::Advanced => { head(ui, st, &loud); if st.ask_draft { draft(ui, st); } advanced_body(ui, st, &loud); }
                        });
                    });
                    ui.theme = loud;
                }
                over(ui, st);
                if ours { keys::run(ui, st); }
                st.end_frame(ui);
                outs.append(&mut st.outs);
            }
            now => {
                let failed = if let Now::Failed(m) = now { Some(*m) } else { None };
                let mut back = false;
                ui.col(lay().fill().bg(bg), |ui| {
                    ui.row(lay().h(56.).pads(12., 0., 0., 0.).gap(10.).drag_window(), |ui| {
                        back = Button::new(&t("editor.back")).icon("arrow-left").kind(Kind::Ghost).small().show(ui).clicked;
                        ui.text(Text::new(clip.file_stem().unwrap_or_default().to_string_lossy()).size(14.).semi());
                        ui.spacer();
                        ui.caption_buttons();
                    });
                    ui.col(lay().grow().center(), |ui| if let Some(m) = failed {
                        match m {
                            Some(m) => ui.empty("file-video", &t("viewer.cantPlay"), &tf("viewer.needsCodec", &[m.codec]), |ui| if ui.primary(&t("viewer.getCodec")).clicked { rune_win::open(m.store); }),
                            None => ui.empty("file-video", &t("viewer.cantPlay"), "", |_| {}),
                        };
                    } else {
                        // Quick most times: the wheel comes only when it is not.
                        let accent = ui.theme.accent_text;
                        let k = ui.anim_from(Id::new("editor-opening"), 0., 1., 700.);
                        ui.row(lay().fade((k - 0.6).max(0.) * 2.5), |ui| { ui.spinner(34., accent); });
                    });
                });
                if back || ui.take_key(rune_uikit::vk::ESCAPE, rune_uikit::Mods::NONE) { outs.push(Out::Close); }
            }
        }
        outs
    }
    fn closing(&mut self, _ui: &mut Ui) -> bool {
        let Now::Ready(st) = &mut self.now else { return true };
        if st.export.busy() { return false; } // the file is being written: its card shows how far it is, and Cancel
        captions::cancel(st);
        // Nothing to ask: the draft is written, and offered when the clip is opened again.
        st.finish();
        true
    }
    fn front(&mut self, yes: bool) {
        if self.front && !yes && let Now::Ready(st) = &mut self.now { st.pause(); }
        self.front = yes;
    }
}
impl Drop for Editor {
    fn drop(&mut self) { if let Now::Ready(st) = &mut self.now { st.finish(); } }
}
/// The panes' controls are in a calm blue, not in the accent: that is for the playhead, what is chosen on the timeline, and Export.
/// Gives the theme as it was.
pub(super) fn quieted(ui: &mut Ui) -> Theme {
    let t = ui.theme.clone();
    let (ink, bg) = (t.text.over(t.bg), t.bg);
    let calm = t.text2.over(bg).mix(bg, 0.12);
    // A custom theme's own shade for it is faint beside a resting tile.
    let plate = if t.sky { t.timeline_chosen } else { t.timeline_chosen.mix(ink, 0.12) };
    ui.theme = Theme {
        accent: calm, accent_hover: calm.mix(ink, 0.35), accent_pressed: calm.mix(bg, 0.2), on_accent: if t.light { rune_uikit::Color::WHITE } else { t.player },
        accent_text: ink, accent_soft: plate.fade(0.55), accent_chosen: plate, ..t.clone()
    };
    t
}
/// The same in another theme for a while: the timeline and Export keep the accent.
pub(super) fn themed<R>(ui: &mut Ui, t: &Theme, f: impl FnOnce(&mut Ui) -> R) -> R {
    let was = std::mem::replace(&mut ui.theme, t.clone());
    let r = f(ui);
    ui.theme = was;
    r
}
fn pointer(ui: &mut Ui) -> rune_uikit::Vec2 { let id = Id::new("editor-pointer"); ui.respond(id, Sense::MOVE).pointer }

/// A question or a card is open: the keys are its own.
fn covered(st: &EditorState) -> bool { st.show_keys || st.ask_leave || st.ask_reset || st.export.open() || st.captions.open }

fn leave(st: &mut EditorState) {
    if st.export.busy() { return; }
    text_edit::stop(st);
    if st.nothing_to_keep() || !st.history.can_undo() || st.is_exported() { st.outs.push(Out::Close); } else { st.ask_leave = true; }
}

// ---------------------------------------------------------------- the strip on top

const HEAD: f32 = 52.;
/// The clip's name with the editor it is in, at the start; undoing and the like at the end. No strip: they stand on the stage.
fn head(ui: &mut Ui, st: &mut EditorState, loud: &Theme) {
    let wide = ui.size().x;
    ui.row(lay().h(HEAD).pads(10., 0., 12., 0.).gap(4.).drag_window(), |ui| {
        let back = t("editor.back");
        if ui.icon_toggle("arrow-left", &back, 36., false).tip(ui, back.clone()).clicked { leave(st); }
        ui.row(lay().grow().min_w(0.).gap(10.).pads(4., 0., 8., 0.), |ui| {
            // As wide as what floats beside the picture may be.
            ui.col(lay().fit_w().max_w((wide * 0.12).clamp(96., 260.)).gap(1.), |ui| {
                ui.text(Text::new(st.clip.file_stem().unwrap_or_default().to_string_lossy()).size(13.5).semi());
                ui.text(Text::new(rune_core::text::ltr(&facts(st))).size(11.5).muted());
            });
            looks(ui, st);
        });
        let small = |ui: &mut Ui, icon: &str, name: &str, keys: &str, on: bool| { let n = t(name); ui.enabled(on, |ui| ui.key(icon, |ui| ui.icon_toggle(icon, &n, 34., false).tip(ui, if keys.is_empty() { n.clone() } else { format!("{n} · {}", rune_core::text::ltr(keys)) }))).clicked };
        // They stand in the order of time, whatever the language.
        if small(ui, "arrow-counter-clockwise", "editor.undo", "Ctrl+Z", st.history.can_undo()) { st.undo(); }
        if small(ui, "arrow-clockwise", "editor.redo", "Ctrl+Y", st.history.can_redo()) { st.redo(); }
        if small(ui, "arrows-counter-clockwise", "editor.resetTip", "", !st.p().is_unchanged()) { st.ask_reset = true; }
        if wide >= 1000. && small(ui, "keyboard", "editor.shortcuts", "?", true) { st.show_keys = true; }
        // Simple has it at the end of the timeline.
        if st.memory.mode == Mode::Advanced || st.is_picture() {
            ui.space(8.);
            if themed(ui, loud, |ui| Button::new(&save_words(st)).primary().icon("export").show(ui)).marked(ui, "#export").clicked { export::open(st); }
        }
        ui.caption_buttons();
    });
}
fn save_words(st: &EditorState) -> String { t(if st.is_picture() { "editor.save" } else { "export.button" }) }
/// An edit from before is there: a strip under the head asks whether to go on with it.
fn draft(ui: &mut Ui, st: &mut EditorState) {
    let l = card(ui, lay().h(46.).pads(18., 0., 8., 0.).gap(10.).fit_w());
    ui.row(lay().wide().justify(Justify::Center).pads(0., 0., 0., 6.), |ui| ui.row(l, |ui| {
        let c = ui.theme.text2;
        ui.icon("clock-counter-clockwise", 17., c);
        ui.text(Text::new(t("editor.draft.ask")).size(13.).medium());
        if Button::new(&t("editor.draft.continue")).primary().small().show(ui).clicked { st.take_draft(); }
        if Button::new(&t("editor.draft.drop")).small().show(ui).clicked { st.refuse_draft(); }
    }));
}
/// Which editor it is; a press offers the other.
fn looks(ui: &mut Ui, st: &mut EditorState) {
    let of = |m: Mode| match m { Mode::Simple => ("magic-wand", "editor.look.simple"), Mode::Advanced => ("stack", "editor.look.advanced") };
    let (icon, name) = of(st.memory.mode);
    let id = Id::new("editor-which");
    let mut open = *ui.state::<bool>(id);
    let r = ui.sensed_row(lay().fit_w().h(32.).pads(11., 0., 9., 0.).gap(6.).radius(16.).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered || open);
        let (bg, line, ink) = (timeline::card(&ui.theme).mix(ui.theme.card_hover, h), ui.theme.stroke, ui.theme.text2.mix(ui.theme.text, h));
        ui.under(|p| { let b = p.rect(); p.fill(b, 16., bg); p.stroke(b, 16., 1., line); });
        ui.icon(icon, 15., ink);
        ui.text(Text::new(t(name)).size(12.5).medium().color(ink));
        ui.icon("caret-down", 11., ink);
    });
    ui.name(r.id, &t(name), Role::Button);
    ui.mark(r.id, "#mode");
    if r.clicked { open = !open; }
    let mut to = None;
    ui.menu(&r, &mut open, Side::Below, |m| for mode in [Mode::Simple, Mode::Advanced] { let (icon, name) = of(mode); if m.item(icon, &t(name)) { to = Some(mode); } });
    *ui.state::<bool>(id) = open;
    if let Some(m) = to { st.set_mode(m); }
}
/// "1080p · 60 fps · 0:06".
fn facts(st: &EditorState) -> String {
    let p = st.p();
    let (w, h) = p.size();
    if p.is_picture() { return format!("{w} × {h}"); }
    let f = rune_core::edit::fraction(p.fps());
    format!("{}p · {} {} · {}", w.min(h), (f.0 as f64 / f.1 as f64 * 100.).round() / 100., t("unit.fps"), names::clock(p.output(), false))
}

// ---------------------------------------------------------------- the two looks

/// The room round the floating cards.
fn margin(ui: &Ui) -> f32 { if ui.size().y < 640. || ui.size().x < 940. { 6. } else { 12. } }
/// What floats over the stage: a card of its own.
fn card(ui: &Ui, l: Lay) -> Lay { l.bg(timeline::card(&ui.theme)).radius(18.).stroke(ui.theme.stroke, 1.).clip() }
/// A card that comes in from the side it stands at.
fn from_side(ui: &mut Ui, name: &str, l: Lay, end: bool) -> Lay {
    let k = ui.anim_from(Id::new(("editor-card", name)), 0., 1., 180.);
    let way = if end != ui.rtl() { 1. } else { -1. };
    l.fade(k).shift(way * 14. * (1. - k), 0.)
}
/// The clip's own light behind everything: a small picture of the part it stands in, far out of focus and dark. While it plays it stays as it is.
fn light(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    if !st.playing || st.light.is_none() {
        let i = p.part_playing(st.playhead).unwrap_or(0);
        if let Some(src) = p.file_of(i).and_then(|(n, _)| p.sources.get(n)) {
            // The key picture near the part's beginning: read once for a part, and with the timeline's own reader.
            let at = if src.still { 0. } else { p.parts[i].start.floor() };
            let id = Id::new((&src.file, at as i64)).0;
            if st.light.as_ref().is_none_or(|l| l.0 != id) && let Some(i) = st.pictures.frame(&src.file, at, 96, false).and_then(|i| i.soft(9)) { st.light = Some((id, i)); }
        }
    }
    let bg = ui.theme.bg;
    let seen = st.light.clone();
    ui.canvas(lay().over(), Sense::NONE, |q, _| if let Some((id, i)) = seen {
        let r = q.rect();
        q.kept(Id::new((id, bg.0)).0, r, |q| {
            q.covered(&i, r, 0., 1.);
            q.fill(r, 0., Fill::down(bg.fade(0.8), bg.fade(0.58)));
        });
    });
}

fn simple_body(ui: &mut Ui, st: &mut EditorState, loud: &Theme) {
    let (size, m) = (ui.size(), margin(ui));
    let clip = !st.is_picture();
    let bow = simple::bow(ui, st);
    // As tall as what it holds: the picture has the rest.
    let want = if !clip { 0. } else { (if size.y < 640. { 120. } else { st.timeline.simple_height() } + 40. + 6.).max(128.) };
    let tall = ui.anim(Id::new("editor-low"), want, 180.);
    let sheet = simple::has_sheet(st);
    // The name and the buttons stand beside the picture where it leaves them room, else over it.
    let picture = (size.y - bow.tall - want - m) * st.p().aspect() as f32;
    let head = if sheet || (size.x - picture) / 2. < 36. + 14. + 112. + (size.x * 0.12).clamp(96., 260.) { HEAD } else { 6. };
    let head = ui.anim(Id::new("editor-head"), head, 180.);
    ui.row(lay().grow().align(Align::Stretch).pads(m, 0., m, 0.).gap(m), |ui| {
        ui.stack(lay().grow().tall().pads(0., head, 0., 0.), |ui| { viewer::show(ui, st, false); voice::show(ui, st); });
        if sheet {
            let wide = if size.x >= 1500. { 420. } else if size.x >= 1100. { 372. } else { 316. };
            ui.col(lay().w(wide).tall().pads(0., HEAD, 0., 0.), |ui| {
                let l = card(ui, lay().wide().grow());
                let l = from_side(ui, "sheet", l, true);
                ui.col(l, |ui| simple::sheet(ui, st));
            });
        }
    });
    ui.row(lay().wide().justify(Justify::Center).pads(0., 2., 0., if clip { 4. } else { m }), |ui| { ui.mark_here("#tools"); themed(ui, loud, |ui| simple::tools(ui, st, &bow)) });
    if !clip { return; }
    let l = card(ui, lay().h(tall));
    ui.col(lay().pads(m, 0., m, m), |ui| ui.row(l.align(Align::Stretch), |ui| {
        ui.mark_here("#line");
        let big = if size.x >= 1000. { 64. } else { 52. };
        ui.col(lay().w(big + 32.).tall().center().gap(8.), |ui| {
            if themed(ui, loud, |ui| transport::play(ui, st.playing, big)).clicked { st.toggle_play(); }
            ui.text(Text::new(names::clock(st.playhead, true)).size(12.5).semi().mono().ltr());
        });
        ui.col(lay().grow().tall().min_w(0.), |ui| {
            ui.row(lay().h(38.).pads(6., 0., 6., 0.).gap(8.), |ui| {
                let p = st.p();
                ui.row(lay().weight(1.).gap(8.), |ui| if size.x >= 1000. {
                    ui.text(Text::new(count("editor.simple.parts", p.parts.len() as u64)).size(12.5).semi());
                    if p.parts.len() > 1 && st.chosen.parts.len() < p.parts.len() && size.x >= 1240. && Button::new(&t("editor.selectAllParts")).small().show(ui).clicked { st.choose_all_parts(); }
                });
                transport::side(ui, st, size.x / 2.5);
                ui.row(lay().weight(1.).gap(6.).justify(Justify::End), |ui| transport::zoom(ui, st));
            });
            ui.row(lay().grow().pads(0., 0., 0., 6.), |ui| themed(ui, loud, |ui| timeline::show(ui, st)));
        });
        ui.col(lay().w(big + 32.).tall().center().gap(8.), |ui| {
            let words = save_words(st);
            if themed(ui, loud, |ui| save_ring(ui, &words, big)).marked(ui, "#export").clicked { export::open(st); }
            ui.text(Text::new(words.as_str()).size(12.).semi().center().lines(2));
        });
    }));
}
/// Saving is the first page's ring again: a disc of light in a ring.
fn save_ring(ui: &mut Ui, words: &str, size: f32) -> Response {
    let r = ui.canvas(lay().size(size, size), Sense::CLICK | Sense::FOCUS, |p, r| {
        let k = p.anim(r.id.with("h"), r.hovered as u8 as f32, 120.);
        let (gold, over, ink) = (p.theme().accent, p.theme().accent_hover, p.theme().on_accent);
        let (c, z) = (p.rect().center(), size / 2.);
        p.ring(c, z - 1.5, 2., gold);
        p.circle(c, z - 6. + k - if r.down { 1.5 } else { 0. }, gold.mix(over, k));
        p.icon("export", rune_uikit::Rect::around(c, size * 0.38, size * 0.38), ink);
    });
    ui.name(r.id, words, Role::Button);
    r
}

/// Something is chosen, or a tool is held that has choices of its own: its properties show. Those of the whole clip, only when they are asked for.
fn has_properties(st: &EditorState) -> bool { st.memory.about || !matches!(st.page(), Page::Facts | Page::Clip) }

fn advanced_body(ui: &mut Ui, st: &mut EditorState, loud: &Theme) {
    let (size, m) = (ui.size(), margin(ui));
    let clip = !st.is_picture();
    let full = size.x >= 1600. && size.y >= 900.;
    let small = size.x < 1180.;
    let props = has_properties(st);
    // Room for one of them only: the properties go first.
    let library = st.memory.drawer && !(props && size.x < 940.);
    let own = |v: f32, or: f32, least: f32, most: f32| if v > 0. { v.clamp(least, most.max(least)) } else { or.clamp(least, most.max(least)) };
    let tallest = size.y - 57. - 56. - 230.;
    let most = (size.x - 340.) / 2.;
    let mut right = own(st.memory.inspector, if full { 340. } else if small { 268. } else { 304. }, 260., most.min(520.));
    let mut left = own(st.memory.library, if full { 372. } else if small { 280. } else { 320. }, 276., most.min(560.));
    let mut low = own(st.memory.timeline, if full { 340. } else if size.y >= 800. { 290. } else { 236. }, 170., tallest);
    let was = (left, right, low);
    let mut dragging = false;
    let mut held = |r: Response, ui: &mut Ui, name: &str, v: &mut f32| { dragging |= r.dragged; if r.double_clicked { *v = 0.; } ui.tip(&r, t(name)); };
    ui.row(lay().grow().align(Align::Stretch).pads(m, 0., m, 0.), |ui| {
        if library {
            let l = card(ui, lay().w(left).tall());
            let l = from_side(ui, "library", l, false);
            ui.col(l, |ui| library::show(ui, st));
            let r = ui.splitter(&mut left, 276., most.min(560.), false);
            held(r, ui, "editor.divider.library", &mut left);
        }
        if !clip { let l = card(ui, lay().w(210.).tall()); ui.col(l, |ui| timeline::layers(ui, st)); ui.space(m); }
        ui.stack(lay().grow().tall(), |ui| { viewer::show(ui, st, false); voice::show(ui, st); });
        if props {
            let r = ui.splitter(&mut right, 260., most.min(520.), true);
            held(r, ui, "editor.divider.panel", &mut right);
            let l = card(ui, lay().w(right).tall());
            let l = from_side(ui, "properties", l, true);
            ui.col(l, |ui| inspector::show(ui, st));
        }
    });
    // The tools under the picture, what frames it at one side.
    let beside = size.x >= 1100.;
    ui.row(lay().h(56.).pads(m + 2., 0., m + 2., 0.).gap(8.), |ui| {
        ui.mark_here("#tools");
        if clip { ui.row(if beside { lay().weight(1.).gap(8.) } else { lay().fit_w().gap(8.) }, |ui| viewer::shape(ui, st)); if !beside { ui.spacer(); } } else { ui.spacer(); }
        library::dock(ui, st);
        if beside { ui.row(lay().weight(1.), |_| {}); }
    });
    if clip {
        // Its upper edge makes it taller.
        let r = ui.splitter(&mut low, 170., tallest, true);
        held(r, ui, "editor.divider.timeline", &mut low);
        let l = card(ui, lay().h(low));
        ui.col(lay().pads(m, 0., m, m), |ui| ui.col(l, |ui| {
            ui.mark_here("#line");
            transport::tools(ui, st, size.x - 2. * m);
            ui.divider();
            ui.row(lay().grow().pads(0., 0., 0., 10.), |ui| themed(ui, loud, |ui| timeline::show(ui, st)));
        }));
    }
    *ui.state::<bool>(Id::new("editor-pane")) = dragging;
    let m = &mut st.memory;
    if left != was.0 { m.library = left; }
    if right != was.1 { m.inspector = right; }
    if low != was.2 { m.timeline = low; }
}

/// The picture alone on the whole screen; its bar comes with the pointer and goes when it rests.
fn full(ui: &mut Ui, st: &mut EditorState, rested: f64) {
    let show = rested < 2.5 || !st.playing;
    let k = ui.fade(Id::new("editor-full-bar"), show);
    if show && st.playing { ui.repaint_after(((2.5 - rested) * 1000.) as u32 + 20); }
    if !show { ui.cursor(rune_uikit::Cursor::Hidden); }
    let bar = ui.theme.floating_bar;
    // On the black round the picture every theme's words are light.
    let was = std::mem::replace(&mut ui.theme, Theme::own());
    quieted(ui);
    ui.stack(lay().fill(), |ui| {
        viewer::show(ui, st, true);
        if k > 0. { ui.row(lay().float(Align::Center, Align::End).pads(0., 0., 0., 28.), |ui| ui.row(lay().h(56.).pad_xy(18., 0.).radius(28.).bg(bar).fade(k).center(), |ui| transport::bar(ui, st, f32::MAX))); }
    });
    ui.theme = was;
}

// ---------------------------------------------------------------- what lies over it

fn over(ui: &mut Ui, st: &mut EditorState) {
    captions::show(ui, st);
    export::show(ui, st);
    keys::sheet(ui, st);
    let (mut a, mut b) = (st.ask_leave, st.ask_reset);
    // A draft on offer is never written over: then what is new would be lost.
    let kept = st.draft.is_none();
    if ui.ask(&mut a, Question { title: &t("editor.discard.title"), text: &t(if kept { "editor.leave.kept" } else { "editor.discard.body" }), yes: &t("editor.discard.yes"), no: &t("editor.discard.no"), danger: !kept }) {
        st.finish();
        st.outs.push(Out::Close);
    }
    if ui.ask(&mut b, Question { title: &t("editor.reset.title"), text: &t("editor.reset.body"), yes: &t("editor.reset.yes"), no: &t("editor.reset.no"), danger: true }) { st.reset(); }
    (st.ask_leave, st.ask_reset) = (a, b);
}
