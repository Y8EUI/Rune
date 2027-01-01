//! Pictures of the library, the properties, the captions and the drawing, to look at: `cargo test -p rune-editor panels -- --ignored`.
use super::*;
use crate::ui::demo::{Page as Window, editor, project};
use crate::ui::state::{Mode, Tab};
use rune_core::text::set_language;
use std::path::PathBuf;

fn rest(s: &mut Stage, w: &mut Window) {
    for n in 0..150 {
        s.settle(w);
        std::thread::sleep(std::time::Duration::from_millis(40));
        s.frame(w, 16.);
        if n > 6 && !w.0.state().pictures.busy() { break; }
    }
    s.settle(w);
}
fn item(st: &EditorState, f: fn(&What) -> bool) -> Id { st.p().items.iter().find(|i| f(&i.what)).map_or(0, |i| i.id) }

fn simple(st: &mut EditorState, tile: Tile) { st.set_mode(Mode::Simple); crate::ui::simple::press(st, tile); }

type Set = fn(&mut EditorState);
type Act = fn(&mut Stage, &mut Window);
const NOTHING: Act = |_, _| {};
/// Name, the window's height, what is chosen, what is done then.
const SHOTS: &[(&str, f32, Set, Act)] = &[
    ("lib-media", 900., |st| st.memory.tab = Tab::Media, NOTHING),
    ("lib-sound", 900., |st| st.memory.tab = Tab::Sound, NOTHING),
    ("lib-text", 900., |st| st.memory.tab = Tab::Text, NOTHING),
    ("lib-captions", 900., |st| { st.memory.tab = Tab::Captions; st.playhead = 5.; }, NOTHING),
    ("lib-effects", 900., |st| st.memory.tab = Tab::Effects, NOTHING),
    ("lib-transitions", 900., |st| { st.memory.tab = Tab::Transitions; st.playhead = 9.; }, NOTHING),
    ("lib-colour", 900., |st| { st.memory.tab = Tab::Colour; st.choose_part(2, false); st.inspector.tabs.insert(Page::Part, 1); }, NOTHING),
    ("lib-draw", 900., |st| { st.memory.tab = Tab::Draw; st.use_tool(Tool::Draw); }, NOTHING),
    ("part-speed", 900., |st| { st.playhead = 8.; st.change_parts("x", |_| {}); st.choose_part(1, false); st.change_parts("r", |k| k.ramp = true); }, NOTHING),
    ("part-sound", 900., |st| { st.choose_part(0, false); st.inspector.tabs.insert(Page::Part, 2); }, NOTHING),
    ("part-picture", 900., |st| { st.choose_part(0, false); st.change_parts("z", |k| k.zoom = Some(zoom::about(Point { x: 0.4, y: 0.4 }, 0.5, 0.5))); st.inspector.tabs.insert(Page::Part, 3); }, NOTHING),
    ("text", 900., |st| { let i = item(st, |w| matches!(w, What::Text(x) if x.group.is_none())); st.choose(i, false); }, NOTHING),
    ("text-motion", 900., |st| { let i = item(st, |w| matches!(w, What::Text(x) if x.group.is_none())); st.choose(i, false); st.inspector.tabs.insert(Page::Text, 1); }, NOTHING),
    ("text-place", 900., |st| { let i = item(st, |w| matches!(w, What::Text(x) if x.group.is_none())); st.choose(i, false); st.inspector.tabs.insert(Page::Text, 2); }, NOTHING),
    ("shape", 900., |st| { st.playhead = 3.; let i = item(st, |w| matches!(w, What::Shape(_))); st.choose(i, false); }, NOTHING),
    ("image", 900., |st| { st.playhead = 13.; let i = item(st, |w| matches!(w, What::Image(x) if x.cut.mask == Mask::Rounded)); st.choose(i, false); item::change_key(st, "#3DDC84"); }, NOTHING),
    ("effect", 900., |st| { let i = item(st, |w| matches!(w, What::Effect(_))); st.choose(i, false); }, NOTHING),
    ("sound", 900., |st| { let i = item(st, |w| matches!(w, What::Sound(_))); st.choose(i, false); }, NOTHING),
    ("track", 900., |st| st.choose_track(2, None), NOTHING),
    ("mixed", 900., |st| st.choose_all(), NOTHING),
    ("facts", 900., |_| {}, NOTHING),
    ("typing", 900., |st| { st.memory.tab = Tab::Text; st.playhead = 10.; text_edit::add(st, Some(TextStyle::Tube)); }, |s, w| { rest(s, w); s.type_text(w, "لقطة GG رائعة"); rest(s, w); }),
    ("captions", 742., |st| { st.edit(|p| p.without(&p.items.iter().filter(|i| i.text().is_some_and(|x| x.group.is_some())).map(|i| i.id).collect::<Vec<_>>())); captions::open(st); }, NOTHING),
    ("voices", 900., |st| {
        st.memory.tab = Tab::Captions;
        st.edit(|p| { let mut p = p.clone(); p.heard_sources = ["Game", "Discord", "Microphone"].map(String::from).to_vec(); for (n, i) in p.items.iter_mut().enumerate() { if i.text().is_some_and(|x| x.group.is_some()) && let What::Text(x) = &mut Arc::make_mut(i).what { x.source = Some(["Game", "Microphone"][n % 2].into()); } } p });
        captions::open(st);
    }, NOTHING),
    ("lines", 900., |st| {
        st.memory.tab = Tab::Captions; st.playhead = 5.;
        st.edit(|p| { let mut p = p.clone(); p.heard_sources = ["Game", "Discord", "Microphone"].map(String::from).to_vec(); for (n, i) in p.items.iter_mut().enumerate() { if i.text().is_some_and(|x| x.group.is_some()) && let What::Text(x) = &mut Arc::make_mut(i).what { x.source = Some(["Game", "Microphone"][n % 2].into()); } } p });
    }, |s, w| {
        for icon in ["editor.captions.byVoice", "editor.captions.replace"] { if let Some(r) = s.find(&t(icon)) { s.click(w, r.center()); } }
        let line = names::item(w.0.state().p().items.iter().filter(|i| i.text().is_some_and(|x| x.group.is_some())).nth(1).unwrap());
        for _ in 0..2 { if let Some(r) = s.find(&line) { s.click(w, r.center()); } }
        rest(s, w);
    }),
    ("fonts", 900., |st| { let i = item(st, |w| matches!(w, What::Text(x) if x.group.is_none())); st.choose(i, false); }, |s, w| { if let Some(r) = s.find("Segoe UI") { s.click(w, r.center()); } rest(s, w); }),
    ("s-speed", 742., |st| simple(st, Tile::Speed), NOTHING),
    ("s-text", 742., |st| { simple(st, Tile::Frame); let i = item(st, |w| matches!(w, What::Text(x) if x.group.is_none())); st.choose(i, false); }, NOTHING),
    ("s-captions", 742., |st| { st.edit(|p| p.without(&p.items.iter().filter(|i| i.text().is_some_and(|x| x.group.is_some())).map(|i| i.id).collect::<Vec<_>>())); simple(st, Tile::Captions); st.captions.open = false; }, NOTHING),
    ("s-frame", 742., |st| { simple(st, Tile::Frame); st.edit(|p| p.reframed(|q| q.frame = Some(Frame::vertical(FrameKind::Fill)))); }, NOTHING),
    ("s-sound", 742., |st| simple(st, Tile::Sound), NOTHING),
    ("s-colours", 742., |st| simple(st, Tile::Colours), NOTHING),
    ("s-crop", 742., |st| { let s = Source { seconds: 0., still: true, ..st.p().sources[0].clone() }; st.history = History::new(Project::new(vec![s])); st.playhead = 0.; simple(st, Tile::Crop); st.edit(|p| p.reframed(|q| q.crop = Some(Rect::new(0.2, 0.1, 0.45, 0.8)))); }, NOTHING),
    ("drawing", 900., |st| { st.memory.tab = Tab::Draw; st.playhead = 10.; st.use_tool(Tool::Draw); }, |s, w| {
        let a = vec2(640., 260.);
        s.point(w, a); s.press(w);
        for i in 0..40 { let k = i as f32; s.ui_move(w, a + vec2(k * 6., 40. * (k * 0.3).sin())); }
        s.release(w);
        rest(s, w);
    }),
];

