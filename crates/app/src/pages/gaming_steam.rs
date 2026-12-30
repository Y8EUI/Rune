//! Steam's achievements to look at: read from Steam's own files, so it connects to nothing and changes nothing.
use crate::pages::parts::*;
use crate::shell::{Ctx, Task};
use rune_core::text::{count, ltr, t, tf, windows_locale};
use rune_gaming::steam::{self, Achievement, Game};
use rune_uikit::*;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Show { #[default] All, Unlocked, Locked }

#[derive(Default)]
pub struct Achievements {
    games: Vec<Game>, looking: Task<Vec<Game>>, find: String, picking: bool,
    game: Option<Game>, rows: Vec<Row>, reading: Task<Vec<Achievement>>, read: bool,
    show: Show, search: String, none: bool,
}
struct Row { a: Achievement, revealed: bool }
impl Row {
    /// Hidden and locked: Steam's words for that until "Show", as the description can spoil a story.
    fn veiled(&self) -> bool { self.a.hidden && !self.a.unlocked && !self.revealed }
    fn name(&self) -> String { if self.veiled() { t("achievements.hidden") } else { ltr(&self.a.name) } }
    fn about(&self) -> String { if self.veiled() { t("achievements.hiddenTip") } else { ltr(&self.a.description) } }
    fn matches(&self, search: &str) -> bool { search.is_empty() || self.name().to_lowercase().contains(search) || self.about().to_lowercase().contains(search) }
}

impl Achievements {
    pub fn opened(&mut self, ctx: &mut Ctx) {
        if ctx.demo() { self.demo(); return; }
        self.looking = Task::run(&ctx.waker, steam::games);
    }
    fn demo(&mut self) {
        let g = |app, name: &str, total, unlocked| Game { app, name: name.into(), total, unlocked, picture: None };
        self.games = vec![g(1, "Hollow Knight: Silksong", 52, 19), g(2, "Hades II", 50, 8)];
        self.game = self.games.first().cloned();
        let a = |name: &str, about: &str, unlocked, percent, hidden| Row { a: Achievement { api: name.into(), name: name.into(), description: about.into(), unlocked, time: if unlocked { 1_790_000_000 } else { 0 }, percent: Some(percent), hidden, ..Default::default() }, revealed: false };
        self.rows = vec![a("Weaver Queen", "Defeat Hornet's last foe", true, 6.4, false), a("Pilgrim", "Reach the Citadel", true, 41.2, false), a("Steel Heart", "Finish the game in Steel Soul mode", false, 2.1, false), a("Secret", "It would spoil the story", false, 11.0, true), a("Champion", "Win an online event", false, 0.7, false)];
        self.read = true;
    }
    fn pick(&mut self, ctx: &Ctx, g: Game) {
        if self.game.as_ref().is_some_and(|x| x.app == g.app) { return; }
        let app = g.app;
        let (games, find) = (std::mem::take(&mut self.games), std::mem::take(&mut self.find));
        *self = Achievements { games, find, game: Some(g), ..Default::default() };
        self.reading = Task::run(&ctx.waker, move || steam::achievements(app));
    }

    fn frame(&mut self) {
        if let Some(g) = self.looking.take() { self.games = g; }
        if let Some(a) = self.reading.take() {
            self.rows = a.into_iter().map(|a| Row { a, revealed: false }).collect();
            (self.read, self.none) = (true, self.rows.is_empty());
        }
    }

    pub fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.frame();
        ui.col(lay().gap(12.0), |ui| {
            ui.row(lay().gap(18.0), |ui| { self.picker(ui, ctx); self.progress(ui); });
            if self.none { ui.notice(ToastKind::Info, &count("achievements", 0)); }
            if self.reading.busy() { ui.row(lay().gap(10.0), |ui| { let c = ui.theme.accent; ui.spinner(18.0, c); ui.text(Text::new(t("achievements.loading")).muted()); }); }
        });
        if !self.rows.is_empty() { self.list(ui, ctx); }
        else if self.game.is_none() { ui.col(lay().h(230.0), |ui| ui.empty("trophy", &t("achievements.pick"), &t("achievements.about"), |_| {})); }
    }

    fn picker(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let (bg, line) = (ui.theme.field, ui.theme.stroke_strong);
        let g = self.game.clone();
        let r = ui.sensed_row(lay().grow().min_h(60.0).pads(8.0, 8.0, 14.0, 8.0).gap(14.0).radius(16.0).bg(bg).stroke(line, 1.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let (h, over) = (ui.fade(r.id.with("h"), r.hovered), ui.theme.hover_fill);
            ui.under(|p| { let q = p.rect(); p.fill(q, 16.0, over.fade(h)); });
            game_picture(ui, g.as_ref().and_then(|g| g.picture.as_deref()), 92.0);
            ui.col(lay().grow().gap(2.0), |ui| match &g {
                Some(g) => { ui.text(Text::new(ltr(&g.name)).size(14.0).semi().lines(2)); ui.text(Text::new(count("count.achievements", if self.rows.is_empty() { g.total as u64 } else { self.rows.len() as u64 })).size(12.0).muted()); }
                None => { ui.text(Text::new(t("achievements.pick")).size(14.0).semi()); }
            });
            let c = ui.theme.text2;
            ui.icon("caret-down", 15.0, c);
        });
        ui.name(r.id, &t("achievements.pick"), Role::Choice);
        if r.clicked { self.picking = !self.picking; }
        let lines = self.games.iter().map(|g| Line { picture: Some(g.picture.clone().unwrap_or_default()), about: tf("achievements.of", &[&g.unlocked.to_string(), &count("count.achievements", g.total as u64)]), ..Line::new("game-controller", ltr(&g.name)) }).collect();
        let none = t(if self.looking.busy() { "achievements.loadingGames" } else { "achievements.noGames" });
        let hit = list_under(ui, &r, &mut self.picking, 400.0, &mut self.find, &[(String::new(), lines)], &none, |_| false);
        if let Some((_, n)) = hit { let g = self.games[n].clone(); self.pick(ctx, g); }
    }
    fn progress(&self, ui: &mut Ui) {
        if self.rows.is_empty() { return; }
        let (has, all) = (self.rows.iter().filter(|r| r.a.unlocked).count(), self.rows.len());
        ui.col(lay().w(230.0).gap(8.0), |ui| {
            ui.text(Text::new(tf("achievements.progress", &[&has.to_string(), &all.to_string(), &(has * 100 / all).to_string()])).size(12.5).muted());
            ui.progress(has as f32 / all as f32);
        });
    }

    fn list(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let narrow = ui.size().x < 1000.0;
        ui.col(lay().gap(12.0), |ui| {
            if narrow { TextField::new(&mut self.search).search().hint(&t("achievements.search")).show(ui); }
            let bar = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui)| if narrow { ui.wrap(lay().gap(10.0), |ui| f(ui)) } else { ui.row(lay().gap(10.0), |ui| f(ui)) };
            bar(ui, &mut |ui| {
                ui.segmented(&mut self.show, &[(Show::All, t("achievements.all").as_str()), (Show::Unlocked, &t("achievements.showUnlocked")), (Show::Locked, &t("achievements.showLocked"))]);
                if !narrow { ui.col(lay().grow(), |ui| { TextField::new(&mut self.search).search().hint(&t("achievements.search")).show(ui); }); }
            });
            let search = self.search.trim().to_lowercase();
            let shown: Vec<usize> = (0..self.rows.len()).filter(|&i| { let r = &self.rows[i]; (self.show == Show::All || r.a.unlocked == (self.show == Show::Unlocked)) && r.matches(&search) }).collect();
            if shown.is_empty() { ui.row(lay().h(70.0).center(), |ui| { ui.text(Text::new(t("picker.noResults")).muted()); }); }
            let app = self.game.as_ref().map_or(0, |g| g.app);
            let (rows, demo) = (&mut self.rows, ctx.demo());
            ui.rows(shown.len(), 74.0, 0.0, |ui, n| { achievement(ui, &mut rows[shown[n]], app, demo) });
        });
    }
}

