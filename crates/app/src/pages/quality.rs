//! What a recording is, to the number: its size, rate, format and bits; and how much of it the replay keeps, and where.
//! It opens with that as a sentence whose values are pressed to change them. The page works out the same as the engine does
//! (`pipeline::{size_of, rate, encoders}`), which changes nothing by itself.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, Task, page_body};
use rune_core::ipc::Monitor;
use rune_core::quality::{self, output_size, plan};
use rune_core::settings::*;
use rune_core::text::{count, duration, ltr, t, tf};
use rune_uikit::*;
use rune_win::wide;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::core::PCWSTR;

pub fn page() -> Box<dyn Page> { Box::new(QualityPage::default()) }

#[derive(Default)]
struct QualityPage { /** The sentence's value whose choices are open. */ menu: Option<usize>, drives: Vec<Drive>, looking: Task<Vec<Drive>>, memory: (u64, u64), av1: Option<bool>, av1_look: Task<bool> }

/// What these settings record on that screen.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome { pub size: (u32, u32), pub fps: u32, pub codec: VideoCodec, pub hdr: bool, /** The most, or (`average`) what the file comes to. */ pub kbps: u32, pub average: bool, pub sound_kbps: u32 }
pub fn outcome(s: &Settings, screen: (u32, u32), screen_hdr: bool, preset: QualityPreset) -> Outcome {
    let v = &s.video.recorded();
    let (w, h) = output_size(v.resolution, screen.0.max(2), screen.1.max(2));
    let size = if s.camera.enabled && s.camera.layout == CameraLayout::Vertical { let w = h.min(w).min(1440) & !1; (w, (w as f64 * 16.0 / 9.0).round() as u32 & !1) } else { (w, h) };
    let average = preset == QualityPreset::Custom;
    let kbps = if average { v.custom_mbps * 1000 } else { plan(v.codec, preset, size.0, size.1, v.fps, v.custom_cq, v.custom_mbps).max_kbps };
    Outcome { size, fps: v.fps, codec: v.codec, hdr: v.hdr && screen_hdr && v.codec != VideoCodec::H264, kbps, average, sound_kbps: super::audio::track_count(&s.audio) * s.audio.bitrate_kbps }
}
impl Outcome {
    /// "40 Mbps", "24.7 Mbps".
    fn rate(kbps: u32) -> String { let m = kbps as f64 / 1000.0; ltr(&if (m - m.round()).abs() < 0.05 { format!("{m:.0} {}", t("unit.mbps")) } else { format!("{m:.1} {}", t("unit.mbps")) }) }
    fn rate_words(&self) -> String { if self.average { Self::rate(self.kbps) } else { tf("quality.upTo", &[&Self::rate(self.kbps)]) } }
    fn minute(&self) -> String { bytes((self.kbps + self.sound_kbps) as u64 * 1000 / 8 * 60) }
    fn minute_words(&self) -> String { tf(if self.average { "quality.minute" } else { "quality.minuteMost" }, &[&self.minute()]) }
}
fn codec_name(c: VideoCodec) -> &'static str { rune_core::packet::Codec::from(c).label() }
/// None: the engine has not said yet what the card can do.
fn can(encoders: Option<&[String]>, c: VideoCodec) -> bool { encoders.is_none_or(|e| e.iter().any(|x| x == c.id())) }

/// What the chosen settings cannot have here, each said plainly. (words, it stops the recording)
fn troubles(s: &Settings, m: Option<&Monitor>, encoders: Option<&[String]>, o: &Outcome) -> Vec<(String, bool)> {
    let (v, mut all) = (&s.video.recorded(), vec![]);
    if v.on_cpu { return all; }
    if encoders.is_some_and(|e| e.is_empty()) { all.push((t("quality.noEncoder"), true)); }
    else if !can(encoders, v.codec) { all.push((tf("quality.cannotCodec", &[codec_name(v.codec)]), true)); }
    if v.codec == VideoCodec::H264 && (o.size.0 > 4096 || o.size.1 > 4096) { all.push((tf("quality.tooWide", &[&size_words(o.size.0, o.size.1)]), true)); }
    let Some(m) = m else { return all };
    let wanted = match v.resolution { OutputResolution::Native => 0, OutputResolution::P2160 => 2160, OutputResolution::P1440 => 1440, OutputResolution::P1080 => 1080, OutputResolution::P720 => 720 };
    if wanted > m.height { all.push((tf("quality.screenSmaller", &[&size_words(m.width, m.height), &ltr(&format!("{wanted}p"))]), false)); }
    if v.fps > m.hz && m.hz > 0 { all.push((tf("quality.fpsAboveScreen", &[&m.hz.to_string()]), false)); }
    if v.hdr && v.codec == VideoCodec::H264 { all.push((t("quality.hdrCodec"), false)); } else if v.hdr && !m.hdr { all.push((t("quality.hdrScreen"), false)); }
    all
}

