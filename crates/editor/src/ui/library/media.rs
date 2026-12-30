//! What goes into the edit from this PC: Rune's clips, what was added lately, any folder; dropped files too.
use super::*;
use crate::ui::{Job, Pick, dialog, names};
use rune_core::library::{self as clips, Kind};
use std::sync::Arc;

#[derive(Clone, Debug, Default, PartialEq)]
enum Where { #[default] Clips, Game(String), Recent, Folder(PathBuf), Choose }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum What { Video, Sound, Picture }
#[derive(Clone, Debug)]
pub struct Entry { pub path: PathBuf, pub name: String, pub what: What, pub seconds: f32, game: String, time: i64, local: bool }

#[derive(Default)]
pub struct State {
    at: Where,
    clips: Option<Arc<Vec<Entry>>>, clips_job: Option<Job<Vec<Entry>>>,
    folder: Option<(PathBuf, Arc<Vec<Entry>>)>, folder_job: Option<(PathBuf, Job<Vec<Entry>>)>,
    choosing: Option<Job<Option<PathBuf>>>,
    recent: Option<Vec<PathBuf>>, seen: u64,
}

pub fn what(path: &Path) -> Option<What> {
    let e = path.extension()?.to_str()?.to_ascii_lowercase();
    match &e[..] {
        "mp4" | "mov" | "mkv" | "webm" | "avi" | "m4v" | "wmv" | "ts" => Some(What::Video),
        "mp3" | "wav" | "m4a" | "aac" | "flac" | "ogg" | "opus" | "wma" => Some(What::Sound),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "jxr" => Some(What::Picture),
        _ => None,
    }
}
fn stem(p: &Path) -> String { p.file_stem().unwrap_or_default().to_string_lossy().into_owned() }

/// Rune's own clips, newest first. The lengths not known yet are read for the first ones only: they are remembered.
fn read_clips(root: PathBuf) -> Vec<Entry> {
    let mut l = clips::Library::open();
    let mut all = l.scan(&root);
    for i in all.iter_mut().filter(|i| i.seconds.is_none()).take(120) { l.measure(i); }
    let _ = l.remember(&all);
    all.into_iter().map(|i| Entry { name: i.title, what: if i.kind == Kind::Video { What::Video } else { What::Picture }, seconds: i.seconds.unwrap_or(0.), game: i.game, time: i.time, local: i.local, path: i.path }).collect()
}
/// A folder's own files, newest first (the folders in it to `deep`).
pub fn read_folder(root: &Path, deep: u32, only: Option<What>) -> Vec<Entry> {
    fn walk(d: &Path, deep: u32, only: Option<What>, out: &mut Vec<Entry>) {
        use std::os::windows::fs::MetadataExt;
        let Ok(all) = std::fs::read_dir(d) else { return };
        for e in all.flatten() {
            if out.len() >= 2000 { return; }
            let Ok(m) = e.metadata() else { continue };
            // Hidden and Windows's own stay out, as in Explorer.
            if m.file_attributes() & 6 != 0 { continue; }
            let path = e.path();
            if m.is_dir() { if deep > 0 { walk(&path, deep - 1, only, out); } continue; }
            let Some(w) = what(&path).filter(|w| only.is_none_or(|o| o == *w) && !clips::is_camera(&path)) else { continue };
            let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64);
            out.push(Entry { name: stem(&path), what: w, seconds: 0., game: String::new(), time, local: m.file_attributes() & (0x1000 | 0x4_0000 | 0x40_0000) == 0, path });
        }
    }
    let mut out = vec![];
    walk(root, deep, only, &mut out);
    out.sort_by_key(|e| std::cmp::Reverse(e.time));
    out
}

