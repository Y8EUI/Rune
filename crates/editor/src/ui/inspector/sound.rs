//! Loudness: the clip's own tracks (all of it, a part, a stretch), added sounds, videos over the picture.
use super::item::{ease, key_buttons, now_in};
use super::*;

/// A level with its mute: from silence to twice as loud.
fn level(ui: &mut Ui, name: &str, icon: &str, v: &mut f64, muted: Option<&mut bool>, more: impl FnOnce(&mut Ui)) -> Response {
    let Some(m) = muted else { return Slide::new(name, 0., MAX_LEVEL, 1.).icon(icon).with(ui, v, more) };
    // A track has its name over its slider: several stand under each other.
    ui.key(("level", name), |ui| ui.col(lay().pads(0.0, 2.0, 0.0, 2.0), |ui| {
        let (off, quiet) = (*m, ui.theme.text2);
        let mut turned = false;
        ui.row(lay().h(24.0).gap(7.0), |ui| {
            ui.icon(icon, 15.0, quiet);
            ui.text_in(Text::new(name).size(12.0).medium(), lay().grow());
            ui.text(Text::new(if off { "0%".into() } else { parts::percent(*v) }).size(11.0).mono().ltr().muted());
            turned = ui.icon_toggle(if off { "speaker-slash" } else { "speaker-high" }, &t("editor.track.mute"), 24.0, off).clicked;
        });
        let mut r = ui.row(lay().h(26.0).gap(6.0).fade(if off { 0.45 } else { 1.0 }), |ui| {
            let r = ui.row(lay().grow(), |ui| Slider::new(v, 0.0..=MAX_LEVEL).default(1.).show_as(&parts::percent).no_bubble().show(ui));
            more(ui);
            r
        });
        if turned { *m = !off; r.changed = true; r.clicked = true; }
        r
    }))
}
fn cleaning(ui: &mut Ui, now: Clean) -> Option<Clean> {
    head(ui, &t("editor.clean"), false);
    choices(ui, 3, Some(now), &[(Clean::Off, "", t("editor.clean.off")), (Clean::Light, "", t("editor.clean.light")), (Clean::Strong, "", t("editor.clean.strong"))])
}
fn fades(ui: &mut Ui, a: &mut f64, b: &mut f64, most: f64) -> (bool, bool) {
    let most = most.clamp(0.1, 10.);
    let r = Slide::new(&t("editor.fade.in"), 0., most, 0.).show_as(&parts::seconds).show(ui, a);
    let s = Slide::new(&t("editor.fade.out"), 0., most, 0.).show_as(&parts::seconds).show(ui, b);
    (r.changed || s.changed, r.settled() || s.settled())
}
fn track_count(p: &Project) -> usize { p.sources.iter().map(|s| s.own_tracks().len()).max().unwrap_or(0).min(LEVELS) }

/// The whole clip's sound.
pub fn whole(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let n = track_count(&p);
    if n == 0 { return; }
    let mut s = p.sound.clone();
    if head(ui, &t("editor.clipSound"), !s.levels.is_plain()) { s.levels = Levels::default(); st.edit(|p| Project { sound: s, ..p.clone() }); return; }
    let (mut changed, mut settled) = (false, false);
    for i in 0..n {
        let (name, icon) = names::own_track(&p, i);
        let r = ui.key(i, |ui| level(ui, &name, icon, &mut s.levels.level[i], Some(&mut s.levels.muted[i]), |_| {}));
        changed |= r.changed;
        settled |= r.settled();
    }
    if n == 1 && let Some(c) = cleaning(ui, s.clean[0]) { s.clean[0] = c; (changed, settled) = (true, true); }
    if advanced(st) || n == 1 {
        ui.space(4.0);
        let r = switch(ui, &t("editor.even"), &t("editor.even.tip"), &mut s.even);
        let f = fades(ui, &mut s.fade_in, &mut s.fade_out, p.output() / 2.);
        changed |= r.changed || f.0;
        settled |= r.changed || f.1;
    }
    if changed { st.amend("sound", |p| Project { sound: s, ..p.clone() }); }
    if settled { st.settle(); }
}

/// The chosen parts' own sound, then the whole clip's.
pub fn parts(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let n = track_count(&p);
    let Some((_, k)) = st.part() else { return whole(ui, st) };
    if n == 0 { return hint(ui, &t("editor.sound.none")); }
    if k.detached {
        hint(ui, &t("editor.sound.isOff"));
    } else {
        if head(ui, &t("editor.partSound"), !k.levels.is_plain()) { st.change_parts("part-sound", |k| k.levels = Levels::default()); st.settle(); }
        for i in 0..n {
            let (name, icon) = names::own_track(&p, i);
            let (mut v, mut off) = (k.levels.level[i], k.levels.muted[i]);
            let r = ui.key(i, |ui| level(ui, &name, icon, &mut v, Some(&mut off), |_| {}));
            if r.changed { st.change_parts("part-sound", |k| (k.levels.level[i], k.levels.muted[i]) = (v, off)); }
            if r.settled() { st.settle(); }
        }
    }
    let parts = st.chosen.parts.clone();
    if k.detached { if wide_button(ui, "link", &t("editor.sound.attach"), false).clicked { st.edit(|p| p.attach_sound(&parts)); } }
    else if k.speed == 1. && !k.reversed && k.hold == 0. && wide_button(ui, "waveform", &t("editor.sound.detach"), false).tip(ui, t("editor.sound.detach.tip")).clicked { st.edit(|p| p.detach_sound(&parts)); }
    ui.space(8.0);
    ui.divider();
    whole(ui, st);
}

