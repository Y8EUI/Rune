use super::*;
use std::sync::Arc;

fn clip(seconds: f64) -> Project {
    Project::new(vec![Source { file: "clip.mp4".into(), seconds, width: 1920, height: 1080, fps: 60., tracks: vec!["Mix".into(), "Game".into(), "Mic".into()], ..Source::default() }])
}
fn text(start: f64, end: f64) -> Item {
    Item::new(start, end, What::Text(Text { text: "GG".into(), rect: Rect::new(0.1, 0.1, 0.3, 0.1), color: "#FFFFFF".into(), size: 0.06, style: TextStyle::Box, font: "cairo".into(),
        come: Motion::None, go: Motion::None, group: None, words: None, source: None, ..Text::default() }))
}
fn sound(start: f64, end: f64) -> Item { Item::new(start, end, What::Sound(Sound { file: "m.wav".into(), ..Sound::default() })) }
fn spans(p: &Project) -> String { p.parts.iter().map(|k| format!("{}..{}", (k.start * 100.).round() / 100., (k.end * 100.).round() / 100.)).collect::<Vec<_>>().join(", ") }
#[track_caller]
fn near(a: f64, b: f64) { assert!((a - b).abs() < 1e-6, "{a} is not {b}"); }
/// Split at each of these edit seconds.
fn cut(seconds: f64, at: &[f64]) -> Project { at.iter().fold(clip(seconds), |p, t| p.split_at(*t).unwrap()) }

#[test]
fn cutting_out_the_middle_joins_the_rest() {
    let p = cut(30., &[5., 20.]).without_parts(&[1], false).unwrap();
    assert_eq!(spans(&p), "0..5, 20..30");
    near(p.output(), 15.);
    near(p.to_output(22.), 7.);
    near(p.to_source(6.).unwrap(), 21.);
    near(p.to_output(10.), 5.);
    assert!(!p.is_unchanged() && clip(30.).is_unchanged());
    assert!(clip(30.).without_parts(&[0], false).is_none());
    assert!(cut(30., &[5.]).split_at(5. + 1. / 120.).is_none());
    assert_eq!(p.visible(&text(4., 21.)), vec![(4., 5.), (20., 21.)]);
    assert!(p.to_source(-1.).is_none() && p.to_source(99.).is_none() && p.to_source(f64::NAN).is_none());
}

#[test]
fn speed_stills_and_backwards() {
    let p = cut(30., &[10.]).with_parts(&[0], |k| k.speed = 2.);
    near(p.output(), 25.);
    near(p.to_output(10.), 5.);
    near(p.to_source(5.).unwrap(), 10.);
    assert_eq!((p.part_playing(6.), p.part_playing(4.9)), (Some(1), Some(0)));
    assert_eq!(p.with_parts(&[0], |k| k.speed = 99.).parts[0].speed, MAX_SPEED);

    let p = clip(30.).freeze_at(10., 3.).unwrap();
    assert_eq!(p.parts.len(), 3);
    near(p.output(), 33. - 2. / 60.);
    near(p.to_source(11.).unwrap(), 10.);
    assert!(p.split_at(11.).is_none());

    let p = cut(30., &[10., 20.]).with_parts(&[1], |k| k.reversed = true);
    near(p.to_source(10.).unwrap(), 20.);
    near(p.to_source(15.).unwrap(), 15.);
    near(p.to_output(18.), 12.);
    let trimmed = p.trim_at(12., true).unwrap();
    assert_eq!(spans(&trimmed), "0..10, 10..18, 20..30");
}

