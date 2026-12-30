//! Sounds: Rune's own twenty, music on this PC, and what the microphone recorded. Each is heard with its play button.
use super::*;
use crate::ui::{Job, Pick, names};
use rune_media::{AudioOut, AudioReader};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Default)]
pub struct State {
    pub adding: Vec<(Job<Option<(String, f64)>>, f64)>,
    music: Option<Arc<Vec<PathBuf>>>, music_job: Option<Job<Vec<PathBuf>>>,
    /// The recordings, looked for again when the edit changed.
    takes: (u64, Vec<PathBuf>),
}

/// One sound at a time, heard from the library.
#[derive(Default)]
pub struct Hear { file: String, opening: Option<Job<Option<(AudioOut, Arc<Run>)>>>, out: Option<(AudioOut, Arc<Run>)> }
struct Run { at: AtomicUsize, frames: usize, over: AtomicBool }
/// The most of a long song that is read to be heard.
const MOST: f64 = 45.;
impl Hear {
    pub fn is(&self, file: &str) -> bool { !self.file.is_empty() && self.file == file }
    /// How far it is, 0..1.
    pub fn along(&self) -> f32 { self.out.as_ref().map_or(0., |(_, r)| r.at.load(Ordering::Relaxed) as f32 / r.frames.max(1) as f32) }
    pub fn stop(&mut self) { *self = Hear::default(); }
    pub fn toggle(&mut self, waker: &Waker, file: &str) {
        if self.is(file) { return self.stop(); }
        self.stop();
        self.file = file.into();
        let (path, w) = (resolve(file), waker.clone());
        self.opening = Some(Job::run(waker, move || {
            let mut r = AudioReader::open(&path, 0).ok()?;
            let mut all = vec![];
            while all.len() < (MOST * 96_000.) as usize && r.read(&mut all).ok()? {}
            let run = Arc::new(Run { at: AtomicUsize::new(0), frames: all.len() / 2, over: AtomicBool::new(false) });
            let me = run.clone();
            let out = AudioOut::open(None, Box::new(move |to: &mut [f32]| {
                let at = me.at.load(Ordering::Relaxed);
                let n = (to.len() / 2).min(me.frames - at);
                to[..n * 2].copy_from_slice(&all[at * 2..(at + n) * 2]);
                me.at.store(at + n, Ordering::Relaxed);
                if n == 0 && !me.over.swap(true, Ordering::Relaxed) { w.wake(); }
                n
            })).ok()?;
            out.play();
            Some((out, run))
        }));
    }
    pub fn tick(&mut self) {
        if let Some(j) = &mut self.opening { match j.take() { Some(Some(o)) => { self.out = Some(o); self.opening = None; } Some(None) => self.stop(), None if j.over() => self.stop(), None => {} } }
        if self.out.as_ref().is_some_and(|(_, r)| r.over.load(Ordering::Relaxed)) { self.stop(); }
    }
}

fn takes(st: &mut EditorState) -> Vec<PathBuf> {
    let v = st.history.version;
    if st.library.sound.takes.0 != v {
        let folder = if st.demo { None } else { st.drafts.takes(&st.clip) };
        let number = |p: &Path| p.file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<u32>().ok());
        let mut all: Vec<PathBuf> = folder.and_then(|f| std::fs::read_dir(f).ok()).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| number(p).is_some()).collect();
        all.sort_by_key(|p| number(p));
        st.library.sound.takes = (v, all);
    }
    st.library.sound.takes.1.clone()
}