fn recent_file() -> PathBuf { rune_core::paths::local().join("editor-recent.txt") }
fn recent(st: &mut EditorState) -> &mut Vec<PathBuf> {
    let demo = st.demo;
    st.library.media.recent.get_or_insert_with(|| if demo { vec![] } else { std::fs::read_to_string(recent_file()).unwrap_or_default().lines().map(PathBuf::from).filter(|p| what(p).is_some()).collect() })
}
/// Files that came into the edit are the recent ones from now on.
pub fn remember(st: &mut EditorState) {
    if st.library.media.seen == st.history.version || st.demo { return; }
    st.library.media.seen = st.history.version;
    let p = st.p();
    let used = p.sources.iter().skip(1).map(|s| &s.file).chain(p.items.iter().filter_map(|i| match &i.what {
        rune_core::edit::What::Image(x) => Some(&x.file),
        rune_core::edit::What::Video(x) => Some(&x.file),
        rune_core::edit::What::Sound(x) if x.kind == SoundKind::File => Some(&x.file),
        _ => None,
    }));
    let used: Vec<PathBuf> = used.filter(|f| !f.starts_with("kairos:")).map(PathBuf::from).collect();
    let all = recent(st);
    let new: Vec<PathBuf> = used.into_iter().filter(|f| !all.contains(f)).collect();
    if new.is_empty() { return; }
    for f in new { if !all.contains(&f) { all.insert(0, f); } }
    all.truncate(40);
    let words = all.iter().map(|p| p.to_string_lossy().into_owned() + "\n").collect::<String>();
    std::thread::spawn(move || { let f = recent_file(); if let Some(d) = f.parent() { let _ = std::fs::create_dir_all(d); } let _ = std::fs::write(f, words); });
}
pub fn recent_sounds(st: &mut EditorState) -> Vec<PathBuf> { recent(st).iter().filter(|p| what(p) == Some(What::Sound)).cloned().collect() }

pub fn pane(ui: &mut Ui, st: &mut EditorState) {
    let r = ui.sensed_col(lay().grow().gap(10.0), Sense::FILES, |ui, r| {
        if ui.files_over(r) { let (line, veil) = (ui.theme.accent, ui.theme.accent_soft); ui.under(|p| { let b = p.rect().grow(6.0); p.fill(b, 14.0, veil); p.stroke(b, 14.0, 2.0, line); }); }
        ui.grid(4, lay().gap(8.0), |ui| for (icon, key, kind, place) in [("film-strip", "editor.add.video", Pick::Video, Place::End), ("music-notes", "editor.add.sound", Pick::Sound, Place::End),
            ("image", "editor.add.image", Pick::Image, Place::End), ("monitor-play", "editor.add.over", Pick::Video, Place::Over)] {
            let name = t(key);
            let r = ui.key(key, |ui| icon_tile(ui, icon, &name, false));
            ui.tip(&r, &name);
            if r.clicked { st.pick(kind, place); }
        });
        listed(ui, st);
    });
    if let Some(files) = ui.files_dropped(&r) { st.add_files(files, Place::End); }
}

