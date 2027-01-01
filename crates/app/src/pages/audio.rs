//! The sound: every source on a row of its own with its level, volume and track, or the PC's sound and the microphone.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, page_body};
use rune_core::ipc::{LiveRow, Named, Request};
use rune_core::settings::*;
use rune_core::text::{ltr, t, tf};
use rune_uikit::*;
use std::collections::{HashMap, HashSet};

pub fn page() -> Box<dyn Page> { Box::new(AudioPage::default()) }

#[derive(Default)]
struct AudioPage { open: HashSet<String>, adding: bool, find: String, peaks: HashMap<String, (f32, f64)>, live_at: f64, live_due: bool }

/// The file's track of each row, 1 the full mix, 2 to 6 its own: the engine's own rule (`sound::plan`).
pub fn tracks(a: &Audio) -> Vec<u32> {
    let own = 2..=OWN_TRACKS as u32 + 1;
    let mut held: Vec<u32> = a.sources.iter().map(|r| r.track).filter(|t| own.contains(t)).collect();
    a.sources.iter().map(|r| match r.track { 0 => own.clone().find(|t| !held.contains(t)).inspect(|&t| held.push(t)).unwrap_or(1), t => t }).collect()
}
/// How many sound tracks a file gets.
pub fn track_count(a: &Audio) -> u32 {
    if a.layout == AudioLayout::Separate && single_apps() { return tracks(a).into_iter().max().unwrap_or(1).max(1); }
    1 + if a.separate_tracks { (a.system || a.source_audio_only) as u32 + a.mic as u32 } else { 0 }
}
/// Windows 10 2004 and later record one program's sound alone.
fn single_apps() -> bool { rune_win::build().is_none_or(|b| b >= 19041) }
use rune_core::mixers::{self, is_program as is_mixer};
fn icon(k: AudioSourceKind) -> &'static str {
    match k { AudioSourceKind::Game => "game-controller", AudioSourceKind::Discord => "chats-circle", AudioSourceKind::Microphone | AudioSourceKind::Input => "microphone", AudioSourceKind::App => "app-window", _ => "speaker-high" }
}
fn name(r: &AudioSource) -> String {
    if !r.name.trim().is_empty() { return r.name.clone(); }
    match r.kind {
        AudioSourceKind::Game => t("audio.game"), AudioSourceKind::Discord => "Discord".into(), AudioSourceKind::Microphone => t("audio.mic"), AudioSourceKind::OtherSounds => t("audio.otherSounds"),
        _ => ltr(if r.label.is_empty() { &r.target } else { &r.label }),
    }
}
fn is_device(k: AudioSourceKind) -> bool { matches!(k, AudioSourceKind::Microphone | AudioSourceKind::Input | AudioSourceKind::Output) }
fn has(list: &[String], name: &str) -> bool { list.iter().any(|x| x.eq_ignore_ascii_case(name)) }
/// The devices to pick, the chosen one among them though it is unplugged.
fn devices(all: &[Named], own: &str, default: bool) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = if default { vec![("default".into(), t("audio.default"))] } else { vec![] };
    v.extend(all.iter().filter(|d| d.id != "default").map(|d| (d.id.clone(), ltr(&d.name))));
    if !v.iter().any(|d| d.0 == own) { v.push((own.into(), t("audio.deviceGone"))); }
    v
}

