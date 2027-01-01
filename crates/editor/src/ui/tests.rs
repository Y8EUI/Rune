//! The window under a hand that is made up: pressed, dragged and typed into off-screen.
use super::demo::{editor, project};
use super::state::*;
use super::{Out, View};
use rune_core::edit::*;
use rune_uikit::{App, Mods, Stage, Theme, Ui, Vec2, vec2, vk};

struct Hand { s: Stage, p: Page }
struct Page { e: super::Editor, outs: Vec<Out>, frames: usize }
impl App for Page { fn frame(&mut self, ui: &mut Ui) { self.frames += 1; self.outs.extend(self.e.show(ui)); } }
impl Hand {
    fn new(p: Project) -> Hand {
        let _ = rune_media::startup();
        rune_core::text::set_language("en");
        let folder = std::env::temp_dir();
        let s = Stage::new(1560., 900., 1., Theme::own()).unwrap();
        let e = editor(&folder, p, s.ui.waker());
        let mut h = Hand { s, p: Page { e, outs: vec![], frames: 0 } };
        h.s.ui.language_changed();
        h.st().set_mode(Mode::Advanced);
        // Every row of the demo in sight.
        h.st().memory.timeline = 400.;
        h.s.settle(&mut h.p);
        h
    }
    fn demo() -> Hand { Hand::new(project(&std::env::temp_dir(), false)) }
    fn st(&mut self) -> &mut EditorState { self.p.e.state() }
    fn bar(&mut self, id: Id) -> rune_uikit::Rect { self.st().timeline.place(Ok(id)) }
    fn part(&mut self, i: usize) -> rune_uikit::Rect { self.st().timeline.place(Err(i)) }
    fn drag(&mut self, a: Vec2, b: Vec2) { self.s.drag(&mut self.p, a, b); }
    fn click(&mut self, at: Vec2) { self.s.click(&mut self.p, at); }
    fn key(&mut self, k: u16, m: Mods) { self.s.key(&mut self.p, k, m); }
    /// The first item of a kind.
    fn item(&mut self, f: impl Fn(&Item) -> bool) -> Id { self.st().p().items.iter().find(|i| f(i)).unwrap().id }
}
fn near(a: f64, b: f64, by: f64) { assert!((a - b).abs() <= by, "{a} is not {b}"); }