fn listed(ui: &mut Ui, st: &mut EditorState) {
    // Read once, when the tab first shows.
    if st.library.media.clips.is_none() && st.library.media.clips_job.is_none() {
        if st.demo { st.library.media.clips = Some(Arc::new(demo())); } else {
            let root = st.settings.clips();
            st.library.media.clips_job = Some(Job::run(&st.waker, move || read_clips(root)));
        }
    }
    let me = &mut st.library.media;
    if let Some(j) = &mut me.clips_job { match j.take() { Some(v) => { me.clips = Some(Arc::new(v)); me.clips_job = None; } None if j.over() => { me.clips = Some(Arc::default()); me.clips_job = None; } None => {} } }
    if let Some((f, j)) = &mut me.folder_job { match j.take() { Some(v) => { me.folder = Some((f.clone(), Arc::new(v))); me.folder_job = None; } None if j.over() => me.folder_job = None, None => {} } }
    if let Some(j) = &mut me.choosing { match j.take() { Some(f) => { if let Some(f) = f { me.at = Where::Folder(f); } me.choosing = None; } None if j.over() => me.choosing = None, None => {} } }

    let clips = me.clips.clone();
    let mut games: Vec<String> = vec![];
    for e in clips.iter().flat_map(|c| c.iter()) { if !e.game.is_empty() && !games.contains(&e.game) { games.push(e.game.clone()); } }
    games.sort_by_key(|g| g.to_lowercase());
    let mut places: Vec<(Where, String)> = vec![(Where::Clips, t("editor.media.clips"))];
    if games.len() > 1 { places.extend(games.into_iter().map(|g| (Where::Game(g.clone()), g))); }
    places.push((Where::Recent, t("picker.recent")));
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    let known = [("picker.videos", rune_win::videos_folder()), ("picker.pictures", home.as_ref().map(|h| h.join("Pictures"))), ("picker.downloads", home.as_ref().map(|h| h.join("Downloads"))), ("picker.desktop", rune_win::desktop_folder())];
    places.extend(known.into_iter().filter_map(|(k, f)| Some((Where::Folder(f?), t(k)))));
    if let Where::Folder(f) = &me.at && !places.iter().any(|p| p.0 == me.at) { places.push((me.at.clone(), f.file_name().map_or_else(|| f.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned()))); }
    places.push((Where::Choose, t("editor.media.choose")));
    let mut at = me.at.clone();
    if Dropdown::new(&mut at, &places).icon("folder").show(ui).changed {
        if at == Where::Choose { if me.choosing.is_none() && !st.demo { me.choosing = Some(Job::run(&st.waker, || dialog::open_folder(None))); } } else { me.at = at; }
    }
    let find = search(ui, st, Tab::Media);

    let me = &mut st.library.media;
    if let Where::Folder(f) = &me.at && me.folder.as_ref().is_none_or(|(have, _)| have != f) && me.folder_job.as_ref().is_none_or(|(asked, _)| asked != f) {
        let (a, b) = (f.clone(), f.clone());
        me.folder_job = Some((a, Job::run(&st.waker, move || read_folder(&b, 0, None))));
    }
    let here = me.at.clone();
    let late = here == Where::Recent;
    let recent: Vec<Entry> = if late { recent(st).iter().filter_map(|p| Some(Entry { path: p.clone(), name: stem(p), what: what(p)?, seconds: 0., game: String::new(), time: 0, local: true })).collect() } else { vec![] };
    let all: Option<Arc<Vec<Entry>>> = match &here {
        Where::Recent => Some(Arc::new(recent)),
        Where::Folder(f) => st.library.media.folder.as_ref().filter(|(have, _)| have == f).map(|x| x.1.clone()),
        _ => clips,
    };
    let own = st.clip.clone();
    let shown: Option<Vec<usize>> = all.as_ref().map(|all| all.iter().enumerate().filter(|(_, e)| {
        let game = if let Where::Game(g) = &here { e.game == *g } else { true };
        game && e.path != own && (find.is_empty() || e.name.to_lowercase().contains(&find) || e.game.to_lowercase().contains(&find))
    }).map(|x| x.0).collect());
    ui.scroll_id(Name::new(("lib-media", format!("{here:?}"))), lay().grow().pads(0.0, 2.0, 0.0, 12.0), |ui| match (&all, &shown) {
        (Some(all), Some(shown)) if !shown.is_empty() => ui.cells(shown.len(), 92.0, 8.0, |w| w * 9.0 / 16.0 + WORDS, |ui, n| entry(ui, st, &all[shown[n]])),
        (Some(_), _) => none(ui, &t(if find.is_empty() { "editor.lib.none" } else { "picker.noResults" })),
        _ => { let c = ui.theme.accent; ui.row(lay().pad(24.0).center(), |ui| { ui.spinner(22.0, c); }); }
    });
}