impl Page for QualityPage {
    fn opened(&mut self, ctx: &mut Ctx) {
        self.menu = None;
        ctx.engine.look_every(1000, true);
        send(ctx, rune_core::ipc::Request::Caps);
        self.memory = if ctx.demo() { (32 << 30, 20 << 30) } else { memory() };
        if ctx.demo() { self.drives = vec![Drive { name: "C:".into(), free: 214 << 30, hdd: Some(false) }, Drive { name: "D:".into(), free: 1240 << 30, hdd: Some(true) }]; } else { self.looking = Task::run(&ctx.waker, drives); }
    }
    fn closed(&mut self, ctx: &mut Ctx) { ctx.engine.look_every(4000, false); }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if let Some(d) = self.looking.take() { self.drives = d; }
        if let Some(p) = self.av1_look.take() { self.av1 = Some(p); }
        page_body(ui, PageId::Quality, |ui| {
            let m = screen(ctx);
            let (size, hdr) = m.as_ref().map_or(((2560, 1440), false), |m| ((m.width, m.height), m.hdr));
            let encoders = caps(ctx).map(|c| c.encoders.clone());
            let encoders = encoders.as_deref();
            off(ui, ctx);
            self.sentence(ui, ctx, m.as_ref(), size, hdr, encoders);
            let stops = notes(ui, ctx, m.as_ref(), size, hdr, encoders);
            on_cpu(ui, ctx, encoders);
            self.av1_note(ui, ctx);
            result(ui, ctx, size, hdr, stops);
            bitrate(ui, ctx);
            self.replay(ui, ctx, size, hdr);
            picture(ui, ctx);
        });
    }
}

/// Nothing is kept while instant replay is off: that is said first, with the way to turn it on.
fn off(ui: &mut Ui, ctx: &mut Ctx) {
    if ctx.settings.replay.enabled { return; }
    let (bg, ink) = (ui.theme.accent_soft, ui.theme.accent_text);
    ui.row(lay().min_h(64.0).pads(20.0, 12.0, 14.0, 12.0).gap(14.0).radius(20.0).bg(bg), |ui| {
        ui.icon("clock-counter-clockwise", 22.0, ink);
        ui.text_in(Text::new(t("status.off")).size(15.0).semi().wrap(), lay().grow());
        if Button::new(&t("quality.turnOn")).primary().show(ui).clicked { ctx.settings.replay.enabled = true; ctx.saved(); }
    });
}

/// What is in the way of these settings, and the recorder's own word on them: it could not start so, or goes on as it was until the
/// recording ends. Whether it stops the recording.
fn notes(ui: &mut Ui, ctx: &Ctx, m: Option<&Monitor>, size: (u32, u32), hdr: bool, encoders: Option<&[String]>) -> bool {
    let all = troubles(&ctx.settings, m, encoders, &outcome(&ctx.settings, size, hdr, ctx.settings.video.quality));
    let stops = all.iter().any(|t| t.1);
    for (words, stops) in &all { ui.key(words, |ui| ui.notice(if *stops { ToastKind::Bad } else { ToastKind::Warning }, words)); }
    waits(ui, ctx);
    if let Some(e) = status(ctx).filter(|s| s.encoder.is_empty() && !stops).and_then(|s| s.error.as_ref()) { ui.notice(ToastKind::Bad, e); }
    stops
}

/// What it comes to: how big a clip gets, what the recorder takes of the card now, and the exact numbers.
fn result(ui: &mut Ui, ctx: &Ctx, size: (u32, u32), hdr: bool, stops: bool) {
    if stops { return; }
    let (v, o) = (&ctx.settings.video, outcome(&ctx.settings, size, hdr, ctx.settings.video.quality));
    let bar = |ui: &mut Ui, name: String, value: String, k: f32| ui.key(&name, |ui| ui.col(lay().gap(9.0), |ui| {
        ui.row(lay().gap(12.0), |ui| { ui.text_in(Text::new(name.as_str()).muted().wrap(), lay().grow()); ui.text(Text::new(value).semi()); });
        ui.progress(k);
    }));
    ui.col(lay().gap(16.0), |ui| {
        ui.auto_grid(300.0, lay().gaps(44.0, 16.0), |ui| {
            let seconds = ctx.settings.replay.seconds;
            // Beside the heaviest there is to choose on this screen.
            let most = plan(VideoCodec::H264, QualityPreset::Ultra, size.0, size.1, 120, 0, 0).max_kbps;
            let takes = bytes((o.kbps + o.sound_kbps) as u64 * 125 * seconds as u64);
            bar(ui, tf("quality.clipSize", &[&ltr(&duration(seconds as u64))]), if o.average { takes } else { tf("quality.upTo", &[&takes]) }, o.kbps as f32 / most as f32);
            let runs = status(ctx).is_some_and(|s| s.replay || s.recording) && !v.on_cpu;
            if let Some(e) = ctx.engine.load().and_then(|l| l.encoder).filter(|_| runs) { bar(ui, t("quality.cardTakes"), percent(e as f64), e / 100.0); }
        });
        let exact = [ltr(&format!("{}{}", size_words(o.size.0, o.size.1), if o.hdr { " · HDR" } else { "" })), o.rate_words(), o.minute_words()].join(" · ");
        ui.col(lay().gap(2.0), |ui| { ui.caption(&exact); ui.caption(&t(if v.ease && !v.on_cpu { "quality.exactEase" } else { "quality.exact" })); });
    });
}

