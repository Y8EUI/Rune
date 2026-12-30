//! What lies over the picture: place, size, turn, opacity and their keys, how it blends, what is cut out of it; colours and transitions.
use super::*;
use crate::ui::library::{look_tiles, transition_tiles, cut_at};

/// Seconds after the item's start at the playhead, which its keys are at.
pub fn now_in(st: &EditorState, i: &Item) -> f64 { lim(if i.is_sound() { st.playhead } else { st.source() } - i.start, 0., i.length()) }
/// A value's keys for the one chosen item: the diamond and the ways to the next ones.
pub fn key_buttons(ui: &mut Ui, st: &mut EditorState, i: &Item, prop: Prop) {
    if st.is_picture() { return; }
    let at = now_in(st, i);
    let near = i.key_near(prop, at).copied();
    let mine: Vec<f64> = i.keys.iter().filter(|k| k.prop == prop).map(|k| k.at).collect();
    let before = mine.iter().rev().find(|k| **k < at - KEY_NEAR).copied();
    let after = mine.iter().find(|k| **k > at + KEY_NEAR).copied();
    let go = |st: &mut EditorState, k: Option<f64>| if let Some(k) = k { let p = st.p(); let to = if i.is_sound() { i.start + k } else { p.to_output(i.start + k) }; st.seek(to); };
    match parts::keys(ui, near.is_some(), before.is_some(), after.is_some(), !mine.is_empty()) {
        parts::KeyAct::None => {}
        parts::KeyAct::Back => go(st, before),
        parts::KeyAct::Next => go(st, after),
        parts::KeyAct::Toggle => {
            let pose = i.own_pose_at(i.start + at);
            let next = match near {
                // The last one gone, the value stays as it was there.
                Some(k) => { let n = i.without_key(prop, k.at); if n.keys.iter().all(|x| x.prop != prop) { n.with_pose(prop, k.a, k.b, i.start + k.at) } else { n } }
                None => { let (a, b) = match prop { Prop::Position => (pose.dx, pose.dy), Prop::Scale => (pose.scale, 0.), Prop::Rotation => (pose.rotation, 0.), Prop::Opacity => (pose.opacity, 0.), Prop::Volume => (i.volume_at(at), 0.) }; i.with_key(Key { at, prop, a, b, ease: Ease::Smooth }) }
            };
            st.edit(|p| p.changed(i.id, |x| *x = next));
        }
    }
}
fn set(st: &mut EditorState, prop: Prop, v: f64) {
    let source = st.source();
    st.change_items(&format!("pose:{prop:?}"), |i| if poses(i) { *i = i.with_pose(prop, v, 0., source); });
}

