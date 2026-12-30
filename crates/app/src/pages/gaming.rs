//! What Rune does around games: a hub of three features, each on a page of its own; here the hub and the screen's colours.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, Task, page_body};
use rune_core::ipc::Request;
use rune_core::settings::*;
use rune_core::text::{count, ltr, t};
use rune_gaming::library::Game;
use rune_gaming::{library, steam, vibrance};
use rune_uikit::*;
use std::path::PathBuf;

#[path = "gaming_steam.rs"]
mod steam_page;
#[path = "gaming_trophies.rs"]
mod trophies_page;

pub fn page() -> Box<dyn Page> { Box::new(GamingPage::default()) }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
enum View { #[default] Hub, Colours, Trophies, Steam }
impl View { fn title(self) -> &'static str { match self { View::Hub => "nav.looks", View::Colours => "capture.colours", View::Trophies => "trophies.title", View::Steam => "achievements.title" } } }

/// The games on this PC; looked for once a visit.
#[derive(Default)]
struct Installed { all: Vec<Game>, look: Task<Vec<Game>>, asked: bool }
impl Installed {
    fn look(&mut self, ctx: &Ctx) {
        if std::mem::replace(&mut self.asked, true) { return; }
        if ctx.demo() {
            self.all = ["Hollow Knight: Silksong|Hollow Knight Silksong", "Elden Ring|eldenring", "Rocket League|RocketLeague", "Hades II|Hades2"].iter().map(|g| {
                let (name, exe) = g.split_once('|').unwrap_or((g, g));
                let exe = PathBuf::from(format!(r"C:\Games\{name}\{exe}.exe"));
                Game { name: name.into(), folder: exe.parent().map(Into::into).unwrap_or_default(), picture: None, exe }
            }).collect();
            return;
        }
        self.look = Task::run(&ctx.waker, library::games);
    }
    fn frame(&mut self) { if let Some(g) = self.look.take() { self.all = g; } }
    /// The picture of the game whose program has this name (no ".exe").
    fn picture(&self, exe: &str) -> Option<PathBuf> { self.all.iter().find(|g| stem(&g.exe).eq_ignore_ascii_case(exe)).and_then(|g| g.picture.clone()) }
}
fn stem(p: &std::path::Path) -> String { p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() }

#[derive(Default)]
struct GamingPage {
    view: View, games: Installed, adding: bool, find: String,
    /// The card's driver lets the colours be set (NVIDIA and AMD); asked once.
    colours: Option<bool>, colours_look: Task<bool>, steam: bool,
    trophies: trophies_page::Trophies, achievements: steam_page::Achievements,
}

impl GamingPage {
    /// Made-up games for a picture of the page RUNE_VIEW names.
    fn demo(&mut self, ctx: &mut Ctx) {
        (self.colours, self.steam) = (Some(true), true);
        let v = std::env::var("RUNE_VIEW").unwrap_or_default();
        if v.is_empty() { return; }
        ctx.settings.colours.games = [("Hollow Knight Silksong", "Hollow Knight: Silksong", 82), ("VALORANT-Win64-Shipping", "VALORANT", 65)].map(|g| GameColour { exe: g.0.into(), label: g.1.into(), level: g.2, ..Default::default() }).into();
        ctx.settings.trophies.on = true;
        self.go(ctx, match v.as_str() { "colours" => View::Colours, "trophies" => View::Trophies, "steam" => View::Steam, _ => View::Hub });
    }
    fn go(&mut self, ctx: &mut Ctx, to: View) {
        if self.view == View::Steam && to != View::Steam { self.achievements = Default::default(); }
        self.view = to;
        self.adding = false;
        match to { View::Colours => self.games.look(ctx), View::Steam => self.achievements.opened(ctx), _ => {} }
        if to == View::Colours { send(ctx, Request::Caps); }
    }
}
impl Page for GamingPage {
    fn opened(&mut self, ctx: &mut Ctx) {
        let colours = self.colours;
        *self = GamingPage { colours, ..Default::default() };
        if ctx.demo() { self.demo(ctx); return; }
        self.steam = steam::folder().is_some();
        if colours.is_none() { self.colours_look = Task::run(&ctx.waker, vibrance::supported); }
    }
    fn closed(&mut self, _ctx: &mut Ctx) { let colours = self.colours; *self = GamingPage { colours, ..Default::default() }; }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.games.frame();
        if let Some(c) = self.colours_look.take() { self.colours = Some(c); }
        if self.view == View::Hub { self.hub(ui, ctx); return; }
        let mut back = ctx.front && ui.shortcut(vk::ESCAPE, Mods::NONE);
        ui.col(lay().align(Align::Center).pads(4.0, 0.0, 12.0, 0.0), |ui| ui.row(lay().wide().max_w(900.0).h(64.0).gap(12.0).pads(0.0, 8.0, 0.0, 0.0), |ui| {
            back |= ui.icon_toggle("arrow-left", &t("editor.back"), 38.0, false).clicked;
            ui.col(lay().fit_w(), |ui| {
                ui.text(Text::new(t("nav.looks")).size(12.0).muted());
                let size = if ui.size().x < 1000.0 { 19.0 } else { 24.0 };
                ui.text(Text::new(t(self.view.title())).size(size).bold());
            });
            ui.space(8.0);
            if self.view == View::Colours { self.add_colours(ui, ctx); }
        }));
        let view = self.view;
        ui.scroll_id(Id::new(("gaming", view)), lay().grow().align(Align::Center).pads(4.0, 10.0, 12.0, 64.0), |ui| ui.col(lay().wide().max_w(900.0).gap(24.0), |ui| match view {
            View::Colours => self.colours(ui, ctx),
            View::Trophies => self.trophies.show(ui, ctx),
            _ => self.achievements.show(ui, ctx),
        }));
        if back { self.go(ctx, View::Hub); }
    }
}

/// A word in its colour beside a feature's name; in a narrow window only its icon, the words on a tooltip.
fn tag(ui: &mut Ui, icon: &str, words: &str, tip: &str, ink: Color) {
    let narrow = ui.size().x < 1000.0;
    let r = ui.sensed_row(lay().fit().h(32.0).pads(10.0, 0.0, if narrow { 10.0 } else { 13.0 }, 0.0).gap(8.0).radius(12.0).bg(ink.fade(0.13)), Sense::HOVER, |ui, _| { ui.icon(icon, 16.0, ink); if !narrow { ui.text(Text::new(words).size(12.5).color(ink)); } });
    if narrow || !tip.is_empty() { r.tip(ui, if tip.is_empty() { words.to_string() } else if narrow { format!("{words}\n{tip}") } else { tip.to_string() }); }
}

impl GamingPage {
    fn hub(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let mut to = None;
        page_body(ui, PageId::Gaming, |ui| group(ui, "", |ui| {
            let safe = ui.theme.success;
            let s = &ctx.settings;
            if self.colours == Some(true) {
                let now = match s.colours.games.as_slice() { [] => t("gaming.noGames"), [g] => format!("{} · {}", colour_name(g), percent(g.level as f64)), all => count("count.games", all.len() as u64) };
                if feature(ui, View::Colours, &now, Some((&t("gaming.onlineSafe"), safe)), None).0 { to = Some(View::Colours); }
                ui.divider();
            }
            let now = t(if !s.trophies.on { "gaming.off" } else if s.trophies.save_clip { "gaming.onClip" } else { "gaming.on" });
            let mut on = s.trophies.on;
            let (open, turned) = feature(ui, View::Trophies, &now, None, Some(&mut on));
            if turned { ctx.settings.trophies.on = on; ctx.saved(); } else if open { to = Some(View::Trophies); }
            if self.steam {
                ui.divider();
                if feature(ui, View::Steam, &t("achievements.about"), None, None).0 { to = Some(View::Steam); }
            }
        }));
        if let Some(v) = to { self.go(ctx, v); }
    }

