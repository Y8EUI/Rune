//! The first page: Rune's own ground, what is recorded now small in its corner, and the ring of light in its middle that saves it.
use crate::clips;
use crate::shell::{Ctx, Page, PageId, TOP, size_words};
use rune_core::ipc::Request;
use rune_core::library::{Item, Kind};
use rune_core::text::{duration, ltr, t, tf};
use rune_uikit::*;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

#[derive(Default)]
struct Here { stamp: u64, last: Option<Item>, only_one: bool, seen: Option<String>, menu: bool, live: Vec<crate::live::Live> }
pub fn page() -> Box<dyn Page> { Box::<Here>::default() }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Is { Unknown, Offline, Error, Starting, Paused, Off, Waiting, Active }
fn state(ctx: &Ctx) -> Is {
    let Some(s) = ctx.engine.status() else { return if ctx.engine.known() { Is::Offline } else { Is::Unknown } };
    if s.replay { Is::Active } else if s.error.is_some() && !s.recording && !s.paused && !s.waiting_for_game { Is::Error } else if !ctx.settings.replay.enabled { Is::Off } else if s.paused { Is::Paused } else if s.waiting_for_game { Is::Waiting } else { Is::Starting }
}
fn colour(is: Is, th: &Theme) -> Color { match is { Is::Active => th.success, Is::Error | Is::Offline => th.danger, Is::Paused | Is::Starting => th.warning, Is::Waiting | Is::Off | Is::Unknown => th.idle } }
/// The ring's own ground.
const DISC: Color = Color::rgb(0x0D1521);
/// How the page is laid out in this window.
struct Sizes { /** The ring, over all. */ d: f32, /** A side button's column. */ side: f32, /** The last clip and the numbers have room. */ corners: bool, foot: f32 }
fn sizes(w: Vec2) -> Sizes {
    let k = ((w.y - TOP) / 736.0).clamp(0.72, 1.0);
    Sizes { d: (264.0 * k).round(), side: if w.x < 860.0 { 92.0 } else { 112.0 }, corners: w.x >= 1080.0, foot: (58.0 * k).round() }
}

impl Page for Here {
    fn opened(&mut self, ctx: &mut Ctx) { ctx.engine.look_every(1000, true); }
    fn closed(&mut self, ctx: &mut Ctx) { ctx.engine.look_every(4000, false); }
    // The dunes lie under every theme.
    fn dark(&self) -> bool { true }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.find_last(ctx);
        ui.canvas(lay().over(), Sense::NONE, |p, _| crate::scene::draw(p));
        let z = sizes(ui.size());
        let own = ui.theme.light.then(|| std::mem::replace(&mut ui.theme, Theme::own()));
        ui.col(lay().float(Align::Stretch, Align::Start).pads(28.0, TOP + 12.0, 28.0, 0.0).gap(12.0).fade(ctx.there(1.9)), |ui| {
            now_line(ui, ctx);
            let told = ui.sensed_col(lay().wide().max_w(760.0).gap(10.0), Sense::NONE, |ui, _| { crate::share::cards(ui, ctx); notices(ui, ctx); });
            self.live_card(ui, ctx, told.rect.h);
        });
        if let Some(t) = own { ui.theme = t; }
        let mut act = None;
        self.sides(ui, ctx, &z, &mut act);
        self.ring(ui, ctx, &z, &mut act);
        if z.corners { self.last_clip(ui, ctx); numbers(ui, ctx); }
        if let Some(a) = act { ctx.engine.action(a); }
        if let Some(e) = ctx.engine.error() { ui.toast(Toast::bad(t(&e))); }
    }
}
/// Words over the dunes.
fn inks(th: &Theme) -> (Color, Color) { (th.on_video, th.on_video.fade(0.76)) }
/// The live picture's box: `told` is how tall the notices over it are. None: no room between them and the buttons.
fn live_box(w: Vec2, told: f32, shape: f32) -> Option<Vec2> {
    let wide = (w.x * 0.235).clamp(210.0, 400.0);
    let room = w.y - (TOP + 12.0 + 24.0 + 24.0 + told) - 236.0;
    let h = (wide / shape.clamp(0.5, 3.6)).min(room).min(wide * 0.7);
    (h >= 84.0).then(|| vec2((h * shape.clamp(0.5, 3.6)).round(), h.round()))
}