pub fn transform(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(first) = items.iter().find(|i| i.bounds().is_some()).cloned() else { return };
    let (p, source, one) = (st.p(), st.source(), items.len() == 1);
    let frame = { let s = p.size(); (s.0 as f64, s.1 as f64) };
    let posed = items.iter().any(|i| poses(i));
    let moved = |i: &Item| i.scale != 1. || i.rotation != 0. || i.opacity != 1. || i.keys.iter().any(|k| k.prop != Prop::Volume);
    if head(ui, &t("editor.transform"), items.iter().any(|i| moved(i))) {
        st.change_items("pose", |i| { (i.scale, i.rotation, i.opacity) = (1., 0., 1.); i.keys.retain(|k| k.prop == Prop::Volume); });
        st.settle();
    }
    if one && let Some(b) = first.bounds() {
        let pose = if poses(&first) { first.own_pose_at(source) } else { Pose::REST };
        let (mut x, mut y) = ((b.middle().x + pose.dx) * frame.0, (b.middle().y + pose.dy) * frame.1);
        let (mut w, mut h) = (b.w * frame.0, b.h * frame.1);
        let (cx, cy) = (x, y);
        let r = ui.key("xy", |ui| ui.row(lay().h(34.0).gap(6.0), |ui| {
            let a = ui.row(lay().grow(), |ui| { let w = wide(ui); NumberField::new(&mut x, -frame.0..=frame.0 * 2.).label("X").width(w).show(ui) });
            let b = ui.row(lay().grow(), |ui| { let w = wide(ui); NumberField::new(&mut y, -frame.1..=frame.1 * 2.).label("Y").width(w).show(ui) });
            if poses(&first) { key_buttons(ui, st, &first, Prop::Position); }
            (a, b)
        }));
        if r.0.changed || r.1.changed {
            let (dx, dy) = ((x - cx) / frame.0, (y - cy) / frame.1);
            let keyed = first.keys.iter().any(|k| k.prop == Prop::Position);
            st.change_items("place", |i| *i = if keyed { i.with_pose(Prop::Position, pose.dx + dx, pose.dy + dy, source) } else { i.moved(dx, dy) });
        }
        let (ow, oh, words) = (w, h, first.text().is_some());
        let s = ui.key("wh", |ui| ui.row(lay().h(34.0).gap(6.0), |ui| {
            let a = ui.row(lay().grow(), |ui| { let k = wide(ui); ui.enabled(ow > 0., |ui| NumberField::new(&mut w, 1.0..=frame.0).label(&t("editor.width.short")).width(k).show(ui)) });
            let b = ui.row(lay().grow(), |ui| { let k = wide(ui); ui.enabled(oh > 0., |ui| NumberField::new(&mut h, 1.0..=frame.1).label(&t("editor.height.short")).width(k).show(ui)) });
            if poses(&first) && !st.is_picture() { ui.space(if first.keys.iter().any(|k| k.prop == Prop::Position) { 46.0 } else { 18.0 }); }
            (a, b)
        }));
        if s.0.changed || s.1.changed {
            // Letters grow as one: their box keeps its shape.
            if words && ow > 0. && oh > 0. { if s.0.changed { h = oh * w / ow } else { w = ow * h / oh } }
            let (w, h) = (lim(w / frame.0, MIN_SIDE.min(b.w), 1.), lim(h / frame.1, MIN_SIDE.min(b.h), 1.));
            let to = Rect::new(lim(b.middle().x - w / 2., 0., 1. - w), lim(b.middle().y - h / 2., 0., 1. - h), w, h);
            st.change_items("size", |i| *i = i.with_bounds(to));
        }
        if r.0.settled() || r.1.settled() || s.0.settled() || s.1.settled() { st.settle(); }
    }
    if !posed { return; }
    let lead = if poses(&first) { first.clone() } else { items.iter().find(|i| poses(i)).cloned().unwrap_or(first) };
    let pose = lead.own_pose_at(source);
    let show = |k: f64| parts::percent(k.exp2());
    let mut k = pose.scale.max(0.05).log2();
    let r = Slide::new(&t("editor.scale"), -3., 3., 0.).show_as(&show).with(ui, &mut k, |ui| if one { key_buttons(ui, st, &lead, Prop::Scale) });
    if r.changed { set(st, Prop::Scale, k.exp2()); }
    let mut a = pose.rotation;
    let s = Slide::new(&t("editor.rotation"), -180., 180., 0.).both_ways().show_as(&|v| format!("{}°", v.round())).with(ui, &mut a, |ui| if one { key_buttons(ui, st, &lead, Prop::Rotation) });
    if s.changed { set(st, Prop::Rotation, a.round()); }
    let mut o = pose.opacity;
    let q = Slide::new(&t("editor.opacity"), 0., 1., 1.).with(ui, &mut o, |ui| if one { key_buttons(ui, st, &lead, Prop::Opacity) });
    if q.changed { set(st, Prop::Opacity, o); }
    if r.settled() || s.settled() || q.settled() { st.settle(); }
    if one { ease(ui, st, &lead); }
}
/// The room a number may take in its place.
fn wide(ui: &mut Ui) -> f32 { let id = ui.id(); let w = ui.rect_of(id).map_or(84.0, |r| r.w); ui.canvas_id(id, lay().over(), Sense::NONE, |_, _| {}); w.max(40.0) }