impl Page for AudioPage {
    fn opened(&mut self, ctx: &mut Ctx) { *self = Default::default(); send(ctx, Request::Caps); }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        ctx.engine.want_levels();
        let caps = caps(ctx).cloned().unwrap_or_default();
        page_body(ui, PageId::Audio, |ui| {
            waits(ui, ctx);
            let mut changed = mixer(ui, ctx, &caps);
            changed |= layout(ui, ctx);
            if ctx.settings.audio.layout == AudioLayout::Separate && single_apps() { changed |= self.rows(ui, ctx, &caps); } else { changed |= self.together(ui, ctx, &caps); }
            changed |= options(ui, ctx);
            if changed { ctx.saved(); }
        });
        // Heard while it moves, some twenty times a second, the last one always.
        if self.live_due {
            let left = self.live_at + 0.05 - ui.time();
            if left > 0.0 { ui.repaint_after((left * 1000.0) as u32 + 2); } else {
                (self.live_at, self.live_due) = (ui.time(), false);
                let a = &ctx.settings.audio;
                let rows = if a.layout == AudioLayout::Separate { a.sources.iter().map(|r| LiveRow { id: r.id.clone(), volume: r.volume, muted: r.muted }).collect() } else { vec![LiveRow { id: "system".into(), volume: a.system_volume, muted: false }, LiveRow { id: "mic".into(), volume: a.mic_volume, muted: false }] };
                ctx.live(rows);
            }
        }
    }
}

fn layout(ui: &mut Ui, ctx: &mut Ctx) -> bool {
    let a = &mut ctx.settings.audio;
    let (can, mut changed) = (single_apps(), false);
    ui.row(lay().gap(12.0).align(Align::Stretch), |ui| for (l, i, key) in [(AudioLayout::Separate, "rows", "audio.layoutSeparate"), (AudioLayout::Together, "speaker-high", "audio.layoutTogether")] {
        let on = if can { a.layout == l } else { l == AudioLayout::Together };
        let r = ui.key(key, |ui| ui.enabled(can || l == AudioLayout::Together, |ui| ui.choice_card(on, lay().grow().justify(Justify::Center).pads(16.0, 14.0, 16.0, 14.0), |ui| { ui.row(lay().gap(14.0).min_h(28.0), |ui| {
            let c = if on { ui.theme.accent_text } else { ui.theme.text2 };
            ui.icon(i, 24.0, c);
            ui.text_in(Text::new(t(key)).size(14.0).semi().wrap(), lay().grow());
        }); })));
        ui.name(r.id, &t(key), Role::Choice);
        ui.mark(r.id, "#apart");
        if r.clicked && !on { a.layout = l; changed = true; }
    });
    if !can { warn_line(ui, &t("audio.separateNeedsWindows")); }
    changed
}

/// A sound mixer Rune can set itself up for, with one press; said until it is done or sent away.
fn mixer(ui: &mut Ui, ctx: &mut Ctx, caps: &rune_core::ipc::Caps) -> bool {
    let Some(brand) = mixers::found(&caps.speakers, &caps.mics).filter(|b| !has(&ctx.settings.audio.mixers_set_up, b)) else { return false };
    let mut set = ctx.settings.audio.clone();
    if !mixers::set_up(&mut set, &caps.speakers, &caps.mics, &caps.default_speaker, &caps.default_mic, single_apps()) { return false; }
    let mut changed = false;
    let (bg, ink) = (ui.theme.accent_soft, ui.theme.accent_text);
    ui.row(lay().min_h(56.0).pads(18.0, 10.0, 10.0, 10.0).gap(12.0).radius(20.0).bg(bg), |ui| {
        ui.icon("sparkle", 22.0, ink);
        ui.text_in(Text::new(tf("audio.mixerFound", &[&ltr(brand)])).wrap(), lay().grow());
        if Button::new(&t("audio.mixerSetUp")).primary().small().show(ui).clicked { ctx.settings.audio = set; changed = true; ui.toast(Toast::good(tf("audio.mixerDone", &[&ltr(brand)]))); }
        if ui.icon_toggle("x", &t("share.close"), 32.0, false).clicked { changed = true; }
    });
    if changed { ctx.settings.audio.mixers_set_up.push(brand.into()); }
    changed
}

