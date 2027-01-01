//! What is recorded: the screen or the chosen apps, the pointer, when, and the camera over it.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, page_body};
use rune_core::ipc::Request;
use rune_core::settings::*;
use rune_core::text::{ltr, t};
use rune_uikit::*;

pub fn page() -> Box<dyn Page> { Box::new(CapturePage::default()) }

#[derive(Default)]
struct CapturePage { adding: bool, find: String }

/// "Title:Class:app.exe" as the settings keep an app: its program's name, and the title it had.
fn exe_of(app: &str) -> &str { let e = app.rsplit(':').next().unwrap_or(app); e.strip_suffix(".exe").unwrap_or(e) }
fn title_of(app: &str) -> String { app.split(':').next().unwrap_or(app).replace("#3A", ":") }

impl Page for CapturePage {
    fn opened(&mut self, ctx: &mut Ctx) { *self = Default::default(); send(ctx, Request::Caps); }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        page_body(ui, PageId::Capture, |ui| {
            waits(ui, ctx);
            self.what(ui, ctx);
            camera(ui, ctx);
        });
    }
}

impl CapturePage {
    fn what(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mut changed = false;
        ui.col(lay(), |ui| {
            ui.wrap(lay().gaps(16.0, 8.0).justify(Justify::Between).pads(0.0, 0.0, 0.0, 12.0), |ui| {
                ui.mark_here("#what");
                ui.text(Text::new(t("capture.cardWhat")).size(16.0).semi());
                changed |= ui.segmented_icons(&mut ctx.settings.capture.mode, &[(CaptureMode::Screen, "monitor-play", &t("mode.screen")), (CaptureMode::Window, "app-window", &t("mode.window"))]).changed;
            });
            ui.divider();
            if ctx.settings.capture.mode == CaptureMode::Screen {
                if !ctx.settings.capture.every_screen { changed |= monitor(ui, ctx); ui.divider(); }
                changed |= every_screen(ui, ctx);
                changed |= ui.setting_toggle(&t("general.onlyGames"), "", &mut ctx.settings.general.only_when_gaming).changed;
            } else {
                changed |= self.apps(ui, ctx);
            }
            ui.divider();
            changed |= ui.setting_toggle(&t("capture.cursor"), "", &mut ctx.settings.capture.capture_cursor).changed;
        });
        if changed { ctx.saved(); }
    }

    fn apps(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let open = caps(ctx).map(|c| c.windows.clone()).unwrap_or_default();
        let mut gone = None;
        ui.space(12.0);
        ui.caption(&t("capture.appsAbout"));
        ui.space(4.0);
        for (n, app) in ctx.settings.capture.apps.iter().enumerate() {
            let exe = exe_of(app);
            let now = open.iter().find(|w| exe_of(&w.id).eq_ignore_ascii_case(exe));
            ui.key(app, |ui| {
                ui.row(lay().min_h(54.0).gap(14.0), |ui| {
                    app_mark(ui, if now.is_some() { exe } else { "" }, "app-window", 22.0);
                    ui.col(lay().grow(), |ui| {
                        ui.text(Text::new(ltr(exe)).medium());
                        ui.text(Text::new(match now { Some(w) => w.name.clone(), None => t("audio.notRunning") }).size(11.5).muted());
                    });
                    if ui.icon_button("x", &t("capture.removeApp")).clicked { gone = Some(n); }
                });
                ui.divider();
            });
        }
        let mut changed = false;
        if let Some(n) = gone { ctx.settings.capture.apps.remove(n); changed = true; }
        if ctx.settings.capture.apps.is_empty() { warn_line(ui, &t("status.captureNoApp")); }
        if ctx.settings.capture.apps.len() < MAX_APPS {
            let b = ui.row(lay().pads(0.0, 12.0, 0.0, 6.0), |ui| Button::new(&t("capture.addApp")).icon("plus").show(ui));
            if b.clicked { self.adding = !self.adding; if self.adding { send(ctx, Request::Caps); } }
            let mut seen = std::collections::HashSet::new();
            let free: Vec<_> = open.iter().filter(|w| { let e = exe_of(&w.id).to_lowercase(); !ctx.settings.capture.apps.iter().any(|a| exe_of(a).eq_ignore_ascii_case(&e)) && seen.insert(e) }).collect();
            let lines = free.iter().map(|w| Line { about: title_of(&w.id), ..Line::app(exe_of(&w.id), ltr(exe_of(&w.id))) }).collect();
            if let Some((_, n)) = list_under(ui, &b, &mut self.adding, 320.0, &mut self.find, &[(String::new(), lines)], &t("audio.addNone"), |_| false) { ctx.settings.capture.apps.push(free[n].id.clone()); changed = true; }
            ui.space(6.0);
        }
        if frame_shown() { ui.caption(&t("capture.appsFrame")); ui.space(12.0); }
        changed
    }
}
/// Windows 10 draws a yellow frame around a captured window; 11 takes it off when asked.
fn frame_shown() -> bool { rune_win::build().is_some_and(|b| b < 22000) }