#[test]
fn trims_moves_and_ripples() {
    let p = cut(30., &[10.]);
    assert_eq!(spans(&p.trim_at(15., true).unwrap()), "0..10, 15..30");
    assert_eq!(spans(&p.trim_at(15., false).unwrap()), "0..10, 10..15");
    assert!(p.trim_at(10., true).is_none());
    let p = p.with(sound(12., 14.));
    let id = p.items[0].id;
    let r = p.without_parts(&[0], true).unwrap();
    near(r.item(id).unwrap().start, 2.);
    near(r.item(id).unwrap().end, 4.);
    near(p.without_parts(&[0], false).unwrap().item(id).unwrap().start, 12.);
    let m = p.part_moved(1, 0).unwrap();
    assert_eq!(spans(&m), "10..30, 0..10");
    near(m.to_source(21.).unwrap(), 1.);
    near(m.to_output(1.), 21.);
    // An edge stops at the footage another part shows, and at the file's end.
    let p = cut(30., &[10., 20.]).without_parts(&[1], false).unwrap();
    assert_eq!(spans(&p.with_part_edge(0, false, 50.)), "0..20, 20..30");
    assert_eq!(spans(&p.with_part_edge(1, true, -4.)), "0..10, 16..30");
    assert_eq!(spans(&p.with_part_edge(1, false, 4.)), "0..10, 20..30");
}

#[test]
fn a_ramp_never_jumps_and_its_inverse_agrees() {
    let p = cut(30., &[10., 20.]).with_parts(&[1], |k| { k.speed = 2.; k.ramp = true; });
    let r = p.ramp_at(1).unwrap();
    assert_eq!((r.before, r.after, r.rise), (1., 1., 0.5));
    for i in 0..=100 { let x = r.length * i as f64 / 100.; near(r.source_at(r.output_at(x)), x); }
    near(r.rate_at(0.), 1.);
    near(r.rate_at(r.output() / 2.), 2.);
    near(p.output(), 20. + r.output());
    // Over a transition it does not ease.
    assert!(p.with_transition(None, Transition::Fade).ramp_at(1).is_none());
}

#[test]
fn transitions_borrow_the_footage_past_the_cut() {
    let p = cut(30., &[10., 20.]).without_parts(&[1], false).unwrap().with_transition(Some(0), Transition::Fade).with_parts(&[0], |k| k.transition_seconds = 1.);
    let m = p.meetings();
    assert_eq!((m.len(), m[0].at, m[0].seconds), (1, 10., 1.));
    assert!(p.moment(9.4).unwrap().cross.is_none());
    let (a, b, kind, u) = p.moment(10.25).unwrap().cross.unwrap();
    assert_eq!((a.part, b.part, kind), (0, 1, Transition::Fade));
    near(a.source, 10.25);
    near(b.source, 20.25);
    near(u, 0.75);
    let (a, b, _, u) = p.moment(9.75).unwrap().cross.unwrap();
    near(a.source, 9.75);
    near(b.source, 19.75);
    near(u, 0.25);
    // Two parts of a second each: never more than most of the shorter one.
    let p = cut(2., &[1.]).with_transition(None, Transition::Wipe).with_parts(&[0], |k| k.transition_seconds = 3.);
    near(p.meetings()[0].seconds, 0.8);
}

#[test]
fn items_keep_their_tracks() {
    let p = clip(30.).with(text(1., 5.));
    let first = p.items[0].id;
    let p = p.with(text(6., 8.));
    assert_eq!(p.tracks.len(), 1, "free beside the first");
    let p = p.with(text(2., 3.));
    assert_eq!(p.tracks.len(), 2, "one over the first goes on top");
    let top = p.items[2].id;
    assert_eq!(p.draw_order().last().unwrap().id, top);
    let p = p.with_track(p.item(top).unwrap().track, |t| t.locked = true);
    assert!(p.is_locked(p.item(top).unwrap()));
    assert!(p.moved_to(first, p.item(top).unwrap().track).is_none(), "nothing lands on a locked track");
    let p = p.with(sound(0., 5.));
    assert_eq!(p.tracks.last().unwrap().family, Family::Sound);
    let q = p.without(&[first]);
    assert_eq!(q.items.len(), 3);
    let moved = p.with_bars_moved(&[first], 5.);
    let (a, b) = (moved.item(first).unwrap(), moved.items.iter().find(|i| i.start == 6. && i.id != first).unwrap());
    assert_ne!(a.track, b.track, "moved onto another: a place of its own");
    assert!(p.with_track(p.item(first).unwrap().track, |t| t.hidden = true).draw_order().iter().all(|i| i.id != first));
}

