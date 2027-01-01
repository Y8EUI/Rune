//! The program itself: its look and language, how it starts, help and a reset.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, Task, page_body};
use rune_core::ipc::Request;
use rune_core::settings::*;
use rune_core::text::{LANGUAGES, ltr, t, tf};
use rune_core::warn;
use rune_uikit::*;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;

#[path = "report.rs"]
mod report;

pub fn page() -> Box<dyn Page> { Box::new(GeneralPage::default()) }

#[derive(Default)]
struct GeneralPage {
    picking: Option<bool>, report: Task<io::Result<PathBuf>>, reset: bool,
}

impl Page for GeneralPage {
    fn opened(&mut self, ctx: &mut Ctx) {
        *self = Default::default();
        send(ctx, Request::Caps);
    }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.arrived(ui);
        page_body(ui, PageId::General, |ui| {
            let mut changed = language(ui, ctx);
            changed |= self.theme(ui, ctx);
            changed |= self.start(ui, ctx);
            self.help(ui, ctx);
            if changed { ctx.saved(); }
        });
        let q = (t("general.resetAsk"), t("general.resetText"), t("general.resetYes"), t("clips.cancel"));
        if ui.ask(&mut self.reset, Question { title: &q.0, text: &q.1, yes: &q.2, no: &q.3, danger: true }) {
            ctx.settings = fresh(&ctx.settings, &rune_win::locale());
            ctx.saved();
            ui.toast(Toast::good(t("general.resetDone")));
        }
    }
}

/// A new install's settings, but for what is not this program's alone to forget: the language, where the clips are.
fn fresh(old: &Settings, locale: &str) -> Settings {
    let mut s = Settings::new_install(locale);
    s.general.language = old.general.language.clone();
    s.output.folder = old.output.folder.clone();
    s.more = old.more.clone();
    s
}

impl GeneralPage {
    /// What threads of this page's have made meanwhile.
    fn arrived(&mut self, ui: &mut Ui) {
        if let Some(r) = self.report.take() {
            match r {
                Ok(p) => {
                    ui.toast(Toast::good(tf("status.reportSaved", &[&ltr(&p.file_name().unwrap_or_default().to_string_lossy())])));
                    let _ = std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", p.display())).spawn();
                }
                Err(e) => { warn!("report: {e}"); ui.toast(Toast::bad(t("error.generic"))); }
            }
        }
    }

    fn theme(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let a = &mut ctx.settings.appearance;
        let custom = a.theme.eq_ignore_ascii_case("custom") && Color::parse(&a.first).is_some();
        let mut changed = false;
        group(ui, &t("general.cardTheme"), |ui| {
            ui.space(12.0);
            ui.caption(&t("general.themeTip"));
            ui.space(14.0);
            ui.row(lay().gap(14.0).align(Align::Start), |ui| {
                let first = Color::parse(&a.first).filter(|_| custom);
                let r = swatch(ui, &t("general.themeFirst"), first, true, true);
                if r.clicked { self.picking = if self.picking == Some(false) { None } else { Some(false) }; }
                let mut c = first.unwrap_or(ui.theme.bg);
                if self.pick_colour(ui, &r, false, &mut c, None) {
                    if !custom { a.second = None; }
                    (a.theme, a.first) = ("custom".into(), c.hex());
                    changed = true;
                }
                let second = a.second.as_deref().and_then(Color::parse).filter(|_| custom);
                let r = swatch(ui, &t("general.themeSecond"), second, false, custom);
                if r.clicked { self.picking = if self.picking == Some(true) { None } else { Some(true) }; }
                let mut c = second.or(first).unwrap_or(ui.theme.bg);
                let mut none = false;
                if self.pick_colour(ui, &r, true, &mut c, second.is_some().then_some(&mut none)) { a.second = Some(c.hex()); changed = true; }
                if none { a.second = None; self.picking = None; changed = true; }
                ui.space(8.0);
                ui.col(lay().fit().gap(8.0), |ui| {
                    if Button::new(&t("general.themeRandom")).icon("dice-five").show(ui).clicked { let (x, y) = by_chance(); (a.theme, a.first, a.second) = ("custom".into(), x.hex(), Some(y.hex())); changed = true; }
                    if Button::new(&t("general.themeReset")).icon("arrow-counter-clockwise").enabled(custom).show(ui).clicked { *a = Appearance::default(); self.picking = None; changed = true; }
                });
            });
        });
        changed
    }
    /// The colours under a square; true when one was chosen. `none`: there is a second colour to take away.
    fn pick_colour(&mut self, ui: &mut Ui, by: &Response, second: bool, c: &mut Color, none: Option<&mut bool>) -> bool {
        let mut open = self.picking == Some(second);
        if !open { return false; }
        const SWATCHES: [u32; 14] = [0x2B3A8C, 0x0E5E6F, 0x1F6F50, 0x6B4FA0, 0x8C2B6E, 0xA63D40, 0xC46A2B, 0x171717, 0xF7D6DE, 0xD6E8F7, 0xD9F2E0, 0xFFE8C2, 0xE4DAF7, 0xF4F4F4];
        let chosen = ui.popup(by, &mut open, PopupOptions { pad: 14.0, ..Default::default() }, |ui| {
            let r = ColorPicker::new(c).swatches(&SWATCHES.map(Color::rgb)).show(ui);
            if let Some(none) = none { ui.space(8.0); ui.row(lay(), |ui| *none = ui.link(&t("general.themeNoSecond")).clicked); }
            r.changed
        });
        if !open { self.picking = None; }
        chosen == Some(true)
    }

