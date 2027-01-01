//! Texts and captions: words, font, style, colours, size, how they stand and how they come and go.
use super::*;
use crate::ui::library::{font_picture, style_picture, texts::STYLES};
use rune_core::edit::{Rect, Text, TextAlign};
use rune_core::text::language;
use rune_uikit::{Rect as Area, Text as Words};

/// The chosen texts changed; a new size, font or words fit their boxes to the letters again.
pub fn restyle(st: &mut EditorState, tag: &str, f: impl Fn(&mut Text)) {
    let p = st.p();
    let mut next = (*p).clone();
    for i in st.items() {
        let What::Text(old) = &i.what else { continue };
        if p.is_locked(&i) { continue; }
        let mut new = old.clone();
        f(&mut new);
        if new == *old { continue; }
        text_edit::refit(st, &mut new, old);
        next = next.changed(i.id, |i| i.what = What::Text(new));
    }
    st.amend(&format!("text:{tag}"), |_| next);
}

pub fn words(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(first) = items.first().and_then(|i| i.text().cloned()) else { return };
    let caption = captions_only(&items);
    if items.len() == 1 {
        let mut s = first.text.clone();
        let r = TextField::new(&mut s).rows(2, 6).hint(&t("editor.text.hint")).show(ui);
        if r.changed { restyle(st, "words", |x| x.text = s.clone()); }
        if r.entered || (!r.focused && *ui.state::<bool>(r.id.with("was"))) { st.settle(); }
        *ui.state::<bool>(r.id.with("was")) = r.focused;
        if caption {
            let all: Vec<Id> = st.p().items.iter().filter(|i| i.text().is_some_and(|x| x.group == first.group)).map(|i| i.id).collect();
            if all.len() > 1 && wide_button(ui, "closed-captioning", &tf("editor.captions.chooseAll", &[&all.len().to_string()]), false).clicked { st.choose_items(all); }
        }
    }
    let same = |f: fn(&Text) -> String| items.iter().filter_map(|i| i.text()).all(|x| f(x) == f(&first));

    head(ui, &t("editor.font"), false);
    fonts(ui, st, &first.font, same(|x| x.font.clone()));
    head(ui, &t("editor.style"), false);
    let one_style = same(|x| format!("{:?}", x.style));
    let mut style = None;
    ui.grid(4, lay().gaps(6.0, 6.0), |ui| for (s, key) in STYLES {
        let name = t(&format!("editor.effect.{key}"));
        let small = (10.0 * 58.0 / ui.measure(Words::new(name.as_str()).size(10.0)).x.max(1.0)).clamp(8.5, 10.0);
        let on = one_style && first.style == s;
        let (fill, over, lit, tile) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen, ui.theme.tile);
        let (ink, quiet, line) = (ui.theme.text, ui.theme.text2, ui.theme.accent);
        let i = style_picture(ui, s, &first.font, &first.color, first.second.as_deref().filter(|_| first.style == s), 52.0, 32.0);
        let r = ui.key(key, |ui| ui.sensed_col(lay().radius(11.0).pads(4.0, 4.0, 4.0, 4.0).gap(2.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered);
            ui.under(|p| { let b = p.rect(); p.fill(b, 11.0, if on { lit } else { fill.mix(over, h) }); if on { p.stroke(b, 11.0, 1.5, line); } });
            ui.canvas(lay().h(32.0).wide().radius(8.0), Sense::NONE, |p, _| { let b = p.rect(); p.fill(b, 8.0, tile); if let Some(i) = &i { p.image(i, b.fit(i.aspect(), false), 0.0, 1.0); } });
            ui.text(Words::new(name.as_str()).size(small).lines(2).color(if on { ink } else { quiet }).center());
        }));
        ui.name(r.id, &name, Role::Choice);
        ui.tip(&r, name);
        if r.clicked { style = Some(s); }
    });
    if let Some(s) = style { restyle(st, "style", |x| { if x.style != s { x.second = None; } x.style = s; }); st.memory.brush.text_style = s; st.settle(); }

    head(ui, &t("editor.color"), false);
    let late = st.memory.recent_colors.clone();
    let now = if same(|x| x.color.to_uppercase()) { first.color.clone() } else { String::new() };
    if let Some((hex, done)) = ui.key("own", |ui| parts::colours(ui, &now, &late)) {
        restyle(st, "color", |x| x.color = hex.clone());
        st.memory.brush.text_color = hex.clone();
        if done { st.used_color(&hex); st.settle(); }
    }
    let part = match first.style { TextStyle::Band | TextStyle::Tag | TextStyle::Box | TextStyle::Pill => "editor.second.box", TextStyle::Edge | TextStyle::Outline => "editor.second.outline", TextStyle::Lift | TextStyle::Shadow => "editor.second.shadow", TextStyle::Follow | TextStyle::Words => "editor.second.word", _ => "" };
    if one_style && !part.is_empty() {
        if head(ui, &t(part), first.second.is_some()) { restyle(st, "second", |x| x.second = None); st.settle(); }
        let now = first.second.clone().unwrap_or_default();
        if let Some((hex, done)) = ui.key("second", |ui| parts::colours(ui, &now, &late)) { restyle(st, "second", |x| x.second = Some(hex.clone())); if done { st.used_color(&hex); st.settle(); } }
    }
    let mut size = first.size;
    ui.space(4.0);
    let show = |v: f64| format!("{}", (v * 1000.).round() / 10.);
    let r = Slide::new(&t("editor.size"), 0.02, 0.3, 0.08).show_as(&show).show(ui, &mut size);
    if r.changed { restyle(st, "size", |x| x.size = size); st.memory.brush.text_size = size; }
    if r.settled() { st.settle(); }
    parts::named(ui, &t("editor.align"), |ui| {
        ui.spacer();
        for (a, key) in [(TextAlign::Start, "start"), (TextAlign::Center, "center"), (TextAlign::End, "end")] {
            let on = first.align == a;
            let rtl = first.rtl();
            let (fill, over, lit, quiet, accent) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen, ui.theme.text2, ui.theme.accent_text);
            // Drawn as the letters stand: a right-to-left text starts at the right in every window.
            let r = ui.key(key, |ui| ui.canvas(lay().size(40.0, 30.0).radius(9.0), Sense::CLICK | Sense::FOCUS, |p, r| {
                let b = p.rect();
                p.fill(b, 9.0, if on { lit } else if r.hovered { over } else { fill });
                let left = match a { TextAlign::Center => 0.5, TextAlign::Start => if rtl { 1.0 } else { 0.0 }, TextAlign::End => if rtl { 0.0 } else { 1.0 } };
                for (n, w) in [18.0, 11.0, 15.0].into_iter().enumerate() { p.fill(rect(11.0 + (18.0 - w) * left, 9.0 + n as f32 * 5.0, w, 1.8), 0.9, if on { accent } else { quiet }); }
            }));
            let name = t(&format!("editor.align.{key}"));
            ui.name(r.id, &name, Role::Choice);
            ui.tip(&r, name);
            if r.clicked { restyle(st, "align", |x| x.align = a); st.settle(); }
        }
    });
}