#[test]
fn undo_walks_back_and_a_slider_is_one_step() {
    let mut h = History::new(clip(30.));
    h.push(h.now().split_at(5.).unwrap());
    for s in 1..20 { h.amend("speed", h.now().with_parts(&[0], |k| k.speed = 1. + s as f64 / 10.)); }
    h.settle();
    near(h.now().parts[0].speed, 2.9);
    assert!(h.undo());
    assert_eq!(h.now().parts[0].speed, 1.);
    assert!(h.undo() && !h.undo() && h.now().is_unchanged());
    assert!(h.redo() && h.unsaved());
    h.push(h.now().split_at(9.).unwrap());
    assert!(!h.can_redo());
}

#[test]
fn keys_ease_and_poses_move() {
    let mut i = text(10., 20.);
    i.opacity = 0.5;
    let i = i.with_key(Key { at: 0., prop: Prop::Position, a: 0., b: 0., ease: Ease::Linear }).with_key(Key { at: 4., prop: Prop::Position, a: 0.4, b: -0.2, ease: Ease::Smooth });
    let pose = i.pose_at(12.);
    near(pose.dx, 0.2);
    near(pose.dy, -0.1);
    near(pose.opacity, 0.5);
    near(i.pose_at(19.).dx, 0.4);
    let i = i.with_pose(Prop::Position, 0.1, 0.1, 12.);
    assert_eq!((i.keys.len(), i.keys[1].ease), (3, Ease::Linear));
    assert_eq!(i.without_key(Prop::Position, 2.).keys.len(), 2);
    // Turned a quarter about its middle: a point right of the middle comes from above it.
    let mut t = text(0., 1.);
    t.rotation = 90.;
    let m = t.middle();
    let p = t.unposed(0.5, Point { x: m.x, y: m.y + 0.1 }, (1000., 1000.)).unwrap();
    near(p.x, m.x + 0.1);
    near(p.y, m.y);
    // A trimmed start keeps the keys at their moments.
    near(i.starting_at(11.).pose_at(12.).dx, i.pose_at(12.).dx);
}

#[test]
fn texts_type_letters_and_light_words() {
    let mut i = text(0., 10.);
    let What::Text(t) = &mut i.what else { panic!() };
    t.text = "سلامٌ عليكم GG👍🏽".into();
    t.come = Motion::Type;
    assert_eq!(t.letters().len(), 14);
    assert!(t.rtl());
    assert_eq!(t.typed(0., 10., 0.), 0);
    assert_eq!(t.typed(0., 10., 5.), t.text.len());
    for n in 0..100 { assert!(t.text.is_char_boundary(t.typed(0., 10., n as f64 / 100.))); }
    assert_eq!(&t.text[t.lit(10., 0.).unwrap()], "سلامٌ");
    assert_eq!(&t.text[t.lit(10., 9.9).unwrap()], "GG👍🏽");
    t.words = Some(vec![0., 1., 8.]);
    assert_eq!(&t.text[t.lit(10., 7.).unwrap()], "عليكم");
    t.come = Motion::Bounce;
    let m = t.motion(0., 10., 0.4);
    near(m.dy, 0.);
    near(m.opacity, 1.);
    let empty = Text { text: String::new(), ..t.clone() };
    assert!(empty.lit(1., 0.).is_none() && empty.typed(0., 1., 0.5) == 0);
}