/// The way out for a card that cannot record; not shown to anyone else.
fn on_cpu(ui: &mut Ui, ctx: &mut Ctx, encoders: Option<&[String]>) {
    let cannot = encoders.is_some_and(|e| e.is_empty()) || status(ctx).is_some_and(|s| s.error_fix == "cpu");
    if !cannot && !ctx.settings.video.on_cpu { return; }
    let mut changed = false;
    ui.card(|ui| changed = ui.setting_toggle(&t("quality.onCpu"), &t("quality.onCpuTip"), &mut ctx.settings.video.on_cpu).changed);
    if changed { ctx.saved(); }
}

fn bitrate(ui: &mut Ui, ctx: &mut Ctx) {
    if ctx.settings.video.quality != QualityPreset::Custom { return; }
    let (v, mut changed) = (&mut ctx.settings.video, false);
    let wide = if ui.size().x < 900.0 { 130.0 } else { 230.0 };
    group(ui, "", |ui| ui.setting(&t("quality.bitrate"), &t("quality.bitrateTip"), |ui| ui.row(lay().fit_w().gap(12.0), |ui| {
        let mut near = v.custom_mbps.clamp(5, 200);
        let r = Slider::new(&mut near, 5..=200).step(5.0).default(40).width(wide).show_as(&|m| Outcome::rate(m as u32 * 1000)).show(ui);
        if r.changed { v.custom_mbps = near; }
        changed |= r.settled();
        changed |= NumberField::new(&mut v.custom_mbps, 2..=300).unit(&format!(" {}", t("unit.mbps"))).show(ui).changed;
    })));
    if changed { ctx.saved(); }
}

/// A piece of the sentence: words, or the value at this place.
#[derive(Clone, Debug, PartialEq)]
enum Piece { Words(String), Value(usize) }
/// The sentence as what may stand on a line of its own, each with whether a space follows: words, and in Chinese and Japanese letters
/// (their closing marks stay with what they close).
fn pieces(s: &str) -> Vec<(Vec<Piece>, bool)> {
    let wide = |c: char| matches!(c as u32, 0x2E80..=0x9FFF | 0xF900..=0xFAFF | 0xFF00..=0xFFEF);
    let closes = |c: char| "。、，．）」』】！？：；".contains(c);
    let mut out = vec![(vec![], false)];
    let (mut rest, mut before) = (s, ' ');
    while let Some(c) = rest.chars().next() {
        let value = rest.strip_prefix('{').and_then(|r| r.split_once('}')).and_then(|(n, after)| Some((n.parse().ok()?, after)));
        let space = c.is_whitespace() && c != '\u{A0}';
        let new = out.last().is_none_or(|o| o.0.is_empty());
        if !new && (space || ((wide(c) || (wide(before) && value.is_some())) && !closes(c))) { if space { out.last_mut().expect("never empty").1 = true; } out.push((vec![], false)); }
        let now = &mut out.last_mut().expect("never empty").0;
        rest = &rest[c.len_utf8()..];
        before = c;
        if let Some((n, after)) = value { now.push(Piece::Value(n)); rest = after; }
        else if !space { if let Some(Piece::Words(w)) = now.last_mut() { w.push(c); } else { now.push(Piece::Words(c.into())); } }
    }
    out.retain(|o| !o.0.is_empty());
    out
}
/// A choice in a value's list: its name, a quiet word on it, what a minute of it takes, whether the card can.
struct Choice<T> { v: T, name: String, about: String, cost: String, able: bool }