impl AudioPage {
    /// A row's level as a bar, and its loudest of the last moments.
    fn meter(&mut self, ui: &mut Ui, ctx: &Ctx, id: &str) {
        // Heard levels are what loudness is: decibels, the quietest 60 of them left out.
        let raw = if ctx.demo() { [0.42, 0.16, 0.07, 0.3][id.len() % 4] } else { ctx.engine.levels().iter().find(|l| l.0 == id).map_or(0.0, |l| l.1) };
        let k = if raw <= 0.001 { 0.0 } else { (1.0 + 20.0 * raw.log10() / 60.0).clamp(0.0, 1.0) };
        let now = ui.time();
        let p = self.peaks.entry(id.into()).or_default();
        if k >= p.0 || now - p.1 > 1.2 { *p = (k, now); }
        let top = p.0;
        let shown = ui.anim(Id::new(("level", id)), k, 90.0);
        let r = ui.meter(shown, top);
        ui.name(r.id, &t("audio.level"), Role::Image);
    }
    /// The volume's slider with its percent; true once it rests.
    fn volume(&mut self, ui: &mut Ui, v: &mut f64) -> bool {
        let mut pct = (*v * 100.0).round() as u32;
        let r = Slider::new(&mut pct, 0..=200).step(1.0).default(100).show_as(&|v| format!("{v:.0}%")).show(ui);
        ui.name(r.id, &t("audio.volume"), Role::Slider);
        if r.changed { *v = pct as f64 / 100.0; self.live_due = true; }
        ui.ltr(|ui| ui.row(lay().w(46.0).justify(Justify::End), |ui| { ui.text(Text::new(format!("{pct}%")).size(12.0).medium().ltr()); }));
        r.settled()
    }

    fn rows(&mut self, ui: &mut Ui, ctx: &mut Ctx, caps: &rune_core::ipc::Caps) -> bool {
        let mut changed = false;
        let mut gone = None;
        let quiet = status(ctx).map(|s| s.quiet_rows.clone()).unwrap_or_default();
        let file = tracks(&ctx.settings.audio);
        let many = ctx.settings.audio.sources.len() > 1;
        // The rows are taken out while they are shown, so the rest of the settings can be read and changed beside them.
        let mut rows = std::mem::take(&mut ctx.settings.audio.sources);
        group(ui, &t("audio.cardSources"), |ui| {
            for n in 0..rows.len() {
                let same = twin(&rows, n, &ctx.settings.audio.mic_device);
                let r = &mut rows[n];
                let key = r.id.clone();
                ui.key(&key, |ui| {
                    if n > 0 { ui.divider(); }
                    ui.space(10.0);
                    ui.row(lay().gap(12.0).min_h(36.0), |ui| {
                        if n == 0 { ui.mark_here("#source"); }
                        app_mark(ui, match r.kind { AudioSourceKind::App => &r.target, AudioSourceKind::Discord => "Discord", _ => "" }, icon(r.kind), 22.0);
                        ui.row(lay().grow().gap(10.0), |ui| {
                            ui.text(Text::new(name(r)).size(14.0).semi());
                            let state = if !quiet.contains(&r.id) { "" } else { match r.kind { AudioSourceKind::Game => "audio.waitingGame", AudioSourceKind::OtherSounds => "audio.nothingPlaying", k if is_device(k) => "", _ => "audio.notRunning" } };
                            if !state.is_empty() { ui.text(Text::new(t(state)).size(12.0).muted()); }
                        });
                        let on = self.open.contains(&key);
                        if ui.icon_toggle(if on { "caret-up" } else { "caret-down" }, &t("audio.more"), 34.0, on).clicked && !self.open.remove(&key) { self.open.insert(key.clone()); }
                        if ui.icon_toggle(if r.muted { "speaker-slash" } else { "speaker-high" }, &t("audio.mute"), 34.0, r.muted).clicked { r.muted = !r.muted; self.live_due = true; changed = true; }
                        if many { if ui.icon_toggle("x", &t("audio.remove"), 34.0, false).clicked { gone = Some(n); } } else { ui.space(34.0); }
                    });
                    ui.row(lay().gap(16.0).h(34.0).pads(34.0, 0.0, 0.0, 0.0).fade(if r.muted { 0.45 } else { 1.0 }), |ui| {
                        if n == 0 { ui.mark_here("#source"); }
                        ui.col(lay().grow(), |ui| self.meter(ui, ctx, &key));
                        ui.row(lay().grow().gap(10.0), |ui| changed |= self.volume(ui, &mut r.volume));
                    });
                    ui.col(lay().pads(34.0, 0.0, 0.0, 0.0), |ui| {
                        if let Some(s) = same { warn_line(ui, &tf("audio.rowSameDevice", &[&s])); }
                        if r.kind == AudioSourceKind::Microphone { mic_notes(ui, caps, &ctx.settings.audio.mic_device, many && !r.muted); }
                        if r.kind == AudioSourceKind::Input && many && !r.muted && caps.mics.iter().any(|m| m.id == r.target && mixers::whole_mix(&m.name).is_some()) { warn_line(ui, &tf("audio.rowWholeMix", &[&name(r)])); }
                        if r.kind == AudioSourceKind::App && is_mixer(&r.target) && !r.muted { warn_line(ui, &tf("audio.rowMixerApp", &[&name(r)])); }
                        if self.open.contains(&key) { changed |= more(ui, r, file[n], &mut ctx.settings.audio.mic_device, caps); }
                        if r.kind == AudioSourceKind::OtherSounds { changed |= others(ui, &mut ctx.settings.audio.other_left_out, &mut ctx.settings.audio.other_kept_in, caps); }
                    });
                    ui.space(10.0);
                });
            }
            ui.divider();
            ui.space(12.0);
            let b = ui.row(lay(), |ui| Button::new(&t("audio.add")).icon("plus").show(ui));
            ui.mark(b.id, "#add");
            if b.clicked { self.adding = !self.adding; if self.adding { send(ctx, Request::Caps); } }
            if let Some(new) = add(ui, &b, &mut self.adding, &mut self.find, &rows, caps, &ctx.settings.audio.mic_device) { rows.push(new); rows.sort_by_key(|r| Audio::place(r.kind)); changed = true; }
        });
        if let Some(n) = gone { rows.remove(n); changed = true; }
        ctx.settings.audio.sources = rows;
        changed
    }