/// The font: a button that shows it, over a list where each is written in itself.
fn fonts(ui: &mut Ui, st: &mut EditorState, now: &str, same: bool) {
    let id = Name::new("editor-fonts");
    let mut open = *ui.state::<bool>(id);
    let f = font_of(now);
    let (field, over, line, strong) = (ui.theme.field, ui.theme.field_hover, ui.theme.stroke_strong, ui.theme.control_stroke);
    let r = ui.sensed_row(lay().h(38.0).radius(19.0).pads(14.0, 0.0, 12.0, 0.0).gap(8.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let h = ui.fade(r.id.with("h"), r.hovered);
        ui.under(|p| { let b = p.rect(); p.fill(b, 19.0, field.mix(over, h)); p.stroke(b, 19.0, 1.0, line.mix(strong, h)); });
        let (ink, quiet) = (ui.theme.text, ui.theme.text2);
        if same { let i = font_picture(ui, f, f.family, ink, 150.0, 32.0); ui.canvas(lay().size(150.0, 32.0), Sense::NONE, |p, _| if let Some(i) = &i { let b = p.rect(); p.image(i, b, 0.0, 1.0); }); ui.spacer(); }
        else { ui.text_in(Words::new(t("editor.speed.varies")).muted(), lay().grow()); }
        ui.icon("caret-down", 14.0, quiet);
    });
    ui.name(r.id, f.family, Role::Button);
    if r.clicked { open = !open; }
    let mut picked = None;
    ui.popup(&r, &mut open, PopupOptions { match_width: true, ..Default::default() }, |ui| ui.scroll(lay().h(330.0).gap(2.0), |ui| {
        let (ink, accent, over, quiet) = (ui.theme.text, ui.theme.accent_text, ui.theme.ghost_hover, ui.theme.text2);
        for x in fonts_for(language()) {
            let on = same && x.key == f.key;
            let r = ui.key(x.key, |ui| ui.sensed_row(lay().h(38.0).radius(10.0).pad_xy(10.0, 0.0).gap(8.0), Sense::CLICK, |ui, r| {
                if r.hovered { ui.under(|p| { let b = p.rect(); p.fill(b, 10.0, over); }); }
                let i = font_picture(ui, x, x.family, if on { accent } else { ink }, 128.0, 34.0);
                ui.canvas(lay().size(128.0, 34.0), Sense::NONE, |p, _| if let Some(i) = &i { let b = p.rect(); p.image(i, b, 0.0, 1.0); });
                ui.spacer();
                if !x.latin { ui.text(Words::new("أب").size(11.0).color(quiet)); }
                if on { ui.icon("check", 15.0, accent); }
            }));
            ui.name(r.id, x.family, Role::Choice);
            if r.clicked { picked = Some(x.key); }
        }
    }));
    if let Some(k) = picked { open = false; restyle(st, "font", |x| x.font = k.into()); st.memory.brush.text_font = k.into(); st.settle(); }
    *ui.state::<bool>(id) = open;
}