/// Offered where there is more than one: which screens, and the folder of each one's clips.
fn every_screen(ui: &mut Ui, ctx: &mut Ctx) -> bool {
    let all = caps(ctx).map(|c| c.monitors.clone()).unwrap_or_default();
    if all.len() < 2 && !ctx.settings.capture.every_screen { return false; }
    let mut changed = ui.setting_toggle(&t("capture.everyScreen"), &t("capture.everyScreenTip"), &mut ctx.settings.capture.every_screen).changed;
    if ctx.settings.capture.every_screen {
        let root = ctx.settings.clips();
        let folders = rune_core::names::screen_folders(&all.iter().map(|m| (m.id.as_str(), m.name.as_str())).collect::<Vec<_>>());
        let c = &mut ctx.settings.capture;
        // One at least stays on.
        let alone = all.iter().filter(|m| c.takes(&m.id)).count() < 2;
        ui.col(lay().pads(22.0, 0.0, 0.0, 0.0), |ui| for (m, folder) in all.iter().zip(folders) {
            let mut on = c.takes(&m.id);
            let words = format!("{} · {}×{} · {} Hz", root.join(&folder).display(), m.width, m.height, m.hz);
            if ui.key(&m.id, |ui| ui.setting_toggle(&ltr(&folder), &ltr(&words), &mut on)).changed && (on || !alone) {
                c.screens_off.retain(|s| !s.eq_ignore_ascii_case(&m.id));
                if !on { c.screens_off.push(m.id.clone()); }
                changed = true;
            }
        });
        ui.space(8.0);
    }
    ui.divider();
    changed
}
fn monitor(ui: &mut Ui, ctx: &mut Ctx) -> bool {
    let mut items = vec![(String::new(), t("capture.monitorAuto"), t("capture.monitorAutoTip"))];
    for m in caps(ctx).map(|c| c.monitors.as_slice()).unwrap_or_default() {
        let name = if m.name.is_empty() { t("capture.monitor") } else { ltr(&m.name) };
        items.push((m.id.clone(), if m.primary { format!("{name}{}", t("capture.primary")) } else { name }, ltr(&format!("{}×{} · {} Hz{}", m.width, m.height, m.hz, if m.hdr { " · HDR" } else { "" }))));
    }
    let own = &mut ctx.settings.capture.monitor_id;
    // An unplugged screen's place is taken by the automatic choice, and it is chosen again when it is back.
    if !items.iter().any(|i| i.0 == *own) { items.push((own.clone(), t("capture.monitorGone"), String::new())); }
    ui.setting(&t("capture.monitor"), "", |ui| Dropdown::detailed(own, &items).width(290.0).show(ui).changed)
}