    fn together(&mut self, ui: &mut Ui, ctx: &mut Ctx, caps: &rune_core::ipc::Caps) -> bool {
        let mut changed = false;
        for mic in [false, true] {
            let a = &mut ctx.settings.audio;
            let (icon, title, id, all) = if mic { ("microphone", "audio.mic", "mic", &caps.mics) } else { ("speaker-high", "audio.system", "system", &caps.speakers) };
            let (mut on, mut device, mut volume) = if mic { (a.mic, a.mic_device.clone(), a.mic_volume) } else { (a.system, a.system_device.clone(), a.system_volume) };
            ui.key(title, |ui| changed |= group_toggle(ui, icon, &t(title), &mut on, |ui| {
                ui.space(16.0);
                self.meter(ui, ctx, id);
                ui.space(6.0);
                let wide = if ui.size().x < 900.0 { 230.0 } else { 300.0 };
                ui.setting(&t("audio.volume"), "", |ui| ui.row(lay().w(wide).gap(10.0), |ui| changed |= self.volume(ui, &mut volume)));
                ui.divider();
                let items = devices(all, &device, true);
                changed |= choose(ui, &t("audio.device"), "", &mut device, &items, wide);
                if mic { mic_notes(ui, caps, &device, ctx.settings.audio.system); } else if !(ctx.settings.audio.source_audio_only && single_apps()) { note(ui, mixers::speaker_note(&caps.speakers, &device, &caps.default_speaker)); }
                if mic { ui.divider(); changed |= ui.setting_toggle(&t("audio.noise"), &t("audio.noiseTip"), &mut ctx.settings.audio.noise_suppression).changed; }
            }).changed);
            let a = &mut ctx.settings.audio;
            if mic { (a.mic, a.mic_device, a.mic_volume) = (on, device, volume); } else { (a.system, a.system_device, a.system_volume) = (on, device, volume); }
        }
        changed
    }
}