#[test]
fn the_playhead_follows_the_hand() {
    let mut h = Hand::demo();
    let p = h.st().p();
    let at = h.st().timeline.ruler_at(8.);
    h.click(at);
    near(h.st().playhead, 8., 0.05);
    let to = h.st().timeline.ruler_at(3.);
    h.drag(at, to);
    near(h.st().playhead, 3., 0.05);
    // Keys: a second, a tenth, the ends, the next edge.
    h.key(vk::RIGHT, Mods::NONE); near(h.st().playhead, 4., 0.05);
    h.key(vk::LEFT, Mods::SHIFT); near(h.st().playhead, 3.9, 0.05);
    h.key(vk::HOME, Mods::NONE); near(h.st().playhead, 0., 1e-9);
    h.key(vk::DOWN, Mods::NONE);
    let edge = h.st().playhead;
    assert!(edge > 0. && p.starts().iter().copied().chain(p.items.iter().filter_map(|i| p.bar(i)).flat_map(|b| [b.0, b.1])).any(|e| (e - edge).abs() < 1e-6));
}
#[test]
fn bars_move_trim_and_change_tracks() {
    let mut h = Hand::demo();
    h.st().memory.snap = false;
    let picture = h.item(|i| matches!(i.what, What::Image(_)) && i.start == 4.);
    let was = h.st().p().item(picture).unwrap().clone();
    let b = h.bar(picture);
    let per = { let p = h.st().p(); let r = h.bar(picture); let (x, y) = p.bar(&was).unwrap(); r.w as f64 / (y - x) };
    // In time: one step to undo, however many moves.
    h.drag(b.center(), b.center() + vec2(-60., 0.));
    let now = h.st().p().item(picture).unwrap().clone();
    near(now.start, was.start - 60. / per, 0.12);
    near(now.length(), was.length(), 1e-6);
    h.key(b'Z' as u16, Mods::CTRL);
    assert_eq!(h.st().p().item(picture).unwrap().start, was.start);
    assert!(!h.st().history.can_undo());
    // By its end.
    let b = h.bar(picture);
    h.drag(vec2(b.x + 2., b.center().y), vec2(b.x + 42., b.center().y));
    near(h.st().p().item(picture).unwrap().start, was.start + 40. / per, 0.12);
    near(h.st().p().item(picture).unwrap().end, was.end, 1e-6);
    h.key(b'Z' as u16, Mods::CTRL);
    // Up past its family's rows: a track of its own on top of them.
    let (b, tracks) = (h.bar(picture), h.st().p().tracks.len());
    let own = h.st().p().item(picture).unwrap().track;
    h.drag(b.center(), vec2(b.center().x, b.y - 75.));
    let p = h.st().p();
    assert_eq!(p.tracks.len(), tracks, "its old track held only it");
    assert_ne!(p.item(picture).unwrap().track, own);
    let first = p.tracks.iter().find(|t| t.family == Family::Over).unwrap().id;
    assert_eq!(p.item(picture).unwrap().track, first);
    // A locked track's bar stays.
    let t = p.item(picture).unwrap().track;
    h.st().edit(|p| p.with_track(t, |t| t.locked = true));
    h.s.settle(&mut h.p);
    let (b, start) = (h.bar(picture), h.st().p().item(picture).unwrap().start);
    h.drag(b.center(), b.center() + vec2(80., 0.));
    assert_eq!(h.st().p().item(picture).unwrap().start, start);
}
#[test]
fn a_dragged_edge_lands_on_a_cut() {
    let mut h = Hand::demo();
    let arrow = h.item(|i| matches!(i.what, What::Shape(_)));
    let (b, cut) = (h.bar(arrow), h.part(1).x);
    h.drag(vec2(b.x + 2., b.center().y), vec2(cut + 4., b.center().y));
    let p = h.st().p();
    near(p.bar(p.item(arrow).unwrap()).unwrap().0, p.starts()[1], 1e-6);
}
#[test]
fn parts_are_trimmed_split_and_cut_out() {
    let mut h = Hand::demo();
    h.st().memory.snap = false;
    let (r, long) = (h.part(0), h.st().p().parts[0].length());
    h.drag(vec2(r.right() - 5., r.center().y), vec2(r.right() - 105., r.center().y));
    let per = r.w as f64 / long;
    near(h.st().p().parts[0].length(), long - 100. / per, 0.15);
    h.key(b'Z' as u16, Mods::CTRL);
    // The middle cut out: twice S, a click, Delete.
    let p = h.st().p();
    for t in [2., 4.] { let at = h.st().timeline.ruler_at(t); h.click(at); h.key(b'S' as u16, Mods::NONE); }
    assert_eq!(h.st().p().parts.len(), 5);
    let r = h.part(1);
    h.click(r.center());
    assert_eq!(h.st().chosen.parts, [1]);
    h.key(vk::DELETE, Mods::NONE);
    near(h.st().p().output(), p.output() - 2., 0.1);
    assert_eq!(h.st().p().parts.len(), 4);
    near(h.st().playhead, 2., 0.05);
}
#[test]
fn a_start_that_is_cut_goes_with_the_hand() {
    let mut h = Hand::demo();
    h.st().memory.snap = false;
    let (r, was) = (h.part(0), h.st().p().parts[0].clone());
    let (a, y) = (vec2(r.x + 3., r.center().y), r.center().y);
    h.s.point(&mut h.p, a);
    h.s.press(&mut h.p);
    for i in 1..=10 { h.s.point(&mut h.p, vec2(a.x + 10. * i as f32, y)); }
    let now = h.part(0);
    near(now.x as f64, r.x as f64 + 100., 1.5);
    near(now.right() as f64, r.right() as f64, 1.5);
    // And back, in the same hold.
    for i in (4..10).rev() { h.s.point(&mut h.p, vec2(a.x + 10. * i as f32, y)); }
    near(h.part(0).x as f64, r.x as f64 + 40., 1.5);
    h.s.release(&mut h.p);
    let k = h.st().p().parts[0].clone();
    near(k.start, was.start + 40. * was.length() / r.w as f64, 0.1);
    assert_eq!(k.end, was.end);
    // Let go, it stands at the start again.
    for _ in 0..30 { h.s.frame(&mut h.p, 16.); }
    near(h.part(0).x as f64, r.x as f64, 0.5);
}
#[test]
fn a_box_and_ctrl_choose_many() {
    let mut h = Hand::demo();
    let caps: Vec<Id> = h.st().p().items.iter().filter(|i| i.family() == Family::Captions).map(|i| i.id).collect();
    let (a, b) = (h.bar(caps[0]), h.bar(caps[2]));
    h.drag(vec2(a.x - 20., a.center().y - 2.), vec2(b.center().x, a.center().y + 4.));
    assert_eq!(h.st().chosen.items, caps[..3]);
    h.s.ui_move(&mut h.p, a.center());
    h.key(b'D' as u16, Mods::CTRL);
    assert_eq!(h.st().chosen.items.len(), 3);
    assert_eq!(h.st().p().items.iter().filter(|i| i.length() > 0.).count(), project(&std::env::temp_dir(), false).items.len() + 3);
    h.key(vk::ESCAPE, Mods::NONE);
    assert!(h.st().chosen.items.is_empty());
    h.key(b'A' as u16, Mods::CTRL);
    let all = h.st().p().items.len();
    assert_eq!(h.st().chosen.items.len(), all);
}
#[test]
fn the_wheel_zooms_round_the_pointer() {
    let mut h = Hand::demo();
    let at = h.st().timeline.ruler_at(9.);
    let left = h.st().timeline.ruler_at(0.).x - 12.;
    h.st().timeline.zoom_at(at.x - left, 5., 1000.);
    h.s.frame(&mut h.p, 16.);
    let now = h.st().timeline.ruler_at(9.);
    near(now.x as f64, at.x as f64, 1.);
    let (a, b) = (h.st().timeline.ruler_at(9.), h.st().timeline.ruler_at(10.));
    assert!(b.x - a.x > 150.);
}
#[test]
fn things_move_size_and_turn_on_the_picture() {
    let mut h = Hand::demo();
    h.st().playhead = 5.;
    h.s.settle(&mut h.p);
    let picture = h.item(|i| matches!(i.what, What::Image(_)) && i.start == 4.);
    let pic = h.st().viewer.at;
    let on = |x: f64, y: f64| vec2(pic.x + x as f32 * pic.w, pic.y + y as f32 * pic.h);
    let b = h.st().p().item(picture).unwrap().bounds().unwrap();
    let mid = b.middle();
    h.click(on(mid.x, mid.y));
    assert_eq!(h.st().chosen.items, [picture]);
    // Let go near the middle of the picture, it lies in the middle.
    h.drag(on(mid.x, mid.y), on(0.5, 0.5) + vec2(-3., -3.));
    let m = h.st().p().item(picture).unwrap().middle();
    near(m.x, 0.5, 1e-3); near(m.y, 0.5, 1e-3);
    // A corner: it keeps its shape.
    let b = h.st().p().item(picture).unwrap().bounds().unwrap();
    h.drag(on(b.right(), b.bottom()), on(b.right() + b.w / 2., b.bottom() + b.h / 2.));
    let n = h.st().p().item(picture).unwrap().bounds().unwrap();
    near(n.w / b.w, 2., 0.1); near(n.w / n.h, b.w / b.h, 1e-3);
    // The handle over it: a quarter round.
    let turn = on(n.middle().x, n.y) + vec2(0., -26.);
    let c = on(n.middle().x, n.middle().y);
    let r = (turn - c).len();
    h.drag(turn, c + vec2(r, 0.));
    near(h.st().p().item(picture).unwrap().rotation, 90., 1.);
    // One step each.
    for _ in 0..3 { h.key(b'Z' as u16, Mods::CTRL); }
    assert!(!h.st().history.can_undo());
}
#[test]
fn a_zoom_is_drawn_and_the_crop_dragged() {
    let mut h = Hand::demo();
    h.key(b'Z' as u16, Mods::NONE);
    assert_eq!((h.st().tool, h.st().chosen.parts.clone()), (Tool::Zoom, vec![0]));
    let pic = h.st().viewer.at;
    let on = |x: f32, y: f32| vec2(pic.x + x * pic.w, pic.y + y * pic.h);
    h.drag(on(0.2, 0.3), on(0.6, 0.6));
    let z = h.st().p().parts[0].zoom.unwrap();
    near(z.w, 0.4, 0.02); near(z.middle().x, 0.4, 0.02);
    h.key(vk::ESCAPE, Mods::NONE);
    assert_eq!(h.st().tool, Tool::Select);
}
#[test]
fn leaving_asks_and_esc_never_leaves() {
    let mut h = Hand::demo();
    for _ in 0..4 { h.key(vk::ESCAPE, Mods::NONE); }
    assert!(!h.p.outs.contains(&Out::Close));
    h.key(b'S' as u16, Mods::NONE);
    let at = h.st().timeline.ruler_at(3.);
    h.click(at);
    h.key(b'S' as u16, Mods::NONE);
    let back = h.s.find("Back").unwrap().center();
    h.click(back);
    assert!(h.st().ask_leave && !h.p.outs.contains(&Out::Close));
    let yes = h.s.find("Leave").unwrap().center();
    h.click(yes);
    assert!(h.p.outs.contains(&Out::Close));
}
#[test]
fn at_rest_no_frame_is_asked_for() {
    let mut h = Hand::demo();
    for _ in 0..100 { h.s.settle(&mut h.p); if !h.st().pictures.busy() { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
    h.s.settle(&mut h.p);
    h.p.frames = 0;
    h.s.settle(&mut h.p);
    assert!(h.p.frames <= 2, "{} frames though nothing changed", h.p.frames);
}
#[test]
fn thousands_of_bars_stay_quick() {
    let mut p = project(&std::env::temp_dir(), false);
    p.items.clear();
    p.tracks.clear();
    let group = new_id();
    let track = Track { id: new_id(), family: Family::Captions, name: None, hidden: false, locked: false, muted: false };
    for i in 0..6000 {
        let a = i as f64 * 0.004;
        p.items.push(std::sync::Arc::new(Item { track: track.id, ..Item::new(a, a + 0.0035, What::Text(Text { text: format!("word {i}"), rect: Rect::new(0.3, 0.8, 0.4, 0.1), color: "#FFFFFF".into(), size: 0.05, group: Some(group), ..Text::default() })) }));
    }
    p.tracks.push(track);
    let mut h = Hand::new(p);
    let from = std::time::Instant::now();
    for i in 0..30 { let x = 400. + i as f32 * 10.; h.s.ui_move(&mut h.p, vec2(x, 700.)); }
    let each = from.elapsed().as_secs_f64() / 30.;
    eprintln!("a frame with 6000 bars: {:.1} ms (a debug build)", each * 1000.);
    assert!(each < 0.12, "{each}");
}
#[test]
fn the_export_is_told_exactly() {
    let mut h = Hand::demo();
    h.key(b'S' as u16, Mods::CTRL);
    assert!(h.st().export.open() && h.s.find("Save video").is_some());
    let st = h.st();
    st.export.choice.short_side = 720;
    st.export.choice.fps = 30;
    h.s.settle(&mut h.p);
    let (p, c) = { let st = h.st(); (st.p(), st.export.choice.clone()) };
    let plan = p.export_plan(&c, 0);
    assert_eq!((plan.width, plan.height, plan.fps), (1280, 720, (30, 1)));
    h.key(vk::ESCAPE, Mods::NONE);
    assert!(!h.st().export.open());
}
#[test]
fn all_of_thousands_chosen_stays_quick() {
    let mut p = project(&std::env::temp_dir(), false);
    for i in 0..1500 {
        let a = i as f64 * 0.012;
        let t = p.tracks.iter().find(|t| t.family == Family::Blur).unwrap().id;
        p.items.push(std::sync::Arc::new(Item { track: t, ..Item::new(a, a + 0.01, What::Blur(BlurBox { rect: Rect::new(0.1, 0.1, 0.1, 0.1) })) }));
    }
    let mut h = Hand::new(p);
    h.key(b'A' as u16, Mods::CTRL);
    assert!(h.st().chosen.items.len() > 1500);
    let from = std::time::Instant::now();
    for i in 0..20 { h.s.ui_move(&mut h.p, vec2(400. + i as f32 * 10., 700.)); }
    let each = from.elapsed().as_secs_f64() / 20.;
    eprintln!("a frame with all of 1500 chosen: {:.1} ms (a debug build)", each * 1000.);
    assert!(each < 0.12, "{each}");
}
#[test]
fn a_track_is_renamed_in_place() {
    let mut h = Hand::demo();
    let at = h.s.find("LAYERS").unwrap();
    let row = vec2(at.x + 60., at.bottom() + 25.);
    h.click(row); h.click(row);
    h.key(b'A' as u16, Mods::CTRL);
    h.s.type_text(&mut h.p, "Sparks");
    h.key(vk::RETURN, Mods::NONE);
    assert_eq!(h.st().p().tracks[0].name.as_deref(), Some("Sparks"));
    // The keyboard is the timeline's again.
    h.key(b'S' as u16, Mods::NONE);
    assert_eq!(h.st().p().tracks[0].name.as_deref(), Some("Sparks"));
}
#[test]
fn a_picture_has_layers_and_no_time() {
    let mut p = Project::new(vec![Source { file: "C:\\none.png".into(), width: 1600, height: 900, still: true, ..Source::default() }]);
    let i = p.new_image("C:\\fire.png", 160, 160, 0.2, 0.);
    let id = i.id;
    p = p.with(i);
    let mut h = Hand::new(p);
    assert!(h.s.find("Save").is_some());
    let row = h.s.find("fire").unwrap().center();
    h.click(row);
    assert_eq!(h.st().chosen.items, [id]);
    h.st().set_mode(Mode::Simple);
    h.s.settle(&mut h.p);
    assert!(h.s.find("Crop").is_some());
}
#[test]
fn a_player_moves_the_playhead_and_its_picture_shows() {
    let mut h = Hand::demo();
    let Ok(gpu) = rune_media::Gpu::new(None) else { return };
    let w = h.s.ui.waker();
    let st = h.st();
    st.player = crate::playback::Player::new(&gpu, st.p(), (640, 360), std::sync::Arc::new(move || w.wake())).ok();
    st.gpu = Some(gpu);
    assert!(h.st().player.is_some());
    let run = |h: &mut Hand, ms: u64| { let from = std::time::Instant::now(); while from.elapsed().as_millis() < ms as u128 { h.s.frame(&mut h.p, 16.); std::thread::sleep(std::time::Duration::from_millis(10)); } };
    run(&mut h, 800);
    h.key(vk::SPACE, Mods::NONE);
    run(&mut h, 1500);
    assert!(h.st().playing && h.st().playhead > 0.2, "{}", h.st().playhead);
    assert!(h.st().viewer.shows(), "the player's picture could not be opened by the window");
    if let Some(f) = std::env::var_os("RUNE_TEST_OUT") { h.s.png(std::path::Path::new(&f).join("playing.png")).unwrap(); }
    h.key(vk::SPACE, Mods::NONE);
    let at = h.st().playhead;
    run(&mut h, 200);
    assert!(!h.st().playing);
    near(h.st().playhead, at, 0.1);
    // An edit while it stands reaches the player: a seek past the new end stops there.
    h.st().edit(|p| p.without_parts(&[1, 2], true).unwrap());
    h.key(vk::END, Mods::NONE);
    near(h.st().playhead, 7.2, 1e-6);
}
#[test]
fn an_edit_is_kept_and_offered_again() {
    use super::Host;
    let folder = std::env::temp_dir().join(format!("rune-editor-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("shot.png");
    rune_media::startup().unwrap();
    rune_media::save_png(&file, &rune_media::Image { width: 320, height: 180, pixels: vec![200; 320 * 180 * 4] }).unwrap();
    rune_core::text::set_language("en");
    let open_as = |file: &std::path::Path, go_on: bool| {
        let mut s = Stage::new(1320., 742., 1., Theme::own()).unwrap();
        s.ui.language_changed();
        let e = super::Editor::open(file, Host { waker: s.ui.waker(), settings: Default::default(), go_on });
        let mut p = Page { e, outs: vec![], frames: 0 };
        for _ in 0..300 { s.frame(&mut p, 16.); if s.find("Crop").is_some() || s.find("Transitions").is_some() { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
        Hand { s, p }
    };
    let open = |file: &std::path::Path| open_as(file, false);
    let mut h = open(&file);
    assert!(h.st().is_picture() && !h.st().ask_draft);
    let i = h.st().p().new_image("C:\\fire.png", 160, 160, 0.2, 0.);
    h.st().add(i);
    // A quiet second later it is on the disk, though nobody asked.
    for _ in 0..90 { h.s.frame(&mut h.p, 16.); }
    std::thread::sleep(std::time::Duration::from_millis(400));
    assert_eq!(Drafts::standard().load(&file, 0.).map(|d| d.items.len()), Some(1));
    drop(h);
    let mut h = open(&file);
    assert!(h.st().ask_draft && h.st().p().items.is_empty());
    let yes = h.s.find("Continue").unwrap().center();
    h.click(yes);
    assert_eq!(h.st().p().items.len(), 1);
    // Saved as a picture of its own: the edit stays, and says so.
    super::export::open(h.st());
    h.s.settle(&mut h.p);
    let save = h.s.find("Save").unwrap().center();
    h.click(save);
    for _ in 0..400 { h.s.frame(&mut h.p, 16.); if !h.st().export.busy() { break; } std::thread::sleep(std::time::Duration::from_millis(20)); }
    let made = h.p.outs.iter().find_map(|o| if let Out::Saved(f) = o { Some(f.clone()) } else { None });
    let made = made.expect("a file was made");
    let i = rune_media::load_image(&made).unwrap();
    assert_eq!((i.width, i.height), (320, 180));
    drop(h);
    let kept = |file: &std::path::Path| Drafts::standard().all().into_iter().find(|k| k.clip == file);
    assert_eq!(kept(&file).unwrap().made, Some(made.clone()));
    // Chosen on the page of edits it goes on at once; looked at and closed, nothing about it is new.
    let was = kept(&file).unwrap();
    let mut h = open_as(&file, true);
    assert!(!h.st().ask_draft && h.st().p().items.len() == 1 && !h.st().history.can_undo());
    for _ in 0..90 { h.s.frame(&mut h.p, 16.); }
    drop(h);
    assert_eq!(kept(&file), Some(was));
    let _ = std::fs::remove_dir_all(folder);
}
#[test]
fn an_open_menu_has_the_keys_first() {
    let mut h = Hand::demo();
    let at = h.part(1).center();
    h.s.right_click(&mut h.p, at);
    assert_eq!(h.st().chosen.parts, [1]);
    assert!(h.s.find("Freeze").is_some());
    h.key(vk::ESCAPE, Mods::NONE);
    assert_eq!(h.st().chosen.parts, [1], "Esc closed the menu and nothing else");
    h.key(vk::ESCAPE, Mods::NONE);
    assert!(h.st().chosen.parts.is_empty());
}
#[test]
fn the_cards_come_when_they_are_wanted() {
    let mut h = Hand::demo();
    (h.st().memory.drawer, h.st().memory.about) = (false, false);
    h.s.settle(&mut h.p);
    let alone = h.st().viewer.at;
    assert!(h.s.find("Search").is_none() && h.s.find("Resolution").is_none());
    // A tool under the picture opens its card, and again puts it away.
    let effects = h.s.find("Effects").unwrap().center();
    h.click(effects);
    h.s.wait(&mut h.p, 300.);
    assert!(h.st().memory.drawer && h.s.find("Search").is_some());
    let at = h.s.find("Close").unwrap().center();
    h.click(at);
    assert!(!h.st().memory.drawer);
    // What is chosen has its properties, for as long as it is.
    let arrow = h.item(|i| matches!(i.what, What::Shape(_)));
    h.st().choose(arrow, false);
    h.s.wait(&mut h.p, 300.);
    assert!(h.st().viewer.at.center().x < alone.center().x, "the picture makes room");
    h.key(vk::ESCAPE, Mods::NONE);
    h.s.wait(&mut h.p, 300.);
    assert_eq!(h.st().viewer.at.center().x, alone.center().x);
}

/// What shows only under the pointer must still be there when the press on it ends, on every tab and in both editors.
#[test]
fn no_button_goes_away_under_a_press() {
    let mut h = Hand::demo();
    for tab in Tab::all(false) {
        (h.st().memory.tab, h.st().memory.drawer) = (*tab, true);
        h.s.wait(&mut h.p, 300.);
        assert_eq!(h.s.lost_presses(&mut h.p), Vec::<String>::new(), "{tab:?}");
    }
}