fn camera(ui: &mut Ui, ctx: &mut Ctx) {
    let (screen, mut changed) = (screen(ctx), false);
    let cameras = caps(ctx).map(|c| c.cameras.clone());
    let c = &mut ctx.settings.camera;
    let mut on = c.enabled;
    let turned = group_toggle(ui, "video-camera", &t("capture.camera"), &mut on, |ui| {
        let mut items = vec![(String::new(), t(if cameras.as_ref().is_none_or(|c| c.is_empty()) { "capture.cameraNone" } else { "capture.cameraFirst" }))];
        items.extend(cameras.iter().flatten().map(|c| (c.id.clone(), ltr(&c.name))));
        if !items.iter().any(|i| i.0 == c.device) { items.push((c.device.clone(), t("capture.cameraGone"))); }
        changed |= choose(ui, &t("capture.cameraDevice"), "", &mut c.device, &items, 260.0);
        ui.divider();
        ui.space(12.0);
        ui.text(Text::new(t("capture.layout")).size(14.0).medium());
        ui.space(10.0);
        ui.row(lay().gap(12.0).align(Align::Stretch), |ui| for layout in [CameraLayout::Corner, CameraLayout::Vertical] {
            let on = c.layout == layout;
            let r = ui.key(layout, |ui| ui.choice_card(on, lay().grow().justify(Justify::Center), |ui| { ui.row(lay().gap(14.0).min_h(42.0), |ui| {
                let (line, fill) = (ui.theme.control_stroke, ui.theme.accent_text);
                ui.canvas(lay().size(56.0, 36.0), Sense::NONE, |p, _| {
                    let all = p.rect();
                    if layout == CameraLayout::Corner {
                        let b = Rect::around(all.center(), 56.0, 32.0);
                        p.stroke(b, 4.0, 1.5, line);
                        p.fill(rect(b.right() - 21.0, b.bottom() - 14.0, 17.0, 10.0), 2.0, fill);
                    } else {
                        let b = Rect::around(all.center(), 21.0, 36.0);
                        p.stroke(b, 4.0, 1.5, line);
                        p.fill(rect(b.x + 2.5, b.y + 2.5, b.w - 5.0, 11.0), 2.0, fill);
                    }
                });
                ui.text_in(Text::new(t(if layout == CameraLayout::Corner { "capture.layoutCorner" } else { "capture.layoutVertical" })).semi().wrap(), lay().grow());
            }); }));
            if r.clicked && !on { c.layout = layout; changed = true; }
        });
        ui.space(8.0);
        ui.caption(&t("capture.layoutRestart"));
        ui.space(12.0);
        if c.layout == CameraLayout::Corner {
            ui.divider();
            ui.space(14.0);
            ui.row(lay().gap(28.0).align(Align::Start), |ui| {
                ui.col(lay().grow(), |ui| {
                    ui.text(Text::new(t("capture.cameraPlace")).size(14.0).medium());
                    ui.caption(&t("capture.cameraDrag"));
                    ui.space(8.0);
                    let mut round = c.shape == CameraShape::Round;
                    if ui.setting_toggle(&t("capture.cameraRound"), "", &mut round).changed { c.shape = if round { CameraShape::Round } else { CameraShape::Square }; changed = true; }
                    ui.row(lay().h(40.0), |ui| { ui.text_in(Text::new(t("capture.cameraSize")).size(14.0).medium(), lay().grow()); ui.text(Text::new(percent(c.size * 100.0)).size(12.0).muted()); });
                    changed |= Slider::new(&mut c.size, 0.1..=0.5).step(0.01).default(0.24).show_as(&|v| format!("{:.0}%", v * 100.0)).show(ui).settled();
                });
                changed |= placer(ui, c, screen.as_ref().map_or(16.0 / 9.0, |m| m.width as f32 / m.height.max(1) as f32));
            });
            ui.space(12.0);
        }
        ui.divider();
        changed |= ui.setting_toggle(&t("capture.cameraKey"), &t("capture.cameraKeyTip"), &mut c.green_screen).changed;
        if c.green_screen {
            let keys = [(CameraKey::Green, 0x2BD95Au32, "capture.keyGreen"), (CameraKey::Blue, 0x2F6BFF, "capture.keyBlue"), (CameraKey::Magenta, 0xFF3FD0, "capture.keyMagenta")];
            ui.row(lay().gap(10.0).pads(0.0, 0.0, 0.0, 12.0), |ui| for (key, rgb, name) in keys {
                let on = c.key_color == key;
                let r = ui.key(name, |ui| ui.choice_card(on, lay().grow().pads(12.0, 8.0, 12.0, 8.0), |ui| { ui.row(lay().gap(10.0), |ui| {
                    ui.canvas(lay().size(18.0, 18.0), Sense::NONE, |p, _| { let r = p.rect(); p.fill(r, 9.0, Color::rgb(rgb)); });
                    ui.text(Text::new(t(name)));
                }); }));
                if r.clicked && !on { c.key_color = key; changed = true; }
            });
        }
        ui.divider();
        changed |= ui.setting_toggle(&t("capture.cameraFile"), "", &mut c.separate_file).changed;
    });
    if turned.changed { ctx.settings.camera.enabled = on; changed = true; }
    if changed { ctx.saved(); }
}