fn note(ui: &mut Ui, n: Option<mixers::Note>) {
    if let Some((key, words)) = n { let words: Vec<String> = words.iter().map(|w| ltr(w)).collect(); warn_line(ui, &tf(key, &words.iter().map(String::as_str).collect::<Vec<_>>())); }
}
/// A microphone that is a mixer's whole mix `beside` other sound, or a Bluetooth headset's.
fn mic_notes(ui: &mut Ui, caps: &rune_core::ipc::Caps, device: &str, beside: bool) {
    let n = if beside { mixers::mic_note(&caps.mics, device, &caps.default_mic) } else { None };
    if n.is_some() { return note(ui, n); }
    let id = if matches!(device, "" | "default") { &caps.default_mic } else { device };
    if caps.hands_free.iter().any(|h| h == id) && let Some(m) = caps.mics.iter().find(|m| m.id == id) { warn_line(ui, &tf("audio.micBluetooth", &[&ltr(&m.name)])); }
}
/// The other row that records the same input device, when both are heard.
fn twin(rows: &[AudioSource], n: usize, mic: &str) -> Option<String> {
    let device = |r: &AudioSource| match r.kind { AudioSourceKind::Microphone => mic.to_string(), AudioSourceKind::Input => r.target.clone(), _ => String::new() };
    let own = device(&rows[n]);
    if own.is_empty() || own == "default" || rows[n].muted { return None; }
    rows.iter().enumerate().find(|(i, r)| *i != n && !r.muted && device(r) == own).map(|(_, r)| name(r))
}

/// What a row has besides its volume.
fn more(ui: &mut Ui, r: &mut AudioSource, file: u32, mic: &mut String, caps: &rune_core::ipc::Caps) -> bool {
    let mut changed = false;
    let bg = ui.theme.box_fill;
    ui.space(6.0);
    ui.col(lay().pad_xy(16.0, 8.0).radius(16.0).bg(bg), |ui| {
        let hint = { let own = std::mem::take(&mut r.name); let n = name(r); r.name = own; n };
        changed |= ui.setting(&t("audio.rowName"), &t("audio.rowNameHint"), |ui| TextField::new(&mut r.name).hint(&hint).width(230.0).max(40).name(&hint).show(ui).changed);
        if is_device(r.kind) {
            let device = if r.kind == AudioSourceKind::Microphone { mic } else { &mut r.target };
            let all = devices(if r.kind == AudioSourceKind::Output { &caps.speakers } else { &caps.mics }, device, r.kind == AudioSourceKind::Microphone);
            if choose(ui, &t("audio.device"), "", device, &all, 230.0) {
                changed = true;
                if r.kind != AudioSourceKind::Microphone && let Some(d) = caps.mics.iter().chain(&caps.speakers).find(|d| d.id == r.target) { r.label = d.name.clone(); }
            }
        }
        let mut items = vec![(0, t("audio.trackAuto")), (1, t("audio.trackMix"))];
        items.extend((2..=OWN_TRACKS as u32 + 1).map(|n| (n, tf("audio.trackN", &[&n.to_string()]))));
        let now = format!("{} {}", t("audio.trackNow"), if file > 1 { tf("audio.trackN", &[&file.to_string()]) } else { t("audio.trackMix") });
        changed |= choose(ui, &t("audio.track"), &now, &mut r.track, &items, 230.0);
        if matches!(r.kind, AudioSourceKind::Microphone | AudioSourceKind::Input) {
            changed |= ui.setting_toggle(&t("audio.noise"), "", &mut r.noise_suppression).changed;
            changed |= ui.setting_toggle(&t("audio.noiseGate"), &t("audio.gateTip"), &mut r.noise_gate).changed;
        }
        changed |= ui.setting(&t("audio.delay"), &t("audio.delayHint"), |ui| NumberField::new(&mut r.offset_ms, -950..=2000).step(10.0).default(0).width(104.0).show(ui).changed);
    });
    ui.space(4.0);
    changed
}