#[test]
fn frames_turns_and_zoom() {
    let mut p = clip(30.);
    p.frame = Some(Frame::vertical(FrameKind::Fill));
    assert_eq!(p.size(), (1080, 1920));
    let (b, w) = p.placed(0);
    assert_eq!(b, Rect::FULL);
    near(w.w, 81. / 256.);
    p.frame = Some(Frame::vertical(FrameKind::Blur));
    near(p.placed(0).0.h, 81. / 256.);
    p.frame = None;
    p.turn = Turn::default().by(90);
    assert_eq!(p.size(), (1080, 1920));
    for degrees in [0, 90, 180, 270] { for (h, v) in [(false, false), (true, false), (true, true)] {
        let t = Turn { flip_h: h, flip_v: v, degrees };
        let q = t.stored(t.shown(Point { x: 0.2, y: 0.7 }));
        near(q.x, 0.2);
        near(q.y, 0.7);
    } }
    assert!(Turn { flip_h: true, flip_v: true, degrees: 180 }.is_plain());
    p.turn = Turn::default();
    p.crop = Some(Rect::new(0.25, 0., 0.5, 1.));
    assert_eq!(p.size(), (960, 1080));
    p.crop = None;
    let z = zoom::fit(Rect::new(0.7, 0.7, 0.4, 0.2));
    assert!((z.x - 0.6).abs() < 1e-9 && (z.w - 0.4).abs() < 1e-9);
    let p = p.with_parts(&[0], |k| k.zoom = Some(z));
    assert_eq!(p.zoom_at(Shot { part: 0, source: 0. }), Rect::FULL);
    assert_eq!(p.zoom_at(Shot { part: 0, source: 15. }), z);
    // The blur box stays on what it hides when the clip becomes 9:16.
    let q = clip(30.).with(Item::new(0., 5., What::Blur(BlurBox { rect: Rect::new(0.45, 0.45, 0.1, 0.1) }))).reframed(|p| p.frame = Some(Frame::vertical(FrameKind::Fill)));
    let r = q.items[0].bounds().unwrap();
    near(r.middle().x, 0.5);
    near(r.h, 0.1);
    near(r.w, 0.1 / (81. / 256.));
}

#[test]
fn effects_repeat_and_stay_inside() {
    let e = |kind| Item::new(0., 4., What::Effect(Effect { kind, strength: 2., speed: 1. }));
    for i in 0..400 {
        let t = i as f64 / 100.;
        for kind in EffectKind::ALL {
            let a = e(kind).effect_area(t);
            assert!(a.x >= -1e-9 && a.y >= -1e-9 && a.right() <= 1. + 1e-9 && a.bottom() <= 1. + 1e-9, "{kind:?} at {t}: {a:?}");
            let mut steps = vec![];
            e(kind).effect_steps(t, &mut steps);
            assert_eq!(steps.is_empty() && kind != EffectKind::Glitch, kind.moves(), "{kind:?}");
        }
    }
    near(Tone::curve_at(&[0., 0.25, 0.75, 1.], 0.4), 0.4);
    near(Tone::curve_at(&[0., 0.4, 0.75, 1.], 0.25), 0.4);
    for l in Look::ALL { assert!(tones_of(&Adjust::default(), l, 0.).is_empty()); assert_eq!(tones_of(&Adjust::default(), l, 1.).is_empty(), l == Look::None); }
}

#[test]
fn several_files_are_one_source() {
    let mut p = clip(10.).with_source(Source { file: "b.mp4".into(), seconds: 5., width: 1080, height: 1920, fps: 30., ..Source::default() });
    assert_eq!(spans(&p), "0..10, 10..15");
    assert_eq!(p.file_at(12.), Some((1, 10.)));
    near(p.placed(1).0.w, 81. / 256.);
    assert!(p.plain_cut().is_none());
    p = p.with_transition(None, Transition::Fade);
    let (a, _, _, _) = p.moment(10.1).unwrap().cross.unwrap();
    near(a.source, 10.); // it borrows nothing from the other file
    assert_eq!(spans(&p.with_part_edge(1, true, -3.)), "0..10, 10..15");
}