/// The gap between screens side by side.
const ROW_GAP: f32 = 12.0;
/// How high screens of these shapes stand beside each other, none higher than one alone. None: too small to be seen, or no room.
fn live_row(w: Vec2, told: f32, shapes: &[f32]) -> Option<f32> {
    let wide = (w.x * 0.46).min(w.x / 2.0 - 68.0).min(880.0) - ROW_GAP * (shapes.len() as f32 - 1.0);
    let room = w.y - (TOP + 12.0 + 24.0 + 24.0 + told) - 236.0;
    let h = (wide / shapes.iter().sum::<f32>().max(0.1)).min(room).min((w.x * 0.235).clamp(210.0, 400.0) * 9.0 / 16.0).floor();
    (h >= 54.0).then_some(h)
}
/// A picture on the page: a screen's name, its shape, and what it shows once that is there.
struct Seen { name: String, shape: f32, picture: Option<Texture> }

impl Here {
    /// The newest clip or screenshot: the recorder's own word first, as it is there before the folder was read.
    fn find_last(&mut self, ctx: &mut Ctx) {
        let folder = ctx.settings.clips();
        ctx.clips.watch(&folder);
        let said = ctx.engine.status().and_then(|s| s.last_clip.clone());
        if self.stamp == ctx.clips.stamp() && self.seen == said && (self.stamp != 0 || self.last.is_some()) { return; }
        (self.stamp, self.seen) = (ctx.clips.stamp(), said);
        let items = ctx.clips.items();
        self.only_one = items.iter().filter(|i| i.kind == Kind::Video).count() == 1;
        self.last = items.first().cloned();
        if !ctx.clips.ready() || self.last.is_none() { self.last = self.seen.as_ref().and_then(|p| clips::item_of(Path::new(p))).or(self.last.take()); }
    }

    /// What is recorded now, small under the line that names it: one picture, or the screens side by side as they stand on the desk.
    fn live_card(&mut self, ui: &mut Ui, ctx: &Ctx, told: f32) {
        // Not asked for where it has no room: the recorder then draws none.
        if live_box(ui.size(), told, 16.0 / 9.0).is_none() { return; }
        let all = self.live(ui, ctx);
        let shapes: Vec<f32> = all.iter().map(|x| x.shape).collect();
        let card = |ui: &mut Ui, x: &Seen, b: Vec2| ui.canvas(lay().size(b.x, b.y), Sense::NONE, |p, _| {
            let r = p.rect();
            p.shadow(r, 14.0, 18.0, 0.35);
            match &x.picture { Some(v) => p.video(v, None, r, 14.0), None => p.fill(r, 14.0, DISC.fade(0.72)) }
            p.stroke(r, 14.0, 1.5, Color(0x40FFFFFF));
        });
        if let [one] = &all[..] {
            if one.picture.is_some() && let Some(b) = live_box(ui.size(), told, one.shape) { card(ui, one, b); }
        } else if let Some(h) = live_row(ui.size(), told, &shapes) {
            let (veil, ink) = (ui.theme.seek_tip, ui.theme.on_video);
            ui.ltr(|ui| ui.row(lay().fit().gap(ROW_GAP).align(Align::Start), |ui| for (n, x) in all.iter().enumerate() {
                let b = vec2((h * x.shape).round(), h);
                ui.key(n, |ui| ui.stack(lay().size(b.x, b.y), |ui| {
                    card(ui, x, b);
                    // Which one it is, on the picture: under it the words would lie on the sun.
                    ui.row(lay().fit().h(20.0).max_w(b.x - 12.0).pad_xy(8.0, 0.0).radius(10.0).bg(veil).float(Align::Start, Align::End).shift(6.0, -6.0).align(Align::Center), |ui| { ui.text(Text::new(&x.name).size(11.0).medium().ltr().color(ink)); });
                }));
            }));
        }
    }