/// The apps "other sounds" hears now, and those left out of it.
fn others(ui: &mut Ui, left_out: &mut Vec<String>, kept_in: &mut Vec<String>, caps: &rune_core::ipc::Caps) -> bool {
    let mut changed = false;
    let mut apps: Vec<(String, String)> = caps.audio_apps.iter().map(|a| (a.id.clone(), a.name.clone())).collect();
    for x in left_out.iter() { if !apps.iter().any(|a| a.0.eq_ignore_ascii_case(x)) { apps.push((x.clone(), x.clone())); } }
    if apps.is_empty() { return false; }
    ui.space(6.0);
    ui.text(Text::new(t("audio.otherApps")).size(12.0).medium().muted());
    ui.space(6.0);
    let bg = ui.theme.box_fill;
    ui.wrap(lay().gap(8.0), |ui| for (exe, shown) in &apps {
        let mut on = !has(left_out, exe) && (!is_mixer(exe) || has(kept_in, exe));
        let r = ui.key(exe, |ui| ui.sensed_row(lay().fit_w().h(34.0).pads(10.0, 0.0, 12.0, 0.0).gap(8.0).radius(17.0).bg(bg), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let (h, over) = (ui.fade(r.id.with("h"), r.hovered), ui.theme.hover_fill);
            ui.under(|p| { let q = p.rect(); p.fill(q, 17.0, over.fade(h)); });
            ui.row(lay().fit().gap(8.0).fade(if on { 1.0 } else { 0.5 }), |ui| { app_mark(ui, exe, "app-window", 16.0); ui.text(Text::new(ltr(shown)).size(12.5)); });
            let c = if on { ui.theme.success } else { ui.theme.text2 };
            ui.icon(if on { "check" } else { "speaker-slash" }, 14.0, c);
        }));
        ui.name(r.id, shown, Role::Toggle);
        let r = r.tip(ui, t(if is_mixer(exe) && !on { "audio.otherMixerNote" } else if on { "audio.otherHeard" } else { "audio.otherLeftOut" }));
        if r.clicked {
            on = !on;
            left_out.retain(|x| !x.eq_ignore_ascii_case(exe));
            kept_in.retain(|x| !x.eq_ignore_ascii_case(exe));
            if !on { left_out.push(exe.clone()); } else if is_mixer(exe) { kept_in.push(exe.clone()); }
            changed = true;
        }
    });
    changed
}

