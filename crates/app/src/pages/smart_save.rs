//! Saving by voice: the two phrases, recorded in three tries each, tried out, and how strict the listening is.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, page_body};
use rune_core::ipc::{Request, VoiceOp, VoiceStatus};
use rune_core::settings::*;
use rune_core::text::{ltr, t, tf};
use rune_uikit::*;

pub fn page() -> Box<dyn Page> { Box::new(SmartSavePage::default()) }

#[derive(Default)]
struct SmartSavePage {
    /// The card a test was started from shows it.
    test_on_shot: bool,
    /// A button that could not do its work, by card: the reason's key.
    note: Option<(bool, &'static str)>,
    delete: Option<bool>,
}

impl Page for SmartSavePage {
    fn opened(&mut self, ctx: &mut Ctx) {
        *self = Default::default();
        send(ctx, Request::Caps);
        #[cfg(debug_assertions)]
        if ctx.demo() && let Ok(v) = std::env::var("RUNE_VIEW") { demo(ctx, &v); }
    }
    fn closed(&mut self, ctx: &mut Ctx) {
        ctx.engine.look_every(1000, false);
        if status(ctx).is_some_and(|s| matches!(s.voice.state.as_str(), "enrolling" | "testing")) { send(ctx, Request::Voice { op: VoiceOp::Cancel }); }
    }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let v = status(ctx).map(|s| s.voice.clone());
        let busy = v.as_ref().is_some_and(|v| matches!(v.state.as_str(), "enrolling" | "testing"));
        ctx.engine.look_every(if busy { 250 } else { 1000 }, false);
        if busy { ctx.engine.want_levels(); }
        page_body(ui, PageId::SmartSave, |ui| {
            ui.col(lay(), |ui| {
                if group_toggle(ui, "microphone", &t("voice.enable"), &mut ctx.settings.voice.enabled, |_| {}).changed { self.note = None; ctx.saved(); }
                ui.row(lay().gap(10.0).min_h(28.0).pads(0.0, 10.0, 0.0, 0.0), |ui| {
                    let (words, c) = state_words(v.as_ref(), ctx.settings.voice.enabled, &ui.theme);
                    ui.canvas(lay().size(8.0, 8.0), Sense::NONE, |p, _| { let m = p.rect().center(); p.circle(m, 4.0, c); });
                    ui.text_in(Text::new(words).muted().wrap(), lay().grow());
                });
                let mic = caps(ctx).map(|c| { let id = &ctx.settings.audio.mic_device; c.mics.iter().find(|m| m.id == *id).map_or_else(|| t("audio.default"), |m| ltr(&m.name)) });
                if let Some(m) = mic { ui.row(lay().pads(18.0, 2.0, 0.0, 0.0), |ui| if ui.link(&tf("voice.listensTo", &[&m])).clicked { ctx.go(PageId::Audio); }); }
            });
            self.phrase(ui, ctx, v.as_ref(), false);
            self.phrase(ui, ctx, v.as_ref(), true);
            group(ui, "", |ui| {
                ui.setting(&t("voice.sensitivity"), &t("voice.sensitivityTip"), |ui| {
                    let r = ui.segmented(&mut ctx.settings.voice.sensitivity, &[(VoiceSensitivity::Strict, t("voice.strict").as_str()), (VoiceSensitivity::Normal, &t("voice.normal")), (VoiceSensitivity::Easy, &t("voice.easy"))]);
                    if r.changed { ctx.saved(); }
                });
            });
        });
        let shot = self.delete == Some(true);
        let mut open = self.delete.is_some();
        let q = (t(if shot { "voice.deleteShotAsk" } else { "voice.deleteAsk" }), t("voice.delete"), t("voice.cancel"));
        if ui.ask(&mut open, Question { title: &q.0, text: "", yes: &q.1, no: &q.2, danger: true }) { send(ctx, Request::Voice { op: if shot { VoiceOp::DeleteShot } else { VoiceOp::Delete } }); }
        if !open { self.delete = None; }
    }
}