    /// The pictures of what is recorded now, while something is. They move while the window is looked at.
    fn live(&mut self, ui: &mut Ui, ctx: &Ctx) -> Vec<Seen> {
        let of = |v: Texture| { let z = v.size(); Seen { name: String::new(), shape: (z.x / z.y.max(1.0)).clamp(0.5, 3.6), picture: Some(v) } };
        #[cfg(debug_assertions)]
        if ctx.demo() {
            if std::env::var_os("RUNE_LIVE").is_none() { return vec![]; }
            let n: usize = std::env::var("RUNE_SCREENS").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
            let made: Vec<Seen> = [("MSI MP251", 16.0 / 9.0), ("Odyssey G65B", 16.0 / 9.0), ("ROG Swift", 9.0 / 16.0)].into_iter().take(n).filter_map(|(name, shape)| Some(Seen { name: name.into(), shape, ..of(crate::live::made_up(ui.d3d()?)?) })).collect();
            return made;
        }
        if !ctx.engine.status().is_some_and(|s| s.replay || s.recording) { self.live.clear(); return vec![]; }
        let told = ctx.engine.preview();
        let (device, epoch) = (ui.d3d().cloned(), ui.device_epoch());
        self.live.resize_with(told.screens.len().max(1), Default::default);
        let all = if told.screens.is_empty() { self.live[0].picture(device.as_ref(), epoch, told.picture).map(of).into_iter().collect() } else {
            // A screen's place is there before its picture is: nothing moves when it comes.
            self.live.iter_mut().zip(&told.screens).map(|(l, x)| Seen { name: x.name.clone(), shape: (x.width as f32 / x.height.max(1) as f32).clamp(0.5, 3.6), picture: l.picture(device.as_ref(), epoch, x.picture) }).collect()
        };
        if told.picture.is_some() || !told.screens.is_empty() {
            let watch: Vec<_> = self.live.iter().map(|l| l.watch(&ctx.engine)).collect();
            // Every one is looked at: one that changed does not hide the next.
            ui.live(if ui.window().active { 66 } else { 250 }, move || watch.iter().fold(false, |any, w| w() | any));
        }
        all
    }

