//! Playing: the bar under (or over) the picture, and Advanced's tools over the timeline.
use super::names::clock;
use super::state::{EditorState, Job, Tool};
use rune_core::text::t;
use rune_uikit::{Response, Role, Sense, Slider, Text, Toast, Ui, lay, vec2};

fn small(ui: &mut Ui, icon: &str, name: &str) -> Response { ui.icon_toggle(icon, name, 32., false).tip(ui, name) }

/// Time, a picture back, play, a picture on, the picture saved, loudness, the whole screen. Left to right in every language. `room`: how wide its place is.
pub fn bar(ui: &mut Ui, st: &mut EditorState, room: f32) {
    let total = st.p().output();
    ui.ltr(|ui| ui.row(lay().gap(4.), |ui| {
        ui.text(Text::new(clock(st.playhead, true)).size(14.).semi().mono().ltr());
        ui.text(Text::new(format!("/ {}", clock(total, true))).size(12.).mono().muted().ltr());
        ui.space(8.);
        if small(ui, "skip-back", &t("editor.frameBack")).clicked { st.step(-1); st.timeline.follow(); }
        if play(ui, st.playing, 38.).clicked { st.toggle_play(); }
        if small(ui, "skip-forward", &t("editor.frameNext")).clicked { st.step(1); st.timeline.follow(); }
        ui.space(6.);
        rest(ui, st, room);
    }));
}
/// The picture saved, loudness, the whole screen.
fn rest(ui: &mut Ui, st: &mut EditorState, room: f32) {
        if small(ui, "camera", &t("viewer.picture")).clicked { picture(st); }
        let v = st.memory.volume;
        if small(ui, if v > 0. { "speaker-high" } else { "speaker-slash" }, &t(if v > 0. { "viewer.mute" } else { "viewer.unmute" })).clicked { st.memory.volume = if v > 0. { 0. } else { 1. }; }
        // A narrow place has room for the times or for this.
        if room >= 460. { Slider::new(&mut st.memory.volume, 0.0..=1.0).default(1.0).no_bubble().width(78.).show(ui).tip(ui, t("viewer.volume")); }
        if st.memory.volume != v && let Some(p) = &st.player { p.set_volume(st.memory.volume); }
        if small(ui, if st.full { "corners-in" } else { "corners-out" }, &t(if st.full { "viewer.exitFull" } else { "viewer.fullScreen" })).clicked { st.full = !st.full; }
}
/// What else plays, where the big button for it stands alone.
pub fn side(ui: &mut Ui, st: &mut EditorState, room: f32) {
    ui.ltr(|ui| ui.row(lay().gap(4.), |ui| {
        if small(ui, "skip-back", &t("editor.frameBack")).clicked { st.step(-1); st.timeline.follow(); }
        ui.text(Text::new(format!("{} / {}", clock(st.playhead, true), clock(st.p().output(), true))).size(12.).mono().muted().ltr());
        if small(ui, "skip-forward", &t("editor.frameNext")).clicked { st.step(1); st.timeline.follow(); }
        ui.space(6.);
        rest(ui, st, room);
    }));
}
pub fn play(ui: &mut Ui, playing: bool, size: f32) -> Response {
    let name = t(if playing { "viewer.pause" } else { "viewer.play" });
    let (fill, over, ink) = (ui.theme.accent_text, ui.theme.accent_text.mix(ui.theme.accent, 0.35), ui.theme.on_accent);
    let r = ui.canvas(lay().size(size, size), Sense::CLICK | Sense::FOCUS, |p, r| {
        let k = p.anim(r.id.with("h"), r.hovered as u8 as f32, 120.);
        let c = p.rect().center();
        p.circle(c, size / 2. - 1. - if r.down { 0.5 } else { 1. - k }, fill.mix(over, k));
        let b = rune_uikit::Rect::around(vec2(c.x + if playing { 0. } else { 1. }, c.y), size * 0.45, size * 0.45);
        p.icon_as(if playing { "pause" } else { "play" }, b, ink, true);
    });
    ui.name(r.id, &name, Role::Button);
    r.tip(ui, name)
}