    fn add_colours(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let b = Button::new(&t("capture.coloursAdd")).icon("plus").primary().show(ui);
        let ok = ui.theme.success;
        tag(ui, "check", &t("gaming.onlineSafe"), "", ok);
        if b.clicked { self.adding = !self.adding; if self.adding { send(ctx, Request::Caps); } }
        let listed = |exe: &str| ctx.settings.colours.games.iter().any(|g| g.exe.eq_ignore_ascii_case(exe));
        let mut open: Vec<(String, String)> = vec![];
        for w in caps(ctx).map(|c| c.windows.as_slice()).unwrap_or_default() {
            let e = w.id.rsplit(':').next().unwrap_or("");
            let e = e.strip_suffix(".exe").unwrap_or(e);
            let game = rune_core::games::kind(e, None, None, &|_| false) != rune_core::games::Kind::NotGame;
            if !e.is_empty() && game && !listed(e) && !open.iter().any(|o| o.0.eq_ignore_ascii_case(e)) { open.push((e.into(), w.name.clone())); }
        }
        let here: Vec<&Game> = self.games.all.iter().filter(|g| { let e = stem(&g.exe); !listed(&e) && !open.iter().any(|o| o.0.eq_ignore_ascii_case(&e)) }).collect();
        let groups = [
            (t("gaming.openNow"), open.iter().map(|o| Line { about: o.1.clone(), ..Line::app(o.0.clone(), ltr(&o.0)) }).collect::<Vec<_>>()),
            (t("gaming.installed"), here.iter().map(|g| Line { picture: Some(g.picture.clone().unwrap_or_default()), ..Line::new("game-controller", ltr(&g.name)) }).collect()),
        ];
        let none = t(if self.games.look.busy() { "achievements.loadingGames" } else { "capture.coloursNone" });
        let hit = list_under(ui, &b, &mut self.adding, 340.0, &mut self.find, &groups, &none, |_| false);
        let new = hit.map(|(g, n)| if g == 0 { GameColour { exe: open[n].0.clone(), label: open[n].1.clone(), ..Default::default() } } else { GameColour { exe: stem(&here[n].exe), label: here[n].name.clone(), ..Default::default() } });
        if let Some(g) = new { ctx.settings.colours.games.push(g); ctx.saved(); }
    }
    fn colours(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let (mut changed, mut gone) = (false, None);
        let c = &mut ctx.settings.colours;
        if c.games.is_empty() {
            ui.col(lay().h(260.0), |ui| ui.empty("palette", &t("gaming.noGames"), &t("gaming.coloursAbout"), |_| {}));
            return;
        }
        group(ui, "", |ui| for (n, g) in c.games.iter_mut().enumerate() {
            let picture = self.games.picture(&g.exe);
            ui.key(&g.exe.clone(), |ui| {
                if n > 0 { ui.divider(); }
                ui.row(lay().pads(0.0, 12.0, 0.0, 12.0).gap(14.0), |ui| {
                    game_picture(ui, picture.as_deref(), 92.0);
                    ui.text_in(Text::new(colour_name(g)).size(14.0).semi().lines(2), lay().grow());
                    let r = Slider::new(&mut g.level, 50..=100).step(1.0).default(75).width(if ui.size().x < 1000.0 { 150.0 } else { 240.0 }).show_as(&|v| format!("{v:.0}%")).show(ui);
                    ui.name(r.id, &t("capture.coloursLevel"), Role::Slider);
                    changed |= r.settled();
                    ui.row(lay().w(44.0).justify(Justify::End), |ui| { ui.text(Text::new(format!("{}%", g.level)).medium().ltr()); });
                    if ui.icon_toggle("x", &t("capture.removeApp"), 34.0, false).clicked { gone = Some(n); }
                });
            });
        });
        if let Some(n) = gone { c.games.remove(n); changed = true; }
        group(ui, "", |ui| changed |= ui.setting_toggle(&t("capture.coloursClips"), &t("gaming.clipsTip"), &mut c.on_recording).changed);
        ui.caption(&t("gaming.coloursAbout"));
        if changed { ctx.saved(); }
    }
}
fn colour_name(g: &GameColour) -> String { ltr(if g.label.is_empty() { &g.exe } else { &g.label }) }

/// A feature's line in the hub; (its page is to open, its switch was turned).
fn feature(ui: &mut Ui, v: View, now: &str, word: Option<(&str, Color)>, switch: Option<&mut bool>) -> (bool, bool) {
    let mut turned = false;
    let r = ui.key(v, |ui| ui.sensed_row(lay().h(88.0).pads(6.0, 0.0, 10.0, 0.0).gap(18.0).radius(18.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let (h, over) = (ui.fade(r.id.with("h"), r.hovered), ui.theme.hover_fill);
        ui.under(|p| { let q = p.rect(); p.fill(q, 18.0, over.fade(h)); });
        picture(ui, v);
        ui.col(lay().grow().gap(3.0), |ui| {
            ui.row(lay().gap(10.0), |ui| { ui.text(Text::new(t(v.title())).size(15.0).semi()); if let Some((w, c)) = word { ui.badge(w, c); } });
            ui.text(Text::new(now).size(12.5).muted());
        });
        if let Some(on) = switch { let s = ui.toggle(on); turned = s.changed; ui.name(s.id, &t(v.title()), Role::Toggle); }
        let c = ui.theme.text2;
        ui.icon("caret-right", 16.0, c);
    }));
    ui.name(r.id, &t(v.title()), Role::Button);
    (r.clicked && !turned, turned)
}
fn picture(ui: &mut Ui, v: View) {
    let c = ui.theme.accent_text;
    ui.canvas(lay().size(56.0, 56.0), Sense::NONE, |p, _| {
        let r = p.rect();
        match v {
            // The same dusk twice: dull, and as lively as the setting makes a screen.
            View::Colours => p.clip(r, 14.0, |p| {
                for (x, sky, sun, hill) in [(0.0, [0x6F7480, 0x9A928E], 0xCFC8BC, 0x5B5560), (r.w / 2.0, [0x2F6BFF, 0xFF8A4C], 0xFFE08A, 0x5A2A8C)] {
                    p.clip(rect(x, 0.0, r.w / 2.0, r.h), 0.0, |p| {
                        p.fill(r, 0.0, Fill::down(Color::rgb(sky[0]), Color::rgb(sky[1])));
                        p.circle(vec2(r.w / 2.0, r.h * 0.5), r.w * 0.17, Color::rgb(sun));
                        p.circle(vec2(r.w * 0.2, r.h * 1.25), r.w * 0.6, Color::rgb(hill));
                        p.circle(vec2(r.w * 0.85, r.h * 1.35), r.w * 0.62, Color::rgb(hill).mix(Color::BLACK, 0.25));
                    });
                }
                p.fill(rect(r.w / 2.0 - 0.75, 0.0, 1.5, r.h), 0.0, Color::WHITE.fade(0.85));
            }),
            View::Trophies => p.icon("trophy", r.shrink(12.0), c),
            _ => {
                // Steam's badge: a star of two squares with a round hole, two ribbons, a line.
                let k = 56.0 / 48.0;
                if let Some(s) = p.svg("M 24,1 L 27.64,4.64 L 34.93,4.64 L 34.93,11.93 L 38.57,15.57 L 34.93,19.21 L 34.93,26.5 L 27.64,26.5 L 24,30.14 L 20.36,26.5 L 13.07,26.5 L 13.07,19.21 L 9.43,15.57 L 13.07,11.93 L 13.07,4.64 L 20.36,4.64 Z M 30.8,15.57 A 6.8,6.8 0 1 0 17.2,15.57 A 6.8,6.8 0 1 0 30.8,15.57 Z") { p.path(&s, vec2(0.0, 0.0), k, Color::rgb(0x2F97F7)); }
                if let Some(s) = p.svg("M 14.28,32.57 L 21.27,32.57 L 21.27,42.14 L 17.93,42.14 Z M 33.72,32.57 L 26.73,32.57 L 26.73,42.14 L 30.07,42.14 Z M 14.28,45.6 L 33.72,45.6 L 33.72,47 L 14.28,47 Z") { p.path(&s, vec2(0.0, 0.0), k, Color::rgb(0x1686F5)); }
            }
        }
    });
}
