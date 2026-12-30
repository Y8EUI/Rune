//! The voice-over: counted in, recorded while the edit plays, laid under the picture where it was said.
use super::state::EditorState;
use crate::sound::Take;
use rune_core::edit::*;
use rune_core::text::t;
use rune_uikit::{Align, Text, Toast, Ui, lay};
use windows::Win32::Foundation::E_ACCESSDENIED;

const COUNT: f64 = 3.0;
#[derive(Default)]
enum Now {
    #[default]
    Idle,
    /// Since when it counts.
    Counting(f64),
    Recording { take: Take, /** The edit moment of its first sample, once it can be told. */ from: Option<f64>, began: f64 },
}
#[derive(Default)]
pub struct State { now: Now, level: f32 }
impl State {
    pub fn recording(&self) -> bool { matches!(self.now, Now::Recording { .. }) }
    pub fn busy(&self) -> bool { !matches!(self.now, Now::Idle) }
}

/// The microphone's button: counts in and records, or stops.
pub fn press(ui: &Ui, st: &mut EditorState) {
    if st.voice.busy() { return stop(st); }
    if st.is_picture() || st.demo || st.ask_draft { return; }
    st.pause();
    if st.playhead >= st.p().output() - 0.05 { st.seek(0.); }
    st.voice.now = Now::Counting(ui.time());
}
pub fn stop(st: &mut EditorState) {
    let Now::Recording { take, from, began } = std::mem::take(&mut st.voice.now) else { return };
    st.pause();
    if let Some(p) = &st.player { p.set_volume(st.memory.volume); }
    let from = from.unwrap_or(began);
    let Ok((file, seconds)) = take.stop() else { return st.say(Toast::bad(t("editor.voice.noMic"))) };
    // Said before the edit began: that is skipped in the file.
    let (at, skip) = if from < 0. { (0., -from) } else { (from, 0.) };
    let end = (at + seconds - skip).min(st.p().output());
    if end - at < MIN_ITEM_SECONDS { let _ = std::fs::remove_file(file); return; }
    let item = Item::new(at, end, What::Sound(Sound { file: file.to_string_lossy().into_owned(), from: skip, file_seconds: seconds, kind: SoundKind::Voice, ..Sound::default() }));
    let id = item.id;
    // Takes lie on a track of their own, named for them.
    let name = t("editor.voice.track");
    st.edit(|p| {
        let mut p = p.clone();
        let free = p.tracks.iter().find(|t| t.family == Family::Sound && t.name.as_deref() == Some(&name) && !t.locked && !p.items.iter().any(|i| i.track == t.id && i.overlaps(&item))).map(|t| t.id);
        let track = free.unwrap_or_else(|| { let id = new_id(); p.tracks.push(Track { id, family: Family::Sound, name: Some(name.clone()), hidden: false, locked: false, muted: false }); id });
        p.with(Item { track, ..item })
    });
    st.choose_items(vec![id]);
}

fn start(st: &mut EditorState) {
    let Some(folder) = st.drafts.takes(&st.clip) else { return };
    let last = std::fs::read_dir(&folder).into_iter().flatten().flatten().filter_map(|e| e.path().file_stem()?.to_str()?.parse::<u32>().ok()).max().unwrap_or(0);
    let mic = st.settings.audio.mic_device.clone();
    match Take::start((mic != "default").then_some(mic.as_str()), &folder.join(format!("{}.wav", last + 1))) {
        Ok(take) => {
            let began = st.playhead;
            // Heard low, so the microphone does not pick it up again.
            if let Some(p) = &st.player { p.set_volume(st.memory.volume * 0.25); }
            st.play();
            st.voice.now = Now::Recording { take, from: None, began };
        }
        Err(e) => { st.voice.now = Now::Idle; st.say(Toast::bad(t(if e.code() == E_ACCESSDENIED { "editor.voice.blocked" } else { "editor.voice.noMic" }))); }
    }
}

/// The count over the picture, then how long it records and how loud. Written over the viewer, once a frame.
pub fn show(ui: &mut Ui, st: &mut EditorState) {
    match &mut st.voice.now {
        Now::Idle => {}
        Now::Counting(since) => {
            let left = COUNT - (ui.time() - *since);
            if left <= 0. { return start(st); }
            ui.repaint_after((left.fract() * 1000.) as u32 + 10);
            let (bg, line) = (ui.theme.floating_bar, ui.theme.stroke);
            ui.row(lay().over().center(), |ui| ui.row(lay().size(88., 88.).radius(44.).bg(bg).stroke(line, 1.).center(), |ui| { ui.text(Text::new(format!("{}", left.ceil())).size(30.).semi().ltr()); }));
        }
        Now::Recording { take, from, .. } => {
            if from.is_none() && let Some(first) = take.first() && let Some(p) = &st.player { *from = p.time_at(first); }
            let (gone, seconds, level) = (take.ended(), take.seconds(), take.level());
            // It plays to the end, or the microphone was pulled out: what there is, is kept.
            if gone { st.say(Toast::warning(t("editor.voice.noMic"))); }
            if gone || seconds > 0.5 && !st.playing { return stop(st); }
            st.voice.level = level.max(st.voice.level * 0.85);
            let level = st.voice.level;
            let (bg, line, red) = (ui.theme.floating_bar, ui.theme.stroke, ui.theme.danger);
            let mut end = false;
            ui.row(lay().float(Align::Center, Align::Start).pads(0., 12., 0., 0.), |ui| ui.row(lay().h(38.).pads(14., 0., 4., 0.).gap(10.).radius(19.).bg(bg).stroke(line, 1.), |ui| {
                ui.icon("record", 14., red);
                ui.text(Text::new(t("status.recordIdle")).size(12.));
                ui.text(Text::new(super::names::clock(seconds, true)).size(12.).mono().ltr());
                ui.row(lay().w(70.), |ui| { ui.meter(level, level); });
                end = ui.icon_toggle("stop", &t("status.stopRecord"), 30., true).clicked;
            }));
            if end { stop(st); }
        }
    }
}
