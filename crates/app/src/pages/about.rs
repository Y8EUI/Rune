//! What this program is, whether there is a newer one and what this one brought, and where its people are.
use super::parts::*;
use crate::share;
use crate::shell::{Ctx, Page, PageId, page_body};
use rune_core::text::{ltr, t, tf};
use rune_core::{info, warn};
use rune_share::Job;
use rune_share::update::{self, Notes, Update};
use rune_uikit::*;

enum Checked { Newest, Found, Failed }
#[derive(Default)]
struct AboutPage { check: Option<Job<Option<Update>>>, checked: Option<(Checked, f64)> }
pub fn page() -> Box<dyn Page> { Box::<AboutPage>::default() }
impl Page for AboutPage {
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.arrived(ui, ctx);
        page_body(ui, PageId::About, |ui| {
            ui.col(lay().gap(16.0), |ui| {
                ui.row(lay().gap(20.0), |ui| {
                    ui.canvas(lay().size(72.0, 72.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.sun(c, 25.0); });
                    ui.col(lay().grow().gap(2.0), |ui| {
                        ui.text(Text::new(info::NAME).size(24.0).bold());
                        ui.text(Text::new(tf("general.version", &[&ltr(info::VERSION)])).muted());
                        if let Some(s) = status(ctx).filter(|s| !s.version.is_empty() && s.version != info::VERSION) { warn_line(ui, &tf("about.otherVersion", &[&ltr(&s.version)])); }
                    });
                });
                ui.text_in(Text::new(t("about.text")).size(14.0).line_height(23.0).wrap(), lay().max_w(680.0));
                ui.wrap(lay().gap(10.0), |ui| {
                    if Button::new(&t("update.notes")).icon("sparkle").show(ui).clicked { ctx.open(share::news(info::VERSION, Notes::own())); }
                    if Button::new("GitHub").icon("arrow-square-out").show(ui).clicked { rune_win::open(info::PROJECT_URL); }
                });
            });
            self.updates(ui, ctx);
            group(ui, &t("about.community"), |ui| {
                ui.wrap(lay().gap(10.0).pads(0.0, 16.0, 0.0, 0.0), |ui| {
                    if Button::new(&t("about.support")).icon("heart").primary().show(ui).clicked { rune_win::open(info::SUPPORT_URL); }
                    if Button::new(&t("about.accounts")).icon("link").show(ui).clicked { rune_win::open(info::ACCOUNTS_URL); }
                    if Button::new(&t("about.discord")).icon("chats-circle").kind(Kind::Discord).show(ui).clicked { rune_win::open(info::DISCORD_URL); }
                });
            });
        });
    }
}
impl AboutPage {
    fn arrived(&mut self, ui: &Ui, ctx: &mut Ctx) {
        let Some(r) = self.check.as_ref().and_then(|j| j.result()) else { return };
        self.check = None;
        self.checked = Some((match r {
            Ok(None) => Checked::Newest,
            // Its card shows right here, under the button.
            Ok(Some(u)) => { share::show_update(ctx, u); Checked::Found }
            Err(e) => { warn!("update: {}", e.detail); Checked::Failed }
        }, ui.time()));
    }
    fn updates(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mut changed = false;
        group(ui, &t("general.checkUpdates"), |ui| {
            let (words, icon) = match (&self.check, &self.checked) {
                (Some(_), _) => (t("general.checking"), "arrows-clockwise"),
                (_, Some((Checked::Newest, _))) => (t("general.upToDate"), "check"),
                (_, Some((Checked::Failed, _))) => (t("general.checkFailed"), "warning"),
                _ => (t("general.checkNow"), "arrows-clockwise"),
            };
            if let Some((_, since)) = &self.checked { let left = since + 6.0 - ui.time(); if left <= 0.0 { self.checked = None; } else { ui.repaint_after((left * 1000.0) as u32 + 10); } }
            ui.setting(&t("general.updatesTip"), &t("update.about"), |ui| ui.row(lay().fit_w().gap(14.0), |ui| {
                if Button::new(&words).icon(icon).small().busy(self.check.is_some()).show(ui).clicked && !ctx.demo() {
                    self.checked = None;
                    let j = update::check();
                    let w = ctx.waker.clone();
                    j.on_change(move || w.wake());
                    self.check = Some(j);
                }
                changed |= ui.toggle(&mut ctx.settings.general.check_updates).changed;
            }));
            share::cards(ui, ctx);
        });
        if changed { ctx.saved(); }
    }
}