/// How the values go on from the key before the playhead.
pub fn ease(ui: &mut Ui, st: &mut EditorState, i: &Item) {
    let at = now_in(st, i);
    const PROPS: [Prop; 5] = [Prop::Position, Prop::Scale, Prop::Rotation, Prop::Opacity, Prop::Volume];
    let Some(now) = PROPS.iter().filter_map(|p| i.key_before(*p, at)).max_by(|a, b| a.at.total_cmp(&b.at)).map(|k| k.ease) else { return };
    head(ui, &t("editor.ease"), false);
    let mut to = None;
    ui.ltr(|ui| ui.grid(4, lay().gap(6.0), |ui| for (e, key) in [(Ease::Linear, "linear"), (Ease::Smooth, "smooth"), (Ease::In, "in"), (Ease::Out, "out")] {
        let (fill, over, lit, quiet, accent) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen, ui.theme.text2, ui.theme.accent_text);
        let r = ui.key(key, |ui| ui.canvas(lay().h(40.0).wide().radius(10.0), Sense::CLICK | Sense::FOCUS, |p, r| {
            let b = p.rect();
            p.fill(b, 10.0, if e == now { lit } else if r.hovered { over } else { fill });
            let q = Area::around(b.center(), 26.0, 18.0);
            let points: Vec<Vec2> = (0..=16).map(|n| { let u = n as f64 / 16.; vec2(q.x + q.w * u as f32, q.bottom() - q.h * e.at(u) as f32) }).collect();
            parts::curve(p, &points, 2.0, if e == now { accent } else { quiet });
        }));
        let name = t(&format!("editor.ease.{key}"));
        ui.name(r.id, &name, Role::Choice);
        ui.tip(&r, name);
        if r.clicked { to = Some(e); }
    }));
    if let Some(e) = to {
        let mut next = i.clone();
        for p in PROPS { if let Some(k) = i.key_before(p, at).copied() { next = next.with_key(Key { ease: e, ..k }); } }
        st.edit(|p| p.changed(i.id, |x| *x = next));
    }
}

pub fn blend(ui: &mut Ui, st: &mut EditorState) {
    // A picture's file is drawn as the window draws it: nothing mixes there.
    if st.is_picture() { return; }
    let Some(first) = st.items().into_iter().find(|i| poses(i)) else { return };
    if head(ui, &t("editor.blend"), first.blend != Blend::Normal) { st.change_items("blend", |i| i.blend = Blend::Normal); st.settle(); }
    let all = [(Blend::Normal, "normal"), (Blend::Screen, "screen"), (Blend::Multiply, "multiply"), (Blend::Add, "add"), (Blend::Overlay, "overlay")].map(|(b, k)| (b, "", t(&format!("editor.blend.{k}"))));
    if let Some(b) = choices(ui, 3, Some(first.blend), &all) { st.change_items("blend", |i| if poses(i) { i.blend = b }); st.settle(); }
}

fn cut(i: &Item) -> Option<&Cut> { match &i.what { What::Image(x) => Some(&x.cut), What::Video(x) => Some(&x.cut), _ => None } }
fn cut_mut(i: &mut Item) -> Option<&mut Cut> { match &mut i.what { What::Image(x) => Some(&mut x.cut), What::Video(x) => Some(&mut x.cut), _ => None } }
pub fn change_cut(st: &mut EditorState, tag: &str, f: impl Fn(&mut Cut)) { st.change_items(tag, |i| if let Some(c) = cut_mut(i) { f(c) }); }