impl QualityPage {
    /// What is recorded, in one sentence whose values open their choices.
    fn sentence(&mut self, ui: &mut Ui, ctx: &mut Ctx, m: Option<&Monitor>, size: (u32, u32), hdr: bool, encoders: Option<&[String]>) {
        let big = (26.0 + (ui.size().x - 720.0) / 56.0).clamp(26.0, 36.0).round();
        let space = ui.measure(Text::new("a a").size(big)).x - ui.measure(Text::new("aa").size(big)).x;
        let s = &ctx.settings;
        let (v, o) = (s.video.recorded(), outcome(s, size, hdr, s.video.quality));
        let cost = |change: &dyn Fn(&mut Video)| { let mut s = s.clone(); change(&mut s.video); let o = outcome(&s, size, hdr, s.video.quality); if o.average { ltr(&format!("≈ {}", o.minute())) } else { o.minute() } };
        let level = |p: QualityPreset| match p { QualityPreset::Light => "light", QualityPreset::Balanced => "balanced", QualityPreset::High => "high", QualityPreset::Ultra => "ultra", QualityPreset::Custom => "custom" };
        let sizes = || {
            let mut all = quality::resolutions(size.1);
            if !all.contains(&s.video.resolution) { all.insert(1, s.video.resolution); }
            all.into_iter().map(|r| {
                let (w, h) = output_size(r, size.0, size.1);
                let name = match r { OutputResolution::Native => t("quality.native"), OutputResolution::P2160 => ltr("4K · 2160p"), OutputResolution::P1440 => ltr("2K · 1440p"), OutputResolution::P1080 => ltr("1080p"), OutputResolution::P720 => ltr("720p") };
                Choice { v: r, name, about: size_words(w, h), cost: cost(&|v| v.resolution = r), able: true }
            }).collect()
        };
        let rates = || {
            let mut all = with_own(&FPS, s.video.fps);
            // The screen's own rate, when it is none of the usual ones.
            if let Some(hz) = m.map(|m| m.hz).filter(|hz| (30..=240).contains(hz)) { all = with_own(&all, hz); }
            all.into_iter().map(|f| Choice { v: f, name: ltr(&format!("{f} {}", t("unit.fps"))), about: if m.is_some_and(|m| m.hz == f) { t("quality.fpsScreen") } else { String::new() }, cost: cost(&|v| v.fps = f), able: true }).collect()
        };
        let levels = || [QualityPreset::Light, QualityPreset::Balanced, QualityPreset::High, QualityPreset::Ultra, QualityPreset::Custom].map(|p| {
            Choice { v: p, name: t(&format!("quality.{}", level(p))), about: outcome(s, size, hdr, p).rate_words(), cost: cost(&|v| v.quality = p), able: true }
        }).into();
        let formats = || [(VideoCodec::H264, "quality.codecH264Tip"), (VideoCodec::Hevc, "quality.codecHevcTip"), (VideoCodec::Av1, "quality.codecAv1Tip")].map(|(c, about)| {
            let able = can(encoders, c);
            let about = if !able { t("quality.cardCannot") } else { t(about) };
            let name = if able && c == VideoCodec::H264 { format!("{} · {}", codec_name(c), t("quality.recommended")) } else { codec_name(c).into() };
            Choice { v: c, name, about, cost: cost(&|v| v.codec = c), able }
        }).into();
        let note = if size.1 > 1440 { t("quality.res4k") } else { String::new() };
        let tall = if o.size.1 > o.size.0 { size_words(o.size.0, o.size.1) } else { ltr(&format!("{}p", o.size.1)) };
        let mut new = s.video.clone();
        let quiet = ui.theme.text2;
        ui.wrap(lay().gaps(0.0, big * 0.22).pads(0.0, 4.0, 0.0, 0.0), |ui| for (n, (word, spaced)) in pieces(&t("quality.sentence")).into_iter().enumerate() {
            ui.key(n, |ui| ui.row(lay().fit().pads(0.0, 0.0, if spaced { space } else { 0.0 }, 0.0), |ui| for p in word {
                match p {
                    Piece::Words(w) => { ui.text(Text::new(w).size(big).color(quiet)); }
                    Piece::Value(0) => self.value(ui, 0, big, "quality.resolution", &tall, &mut new.resolution, &sizes, &note),
                    Piece::Value(1) => self.value(ui, 1, big, "quality.fps", &count("count.frames", v.fps as u64), &mut new.fps, &rates, ""),
                    Piece::Value(2) => self.value(ui, 2, big, "quality.preset", &t(&format!("quality.in.{}", level(v.quality))), &mut new.quality, &levels, ""),
                    // The processor records H.264 alone.
                    Piece::Value(_) if v.on_cpu => { let c = ui.theme.text; ui.text(Text::new(codec_name(v.codec)).size(big).semi().color(c)); }
                    Piece::Value(_) => self.value(ui, 3, big, "quality.codec", codec_name(v.codec), &mut new.codec, &formats, ""),
                }
            }));
        });
        if new != ctx.settings.video { ctx.settings.video = new; ctx.saved(); }
    }

