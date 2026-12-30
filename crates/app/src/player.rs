//! A clip in the whole window: played, looked through on its strip of pictures, trimmed without loss, sent on.
use crate::clips;
use crate::pages::status::reveal;
use crate::playback::Playback;
use crate::shell::{CAPTION, Ctx, Overlay, Task};
use rune_core::library::{Item, Kind};
use rune_core::packet::{Codec, SECOND, Ticks, TrackKind};
use rune_core::text::{duration, ltr, t, tf};
use rune_core::{info, mp4, names};
use rune_media::{Extension, missing_extension};
use rune_uikit::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};

pub fn open(path: PathBuf) -> Box<dyn Overlay> { Box::new(Player::new(path)) }

/// The strip's pictures, read coarse first by a thread that ends with them (or with the player).
struct Strip { shared: Arc<StripShared>, count: usize }
struct StripShared { pictures: Mutex<Vec<Option<Image>>>, quit: AtomicBool }
const STRIP: usize = 48;
impl Strip {
    fn read(path: &Path, waker: Waker) -> Strip {
        let shared = Arc::new(StripShared { pictures: Mutex::new(vec![None; STRIP]), quit: AtomicBool::new(false) });
        let (s, path) = (shared.clone(), path.to_path_buf());
        let work = move || {
            rune_win::com(true);
            // The clip that plays comes first.
            unsafe { let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL); }
            clips::media();
            let Ok(mut th) = rune_media::Thumbnailer::keys(&path, 240).inspect_err(|e| info!("strip: {e}")) else { return };
            let long = th.duration();
            let mut told = std::time::Instant::now();
            for step in [8usize, 4, 2, 1] {
                for n in (0..STRIP).step_by(step).filter(|n| step == 8 || n % (step * 2) != 0) {
                    if s.quit.load(Relaxed) { return; }
                    let Ok(i) = th.near(long * (2 * n as i64 + 1) / (2 * STRIP as i64)) else { continue };
                    s.pictures.lock().unwrap_or_else(|e| e.into_inner())[n] = Image::from_bgra(i.width, i.height, i.pixels);
                    // A few at a time: each wake is a frame.
                    if told.elapsed().as_millis() > 120 { waker.wake(); told = std::time::Instant::now(); }
                }
                waker.wake();
            }
        };
        let _ = std::thread::Builder::new().name("strip".into()).spawn(work);
        Strip { shared, count: STRIP }
    }
    /// The nearest picture there is to a place (0..1).
    fn at(&self, k: f32) -> Option<Image> {
        let all = self.shared.pictures.lock().unwrap_or_else(|e| e.into_inner());
        let n = ((k * self.count as f32) as usize).min(self.count - 1);
        (0..self.count).filter_map(|i| all[i].as_ref().map(|p| (i.abs_diff(n), p))).min_by_key(|p| p.0).map(|p| p.1.clone())
    }
}
impl Drop for Strip { fn drop(&mut self) { self.shared.quit.store(true, Relaxed); } }