/// The camera's box on a picture `w` wide and `h` high, as the engine places it (a camera is 16:9 until it says otherwise).
fn place(c: &Camera, w: f32, h: f32) -> Rect {
    let mut bw = c.size as f32 * w;
    let mut bh = if c.shape == CameraShape::Round { bw } else { bw * 9.0 / 16.0 };
    if bh > h { bw *= h / bh; bh = h; }
    rect((c.x as f32 * w).clamp(0.0, w - bw), (c.y as f32 * h).clamp(0.0, h - bh), bw, bh)
}
/// A small screen with the camera's box to drag; the arrow keys move it too. True once it rests in a new place.
fn placer(ui: &mut Ui, c: &mut Camera, aspect: f32) -> bool {
    #[derive(Default)]
    struct Held(Option<Vec2>);
    let id = Id::new("camera placer");
    let (w, h) = if aspect >= 1.2 { (300.0, (300.0 / aspect).round()) } else { ((190.0 * aspect).round().max(60.0), 190.0) };
    let r = ui.respond(id, Sense::DRAG | Sense::FOCUS);
    let before = (c.x, c.y);
    let b = place(c, w, h);
    if r.pressed {
        // Pressed beside the box: it jumps there, then follows.
        let at = r.local();
        ui.keep(id, Held(Some(if b.contains(at) { at - b.pos() } else { vec2(b.w / 2.0, b.h / 2.0) })));
    }
    if (r.down || r.drag_ended) && let Some(grab) = ui.state::<Held>(id).0 {
        let at = r.local() - grab;
        (c.x, c.y) = ((at.x.clamp(0.0, w - b.w) / w) as f64, (at.y.clamp(0.0, h - b.h) / h) as f64);
    }
    let mut keyed = false;
    if r.focused { for (key, dx, dy) in [(vk::LEFT, -0.02, 0.0), (vk::RIGHT, 0.02, 0.0), (vk::UP, 0.0, -0.02), (vk::DOWN, 0.0, 0.02)] { if ui.take_key(key, Mods::NONE) {
        (c.x, c.y) = ((b.x as f64 / w as f64 + dx).clamp(0.0, 1.0 - b.w as f64 / w as f64), (b.y as f64 / h as f64 + dy).clamp(0.0, 1.0 - b.h as f64 / h as f64));
        keyed = true;
    } } }
    let b = place(c, w, h);
    let (round, over) = (c.shape == CameraShape::Round, ui.fade(id.with("h"), r.hovered || r.down || r.focused));
    let key = c.green_screen;
    ui.canvas_id(id, lay().size(w, h).radius(14.0), Sense::DRAG | Sense::FOCUS, |p, _| {
        let t = p.theme().clone();
        let s = p.rect();
        p.fill(s, 14.0, t.field);
        p.stroke(s, 14.0, 1.0, t.stroke_strong);
        // Hints of a game's picture: a horizon and a crosshair.
        p.line(vec2(14.0, h * 0.62), vec2(w - 14.0, h * 0.62), 1.0, t.stroke);
        p.icon("game-controller", Rect::around(s.center(), 26.0, 26.0), t.stroke_strong);
        let rad = if round { b.w.min(b.h) / 2.0 } else { 6.0 };
        p.fill(b, rad, t.accent_text.fade(0.22 + 0.12 * over));
        p.stroke(b, rad, 1.5 + 0.5 * over, t.accent_text);
        let k = b.w.min(b.h) * 0.46;
        p.icon(if key { "sparkle" } else { "video-camera" }, Rect::around(b.center(), k, k), t.accent_text);
    });
    ui.name(id, &t("capture.cameraPlace"), Role::Slider);
    let moved = before != (c.x, c.y);
    if moved { ui.repaint(); }
    r.drag_ended || (keyed && moved) || (r.clicked) || (r.pressed && moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_app_is_known_by_its_program() {
        assert_eq!((exe_of("Chat #3A general:Chrome_WidgetWin_1:Discord.exe"), title_of("Chat #3A general:Chrome_WidgetWin_1:Discord.exe").as_str()), ("Discord", "Chat : general"));
        assert_eq!(exe_of("odd"), "odd");
    }
    #[test]
    fn the_box_stays_on_the_picture() {
        let c = Camera { x: 1.0, y: 1.0, size: 0.5, shape: CameraShape::Round, ..Default::default() };
        let b = place(&c, 300.0, 100.0);
        assert!(b.right() <= 300.01 && b.bottom() <= 100.01 && b.w == b.h);
    }
}