    /// The ring: it fills with light as the replay does, and saves it when it is pressed. When nothing can be saved it says why, and
    /// a press does what helps.
    fn ring(&mut self, ui: &mut Ui, ctx: &mut Ctx, z: &Sizes, act: &mut Option<&'static str>) {
        let is = state(ctx);
        let (held, target) = ctx.engine.status().map_or((0, 0), |s| (s.replay_seconds.min(s.replay_target), s.replay_target.max(1)));
        let (word, line) = match is {
            Is::Active => (t("home.save"), tf("home.last", &[&ltr(&duration(held as u64))])),
            Is::Paused => (t("tray.resume"), t("status.paused")),
            Is::Offline => (t("status.start"), t("status.offline")),
            Is::Error => (t("status.restart"), t("status.error")),
            Is::Off => (t("nav.quality"), t("status.off")),
            Is::Waiting => (String::new(), t("status.waiting")),
            Is::Starting | Is::Unknown => (String::new(), t("status.starting")),
        };
        let key = match is { Is::Active => ctx.settings.hotkeys.save.clone(), Is::Paused => ctx.settings.hotkeys.toggle_buffer.clone(), _ => String::new() };
        let light = is == Is::Active;
        // It comes in a sweep, then steps with each second: gliding from one to the next would draw the page without a pause until the replay is full.
        let k = ui.anim(Id::new("held"), light as u8 as f32, 600.0) * held as f32 / target as f32;
        let glow = ui.anim(Id::new("glow"), light as u8 as f32, 500.0);
        let d = z.d;
        // A picked colour too dark for the disc gives way to our own.
        let tone = if ui.theme.on_video_accent.contrast(DISC) >= 5.5 { ui.theme.on_video_accent } else { Theme::own().on_video_accent };
        let (ink, quiet) = (ui.theme.on_video, ui.theme.on_video.fade(0.66));
        let spot = if is == Is::Error || is == Is::Offline { Theme::own().danger } else { tone };
        let does = !word.is_empty();
        let r = ui.sensed_col(lay().size(d, d).radius(d / 2.0).center().gap(2.0).pad_xy(d * 0.14, 0.0).float(Align::Center, Align::End).shift(0.0, -z.foot).fade(ctx.there(1.6)).zoom(crate::entrance::ring_zoom(ctx.entering())), if does { Sense::CLICK | Sense::FOCUS } else { Sense::NONE }, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered && does);
            let press = ui.anim(r.id.with("p"), r.down as u8 as f32, 90.0);
            ui.canvas(lay().over(), Sense::NONE, |p, _| {
                let c = p.rect().center();
                let rim = d / 2.0 - 8.0;
                // Its light falls on what is round it.
                if glow > 0.0 { p.circle(c, rim * 1.42, Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: tone.fade((0.62 + 0.25 * h) * glow), b: tone.fade(0.0) }); }
                p.circle(c, rim, DISC.mix(Color::rgb(0x1C2C40), h * 0.8 - press * 0.4));
                p.ring(c, rim, 7.0, Color::rgb(0x3A4757));
                if k > 0.004 {
                    // Clockwise from the top in every language, as a clock.
                    p.arc(c, rim, 0.0, k, 7.0, Color::rgb(0xFFD79C));
                    let (s, q) = (k * std::f32::consts::TAU).sin_cos();
                    p.flare(vec2(c.x + rim * s, c.y - rim * q), 24.0);
                }
            });
            if light {
                // As big as the ring has room for: "Save" and "Enregistrer" alike.
                let wide = ui.measure(Text::new(&word).size(d * 0.145).bold()).x;
                ui.text(Text::new(&word).size(d * 0.145 * (d * 0.7 / wide.max(1.0)).min(1.0)).bold().color(ink).line_height(d * 0.2));
                ui.text(Text::new(&line).size(d * 0.06).medium().color(tone).center().lines(2));
            } else {
                ui.text(Text::new(&line).size(if does { d * 0.055 } else { d * 0.075 }).medium().color(if does { quiet } else { ink }).center().lines(3));
                if does { ui.text(Text::new(&word).size(d * 0.08).semi().color(spot).center().lines(2)); }
            }
            if !key.is_empty() { ui.space(d * 0.02); ui.text(Text::new(&key.replace('+', " ")).size(13.0).ltr().color(quiet)); }
        });
        ui.name(r.id, if does { &word } else { &line }, Role::Button);
        ui.mark(r.id, "#save");
        if r.clicked {
            match is {
                Is::Active => *act = Some("save"),
                Is::Paused => *act = Some("toggle"),
                Is::Offline => ctx.engine.start(),
                Is::Error => ctx.engine.send(Request::Restart),
                Is::Off => ctx.go(PageId::Replay),
                _ => {}
            }
        }
        // The other lengths to save: a menu, as each has its own key too.
        let h = ctx.settings.hotkeys.clone();
        let quick = ctx.settings.replay.quick_enabled;
        if light && (quick || !h.lengths.is_empty()) {
            let (veil, line) = (Color::rgb(0x1C2A3B), Color::rgb(0x4A6076));
            let name = t("hotkeys.saveLastLabel");
            let r = ui.sensed_row(lay().size(38.0, 38.0).radius(19.0).center().bg(veil).stroke(line, 1.0).float(Align::Center, Align::End).shift(d * 0.36, -z.foot - d * 0.06).fade(ctx.there(1.9)), Sense::CLICK | Sense::FOCUS, |ui, r| {
                let h = ui.fade(r.id.with("h"), r.hovered);
                ui.icon("dots-three", 22.0, ink.fade(0.75 + 0.25 * h));
            });
            ui.name(r.id, &name, Role::Button);
            ui.tip(&r, name);
            if r.clicked { self.menu = !self.menu; }
            ui.menu(&r, &mut self.menu, Side::Above, |m| {
                if quick && m.item_keys("lightning", &tf("tray.quick", &[&ltr(&duration(ctx.settings.replay.quick_seconds as u64))]), &h.quick, true) { *act = Some("quick"); }
                for (n, l) in h.lengths.iter().enumerate() { if m.item_keys("clock-counter-clockwise", &tf("hotkeys.saveLast", &[&ltr(&duration(l.seconds as u64))]), &l.key, true) { *act = Some(["length1", "length2", "length3"][n.min(2)]); } }
            });
        }
    }

    /// Two round buttons on either side of the ring.
    fn sides(&mut self, ui: &mut Ui, ctx: &mut Ctx, z: &Sizes, act: &mut Option<&'static str>) {
        let s = ctx.engine.status();
        let (on, recording, held) = s.map_or((false, false, false), |s| (true, s.recording, s.recording_paused));
        let (paused, time) = (s.is_some_and(|s| s.paused), s.map_or(0, |s| s.recording_seconds as u64));
        let h = ctx.settings.hotkeys.clone();
        let ink = inks(&ui.theme);
        let red = Theme::own().danger;
        let plain = ui.theme.on_video;
        let mut length = false;
        let come = ctx.there(1.75);
        ui.row(lay().fade(come).float(Align::Stretch, Align::End).shift(0.0, -z.foot - z.d * 0.16 + 16.0 * (1.0 - come)).justify(Justify::Center).align(Align::Start).gap(0.0), |ui| {
            if recording {
                let words = ltr(&duration(time));
                if side(ui, z, &t("tray.recordStop"), &words, Mark::Icon("stop", Color::WHITE, Some(red)), ink, true) { *act = Some("record"); }
            } else if side(ui, z, &t("status.record"), &h.record.replace('+', " "), Mark::Icon("record", red, None), ink, on) { *act = Some("record"); }
            if side(ui, z, &t("status.shot"), &h.screenshot.replace('+', " "), Mark::Icon("camera", plain, None), ink, on) { *act = Some("screenshot"); }
            ui.space(z.d + 32.0);
            if recording {
                let (words, icon) = if held { ("home.go", "play") } else { ("home.pause", "pause") };
                if side(ui, z, &t(words), &h.effective_pause().replace('+', " "), Mark::Icon(icon, plain, None), ink, true) { *act = Some("pauseRecord"); }
            } else {
                let (words, icon) = if paused { ("home.go", "play") } else { ("home.pause", "pause") };
                if side(ui, z, &t(words), &h.toggle_buffer.replace('+', " "), Mark::Icon(icon, plain, None), ink, on && ctx.settings.replay.enabled) { *act = Some("toggle"); }
            }
            length = side(ui, z, &t("capture.length"), &t("home.change"), Mark::Words(duration(ctx.settings.replay.seconds as u64)), ink, true);
        });
        if length { ctx.go(PageId::Replay); }
    }

    /// The newest clip or screenshot: a press opens it, and what is done most with it shows when the pointer is on it.
    fn last_clip(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let Some(i) = self.last.clone() else { return };
        let (ink, quiet) = inks(&ui.theme);
        let video = i.kind == Kind::Video;
        let first = self.only_one && video;
        let mut open = false;
        let w = if ui.size().x < 1240.0 { 150.0 } else { 186.0 };
        let come = ctx.there(1.9);
        ui.col(lay().w(w).gap(3.0).fade(come).float(Align::End, Align::End).shift(-28.0, -26.0 + 16.0 * (1.0 - come)), |ui| {
            let r = ui.sensed_col(lay().size(w, (w * 0.5625).round()).radius(12.0).clip().stroke(Color(0x40FFFFFF), 1.5), Sense::CLICK | Sense::FOCUS, |ui, r| {
                let zoom = 1.0 + 0.05 * ui.anim(r.id.with("z"), r.hovered as u8 as f32, 200.0);
                let item = i.clone();
                Thumb::new(("hero", &i.path, i.time, i.size)).lay(lay().over()).radius(12.0).icon("film-strip").zoom(zoom).show(ui, move || big(&item));
                // `over`, not `hovered`: a press on one of the buttons is not the picture's own, and they must still be there when it ends.
                // The keyboard stands on them too.
                let on_them = r.id.with("on them");
                if r.over || r.focused || *ui.state::<bool>(on_them) {
                    ui.row(lay().fit().gap(6.0).float(Align::Center, Align::End).shift(0.0, -8.0), |ui| {
                        let share = video_button(ui, "share-fat", &t("clips.share"));
                        let edit = video_button(ui, "pencil-simple", &t("viewer.edit"));
                        let show = video_button(ui, "folder-open", &t("clips.show"));
                        *ui.state::<bool>(on_them) = share.focused || edit.focused || show.focused;
                        if share.clicked { ctx.open_share(vec![i.path.clone()]); }
                        if edit.clicked { ctx.open_editor(&i.path); }
                        if show.clicked { reveal(&i.path); }
                    });
                }
            });
            let words = t(if first { "welcome.ready" } else if video { "status.lastClip" } else { "status.lastShot" });
            ui.name(r.id, &words, Role::Button);
            open = r.clicked;
            ui.space(4.0);
            ui.text(Text::new(&words).semi().color(ink));
            let at = clips::local(i.time);
            ui.text(Text::new(format!("{} · {}", i.title, ltr(&format!("{}:{:02}", at.hour, at.minute)))).size(12.0).color(quiet));
        });
        if open { ctx.open_player(&i.path); }
    }
}

