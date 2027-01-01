//! Where clips go, how much room they may take, and what is heard and seen when one is saved.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, Task, page_body};
use rune_captions::Part;
use rune_core::text::{ltr, t, tf};
use rune_core::{paths, warn};
use rune_share::cloud::{self, Provider};
use rune_uikit::*;
use std::io;
use std::path::{Path, PathBuf};

pub fn page() -> Box<dyn Page> { Box::new(StoragePage::default()) }

#[derive(Default)]
struct StoragePage {
    folder: Task<Option<PathBuf>>, sound: Task<Option<PathBuf>>, made: Task<bool>, own_sound: bool,
    clouds: Vec<(Provider, PathBuf, bool)>, look: Task<Vec<(Provider, PathBuf, bool)>>, models: [u64; 2],
}
impl Page for StoragePage {
    fn opened(&mut self, ctx: &mut Ctx) {
        *self = Default::default();
        if ctx.demo() { self.clouds = vec![(Provider::OneDrive, r"C:\Users\Demo\OneDrive".into(), true)]; self.models = [596 << 20, 0]; return; }
        self.own_sound = own_sound().is_file();
        self.look = Task::run(&ctx.waker, || cloud::folders().iter().map(|f| (f.provider, f.path.clone(), f.provider.running())).collect());
        self.count_models();
    }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        self.arrived(ui, ctx);
        page_body(ui, PageId::Storage, |ui| {
            let changed = self.storage(ui, ctx) | self.alerts(ui, ctx);
            if changed { ctx.saved(); }
        });
    }
}
impl StoragePage {
    fn count_models(&mut self) { self.models = [Part::Engine.on_disk() + Part::Whisper.on_disk(), Part::Arabic.on_disk()]; }
    /// What threads of this page's have made meanwhile.
    fn arrived(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if let Some(c) = self.look.take() { self.clouds = c; }
        if let Some(Some(f)) = self.folder.take() { ctx.settings.output.folder = f.to_string_lossy().into_owned(); ctx.saved(); }
        if let Some(Some(f)) = self.sound.take() { self.made = Task::run(&ctx.waker, move || import_sound(&f).inspect_err(|e| warn!("save sound: {e}")).is_ok()); }
        if let Some(ok) = self.made.take() { if ok { self.own_sound = true; play(&own_sound()); } else { ui.toast(Toast::bad(t("general.soundBad"))); } }
    }
    fn storage(&mut self, ui: &mut Ui, ctx: &mut Ctx) -> bool {
        let mut changed = false;
        group(ui, "", |ui| {
            ui.space(12.0);
            ui.text(Text::new(t("saving.folder")).size(14.0).medium());
            ui.space(8.0);
            let folder = PathBuf::from(&ctx.settings.output.folder);
            ui.row(lay().gap(8.0), |ui| {
                ui.mark_here("#folder");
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
    fn a_sound_file_is_whole() {
        let w = wav(&mut vec![1.0; 48_000]);
        assert_eq!((w.len(), &w[36..40]), (44 + 96_000, &b"data"[..]));
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 32767);
        assert!(i16::from_le_bytes([w[w.len() - 2], w[w.len() - 1]]).abs() < 40);
    }
}