struct Player {
    path: PathBuf,
    item: Option<Item>,
    play: Option<Playback>,
    epoch: u64,
    strip: Option<Strip>,
    /// Names of the sound tracks, the full mix first.
    tracks: Vec<String>,
    /// What its pictures are stored as, and what Windows lacks to show them (looked for once it could not).
    codec: Option<Codec>,
    missing: Option<Option<Extension>>,
    looping: bool,
    started: bool,
    /// It played when something took it away (a drag on the bar): goes on after.
    resume: bool,
    dragging: Option<Ticks>,
    /// Its two ends (0..1) while trimming.
    trim: Option<(f64, f64)>,
    trimming: Task<std::io::Result<PathBuf>>,
    shot: Task<bool>,
    speed_open: bool,
    sound_open: bool,
    more_open: bool,
    /// The bars hide while it plays in full screen and the pointer rests.
    moved: f64,
    pointer: Vec2,
    /// Something to say for a moment in the middle ("1.5×", "+5").
    said: Option<(String, &'static str, f64)>,
}
const SPEEDS: [f64; 6] = [2.0, 1.5, 1.0, 0.75, 0.5, 0.25];
fn speed_words(s: f64) -> String { ltr(&format!("{s}×")) }

impl Player {
    fn new(path: PathBuf) -> Player {
        Player { path, item: None, play: None, epoch: 0, strip: None, tracks: vec![], codec: None, missing: None, looping: false, started: false, resume: false, dragging: None, trim: None, trimming: Task::default(), shot: Task::default(), speed_open: false, sound_open: false, more_open: false,
            moved: 0.0, pointer: Vec2::ZERO, said: None }
    }
    fn start(&mut self, ui: &Ui, ctx: &mut Ctx) {
        self.started = true;
        ctx.clips.watch(&ctx.settings.clips());
        self.item = ctx.clips.get(&self.path).cloned().or_else(|| clips::item_of(&self.path));
        self.moved = ui.time();
        if ctx.demo() { return; }
        let file = std::fs::File::open(&self.path).ok().and_then(|f| mp4::Demuxer::open(std::io::BufReader::new(f)).ok());
        self.codec = file.as_ref().and_then(|d| Some(d.tracks()[d.video()?].codec));
        self.tracks = file.map(|d| d.tracks().iter().filter(|t| matches!(t.kind, TrackKind::Audio { .. })).map(|t| t.name.clone()).collect()).unwrap_or_default();
        self.strip = Some(Strip::read(&self.path, ctx.waker.clone()));
        self.make(ui, ctx);
        if let Some(p) = &mut self.play { p.play(); }
    }
    fn make(&mut self, ui: &Ui, ctx: &Ctx) {
        self.epoch = ui.device_epoch();
        let Some(d) = ui.d3d() else { return };
        let p = Playback::open(d, &self.path, ctx.waker.clone());
        p.set_volume(volume(ctx));
        self.play = Some(p);
    }
    fn to(&mut self, path: PathBuf, ui: &Ui, ctx: &mut Ctx) {
        let (looping, moved) = (self.looping, self.moved);
        *self = Player { looping, moved, ..Player::new(path) };
        self.start(ui, ctx);
    }
    /// The clip after or before this one in the library's order.
    fn beside(&self, ctx: &Ctx, by: i32) -> Option<PathBuf> {
        let all: Vec<&Item> = ctx.clips.items().iter().filter(|i| i.kind == Kind::Video).collect();
        let at = all.iter().position(|i| i.path == self.path)? as i32;
        all.get(usize::try_from(at + by).ok()?).map(|i| i.path.clone())
    }
    fn long(&self) -> Ticks { match &self.play { Some(p) if p.duration() > 0 => p.duration(), _ => self.item.as_ref().and_then(|i| i.seconds).map_or(0, |s| (s as f64 * SECOND as f64) as Ticks) } }
    fn time(&self) -> Ticks { self.dragging.unwrap_or_else(|| self.play.as_ref().map_or(0, |p| p.time())) }
    fn playing(&self) -> bool { self.play.as_ref().is_some_and(|p| p.playing()) }
    fn toggle(&mut self) { if let Some(p) = &mut self.play { if p.playing() { p.pause() } else { p.play() } } }
    fn seek(&mut self, t: Ticks) { if let Some(p) = &mut self.play { p.seek(t); } }
    fn say(&mut self, ui: &Ui, words: String, icon: &'static str) { self.said = Some((words, icon, ui.time())); }
    fn jump(&mut self, ui: &Ui, seconds: i64) {
        let to = (self.time() + seconds * SECOND).clamp(0, self.long());
        self.seek(to);
        self.say(ui, ltr(&format!("{}{} s", if seconds > 0 { "+" } else { "−" }, seconds.abs())), if seconds > 0 { "skip-forward" } else { "skip-back" });
    }
    fn set_volume(&mut self, ui: &Ui, ctx: &mut Ctx, v: f64) {
        ctx.settings.share.preview_volume = v.clamp(0.0, 1.0);
        ctx.settings.share.preview_muted = v <= 0.0;
        ctx.saved();
        self.volume_changed(ui, ctx);
    }
    fn volume_changed(&mut self, ui: &Ui, ctx: &Ctx) {
        let v = volume(ctx);
        if let Some(p) = &self.play { p.set_volume(v); }
        self.say(ui, ltr(&format!("{:.0}%", v * 100.0)), if v > 0.0 { "speaker-high" } else { "speaker-slash" });
    }

    fn keys(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let none = Mods::NONE;
        let full = ui.window().fullscreen;
        if ui.shortcut(vk::ESCAPE, none) { if full { ui.command(Cmd::Fullscreen(false)); } else if self.trim.take().is_none() { return false; } }
        if ui.shortcut(vk::SPACE, none) || ui.shortcut(b'K' as u16, none) { self.toggle(); let on = self.playing(); if self.play.as_ref().is_some_and(|p| !p.failed()) { self.say(ui, String::new(), if on { "play" } else { "pause" }); } }
        if ui.shortcut(b'F' as u16, none) { ui.command(Cmd::Fullscreen(!full)); }
        if ui.shortcut(b'M' as u16, none) { ctx.settings.share.preview_muted ^= true; ctx.saved(); self.volume_changed(ui, ctx); }
        let v = ctx.settings.share.preview_volume;
        if ui.shortcut(vk::UP, none) { self.set_volume(ui, ctx, v + 0.05); }
        if ui.shortcut(vk::DOWN, none) { self.set_volume(ui, ctx, v - 0.05); }
        // Right is later in every language: the bar runs that way too.
        for (k, s) in [(vk::LEFT, -5), (vk::RIGHT, 5), (b'J' as u16, -10), (b'L' as u16, 10)] { if ui.shortcut(k, none) { self.jump(ui, s); } }
        if ui.shortcut(vk::OEM_COMMA, none) && let Some(p) = &mut self.play { p.step(false); }
        if ui.shortcut(vk::OEM_PERIOD, none) && let Some(p) = &mut self.play { p.step(true); }
        for (k, faster) in [(vk::OEM_PERIOD, true), (vk::OEM_COMMA, false)] { if ui.shortcut(k, Mods::SHIFT) { self.change_speed(ui, faster); } }
        if ui.shortcut(vk::HOME, none) { self.seek(0); }
        if ui.shortcut(vk::END, none) { let l = self.long(); self.seek(l); }
        for n in 0..10u16 { if ui.shortcut(b'0' as u16 + n, none) || ui.shortcut(0x60 + n, none) { let l = self.long(); self.seek(l * n as i64 / 10); } }
        if ui.shortcut(b'E' as u16, none) { ctx.open_editor(&self.path); }
        if ui.shortcut(b'S' as u16, none) { ctx.open_share(vec![self.path.clone()]); }
        if ui.shortcut(b'D' as u16, Mods::CTRL) { self.star(ctx); }
        if ui.shortcut(vk::DELETE, none) && clips::has_bin(&self.path) && ctx.clips.get(&self.path).is_some() { return self.delete(ui, ctx); }
        for (k, by) in [(vk::PRIOR, -1), (vk::NEXT, 1)] { if ui.shortcut(k, none) && let Some(p) = self.beside(ctx, by) { self.to(p, ui, ctx); } }
        true
    }
    fn change_speed(&mut self, ui: &Ui, faster: bool) {
        let Some(p) = &mut self.play else { return };
        let at = SPEEDS.iter().position(|s| *s == p.speed()).unwrap_or(2);
        let to = SPEEDS[if faster { at.saturating_sub(1) } else { (at + 1).min(SPEEDS.len() - 1) }];
        p.set_speed(to);
        self.say(ui, speed_words(to), "gauge");
    }
    fn star(&mut self, ctx: &mut Ctx) { if let Some(i) = &mut self.item { i.starred ^= true; ctx.clips.star(vec![self.path.clone()], i.starred); } }
    /// Goes on with the next one; false: it was the last.
    fn delete(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let next = self.beside(ctx, 1).or_else(|| self.beside(ctx, -1));
        // Closed first, so the file can go.
        self.play = None;
        self.strip = None;
        let n = ctx.clips.delete(vec![self.path.clone()]);
        ui.toast(Toast::new(tf("clips.recycled", &[&rune_core::text::count("count.items", 1)])).action(t("editor.undo"), clips::UNDO_CODE + n));
        match next { Some(p) => { self.to(p, ui, ctx); true } None => false }
    }
    fn save_trim(&mut self, ctx: &Ctx) {
        let Some((a, b)) = self.trim else { return };
        let (from, to) = ((a * self.long() as f64) as Ticks, (b * self.long() as f64) as Ticks);
        let path = self.path.clone();
        let words = t("share.trim");
        self.trimming = Task::run(&ctx.waker, move || cut(&path, from, to, &words));
    }

    fn picture(&mut self, ui: &mut Ui) {
        let (tex, next) = self.play.as_mut().map_or((None, None), |p| p.picture());
        // A frame for each picture, and no more: a 60 fps clip does not draw a 240 Hz screen full. (A hair late: then it is surely due.)
        if let Some(ms) = next { ui.repaint_in((ms + 0.3).min(1000.0) / 1000.0); }
        let info = self.play.as_ref().and_then(|p| p.info());
        let failed = self.play.as_ref().is_some_and(|p| p.failed());
        let still = if tex.is_none() && !failed { self.item.clone().map(|i| ui.thumb(("thumb", i.path.clone(), i.time, i.size), move || clips::thumb(&i)).0).flatten() } else { None };
        let ink = ui.theme.on_video;
        let r = ui.canvas(lay().fill(), Sense::CLICK, |p, _| {
            let r = p.rect();
            if let (Some(t), Some(i)) = (&tex, &info) {
                let src = rect(0.0, 0.0, i.width as f32, i.height as f32);
                let sideways = i.rotation % 180 != 0;
                let shape = if sideways { src.h / src.w.max(1.0) } else { src.w / src.h.max(1.0) };
                let to = r.fit(shape, false);
                if i.rotation == 0 { p.video(t, Some(src), to, 0.0); } else {
                    let own = if sideways { Rect::around(to.center(), to.h, to.w) } else { to };
                    p.turn(i.rotation as f32, to.center(), |p| p.video(t, Some(src), own, 0.0));
                }
            } else if let Some(i) = &still { let to = r.fit(i.aspect(), false); p.image(i, to, 0.0, 1.0); }
            if failed { p.icon("file-video", Rect::around(r.center() - vec2(0.0, 40.0), 52.0, 52.0), ink.fade(0.5)); }
        });
        // A press plays or stops, two fill the screen, as everywhere.
        if r.double_clicked { let f = ui.window().fullscreen; ui.command(Cmd::Fullscreen(!f)); self.toggle(); } else if r.clicked { self.toggle(); }
        if failed {
            let path = self.path.clone();
            let codec = self.codec;
            let missing = *self.missing.get_or_insert_with(|| codec.and_then(missing_extension));
            ui.col(lay().fit().float(Align::Center, Align::Center).shift(0.0, 40.0).align(Align::Center).gap(14.0), |ui| {
                ui.text(Text::new(missing.map_or_else(|| t("viewer.cantPlay"), |m| tf("viewer.needsCodec", &[m.codec]))).size(15.0).color(ink));
                if let Some(m) = missing { if ui.primary(&t("viewer.getCodec")).clicked { rune_win::open(m.store); } }
                else if ui.primary(&t("viewer.openOther")).clicked { rune_win::open(&path); }
            });
        }
        if let Some((words, icon, at)) = &self.said {
            let past = (ui.time() - at) as f32;
            if past < 0.7 {
                let (veil, a) = (ui.theme.seek_tip, ((0.7 - past) / 0.25).min(1.0));
                if past > 0.45 { ui.repaint(); } else { ui.repaint_after(((0.45 - past) * 1000.0) as u32 + 5); }
                ui.row(lay().fit().h(52.0).min_w(52.0).pad_xy(16.0, 0.0).gap(10.0).center().radius(26.0).bg(veil).fade(a).float(Align::Center, Align::Center), |ui| { ui.icon(icon, 22.0, ink); if !words.is_empty() { ui.text(Text::new(words).size(16.0).semi().ltr().color(ink)); } });
            } else { self.said = None; }
        }
    }

    fn top(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut on = true;
        let ink = ui.theme.on_video;
        let full = ui.window().fullscreen;
        ui.row(lay().h(52.0).gap(10.0).pads(12.0, 6.0, if full { 12.0 } else { CAPTION }, 0.0).drag_window(), |ui| {
            if ui.icon_button("arrow-left", &t("viewer.back")).clicked { on = false; }
            ui.col(lay().grow().min_w(60.0), |ui| {
                if let Some(i) = &self.item {
                    ui.text(Text::new(&i.title).size(15.0).semi().color(ink));
                    let at = clips::local(i.time);
                    let (y, m, d) = at.date();
                    ui.text(Text::new(ltr(&format!("{y}-{m:02}-{d:02} {}:{:02} · {}", at.hour, at.minute, crate::shell::size_words(i.size)))).size(12.0).color(ink.fade(0.65)));
                }
            });
            if self.trim.is_some() { return; }
            let roomy = ui.size().x > 860.0;
            if ui.icon_toggle("star", &t("clips.keep"), 36.0, self.item.as_ref().is_some_and(|i| i.starred)).clicked { self.star(ctx); }
            if roomy { if Button::new(&t("share.trim")).icon("scissors").show(ui).clicked { self.begin_trim(); } } else if ui.icon_button("scissors", &t("share.trim")).clicked { self.begin_trim(); }
            if roomy { if Button::new(&t("viewer.edit")).icon("pencil-simple").show(ui).clicked { ctx.open_editor(&self.path); } } else if ui.icon_button("pencil-simple", &t("viewer.edit")).clicked { ctx.open_editor(&self.path); }
            if Button::new(&t("clips.share")).icon("share-fat").primary().show(ui).clicked { ctx.open_share(vec![self.path.clone()]); }
            let more = ui.icon_button("dots-three", &t("audio.more"));
            if more.clicked { self.more_open = !self.more_open; }
            let (mut open, mut gone) = (self.more_open, false);
            ui.menu(&more, &mut open, Side::BelowEnd, |m| {
                if m.item("copy", &t("share.copyFile")) && rune_share::files::copy_files(std::slice::from_ref(&self.path)) { m.ui().toast(Toast::good(t("viewer.copied"))); }
                if m.item("camera", &t("viewer.picture")) { self.save_picture(ctx); }
                if m.item("folder-open", &t("clips.show")) { reveal(&self.path); }
                if let Some(c) = self.item.as_ref().and_then(|i| i.camera.clone()) && m.item("video-camera", &t("clips.openCamera")) { ctx.open_player(c); }
                if clips::has_bin(&self.path) { m.line(); gone = m.danger("trash", &t("clips.recycle")); }
            });
            self.more_open = open;
            if gone && !self.delete(ui, ctx) { on = false; }
        });
        on
    }
    fn begin_trim(&mut self) { if self.long() > SECOND && !self.play.as_ref().is_some_and(|p| p.failed()) { if let Some(p) = &mut self.play { p.pause(); } self.trim = Some((0.0, 1.0)); } }
    /// The picture that shows, as a screenshot in the clip's folder.
    fn save_picture(&mut self, ctx: &Ctx) {
        let at = self.play.as_ref().and_then(|p| p.shown_at()).unwrap_or(0);
        let path = self.path.clone();
        if let Some(p) = &mut self.play { p.pause(); }
        self.shot = Task::run(&ctx.waker, move || {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let to = names::free(&path.with_file_name(format!("{stem}.png")), None);
            rune_media::thumbnail(&path, at, 8192).and_then(|i| rune_media::save_png(&to, &i)).inspect_err(|e| info!("picture of a clip: {e}")).is_ok()
        });
    }

    fn bar(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        // Nothing to steer in a file that does not play.
        if self.play.as_ref().is_some_and(|p| p.failed()) { return; }
        let ink = ui.theme.on_video;
        let long = self.long().max(1);
        ui.col(lay().pads(16.0, 26.0, 16.0, 12.0).gap(8.0), |ui| {
            self.strip_bar(ui, long);
            if self.trim.is_some() { self.trim_row(ui, ctx, long); return; }
            // A player reads left to right everywhere.
            ui.ltr(|ui| ui.row(lay().h(40.0).gap(4.0), |ui| {
                let on = self.playing();
                if play_button(ui, on) { self.toggle(); }
                for (by, icon, name) in [(-1, "skip-back", "viewer.previous"), (1, "skip-forward", "viewer.next")] {
                    let to = self.beside(ctx, by);
                    ui.enabled(to.is_some(), |ui| if ui.key(by, |ui| ui.icon_button(icon, &t(name))).clicked && let Some(p) = to { self.to(p, ui, ctx); });
                }
                let muted = ctx.settings.share.preview_muted || ctx.settings.share.preview_volume <= 0.0;
                if ui.icon_button(if muted { "speaker-slash" } else { "speaker-high" }, &t(if muted { "viewer.unmute" } else { "viewer.mute" })).clicked { ctx.settings.share.preview_muted ^= true; if ctx.settings.share.preview_volume <= 0.0 { ctx.settings.share.preview_volume = 1.0; } ctx.saved(); if let Some(p) = &self.play { p.set_volume(volume(ctx)); } }
                let mut v = if muted { 0.0 } else { ctx.settings.share.preview_volume };
                let s = Slider::new(&mut v, 0.0..=1.0).width(92.0).show_as(&|v| format!("{:.0}%", v * 100.0)).show(ui);
                if s.changed { (ctx.settings.share.preview_volume, ctx.settings.share.preview_muted) = (v, v <= 0.0); if let Some(p) = &self.play { p.set_volume(volume(ctx)); } }
                if s.settled() { ctx.saved(); }
                ui.space(8.0);
                ui.text(Text::new(format!("{} / {}", clock(self.time()), clock(long))).size(13.0).mono().ltr().color(ink));
                ui.spacer();
                for (on, icon, name) in [(false, "caret-left", "viewer.framePrevious"), (true, "caret-right", "editor.frameNext")] { if ui.key(on, |ui| ui.icon_button(icon, &t(name))).clicked && let Some(p) = &mut self.play { p.step(on); } }
                if self.tracks.len() > 1 { self.track_menu(ui); }
                let speed = self.play.as_ref().map_or(1.0, |p| p.speed());
                let b = Button::new(&speed_words(speed)).ghost().show(ui).tip(ui, t("viewer.speed"));
                if b.clicked { self.speed_open = !self.speed_open; }
                let (mut open, mut to) = (self.speed_open, None);
                ui.menu(&b, &mut open, Side::AboveCenter, |m| for s in SPEEDS { if m.check(&speed_words(s), s == speed) { to = Some(s); } });
                self.speed_open = open;
                if let (Some(s), Some(p)) = (to, &mut self.play) { p.set_speed(s); }
                if ui.icon_toggle("arrow-clockwise", &t("viewer.loop"), 36.0, self.looping).clicked { self.looping = !self.looping; }
                let full = ui.window().fullscreen;
                if ui.icon_button(if full { "corners-in" } else { "corners-out" }, &t(if full { "viewer.exitFull" } else { "viewer.fullScreen" })).clicked { ui.command(Cmd::Fullscreen(!full)); }
            }));
        });
    }
    fn track_menu(&mut self, ui: &mut Ui) {
        let now = self.play.as_ref().map_or(0, |p| p.track());
        let name = |n: usize| if n == 0 { t("viewer.soundAll") } else { self.tracks[n].trim().to_string() };
        let names: Vec<String> = (0..self.tracks.len()).map(|n| { let w = name(n); if w.is_empty() { tf("viewer.track", &[&(n + 1).to_string()]) } else { w } }).collect();
        let b = Button::new(&names[now.min(names.len() - 1)]).icon("waveform").ghost().show(ui).tip(ui, t("viewer.sound"));
        if b.clicked { self.sound_open = !self.sound_open; }
        let (mut open, mut to) = (self.sound_open, None);
        ui.menu(&b, &mut open, Side::AboveCenter, |m| for (n, w) in names.iter().enumerate() { if m.check(w, n == now) { to = Some(n); } });
        self.sound_open = open;
        if let (Some(n), Some(p)) = (to, &mut self.play) { p.set_track(n); }
    }

    /// The whole clip in small pictures: pressed or dragged on to look, its marks on top; the ends to pull while trimming.
    fn strip_bar(&mut self, ui: &mut Ui, long: Ticks) {
        let th = &ui.theme;
        let (back, shade, head, accent, tip_bg, gold, ink) = (th.strip, th.strip_shade, th.on_video, th.on_video_accent, th.seek_tip, th.warning, th.on_video);
        let time = self.time() as f64 / long as f64;
        let trim = self.trim;
        let marks: Vec<f32> = self.item.as_ref().map(|i| i.marks.iter().map(|m| (m * SECOND as f64 / long as f64) as f32).filter(|m| (0.0..=1.0).contains(m)).collect()).unwrap_or_default();
        let strip = self.strip.as_ref();
        let demo = if strip.is_none() { self.item.clone().and_then(|i| ui.thumb(("thumb", i.path.clone(), i.time, i.size), move || clips::thumb(&i)).0) } else { None };
        let get = |k: f32| strip.and_then(|s| s.at(k)).or_else(|| demo.clone());
        const EDGE: f32 = 9.0;
        let r = ui.ltr(|ui| ui.canvas(lay().h(48.0).wide(), Sense::CLICK | Sense::DRAG | Sense::MOVE, |p, r| {
            let all = p.rect();
            let b = all.shrink_xy(EDGE, 0.0);
            p.fill(b, 10.0, back);
            p.clip(b, 10.0, |p| {
                let w = get(0.5).map_or(80.0, |i| (b.h * i.aspect()).max(20.0));
                let n = (b.w / w).ceil().max(1.0) as usize;
                for i in 0..n { let x = b.x + i as f32 * w; if let Some(im) = get(((i as f32 + 0.5) * w / b.w).min(0.999)) { let q = rect(x, 0.0, w + 0.5, b.h); p.covered(&im, q, 0.0, 1.0); } }
                let x = |k: f64| b.x + b.w * k as f32;
                match trim {
                    Some((from, to)) => { p.fill(rect(b.x, 0.0, x(from) - b.x, b.h), 0.0, shade); p.fill(rect(x(to), 0.0, b.right() - x(to), b.h), 0.0, shade); }
                    // What is still to come is darker.
                    None => p.fill(rect(x(time), 0.0, b.right() - x(time), b.h), 0.0, shade),
                }
            });
            let x = |k: f64| b.x + b.w * k as f32;
            for m in &marks { let c = vec2(b.x + b.w * m, 0.0); p.fill(rect(c.x - 1.0, 0.0, 2.0, b.h), 1.0, gold); p.circle(c + vec2(0.0, 3.0), 4.0, gold); }
            if let Some((from, to)) = trim {
                let q = rect(x(from) - EDGE, 0.0, x(to) - x(from) + 2.0 * EDGE, b.h);
                p.stroke(q, 10.0, 2.5, accent);
                for at in [q.x, q.right() - EDGE] { p.fill(rect(at, 0.0, EDGE, b.h), 4.0, accent); p.fill(rect(at + EDGE / 2.0 - 1.0, b.h / 2.0 - 7.0, 2.0, 14.0), 1.0, back); }
            }
            let at = x(time);
            p.fill(rect(at - 1.5, -4.0, 3.0, b.h + 8.0), 1.5, head);
            if (r.over || r.dragged) && !r.rect.is_empty() {
                let k = ((r.local().x - b.x) / b.w).clamp(0.0, 1.0);
                let (w, c) = (176.0f32.min(b.w), b.x + b.w * k);
                let im = get(k);
                let h = im.as_ref().map_or(24.0, |i| w / i.aspect().max(0.4));
                let q = rect((c - w / 2.0).clamp(0.0, (all.w - w).max(0.0)), -h - 14.0, w, h);
                if let Some(i) = &im { p.shadow(q, 12.0, 14.0, 0.5); p.image(i, q, 12.0, 1.0); p.stroke(q, 12.0, 1.0, ink.fade(0.25)); }
                let words = clock((k as f64 * long as f64) as Ticks);
                let chip = Rect::around(vec2(q.center().x, q.bottom() - 16.0), 58.0, 22.0);
                p.fill(chip, 11.0, tip_bg);
                p.text(chip, Text::new(words).size(12.0).mono().center().ltr().color(ink));
                if !r.dragged { p.fill(rect(c - 0.5, 0.0, 1.0, b.h), 0.0, ink.fade(0.7)); }
            }
        }));
        let place = |x: f32| ((x - r.rect.x - EDGE) / (r.rect.w - 2.0 * EDGE).max(1.0)).clamp(0.0, 1.0) as f64;
        #[derive(Default, Clone, Copy, PartialEq)]
        enum Hold { #[default] Head, From, To }
        if r.pressed {
            let k = place(r.pointer.x);
            let near = |e: f64| ((k - e).abs() as f32 * r.rect.w) < 14.0;
            let hold = match trim { Some((_, b)) if near(b) => Hold::To, Some((a, _)) if near(a) => Hold::From, _ => Hold::Head };
            *ui.state::<Hold>(r.id) = hold;
            if hold == Hold::Head { self.resume = self.playing(); if let Some(p) = &mut self.play { p.pause(); } }
        }
        if r.down || r.drag_ended || r.clicked {
            let k = place(r.pointer.x);
            let least = (SECOND as f64 / 2.0 / long as f64).min(0.5);
            let k = match (*ui.state::<Hold>(r.id), &mut self.trim) {
                (Hold::From, Some((a, b))) => { *a = k.min(*b - least).max(0.0); *a }
                (Hold::To, Some((a, b))) => { *b = k.max(*a + least).min(1.0); *b }
                _ => k,
            };
            let t = (k * long as f64) as Ticks;
            // Each new place once: the decoder takes the newest and leaves the ones between.
            if self.dragging != Some(t) { self.dragging = Some(t); self.seek(t); }
        }
        if (r.drag_ended || r.clicked) && !r.down { self.dragging = None; if std::mem::take(&mut self.resume) && let Some(p) = &mut self.play { p.play(); } }
    }

    fn trim_row(&mut self, ui: &mut Ui, ctx: &mut Ctx, long: Ticks) {
        let Some((a, b)) = self.trim else { return };
        let ink = ui.theme.on_video;
        let at = |k: f64| clock((k * long as f64) as Ticks);
        ui.ltr(|ui| ui.row(lay().h(40.0).gap(10.0), |ui| {
            let on = self.playing();
            if play_button(ui, on) {
                // Plays the part that stays.
                let now = self.time() as f64 / long as f64;
                if !on && (now < a || now >= b - 0.002) { self.seek((a * long as f64) as Ticks); }
                self.toggle();
            }
            ui.text(Text::new(format!("{} – {}", at(a), at(b))).mono().ltr().color(ink));
            ui.text(Text::new(at(b - a)).mono().semi().ltr().color(ui.theme.on_video_accent));
            ui.spacer();
            if ui.button(&t("clips.cancel")).clicked { self.trim = None; }
            if Button::new(&t("viewer.trimSave")).icon("scissors").primary().busy(self.trimming.busy()).enabled(a > 0.0 || b < 1.0).show(ui).clicked { self.save_trim(ctx); }
        }));
    }
}

fn volume(ctx: &Ctx) -> f32 { if ctx.settings.share.preview_muted { 0.0 } else { ctx.settings.share.preview_volume as f32 } }
fn clock(t: Ticks) -> String { duration((t.max(0) / SECOND) as u64) }

/// The one that is pressed most: bigger than the others, on a disc, its mark filled.
fn play_button(ui: &mut Ui, on: bool) -> bool {
    let (id, ink) = (ui.id(), ui.theme.on_video);
    let name = t(if on { "viewer.pause" } else { "viewer.play" });
    let r = ui.canvas_id(id, lay().size(42.0, 42.0).radius(21.0), Sense::CLICK | Sense::FOCUS, |p, r| {
        let c = p.rect().center();
        let (h, k) = (p.anim(id.with("h"), r.hovered as u8 as f32, 140.0), p.anim(id.with("p"), r.down as u8 as f32, 90.0));
        p.circle(c, 21.0 - k, ink.fade(0.13 + 0.1 * h));
        if on { for x in [-4.5, 4.5] { p.fill(Rect::around(c + vec2(x, 0.0), 4.5, 16.0), 1.5, ink); } }
        else if let Some(shape) = p.polygon(&[c + vec2(-5.0, -8.0), c + vec2(9.0, 0.0), c + vec2(-5.0, 8.0)], true) { p.path(&shape, Vec2::ZERO, 1.0, ink); p.path_stroke(&shape, Vec2::ZERO, 1.0, 1.5, ink); }
    });
    ui.name(id, &name, Role::Button);
    r.tip(ui, name).clicked
}

/// A lossless copy of a part beside the clip: "<name> (Trim).mp4".
fn cut(path: &Path, from: Ticks, to: Ticks, word: &str) -> std::io::Result<PathBuf> {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let target = names::free(&path.with_file_name(format!("{}.mp4", names::sanitize(&format!("{stem} ({word})")))), None);
    let part = names::part(&target);
    let done = (|| {
        let input = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
        let out = std::io::BufWriter::with_capacity(1 << 20, std::fs::File::create(&part)?);
        mp4::cut(input, out, from, to)?.into_inner().map_err(|e| e.into_error())?.sync_data()?;
        names::settle(&part, &target, std::time::Duration::from_secs(3))
    })();
    if done.is_err() { let _ = std::fs::remove_file(&part); }
    done
}

impl Overlay for Player {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        if !self.started { self.start(ui, ctx); }
        // Another graphics device: the pictures are of the old one.
        if !ctx.demo() && self.epoch != ui.device_epoch() { let at = self.time(); self.play = None; self.make(ui, ctx); self.seek(at); }
        let failed = self.play.as_ref().is_some_and(|p| p.failed());
        if (failed || !ctx.front) && self.playing() { if let Some(p) = &mut self.play { p.pause(); } }
        if self.item.as_ref().is_none_or(|i| i.seconds.is_none()) && let Some(i) = ctx.clips.get(&self.path) { self.item = Some(i.clone()); }
        if self.playing() && self.dragging.is_none() {
            if let Some((a, b)) = self.trim { let l = self.long() as f64; if self.time() as f64 >= b * l { if let Some(p) = &mut self.play { p.pause(); } self.seek((a * l) as Ticks); } }
            else if self.play.as_ref().is_some_and(|p| p.ended()) { if self.looping { self.seek(0); } else if let Some(p) = &mut self.play { p.pause(); } }
        }
        match self.trimming.take() {
            Some(Ok(f)) => { self.trim = None; ctx.clips.look(); ui.toast(Toast::good(t("viewer.trimSaved"))); info!("trimmed: {}", f.display()); }
            Some(Err(e)) => { info!("trim: {e}"); ui.toast(Toast::bad(t(if e.raw_os_error() == Some(112) { "error.diskFull" } else { "error.generic" }))); }
            None => {}
        }
        if let Some(ok) = self.shot.take() { ui.toast(if ok { Toast::good(t("toast.shot")) } else { Toast::bad(t("toast.shotFailed")) }); }

        let mut on = true;
        if ctx.front { on = self.keys(ui, ctx); }
        let full = ui.window().fullscreen;
        let back = ui.theme.player;
        let r = ui.sensed_col(lay().fill().bg(back), Sense::MOVE, |ui, _| {
            // The bars' own colours are for a dark ground, whatever the theme.
            let own = ui.theme.clone();
            ui.theme = Theme { text: own.on_video, text2: own.on_video.fade(0.8), accent_text: own.on_video_accent, hover_fill: own.on_video.fade(0.1), ghost_hover: own.on_video.fade(0.18), press_fill: own.on_video.fade(0.08), icon_hover: own.on_video.fade(0.14), accent_chosen: own.on_video.fade(0.2), warning: Theme::own().warning, stroke_strong: own.on_video.fade(0.3), ..own.clone() };
            let awake = !full || !self.playing() || ui.time() - self.moved < 2.2 || self.speed_open || self.sound_open || self.more_open || self.dragging.is_some() || !ctx.front;
            if full {
                let k = ui.anim(Id::new("player-bars"), awake as u8 as f32, 220.0);
                self.picture(ui);
                if k > 0.01 {
                    let shade = back;
                    ui.col(lay().float(Align::Stretch, Align::Start).bg(Fill::down(shade.fade(0.85), shade.fade(0.0))).pads(0.0, 0.0, 0.0, 24.0).fade(k), |ui| on &= self.top(ui, ctx));
                    ui.col(lay().float(Align::Stretch, Align::End).bg(Fill::down(shade.fade(0.0), shade.fade(0.9))).fade(k), |ui| self.bar(ui, ctx));
                }
                if awake && self.playing() { ui.repaint_after(300); }
            } else {
                on &= self.top(ui, ctx);
                ui.stack(lay().grow(), |ui| self.picture(ui));
                self.bar(ui, ctx);
                ui.row(lay().float(Align::End, Align::Start), |ui| ui.caption_buttons());
            }
            ui.theme = own;
        });
        if r.over && (r.pointer - self.pointer).len() > 1.0 { (self.pointer, self.moved) = (r.pointer, ui.time()); }
        if !on && full { ui.command(Cmd::Fullscreen(false)); }
        on
    }
    fn hidden(&mut self) { if let Some(p) = &mut self.play { p.pause(); } }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Needs a clip: RUNE_TEST_CLIP, any H.264 file with sound of some 12 seconds.
    #[test]
    #[ignore = "needs RUNE_TEST_CLIP"]
    fn trims_beside_the_clip() {
        let clip = PathBuf::from(std::env::var_os("RUNE_TEST_CLIP").unwrap());
        let before = std::fs::metadata(&clip).unwrap().len();
        let (a, b) = (3 * SECOND, 7 * SECOND);
        let one = cut(&clip, a, b, "Trim").unwrap();
        let two = cut(&clip, a, b, "Trim").unwrap();
        assert!(one != two && one.parent() == clip.parent(), "{one:?} {two:?}");
        for f in [&one, &two] {
            let s = mp4::probe(f).unwrap().seconds;
            assert!((s - 4.0).abs() < 0.1, "{s}");
            std::fs::remove_file(f).unwrap();
        }
        assert_eq!(std::fs::metadata(&clip).unwrap().len(), before);
        // Nothing half made stays behind when it cannot be done.
        assert!(cut(&clip, b, a, "Trim").is_err());
        assert!(!std::fs::read_dir(clip.parent().unwrap()).unwrap().flatten().any(|e| names::is_part(&e.file_name().to_string_lossy())));
    }
}