const MOTIONS: [(Motion, &str); 7] = [(Motion::None, "none"), (Motion::Fade, "fade"), (Motion::Rise, "rise"), (Motion::Side, "side"), (Motion::Pop, "pop"), (Motion::Type, "type"), (Motion::Bounce, "bounce")];
pub fn motion(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(first) = items.first().and_then(|i| i.text().cloned()) else { return };
    let one = |f: fn(&Text) -> Motion| items.iter().filter_map(|i| i.text()).all(|x| f(x) == f(&first)).then(|| f(&first));
    for (key, now, coming) in [("editor.motion.in", one(|x| x.come), true), ("editor.motion.out", one(|x| x.go), false)] {
        head(ui, &t(key), false);
        if let Some(m) = ui.key(key, |ui| motion_tiles(ui, now, coming)) {
            restyle(st, key, |x| if coming { x.come = m } else { x.go = m });
            st.settle();
        }
    }
    // Words light up as they are said: a style, but a movement to the eye.
    ui.space(6.0);
    let mut on = first.style.follows();
    if switch(ui, &t("editor.effect.words"), &t("editor.words.tip"), &mut on).changed { restyle(st, "style", |x| { x.style = if on { TextStyle::Follow } else { TextStyle::Edge }; x.second = None; }); st.settle(); }
}
/// Each way to come or go, moving while the pointer is on it.
fn motion_tiles(ui: &mut Ui, now: Option<Motion>, coming: bool) -> Option<Motion> {
    let mut picked = None;
    ui.grid(4, lay().gaps(6.0, 6.0), |ui| for (m, key) in MOTIONS {
        let on = now == Some(m);
        let name = t(&format!("editor.motion.{key}"));
        let (fill, over, lit, line) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen, ui.theme.accent);
        let (ink, quiet, accent) = (ui.theme.text, ui.theme.text2, ui.theme.accent_text);
        let r = ui.key(key, |ui| ui.sensed_col(lay().radius(11.0).pads(2.0, 2.0, 2.0, 5.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let h = ui.fade(r.id.with("h"), r.hovered);
            ui.under(|p| { let b = p.rect(); p.fill(b, 11.0, if on { lit } else { fill.mix(over, h) }); if on { p.stroke(b, 11.0, 1.5, line); } });
            let runs = r.hovered && m != Motion::None;
            if runs { ui.repaint(); }
            let words = if language() == "ar" { "نص" } else { "Text" };
            let show = Text { text: words.into(), come: if coming { m } else { Motion::None }, go: if coming { Motion::None } else { m }, ..Text::default() };
            // Coming in over 0.4 s and staying, or staying and then going.
            let at = if runs { ui.time() % 1.3 } else if coming { 0.7 } else { 0.3 };
            let (at, end) = if coming { (at, 3.) } else { (at, 0.95) };
            let (now, typed) = (show.motion(0., end, at), show.typed(0., end, at));
            ui.canvas(lay().h(32.0).wide().clip(), Sense::NONE, |p, _| {
                let b = p.rect();
                if m == Motion::None { return p.icon("x", Area::around(b.center(), 15.0, 15.0), quiet); }
                let to = vec2(now.dx as f32 * 260.0, now.dy as f32 * 260.0);
                let c = if on { accent } else { ink };
                p.fade(now.opacity as f32, |p| p.moved(to, |p| p.zoom(now.scale as f32, b.center(), |p| { p.text(b, Words::new(&words[..typed]).size(14.0).semi().color(c).center()); })));
            });
            ui.text(Words::new(name.as_str()).size(10.5).color(if on { ink } else { quiet }).center());
        }));
        ui.name(r.id, &name, Role::Choice);
        if r.clicked { picked = Some(m); }
    });
    picked
}

/// Top, middle or bottom in one press.
pub fn place(ui: &mut Ui, st: &mut EditorState) {
    let items = st.items();
    let Some(b) = items.first().and_then(|i| i.bounds()) else { return };
    let margin = if st.p().frame.as_ref().is_some_and(|f| f.aspect < 1.) { rune_core::captions::TALL_BOTTOM } else { rune_core::captions::BOTTOM };
    let m = b.middle().y;
    let now = if m < 0.34 { 0 } else if m > 0.66 { 2 } else { 1 };
    head(ui, &t("editor.place"), false);
    if let Some(to) = choices(ui, 3, Some(now), &[(0, "", t("editor.place.top")), (1, "", t("editor.place.middle")), (2, "", t("editor.place.bottom"))]) {
        st.change_items("place", |i| if let What::Text(x) = &mut i.what {
            let (w, h) = (x.rect.w.min(1.), x.rect.h.min(1.));
            let y = match to { 0 => rune_core::captions::BOTTOM, 1 => (1. - h) / 2., _ => 1. - margin - h };
            x.rect = Rect::new((1. - w) / 2., lim(y, 0., 1. - h), w, h);
        });
        st.settle();
    }
}
