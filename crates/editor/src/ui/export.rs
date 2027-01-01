//! The export card: what the file will be, told exactly; then how far it is; then what comes next.
use super::Out;
use super::names::clock;
use super::shell::{quieted, themed};
use super::state::{EditorState, Job, Mode};
use crate::export::{Export, Failed, Outcome};
use crate::playback::Player;
use rune_core::edit::{ExportChoice, Format, Quality};
use rune_core::packet::Codec;
use rune_core::share_plan::{copy_spec, seconds_that_fit};
use rune_core::text::{ltr, t, tf};
use rune_uikit::{Align, Button, Dropdown, Justify, ModalOptions, Slider, Text, TextField, Ui, lay};
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Default)]
enum Now {
    #[default]
    Closed,
    Asking, Writing(Export), Picture(Job<Result<PathBuf, String>>), Done(PathBuf, bool), Failed(String),
}
#[derive(Default)]
pub struct State { now: Now, pub choice: ExportChoice, jpeg: bool, folder: Option<Job<Option<PathBuf>>>, /** A made-up progress, for a picture of the card. */ pub shown: Option<f32>, /** The draft's file, known before the clip under it is another. */ draft: Option<PathBuf> }
impl State {
    pub fn busy(&self) -> bool { matches!(self.now, Now::Writing(_) | Now::Picture(_)) }
    pub fn open(&self) -> bool { !matches!(self.now, Now::Closed) }
}

/// Opens as the clip is: its size, its frames, its quality, beside it under a new name.
pub fn open(st: &mut EditorState) {
    if st.export.busy() || st.voice.busy() || super::captions::busy(st) { return; }
    super::text_edit::stop(st);
    st.pause();
    let p = st.p();
    let (w, h) = p.size();
    let own = match st.about.codec { Some(Codec::Hevc) => Format::Hevc, Some(Codec::Av1) => Format::Av1, _ => Format::H264 };
    // A trim alone keeps the clip's own format, so it is copied; anything else is H.264, which goes up to 4096 a side.
    let format = if p.plain_cut().is_some() && st.about.codec.is_some() { own } else if w.max(h) > 4096 { Format::Hevc } else { Format::H264 };
    let stem = st.clip.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    st.export.choice = ExportChoice { name: format!("{stem} ({})", t("editor.edited")), folder: st.clip.parent().unwrap_or(std::path::Path::new("")).into(), format, ..ExportChoice::default() };
    st.export.now = Now::Asking;
}

pub fn bytes(b: u64) -> String { if b >= 1_000_000_000 { format!("{:.1} {}", b as f64 / 1e9, t("unit.gb")) } else { format!("{} {}", (b / 1_000_000).max(1), t("unit.mb")) } }
fn mbps(kbps: u32) -> String { let m = kbps as f64 / 1000.; format!("{} {}", if m >= 10. { format!("{m:.0}") } else { format!("{m:.1}") }, t("unit.mbps")) }
fn rate(f: (u32, u32)) -> String { let v = f.0 as f64 / f.1.max(1) as f64; if (v - v.round()).abs() < 0.005 { format!("{v:.0}") } else { format!("{v:.2}") } }

fn field(ui: &mut Ui, name: &str, f: impl FnOnce(&mut Ui)) {
    ui.row(lay().gap(12.).min_h(36.), |ui| { ui.text_in(Text::new(t(name)).size(13.).muted(), lay().w(104.)); ui.col(lay().grow(), f); });
}