#[test]
fn a_plain_cut_is_copied() {
    let p = clip(30.).trim_at(5., true).unwrap();
    assert_eq!(p.plain_cut(), Some((0, 5., 30.)));
    let c = ExportChoice::default();
    assert!(p.copies(&c, crate::packet::Codec::H264).is_some() && p.copies(&c, crate::packet::Codec::Hevc).is_none());
    assert!(p.with_marker(6.).plain_cut().is_some());
    assert!(p.with_look(Look::Warm).plain_cut().is_none() && p.with(text(6., 7.)).plain_cut().is_none());
    let plan = p.export_plan(&ExportChoice { short_side: 720, fps: 30, max_mb: 10, ..c.clone() }, 40_000);
    assert_eq!((plan.width, plan.height, plan.fps, plan.cq), (1280, 720, (30, 1), None));
    assert!((plan.avg_kbps + plan.audio_kbps) as f64 * 125. * 25. < 10e6);
    let gif = p.export_plan(&ExportChoice { format: Format::Gif, ..c }, 0);
    assert_eq!((gif.height, gif.fps, gif.seconds), (480, (30, 1), 20.));
    assert_eq!((fraction(59.94), fraction(60.), fraction(29.97), fraction(47.5)), ((60000, 1001), (60, 1), (30000, 1001), (47500, 1000)));
}

#[test]
fn keeping_the_end_moves_the_sounds() {
    let p = cut(60., &[10., 20.]).without_parts(&[1], false).unwrap().with(text(40., 50.)).with(sound(5., 8.)).with(sound(25., 45.)).with(sound(46., 49.));
    let e = p.keep_last(20.);
    near(e.output(), 20.);
    assert_eq!(spans(&e), "40..60");
    let mut s: Vec<_> = e.items.iter().filter(|i| i.is_sound()).map(|i| (i.start, i.end, i.sound().unwrap().from)).collect();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(s, vec![(0., 15., 5.), (16., 19., 0.)]);
}

#[test]
fn sound_comes_off_and_back() {
    let p = cut(30., &[10.]).with_parts(&[1], |k| k.levels.level[1] = 0.5);
    let d = p.detach_sound(&[1]);
    assert_eq!(d.items.len(), 2);
    assert!(d.parts[1].detached && d.items.iter().any(|i| i.sound().unwrap().level == 0.5 && i.sound().unwrap().stream == 2));
    near(d.items[0].start, 10.);
    assert_eq!(d.attach_sound(&[1]), p);
}

#[test]
fn copies_halves_and_edges() {
    let p = clip(30.).with(sound(5., 10.));
    let id = p.items[0].id;
    let q = p.split_item(id, 7.).unwrap();
    assert_eq!(q.items.len(), 2);
    near(q.items.iter().find(|i| i.id != id).unwrap().sound().unwrap().from, 2.);
    let (q, new) = p.duplicated(&[id]);
    near(q.item(new[0]).unwrap().start, 10.);
    let (q, new) = p.pasted(&p.items, 20.);
    near(q.item(new[0]).unwrap().start, 20.);
    let q = p.with_bar_edges(&[id], true, 1.);
    near(q.item(id).unwrap().start, 5.); // no earlier than the file's own start
    near(snap(4.95, &p.snap_marks(&[], 0.), 0.1), 5.);
    assert_eq!(p.jump(0., true), Some(5.));
    // Captions keep saying their words when the start is dragged.
    let mut t = text(0., 10.);
    if let What::Text(x) = &mut t.what { x.words = Some(vec![4.]); }
    assert_eq!(t.starting_at(3.).text().unwrap().words, Some(vec![1.]));
}

