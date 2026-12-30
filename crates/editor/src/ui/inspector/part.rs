//! The clip and its parts: facts, speed, zoom, the picture's shape and frame.
use super::*;

pub fn facts(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let mut all = vec![];
    if let Some(s) = p.sources.first() {
        if s.width > 0 { all.push((t("export.resolution"), format!("{} × {}", s.width, s.height))); }
        if s.fps > 0. { all.push((t("quality.fps"), format!("{} {}", s.fps.round(), t("unit.fps")))); }
    }
    all.push((t("editor.transition.seconds"), names::clock(p.output(), true)));
    all.push((t("editor.page.parts"), p.parts.len().to_string()));
    for (name, value) in all { ui.key(&name, |ui| ui.row(lay().h(24.0).gap(10.0), |ui| { ui.text_in(Text::new(name.as_str()).size(12.5).muted(), lay().grow()); ui.text(Text::new(value).size(12.0).mono().ltr()); })); }
    ui.space(6.0);
    ui.divider();
    sound::whole(ui, st);
}

fn forward(k: &Part) -> bool { k.hold == 0. && !k.reversed }
/// Smoothing means something beside a part at another speed.
fn can_ramp(p: &Project, i: usize) -> bool {
    let k = &p.parts;
    k[i].ramp || (forward(&k[i]) && (i > 0 && forward(&k[i - 1]) && k[i - 1].speed != k[i].speed || k.get(i + 1).is_some_and(|n| forward(n) && n.speed != k[i].speed)))
}
pub fn speed(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    // Without a choice (Simple): every part.
    let whole = st.chosen.parts.is_empty();
    let which: Vec<usize> = if whole { (0..p.parts.len()).collect() } else { st.chosen.parts.clone() };
    let Some(first) = which.first().and_then(|i| p.parts.get(*i)).cloned() else { return };
    let set = |st: &mut EditorState, tag: &str, f: &dyn Fn(&mut Part)| { let which = which.clone(); st.amend(tag, |p| p.with_parts(&which, f)); };

    if !whole {
        let still = which.len() == 1 && first.hold > 0.;
        if still {
            head(ui, &t("editor.part.holdSeconds"), false);
            let mut s = first.hold;
            let r = Slide::new(&t("editor.transition.seconds"), MIN_HOLD, 10., 2.).show_as(&parts::seconds).icon("snowflake").show(ui, &mut s);
            if r.changed { set(st, "hold", &|k| k.hold = s); }
            if r.settled() { st.settle(); }
            return;
        }
        let back = which.iter().all(|i| p.parts[*i].reversed);
        ui.grid(2, lay().gap(6.0).pads(0.0, 4.0, 0.0, 0.0), |ui| {
            if wide_button(ui, "rewind", &t("editor.part.reverse"), back).clicked { set(st, "reverse", &|k| if k.hold == 0. { k.reversed = !back }); st.settle(); }
            if wide_button(ui, "snowflake", &t("editor.part.freeze"), false).tip(ui, t("editor.part.freezeTip")).clicked { st.freeze(); }
        });
    }
    let same = which.iter().all(|i| p.parts[*i].speed == first.speed);
    if head(ui, &t("editor.speed"), which.iter().any(|i| p.parts[*i].speed != 1.)) { set(st, "speed", &|k| k.speed = 1.); st.settle(); }
    let steps = [0.25, 0.5, 1., 1.5, 2., 4.].map(|v| (v, "", parts::times(v)));
    if let Some(v) = ui.ltr(|ui| choices(ui, 6, same.then_some(first.speed), &steps)) { set(st, "speed", &|k| k.speed = v); st.settle(); }
    let mut v = first.speed;
    let r = parts::speed_slide(ui, &t("editor.speed"), &mut v);
    if r.changed { set(st, "speed", &|k| k.speed = v); }
    if r.settled() { st.settle(); }
    if !same { hint(ui, &t("editor.speed.varies")); }
    if which.iter().any(|i| can_ramp(&p, *i)) {
        let mut on = which.iter().any(|i| p.parts[*i].ramp);
        if switch(ui, &t("editor.part.ramp"), &t("editor.part.rampTip"), &mut on).changed { set(st, "ramp", &|k| k.ramp = on); st.settle(); }
    }
    if p.parts.len() > 1 && !whole { curve(ui, st, which[0]); }
    if p.sources.iter().any(|s| !s.tracks.is_empty()) { hint(ui, &t("editor.speed.pitchKept")); }
}
/// How fast it plays, from a little of the part before to a little of the one after; the playhead moves on it.
fn curve(ui: &mut Ui, st: &mut EditorState, i: usize) {
    let p = st.p();
    let (from, long) = (p.part_at_output(i), p.part_seconds(i));
    let more = (long * 0.35).clamp(0.3, 1.5);
    let (a, b) = ((from - more).max(0.), (from + long + more).min(p.output()));
    let rate = |t: f64| {
        let Some((n, at)) = p.playing(t) else { return 1. };
        let k = &p.parts[n];
        if k.hold > 0. { 0.25 } else { p.ramp_at(n).map_or(k.speed, |r| r.rate_at(t - at)) }
    };
    let now = st.playhead;
    let (bg, line, accent, mine) = (ui.theme.box_fill, ui.theme.stroke, ui.theme.accent_text, ui.theme.accent_soft);
    let quiet = ui.theme.text2;
    let mut to = None;
    ui.ltr(|ui| ui.canvas(lay().h(64.0).wide().radius(12.0), Sense::DRAG | Sense::CLICK, |p, r| {
        let q = p.rect();
        let x = |t: f64| ((t - a) / (b - a).max(1e-6)) as f32 * q.w;
        // A quarter to four times, one in the middle.
        let y = |v: f64| q.h * (0.5 - 0.4 * (v.max(0.05).log2() / 2.) as f32);
        p.clip(q, 12.0, |p| {
            p.fill(q, 12.0, bg);
            p.fill(rect(x(from), 0.0, x(from + long) - x(from), q.h), 0.0, mine);
            p.fill(rect(0.0, y(1.), q.w, 1.0), 0.0, line);
            p.text(rect(6.0, y(1.) - 14.0, 30.0, 13.0), Text::new("1×").size(9.5).mono().color(quiet));
            let n = (q.w / 2.0) as usize;
            let points: Vec<Vec2> = (0..=n).map(|i| { let t = a + (b - a) * i as f64 / n.max(1) as f64; vec2(x(t), y(rate(t))) }).collect();
            parts::curve(p, &points, 2.0, accent);
            if now >= a && now <= b { p.fill(rect(x(now) - 0.75, 0.0, 1.5, q.h), 0.0, accent.fade(0.6)); }
        });
        if (r.pressed || r.dragged) && r.rect.w > 0.0 { to = Some(a + (b - a) * (r.local().x / r.rect.w).clamp(0.0, 1.0) as f64); }
    }));
    if let Some(s) = to { st.seek(s); }
}

