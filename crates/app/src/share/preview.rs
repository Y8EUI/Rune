//! The clip in the sharing panel: its picture with the 9:16 frame, playing the cut with its sound, and the strip to trim it on.
//! Stills come from a thread that sleeps unless one is asked for; the player exists from the first time something is played.
use super::model::{Share, tenths};
use crate::playback::Playback;
use rune_core::packet::{SECOND, Ticks};
use rune_core::text::t;
use rune_media::Thumbnailer;
use rune_uikit::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// Pictures on the strip.
const STRIP: usize = 10;
/// The big still's width in pixels.
const BIG: u32 = 1280;
/// After a drag rests this long the exact picture is read; while it moves the key picture before it.
const REST: f64 = 0.15;
/// A handle's width.
const EDGE: f32 = 12.0;

type Still = Option<Image>;
#[derive(Default)]
struct Asked { quit: bool, want: Option<(f64, bool)>, strip: Vec<(usize, Still)>, still: Still }
struct Shared { s: Mutex<Asked>, stir: Condvar, waker: Waker }
impl Shared { fn held(&self) -> MutexGuard<'_, Asked> { self.s.lock().unwrap_or_else(|e| e.into_inner()) } }
fn ticks(s: f64) -> Ticks { (s * SECOND as f64) as Ticks }
fn image(i: rune_media::Image) -> Still { Image::from_bgra(i.width, i.height, i.pixels) }

/// The strip first, then whatever is asked; the reader is let go when nothing was for a few seconds.
fn read(sh: &Shared, path: &Path, seconds: f64) {
    rune_win::com(true);
    let mut big: Option<Thumbnailer> = None;
    let mut small = Thumbnailer::keys(path, 192).inspect_err(|e| rune_core::info!("share strip: {e}")).ok();
    let mut next = 0;
    loop {
        let want = {
            let mut s = sh.held();
            loop {
                if s.quit { return; }
                if let Some(w) = s.want.take() { break Some(w); }
                if small.is_some() { break None; }
                let idle = big.is_none();
                s = if idle { sh.stir.wait(s).unwrap_or_else(|e| e.into_inner()) } else {
                    let (g, late) = sh.stir.wait_timeout(s, Duration::from_secs(4)).unwrap_or_else(|e| e.into_inner());
                    if late.timed_out() && g.want.is_none() && !g.quit { big = None; }
                    g
                };
            }
        };
        if let Some((at, exact)) = want {
            if big.is_none() { big = Thumbnailer::open(path, BIG).ok(); }
            let Some(b) = &mut big else { continue };
            let at = ticks(at.min(seconds - 0.05).max(0.0));
            let i = if exact { b.at(at) } else { b.near(at) };
            if let Ok(i) = i { sh.held().still = image(i); sh.waker.wake(); }
            continue;
        }
        if let Some(r) = &mut small {
            let i = r.near(ticks((next as f64 + 0.5) * seconds / STRIP as f64)).ok().and_then(image);
            sh.held().strip.push((next, i));
            sh.waker.wake();
            next += 1;
        }
        if next >= STRIP { small = None; }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Grab { None, Press(f32), Range(f64), Head }
pub struct Preview {
    path: PathBuf,
    shared: Option<Arc<Shared>>,
    strip: Vec<Still>,
    still: Still,
    play: Option<Playback>,
    epoch: u64,
    /// The player's picture is the one to show (a still is, once the cut or the playhead was moved).
    live: bool,
    pub head: f64,
    grab: Grab,
    /// Taken this far from the 9:16 frame's middle.
    crop: Option<f32>,
    /// The exact picture is due at this time.
    settle: Option<(f64, f64)>,
    /// The volume as the player has it.
    volume: f32,
    sound: Option<usize>,
}
impl Preview {
    /// `s` was read already. `demo`: nothing is read or started.
    pub fn new(s: &Share, waker: &Waker, demo: bool) -> Preview {
        let mut p = Preview { path: s.path.clone(), shared: None, strip: vec![None; STRIP], still: None, play: None, epoch: 0, live: false, head: s.start, grab: Grab::None, crop: None, settle: None, volume: -1.0, sound: None };
        if demo || s.clip.is_none() { return p; }
        crate::clips::media();
        let sh = Arc::new(Shared { s: Mutex::new(Asked { want: Some((s.start, true)), ..Default::default() }), stir: Condvar::new(), waker: waker.clone() });
        let (me, path, seconds) = (sh.clone(), s.path.clone(), s.seconds());
        match std::thread::Builder::new().name("share pictures".into()).spawn(move || read(&me, &path, seconds)) { Ok(_) => p.shared = Some(sh), Err(e) => rune_core::warn!("share: {e}") }
        p
    }
    #[cfg(debug_assertions)]
    pub fn pretend(&mut self, big: Image, strip: Vec<Image>) { self.still = Some(big); self.strip = strip.into_iter().map(Some).collect(); }

    fn ask(&self, at: f64, exact: bool) { if let Some(s) = &self.shared { s.held().want = Some((at, exact)); s.stir.notify_all(); } }
    /// The picture at `at`, soon; the exact one once nothing moved for a moment.
    fn look(&mut self, ui: &Ui, at: f64, moving: bool) {
        self.live = false;
        self.ask(at, !moving);
        self.settle = moving.then_some((ui.time() + REST, at));
    }
    /// The cut changed from outside (another site).
    pub fn follow(&mut self, ui: &Ui, s: &Share) {
        self.pause();
        let to = self.head.clamp(s.start, s.end.max(s.start));
        if to != self.head { self.head = to; self.look(ui, to, false); }
    }
    pub fn pause(&mut self) { if let Some(p) = &mut self.play { p.pause(); } }
    pub fn playing(&self) -> bool { self.play.as_ref().is_some_and(|p| p.playing()) }

    fn toggle(&mut self, ui: &Ui, s: &Share, waker: &Waker) {
        if self.playing() { self.pause(); return; }
        if self.play.is_none() || self.epoch != ui.device_epoch() {
            let Some(d) = ui.d3d() else { return };
            self.play = Some(Playback::open(d, &self.path, waker.clone()));
            (self.epoch, self.volume, self.sound) = (ui.device_epoch(), -1.0, None);
        }
        if self.head < s.start || self.head >= s.end - 0.05 { self.head = s.start; }
        if let Some(p) = &mut self.play { p.seek(ticks(self.head)); p.play(); }
        self.settle = None;
    }

    /// The picture's own shape.
    fn aspect(&self, s: &Share) -> f32 {
        if let Some(c) = &s.clip { return c.width.max(1) as f32 / c.height.max(1) as f32; }
        self.still.as_ref().map_or(16.0 / 9.0, |i| i.aspect())
    }

    /// The big picture. True: Edit was pressed.
    pub fn picture(&mut self, ui: &mut Ui, s: &mut Share, on: bool, waker: &Waker, demo: bool) -> bool {
        self.take(ui, s);
        let video = !s.picture;
        if s.picture && !demo && s.broken.is_none() {
            let p = s.path.clone();
            self.still = ui.thumb(("share picture", &s.path), move || { let i = rune_media::images::load_fit(&p, 1600, 1600).ok()?; Some(Pixels { w: i.width, h: i.height, bgra: i.pixels }) }).0;
        }
        let shown = self.shown(ui);
        let aspect = self.aspect(s);
        let (vertical, blur) = (s.vertical(), s.prefs.vertical_background);
        // The strip's own small pictures are the blurred background: nothing more to read, and it is out of focus anyway.
        let back = if vertical && blur { let n = (self.head / s.seconds().max(0.1) * STRIP as f64) as usize; self.strip.get(n.min(STRIP - 1)).cloned().flatten().or_else(|| self.still.clone()) } else { None };
        let frame_w = (9.0 / 16.0 / aspect).min(1.0);
        let crop = s.prefs.crop_position as f32;
        let still = self.still.clone();
        let mut edit = false;
        let playing = self.playing();
        // Left to right whatever the language: a picture has its own sides.
        ui.ltr(|ui| ui.stack(lay().wide().aspect(aspect.clamp(1.5, 2.4)).max_h(400.0), |ui| {
            let sense = if on && video { Sense::CLICK | Sense::DRAG } else { Sense::NONE };
            let mut place = Rect::ZERO;
            let r = ui.canvas(lay().over().radius(16.0).clip(), sense, |p, _| {
                let all = p.rect();
                let (tile, line, veil) = (p.theme().tile, p.theme().on_video_accent, Color(0xB4000000));
                p.fill(all, 16.0, tile);
                let pic = all.fit(aspect, false);
                place = pic;
                let tall = rect(pic.x + (pic.w * (1.0 - frame_w)) * if blur { 0.5 } else { crop }, pic.y, pic.w * frame_w, pic.h);
                let draw = |p: &mut Painter, to: Rect, rad: f32| match (&shown, &still) { (Some(v), _) => p.video(v, None, to, rad), (None, Some(i)) => p.image(i, to, rad, 1.0), _ => p.icon("video", Rect::around(to.center(), 34.0, 34.0), line.fade(0.25)) };
                let rad = if pic.w >= all.w - 1.0 && pic.h >= all.h - 1.0 { 16.0 } else { 0.0 };
                if vertical && blur {
                    p.fade(0.35, |p| draw(p, pic, rad));
                    p.fill(tall, 0.0, Color::BLACK);
                    if let Some(b) = &back { p.clip(tall, 0.0, |p| p.blurred(b, tall, 0.0, 14.0)); }
                    let h = tall.w / aspect;
                    draw(p, rect(tall.x, tall.y + (tall.h - h) / 2.0, tall.w, h), 0.0);
                } else {
                    draw(p, pic, rad);
                    if vertical { p.clip(all, 16.0, |p| { p.fill(rect(pic.x, pic.y, tall.x - pic.x, pic.h), 0.0, veil); p.fill(rect(tall.right(), pic.y, pic.right() - tall.right(), pic.h), 0.0, veil); }); }
                }
                if vertical {
                    p.stroke(tall, 3.0, 2.0, line);
                    p.text(rect(tall.x + 8.0, tall.y + 7.0, 60.0, 16.0), Text::new("9:16").size(11.0).semi().ltr().color(Color::WHITE));
                }
            });
            if video {
                self.drag_frame(ui, s, &r, place, frame_w, vertical && !blur);
                if r.clicked { self.toggle(ui, s, waker); }
                ui.name(r.id, &t(if playing { "share.pause" } else { "share.play" }), Role::Button);
            }
            // The mark in the middle; the press goes to the picture.
            let k = ui.fade(r.id.with("mark"), on && video && !playing);
            if k > 0.01 {
                ui.canvas(lay().size(64.0, 64.0).float(Align::Center, Align::Center).fade(k).zoom(0.9 + 0.1 * k), Sense::NONE, |p, _| {
                    let c = p.rect().center();
                    p.circle(c, 30.0, Color(0x99000000));
                    p.icon("play", Rect::around(c + vec2(1.5, 0.0), 26.0, 26.0), Color::WHITE);
                });
            }
            if on { edit = edit_button(ui); }
            if on && video { self.loudness(ui, s, &r); }
        }));
        edit
    }
    fn drag_frame(&mut self, ui: &mut Ui, s: &mut Share, r: &Response, pic: Rect, frame: f32, on: bool) {
        if !on || frame >= 1.0 || pic.w <= 0.0 { self.crop = None; return; }
        let x = r.local().x - pic.x;
        let middle = pic.w * ((1.0 - frame) * s.prefs.crop_position as f32 + frame / 2.0);
        // Taken inside: that spot stays under the pointer. Beside it: the frame comes to the pointer.
        if r.drag_started { let d = x - r.delta.x - middle; self.crop = Some(if d.abs() <= frame * pic.w / 2.0 { d } else { 0.0 }); }
        if r.dragged && let Some(off) = self.crop {
            s.prefs.crop_position = (((x - off) / pic.w - frame / 2.0) / (1.0 - frame)).clamp(0.0, 1.0) as f64;
            s.edited();
        }
        if r.drag_ended { self.crop = None; }
        if r.focused { let by = ui.take_key(vk::RIGHT, Mods::NONE) as i32 - ui.take_key(vk::LEFT, Mods::NONE) as i32; if by != 0 { s.prefs.crop_position = (s.prefs.crop_position + by as f64 * 0.02).clamp(0.0, 1.0); s.edited(); } }
    }
    /// How loud it is here; the clip keeps its own sound. Seen while the pointer is on the picture.
    fn loudness(&mut self, ui: &mut Ui, s: &mut Share, by: &Response) {
        let id = Id::new("share loudness");
        let over = by.over || ui.respond(id, Sense::HOVER).over;
        let k = ui.fade(id.with("in"), over);
        if k < 0.01 { return; }
        let muted = s.prefs.preview_muted || s.prefs.preview_volume <= 0.0;
        // Over a picture it is dark in every theme.
        let dark = Theme { accent: ui.theme.on_video_accent, ..Theme::own() };
        let was = std::mem::replace(&mut ui.theme, dark);
        ui.key(id, |ui| ui.row(lay().fit().h(34.0).pads(3.0, 0.0, 14.0, 0.0).gap(4.0).radius(17.0).bg(Color(0xA6000000)).fade(k).float(Align::Start, Align::End).shift(10.0, -10.0), |ui| {
            if ui.icon_toggle(if muted { "speaker-slash" } else { "speaker-high" }, &t("share.mute"), 28.0, false).clicked {
                if muted { s.prefs.preview_muted = false; if s.prefs.preview_volume <= 0.0 { s.prefs.preview_volume = 0.5; } } else { s.prefs.preview_muted = true; }
            }
            let r = Slider::new(&mut s.prefs.preview_volume, 0.0..=1.0).width(92.0).no_bubble().show(ui);
            if r.changed { s.prefs.preview_muted = false; }
            ui.tip(&r, t("share.previewVolume"));
        }));
        ui.theme = was;
    }

    /// What the threads brought, and where the player is.
    fn take(&mut self, ui: &mut Ui, s: &Share) {
        if let Some(sh) = &self.shared {
            let mut a = sh.held();
            for (n, i) in a.strip.drain(..) { if let Some(x) = self.strip.get_mut(n) { *x = i; } }
            if let Some(i) = a.still.take() { self.still = Some(i); }
        }
        if let Some((due, at)) = self.settle {
            let left = due - ui.time();
            if left <= 0.0 { self.settle = None; self.ask(at, true); } else { ui.repaint_after((left * 1000.0) as u32 + 1); }
        }
        let Some(p) = &mut self.play else { return };
        let v = if s.prefs.preview_muted || s.sound.is_empty() { 0.0 } else { s.prefs.preview_volume as f32 };
        if v != self.volume { self.volume = v; p.set_volume(v); }
        // One track is heard as it is; several of them only the file will have mixed.
        let track = if s.sound.len() == 1 { s.sound[0] } else { 0 };
        if self.sound != Some(track) { if self.sound.is_some() || track != 0 { p.set_track(track); } self.sound = Some(track); }
        if p.playing() {
            self.head = (p.time() as f64 / SECOND as f64).clamp(s.start, s.end);
            if self.head >= s.end - 0.004 || p.ended() || p.failed() { p.pause(); self.head = s.end; }
        }
    }
    /// The player's picture, once it is the right one.
    fn shown(&mut self, ui: &mut Ui) -> Option<Texture> {
        if self.epoch != ui.device_epoch() { if self.play.take().is_some() { self.live = false; } return None; }
        let p = self.play.as_mut()?;
        let playing = p.playing();
        let (tex, next) = p.picture();
        if playing {
            if let Some(ms) = next { ui.repaint_in((ms + 0.3).min(1000.0) / 1000.0); }
            self.live |= p.shown_at().is_some_and(|at| (at as f64 / SECOND as f64 - self.head).abs() < 0.5);
        }
        if self.live { tex } else { None }
    }

    /// The strip under the picture: the cut between two handles, and the playhead. Time runs left to right in every language.
    pub fn trim(&mut self, ui: &mut Ui, s: &mut Share, on: bool) {
        ui.enabled(on, |ui| ui.ltr(|ui| ui.stack(lay().h(50.0).wide(), |ui| {
            let id = Id::new("share trim");
            let long = s.seconds().max(0.001);
            let strip = &self.strip;
            let (from, to, head) = (s.start, s.end, self.head);
            let line = ui.theme.on_video;
            let r = ui.canvas_id(id, lay().over(), Sense::CLICK | Sense::DRAG, |p, _| {
                let z = p.size();
                let track = rect(EDGE, 4.0, (z.x - 2.0 * EDGE).max(1.0), z.y - 8.0);
                let (back, shade) = (p.theme().strip, p.theme().strip_shade);
                p.fill(track, 5.0, back);
                let w = track.w / strip.len().max(1) as f32;
                p.clip(track, 5.0, |p| for (n, i) in strip.iter().enumerate() { if let Some(i) = i { p.covered(i, rect(track.x + n as f32 * w, track.y, w + 0.6, track.h), 0.0, 1.0); } });
                let x = |t: f64| track.x + (t / long) as f32 * track.w;
                let (a, b) = (x(from), x(to));
                p.fill(rect(track.x, track.y, a - track.x, track.h), 0.0, shade);
                p.fill(rect(b, track.y, track.right() - b, track.h), 0.0, shade);
                p.fill(rect(a, track.y, b - a, 2.5), 0.0, line);
                p.fill(rect(a, track.bottom() - 2.5, b - a, 2.5), 0.0, line);
                if head > from + 0.05 { let h = x(head); p.fill(rect(h - 2.0, 0.0, 4.0, z.y), 2.0, Color(0x66000000)); p.fill(rect(h - 1.0, 0.0, 2.0, z.y), 1.0, Color::WHITE); }
            });
            let width = (r.rect.w - 2.0 * EDGE).max(1.0);
            let x = |t: f64| EDGE + (t / long) as f32 * width;
            let time = |at: f32| ((at - r.rect.x - EDGE) / width).clamp(0.0, 1.0) as f64 * long;
            let here = time(r.pointer.x);
            if r.pressed { self.grab = if here >= s.start && here <= s.end && !(s.whole()) { Grab::Press(r.pointer.x) } else { Grab::Head }; if self.grab == Grab::Head { self.seek(ui, s, here, true); } }
            if r.dragged {
                if let Grab::Press(at) = self.grab { self.grab = Grab::Range(time(at) - s.start); }
                match self.grab { Grab::Range(off) => { s.move_to(here - off); self.moved(ui, s.start, true); } Grab::Head => self.seek(ui, s, here, true), _ => {} }
            }
            if r.clicked && matches!(self.grab, Grab::Press(_)) { self.seek(ui, s, here, false); }
            if !r.down && self.grab != Grab::None { if self.settle.is_some() { let at = self.head; self.look(ui, at, false); } self.grab = Grab::None; }
            for (n, at, name) in [(0, s.start, "share.trimStart"), (1, s.end, "share.trimEnd")] {
                let me = id.with(n);
                let h = ui.canvas_id(me, lay().size(EDGE, 42.0).radius(5.0).float(Align::Start, Align::Start).shift(if n == 0 { x(at) - EDGE } else { x(at) }, 4.0), Sense::DRAG | Sense::FOCUS, |p, r| {
                    let b = p.rect();
                    let over = p.anim(r.id.with("h"), (r.hovered || r.down) as u8 as f32, 120.0);
                    let (c, ink) = (line.mix(Color::WHITE, 0.25 * over), p.theme().player);
                    p.fill(b, 5.0, c);
                    // Straight where it meets the cut.
                    p.fill(rect(if n == 0 { b.w / 2.0 } else { 0.0 }, 0.0, b.w / 2.0, b.h), 0.0, c);
                    p.fill(Rect::around(b.center(), 2.0, 16.0), 1.0, ink);
                });
                ui.name(me, &t(name), Role::Slider);
                let mut to = None;
                if h.dragged || h.drag_ended { to = Some((time(h.pointer.x + if n == 0 { EDGE / 2.0 } else { -EDGE / 2.0 }), h.dragged)); }
                if h.focused {
                    for (m, step) in [(Mods::NONE, 0.1), (Mods::SHIFT, 1.0)] {
                        let by = ui.take_key(vk::RIGHT, m) as i32 - ui.take_key(vk::LEFT, m) as i32;
                        if by != 0 { to = Some((at + by as f64 * step, false)); }
                    }
                }
                if let Some((v, moving)) = to {
                    if n == 0 { s.set_start(v); self.moved(ui, s.start, moving); } else { s.set_end(v); self.moved(ui, s.end, moving); }
                }
            }
        })));
    }
    fn moved(&mut self, ui: &Ui, at: f64, moving: bool) { self.pause(); self.head = at; self.look(ui, at, moving); }
    fn seek(&mut self, ui: &Ui, s: &Share, at: f64, moving: bool) {
        let at = at.clamp(s.start, s.end);
        // While it plays it goes on from there.
        if self.playing() { self.head = at; if let Some(p) = &mut self.play { p.seek(ticks(at)); } } else { self.head = at; self.look(ui, at, moving); }
    }
    /// Space.
    pub fn space(&mut self, ui: &Ui, s: &Share, waker: &Waker) { if !s.picture { self.toggle(ui, s, waker); } }
}
impl Drop for Preview { fn drop(&mut self) { if let Some(s) = &self.shared { s.held().quit = true; s.stir.notify_all(); } } }

/// On the right in every language, as in the player.
fn edit_button(ui: &mut Ui) -> bool {
    let words = t("viewer.edit");
    ui.row(lay().fit().float(Align::End, Align::Start).shift(-10.0, 10.0), |ui| ui.direction(rune_core::text::rtl(), |ui| {
        ui.sensed_row(lay().fit().h(34.0).pads(12.0, 0.0, 14.0, 0.0).gap(8.0).radius(10.0).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered);
            let bg = Color(0xB0101A28).mix(Color(0xD0283A4E), h);
            ui.under(|p| { let b = p.rect(); p.fill(b, 10.0, bg); });
            ui.icon("pencil-simple", 15.0, Color::WHITE);
            ui.text(Text::new(words.as_str()).medium().color(Color::WHITE));
        }).clicked
    }))
}

/// Under the strip: where the cut starts and ends, how long it is, how big it comes out.
pub fn facts(ui: &mut Ui, s: &Share) {
    let size = s.plan().map(|p| super::model::size(p.1));
    ui.ltr(|ui| ui.row(lay().justify(Justify::Center).gap(8.0), |ui| {
        let bg = ui.theme.field;
        let mut n = 0;
        let mut pill = |words: String| { n += 1; ui.key(n, |ui| ui.row(lay().fit().h(26.0).pad_xy(12.0, 0.0).radius(13.0).bg(bg).center(), |ui| { ui.text(Text::new(words.as_str()).size(12.0).mono().muted().ltr()); })); };
        pill(format!("{} – {}", tenths(s.start), tenths(s.end)));
        if s.moved || s.length() < s.seconds() - 0.05 { pill(tenths(s.length())); }
        if let Some(b) = size { pill(format!("≈ {}", b.trim_matches(['\u{2066}', '\u{2069}', '\u{200E}']))); }
    }));
}