#[test]
fn drafts_come_back_and_damage_is_survived() {
    let dir = std::env::temp_dir().join(format!("rune-edit-{}", new_id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("a.mp4");
    std::fs::write(&file, [0; 100]).unwrap();
    let d = Drafts::new(dir.join("Drafts"));
    let mut p = clip(30.).split_at(5.).unwrap().with(text(1., 5.)).with(sound(2., 6.)).with_marker(4.).with_look(Look::Teal);
    p.sources[0].file = file.to_string_lossy().into_owned();
    d.save(&file, &p).unwrap();
    assert_eq!(d.load(&file, 30.), Some(p.clone()));
    // An item from a newer Rune is left out, the rest stays.
    let path = std::fs::read_dir(&d.folder).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "json")).unwrap().path();
    let json = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, json.replace("\"sound\":{\"file\":\"m.wav\"", "\"hologram\":{\"file\":\"m.wav\"")).unwrap();
    assert_eq!(d.load(&file, 30.).unwrap().items.len(), 1);
    // Renamed: the draft follows.
    let to = dir.join("b.mp4");
    std::fs::rename(&file, &to).unwrap();
    d.renamed(&file, &to);
    assert_eq!(d.load(&to, 30.).unwrap().sources[0].file, to.to_string_lossy());
    // All of them, with what was done; the finished file it is in is told until it changes again.
    let all = d.all();
    assert_eq!((all.len(), &all[0].clip, &all[0].made), (1, &to, &None));
    assert_eq!(all[0].did, [(Did::Cut, 1), (Did::Text, 1), (Did::Colours, 1)]);
    let q = d.load(&to, 30.).unwrap();
    d.save_made(&to, &q, Some(std::path::Path::new("done.mp4"))).unwrap();
    assert_eq!(d.all()[0].made.as_deref(), Some(std::path::Path::new("done.mp4")));
    assert_eq!(d.load(&to, 30.), Some(q.clone()));
    d.save(&to, &q).unwrap();
    assert_eq!(d.all()[0].made, None);
    // Deleted it is gone from the list and the clip stays; taken back it is as it was. Then gone for good, its voice-over too.
    let was = d.all();
    let takes = d.takes(&to).unwrap();
    std::fs::create_dir_all(&takes).unwrap();
    let aside = d.put_aside(&to).unwrap();
    assert!(d.all().is_empty() && d.load(&to, 30.).is_none() && to.is_file());
    d.clear(Some(&aside));
    assert!(Drafts::back(&aside));
    assert_eq!(d.all(), was);
    let aside = d.put_aside(&to).unwrap();
    d.save(&to, &q).unwrap();
    assert!(!Drafts::back(&aside), "a newer one is not written over");
    d.clear(None);
    assert!(takes.exists() && !aside.exists() && d.all().len() == 1);
    d.put_aside(&to).unwrap();
    d.clear(None);
    assert!(!takes.exists() && to.is_file());
    d.save(&to, &q).unwrap();
    // Every way a file can be cut short or changed: an answer or none, never a panic.
    for n in (0..json.len()).step_by(7) {
        let path = std::fs::read_dir(&d.folder).unwrap().flatten().find(|e| e.path().extension().is_some_and(|x| x == "json")).map(|e| e.path()).unwrap_or(path.clone());
        std::fs::write(&path, &json.as_bytes()[..n]).unwrap();
        let _ = d.load(&to, 30.);
        let bad = json.replacen(|c: char| c.is_ascii_digit(), "-9e9", n % 60);
        if let Ok(q) = serde_json::from_str::<serde_json::Value>(&bad) && let Ok(q) = serde_json::from_value::<Project>(q["project"].clone()) && let Some(q) = q.checked() {
            for t in 0..40 { let _ = (q.moment(t as f64), q.to_output(t as f64), q.tones(0)); }
            let _ = (q.size(), q.keep_last(3.), q.export_plan(&ExportChoice::default(), 0));
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------- sound

struct Tone440;
impl dsp::PcmSource for Tone440 {
    fn read(&mut self, at: i64, out: &mut [f32]) {
        for (i, f) in out.chunks_exact_mut(2).enumerate() {
            let n = at + i as i64;
            let v = if n < 0 { 0. } else { (n as f64 * 440. * std::f64::consts::TAU / 48_000.).sin() as f32 * 0.4 };
            f.fill(v);
        }
    }
}
fn mixed(p: &Project, from: f64, seconds: f64) -> Vec<f32> {
    let mut m = dsp::Mixer::new(Arc::new(p.clone()), Box::new(|_| Some(Box::new(Tone440))));
    m.seek(from);
    let (mut all, mut out) = (vec![], vec![]);
    while all.len() < (seconds * 96_000.) as usize { m.next(&mut out); all.extend_from_slice(&out); }
    all
}
fn peak(s: &[f32]) -> f32 { s.iter().fold(0f32, |m, v| m.max(v.abs())) }
/// Cycles a second, by its upward zero crossings.
fn pitch(s: &[f32]) -> f64 { s.chunks_exact(2).map(|f| f[0]).collect::<Vec<_>>().windows(2).filter(|w| w[0] <= 0. && w[1] > 0.).count() as f64 / (s.len() as f64 / 96_000.) }

#[test]
fn the_mix_keeps_levels_pitch_and_the_top() {
    let mut p = clip(10.);
    p.sources[0].tracks.truncate(1);
    let plain = mixed(&p, 1., 1.);
    let mut want = vec![0.; plain.len()];
    dsp::PcmSource::read(&mut Tone440, 48_000, &mut want);
    assert!(plain.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-4), "untouched");
    for speed in [0.5, 0.8, 1.7, 3.] {
        let fast = p.with_parts(&[0], |k| k.speed = speed);
        let s = mixed(&fast, 0.5, 1.5);
        assert!((pitch(&s) - 440.).abs() < 6., "x{speed}: {}", pitch(&s));
        let least = s.chunks(9600).map(peak).fold(1f32, f32::min);
        assert!(least > 0.33 && peak(&s) < 0.5, "x{speed}: {least} {}", peak(&s));
    }
    // Six at once are held under the top.
    let mut loud = p.clone();
    for _ in 0..6 { loud = loud.with(Item::new(0., 9., What::Sound(Sound { file: "x".into(), ..Sound::default() }))); }
    let s = mixed(&loud, 0., 2.);
    assert!(peak(&s) <= 1. && peak(&s[9600..]) > 0.9);
    // Volume keys, a mute, a fade, the end.
    let mut i = Item::new(0., 4., What::Sound(Sound { file: "x".into(), fade_in: 1., ..Sound::default() }));
    i = i.with_key(Key { at: 2., prop: Prop::Volume, a: 1., b: 0., ease: Ease::Linear }).with_key(Key { at: 3., prop: Prop::Volume, a: 0., b: 0., ease: Ease::Linear });
    let q = p.with_parts(&[0], |k| k.levels.muted[0] = true).with(i);
    assert!(peak(&mixed(&q, 0., 0.1)) < 0.05 && (peak(&mixed(&q, 1.5, 0.2)) - 0.4).abs() < 0.01 && peak(&mixed(&q, 3.1, 0.5)) == 0.);
    assert!((peak(&mixed(&q, 2.45, 0.05)) - 0.21).abs() < 0.03);
    assert_eq!(peak(&mixed(&p, 10., 0.5)), 0.);
    // A cut inside one shot is not heard at all.
    let c = p.split_at(5.).unwrap();
    assert_eq!(mixed(&c, 4.9, 0.2), mixed(&p, 4.9, 0.2));
    // Two parts that cross are heard together, neither dipping nor clicking.
    for speed in [1., 2.] {
        let x = p.split_at(3.).unwrap().split_at(7.).unwrap().without_parts(&[1], false).unwrap().with_transition(None, Transition::Fade).with_parts(&[1], |k| k.speed = speed);
        let s = mixed(&x, 2., 2.);
        assert!(peak(&s) <= 0.42 && s.windows(3).all(|w| (w[2] - w[0]).abs() < 0.05), "x{speed}: {}", peak(&s));
    }
}

#[test]
fn quiet_is_brought_up() {
    struct Quiet;
    impl dsp::PcmSource for Quiet { fn read(&mut self, at: i64, out: &mut [f32]) { Tone440.read(at, out); let k = if at < 480_000 { 0.1 } else { 1. }; out.iter_mut().for_each(|v| *v *= k); } }
    let mut e = dsp::Even::new(Box::new(Quiet));
    let mut out = vec![0.; 960];
    dsp::PcmSource::read(&mut e, 48_000, &mut out);
    assert!(peak(&out) > 0.3, "{}", peak(&out));
    dsp::PcmSource::read(&mut e, 960_000, &mut out);
    assert!((peak(&out) - 0.89).abs() < 0.03, "{}", peak(&out));
}

#[test]
fn a_gif_is_whole() {
    let (w, h) = (64usize, 48usize);
    let mut g = gif::Gif::new(vec![], w as u16, h as u16).unwrap();
    for f in 0..4 {
        let px: Vec<u8> = (0..w * h).flat_map(|i| { let (x, y) = (i % w, i / w); [(x * 4) as u8, (y * 5) as u8, if x / 8 == f { 255 } else { (x * y / 13) as u8 }, 255] }).collect();
        g.push(&px, 1. / 30.).unwrap();
    }
    let bytes = g.finish().unwrap();
    assert!(bytes.starts_with(b"GIF89a") && bytes.ends_with(b";"));
    assert_eq!(gif::delays(&bytes), [0.03, 0.04, 0.03, 0.03]);
    for n in 0..bytes.len() { let _ = gif::delays(&bytes[..n]); }
    let mut p = dsp::Peaks::default();
    p.push(&vec![0.5; 96_000]);
    assert_eq!((p.data.len(), p.data[0]), (50, 128));
    assert!((p.between(0.5, 0.6) - 0.5).abs() < 0.01 && p.between(9., 10.) == 0.);
}

#[test]
fn the_pointer_is_kept_in_the_clip() {
    let file = std::env::temp_dir().join(format!("rune-pointer-{}.mp4", new_id()));
    let whole = [&16u32.to_be_bytes()[..], b"ftypisom\0\0\0\0", &12u32.to_be_bytes()[..], b"mdat1234"].concat();
    std::fs::write(&file, &whole).unwrap();
    assert!(Pointer::read(&file, 10.).is_none());
    assert!(Pointer::write(&file, &[(5., 0.1, 0.1)]).unwrap());
    // Written again: one takes the other's place.
    assert!(Pointer::write(&file, &(0..100).map(|i| (10. - i as f64 / 10., 0.25, i as f32 / 100.)).collect::<Vec<_>>()).unwrap());
    let data = std::fs::read(&file).unwrap();
    assert!(data.starts_with(&whole) && data.len() == whole.len() + 32 + 800);
    let p = Pointer::read(&file, 10.).unwrap();
    assert_eq!(p.points.len(), 100);
    let at = p.at(5.).unwrap();
    assert!((at.x - 0.25).abs() < 1e-3 && (at.y - 0.5).abs() < 0.01);
    assert!(p.at(30.).is_none());
    // A zoom that follows it stays inside the picture.
    let mut q = clip(10.).with_parts(&[0], |k| { k.zoom = Some(Rect::new(0., 0., 0.5, 0.5)); k.follow = true; });
    q.pointer = Some(Arc::new(p));
    let z = q.zoom_at(Shot { part: 0, source: 5. });
    assert!((z.x - 0.).abs() < 1e-3 && (z.y - 0.25).abs() < 0.01, "{z:?}");
    for n in 0..data.len() { std::fs::write(&file, &data[..n]).unwrap(); let _ = Pointer::read(&file, 10.); }
    let _ = std::fs::remove_file(&file);
}
#[test]
fn new_things_come_at_the_playhead() {
    let (p, ids) = clip(30.).with_sounds(&[("kairos:sound/ding".into(), 2.), ("b.mp3".into(), 100.)], 5.);
    assert_eq!(ids.iter().map(|i| { let i = p.item(*i).unwrap(); (i.start, i.end) }).collect::<Vec<_>>(), [(5., 7.), (7., 30.)]);
    let i = p.new_image("x.png", 100, 400, 0.3, 29.99);
    assert!((i.start - 25.).abs() < 1e-9 && i.bounds().unwrap().h <= 0.9 + 1e-9);
    let mut q = p.clone();
    for _ in 0..Video::MAX { q = q.with(q.new_video(&Source { file: "v.mp4".into(), seconds: 3., width: 640, height: 360, ..Source::default() }, 1.).unwrap()); }
    assert!(q.new_video(&Source { seconds: 3., ..Source::default() }, 2.).is_none() && q.new_video(&Source { seconds: 3., ..Source::default() }, 10.).is_some());
}