pub fn zoom(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    let Some((_, first)) = st.part() else { return hint(ui, &t("editor.zoomHint")) };
    if head(ui, &t("editor.zoomPart"), first.zoom.is_some()) { st.change_parts("zoom", |k| (k.zoom, k.follow) = (None, false)); st.settle(); }
    let mut v = first.zoom.map_or(1., |z| 1. / z.w.max(zoom::MIN));
    let r = Slide::new(&t("editor.zoomLevel"), 1., 5., 1.).show_as(&parts::times).show(ui, &mut v);
    if r.changed {
        st.change_parts("zoom", |k| {
            let m = k.zoom.map_or(Point { x: 0.5, y: 0.5 }, |z| z.middle());
            k.zoom = (v > 1.005).then(|| zoom::about(m, 1. / v, 1. / v));
        });
    }
    if r.settled() { st.settle(); }
    if wide_button(ui, "magnifying-glass-plus", &t("editor.zoom.draw"), st.tool == Tool::Zoom).clicked { st.use_tool(Tool::Zoom); }
    if st.tool == Tool::Zoom { hint(ui, &t("editor.hint.zoom")); }
    if p.pointer.is_some() {
        let mut on = first.follow;
        if switch(ui, &t("editor.zoomFollow"), &t("editor.zoomFollowTip"), &mut on).changed {
            st.change_parts("follow", |k| { k.follow = on; if on && k.zoom.is_none() { k.zoom = Some(zoom::about(Point { x: 0.5, y: 0.5 }, 0.5, 0.5)); } });
            st.settle();
        }
    }
}

/// Mirrored, turned, cropped: the whole clip's picture; what lies on it goes with it.
pub fn shape_of_picture(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    if head(ui, &t("editor.page.picture"), !p.turn.is_plain() || p.crop.is_some()) { st.edit(|p| p.reframed(|q| (q.turn, q.crop) = (Turn::default(), None))); }
    // The icons never mirror: the picture does not either.
    ui.ltr(|ui| ui.row(lay().gap(6.0).h(38.0), |ui| {
        for (icon, key, turn) in [("flip-horizontal", "editor.flip.h", p.turn.mirrored(true)), ("flip-vertical", "editor.flip.v", p.turn.mirrored(false)),
            ("arrow-counter-clockwise", "editor.turn.left", p.turn.by(-90)), ("arrow-clockwise", "editor.turn.right", p.turn.by(90))] {
            if ui.key(key, |ui| ui.icon_toggle(icon, &t(key), 34.0, false)).clicked { st.edit(|p| p.reframed(|q| turned_with_crop(q, turn))); }
        }
        if p.frame.is_none() && ui.key("crop", |ui| ui.icon_toggle("crop", &t("editor.tile.crop"), 34.0, st.tool == Tool::Crop)).clicked { st.use_tool(Tool::Crop); }
    }));
}
/// The crop is on the shown picture: it goes round with it.
fn turned_with_crop(p: &mut Project, to: Turn) {
    let was = p.turn;
    p.turn = to;
    p.crop = p.crop.map(|c| { let on = |x, y| to.shown(was.stored(Point { x, y })); Rect::of(on(c.x, c.y), on(c.right(), c.bottom())) });
}