/// A made-up state for a picture of the page.
#[cfg(debug_assertions)]
fn demo(ctx: &mut Ctx, state: &str) {
    ctx.settings.voice.enabled = true;
    let voice = VoiceStatus { state: state.into(), samples: 1, needed: 5, has_phrase: state != "enrolling", heard: Some(true), strength: Some(0.82), message: (state == "enrolling").then(|| "voice.err.different".into()), ..Default::default() };
    let s = status(ctx).cloned().map(|s| rune_core::ipc::Status { voice, ..s });
    let (c, l) = (caps(ctx).cloned(), ctx.engine.load());
    ctx.engine.pretend(s, c, l);
}

/// What Smart Save does now, and its colour.
fn state_words(v: Option<&VoiceStatus>, on: bool, th: &Theme) -> (String, Color) {
    let Some(v) = v else { return (t("voice.err.engine"), th.idle) };
    match v.state.as_str() {
        "error" => (t("voice.err.files"), th.danger),
        "no-mic" if on => (t("voice.noMic"), th.warning),
        "enrolling" | "testing" => (t("voice.busy"), th.accent_text),
        _ if !on => (t("voice.off"), th.idle),
        "listening" if v.has_phrase || v.has_shot_phrase => (t("voice.listening"), th.success),
        _ if !v.has_phrase && !v.has_shot_phrase => (t("voice.needsPhrase"), th.warning),
        _ => (t("voice.starting"), th.idle),
    }
}

impl SmartSavePage {
    /// Recording a phrase means Smart Save is wanted: it is turned on with it. The recorder opens the microphone by itself for both.
    fn begin(&mut self, ctx: &mut Ctx, op: VoiceOp, shot: bool) {
        self.note = None;
        if status(ctx).is_none() { self.note = Some((shot, "voice.err.engine")); return; }
        if !matches!(op, VoiceOp::Test) && !ctx.settings.voice.enabled { ctx.settings.voice.enabled = true; ctx.saved(); }
        send(ctx, Request::Voice { op });
    }

    fn phrase(&mut self, ui: &mut Ui, ctx: &mut Ctx, v: Option<&VoiceStatus>, shot: bool) {
        let none = VoiceStatus::default();
        let v = v.unwrap_or(&none);
        let has = if shot { v.has_shot_phrase } else { v.has_phrase };
        let op = if shot { VoiceOp::EnrollShot } else { VoiceOp::Enroll };
        ui.key(shot, |ui| group(ui, &t(if shot { "voice.shotPhrase" } else { "voice.phrase" }), |ui| ui.col(lay().gap(12.0).pads(0.0, 14.0, 0.0, 0.0), |ui| {
            if v.state == "enrolling" && v.for_shot == shot { self.enrolling(ui, ctx, v); }
            else if v.state == "testing" && self.test_on_shot == shot { testing(ui, ctx, v); }
            else {
                ui.row(lay().gap(12.0).min_h(40.0), |ui| {
                    let (ink, bg) = if has { (ui.theme.success, ui.theme.success_soft) } else { (ui.theme.text2, ui.theme.box_fill) };
                    ui.canvas(lay().size(30.0, 30.0), Sense::NONE, |p, _| { let r = p.rect(); p.fill(r, 15.0, bg); p.icon(if has { "check" } else { "microphone" }, Rect::around(r.center(), 16.0, 16.0), ink); });
                    ui.text_in(Text::new(t(match (has, shot) { (true, false) => "voice.ready", (true, true) => "voice.shotReady", (false, false) => "voice.none", (false, true) => "voice.shotNone" })).size(14.0).medium().wrap(), lay().grow());
                    if has {
                        if Button::new(&t("voice.test")).kind(Kind::Accent).show(ui).clicked { self.test_on_shot = shot; self.begin(ctx, VoiceOp::Test, shot); }
                        if Button::new(&t("voice.recordAgain")).show(ui).clicked { self.begin(ctx, op.clone(), shot); }
                        if ui.icon_button("trash", &t("voice.delete")).clicked { self.delete = Some(shot); }
                    } else if Button::new(&t("voice.record")).icon("microphone").kind(if shot { Kind::Soft } else { Kind::Primary }).show(ui).clicked { self.begin(ctx, op.clone(), shot); }
                });
                // How the last recording of this phrase went.
                if let Some(m) = v.message.as_ref().filter(|_| v.for_shot == shot && v.state != "testing") {
                    let good = m.as_str() == "voice.enrolled";
                    if m.starts_with("voice.err.") || m.starts_with("voice.enrolled") { ui.notice(if good { ToastKind::Good } else { ToastKind::Warning }, &t(m)); }
                }
            }
            if let Some((_, key)) = self.note.filter(|n| n.0 == shot) { ui.notice(ToastKind::Warning, &t(key)); }
        })));
    }

