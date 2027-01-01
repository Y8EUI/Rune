//! Every action's keys, and what stands in a key's way: another action, a game, another app.
use super::parts::*;
use crate::shell::{Ctx, Page, PageId, page_body};
use rune_core::ipc::Request;
use rune_core::keys::{Combo, is_mouse};
use rune_core::settings::*;
use rune_core::text::{duration, ltr, t, tf};
use rune_uikit::*;

pub fn page() -> Box<dyn Page> { Box::new(HotkeysPage::default()) }

#[derive(Default)]
struct HotkeysPage { typing: bool, told: f64, reset: bool }

/// What other programs do with these keys unless they are told otherwise: the ones a player often has.
const KNOWN: &[(&str, &[&str])] = &[
    ("NVIDIA App", &["Alt+Z", "Alt+F9", "Alt+F10", "Alt+Shift+F10", "Alt+F1", "Alt+F2", "Alt+F3", "Alt+R"]),
    ("AMD Adrenalin", &["Ctrl+Shift+E", "Ctrl+Shift+S", "Ctrl+Shift+I", "Ctrl+Shift+O", "Ctrl+Shift+G", "Ctrl+Shift+T"]),
    ("Xbox Game Bar", &["Win+G", "Win+Alt+R", "Win+Alt+G", "Win+Alt+M", "Win+Alt+B", "Win+Alt+PrintScreen"]),
    ("Steam", &["F12", "Shift+Tab", "Ctrl+F11", "Ctrl+F12"]),
    ("Discord", &["Ctrl+Shift+M", "Ctrl+Shift+D", "Ctrl+Alt+A", "Shift+Oemtilde"]),
    ("Windows", &["Alt+F4", "Alt+Tab", "Alt+Escape", "Alt+Space", "Ctrl+Escape", "Ctrl+Shift+Escape", "PrintScreen", "Alt+PrintScreen", "Win+PrintScreen", "Win+Shift+S", "Win+D", "Win+L", "Win+E", "Win+R", "Win+Tab"]),
];
fn known_app(c: Combo) -> Option<&'static str> { KNOWN.iter().find(|k| k.1.iter().any(|x| Combo::parse(x) == Some(c))).map(|k| k.0) }

/// An action's words by its name in the engine.
fn action_words(id: &str, h: &Hotkeys) -> String {
    match id.strip_prefix("length").and_then(|n| n.parse::<usize>().ok()).and_then(|n| h.lengths.get(n.wrapping_sub(1))) { Some(l) => tf("hotkeys.saveLast", &[&ltr(&duration(l.seconds as u64))]), None => t(&format!("hotkeys.{id}")) }
}
/// Why an action's keys may not do what they should. The second value: they do nothing at all here (another action of ours has them).
fn trouble(id: &str, all: &[(String, String)], h: &Hotkeys, taken: &[String]) -> Option<(String, bool)> {
    let at = all.iter().position(|k| k.0 == id)?;
    let mine = Combo::parse(&all[at].1)?;
    // Two alike: the first in the list gets them.
    if let Some(first) = all[..at].iter().find(|k| Combo::parse(&k.1) == Some(mine)) { return Some((tf("hotkeys.usedBy", &[&action_words(&first.0, h)]), true)); }
    if mine.is_pad() { return (mine.pad.count_ones() == 1).then(|| (t("hotkeys.gameButton"), false)); }
    if let Some(app) = known_app(mine) { return Some((tf("hotkeys.knownApp", &[&ltr(app)]), false)); }
    if taken.iter().any(|k| Combo::parse(k) == Some(mine)) { return Some((t("hotkeys.taken"), false)); }
    (mine.used_in_games() && !is_mouse(mine.vk)).then(|| (t("hotkeys.gameKey"), false))
}