    /// A value in the sentence, `n` its place: a press opens its choices, the arrow keys go through them.
    #[allow(clippy::too_many_arguments)]
    fn value<T: PartialEq + Copy>(&mut self, ui: &mut Ui, n: usize, big: f32, name: &str, words: &str, v: &mut T, choices: &dyn Fn() -> Vec<Choice<T>>, note: &str) {
        let mut open = self.menu == Some(n);
        let r = ui.sensed_col(lay().fit().radius(6.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered || open);
            let (ink, line) = (ui.theme.accent_text.mix(ui.theme.text, 0.6 * (1.0 - h)), ui.theme.accent);
            ui.text(Text::new(words).size(big).bold().color(ink));
            ui.canvas(lay().h(3.0).float(Align::Stretch, Align::End), Sense::NONE, |p, _| { let r = p.rect(); let w = 2.0 + h; p.fill(rect(0.0, 0.0, r.w, w), w / 2.0, line); });
        });
        ui.name(r.id, &format!("{} {words}", t(name)), Role::Choice);
        if r.clicked { open = !open; }
        let by = if r.focused { ui.take_key(vk::DOWN, Mods::NONE) as i32 - ui.take_key(vk::UP, Mods::NONE) as i32 } else { 0 };
        if open || by != 0 {
            let all = choices();
            if by != 0 {
                let able: Vec<T> = all.iter().filter(|c| c.able).map(|c| c.v).collect();
                let at = able.iter().position(|c| c == v).map_or(0, |a| (a as i32 + by).clamp(0, able.len() as i32 - 1) as usize);
                if let Some(c) = able.get(at) { *v = *c; }
            }
            ui.popup(&r, &mut open, PopupOptions { pad: 8.0, gap: 10.0, ..Default::default() }, |ui| ui.col(lay().w(300.0).gap(2.0), |ui| {
                ui.row(lay().pads(12.0, 4.0, 12.0, 4.0).gap(12.0), |ui| { ui.text_in(Text::new(t(name)).size(12.0).semi().muted(), lay().grow()); ui.text(Text::new(t("quality.minuteHead")).size(12.0).muted()); });
                for (i, c) in all.iter().enumerate() { if ui.key(i, |ui| line(ui, c, c.v == *v)) { *v = c.v; self.menu = None; } }
                if !note.is_empty() { ui.text_in(Text::new(note).size(12.0).muted().wrap(), lay().pads(12.0, 6.0, 12.0, 6.0)); }
            }));
            // A choice made shuts it, and so does anything `popup` shuts it for.
            if self.menu.is_none() && !r.clicked { open = false; }
        }
        if open { self.menu = Some(n); } else if self.menu == Some(n) { self.menu = None; }
    }

    /// Windows plays AV1 only with an extension of its own.
    fn av1_note(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        if ctx.settings.video.recorded().codec != VideoCodec::Av1 { return; }
        if self.av1.is_none() && !self.av1_look.busy() && !ctx.demo() { self.av1_look = Task::run(&ctx.waker, av1_plays); }
        if self.av1 != Some(false) { return; }
        let bg = ui.theme.warning.fade(0.11);
        ui.row(lay().pads(16.0, 8.0, 8.0, 8.0).gap(12.0).radius(16.0).bg(bg), |ui| {
            ui.text_in(Text::new(t("quality.av1Note")).wrap(), lay().grow());
            if Button::new(&t("quality.av1Install")).small().show(ui).clicked { self.av1 = None; rune_win::open("ms-windows-store://pdp/?ProductId=9MVZQVXJBQ9V"); }
        });
    }

    fn replay(&mut self, ui: &mut Ui, ctx: &mut Ctx, size: (u32, u32), hdr: bool) {
        let o = outcome(&ctx.settings, size, hdr, ctx.settings.video.quality);
        let clips = ctx.settings.output.folder.clone();
        let quick_key = ctx.settings.hotkeys.quick.is_empty();
        let mut changed = false;
        let mut to_keys = false;
        let mut on = ctx.settings.replay.enabled;
        let r = &mut ctx.settings.replay;
        let turned = group_toggle(ui, "", &t("capture.replay"), &mut on, |ui| {
            ui.space(12.0);
            ui.row(lay().gap(16.0), |ui| {
                ui.text_in(Text::new(t("capture.length")).size(14.0).medium(), lay().grow());
                ui.text(Text::new(duration(r.seconds as u64)).size(26.0).semi().ltr());
            });
            let steps = with_own(&LENGTHS, r.seconds);
            let mut at = steps.iter().position(|s| *s == r.seconds).unwrap_or(0) as u32;
            let last = steps.len() as u32 - 1;
            let s = Slider::new(&mut at, 0..=last).ticks(last + 1).show_as(&|n| duration(steps[(n as usize).min(steps.len() - 1)] as u64)).show(ui);
            if s.changed { r.seconds = steps[at as usize]; }
            changed |= s.settled();
            // The ring holds the quick clip's seconds too, and a little more: a save starts at a key picture.
            let seconds = r.seconds.max(if r.quick_enabled { r.quick_seconds } else { 0 }) + 3;
            let kbps = o.kbps + o.sound_kbps;
            let need = kbps as u64 * 125 * seconds as u64;
            let taken = if r.on_disk { quality::ring_bytes(kbps, seconds) } else { quality::ring_bytes_in_ram(kbps, seconds, self.memory.0, self.memory.1) };
            ui.space(2.0);
            ui.caption(&tf(if r.on_disk { "capture.takesDisk" } else { "capture.takesRam" }, &[&bytes(taken)]));
            let drive = r.disk_drive.clone().unwrap_or_else(|| home(&clips)).to_uppercase();
            let on = self.drives.iter().find(|d| d.name.eq_ignore_ascii_case(&drive));
            // The engine leaves a gigabyte of the drive free.
            let room = if r.on_disk { on.map(|d| d.free.saturating_sub(1 << 30)) } else { Some(taken) };
            if room.is_some_and(|room| room < need) { warn_line(ui, &tf("status.replayShort", &[&duration(r.seconds as u64)])); }
            ui.space(12.0);
            ui.divider();
            ui.setting(&t("capture.onDisk"), &t(if r.on_disk { "capture.onDiskTip" } else { "capture.inRamTip" }), |ui| {
                let kind = match on.and_then(|d| d.hdd) { Some(true) => "HDD", Some(false) => "SSD", None => "SSD/HDD" };
                changed |= ui.segmented_icons(&mut r.on_disk, &[(true, "hard-drive", kind), (false, "stack", "RAM")]).changed;
            });
            if r.on_disk {
                if !self.drives.is_empty() {
                    let mut items: Vec<(String, String, String)> = self.drives.iter().map(|d| (d.name.clone(), ltr(&format!("{}{}", d.name, match d.hdd { Some(true) => " · HDD", Some(false) => " · SSD", None => "" })), tf("capture.diskFree", &[&bytes(d.free)]))).collect();
                    if on.is_none() { items.push((drive.clone(), ltr(&drive), t("capture.driveGone"))); }
                    let mut pick = drive.clone();
                    ui.divider();
                    let row = ui.setting(&t("capture.drive"), "", |ui| Dropdown::detailed(&mut pick, &items).width(230.0).show(ui));
                    if row.changed { r.disk_drive = Some(pick); changed = true; }
                }
                if on.is_some_and(|d| d.hdd == Some(true)) { warn_line(ui, &t("capture.diskHdd")); }
            }
            ui.divider();
            ui.setting(&t("capture.quick"), &t("capture.quickTip"), |ui| ui.row(lay().fit_w().gap(14.0), |ui| {
                if r.quick_enabled {
                    let items: Vec<(u32, String)> = with_own(&[10, 15, 20, 30, 45, 60], r.quick_seconds).into_iter().map(|s| (s, tf("unit.seconds", &[&s.to_string()]))).collect();
                    changed |= Dropdown::new(&mut r.quick_seconds, &items).width(104.0).show(ui).changed;
                }
                changed |= ui.toggle(&mut r.quick_enabled).changed;
            }));
            if r.quick_enabled && quick_key { ui.row(lay().pads(0.0, 0.0, 0.0, 10.0), |ui| to_keys = ui.link(&t("capture.quickNoKey")).clicked); }
            ui.divider();
            changed |= ui.setting_toggle(&t("capture.fresh"), "", &mut r.fresh_after_save).changed;
        });
        if turned.changed { ctx.settings.replay.enabled = on; changed = true; }
        if to_keys { ctx.go(PageId::Hotkeys); }
        if changed { ctx.saved(); }
    }
}