#[test]
#[ignore = "makes pictures to look at"]
fn panels() {
    let _ = rune_media::startup();
    let out = PathBuf::from(std::env::var_os("RUNE_TEST_OUT").unwrap_or_else(|| std::env::temp_dir().into()));
    let _ = std::fs::create_dir_all(&out);
    let only = std::env::var("RUNE_DEMO").unwrap_or_default();
    let langs = std::env::var("RUNE_DEMO_LANG").unwrap_or_else(|_| "ar,en".into());
    for (name, h, set, act) in SHOTS { for lang in langs.split(',') {
        if !only.is_empty() && !only.split(',').any(|o| o == *name) { continue; }
        set_language(lang);
        let theme = if std::env::var_os("RUNE_DEMO_LIGHT").is_some() { Theme::custom(Color::rgb(0xF7D6DE), Some(Color::rgb(0xD6E8F7))) } else { Theme::own() };
        let mut s = Stage::new(1400., *h, 1.0, theme).unwrap();
        let mut w = Window(editor(&out, project(&out, lang == "ar"), s.ui.waker()));
        { let st = w.0.state(); st.set_mode(Mode::Advanced); st.playhead = 2.4; set(st); }
        s.ui.language_changed();
        rest(&mut s, &mut w);
        act(&mut s, &mut w);
        s.png(out.join(format!("{name}-{lang}.png"))).unwrap();
        eprintln!("{name}-{lang}: cut {:?}", s.cut_words());
    } }
}

/// An effect pressed comes to the playhead; dragged onto the timeline it starts where it was let go.
#[test]
fn tiles_are_pressed_and_dragged_onto_the_edit() {
    let _ = rune_media::startup();
    let out = std::env::temp_dir();
    let mut s = Stage::new(1400., 900., 1.0, Theme::own()).unwrap();
    let mut w = Window(editor(&out, project(&out, false), s.ui.waker()));
    { let st = w.0.state(); st.set_mode(Mode::Advanced); st.playhead = 2.4; st.memory.tab = Tab::Effects; }
    s.ui.language_changed();
    s.settle(&mut w);
    let glow = s.find(&names::effect(EffectKind::Halo)).expect("the effects show");
    let count = w.0.state().p().items.len();
    s.click(&mut w, glow.center());
    let i = w.0.state().one().expect("it is chosen");
    let before = w.0.state().p().items.len();
    assert_eq!((before, i.start), (count + 1, 2.4));

    let fx = s.find(&names::effect(EffectKind::Tape)).expect("the effects show");
    s.drag(&mut w, fx.center(), vec2(900., 760.));
    let e = w.0.state().one().expect("the effect is chosen");
    assert!(matches!(&e.what, What::Effect(e) if e.kind == EffectKind::Tape) && e.start > 5., "{:?}", e.start);
    // Its strength on its slider's page, and back in one step.
    w.0.state().undo();
    assert_eq!(w.0.state().p().items.len(), before);
}