/// What a round button carries.
enum Mark<'a> { Icon(&'a str, Color, /** Filled. */ Option<Color>), Words(String) }
/// A round button with its name and a smaller line under it. Whether it was pressed.
fn side(ui: &mut Ui, z: &Sizes, words: &str, under: &str, mark: Mark, (ink, quiet): (Color, Color), on: bool) -> bool {
    ui.key(words, |ui| {
        let r = ui.sensed_col(lay().w(z.side).align(Align::Center).gap(1.0).pad_xy(4.0, 0.0).radius(16.0).fade(if on { 1.0 } else { 0.45 }), if on { Sense::CLICK | Sense::FOCUS } else { Sense::NONE }, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered);
            let press = ui.anim(r.id.with("p"), r.down as u8 as f32, 90.0);
            let (veil, line) = (Color(0xD91C2A3B).mix(Color(0xF02C4058), h), Color::rgb(0x4A6076).mix(Color::rgb(0x8AA2B8), h));
            ui.canvas(lay().size(62.0, 62.0).zoom(1.0 - 0.05 * press), Sense::NONE, |p, _| {
                let c = p.rect().center();
                let (veil, line) = match mark { Mark::Icon(_, _, Some(f)) => (f, f), _ => (veil, line) };
                p.circle(c, 30.5, veil);
                p.ring(c, 30.5, 1.0, line);
                match &mark {
                    Mark::Icon("record", c2, _) => p.circle(c, 8.0, *c2),
                    Mark::Icon("stop", c2, _) => p.fill(Rect::around(c, 17.0, 17.0), 3.0, *c2),
                    Mark::Icon("pause", c2, _) => for x in [-5.5, 5.5] { p.fill(Rect::around(c + vec2(x, 0.0), 5.5, 19.0), 1.8, *c2); },
                    Mark::Icon(i, c2, _) => p.icon(i, Rect::around(c, 25.0, 25.0), *c2),
                    Mark::Words(w) => { let ink = p.theme().on_video; let r = p.rect(); p.text(r, Text::new(w.as_str()).size(if w.len() > 4 { 14.0 } else { 17.0 }).bold().ltr().center().color(ink)); }
                }
            });
            ui.space(6.0);
            ui.text(Text::new(words).size(13.5).medium().color(ink).center().lines(2));
            if !under.is_empty() { ui.text(Text::new(under).size(12.0).color(quiet).center()); }
        });
        ui.name(r.id, words, Role::Button);
        ui.mark(r.id, words);
        r.clicked
    })
}