/// The frame it is saved as.
pub fn frame(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    if st.inspector.camera.is_none() {
        let c = rune_core::library::camera_of(&st.clip);
        st.inspector.camera = Some((!st.demo && c.is_file()).then(|| c.to_string_lossy().into_owned()));
    }
    let camera = st.inspector.camera.clone().flatten();
    head(ui, &t("editor.frameShape"), false);
    let mut now = p.frame.as_ref().map(|f| (f.kind, (f.aspect * 100.).round() as i32));
    let nine = (Frame::VERTICAL * 100.).round() as i32;
    let mut all = vec![(None, t("editor.shape.original")), (Some((FrameKind::Fill, nine)), t("editor.shape.fill")), (Some((FrameKind::Blur, nine)), t("editor.shape.blur"))];
    if camera.is_some() { all.push((Some((FrameKind::Camera, nine)), t("editor.shape.camera"))); }
    for (name, a) in [("1:1", 100), ("4:5", 80), ("16:9", 178)] {
        all.push((Some((FrameKind::Fill, a)), format!("{name} – {}", t("editor.frame.crop"))));
        all.push((Some((FrameKind::Blur, a)), format!("{name} – {}", t("editor.frame.blur"))));
    }
    if Dropdown::new(&mut now, &all).show(ui).changed {
        let aspect = |a: i32| match a { 100 => 1., 80 => 0.8, 178 => 16. / 9., _ => Frame::VERTICAL };
        st.edit(|p| p.reframed(|q| q.frame = now.map(|(kind, a)| { let mut f = Frame::new(kind, aspect(a)); if kind == FrameKind::Camera { f.camera = camera.clone(); } f })));
        if st.tool == Tool::Crop { st.use_tool(Tool::Crop); }
    }
    if let Some(f) = &p.frame && f.kind != FrameKind::Blur && p.source_aspect(0) > f.aspect {
        let mut x = f.position;
        let r = ui.ltr(|ui| Slide::new(&t("editor.shape.position"), 0., 1., 0.5).icon("arrows-horizontal").show(ui, &mut x));
        if r.changed { st.amend("frame", |p| p.reframed(|q| if let Some(f) = &mut q.frame { f.position = x })); }
        if r.settled() { st.settle(); }
    }
}

pub fn crop(ui: &mut Ui, st: &mut EditorState) {
    let p = st.p();
    if head(ui, &t("editor.crop.shape"), p.crop.is_some()) { st.edit(|p| p.reframed(|q| q.crop = None)); }
    let whole = Project { crop: None, frame: None, ..(*p).clone() }.source_aspect(0);
    let shapes = [("16:9", 16. / 9.), ("9:16", 9. / 16.), ("1:1", 1.), ("4:5", 0.8), ("4:3", 4. / 3.), ("21:9", 21. / 9.)];
    let now = p.crop.map(|c| c.w / c.h * whole);
    let which = shapes.iter().position(|s| now.is_some_and(|n| (n / s.1 - 1.).abs() < 0.01));
    let items: Vec<(usize, &str, String)> = shapes.iter().enumerate().map(|(i, s)| (i, "", format!("\u{200e}{}", s.0))).collect();
    if let Some(i) = choices(ui, 3, which, &items) {
        // The biggest box of that shape about the middle of the one there is.
        let (all, m) = (Rect::FULL.fit(shapes[i].1, whole), p.crop.unwrap_or(Rect::FULL).middle());
        let r = Rect::new(lim(m.x - all.w / 2., 0., 1. - all.w), lim(m.y - all.h / 2., 0., 1. - all.h), all.w, all.h);
        st.edit(|p| p.reframed(|q| q.crop = (r.w < 0.999 || r.h < 0.999).then_some(r)));
    }
    let size = p.size();
    ui.row(lay().h(26.0), |ui| { ui.text_in(Text::new(t("editor.size")).size(12.5).muted(), lay().grow()); ui.text(Text::new(format!("{} × {}", size.0, size.1)).size(12.0).mono().ltr()); });
    shape_of_picture(ui, st);
}