    fn start(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut changed = false;
        let g = &mut ctx.settings.general;
        group(ui, &t("general.cardStartup"), |ui| {
            changed |= ui.setting_toggle(&t("general.startup"), &t("general.startupTip"), &mut g.start_with_windows).changed;
        });
        changed
    }

    fn help(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        group(ui, &t("general.cardHelp"), |ui| {
            ui.setting(&t("status.report"), &t("general.reportTip"), |ui| {
                if Button::new(&t("general.reportSave")).icon("file-text").busy(self.report.busy()).show(ui).clicked && !ctx.demo() {
                    let (s, st, c) = (ctx.settings.clone(), status(ctx).cloned(), caps(ctx).cloned());
                    self.report = Task::run(&ctx.waker, move || report::save(&s, st, c));
                }
            });
            ui.divider();
            ui.setting(&t("general.reset"), &t("general.resetTip"), |ui| if Button::new(&t("general.resetYes")).danger().icon("arrow-counter-clockwise").show(ui).clicked { self.reset = true; });
        });
    }
}

fn language(ui: &mut Ui, ctx: &mut Ctx) -> bool {
    let mut changed = false;
    group(ui, "", |ui| {
        let items: Vec<(String, &str, &str)> = LANGUAGES.iter().map(|l| (l.code.to_string(), l.name, l.english)).collect();
        changed = ui.setting_icon("chats-circle", &t("general.language"), "", |ui| Dropdown::detailed(&mut ctx.settings.general.language, &items).search().width(230.0).show(ui).changed);
    });
    changed
}

/// A square with a theme's colour; without one, every colour with a plus (the first) or an empty place (the second).
fn swatch(ui: &mut Ui, words: &str, c: Option<Color>, first: bool, on: bool) -> Response {
    const ALL: [(f32, Color); 5] = [(0.0, Color(0xFFFF5A5A)), (0.3, Color(0xFFFFD54A)), (0.55, Color(0xFF3DDC84)), (0.8, Color(0xFF4FC3F7)), (1.0, Color(0xFFC58BF4))];
    ui.enabled(on, |ui| ui.key(words, |ui| ui.col(lay().fit().gap(6.0).align(Align::Center), |ui| {
        let r = ui.canvas(lay().size(84.0, 84.0).radius(20.0), Sense::CLICK | Sense::FOCUS, |p, r| {
            let b = if r.down { p.rect().shrink(2.0) } else { p.rect() };
            let (ink, line) = (p.theme().text, p.theme().control_stroke);
            let corner = Rect::around(vec2(b.right() - 17.0, b.y + 17.0), 24.0, 24.0);
            match c {
                Some(c) => { p.fill(b, 20.0, c); p.stroke(b, 20.0, 1.0, ink.fade(0.2)); p.fill(corner, 12.0, Color(0xB0101010)); p.icon("pencil-simple", corner.shrink(5.5), Color::WHITE); }
                None if first => { p.fill(b, 20.0, Fill::Stops { from: vec2(0.0, 0.0), to: vec2(1.0, 1.0), stops: &ALL }); let m = Rect::around(b.center(), 30.0, 30.0); p.fill(m, 15.0, Color::WHITE); p.icon("plus", m.shrink(7.0), Color::BLACK); }
                None => { p.stroke(b, 20.0, 1.5, line); p.icon("plus", Rect::around(b.center(), 18.0, 18.0), ink); }
            }
            if r.hovered { p.stroke(b, 20.0, 2.0, ink.fade(0.7)); }
        });
        ui.name(r.id, words, Role::Button);
        ui.text(Text::new(words).size(12.0).muted().center());
        r
    })))
}
/// Two colours by chance: any hue, the second 40 to 160 degrees from it, rich, never grey.
fn by_chance() -> (Color, Color) {
    let b: [u8; 7] = rune_win::hash::random().unwrap_or([200, 90, 1, 128, 128, 128, 128]);
    let k = |n: usize| b[n] as f32 / 255.0;
    let hue = k(0) * 360.0;
    let turn = (40.0 + k(1) * 120.0) * if b[2] & 1 == 0 { -1.0 } else { 1.0 };
    (Color::from_hsv(hue, 0.55 + k(3) * 0.35, 0.3 + k(4) * 0.45), Color::from_hsv((hue + turn).rem_euclid(360.0), 0.55 + k(5) * 0.35, 0.45 + k(6) * 0.45))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_reset_keeps_what_is_the_users() {
        let mut s = Settings::new_install("en");
        (s.general.language, s.output.folder, s.video.fps) = ("ar".into(), r"D:\Clips".into(), 144);
        s.more.insert("filters".into(), serde_json::json!({ "games": [{ "exe": r"C:\g.exe" }] }));
        let n = fresh(&s, "en-US");
        assert_eq!((n.general.language.as_str(), n.output.folder.as_str(), n.video.fps, rune_gaming::leftovers::programs(&n.more).len()), ("ar", r"D:\Clips", 60, 1));
    }
}