pub fn chroma(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(key) = items.first().and_then(|i| cut(i)).map(|c| c.key.clone()) else { return };
    let mut on = key.is_some();
    ui.space(6.0);
    if switch(ui, &t("editor.chroma"), &t("editor.chroma.tip"), &mut on).changed {
        change_cut(st, "chroma", |c| c.key = on.then(ColourKey::default));
        st.settle();
        if !on && st.tool == Tool::Chroma { st.use_tool(Tool::Select); }
    }
    let Some(k) = key.filter(|_| on) else { return };
    ui.row(lay().gap(8.0).h(36.0), |ui| {
        let c = Color::parse(&k.color).unwrap_or(Color::rgb(0x00FF00));
        let line = ui.theme.stroke_strong;
        ui.canvas(lay().size(30.0, 30.0), Sense::NONE, |p, _| { let b = p.rect(); p.circle(b.center(), 14.0, c); p.ring(b.center(), 14.5, 1.0, line); });
        ui.row(lay().grow(), |ui| if wide_button(ui, "eyedropper", &t("editor.chroma.pick"), st.tool == Tool::Chroma).clicked { st.use_tool(Tool::Chroma); });
    });
    let (mut a, mut b) = (k.tolerance, k.softness);
    let r = Slide::new(&t("editor.chroma.tolerance"), 0., 1., 0.3).show(ui, &mut a);
    let s = Slide::new(&t("editor.chroma.softness"), 0., 1., 0.1).show(ui, &mut b);
    if r.changed || s.changed { change_cut(st, "chroma", |c| if let Some(k) = &mut c.key { (k.tolerance, k.softness) = (a, b) }); }
    if r.settled() || s.settled() { st.settle(); }
}
pub fn mask(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(c) = items.first().and_then(|i| cut(i)).cloned() else { return };
    if head(ui, &t("editor.mask"), c.mask != Mask::None) { change_cut(st, "mask", |c| (c.mask, c.feather) = (Mask::None, 0.)); st.settle(); }
    if let Some(m) = choices(ui, 3, Some(c.mask), &[(Mask::None, "x", t("editor.mask.none")), (Mask::Rounded, "square", t("editor.mask.rounded")), (Mask::Circle, "circle", t("editor.ellipse"))]) { change_cut(st, "mask", |c| c.mask = m); st.settle(); }
    if c.mask == Mask::None { return; }
    let mut f = c.feather;
    let r = Slide::new(&t("editor.mask.feather"), 0., 1., 0.).show(ui, &mut f);
    if r.changed { change_cut(st, "feather", |c| c.feather = f); }
    if r.settled() { st.settle(); }
}

pub fn effect(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(e) = items.iter().find_map(|i| i.effect().copied()) else { return };
    let change = |st: &mut EditorState, tag: &str, f: &dyn Fn(&mut Effect)| st.change_items(tag, |i| if let What::Effect(e) = &mut i.what { f(e) });
    if head(ui, &t("editor.kind"), e.strength != 1. || e.speed != 1.) { change(st, "effect", &|e| (e.strength, e.speed) = (1., 1.)); st.settle(); }
    let mut kind = items.iter().all(|i| i.effect().is_some_and(|x| x.kind == e.kind)).then_some(e.kind);
    let all: Vec<(Option<EffectKind>, String)> = EffectKind::ALL.map(|k| (Some(k), names::effect(k))).into();
    if Dropdown::new(&mut kind, &all).hint(&t("editor.speed.varies")).show(ui).changed && let Some(k) = kind { change(st, "kind", &|e| e.kind = k); st.settle(); }
    let (mut s, mut v) = (e.strength, e.speed);
    let r = Slide::new(&t("editor.strength"), 0., 2., 1.).show(ui, &mut s);
    if r.changed { change(st, "strength", &|e| e.strength = s); }
    // The others stand still or have one speed of their own.
    if items.iter().all(|i| i.effect().is_some_and(|x| matches!(x.kind, EffectKind::Shake | EffectKind::Glitch))) {
        let q = parts::speed_slide(ui, &t("editor.speed"), &mut v);
        if q.changed { change(st, "speed", &|e| e.speed = v); }
        if q.settled() { st.settle(); }
    }
    if r.settled() { st.settle(); }
    hint(ui, &t("editor.hint.effect"));
}

pub fn color_of(i: &Item) -> Option<&str> { match &i.what { What::Text(x) => Some(&x.color), What::Stroke(x) => Some(&x.color), What::Shape(x) => Some(&x.color), _ => None } }
pub fn mixed_colour(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let mut all: Vec<&str> = items.iter().filter_map(|i| color_of(i)).collect();
    if all.is_empty() { return; }
    head(ui, &t("editor.color"), false);
    all.dedup();
    let now = if let [one] = all[..] { one.to_string() } else { String::new() };
    let late = st.memory.recent_colors.clone();
    if let Some((hex, done)) = parts::colours(ui, &now, &late) {
        st.change_items("color", |i| match &mut i.what { What::Text(x) => x.color = hex.clone(), What::Stroke(x) => x.color = hex.clone(), What::Shape(x) => x.color = hex.clone(), _ => {} });
        if done { st.used_color(&hex); st.settle(); }
    }
}