/// One line of the list.
fn achievement(ui: &mut Ui, r: &mut Row, app: u32, demo: bool) {
    let line = ui.theme.stroke;
    let icon = if r.a.unlocked { r.a.icon.clone() } else if r.a.icon_locked.is_empty() { r.a.icon.clone() } else { r.a.icon_locked.clone() };
    ui.key(&r.a.api.clone(), |ui| {
        ui.row(lay().h(74.0).gap(14.0), |ui| {
            ui.under(|p| { let s = p.size(); p.fill(rect(0.0, 0.0, s.x, 1.0), 0.0, line); });
            ui.row(lay().fit(), |ui| Thumb::new(("achievement", app, &icon)).lay(lay().size(46.0, 46.0)).radius(10.0).icon(if r.a.unlocked { "trophy" } else { "lock" }).show(ui, move || if demo { None } else { decode(&steam::icon(app, &icon, true)?, 128).ok() }));
            ui.col(lay().grow().gap(2.0), |ui| {
                ui.row(lay().gap(8.0), |ui| {
                    ui.text(Text::new(r.name()).size(13.5).semi());
                    if r.veiled() && ui.link(&t("achievements.show")).clicked { r.revealed = true; }
                });
                let about = r.about();
                if !about.is_empty() { ui.text(Text::new(about).size(12.0).muted().lines(2)); }
            });
            ui.col(lay().fit_w().gap(2.0).align(Align::End), |ui| {
                if let Some(p) = r.a.percent {
                    // A gold trophy's share, as the notifications count it.
                    let c = if p < 10.0 { ui.theme.warning } else { ui.theme.text };
                    let p = (p * 10.0).round() / 10.0;
                    ui.text(Text::new(tf("achievements.players", &[&if p.fract() == 0.0 { format!("{p:.0}") } else { format!("{p:.1}") }])).size(12.0).color(c));
                }
                let state = if !r.a.unlocked { t("achievements.locked") } else if r.a.unlocked && r.a.time > 0 { tf("achievements.unlockedOn", &[&date(r.a.time)]) } else { t("achievements.unlocked") };
                ui.text(Text::new(state).size(12.0).muted());
            });
        });
    });
}

/// "12 March 2026" in the window's language.
fn date(unix: u32) -> String {
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx};
    use windows::core::PCWSTR;
    let (y, m, d) = rune_core::log::civil((unix as i64).div_euclid(86_400));
    let at = SYSTEMTIME { wYear: y as u16, wMonth: m as u16, wDay: d as u16, ..Default::default() };
    let place = rune_win::wide(windows_locale());
    let how = rune_win::wide(t("date.dayMonthYear"));
    let mut b = [0u16; 80];
    let n = unsafe { GetDateFormatEx(PCWSTR(place.as_ptr()), ENUM_DATE_FORMATS_FLAGS(0), Some(&at), PCWSTR(how.as_ptr()), Some(&mut b), PCWSTR::null()) };
    if n > 0 { rune_win::from_wide(&b) } else { ltr(&format!("{y}-{m:02}-{d:02}")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_hidden_one_is_not_found_by_its_real_name() {
        let row = |unlocked| Row { a: Achievement { api: "Ending".into(), name: "Name Ending".into(), unlocked, hidden: true, ..Default::default() }, revealed: false };
        assert!(row(false).veiled() && !row(false).matches("ending"));
        assert!(row(true).matches("ending"));
    }
}