/// What the recorder does now, in one line.
fn now_line(ui: &mut Ui, ctx: &Ctx) {
    let is = state(ctx);
    let (ink, quiet) = inks(&ui.theme);
    let c = &ui.theme;
    let c = if is == Is::Active { c.danger } else { colour(is, c) };
    let words = t(match is { Is::Unknown | Is::Starting => "status.starting", Is::Offline => "status.offline", Is::Error => "status.error", Is::Paused => "status.paused", Is::Off => "status.off", Is::Waiting => "status.waiting", Is::Active => "status.preview" });
    let game = ctx.engine.status().filter(|_| is == Is::Active).map(|s| s.game.clone()).unwrap_or_default();
    ui.row(lay().h(24.0).gap(10.0), |ui| {
        ui.canvas(lay().size(16.0, 16.0), Sense::NONE, |p, _| { let m = p.rect().center(); p.circle(m, 8.0, c.fade(0.25)); p.circle(m, 4.0, c); });
        ui.text(Text::new(words).size(14.0).medium().color(ink));
        if !game.is_empty() { ui.text(Text::new("·").size(14.0).color(quiet)); ui.text(Text::new(game).size(14.0).color(quiet)); }
    });
}

/// A round button over a picture.
pub fn video_button(ui: &mut Ui, icon: &str, name: &str) -> Response {
    ui.key(icon, |ui| {
        let (veil, ink) = (ui.theme.seek_tip, ui.theme.on_video);
        let id = ui.id();
        let r = ui.canvas_id(id, lay().size(32.0, 32.0).radius(16.0), Sense::CLICK | Sense::FOCUS, |p, r| {
            let c = p.rect().center();
            let h = p.anim(id.with("h"), r.hovered as u8 as f32, 140.0);
            p.circle(c, 16.0, veil);
            p.circle(c, 16.0, ink.fade(0.16 * h));
            p.icon(icon, Rect::around(c, 17.0, 17.0), ink);
        });
        ui.name(id, name, Role::Button);
        r.tip(ui, name)
    })
}
pub fn reveal(path: &Path) {
    // Explorer with the file chosen.
    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn();
}