/// One of the clip's tracks, or added sounds.
pub fn track(ui: &mut Ui, st: &mut EditorState) {
    if let Some((n, at)) = st.chosen.track { return own(ui, st, n, at); }
    let items = st.items();
    let Some(first) = items.iter().find(|i| i.is_sound()).cloned() else { return };
    let Some(s) = first.sound().cloned() else { return };
    let one = items.len() == 1;
    if head(ui, &t("editor.track.level"), s.level != 1. || first.has_volume_keys()) { st.change_items("level", |i| { i.keys.retain(|k| k.prop != Prop::Volume); if let What::Sound(s) = &mut i.what { s.level = 1. } }); st.settle(); }
    let mut v = first.volume_at(now_in(st, &first));
    let r = level(ui, &t("editor.track.level"), "speaker-high", &mut v, None, |ui| if one { key_buttons(ui, st, &first, Prop::Volume) });
    if r.changed { set_volume(st, v); }
    if r.settled() { st.settle(); }
    if one { ease(ui, st, &first); }
    head(ui, &t("editor.fades"), false);
    let (mut a, mut b) = (s.fade_in, s.fade_out);
    let f = fades(ui, &mut a, &mut b, first.length());
    if f.0 { st.change_items("fade", |i| *i = i.faded(a, b)); }
    if f.1 { st.settle(); }
    if let Some(c) = cleaning(ui, s.clean) { st.change_items("clean", |i| if let What::Sound(s) = &mut i.what { s.clean = c }); st.settle(); }
}
/// A key at the playhead where the volume has some, else the level itself.
fn set_volume(st: &mut EditorState, v: f64) {
    let (playhead, source) = (st.playhead, st.source());
    st.change_items("volume", |i| { let now = if i.is_sound() { playhead } else { source }; *i = i.with_pose(Prop::Volume, v, 0., now); });
}
fn own(ui: &mut Ui, st: &mut EditorState, n: usize, at: Option<f64>) {
    let p = st.p();
    let i = n.min(LEVELS - 1);
    if let Some(at) = at {
        let (a, b) = p.track_piece(n, at);
        let now = p.piece_level(n, at);
        if head(ui, &t("editor.sound.piece"), now != 1.) { st.edit(|p| p.with_piece_level(n, at, 1.)); }
        hint(ui, &span(p.to_output(a), p.to_output(b)));
        let mut v = now;
        let r = level(ui, &t("editor.sound.piece"), "scissors", &mut v, None, |_| {});
        if r.changed { st.amend("piece", |p| p.with_piece_level(n, at, v)); }
        if r.settled() { st.settle(); }
    }
    let mut s = p.sound.clone();
    let (name, icon) = names::own_track(&p, n);
    if head(ui, &t("editor.sound.wholeTrack"), s.levels.level[i] != 1. || s.levels.muted[i]) { (s.levels.level[i], s.levels.muted[i]) = (1., false); st.edit(|p| Project { sound: s, ..p.clone() }); return; }
    let r = level(ui, &name, icon, &mut s.levels.level[i], Some(&mut s.levels.muted[i]), |_| {});
    let clean = cleaning(ui, s.clean[i]);
    if let Some(c) = clean { s.clean[i] = c; }
    let even = switch(ui, &t("editor.even"), &t("editor.even.tip"), &mut s.even);
    if r.changed || clean.is_some() || even.changed { st.amend("track", |p| Project { sound: s, ..p.clone() }); }
    if r.settled() || clean.is_some() || even.changed { st.settle(); }
}

/// The sound of videos over the picture.
pub fn over(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(first) = items.iter().find(|i| i.video().is_some_and(|v| v.has_sound)).cloned() else { return };
    let Some(v) = first.video().cloned() else { return };
    let one = items.len() == 1;
    if head(ui, &t("editor.tab.sound"), v.level != 1. || v.muted || first.has_volume_keys()) { st.change_items("level", |i| { i.keys.retain(|k| k.prop != Prop::Volume); if let What::Video(v) = &mut i.what { (v.level, v.muted) = (1., false) } }); st.settle(); }
    let (mut l, mut off) = (first.volume_at(now_in(st, &first)), v.muted);
    let was = off;
    let r = level(ui, &t("editor.track.level"), "speaker-high", &mut l, Some(&mut off), |ui| if one { key_buttons(ui, st, &first, Prop::Volume) });
    if off != was { st.change_items("mute", |i| if let What::Video(v) = &mut i.what { v.muted = off }); } else if r.changed { set_volume(st, l); }
    if r.settled() { st.settle(); }
    let (mut a, mut b) = (v.fade_in, v.fade_out);
    let f = fades(ui, &mut a, &mut b, first.length());
    if f.0 { st.change_items("fade", |i| *i = i.faded(a, b)); }
    if f.1 { st.settle(); }
}