fn entry(ui: &mut Ui, st: &mut EditorState, e: &Entry) {
    let (path, kind) = (e.path.clone(), e.what);
    let icon = match kind { What::Video => "film-strip", What::Sound => "music-notes", What::Picture => "image" };
    let key = Name::new(("media", &path, e.time));
    let tall = (ui_width(ui) * 9.0 / 16.0).max(40.0);
    let r = ui.key(&path, |ui| tile_of(ui, &e.name, 1, tall, false, |ui, r| {
        let quiet = ui.theme.text2;
        // Never a file that would be downloaded for it.
        if e.local && kind != What::Sound && !st.demo {
            let (h, at) = (ui.fade(r.id.with("zoom"), r.hovered), (e.seconds as f64 * 0.3).clamp(0.5, 20.));
            let f = path.clone();
            Thumb::new(key).lay(lay().fill()).radius(0.0).icon(icon).zoom(1.0 + 0.05 * h).show(ui, move || {
                if kind == What::Picture { return decode(&f, 240).ok(); }
                let i = rune_media::thumbnail(&f, (at * rune_core::packet::SECOND as f64) as i64, 240).or_else(|_| rune_media::thumbnail(&f, 0, 240)).ok()?;
                Some(Pixels { w: i.width, h: i.height, bgra: i.pixels })
            });
        } else if st.demo && kind != What::Sound { demo_picture(ui, e); } else {
            ui.canvas(lay().fill(), Sense::NONE, |p, _| { let b = Rect::around(p.rect().center(), 22.0, 22.0); p.icon(icon, b, quiet); });
        }
        let length = if e.seconds > 0. { names::clock(e.seconds as f64, false) } else { String::new() };
        if !length.is_empty() {
            let (bg, ink) = (ui.theme.seek_tip, ui.theme.on_video);
            ui.row(lay().fit().h(17.0).pad_xy(6.0, 0.0).radius(8.5).bg(bg).center().float(Align::Start, Align::End).shift(5.0, -5.0), |ui| { ui.text(Text::new(length).size(10.0).mono().ltr().color(ink)); });
        }
        let h = ui.fade(r.id.with("plus"), r.hovered);
        if h > 0.0 { let (bg, ink) = (ui.theme.accent, ui.theme.on_accent); ui.canvas(lay().size(24.0, 24.0).float(Align::End, Align::End).shift(-5.0, -5.0).fade(h), Sense::NONE, |p, _| { let b = p.rect(); p.circle(b.center(), 12.0, bg); p.icon("plus", b.shrink(5.0), ink); }); }
    }));
    ui.tip(&r, &e.name);
    acts(ui, st, &r, &e.name, || Drag::Media(path.clone()));
    ui.context_menu(&r, |m| {
        let f = || vec![path.clone()];
        if kind == What::Video {
            if m.item("plus", &t("editor.media.toEnd")) { st.add_files(f(), Place::End); }
            if m.item("monitor-play", &t("picker.addOver")) { st.add_files(f(), Place::Over); }
            if m.item("music-notes", &t("editor.media.soundOnly")) { let at = st.playhead; super::add_sound(st, path.to_string_lossy().into_owned(), at); }
        } else if m.item("plus", &t("editor.media.here")) { st.add_files(f(), Place::End); }
    });
}
/// The width of the cell being filled.
fn ui_width(ui: &mut Ui) -> f32 { let id = ui.id(); let w = ui.rect_of(id).map_or(0.0, |r| r.w); ui.canvas_id(id, lay().h(0.0).wide(), Sense::NONE, |_, _| {}); w }

fn demo() -> Vec<Entry> {
    ["Northwind", "Skyline Rush", "Ashfall", "Neon Harbor", "Northwind", "Pixel Cove", "Skyline Rush", "Ashfall"].iter().enumerate()
        .map(|(i, g)| Entry { path: format!("C:\\Clips\\{g}\\{i}.mp4").into(), name: g.to_string(), what: What::Video, seconds: 14. + 17. * i as f32, game: g.to_string(), time: i as i64, local: true }).collect()
}
/// A made-up game picture for pictures of the window.
fn demo_picture(ui: &mut Ui, e: &Entry) {
    let n = e.time as f32;
    let (i, _) = ui.thumb(("demo", e.time), move || {
        let (w, h) = (208u32, 117u32);
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h { for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let hill = 0.55 + 0.12 * ((fx * 7. + n).sin() + 0.5 * (fx * 17.).sin());
            let c = Color::from_hsv((n * 47. + 40. * fy) % 360., 0.55, if fy > hill { 0.2 } else { 0.45 + 0.35 * fy });
            px.extend([c.b(), c.g(), c.r(), 255]);
        } }
        Some(Pixels { w, h, bgra: px })
    });
    if let Some(i) = i { ui.canvas(lay().fill(), Sense::NONE, |p, _| { let b = p.rect(); p.covered(&i, b, 0.0, 1.0); }); }
}