/// A line of a value's list; true when it is pressed.
fn line<T>(ui: &mut Ui, c: &Choice<T>, chosen: bool) -> bool {
    ui.enabled(c.able, |ui| {
        let r = ui.sensed_row(lay().min_h(40.0).pad_xy(12.0, 6.0).gap(14.0).radius(11.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let (h, over, soft) = (ui.fade(r.id.with("h"), r.hovered), ui.theme.ghost_hover, ui.theme.accent_soft);
            ui.under(|p| { let q = p.rect(); if chosen { p.fill(q, 11.0, soft); } p.fill(q, 11.0, over.fade(if chosen { h * 0.4 } else { h })); });
            let ink = if chosen { ui.theme.accent_text } else { ui.theme.text };
            ui.col(lay().grow(), |ui| {
                let name = Text::new(c.name.as_str()).size(14.0).color(ink);
                ui.text(if chosen { name.semi() } else { name });
                if !c.about.is_empty() { ui.text(Text::new(c.about.as_str()).size(11.5).muted().wrap()); }
            });
            let cost = Text::new(c.cost.as_str()).size(12.5);
            ui.text(if chosen { cost.semi().color(ink) } else { cost.muted() });
        });
        ui.name(r.id, &c.name, Role::Choice);
        r.clicked
    })
}