/// The last clip's picture, for the corner on a screen at twice the size.
fn big(i: &Item) -> Option<Pixels> {
    if !i.local || i.path.starts_with(r"C:\demo") { return clips::thumb(i); }
    clips::media();
    let p = match i.kind { Kind::Picture => rune_media::images::load_fit(&i.path, 480, 480), Kind::Video => rune_media::Thumbnailer::keys(&i.path, 480).and_then(|mut t| { let at = t.duration() / 2; t.near(at) }) }.ok()?;
    Some(Pixels { w: p.width, h: p.height, bgra: p.pixels })
}

/// What it costs, small in the corner.
fn numbers(ui: &mut Ui, ctx: &Ctx) {
    let (ink, quiet) = inks(&ui.theme);
    let load = ctx.engine.load();
    let none = || "–".to_string();
    let s = ctx.engine.status().filter(|s| (s.replay || s.recording) && s.height > 0);
    let all = [
        (t("load.cpu"), load.map_or_else(none, |l| format!("{:.1}%", l.cpu))),
        (t("status.memory"), load.filter(|l| l.memory > 0).map_or_else(none, |l| size_words(l.memory))),
        (t("nav.quality"), s.map_or_else(none, |s| format!("{}p · {}", s.height, s.fps.round() as u32))),
    ];
    let come = ctx.there(1.9);
    let r = ui.sensed_col(lay().w(150.0).gap(5.0).fade(come).float(Align::Start, Align::End).shift(28.0, -26.0 + 16.0 * (1.0 - come)), Sense::HOVER, |ui, _| for (label, value) in all {
        ui.row(lay().gap(8.0), |ui| {
            ui.text_in(Text::new(label).color(quiet), lay().grow());
            ui.text(Text::new(value).semi().ltr().color(ink));
        });
    });
    // What records, for who wants to know.
    if let Some(s) = s.filter(|s| !s.encoder.is_empty()) {
        let gpu = s.gpu.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
        ui.tip(&r, ltr(&[s.encoder.as_str(), gpu.trim()].iter().filter(|w| !w.is_empty()).copied().collect::<Vec<_>>().join(" • ")));
    }
}