impl Page for HotkeysPage {
    fn opened(&mut self, _ctx: &mut Ctx) { *self = Default::default(); }
    fn closed(&mut self, ctx: &mut Ctx) { if std::mem::take(&mut self.typing) { send(ctx, Request::Typing { on: false }); } }
    fn show(&mut self, ui: &mut Ui, ctx: &mut Ctx) {
        let (all, mut changed, mut typing) = (ctx.settings.hotkeys.by_action(&ctx.settings.replay), false, false);
        let taken = status(ctx).map(|s| s.keys_taken.clone()).unwrap_or_default();
        page_body(ui, PageId::Hotkeys, |ui| {
            let why: Vec<(String, Option<(String, bool)>)> = all.iter().map(|a| (a.0.clone(), trouble(&a.0, &all, &ctx.settings.hotkeys, &taken))).collect();
            let why = |id: &str| why.iter().find(|w| w.0 == id).and_then(|w| w.1.clone());
            let quick = ctx.settings.replay.quick_enabled;
            let h = &mut ctx.settings.hotkeys;
            let one = |ui: &mut Ui, typing: &mut bool, id: &str, about: &str, v: &mut String| {
                let r = row(ui, &t(&format!("hotkeys.{id}")), about, v, why(id));
                *typing |= r.focused;
                r.changed
            };
            ui.caption(&t("hotkeys.how"));
            group(ui, &t("hotkeys.cardReplay"), |ui| {
                changed |= one(ui, &mut typing, "save", "", &mut h.save);
                ui.divider();
                if quick { changed |= one(ui, &mut typing, "quick", "", &mut h.quick); } else {
                    ui.setting(&t("hotkeys.quick"), &t("hotkeys.quickOff"), |ui| if ui.link(&t("hotkeys.quickOn")).clicked { ctx.settings.replay.quick_enabled = true; changed = true; });
                }
                let mut gone = None;
                for n in 0..h.lengths.len() {
                    ui.divider();
                    let id = format!("length{}", n + 1);
                    ui.key(&id, |ui| {
                        let l = &mut h.lengths[n];
                        let w = why(&id);
                        ui.setting(&t("hotkeys.saveLastLabel"), "", |ui| ui.row(lay().fit_w().gap(8.0), |ui| {
                            if ui.icon_toggle("x", &t("hotkeys.removeLength"), 34.0, false).clicked { gone = Some(n); }
                            let items: Vec<(u32, String)> = with_own(&LENGTHS, l.seconds).into_iter().map(|s| (s, ltr(&duration(s as u64)))).collect();
                            changed |= Dropdown::new(&mut l.seconds, &items).width(100.0).show(ui).changed;
                            let r = HotkeyBox::new(&mut l.key).width(BOX).taken(w.is_some()).show(ui);
                            typing |= r.focused;
                            changed |= r.changed;
                        }));
                        said(ui, w);
                    });
                }
                if let Some(n) = gone { h.lengths.remove(n); changed = true; }
                if h.lengths.len() < MAX_LENGTHS {
                    ui.divider();
                    ui.row(lay().h(56.0), |ui| {
                        let r = Button::new(&t("hotkeys.addLength")).icon("plus").small().show(ui);
                        ui.mark(r.id, "#lengths");
                        if r.clicked { h.lengths.push(SaveLength::default()); changed = true; }
                    });
                }
                ui.divider();
                changed |= one(ui, &mut typing, "toggle", "", &mut h.toggle_buffer);
                ui.divider();
                changed |= one(ui, &mut typing, "mark", &t("hotkeys.markTip"), &mut h.mark);
            });
            group(ui, &t("hotkeys.cardRecording"), |ui| {
                changed |= one(ui, &mut typing, "record", "", &mut h.record);
                ui.divider();
                // Until it gets keys of its own it follows the recording's, with Shift.
                let mut pause = h.effective_pause();
                if one(ui, &mut typing, "pauseRecord", "", &mut pause) {
                    let follows = Hotkeys { pause_record: None, ..h.clone() }.effective_pause();
                    h.pause_record = if !pause.is_empty() && pause == follows { None } else { Some(pause) };
                    changed = true;
                }
            });
            group(ui, &t("hotkeys.cardScreenshot"), |ui| {
                changed |= one(ui, &mut typing, "screenshot", "", &mut h.screenshot);
            });
            ui.row(lay(), |ui| if Button::new(&t("hotkeys.reset")).icon("arrow-counter-clockwise").enabled(ctx.settings.hotkeys != Hotkeys::default()).show(ui).clicked { self.reset = true; });
        });
        let q = (t("hotkeys.reset"), t("hotkeys.resetAsk"), t("hotkeys.resetYes"), t("clips.cancel"));
        if ui.ask(&mut self.reset, Question { title: &q.0, text: &q.1, yes: &q.2, no: &q.3, danger: false }) { ctx.settings.hotkeys = Hotkeys { more: std::mem::take(&mut ctx.settings.hotkeys.more), ..Default::default() }; changed = true; }
        if changed { ctx.saved(); }
        // While a box listens the engine runs none of its keys; it forgets that by itself, so it is told again.
        if typing != self.typing || (typing && ui.time() - self.told > 3.0) { (self.typing, self.told) = (typing, ui.time()); send(ctx, Request::Typing { on: typing }); }
        if typing { ui.repaint_after(1000); }
    }
}
const BOX: f32 = 196.0;

fn row(ui: &mut Ui, title: &str, about: &str, v: &mut String, why: Option<(String, bool)>) -> Response {
    ui.key(title, |ui| {
        let r = ui.setting(title, about, |ui| HotkeyBox::new(v).width(BOX).taken(why.is_some()).show(ui));
        said(ui, why);
        r
    })
}
fn said(ui: &mut Ui, why: Option<(String, bool)>) {
    let Some((words, dead)) = why else { return };
    let c = if dead { ui.theme.danger } else { ui.theme.warning };
    ui.row(lay().gap(7.0).justify(Justify::End).pads(0.0, 0.0, 0.0, 8.0), |ui| { ui.icon("warning", 14.0, c); ui.text(Text::new(words).size(12.0).color(c).lines(2)); });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clashes_are_found() {
        for k in KNOWN { for c in k.1 { assert!(Combo::parse(c).is_some(), "{c}"); } }
        let mut h = Hotkeys { quick: "ctrl+f8".into(), ..Default::default() };
        let replay = Replay { quick_enabled: true, ..Default::default() };
        let look = |h: &Hotkeys, id: &str, taken: &[String]| trouble(id, &h.by_action(&replay), h, taken).map(|t| t.1);
        for k in Hotkeys::default().by_action(&replay) { assert_eq!(look(&h, &k.0, &[]), None, "{}", k.0); }
        h.mark = "Alt+F8".into();
        assert_eq!((look(&h, "mark", &[]), look(&h, "save", &[])), (Some(true), None));
        assert_eq!(look(&h, "save", &["Alt+F8".into()]), Some(false));
        for (k, bad) in [("W", true), ("Alt+F9", true), ("Pad+A", true), ("Pad+LB+RB", false), ("Mouse4", false), ("F13", false), ("Ctrl+W", false), ("", false)] { h.mark = k.into(); assert_eq!(look(&h, "mark", &[]).is_some(), bad, "{k}"); }
    }
}