/// The rest of the picture's settings.
fn picture(ui: &mut Ui, ctx: &mut Ctx) {
    let mut changed = false;
    let v = &mut ctx.settings.video;
    group(ui, "", |ui| {
        if !v.on_cpu {
            changed |= ui.setting_toggle(&t("quality.ease"), &t("quality.easeTip"), &mut v.ease).changed;
            ui.divider();
        }
        changed |= ui.enabled(!v.on_cpu, |ui| ui.setting_toggle(&t("quality.hdr"), &t("quality.hdrTip"), &mut v.hdr).changed);
        ui.divider();
        let mut level = v.preset.trim_start_matches('p').parse::<u32>().unwrap_or(5).clamp(1, 5);
        let word = t(match level { 0..=2 => "quality.speedFast", 3 | 4 => "quality.speedBalanced", _ => "quality.speedBest" });
        ui.setting(&t("quality.encoderPreset"), &t("quality.encoderPresetTip"), |ui| ui.col(lay().w(230.0), |ui| {
            let r = Slider::new(&mut level, 1..=5).ticks(5).default(5).show_as(&|_| word.clone()).show(ui);
            if r.changed { v.preset = format!("p{level}"); }
            changed |= r.settled();
            ui.row(lay().justify(Justify::Between), |ui| { ui.text(Text::new(t("quality.faster")).size(11.5).muted()); ui.text(Text::new(word.as_str()).size(12.0).medium()); ui.text(Text::new(t("quality.better")).size(11.5).muted()); });
        }));
    });
    if changed { ctx.saved(); }
}

/// The clips folder's drive: where the replay goes until another is chosen.
fn home(clips: &str) -> String { if clips.as_bytes().get(1) == Some(&b':') { clips[..2].to_string() } else { "C:".into() } }