    fn enrolling(&mut self, ui: &mut Ui, ctx: &mut Ctx, v: &VoiceStatus) {
        let needed = v.needed.max(1);
        ui.row(lay().gap(12.0).min_h(40.0), |ui| {
            for n in 0..needed {
                let done = n < v.samples;
                let (on, off, now) = (ui.theme.accent, ui.theme.stroke_strong, n == v.samples);
                let c = ui.theme.on_accent;
                ui.key(n, |ui| ui.canvas(lay().size(26.0, 26.0), Sense::NONE, |p, _| {
                    let r = p.rect();
                    if done { p.fill(r, 13.0, on); p.icon("check", Rect::around(r.center(), 15.0, 15.0), c); } else { p.ring(r.center(), 12.5, 2.0, if now { on } else { off }); }
                }));
            }
            ui.space(4.0);
            ui.text_in(Text::new(tf("voice.step", &[&(v.samples + 1).min(needed).to_string(), &needed.to_string()])).size(15.0).semi().wrap(), lay().grow());
            if ui.button(&t("voice.cancel")).clicked { send(ctx, Request::Voice { op: VoiceOp::Cancel }); }
        });
        // Said in other tones each time, it is known in all of them.
        ui.text(Text::new(t(&format!("voice.tone.{}", (v.samples + 1).clamp(1, 5)))).color(ui.theme.accent_text));
        listens(ui, ctx);
        if let Some(m) = v.message.as_ref().filter(|m| m.starts_with("voice.err.")) { ui.notice(ToastKind::Warning, &t(m)); }
    }
}

fn testing(ui: &mut Ui, ctx: &mut Ctx, v: &VoiceStatus) {
    ui.row(lay().gap(12.0).min_h(40.0), |ui| {
        ui.text_in(Text::new(t("voice.testing")).size(15.0).semi().wrap(), lay().grow());
        if ui.button(&t("voice.done")).clicked { send(ctx, Request::Voice { op: VoiceOp::Cancel }); }
    });
    listens(ui, ctx);
    let Some(heard) = v.heard else { return };
    ui.row(lay().gap(16.0).min_h(28.0), |ui| {
        let c = if heard { ui.theme.success } else { ui.theme.warning };
        ui.icon(if heard { "check" } else { "x" }, 16.0, c);
        ui.text(Text::new(t(if !heard { "voice.notMatched" } else if v.heard_shot { "voice.matchedShot" } else { "voice.matchedClip" })).semi().color(c));
        ui.col(lay().grow(), |ui| { ui.progress(v.strength.unwrap_or(0.0) as f32); });
        ui.text(Text::new(format!("{} {}", t("voice.strength"), percent(v.strength.unwrap_or(0.0).clamp(0.0, 1.0) * 100.0))).size(12.0).muted());
    });
}
/// The microphone's level, so it is seen that it hears.
fn listens(ui: &mut Ui, ctx: &Ctx) {
    let raw = if ctx.demo() { 0.2 } else { ctx.engine.levels().iter().find(|l| l.0 == "mic").map_or(0.0, |l| l.1) };
    let k = if raw <= 0.001 { 0.0 } else { (1.0 + 20.0 * raw.log10() / 60.0).clamp(0.0, 1.0) };
    let k = ui.anim(Id::new("voice level"), k, 90.0);
    ui.meter(k, 0.0);
}