/// "Add source": the built-in rows that were taken off, the apps with sound now, and the devices.
fn add(ui: &mut Ui, by: &Response, open: &mut bool, find: &mut String, rows: &[AudioSource], caps: &rune_core::ipc::Caps, mic: &str) -> Option<AudioSource> {
    if !*open { return list_under(ui, by, open, 340.0, find, &[], "", |_| false).and(None); }
    let built: Vec<AudioSource> = Audio::built_in().into_iter().filter(|b| !rows.iter().any(|r| r.kind == b.kind)).collect();
    let taken = |x: &str| rows.iter().any(|r| r.target.eq_ignore_ascii_case(x) || (r.kind == AudioSourceKind::Microphone && mic == x));
    // Every open one, by the name people know; those that only sound (in the tray) too.
    let mut apps: Vec<&Named> = caps.open_apps.iter().collect();
    apps.extend(caps.audio_apps.iter().filter(|a| !caps.open_apps.iter().any(|o| o.id.eq_ignore_ascii_case(&a.id))));
    apps.retain(|a| !taken(&a.id) && !a.id.to_lowercase().starts_with("discord"));
    apps.sort_by_key(|a| a.name.to_lowercase());
    let ins: Vec<&Named> = caps.mics.iter().filter(|d| d.id != "default" && !taken(&d.id)).collect();
    let outs: Vec<&Named> = caps.speakers.iter().filter(|d| d.id != "default" && !taken(&d.id)).collect();
    let groups = [
        (String::new(), built.iter().map(|b| Line::new(icon(b.kind), name(b))).collect::<Vec<_>>()),
        (t("audio.addApps"), apps.iter().map(|a| Line::app(a.id.clone(), ltr(&a.name))).collect()),
        (t("audio.addDevices"), ins.iter().map(|d| Line::new("microphone", ltr(&d.name))).collect()),
        (t("audio.addOutputs"), outs.iter().map(|d| Line::new("speaker-high", ltr(&d.name))).collect()),
    ];
    let (g, n) = list_under(ui, by, open, 340.0, find, &groups, &t("audio.addNone"), |_| false)?;
    // A device can stand in several rows over time: its row's name must be one of its own.
    let unique = |head: &str| format!("{head}:{:08x}", rune_win::now() as u32);
    Some(match g {
        0 => built[n].clone(),
        1 => AudioSource { id: format!("app:{}", apps[n].id.to_lowercase()), kind: AudioSourceKind::App, target: apps[n].id.clone(), label: apps[n].name.clone(), ..Default::default() },
        2 => AudioSource { id: unique("input"), kind: AudioSourceKind::Input, target: ins[n].id.clone(), label: ins[n].name.clone(), ..Default::default() },
        _ => AudioSource { id: unique("output"), kind: AudioSourceKind::Output, target: outs[n].id.clone(), label: outs[n].name.clone(), ..Default::default() },
    })
}

fn options(ui: &mut Ui, ctx: &mut Ctx) -> bool {
    let mut changed = false;
    let screen = ctx.settings.capture.mode == CaptureMode::Screen;
    let a = &mut ctx.settings.audio;
    group(ui, &t("audio.cardOptions"), |ui| {
        if a.layout == AudioLayout::Together || !single_apps() {
            changed |= ui.setting_toggle(&t("audio.separate"), &t("audio.separateTip"), &mut a.separate_tracks).changed;
            ui.divider();
            // Only a recording of the screen can take a game's sound alone from "all of it".
            if single_apps() && screen { changed |= ui.setting_toggle(&t("audio.sourceOnly"), "", &mut a.source_audio_only).changed; ui.divider(); }
        }
        let items: Vec<(u32, String)> = with_own(&[96, 128, 160, 192], a.bitrate_kbps).into_iter().map(|b| (b, ltr(&format!("{b} {}", t("unit.kbps"))))).collect();
        changed |= choose(ui, &t("audio.bitrate"), &t("audio.bitrateTip"), &mut a.bitrate_kbps, &items, 150.0);
    });
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tracks_as_the_engine_gives_them() {
        let mut a = Audio { sources: Audio::built_in(), ..Default::default() };
        assert_eq!((tracks(&a), track_count(&a)), (vec![2, 3, 4, 5], 5));
        a.sources[1].track = 2;
        a.sources[3].track = 1;
        assert_eq!(tracks(&a), [3, 2, 4, 1]);
        a.layout = AudioLayout::Together;
        assert_eq!(track_count(&a), 3);
        a.separate_tracks = false;
        assert_eq!(track_count(&a), 1);
    }
    #[test]
    fn a_device_recorded_twice_is_said() {
        let mut rows = Audio::built_in();
        rows.push(AudioSource { id: "input:1".into(), kind: AudioSourceKind::Input, target: "{m}".into(), label: "Desk".into(), ..Default::default() });
        assert!(twin(&rows, 0, "{m}").is_some_and(|n| n.contains("Desk")));
        assert_eq!(twin(&rows, 0, "default"), None);
        rows[4].muted = true;
        assert_eq!(twin(&rows, 0, "{m}"), None);
        assert!(is_mixer("SteelSeries.Sonar") && !is_mixer("Spotify"));
    }
}