pub fn show(ui: &mut Ui, st: &mut EditorState) {
    if let Some(mut j) = st.export.folder.take() { match j.take() { Some(Some(f)) => st.export.choice.folder = f, Some(None) => {} None => if !j.over() { st.export.folder = Some(j); } } }
    turn(st);
    let mut open = !matches!(st.export.now, Now::Closed);
    let asking = matches!(st.export.now, Now::Asking) && st.export.shown.is_none();
    ui.modal(&mut open, ModalOptions { width: if asking { 560. } else { 360. }, closes: asking, pad: 24., deep: !asking }, |ui| if asking { ask(ui, st) } else { progress(ui, st) });
    if !open && asking { st.export.now = Now::Closed; }
}
/// What the export's thread came to.
fn turn(st: &mut EditorState) {
    let next = match &mut st.export.now {
        Now::Writing(e) => match e.outcome() {
            Some(Outcome::Done { file, .. }) => Some(Now::Done(file, false)),
            Some(Outcome::Cancelled) => Some(Now::Asking),
            Some(Outcome::Failed(f)) => Some(Now::Failed(match f {
                Failed::NoSpace(need, free) => tf("export.err.space", &[&bytes(need << 20), &bytes(free << 20)]),
                Failed::Folder => t("export.err.folder"),
                Failed::Encoder => t("export.err.encoder"),
                Failed::Other(e) => format!("{} ({e})", t("error.generic")),
            })),
            None => None,
        },
        Now::Picture(j) => match j.take() { Some(Ok(f)) => Some(Now::Done(f, false)), Some(Err(e)) => Some(Now::Failed(e)), None => j.over().then(|| Now::Failed(t("error.generic"))) },
        _ => None,
    };
    let Some(mut next) = next else { return };
    if let Now::Done(f, replaced) = &mut next {
        *replaced = st.export.choice.replace;
        if *replaced && st.export.choice.name != st.clip.file_stem().unwrap_or_default().to_string_lossy() { *replaced = false; }
        let draft = st.export.draft.take();
        st.was_exported(draft, f);
        st.outs.push(Out::Saved(f.clone()));
    }
    // The player let go of the file that was to be replaced.
    if st.player.is_none() && !st.demo && !matches!(next, Now::Done(_, true)) { again(st); }
    st.export.now = next;
}
fn again(st: &mut EditorState) {
    let Some(gpu) = &st.gpu else { return };
    let w = st.waker.clone();
    st.player = Player::new(gpu, st.p(), st.viewer.pixels, Arc::new(move || w.wake())).ok();
    if let Some(p) = &st.player { p.set_volume(st.memory.volume); p.seek(st.playhead); }
}