pub fn pane(ui: &mut Ui, st: &mut EditorState) {
    record(ui, st);
    let find = search(ui, st, Tab::Sound);
    let chip = chips(ui, st, Tab::Sound, &[t("app"), t("picker.thisPc"), t("editor.lib.recorded")]);
    ui.scroll_id(Name::new(("lib-sound", chip)), lay().grow().pads(0.0, 2.0, 0.0, 12.0).gap(4.0), |ui| match chip {
        0 => {
            let mut any = false;
            for n in SOUNDS {
                let name = t(&format!("editor.sfx.{n}"));
                if !name.to_lowercase().contains(&find) && !n.contains(&find) { continue; }
                any = true;
                ui.key(n, |ui| row(ui, st, &name, &sound_file(n), true, || Drag::Sound(n.into())));
            }
            if !any { none(ui, &t("picker.noResults")); }
        }
        1 => music(ui, st, &find),
        _ => {
            let all = takes(st);
            for f in &all {
                let file = f.to_string_lossy().into_owned();
                let name = format!("{} {}", t("editor.voice.track"), f.file_stem().unwrap_or_default().to_string_lossy());
                ui.key(f, |ui| row(ui, st, &name, &file, true, || Drag::Take(f.clone())));
            }
            if all.is_empty() { none(ui, &t("editor.lib.none")); }
        }
    });
}
fn music(ui: &mut Ui, st: &mut EditorState, find: &str) {
    if ui.key("pick", |ui| inspector_button(ui, "folder-open", &t("picker.addSound"))).clicked { st.pick(Pick::Sound, Place::End); }
    let demo = st.demo;
    let me = &mut st.library.sound;
    if me.music.is_none() && me.music_job.is_none() && !demo {
        let folder = std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Music"));
        me.music_job = Some(Job::run(&st.waker, move || folder.map(|f| media::read_folder(&f, 4, Some(media::What::Sound)).into_iter().map(|e| e.path).collect()).unwrap_or_default()));
    }
    if let Some(j) = &mut me.music_job { match j.take() { Some(v) => { me.music = Some(Arc::new(v)); me.music_job = None; } None if j.over() => { me.music = Some(Arc::default()); me.music_job = None; } None => {} } }
    let own = me.music.clone();
    let mut all = media::recent_sounds(st);
    for f in own.iter().flat_map(|m| m.iter()) { if !all.contains(f) { all.push(f.clone()); } }
    all.retain(|f| find.is_empty() || f.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().contains(find)));
    if all.is_empty() { return if own.is_some() || demo { none(ui, &t(if find.is_empty() { "editor.sound.noMusic" } else { "picker.noResults" })) } else { let c = ui.theme.accent; ui.row(lay().pad(20.0).center(), |ui| { ui.spinner(20.0, c); }); }; }
    // Long songs: their waveforms are not worked out only to be listed.
    ui.rows(all.len(), ROW, 4.0, |ui, i| {
        let f = &all[i];
        let file = f.to_string_lossy().into_owned();
        row(ui, st, &names::file(&file), &file, false, || Drag::Media(f.clone()));
    });
}
fn inspector_button(ui: &mut Ui, icon: &str, words: &str) -> Response { crate::ui::inspector::parts::wide_button(ui, icon, words, false) }

const ROW: f32 = 42.0;
/// A sound: heard with its button, added with a press, dragged to the timeline.
fn row(ui: &mut Ui, st: &mut EditorState, name: &str, file: &str, wave: bool, what: impl Fn() -> Drag) {
    let peaks = if wave && !st.demo { st.waves.get(file, 0) } else { None };
    let (on, along) = (st.library.hear.is(file), st.library.hear.along());
    let (fill, over) = (ui.theme.choice_fill, ui.theme.ghost_hover);
    let mut play = false;
    let r = ui.sensed_row(lay().h(ROW).radius(12.0).pads(6.0, 0.0, 8.0, 0.0).gap(9.0), Sense::DRAG | Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        ui.under(|p| { let b = p.rect(); p.fill(b, 12.0, fill.mix(over, h)); });
        let (accent, on_accent, soft, ink, quiet) = (ui.theme.accent, ui.theme.on_accent, ui.theme.accent_soft, ui.theme.text, ui.theme.text2);
        let lit = ui.theme.accent_text;
        let b = ui.canvas(lay().size(30.0, 30.0).radius(15.0), Sense::CLICK | Sense::FOCUS, |p, b| {
            let c = p.rect().center();
            p.circle(c, 15.0, if on || b.hovered { accent } else { soft });
            p.icon(if on { "stop" } else { "play" }, Rect::around(c, 14.0, 14.0), if on || b.hovered { on_accent } else { lit });
        });
        ui.name(b.id, &t(if on { "editor.sound.stop" } else { "editor.sound.play" }), Role::Button);
        play = b.clicked;
        ui.text_in(Text::new(name).size(12.5).medium(), lay().grow().min_w(40.0));
        if let Some(w) = &peaks {
            let long = w.data.len() as f64 / rune_core::edit::dsp::Peaks::PER_SECOND as f64;
            ui.canvas(lay().size(64.0, 24.0), Sense::NONE, |p, _| {
                let n = 21;
                for i in 0..n {
                    let v = w.between(i as f64 / n as f64 * long, (i + 1) as f64 / n as f64 * long).max(0.08);
                    let c = if on && (i as f32) < along * n as f32 { lit } else { quiet.fade(0.65) };
                    p.fill(Rect::around(vec2(1.0 + i as f32 * 3.0, 12.0), 2.0, 22.0 * v), 1.0, c);
                }
            });
        }
        ui.icon("plus", 14.0, quiet.mix(ink, h));
    });
    ui.name(r.id, name, Role::Button);
    if on { ui.repaint_after(50); }
    if play { st.library.hear.toggle(&st.waker, file); } else { acts(ui, st, &r, name, what); }
}

/// The voice-over: counted in, then recorded while the edit plays (its level shows over the picture).
fn record(ui: &mut Ui, st: &mut EditorState) {
    let on = st.voice.busy();
    let r = crate::ui::inspector::parts::wide_button(ui, if on { "stop" } else { "microphone" }, &t(if on { "status.stopRecord" } else { "editor.voice.record" }), on);
    if r.clicked { st.library.hear.stop(); crate::ui::voice::press(ui, st); }
}
