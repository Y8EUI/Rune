//! A card and a sound for each Steam achievement unlocked, and a clip of it; the recorder shows them (`rune_gaming::trophies`).
use crate::pages::parts::*;
use crate::shell::Ctx;
use rune_core::ipc::Request;
use rune_core::text::t;
use rune_uikit::*;

#[derive(Default)]
pub struct Trophies { tried: Option<f64> }

impl Trophies {
    pub fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mut changed = false;
        ui.col(lay(), |ui| {
            changed |= ui.setting_toggle(&t("trophies.title"), &t("trophies.tip"), &mut ctx.settings.trophies.on).changed;
            if !ctx.settings.trophies.on { return; }
            ui.divider();
            changed |= ui.setting_toggle(&t("trophies.clip"), &t("trophies.clipTip"), &mut ctx.settings.trophies.save_clip).changed;
            if ctx.settings.trophies.save_clip && !ctx.settings.replay.enabled { warn_line(ui, &t("trophies.needsReplay")); }
            ui.divider();
            ui.setting(&t("trophies.sample"), "", |ui| {
                // Two cards follow each other: another press waits for them.
                let left = self.tried.map_or(0.0, |s| s + 12.0 - ui.time());
                if left > 0.0 { ui.repaint_after((left * 1000.0) as u32 + 10); }
                if Button::new(&t("trophies.try")).icon("play").enabled(left <= 0.0).show(ui).clicked { self.tried = Some(ui.time()); send(ctx, Request::TrophyTest); }
            });
        });
        ui.notice(ToastKind::Info, &t("trophies.exclusive"));
        if changed { ctx.saved(); }
    }
}