fn ask(ui: &mut Ui, st: &mut EditorState) {
    let loud = quieted(ui);
    let p = st.p();
    let picture = p.is_picture();
    let kbps = st.about.kbps;
    ui.text(Text::new(t(if picture { "editor.save" } else { "export.title" })).size(18.).semi());
    let mut c = st.export.choice.clone();
    let original = st.clip.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    ui.col(lay().gap(8.), |ui| {
        field(ui, "export.name", |ui| { ui.enabled(!c.replace, |ui| TextField::new(&mut c.name).max(150).show(ui)); });
        field(ui, "export.folder", |ui| {
            let words = c.folder.to_string_lossy().into_owned();
            if ui.enabled(!c.replace, |ui| Button::new(&words).icon("folder").wide().show(ui)).clicked && st.export.folder.is_none() && !st.demo {
                let from = c.folder.clone();
                st.export.folder = Some(Job::run(&st.waker, move || super::dialog::open_folder(Some(&from))));
            }
        });
        if picture {
            field(ui, "export.format", |ui| { ui.segmented_wide(&mut st.export.jpeg, &[(false, "", "PNG"), (true, "", "JPG")]); });
            return;
        }
        field(ui, "export.format", |ui| { ui.segmented_wide(&mut c.format, &[(Format::H264, "", "H.264"), (Format::Hevc, "", "HEVC"), (Format::Av1, "", "AV1"), (Format::Gif, "", "GIF")]); });
        let note = t(match c.format { Format::H264 => "export.note.h264", Format::Hevc => "export.note.hevc", Format::Av1 => "export.note.av1", Format::Gif => "export.note.gif" });
        ui.row(lay().gap(12.), |ui| { ui.space(104.); ui.text_in(Text::new(note).size(12.).muted().wrap(), lay().grow()); });
        if c.format == Format::Gif { return; }
        let source = t("export.source");
        let own = p.size();
        let sizes: Vec<(u32, String)> = p.export_sizes().into_iter().map(|s| (s, if s == 0 { format!("{source} · {}", ltr(&format!("{} × {}", own.0, own.1))) } else { format!("{s}p") })).collect();
        let rates: Vec<(u32, String)> = p.export_rates().into_iter().map(|f| (f, if f == 0 { format!("{source} · {}", ltr(&rate(rune_core::edit::fraction(p.fps())))) } else { f.to_string() })).collect();
        if !sizes.iter().any(|s| s.0 == c.short_side) { c.short_side = 0; }
        if !rates.iter().any(|s| s.0 == c.fps) { c.fps = 0; }
        field(ui, "export.resolution", |ui| { Dropdown::new(&mut c.short_side, &sizes).show(ui); });
        field(ui, "export.frames", |ui| { Dropdown::new(&mut c.fps, &rates).show(ui); });
        let asked = c.clone();
        let at = |q: Quality| p.export_plan(&ExportChoice { quality: q, max_mb: 0, last_seconds: 0., ..asked.clone() }, kbps).avg_kbps;
        let level = |q: Quality, name: &str| (q, format!("{} · {}", t(name), ltr(&mbps(p.export_kbps(&ExportChoice { quality: q, max_mb: 0, last_seconds: 0., ..asked.clone() }, kbps)))));
        let levels = [level(Quality::AsRecorded, "export.quality.recorded"), level(Quality::High, "quality.high"), level(Quality::Balanced, "quality.balanced"), level(Quality::Small, "export.quality.small"), (Quality::Custom, t("export.quality.custom"))];
        field(ui, "nav.quality", |ui| { Dropdown::new(&mut c.quality, &levels).show(ui); });
        if c.quality == Quality::Custom {
            // No more than the clip itself had: more makes it bigger, never better.
            let most = (at(Quality::AsRecorded) as f64 / 1000.).ceil().max(2.) as u32;
            if c.mbps == 0 { c.mbps = (at(Quality::Balanced) / 1000).max(1); }
            c.mbps = c.mbps.clamp(1, most.max(100));
            field(ui, "quality.bitrate", |ui| ui.row(lay().gap(12.), |ui| {
                Slider::new(&mut c.mbps, 1..=most.max(2)).no_bubble().show(ui);
                ui.text_in(Text::new(mbps(c.mbps * 1000)).size(13.).semi().ltr(), lay().w(80.));
            }));
        }
        let limits: Vec<(u32, String)> = [0, 500, 100, 50, 20].into_iter().map(|m| (m, if m == 0 { t("export.noCompress") } else { ltr(&format!("{m} {}", t("unit.mb"))) })).collect();
        field(ui, "export.size", |ui| { Dropdown::new(&mut c.max_mb, &limits).show(ui); });
    });
    // Too long to stay clear at that size: only its end is written, and the button says so.
    let plan = p.export_plan(&ExportChoice { last_seconds: 0., ..c.clone() }, kbps);
    c.last_seconds = 0.;
    if c.max_mb > 0 && c.format != Format::Gif && !picture {
        let clear = seconds_that_fit(&copy_spec(c.max_mb), plan.width, plan.height, false).floor();
        if p.output() > clear && clear >= 1. { c.last_seconds = clear; }
    }
    if c.last_seconds > 0. { ui.notice(rune_uikit::ToastKind::Warning, &tf("export.tooLong", &[&format!("{:.0}", c.last_seconds), &c.max_mb.to_string()])); }
    ui.col(lay().gap(10.).pads(0., 4., 0., 0.), |ui| {
        if !picture && c.format != Format::Gif && st.memory.mode == Mode::Advanced {
            let mut cover = c.cover.is_some();
            ui.row(lay().gap(12.), |ui| { ui.text_in(Text::new(t("export.cover")).size(13.), lay().grow()); ui.toggle(&mut cover); });
            c.cover = cover.then_some(st.playhead);
        }
        if c.format != Format::Gif && p.sources.len() == 1 && !st.demo || st.demo {
            let was = c.replace;
            ui.row(lay().gap(12.), |ui| { ui.text_in(Text::new(t("export.replace")).size(13.), lay().grow()); ui.toggle(&mut c.replace); });
            if c.replace && !was { c.name = original.clone(); c.folder = st.clip.parent().unwrap_or(std::path::Path::new("")).into(); }
            if !c.replace && was { c.name = format!("{original} ({})", t("editor.edited")); }
        } else { c.replace = false; }
    });
    let mut go = false;
    ui.row(lay().gap(10.).pads(0., 8., 0., 0.), |ui| {
        ui.col(lay().grow().gap(2.), |ui| if !picture {
            // Exactly what will be in the file.
            let plan = p.export_plan(&c, kbps);
            let copied = st.about.codec.is_some_and(|k| p.copies(&c, k).is_some());
            let size = p.export_bytes(&c, kbps);
            ui.text(Text::new(format!("{} {}", t("export.about"), ltr(&bytes(size)))).size(14.).semi());
            ui.text(Text::new(ltr(&format!("{} × {} · {} {} · {}", plan.width, plan.height, rate(plan.fps), t("unit.fps"), if c.format == Format::Gif { clock(plan.seconds, false) } else { mbps(p.export_kbps(&c, kbps)) }))).size(12.).muted());
            if copied { ui.text(Text::new(t("export.copied")).size(12.).muted()); }
        });
        if ui.button(&t("editor.cancel")).clicked { st.export.now = Now::Closed; }
        let words = if picture { t("editor.save") } else if c.last_seconds > 0. { tf("export.lastSeconds", &[&format!("{:.0}", c.last_seconds)]) } else { t("export.button") };
        go = themed(ui, &loud, |ui| Button::new(&words).primary().large().icon("export").enabled(!c.folder.as_os_str().is_empty()).show(ui)).clicked;
    });
    ui.theme = loud;
    st.export.choice = c;
    if go && !st.demo { if picture { save_picture(st) } else { start(st) } }
}

