//! The first run: the language, where clips go, when to record, which keys. One page, gone with a press.
use crate::pages::parts::{Pick, group, pick};
use crate::shell::{Ctx, Overlay, Task};
use rune_core::text::{LANGUAGES, count, duration, ltr, t, tf};
use rune_uikit::*;
use std::path::PathBuf;

pub fn open() -> Box<dyn Overlay> { Box::<Welcome>::default() }
#[derive(Default)]
struct Welcome { picking: Task<Option<PathBuf>> }

impl Overlay for Welcome {
    fn barred(&self) -> bool { false }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut on = true;
        if let Some(Some(p)) = self.picking.take() && let Some(p) = p.to_str() { ctx.settings.output.folder = p.into(); ctx.saved(); }
        let c = ui.theme.accent;
        let bg = ui.theme.window_fill();
        ui.stack(lay().fill().bg(bg), |ui| {
            ui.canvas(lay().h(360.0).float(Align::Stretch, Align::Start), Sense::NONE, |p, _| { let r = p.rect(); p.fill(r, 0.0, Fill::Radial { center: vec2(0.5, 0.0), radius: 0.75, a: c.fade(0.16), b: c.fade(0.0) }); });
            ui.scroll(lay().fill().align(Align::Center).justify(Justify::Center).pads(24.0, 52.0, 24.0, 40.0), |ui| ui.col(lay().w(580.0), |ui| {
                ui.row(lay().justify(Justify::Center), |ui| ui.wordmark(64.0));
                ui.space(22.0);
                ui.text(Text::new(t("welcome.title")).size(28.0).bold().center().wrap());
                ui.space(8.0);
                let h = &ctx.settings.hotkeys;
                let s = ctx.settings.replay.seconds as u64;
                let long = if s >= 60 && s.is_multiple_of(60) { count("count.minutes", s / 60) } else { ltr(&duration(s)) };
                let words = if h.save.is_empty() { t("welcome.textNoKey") } else { tf("welcome.text", &[&ltr(&h.save), &long]) };
                ui.text(Text::new(words).size(16.0).muted().center().wrap().line_height(26.0));
                ui.space(22.0);
                ui.row(lay().justify(Justify::Center), |ui| if Button::new(&t("welcome.start")).primary().large().show(ui).clicked || (ctx.front && ui.shortcut(vk::RETURN, Mods::CTRL)) { on = false; });
                ui.space(12.0);
                ui.text(Text::new(t("welcome.later")).size(12.0).muted().center().wrap());
                ui.space(22.0);
                group(ui, "", |ui| {
                    let langs: Vec<(String, &str, &str)> = LANGUAGES.iter().map(|l| (l.code.to_string(), l.name, l.english)).collect();
                    ui.setting_icon("chats-circle", &t("general.language"), "", |ui| if Dropdown::detailed(&mut ctx.settings.general.language, &langs).search().width(230.0).show(ui).changed { ctx.saved(); });
                    ui.divider();
                    let folder = ctx.settings.output.folder.clone();
                    ui.setting_icon("folder", &t("saving.folder"), &ltr(&folder), |ui| if Button::new(&t("saving.browse")).show(ui).clicked && !ctx.demo() { self.picking = pick(ui, Pick::Folder, Some(ctx.settings.clips())); });
                    ui.divider();
                    let mut only = ctx.settings.general.only_when_gaming;
                    if ui.setting_icon("game-controller", &t("general.onlyGames"), &t("welcome.onlyGamesTip"), |ui| ui.toggle(&mut only)).changed { ctx.settings.general.only_when_gaming = only; ctx.saved(); }
                    let h = &mut ctx.settings.hotkeys;
                    let mut changed = false;
                    for (icon, name, key) in [("scissors", "hotkeys.save", &mut h.save), ("record", "hotkeys.record", &mut h.record), ("camera", "hotkeys.screenshot", &mut h.screenshot)] {
                        ui.key(name, |ui| {
                            ui.divider();
                            ui.setting_icon(icon, &t(name), "", |ui| {
                                let r = HotkeyBox::new(key).width(200.0).show(ui);
                                changed |= r.changed;
                                if r.focused { ctx.engine.typing(ui); }
                            });
                        });
                    }
                    if changed { ctx.saved(); }
                });
            }));
            ui.row(lay().h(44.0).float(Align::Stretch, Align::Start).justify(Justify::End).drag_window(), |ui| ui.caption_buttons());
        });
        if !on && !ctx.demo() {
            // Asked once on this PC, whatever becomes of the settings.
            let f = rune_core::paths::local().join("welcomed");
            if let Err(e) = std::fs::create_dir_all(rune_core::paths::local()).and_then(|_| std::fs::write(f, "")) { rune_core::warn!("welcome: {e}"); }
            ctx.first_run = false;
            ctx.saved();
        }
        if !on { ctx.open(crate::tour::first()); }
        on
    }
}