/// The picture at the playhead as a file beside the clip.
fn picture(st: &mut EditorState) {
    if st.demo || st.viewer.saving.is_some() { return; }
    let Some(gpu) = st.gpu.clone() else { return };
    let (p, at, clip) = (st.p(), st.playhead, st.clip.clone());
    st.viewer.saving = Some(Job::run(&st.waker, move || {
        let name = format!("{} {}", clip.file_stem()?.to_string_lossy(), clock(at, true).replace(':', "-"));
        let file = (1..1000).map(|n| clip.with_file_name(if n == 1 { format!("{name}.png") } else { format!("{name} ({n}).png") })).find(|f| !f.exists())?;
        let mut s = crate::still::Stills::new(&gpu).ok()?;
        s.save(&p, at, &file).inspect_err(|e| rune_core::warn!("picture: {e}")).ok()?;
        Some(file)
    }));
}
pub fn tick(st: &mut EditorState) {
    let Some(j) = &mut st.viewer.saving else { return };
    match j.take() {
        Some(Some(f)) => { st.viewer.saving = None; st.say(Toast::good(t("editor.savedTitle"))); st.outs.push(super::Out::Saved(f)); }
        Some(None) => { st.viewer.saving = None; st.say(Toast::bad(t("error.generic"))); }
        None => if j.over() { st.viewer.saving = None; },
    }
}