fn start(st: &mut EditorState) {
    let mut c = st.export.choice.clone();
    st.export.draft = st.drafts.file(&st.clip);
    let p = st.p();
    if c.replace {
        // The file must be free: the player and the thumbnails' decoders let go of it.
        st.player = None;
        st.viewer.let_go();
        st.pictures.let_go();
        // Its own container is MP4: another ending gets a file beside it instead of a wrong name.
        if !st.clip.extension().is_some_and(|e| e.eq_ignore_ascii_case(c.format.extension())) { c.replace = false; }
    }
    let w = st.waker.clone();
    st.export.now = Now::Writing(Export::start(p, c, st.about.clone(), Arc::new(move || w.wake())));
}
fn save_picture(st: &mut EditorState) {
    let Some(gpu) = st.gpu.clone() else { return };
    st.export.draft = st.drafts.file(&st.clip);
    let (p, c, jpeg, clip) = (st.p(), st.export.choice.clone(), st.export.jpeg, st.clip.clone());
    let ext = if jpeg { "jpg" } else { "png" };
    st.export.now = Now::Picture(Job::run(&st.waker, move || {
        let bad = |e: String| { rune_core::warn!("picture: {e}"); t("export.err.folder") };
        std::fs::create_dir_all(&c.folder).map_err(|e| bad(e.to_string()))?;
        let own = c.target("Rune");
        let stem = own.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let over = clip.with_extension(ext);
        let to = if c.replace && (over == clip || !over.exists()) { over } else { (1..10_000).map(|n| c.folder.join(if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") })).find(|f| !f.exists()).ok_or_else(|| t("export.err.folder"))? };
        let part = to.with_file_name(format!("{stem}.part.{ext}"));
        let made = crate::still::Stills::new(&gpu).and_then(|mut s| s.save(&p, 0., &part)).map_err(|e| bad(e.to_string())).and_then(|_| std::fs::rename(&part, &to).map_err(|e| bad(e.to_string())));
        if made.is_err() { let _ = std::fs::remove_file(&part); }
        made?;
        if c.replace && to != clip { rune_win::recycle(std::slice::from_ref(&clip)); }
        Ok(to)
    }));
}

fn progress(ui: &mut Ui, st: &mut EditorState) {
    let (accent, bad) = (ui.theme.accent_text, ui.theme.danger);
    enum Did { None, Cancel, Back, Share(PathBuf), Folder(PathBuf), Close }
    let mut did = Did::None;
    let shown = st.export.shown;
    let title = |ui: &mut Ui, s: &str| { ui.text_in(Text::new(s).size(18.).semi().center(), lay().me(Align::Center)); };
    let note = |ui: &mut Ui, s: String| { ui.text_in(Text::new(s).size(13.).muted().center().wrap(), lay().me(Align::Center)); };
    ui.col(lay().align(Align::Center).gap(8.), |ui| match &st.export.now {
        Now::Closed => {}
        Now::Done(f, replaced) => {
            ui.stack(lay().size(124., 124.), |ui| { let bg = ui.theme.accent_soft; ui.col(lay().over().radius(62.).bg(bg), |_| {}); ui.row(lay().over().center(), |ui| { ui.icon("check", 42., accent); }); });
            ui.space(6.);
            title(ui, &t("editor.savedTitle"));
            // An Arabic word in the name does not turn it round.
            ui.text_in(Text::new(f.file_name().unwrap_or_default().to_string_lossy()).size(13.).muted().center().ltr().wrap(), lay().me(Align::Center));
            ui.row(lay().gap(8.).pads(0., 14., 0., 0.).justify(Justify::Center), |ui| {
                if ui.primary(&t("clips.share")).clicked { did = Did::Share(f.clone()); }
                if ui.button(&t("export.openFolder")).clicked { did = Did::Folder(f.clone()); }
                if ui.button(&t("export.done")).clicked { did = Did::Close; }
            });
            // The clip under an edit that replaced it is another now: only a copy lets one go on.
            if !*replaced && ui.link(&t("editor.backToEditing")).clicked { did = Did::Back; }
        }
        Now::Failed(why) => {
            ui.icon("warning-circle", 48., bad);
            title(ui, &t("editor.notSaved"));
            note(ui, why.clone());
            ui.space(8.);
            if ui.primary(&t("editor.backToEditing")).clicked { did = Did::Back; }
        }
        now => {
            let (k, left, by) = match now { Now::Writing(e) => (e.progress(), e.left(), e.encoder()), _ => (shown.unwrap_or(0.), shown.map(|_| 42.), if shown.is_some() { "NVIDIA NVENC".into() } else { String::new() }) };
            ui.stack(lay().size(124., 124.), |ui| {
                if k > 0. || shown.is_some() { ui.progress_ring(k, 124.); } else { ui.row(lay().over().center(), |ui| { ui.spinner(44., accent); }); }
            });
            ui.space(6.);
            title(ui, &t("editor.savingTitle"));
            let mut words = vec![];
            if let Some(s) = left { words.push(tf("export.left", &[&ltr(&clock(s.ceil(), false))])); }
            if !by.is_empty() { words.push(ltr(&by)); }
            note(ui, if words.is_empty() { t(if st.export.choice.replace { "editor.savingReplace" } else { "editor.savingCopy" }) } else { words.join(" · ") });
            ui.space(8.);
            if ui.button(&t("editor.cancel")).clicked { did = Did::Cancel; }
        }
    });
    match did {
        Did::None => {}
        Did::Cancel => if let Now::Writing(e) = &st.export.now { e.cancel(); },
        Did::Back => { st.export.now = Now::Closed; if st.player.is_none() { again(st); } }
        Did::Share(f) => { st.outs.push(Out::Share(f)); if !matches!(st.export.now, Now::Done(_, true)) { st.export.now = Now::Closed; } else { st.outs.push(Out::Close); } }
        Did::Folder(f) => reveal(&f),
        Did::Close => { st.export.now = Now::Closed; st.outs.push(Out::Close); }
    }
}
/// Explorer with the file chosen.
fn reveal(f: &std::path::Path) {
    #[cfg(windows)]
    { use std::os::windows::process::CommandExt; let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", f.display())).spawn().inspect_err(|e| rune_core::warn!("explorer: {e}")); }
}