/// What needs the user, each with the way out of it.
fn notices(ui: &mut Ui, ctx: &mut Ctx) {
    enum Fix { Go(PageId), Folder, Cpu, None }
    let mut all: Vec<(ToastKind, String, String, Fix)> = vec![];
    if ctx.engine.original_runs() { all.push((ToastKind::Warning, t("status.originalRuns"), t("status.changeKeys"), Fix::Go(PageId::Hotkeys))); }
    if let Some(s) = ctx.engine.status() {
        if let Some(e) = s.error.as_ref().filter(|e| **e != t("status.error")) {
            let (words, fix) = match s.error_fix.as_str() {
                "capture" => (t("nav.capture"), Fix::Go(PageId::Capture)),
                "quality" => (t("nav.quality"), Fix::Go(PageId::Quality)),
                "folder" => (t("status.chooseFolder"), Fix::Folder),
                "audio" => (t("nav.audio"), Fix::Go(PageId::Audio)),
                "cpu" => (t("quality.onCpu"), Fix::Cpu),
                _ => (String::new(), Fix::None),
            };
            all.push((ToastKind::Warning, e.clone(), words, fix));
        }
        if !s.keys_taken.is_empty() { all.push((ToastKind::Info, tf("status.keysTaken", &[&ltr(&s.keys_taken.join(", "))]), t("status.changeKeys"), Fix::Go(PageId::Hotkeys))); }
    }
    // Two at most, the graver first: the page stays what it is for.
    for (n, (kind, words, button, fix)) in all.into_iter().take(2).enumerate() {
        let th = &ui.theme;
        let (icon, ink) = if kind == ToastKind::Info { ("keyboard", th.text2) } else { ("warning", th.warning) };
        ui.key(n, |ui| ui.row(lay().min_h(48.0).pads(16.0, 7.0, 8.0, 7.0).gap(12.0).radius(18.0).bg(Color::rgb(0x142231).mix(ink, 0.14).fade(0.88)), |ui| {
            ui.icon(icon, 20.0, ink);
            ui.text_in(Text::new(&words).wrap(), lay().grow());
            if !button.is_empty() && Button::new(&button).small().show(ui).clicked { match fix { Fix::Go(p) => ctx.go(p), Fix::Folder => choose_folder(ui, ctx), Fix::Cpu => { ctx.settings.video.on_cpu = true; ctx.saved(); } Fix::None => {} } }
        }));
    }
    let mut picking = ctx.take::<Picking>();
    if let Some(done) = picking.0.take() { if let Some(p) = done.and_then(|p| p.to_str().map(String::from)) { ctx.settings.output.folder = p; ctx.saved(); } }
    ctx.put(picking);
}
#[derive(Default)]
struct Picking(crate::shell::Task<Option<PathBuf>>);
/// Windows's folder dialog on a thread of its own; `notices` takes the answer.
fn choose_folder(ui: &Ui, ctx: &mut Ctx) {
    let task = crate::pages::parts::pick(ui, crate::pages::parts::Pick::Folder, Some(ctx.settings.clips()));
    ctx.put(Picking(task));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_live_picture_keeps_clear_of_the_buttons_and_of_the_notices() {
        for size in [vec2(720.0, 520.0), vec2(1120.0, 740.0), vec2(1280.0, 800.0), vec2(2560.0, 1300.0)] {
            for told in [0.0, 48.0, 106.0, 300.0] {
                for shape in [4.0 / 3.0, 16.0 / 9.0, 32.0 / 9.0, 9.0 / 16.0] {
                    let Some(b) = live_box(size, told, shape) else { continue };
                    let z = sizes(size);
                    assert!(TOP + 60.0 + told + b.y <= size.y - 236.0 + 0.6 && b.y >= 84.0, "{size:?} {told} {b:?}");
                    assert!((b.x / b.y - shape).abs() < 0.03 && 28.0 + b.x <= size.x / 2.0 - 40.0 && z.d > 0.0, "{size:?} {shape} {b:?}");
                }
            }
        }
        let wide = 16.0 / 9.0;
        for size in [vec2(860.0, 600.0), vec2(1120.0, 740.0), vec2(1280.0, 800.0), vec2(2560.0, 1300.0)] {
            for shapes in [&[wide, wide][..], &[wide, 9.0 / 16.0], &[wide, wide, wide], &[32.0 / 9.0, wide], &[wide; 4]] {
                let Some(h) = live_row(size, 0.0, shapes) else { assert!(size.x < 1000.0 || shapes.len() > 3, "{size:?} {shapes:?}"); continue };
                let all = shapes.iter().map(|s| (h * s).round()).sum::<f32>() + ROW_GAP * (shapes.len() as f32 - 1.0);
                assert!(28.0 + all <= size.x / 2.0 - 36.0 && TOP + 60.0 + h <= size.y - 236.0 + 0.6, "{size:?} {shapes:?}: {h}");
            }
        }
        assert!(live_box(vec2(720.0, 520.0), 0.0, 16.0 / 9.0).is_some() && live_box(vec2(720.0, 520.0), 200.0, 16.0 / 9.0).is_none());
    }
}