#[derive(Clone, Copy)]
enum Do { Select, Split, Start, End, Delete, Freeze, Reverse, Voice, Mark, Snap }
/// Advanced's tools over the layers, playing in the middle of them, the zoom at the end. `wide`: how wide the row is. Their words stand beside them as far as there is room: all of them, else
/// those of the cutting tools, else none (a tip names every one).
pub fn tools(ui: &mut Ui, st: &mut EditorState, wide: f32) {
    let voice = st.voice.busy();
    let part = |f: fn(&rune_core::edit::Part) -> bool| st.part().is_some_and(|k| f(&k.1));
    // What it does, its icon, its short word, its tip and key, lit, possible. An empty line parts the groups.
    let all = [
        Some((Do::Select, "cursor", "keys.select", "keys.select", "V", st.tool == Tool::Select, true)), None,
        Some((Do::Split, "scissors", "editor.split", "editor.split", "S", false, true)),
        Some((Do::Start, "trim-start", "editor.tool.start", "editor.trimStart", "Q", false, true)),
        Some((Do::End, "trim-end", "editor.tool.end", "editor.trimEnd", "W", false, true)),
        Some((Do::Delete, "trash", "editor.delete", "editor.delete", "Delete", false, st.can_delete())), None,
        Some((Do::Freeze, "snowflake", "editor.part.freeze", "editor.part.freezeTip", "", false, true)),
        Some((Do::Reverse, "rewind", "editor.part.reverse", "editor.part.reverse", "", part(|k| k.reversed), true)), None,
        Some((Do::Voice, if voice { "stop" } else { "microphone" }, "editor.voice.track", "editor.voice.record", "", voice, true)),
        Some((Do::Mark, "flag", "editor.tool.marker", "editor.marker.add", "M", false, true)), None,
        Some((Do::Snap, "magnet", "editor.snap", "editor.snap", "N", st.memory.snap, true)),
    ];
    let main = |d: Do| matches!(d, Do::Split | Do::Start | Do::End | Do::Delete);
    // Playing stands in the very middle where there is room for that, else in a row of its own.
    let one = wide >= 1290.;
    let room = if one { (wide - 400.) / 2. - 12. } else { wide - 24. - 200. };
    let mut takes = |words: fn(Do, bool) -> bool| -> f32 { all.iter().map(|a| a.map_or(13., |a| if words(a.0, main(a.0)) { ui.measure(Text::new(t(a.2)).size(12.5).medium()).x + 45. } else { 38. })).sum() };
    let words: fn(Do, bool) -> bool = [|d: Do, _| !matches!(d, Do::Select), |_, m| m].into_iter().find(|w| takes(*w) <= room).unwrap_or(|_, _| false);
    let line = ui.theme.stroke;
    let mut hit = None;
    if !one { ui.row(lay().h(44.).center(), |ui| bar(ui, st, wide)); }
    ui.row(lay().h(46.).pad_xy(12., 0.).gap(4.), |ui| {
        ui.row(lay().weight(1.).gap(4.), |ui| for a in all {
            let Some((what, icon, short, long, key, on, can)) = a else { ui.space(2.); ui.row(lay().size(1., 18.).bg(line), |_| {}); ui.space(2.); continue };
            let name = t(short);
            let r = ui.key(short, |ui| ui.enabled(can, |ui| if words(what, main(what)) { tool(ui, icon, &name, on) } else { ui.icon_toggle(icon, &name, 34., on) }));
            ui.tip(&r, if key.is_empty() { t(long) } else { format!("{} · {}", t(long), rune_core::text::ltr(key)) });
            if r.clicked { hit = Some(what); }
        });
        if one { bar(ui, st, wide); }
        ui.row(if one { lay().weight(1.) } else { lay().fit_w() }.gap(4.).justify(rune_uikit::Justify::End), |ui| zoom(ui, st));
    });
    match hit {
        None => {}
        Some(Do::Select) => st.use_tool(Tool::Select),
        Some(Do::Split) => st.split(),
        Some(Do::Start) => st.trim(true),
        Some(Do::End) => st.trim(false),
        Some(Do::Delete) => st.delete(false),
        Some(Do::Freeze) => st.freeze(),
        Some(Do::Reverse) => st.reverse(),
        Some(Do::Voice) => super::voice::press(ui, st),
        Some(Do::Mark) => st.mark(),
        Some(Do::Snap) => st.memory.snap = !st.memory.snap,
    }
}
/// A tool with its word beside its icon.
fn tool(ui: &mut Ui, icon: &str, name: &str, on: bool) -> Response {
    let r = ui.sensed_row(lay().fit_w().h(34.).pads(10., 0., 12., 0.).gap(7.).radius(10.).center(), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let (h, k) = (ui.fade(r.id.with("h"), r.hovered), ui.fade(r.id.with("on"), on));
        let (over, lit, ink) = (ui.theme.icon_hover, ui.theme.accent_chosen, ui.theme.text2.mix(ui.theme.text, h.max(k)));
        ui.under(|p| { let b = p.rect(); p.fill(b, 10., rune_uikit::Color::CLEAR.mix(over, h).mix(lit, k)); });
        ui.icon(icon, 17., ink);
        ui.text(Text::new(name).size(12.5).medium().color(ink));
    });
    ui.name(r.id, name, Role::Button);
    r
}
/// Further and nearer on the timeline.
pub fn zoom(ui: &mut Ui, st: &mut EditorState) {
    let tl = std::mem::take(&mut st.timeline);
    let mut k = tl.zoom_step(st);
    st.timeline = tl;
    let was = k;
    let quiet = |ui: &mut Ui, icon: &str| ui.icon_toggle(icon, &t("editor.zoom"), 28., false).clicked;
    if quiet(ui, "magnifying-glass-minus") { st.timeline.zoom_by(0.75); }
    Slider::new(&mut k, 0.0..=1.0).default(0.0).no_bubble().width(120.).show(ui).tip(ui, t("editor.zoom"));
    if k != was { let mut tl = std::mem::take(&mut st.timeline); tl.zoom_to_step(st, k); st.timeline = tl; }
    if quiet(ui, "magnifying-glass-plus") { st.timeline.zoom_by(1.35); }
}
