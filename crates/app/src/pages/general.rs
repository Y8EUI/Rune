//! The program itself: its look and language, how it starts, where clips go, what it says when something is saved.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, Task, page_body};
use rune_captions::Part;
use rune_core::ipc::Request;
use rune_core::settings::*;
use rune_core::text::{LANGUAGES, ltr, t, tf};
use rune_core::{paths, warn};
use rune_share::cloud::{self, Provider};
use rune_uikit::*;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

#[path = "report.rs"]
mod report;

pub fn page() -> Box<dyn Page> { Box::new(GeneralPage::default()) }

#[derive(Default)]
struct GeneralPage {
    picking: Option<bool>, folder: Task<Option<PathBuf>>, sound: Task<Option<PathBuf>>, made: Task<bool>, own_sound: bool,
    clouds: Vec<(Provider, PathBuf, bool)>, look: Task<Vec<(Provider, PathBuf, bool)>>, models: [u64; 2],
    report: Task<io::Result<PathBuf>>, reset: bool,
}

impl Page for GeneralPage {
    fn opened(&mut self, ctx: &mut Ctx) {
        *self = Default::default();
        send(ctx, Request::Caps);
        if ctx.demo() { self.clouds = vec![(Provider::OneDrive, r"C:\Users\Demo\OneDrive".into(), true)]; self.models = [596 << 20, 0]; return; }
        self.own_sound = own_sound().is_file();
        self.look = Task::run(&ctx.waker, || cloud::folders().iter().map(|f| (f.provider, f.path.clone(), f.provider.running())).collect());
        self.count_models();
    }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.arrived(ui, ctx);
        page_body(ui, PageId::General, |ui| {
            let mut changed = language(ui, ctx);
            changed |= self.theme(ui, ctx);
            changed |= self.start(ui, ctx);
            changed |= self.storage(ui, ctx);
            changed |= self.alerts(ui, ctx);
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
    fn count_models(&mut self) { self.models = [Part::Engine.on_disk() + Part::Whisper.on_disk(), Part::Arabic.on_disk()]; }
    /// What threads of this page's have made meanwhile.
    fn arrived(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if let Some(c) = self.look.take() { self.clouds = c; }
        if let Some(Some(f)) = self.folder.take() { ctx.settings.output.folder = f.to_string_lossy().into_owned(); ctx.saved(); }
        if let Some(Some(f)) = self.sound.take() { self.made = Task::run(&ctx.waker, move || import_sound(&f).inspect_err(|e| warn!("save sound: {e}")).is_ok()); }
        if let Some(ok) = self.made.take() { if ok { self.own_sound = true; play(&own_sound()); } else { ui.toast(Toast::bad(t("general.soundBad"))); } }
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

    fn storage(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut changed = false;
        group(ui, &t("general.cardStorage"), |ui| {
            ui.space(12.0);
            ui.text(Text::new(t("saving.folder")).size(14.0).medium());
            ui.space(8.0);
            let folder = PathBuf::from(&ctx.settings.output.folder);
            ui.row(lay().gap(8.0), |ui| {
                let (bg, line) = (ui.theme.field, ui.theme.stroke_strong);
                let r = ui.sensed_row(lay().grow().h(36.0).pad_xy(14.0, 0.0).gap(9.0).radius(18.0).bg(bg).stroke(line, 1.0), Sense::HOVER, |ui, _| {
                    let c = ui.theme.text2;
                    ui.icon("folder", 17.0, c);
                    ui.text_in(Text::new(ctx.settings.output.folder.as_str()).ltr(), lay().grow());
                });
                r.tip(ui, ltr(&ctx.settings.output.folder));
                if Button::new(&t("saving.browse")).busy(self.folder.busy()).show(ui).clicked { self.folder = pick(ui, Pick::Folder, Some(folder.clone())); }
                if ui.icon_button("folder-open", &t("status.openFolder")).clicked { let _ = std::fs::create_dir_all(&folder); rune_win::open(&folder); }
            });
            // Said by the recorder: it cannot write there, or writes somewhere else.
            if let Some(e) = status(ctx).filter(|s| s.error_fix == "folder").and_then(|s| s.error.clone()) { ui.space(4.0); warn_line(ui, &e); }
            ui.space(14.0);
            ui.divider();
            self.cloud(ui, ctx, &folder, &mut changed);
            ui.divider();
            changed |= ui.setting_toggle(&t("saving.perApp"), "", &mut ctx.settings.output.per_app_folders).changed;
            ui.divider();
            let words = |g: u32| if g == 0 { t("saving.noLimit") } else if g.is_multiple_of(1000) { ltr(&format!("{} {}", g / 1000, t("unit.tb"))) } else { ltr(&format!("{g} {}", t("unit.gb"))) };
            let items: Vec<(u32, String)> = with_own(&[0, 25, 50, 100, 200, 500, 1000, 2000], ctx.settings.output.max_folder_gb).into_iter().map(|g| (g, words(g))).collect();
            changed |= choose(ui, &t("saving.limit"), &t("saving.limitTip"), &mut ctx.settings.output.max_folder_gb, &items, 176.0);
            for (n, (title, parts)) in [("general.captions", &[Part::Whisper, Part::Engine][..]), ("general.captionsArabic", &[Part::Arabic])].into_iter().enumerate() {
                // The Arabic one is a big file of its own: its line shows once it is here.
                if n == 1 && self.models[1] == 0 { continue; }
                ui.divider();
                let about = if self.models[n] == 0 { t("general.captionsNone") } else { t("general.captionsSize").replace(&format!("{{0}} {}", t("unit.mb")), &bytes(self.models[n])) };
                let gone = ui.setting(&t(title), &about, |ui| self.models[n] > 0 && ui.key(n, |ui| Button::new(&t("general.captionsRemove")).icon("trash").small().show(ui)).clicked);
                if gone && !ctx.demo() {
                    // Captions being made right now hold it: it stays, and the line says so.
                    for p in parts { if let Err(e) = p.remove() { warn!("captions model: {e}"); } }
                    self.count_models();
                }
            }
        });
        changed
    }
    fn cloud(&mut self, ui: &mut Ui, ctx: &mut Ctx, folder: &Path, changed: &mut bool) {
        let mut to = None;
        let here = self.clouds.iter().find(|c| folder.starts_with(&c.1)).cloned();
        ui.setting(&t("general.cloud"), &if self.clouds.is_empty() { t("general.cloudNone") } else { t("general.cloudTip") }, |ui| ui.row(lay().fit_w().gap(8.0), |ui| for (p, path, _) in &self.clouds {
            let on = here.as_ref().is_some_and(|h| h.1 == *path);
            let b = Button::new(p.name()).icon(if on { "check" } else { "cloud-arrow-up" }).small().kind(if on { Kind::Accent } else { Kind::Soft });
            if ui.key(path, |ui| b.show(ui)).clicked && !on { to = Some(path.join("Rune")); }
        }));
        if let Some(p) = to { ctx.settings.output.folder = p.to_string_lossy().into_owned(); *changed = true; }
        let Some((provider, _, runs)) = here else { return };
        if !runs { warn_line(ui, &tf("general.cloudOff", &[provider.name()])); }
        if provider.frees() { ui.divider(); *changed |= ui.setting_toggle(&t("general.freeLocal"), &t("general.freeLocalTip"), &mut ctx.settings.output.free_local_copies).changed; } else { ui.caption(&t("general.cloudStreams")); ui.space(8.0); }
    }

    fn alerts(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut changed = false;
        let g = &mut ctx.settings.general;
        group(ui, &t("general.cardAlerts"), |ui| {
            changed |= ui.setting_toggle(&t("general.sound"), "", &mut g.sound_on_save).changed;
            if g.sound_on_save {
                ui.row(lay().gap(8.0).pads(0.0, 0.0, 0.0, 10.0), |ui| {
                    if Button::new(&t("general.soundChoose")).icon("music-notes").small().busy(self.sound.busy() || self.made.busy()).show(ui).clicked { self.sound = pick(ui, Pick::File { name: t("general.soundFiles"), types: "*.wav;*.mp3;*.m4a;*.flac;*.aac;*.wma;*.mp4;*.mov;*.mkv" }, None); }
                    if self.own_sound {
                        if Button::new(&t("general.soundPlay")).icon("play").small().show(ui).clicked { play(&own_sound()); }
                        if Button::new(&t("general.soundDefault")).icon("arrow-counter-clockwise").small().show(ui).clicked { self.own_sound = std::fs::remove_file(own_sound()).is_err() && own_sound().is_file(); }
                    }
                });
            }
            ui.divider();
            changed |= ui.setting_toggle(&t("general.toast"), "", &mut g.toast_on_save).changed;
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

/// The user's own save sound; the recorder plays it when it is there.
fn own_sound() -> PathBuf { paths::roaming().join("save-sound.wav") }
fn play(p: &Path) {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
    let w = rune_win::wide(p);
    unsafe { let _ = PlaySoundW(windows::core::PCWSTR(w.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT); }
}
/// The first two seconds of any sound (or video) file, its end faded, as the save sound.
fn import_sound(from: &Path) -> io::Result<()> {
    const MOST: usize = 2 * 48_000 * 2;
    rune_media::startup().map_err(io::Error::other)?;
    let read = || -> windows::core::Result<Vec<f32>> {
        let mut r = rune_media::AudioReader::open(from, 0)?;
        let mut all = vec![];
        while all.len() < MOST && r.read(&mut all)? {}
        Ok(all)
    };
    let sound = read();
    rune_media::shutdown();
    let mut sound = sound.map_err(io::Error::other)?;
    sound.truncate(MOST);
    if sound.iter().all(|s| s.abs() < 0.001) { return Err(io::Error::other("silent")); }
    let to = own_sound();
    std::fs::create_dir_all(paths::roaming())?;
    let part = to.with_extension("part");
    std::fs::write(&part, wav(&mut sound))?;
    std::fs::rename(&part, &to)
}
/// 48 kHz stereo samples as a 16-bit WAV, the last 80 ms fading out.
fn wav(sound: &mut [f32]) -> Vec<u8> {
    let fade = (48_000 / 1000 * 80 * 2).min(sound.len());
    let from = sound.len() - fade;
    for (n, s) in sound[from..].iter_mut().enumerate() { *s *= 1.0 - n as f32 / fade as f32; }
    let size = sound.len() as u32 * 2;
    let mut b = Vec::with_capacity(44 + size as usize);
    b.extend(b"RIFF");
    b.extend((36 + size).to_le_bytes());
    b.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
    b.extend(48_000u32.to_le_bytes());
    b.extend((48_000u32 * 4).to_le_bytes());
    b.extend(b"\x04\0\x10\0data");
    b.extend(size.to_le_bytes());
    for s in sound.iter() { b.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()); }
    b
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
    #[test]
    fn a_sound_file_is_whole() {
        let w = wav(&mut vec![1.0; 48_000]);
        assert_eq!((w.len(), &w[36..40]), (44 + 96_000, &b"data"[..]));
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 32767);
        assert!(i16::from_le_bytes([w[w.len() - 2], w[w.len() - 1]]).abs() < 40);
    }
}
