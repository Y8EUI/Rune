//! A screenshot in the whole window: fitted, or as big as it is and moved by hand; the ones beside it a key away.
use crate::clips;
use crate::pages::status::reveal;
use crate::shell::{CAPTION, Ctx, Overlay, Task, size_words};
use rune_core::library::{Item, Kind};
use rune_core::text::{ltr, t, tf};
use rune_uikit::{Kind as Look, *};
use std::path::PathBuf;

pub fn open(path: PathBuf) -> Box<dyn Overlay> { Box::new(Viewer { path, item: None, zoom: 1.0, at: Vec2::ZERO, more: false, copying: Task::default() }) }
struct Viewer { path: PathBuf, item: Option<Item>, /** 1: it fits the window. */ zoom: f32, /** How far its middle is from the window's. */ at: Vec2, more: bool, copying: Task<bool> }

impl Viewer {
    fn beside(&self, ctx: &Ctx, by: i32) -> Option<PathBuf> {
        let all: Vec<&Item> = ctx.clips.items().iter().filter(|i| i.kind == Kind::Picture).collect();
        let at = all.iter().position(|i| i.path == self.path)? as i32;
        all.get(usize::try_from(at + by).ok()?).map(|i| i.path.clone())
    }
    fn to(&mut self, path: PathBuf) { *self = Viewer { path, item: None, zoom: 1.0, at: Vec2::ZERO, more: false, copying: Task::default() }; }
    fn delete(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let next = self.beside(ctx, 1).or_else(|| self.beside(ctx, -1));
        let n = ctx.clips.delete(vec![self.path.clone()]);
        ui.toast(Toast::new(tf("clips.recycled", &[&rune_core::text::count("count.items", 1)])).action(t("editor.undo"), clips::UNDO_CODE + n));
        match next { Some(p) => { self.to(p); true } None => false }
    }
}
impl Overlay for Viewer {
    fn place(&self) -> Option<&'static str> { Some("nav.clips") }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        ctx.clips.watch(&ctx.settings.clips());
        if self.item.is_none() { self.item = ctx.clips.get(&self.path).cloned().or_else(|| clips::item_of(&self.path)); }
        if let Some(ok) = self.copying.take() { ui.toast(if ok { Toast::good(t("viewer.copied")) } else { Toast::bad(t("error.generic")) }); }
        let mut on = true;
        let full = ui.window().fullscreen;
        let (prev, next) = (self.beside(ctx, -1), self.beside(ctx, 1));
        let mut go = None;
        if ctx.front {
            let none = Mods::NONE;
            if ui.shortcut(vk::ESCAPE, none) { if full { ui.command(Cmd::Fullscreen(false)); } else { on = false; } }
            if ui.shortcut(b'F' as u16, none) { ui.command(Cmd::Fullscreen(!full)); }
            if ui.shortcut(b'E' as u16, none) { ctx.open_editor(&self.path); }
            if ui.shortcut(b'S' as u16, none) { ctx.open_share(vec![self.path.clone()]); }
            if ui.shortcut(b'C' as u16, Mods::CTRL) { self.copy(ctx); }
            if ui.shortcut(b'D' as u16, Mods::CTRL) { self.star(ctx); }
            let rtl = ui.rtl();
            // The way the pages of the library go in this language.
            if ui.shortcut(vk::NEXT, none) || ui.shortcut(if rtl { vk::LEFT } else { vk::RIGHT }, none) { go = next.clone(); }
            if ui.shortcut(vk::PRIOR, none) || ui.shortcut(if rtl { vk::RIGHT } else { vk::LEFT }, none) { go = prev.clone(); }
            if ui.shortcut(vk::DELETE, none) && clips::has_bin(&self.path) && ctx.clips.get(&self.path).is_some() { on = self.delete(ui, ctx); }
        }
        let own = ui.theme.clone();
        let (back, ink) = (own.player, own.on_video);
        ui.theme = Theme { text: ink, text2: ink.fade(0.8), accent_text: own.on_video_accent, hover_fill: ink.fade(0.1), ghost_hover: ink.fade(0.18), press_fill: ink.fade(0.08), icon_hover: ink.fade(0.14), accent_chosen: ink.fade(0.2), ..own.clone() };
        ui.stack(lay().fill().bg(back), |ui| {
            // Decoded once for a big screen, on the thumbnails' thread.
            let (path, time) = (self.path.clone(), self.item.as_ref().map_or(0, |i| i.time));
            let key = path.clone();
            let (big, failed) = ui.thumb(("picture", key, time), move || rune_media::images::load_fit(&path, 3840, 3840).ok().map(|p| Pixels { w: p.width, h: p.height, bgra: p.pixels }));
            let small = if big.is_none() { self.item.clone().and_then(|i| ui.thumb(("thumb", i.path.clone(), i.time, i.size), move || clips::thumb(&i)).0) } else { None };
            let (zoom, at) = (ui.anim(Id::new("picture-zoom"), self.zoom, 120.0), self.at);
            let top = if full { 0.0 } else { 58.0 };
            let place = |r: Rect, i: &Image| { let b = rect(r.x, r.y + top, r.w, r.h - top).shrink(if full { 0.0 } else { 14.0 }); let f = b.fit(i.aspect(), false); (f, Rect::around(f.center() + at, f.w * zoom, f.h * zoom)) };
            let shown = big.clone().or(small);
            let r = ui.canvas(lay().fill(), Sense::CLICK | Sense::DRAG | Sense::WHEEL, |p, _| {
                let r = p.rect();
                match &shown { Some(i) => { let (_, to) = place(r, i); let round = if full || zoom > 1.01 { 0.0 } else { 12.0 }; p.image(i, to, round, 1.0); } None => p.icon(if failed { "warning-circle" } else { "image" }, Rect::around(r.center(), 48.0, 48.0), ink.fade(0.35)) }
            });
            if let Some(i) = &shown {
                let (fit, _) = place(Rect::of_size(r.rect.size()), i);
                // As many pixels of the screen as it has itself.
                let real = (i.size().x / ui.scale() / fit.w.max(1.0)).max(1.5);
                let before = self.zoom;
                if r.wheel.y != 0.0 { self.zoom = (self.zoom * 1.2f32.powf(r.wheel.y)).clamp(1.0, 8.0); }
                if r.double_clicked { self.zoom = if self.zoom > 1.01 { 1.0 } else { real }; }
                if self.zoom != before {
                    // What is under the pointer stays there.
                    let c = r.local() - fit.center();
                    self.at = c - (c - self.at) * (self.zoom / before);
                }
                if r.dragged || r.drag_ended {
                    if self.zoom > 1.01 { self.at = self.at + r.delta; } else if r.drag_started { ui.drag_files_out(vec![self.path.clone()]); }
                }
                let room = vec2((fit.w * self.zoom - fit.w).max(0.0) / 2.0, (fit.h * self.zoom - fit.h).max(0.0) / 2.0);
                self.at = vec2(self.at.x.clamp(-room.x, room.x), self.at.y.clamp(-room.y, room.y));
            }
            for (to, icon, name, side) in [(&prev, "caret-left", "viewer.previous", Align::Start), (&next, "caret-right", "viewer.next", Align::End)] {
                if to.is_none() || self.zoom > 1.01 { continue; }
                let shift = if side == Align::Start { 16.0 } else { -16.0 };
                ui.row(lay().fit().float(side, Align::Center).shift(shift, 0.0), |ui| if crate::pages::status::video_button(ui, icon, &t(name)).clicked { go = to.clone(); });
            }
            if full { return; }
            ui.row(lay().h(52.0).gap(10.0).pads(12.0, 6.0, if full { CAPTION } else { 12.0 }, 0.0).float(Align::Stretch, Align::Start).drag_window(), |ui| {
                if ui.icon_button("arrow-left", &t("viewer.back")).clicked { on = false; }
                ui.col(lay().grow().min_w(60.0), |ui| if let Some(i) = &self.item {
                    ui.text(Text::new(&i.title).size(15.0).semi());
                    let at = clips::local(i.time);
                    let (y, m, d) = at.date();
                    ui.text(Text::new(ltr(&format!("{y}-{m:02}-{d:02} {}:{:02} · {}", at.hour, at.minute, size_words(i.size)))).size(12.0).color(ink.fade(0.65)));
                });
                if ui.icon_toggle("star", &t("clips.keep"), 36.0, self.item.as_ref().is_some_and(|i| i.starred)).clicked { self.star(ctx); }
                let roomy = ui.size().x > 860.0;
                if roomy { if Button::new(&t("viewer.copy")).icon("copy").show(ui).clicked { self.copy(ctx); } } else if ui.icon_button("copy", &t("viewer.copy")).clicked { self.copy(ctx); }
                if roomy { if Button::new(&t("viewer.edit")).icon("pencil-simple").show(ui).clicked { ctx.open_editor(&self.path); } } else if ui.icon_button("pencil-simple", &t("viewer.edit")).clicked { ctx.open_editor(&self.path); }
                if Button::new(&t("clips.share")).icon("share-fat").kind(Look::Primary).show(ui).clicked { ctx.open_share(vec![self.path.clone()]); }
                let b = ui.icon_button("dots-three", &t("audio.more"));
                if b.clicked { self.more = !self.more; }
                let (mut open, mut gone) = (self.more, false);
                ui.menu(&b, &mut open, Side::BelowEnd, |m| {
                    if m.item("corners-out", &t("viewer.fullScreen")) { m.ui().command(Cmd::Fullscreen(true)); }
                    if m.item("folder-open", &t("clips.show")) { reveal(&self.path); }
                    if clips::has_bin(&self.path) { m.line(); gone = m.danger("trash", &t("clips.recycle")); }
                });
                self.more = open;
                if gone { on = self.delete(ui, ctx); }
            });
            ui.row(lay().float(Align::End, Align::Start), |ui| ui.caption_buttons());
        });
        ui.theme = own;
        if let Some(p) = go { self.to(p); ui.repaint(); }
        if !on && full { ui.command(Cmd::Fullscreen(false)); }
        on
    }
}
impl Viewer {
    fn copy(&mut self, ctx: &Ctx) { let p = self.path.clone(); self.copying = Task::run(&ctx.waker, move || rune_share::files::copy_picture(&p)); }
    fn star(&mut self, ctx: &mut Ctx) { if let Some(i) = &mut self.item { i.starred ^= true; ctx.clips.star(vec![self.path.clone()], i.starred); } }
}