// ---------------------------------------------------------------- colours and cuts of the clip itself

/// The looks and the colour sliders: looks for the chosen parts, else for the whole clip; the sliders for all of it.
pub fn colour_group(ui: &mut Ui, st: &mut EditorState) {
    let (p, part) = (st.p(), st.part());
    let own = part.as_ref().and_then(|(_, k)| k.look.map(|l| (l, k.look_strength)));
    let (look, strength) = own.unwrap_or((p.look, p.look_strength));
    head(ui, &t("editor.look"), false);
    if let Some(l) = look_tiles(ui, st, Some(look)) { library::press(st, library::Drag::Look(l)); }
    if look != Look::None {
        let mut s = strength;
        let r = Slide::new(&t("editor.strength"), 0., 1., 1.).show(ui, &mut s);
        if r.changed {
            if part.is_some() { st.change_parts("look-strength", |k| (k.look, k.look_strength) = (Some(k.look.unwrap_or(look)), s)); } else { st.amend("look-strength", |p| { let mut p = p.clone(); p.look_strength = s; p }); }
        }
        if r.settled() { st.settle(); }
        if part.is_some() && p.parts.len() > 1 && wide_button(ui, "check-square", &t("editor.look.all"), false).clicked { let s = strength; st.edit(|p| { let mut p = p.with_look(look); p.look_strength = s; p }); }
    }
    let title = if p.parts.len() > 1 { "editor.colours.allParts" } else { "editor.colours" };
    if head(ui, &t(title), !p.adjust.is_plain()) { st.edit(|p| { let mut p = p.clone(); p.adjust = Adjust::default(); p }); }
    let mut a = p.adjust;
    let (mut changed, mut settled) = (false, false);
    let mut one = |ui: &mut Ui, key: &str, v: &mut f64| { let r = Slide::new(&t(key), -1., 1., 0.).both_ways().show(ui, v); changed |= r.changed; settled |= r.settled(); };
    one(ui, "editor.brightness", &mut a.brightness);
    one(ui, "editor.contrast", &mut a.contrast);
    one(ui, "editor.saturation", &mut a.saturation);
    one(ui, "editor.temperature", &mut a.temperature);
    one(ui, "editor.tint", &mut a.tint);
    one(ui, "editor.highlights", &mut a.highlights);
    one(ui, "editor.shadows", &mut a.shadows);
    one(ui, "editor.sharpness", &mut a.sharpness);
    if changed { st.amend("adjust", |p| { let mut p = p.clone(); p.adjust = a; p }); }
    if settled { st.settle(); }
}

pub fn transition_group(ui: &mut Ui, st: &mut EditorState) {
    let Some(m) = cut_at(st) else { return ui.notice(ToastKind::Info, &t("editor.transition.noCuts")) };
    let p = st.p();
    if let Some(k) = transition_tiles(ui, st, Some(m.kind)) { let at = m.at; library::drop(st, library::Drag::Transition(k), at, None); }
    ui.space(4.0);
    if m.kind != Transition::None {
        let mut s = p.parts[m.part].transition_seconds;
        let r = Slide::new(&t("editor.transition.seconds"), 0.1, 3., 0.6).show_as(&parts::seconds).show(ui, &mut s);
        if r.changed { st.amend("transition", |p| p.with_parts(&[m.part], |k| k.transition_seconds = s)); }
        if r.settled() { st.settle(); }
    }
    if p.parts.len() > 2 && wide_button(ui, "check-square", &t("editor.transition.all"), false).clicked {
        let (k, s) = (m.kind, p.parts[m.part].transition_seconds);
        st.edit(|p| { let all: Vec<usize> = (0..p.parts.len().saturating_sub(1)).collect(); p.with_parts(&all, |x| (x.transition, x.transition_seconds) = (k, s)) });
    }
}
/// The colour picked from the picture is the one that goes.
pub fn change_key(st: &mut EditorState, hex: &str) { change_cut(st, "chroma", |c| c.key.get_or_insert_with(ColourKey::default).color = hex.into()); st.settle(); }
