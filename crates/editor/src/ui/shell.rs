//! The editor's window: the strip on top, the picture, the panes of the look it is in, and what lies over them.
use super::state::{EditorState, Job, Mode};
use super::*;
use crate::export::About;
use crate::files;
use rune_core::edit::{Drafts, Project};
use rune_core::text::{count, t, tf};
use rune_media::{Extension, Gpu, missing_extension};
use rune_uikit::{Align, Button, Cmd, Id, Kind, Lay, Question, Response, Role, Sense, Text, Theme, lay};
use std::sync::Arc;

struct Opened { gpu: Option<Arc<Gpu>>, project: Project, about: About, draft: Option<Project> }
enum Now { Opening(Job<Result<Opened, (String, Option<Extension>)>>), Ready(Box<EditorState>), Failed(Option<Extension>) }
pub struct Editor { clip: PathBuf, settings: Settings, waker: Waker, now: Now, front: bool, was_full: bool, moved: f64, at: rune_uikit::Vec2 }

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
        Editor { clip: clip.into(), settings: host.settings, waker: host.waker, now, front: true, was_full: false, moved: 0., at: rune_uikit::Vec2::ZERO }
    }
    /// One that is open already, on made-up media.
    #[cfg(debug_assertions)]
    pub fn on(st: EditorState) -> Editor {
        let host = Host { waker: st.waker.clone(), settings: st.settings.clone() };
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
                    st.ask_draft = o.draft.is_some();
                    st.draft = o.draft;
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
                    ui.col(lay().fill().bg(bg), |ui| {
                        head(ui, st, &loud);
                        ui.divider();
                        if st.ask_draft { draft(ui, st); }
                        match st.memory.mode { Mode::Simple => simple_body(ui, st, &loud), Mode::Advanced => advanced_body(ui, st, &loud) }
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

fn head(ui: &mut Ui, st: &mut EditorState, loud: &Theme) {
    let wide = ui.size().x;
    ui.row(lay().h(56.).pads(10., 0., 0., 0.).gap(4.).drag_window(), |ui| {
        let back = t("editor.back");
        let room = wide >= 1180.;
        if if room { Button::new(&back).icon("arrow-left").kind(Kind::Ghost).show(ui) } else { ui.icon_toggle("arrow-left", &back, 36., false).tip(ui, back.clone()) }.clicked { leave(st); }
        ui.col(lay().grow().min_w(0.).gap(1.).pads(4., 0., 8., 0.), |ui| {
            ui.text(Text::new(st.clip.file_stem().unwrap_or_default().to_string_lossy()).size(14.).semi());
            ui.text(Text::new(rune_core::text::ltr(&facts(st))).size(12.).muted());
        });
        looks(ui, st, wide >= 900.);
        ui.space(6.);
        let small = |ui: &mut Ui, icon: &str, name: &str, keys: &str, on: bool| { let n = t(name); ui.enabled(on, |ui| ui.key(icon, |ui| ui.icon_toggle(icon, &n, 34., false).tip(ui, if keys.is_empty() { n.clone() } else { format!("{n} · {}", rune_core::text::ltr(keys)) }))).clicked };
        // They stand in the order of time, whatever the language.
        if small(ui, "arrow-counter-clockwise", "editor.undo", "Ctrl+Z", st.history.can_undo()) { st.undo(); }
        if small(ui, "arrow-clockwise", "editor.redo", "Ctrl+Y", st.history.can_redo()) { st.redo(); }
        if room && small(ui, "keyboard", "editor.shortcuts", "?", true) { st.show_keys = true; }
        if small(ui, "arrows-counter-clockwise", "editor.resetTip", "", !st.p().is_unchanged()) { st.ask_reset = true; }
        ui.space(8.);
        if themed(ui, loud, |ui| Button::new(&t(if st.is_picture() { "editor.save" } else { "export.button" })).primary().large().icon("export").show(ui)).clicked { export::open(st); }
        ui.space(10.);
        ui.caption_buttons();
    });
}
/// An edit from before is there: a strip under the head asks whether to go on with it.
fn draft(ui: &mut Ui, st: &mut EditorState) {
    let bg = ui.theme.timeline_card;
    ui.row(lay().h(46.).pad_xy(16., 0.).gap(10.).center().bg(bg), |ui| {
        let c = ui.theme.text2;
        ui.icon("clock-counter-clockwise", 17., c);
        ui.text(Text::new(t("editor.draft.ask")).size(13.).medium());
        if Button::new(&t("editor.draft.continue")).primary().small().show(ui).clicked { st.take_draft(); }
        if Button::new(&t("editor.draft.drop")).small().show(ui).clicked { st.refuse_draft(); }
    });
    ui.divider();
}
/// Simple or Advanced: words side by side, the one that shows on a plate.
fn looks(ui: &mut Ui, st: &mut EditorState, words: bool) {
    let track = ui.theme.field;
    ui.row(lay().fit_w().h(38.).pad(3.).gap(2.).radius(12.).bg(track), |ui| for (mode, icon, name) in [(Mode::Simple, "magic-wand", "editor.look.simple"), (Mode::Advanced, "stack", "editor.look.advanced")] {
        let (name, on) = (t(name), st.memory.mode == mode);
        let r = ui.key(icon, |ui| ui.sensed_row(lay().fit_w().tall().gap(7.).pad_xy(12., 0.).center().radius(9.), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let (h, k) = (ui.fade(r.id.with("h"), r.hovered), ui.fade(r.id.with("on"), on));
            let (plate, ink) = (ui.theme.accent_chosen, ui.theme.text2.mix(ui.theme.text, h.max(k)));
            ui.under(|p| { let b = p.rect(); p.fill(b, 9., plate.fade(k)); });
            ui.icon(icon, 17., ink);
            if words { ui.text(Text::new(name.as_str()).size(13.).medium().color(ink)); }
        }));
        ui.name(r.id, &name, Role::Choice);
        if !words { ui.tip(&r, name); }
        if r.clicked { st.set_mode(mode); }
    });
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

/// A part of the window: its own fill, parted from the others by thin lines only.
fn pane(ui: &Ui, l: Lay) -> Lay { l.bg(ui.theme.panel).clip() }
/// The line between two panes, and the handle on it that makes one of them bigger. `across`: they lie one over the other.
fn split(ui: &mut Ui, across: bool, size: &mut f32, least: f32, most: f32, after: bool) -> Response {
    let line = ui.theme.stroke;
    ui.stack(if across { lay().h(9.).wide() } else { lay().w(9.).tall() }, |ui| {
        ui.canvas(lay().over(), Sense::NONE, |p, _| { let b = p.rect(); let c = b.center(); p.fill(if across { rune_uikit::rect(0., c.y - 0.5, b.w, 1.) } else { rune_uikit::rect(c.x - 0.5, 0., 1., b.h) }, 0., line); });
        if across { ui.col(lay().over(), |ui| ui.splitter(size, least, most, after)) } else { ui.row(lay().over(), |ui| ui.splitter(size, least, most, after)) }
    })
}

fn simple_body(ui: &mut Ui, st: &mut EditorState, loud: &Theme) {
    let size = ui.size();
    let picture = st.is_picture();
    let dark = ui.theme.player;
    ui.row(lay().grow().bg(dark).align(Align::Stretch), |ui| {
        ui.stack(lay().grow().tall(), |ui| {
            ui.col(lay().over().pad(12.), |ui| ui.stack(lay().grow(), |ui| { viewer::show(ui, st, false); voice::show(ui, st); }));
        });
        let open = simple::has_sheet(st);
        let wide = if size.x >= 1500. { 420. } else if size.x >= 1100. { 372. } else { 316. };
        let w = ui.anim(Id::new("editor-sheet"), if open { wide } else { 0. }, 180.);
        if w > 1. { let (l, bg) = (pane(ui, lay().w(wide).tall()), ui.theme.bg); ui.row(lay().w(w).tall().bg(bg).clip(), |ui| ui.row(l, |ui| { ui.divider(); ui.col(lay().grow().tall(), |ui| if open { simple::sheet(ui, st) }); })); }
    });
    simple::row(ui, st);
    if picture { return; }
    ui.divider();
    // As tall as what it holds: the picture has the rest.
    let want = if size.y < 640. { 150. } else { st.timeline.simple_height() } + 46. + 6.;
    let tall = ui.anim(Id::new("editor-low"), want, 180.);
    let l = pane(ui, lay().h(tall));
    ui.col(l, |ui| {
        ui.row(lay().h(46.).pads(16., 0., 12., 0.).gap(8.), |ui| {
            let quiet = ui.theme.text2;
            let p = st.p();
            ui.row(lay().weight(1.).gap(8.), |ui| {
                if size.x < 900. { return; }
                ui.icon("film-strip", 15., quiet);
                ui.text(Text::new(count("editor.simple.parts", p.parts.len() as u64)).size(13.).semi());
                let hint = if !st.chosen.parts.is_empty() && st.tile.is_none() { "editor.simple.pickTool" } else { "editor.simple.tapPart" };
                if size.x >= 1180. { ui.text_in(Text::new(format!("· {}", t(hint))).size(12.5).muted(), lay().grow()); }
            });
            transport::bar(ui, st, size.x / 2. + 10.);
            ui.row(lay().weight(1.).gap(6.).justify(rune_uikit::Justify::End), |ui| {
                if p.parts.len() > 1 && st.chosen.parts.len() < p.parts.len() && size.x >= 1240. && Button::new(&t("editor.selectAllParts")).small().show(ui).clicked { st.choose_all_parts(); }
                transport::zoom(ui, st);
            });
        });
        ui.row(lay().grow().pads(6., 0., 6., 6.), |ui| themed(ui, loud, |ui| timeline::show(ui, st)));
    });
}

fn advanced_body(ui: &mut Ui, st: &mut EditorState, loud: &Theme) {
    let size = ui.size();
    let clip = !st.is_picture();
    let full = size.x >= 1600. && size.y >= 900.;
    let small = size.x < 1180.;
    // Room for one of them only: what is chosen has its properties there, else the library.
    let one = size.x < 940.;
    let props = !one || !(st.chosen.parts.is_empty() && st.chosen.items.is_empty());
    let own = |v: f32, or: f32, least: f32, most: f32| if v > 0. { v.clamp(least, most.max(least)) } else { or.clamp(least, most.max(least)) };
    // The picture keeps its room: the panes give way first.
    let room = size.x - 2. * 9.;
    let tallest = size.y - 57. - 260.;
    let mut right = own(st.memory.inspector, if full { 348. } else if small { 268. } else { 304. }, 260., (room - 660.).min(520.));
    let mut left = own(st.memory.library, if full { 404. } else if small { 280. } else { 340. }, 276., (room - right - 340.).min(560.));
    let mut low = own(st.memory.timeline, if full { 372. } else if size.y >= 800. { 330. } else { 262. }, 170., tallest);
    let was = (left, right, low);
    let middle = room - if props { right } else { 0. } - if !one || !props { left } else { 0. };
    let mut dragging = false;
    let mut held = |r: Response, ui: &mut Ui, name: &str, v: &mut f32| { dragging |= r.dragged; if r.double_clicked { *v = 0.; } ui.tip(&r, t(name)); };
    let dark = ui.theme.player;
    ui.col(lay().grow(), |ui| {
        ui.row(lay().grow().align(Align::Stretch), |ui| {
            if !one || !props {
                let l = pane(ui, lay().w(left).tall());
                ui.col(l, |ui| library::show(ui, st));
                let r = split(ui, false, &mut left, 276., (room - right - 340.).min(560.), false);
                held(r, ui, "editor.divider.library", &mut left);
            }
            if !clip { let l = pane(ui, lay().w(210.).tall()); ui.col(l, |ui| timeline::layers(ui, st)); ui.divider(); }
            let l = pane(ui, lay().grow().tall());
            ui.col(l, |ui| {
                if clip { ui.row(lay().h(46.).pad_xy(10., 0.).gap(10.), |ui| viewer::shape(ui, st)); }
                ui.stack(lay().grow().bg(dark), |ui| { ui.col(lay().over().pad(6.), |ui| viewer::show(ui, st, false)); voice::show(ui, st); });
                if clip { ui.row(lay().h(54.).center(), |ui| transport::bar(ui, st, middle)); }
            });
            if props {
                let r = split(ui, false, &mut right, 260., (room - 660.).min(520.), true);
                held(r, ui, "editor.divider.panel", &mut right);
                let l = pane(ui, lay().w(right).tall());
                ui.col(l, |ui| inspector::show(ui, st));
            }
        });
        if clip {
            let r = split(ui, true, &mut low, 170., tallest, true);
            held(r, ui, "editor.divider.timeline", &mut low);
            let l = pane(ui, lay().h(low));
            ui.col(l, |ui| {
                transport::tools(ui, st);
                ui.divider();
                ui.row(lay().grow(), |ui| themed(ui, loud, |ui| timeline::show(ui, st)));
            });
        }
    });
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