/// A fixed drive ("D:"), its free bytes, and whether it is a hard disk (None: Windows does not say).
#[derive(Clone, Debug)]
struct Drive { name: String, free: u64, hdd: Option<bool> }
fn drives() -> Vec<Drive> {
    let letters = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| letters & 1 << i != 0).filter_map(|i| {
        let name = format!("{}:", (b'A' + i) as char);
        let root = wide(format!("{name}\\"));
        const FIXED: u32 = 3;
        let mut free = 0;
        // SAFETY: the strings and the answer's place live through the calls.
        let there = unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) == FIXED && GetDiskFreeSpaceExW(PCWSTR(root.as_ptr()), Some(&mut free), None, None).is_ok() };
        there.then(|| Drive { hdd: is_hdd(&name), name, free })
    }).collect()
}
/// Windows's "seek penalty" of the disk a volume is on. No administrator's right is needed for that question.
fn is_hdd(drive: &str) -> Option<bool> {
    struct Closed(HANDLE);
    impl Drop for Closed { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } }
    // SAFETY: the question and the answer are of the sizes told.
    unsafe {
        let h = Closed(CreateFileW(PCWSTR(wide(format!(r"\\.\{drive}")).as_ptr()), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None).ok()?);
        let ask = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, ..Default::default() };
        let (mut answer, mut got) = (DEVICE_SEEK_PENALTY_DESCRIPTOR::default(), 0);
        DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, Some(&ask as *const _ as _), size_of_val(&ask) as u32, Some(&mut answer as *mut _ as _), size_of_val(&answer) as u32, Some(&mut got), None).ok()?;
        Some(answer.IncursSeekPenalty != 0)
    }
}
/// The PC's memory and what of it is free.
fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) }.is_ok() { (m.ullTotalPhys, m.ullAvailPhys) } else { (0, 0) }
}
/// Whether this Windows can play AV1 (its free extension, or the card's driver).
fn av1_plays() -> bool {
    use windows::Win32::Media::MediaFoundation::*;
    if rune_media::startup().is_err() { return true; }
    let kind = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: MFVideoFormat_AV1 };
    let (mut list, mut count) = (std::ptr::null_mut(), 0u32);
    // SAFETY: Windows gives an array of `count` objects, each let go here, then the array.
    unsafe {
        let ok = MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, MFT_ENUM_FLAG_ALL, Some(&kind), None, &mut list, &mut count).is_ok();
        if !list.is_null() {
            for i in 0..count as usize { drop(std::ptr::read(list.add(i))); }
            windows::Win32::System::Com::CoTaskMemFree(Some(list as _));
        }
        rune_media::shutdown();
        !ok || count > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn screen(w: u32, h: u32, hz: u32, hdr: bool) -> Monitor { Monitor { width: w, height: h, hz, hdr, primary: true, ..Default::default() } }
    #[test]
    fn the_sentence_breaks_where_a_line_may() {
        let show = |s: &str| pieces(s).into_iter().map(|(p, space)| p.into_iter().map(|p| match p { Piece::Words(w) => w, Piece::Value(n) => format!("<{n}>") }).collect::<String>() + if space { "_" } else { "" }).collect::<Vec<_>>();
        assert_eq!(show("Record at {0}, {1} a second, as {3}."), ["Record_", "at_", "<0>,_", "<1>_", "a_", "second,_", "as_", "<3>."]);
        assert_eq!(show("بدقة {0} وبـ{1}."), ["بدقة_", "<0>_", "وبـ<1>."]);
        assert_eq!(show("以{0}、{1}录制。"), ["以", "<0>、", "<1>", "录", "制。"], "between letters, never before a closing mark");
        for l in ["ar", "en"] {
            let words = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../assets/lang/").to_string() + l + ".json");
            if let Ok(w) = words { let line = w.lines().find(|x| x.contains("quality.sentence")).unwrap(); for n in 0..4 { assert_eq!(line.matches(&format!("{{{n}}}")).count(), 1, "{l}: {n}"); } }
        }
    }
    #[test]
    fn a_value_is_changed_in_the_sentence() {
        struct Shown(Ctx, QualityPage);
        impl App for Shown { fn frame(&mut self, ui: &mut Ui) { let (ctx, page) = (&mut self.0, &mut self.1); ui.col(lay().fill(), |ui| page.show(ui, ctx)); } }
        let mut s = Stage::new(1000.0, 700.0, 1.0, Theme::own()).unwrap();
        let mut on = Settings::default();
        on.normalize();
        on.replay.enabled = false;
        let ctx = Ctx::new(on, false, s.ui.waker(), true);
        let mut app = Shown(ctx, QualityPage::default());
        s.settle(&mut app);
        let press = |s: &mut Stage, app: &mut Shown, words: &str| { let r = s.find(words).unwrap_or_else(|| panic!("no {words}")); s.click(app, r.center()); s.wait(app, 300.0); };
        press(&mut s, &mut app, "Turn on");
        assert!(app.0.settings.replay.enabled && s.find("Turn on").is_none());
        press(&mut s, &mut app, "Frame rate 60 frames");
        press(&mut s, &mut app, &ltr("120 fps"));
        assert_eq!((app.0.settings.video.fps, app.1.menu), (120, None));
        // Shut with Escape, the value keeps the keyboard.
        press(&mut s, &mut app, "Quality level high");
        s.key(&mut app, vk::ESCAPE, Mods::NONE);
        assert_eq!(app.1.menu, None);
        s.key(&mut app, vk::DOWN, Mods::NONE);
        assert_eq!(app.0.settings.video.quality, QualityPreset::Ultra);
        s.key(&mut app, vk::UP, Mods::NONE);
        s.key(&mut app, vk::UP, Mods::NONE);
        assert_eq!((app.0.settings.video.quality, app.1.menu), (QualityPreset::Balanced, None));
    }
    #[test]
    fn the_outcome_is_the_engines() {
        let mut s = Settings::default();
        s.normalize();
        s.video.codec = VideoCodec::Hevc;
        let o = outcome(&s, (2560, 1440), false, QualityPreset::High);
        assert_eq!((o.size, o.fps, o.kbps, o.average), ((2560, 1440), 60, 46_000, false));
        assert_eq!(o.sound_kbps, 5 * 192, "the mix and four rows");
        s.video.custom_mbps = 40;
        let o = outcome(&s, (2560, 1440), false, QualityPreset::Custom);
        assert_eq!((o.kbps, o.average), (40_000, true));
        s.video.hdr = true;
        assert!(outcome(&s, (2560, 1440), true, QualityPreset::High).hdr);
        s.video.codec = VideoCodec::H264;
        assert!(!outcome(&s, (2560, 1440), true, QualityPreset::High).hdr, "H.264 carries none");
        (s.camera.enabled, s.camera.layout) = (true, CameraLayout::Vertical);
        assert_eq!(outcome(&s, (2560, 1440), false, QualityPreset::High).size, (1440, 2560));
    }
    #[test]
    fn what_cannot_be_is_said() {
        let mut s = Settings::default();
        s.normalize();
        let count = |s: &Settings, m: &Monitor, e: &[&str]| { let e: Vec<String> = e.iter().map(|x| x.to_string()).collect(); let o = outcome(s, (m.width, m.height), m.hdr, s.video.quality); let t = troubles(s, Some(m), Some(&e), &o); (t.len(), t.iter().any(|x| x.1)) };
        assert_eq!(count(&s, &screen(2560, 1440, 144, false), &["h264"]), (0, false));
        assert_eq!(count(&s, &screen(1920, 1080, 60, false), &["h264"]), (1, false), "1440p asked of a 1080p screen");
        assert_eq!(count(&s, &screen(2560, 1440, 30, false), &["h264"]), (1, false));
        assert_eq!(count(&s, &screen(5120, 1440, 60, false), &["h264"]), (1, true), "wider than H.264 goes");
        assert_eq!(count(&s, &screen(2560, 1440, 60, false), &[]), (1, true));
        s.video.codec = VideoCodec::Av1;
        assert_eq!(count(&s, &screen(2560, 1440, 60, false), &["h264", "hevc"]), (1, true));
        s.video.hdr = true;
        assert_eq!(count(&s, &screen(2560, 1440, 60, false), &["av1"]), (1, false), "the screen is not in HDR");
        assert_eq!((home(r"D:\Clips"), home(r"\\nas\clips")), ("D:".into(), "C:".into()));
    }
}
