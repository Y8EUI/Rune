//! What the captions, the texts and the drawing do to the edit, without a graphics card.
use super::*;
use crate::export::About;
use crate::ui::state::{Mode, Page, Tab, Tool, View};
use crate::ui::{draw, inspector, text_edit};
use rune_core::settings::Settings;

/// Wine's DirectWrite falls over when several threads make fonts at once: one window at a time.
static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Window { st: EditorState, part: fn(&mut Ui, &mut EditorState) }
impl App for Window { fn frame(&mut self, ui: &mut Ui) { ui.col(lay().fill(), |ui| (self.part)(ui, &mut self.st)); } }
fn window(part: fn(&mut Ui, &mut EditorState)) -> (Stage, Window) {
    let s = Stage::new(700.0, 700.0, 1.0, Theme::own()).unwrap();
    let tracks = ["Mix", "Game", "Discord", "Microphone"].map(String::from).to_vec();
    let p = Project::new(vec![rune_core::edit::Source { file: "C:\\no clip.mp4".into(), seconds: 30., width: 1920, height: 1080, fps: 60., tracks, ..Default::default() }]);
    let mut st = EditorState::new("C:\\no clip.mp4".as_ref(), p, About::default(), Settings::default(), s.ui.waker(), None);
    st.demo = true;
    st.memory = Default::default();
    st.memory.mode = Mode::Advanced;
    st.memory.tab = Tab::Captions;
    (s, Window { st, part })
}
fn said(start: f64, end: f64, text: &str, source: &str) -> Caption { Caption { start, end, text: text.into(), source: Some(source.into()), ..Caption::default() } }
fn run(lines: Vec<Caption>, only: bool, heard: &[&str]) -> Run {
    let (tell, told) = channel();
    Run { told, tell, cancel: Cancel::default(), job: None, fetching: false, along: 1., pieces: vec![], done: 0., total: 1., lines, heard: heard.iter().map(|s| s.to_string()).collect(), only }
}
fn shown(st: &EditorState) -> Vec<Arc<Item>> { let mut v: Vec<_> = st.p().items.iter().filter(|i| is_caption(i)).cloned().collect(); v.sort_by(|a, b| a.start.total_cmp(&b.start)); v }

#[test]
fn a_run_becomes_captions_on_two_rows_and_voices_turn_off_and_on() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (_s, mut w) = window(|_, _| {});
    let st = &mut w.st;
    let lines = vec![said(1., 3., "okay push left", "Game"), said(2., 4., "he is one shot", "Microphone"), said(6., 7., "get back here", CHARACTERS), said(8., 9.5, "nice one", "Microphone")];
    finish(st, run(lines, false, &["Game", CHARACTERS, "Microphone"]));
    let all = shown(st);
    assert_eq!(all.len(), 3);
    assert_eq!(st.p().off_captions.len(), 1, "the game's own characters stay aside");
    assert_eq!(st.chosen.items.len(), 3, "all are chosen, to be restyled together");
    let (a, b) = (all[0].bounds().unwrap(), all[1].bounds().unwrap());
    assert!(b.bottom() < a.y + 1e-9, "said at once they stand over each other");
    assert!((a.bottom() - (1. - rules::BOTTOM)).abs() < 1e-6);
    assert_ne!(all[0].track, all[1].track);
    assert_eq!(all[0].track, all[2].track, "a row is one track");

    // One voice off: the other comes down to the bottom row; undo and its own switch bring it back.
    turn(st, "Game", true);
    let left = shown(st);
    assert_eq!(left.len(), 2);
    assert!((left[0].bounds().unwrap().bottom() - (1. - rules::BOTTOM)).abs() < 1e-6);
    assert!(!voice_on(st, "Game", true) && voice_on(st, "Microphone", true));
    st.choose_items(left.iter().map(|i| i.id).collect());
    inspector::restyle(st, "color", |x| x.color = "#3DDC84".into());
    turn(st, "Game", true);
    let back = shown(st);
    assert_eq!(back.len(), 3);
    assert_eq!(back[0].text().unwrap().color, "#3DDC84", "it looks like the ones shown now");

    // Nothing heard: the captions there are stay.
    finish(st, run(vec![], false, &["Game"]));
    assert_eq!(shown(st).len(), 3);
    // A second run takes their place, typed texts stay.
    let own = Item::new(0., 5., What::Text(Line { text: "GG".into(), rect: Rect::new(0.1, 0.1, 0.2, 0.1), ..Line::default() }));
    st.add(own);
    finish(st, run(vec![said(1., 2., "again", "Game")], false, &["Game"]));
    assert_eq!((shown(st).len(), st.p().items.len()), (1, 2));
}

#[test]
fn lines_are_read_split_joined_and_replaced_in_the_list() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    rune_core::text::set_language("en");
    let (mut s, mut w) = window(pane);
    finish(&mut w.st, run(vec![said(1., 5., "push left now friends", "Game"), said(6., 8., "nice left", "Microphone")], false, &["Game", "Microphone"]));
    s.settle(&mut w);
    let r = s.find("push left now friends").expect("the line is listed");
    s.click(&mut w, r.center());
    assert_eq!(w.st.chosen.items.len(), 1);
    assert!((w.st.source() - 1.).abs() < 0.1, "a press goes to it");
    // Cut where the playhead is, between two words.
    w.st.seek(3.1);
    s.settle(&mut w);
    let r = s.find(&t("editor.captions.split")).expect("the line in hand can be cut");
    s.click(&mut w, r.center());
    let all = shown(&w.st);
    assert_eq!(all.iter().map(|i| i.text().unwrap().text.clone()).collect::<Vec<_>>(), ["push left", "now friends", "nice left"]);
    assert!((all[0].end - all[1].start).abs() < 1e-9 && all[1].end == 5.);
    // And one again.
    let r = s.find(&t("editor.captions.join")).unwrap();
    let id = all[0].id;
    w.st.choose(id, false);
    s.settle(&mut w);
    let _ = r;
    let r = s.find(&t("editor.captions.join")).unwrap();
    s.click(&mut w, r.center());
    let all = shown(&w.st);
    assert_eq!(all[0].text().unwrap().text, "push left now friends");
    assert_eq!((all.len(), all[0].start, all[0].end), (2, 1., 5.));
    assert_eq!(all[0].text().unwrap().words.as_ref().unwrap().len(), 4);

    // Found and replaced everywhere, in one step.
    let r = s.find(&t("editor.captions.replace")).unwrap();
    s.click(&mut w, r.center());
    let r = s.find(&t("editor.captions.find")).unwrap();
    s.click(&mut w, r.center());
    s.type_text(&mut w, "LEFT");
    let r = s.find(&t("editor.captions.replaceWith")).unwrap();
    s.click(&mut w, r.center());
    s.type_text(&mut w, "right");
    let r = s.find(&t("editor.captions.replaceAll")).unwrap();
    s.click(&mut w, r.center());
    assert_eq!(shown(&w.st).iter().map(|i| i.text().unwrap().text.clone()).collect::<Vec<_>>(), ["push right now friends", "nice right"]);
    w.st.undo();
    assert_eq!(shown(&w.st)[1].text().unwrap().text, "nice left");
}

fn viewer(ui: &mut Ui, st: &mut EditorState) {
    let view = View { picture: rect(30.0, 30.0, 640.0, 360.0), area: vec2(700.0, 700.0), frame: (1920., 1080.), source: st.source() };
    ui.stack(lay().fill(), |ui| { draw::overlay(ui, st, &view); text_edit::overlay(ui, st, &view); });
}
#[test]
fn a_text_is_typed_on_the_picture_in_one_step() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    rune_core::text::set_language("ar");
    let (mut s, mut w) = window(viewer);
    text_edit::add(&mut w.st, Some(TextStyle::Box));
    s.settle(&mut w);
    s.type_text(&mut w, "لقطة ");
    s.type_text(&mut w, "GG رائعة");
    let i = w.st.one().expect("it is chosen");
    let x = i.text().unwrap().clone();
    assert_eq!((x.text.as_str(), x.style), ("لقطة GG رائعة", TextStyle::Box));
    assert!((x.rect.middle().x - 0.5).abs() < 0.01, "its box grows about its middle");
    let r = s.find(&t("editor.done")).unwrap();
    s.click(&mut w, r.center());
    assert!(w.st.typing.is_none());
    w.st.undo();
    assert!(w.st.p().items.is_empty(), "the text and its words are one step");
    w.st.redo();
    assert_eq!(w.st.p().items[0].text().unwrap().text, "لقطة GG رائعة");
    // Left empty, it never was.
    text_edit::add(&mut w.st, None);
    s.settle(&mut w);
    text_edit::stop(&mut w.st);
    assert_eq!(w.st.p().items.len(), 1);
}

#[test]
fn lines_shapes_and_the_rubber() {
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (mut s, mut w) = window(viewer);
    w.st.use_tool(Tool::Draw);
    s.settle(&mut w);
    for y in [100.0, 200.0] { s.drag(&mut w, vec2(100.0, y), vec2(500.0, y)); }
    let p = w.st.p();
    let What::Stroke(x) = &p.items[0].what else { panic!("a drawing") };
    assert_eq!((p.items.len(), x.strokes.len()), (1, 2), "lines made one after another are one drawing");
    assert!((p.items[0].length() - 5.).abs() < 1e-6);
    // The rubber goes through the first line's middle.
    w.st.draw.pen = draw::Pen::Eraser;
    s.drag(&mut w, vec2(300.0, 80.0), vec2(300.0, 120.0));
    let p = w.st.p();
    let What::Stroke(x) = &p.items[0].what else { panic!("a drawing") };
    assert!(x.strokes.len() >= 3, "{} pieces", x.strokes.len());
    // A shape is chosen as it is drawn, and its tool put down.
    w.st.use_tool(Tool::Shape(ShapeKind::Arrow));
    s.settle(&mut w);
    s.drag(&mut w, vec2(100.0, 300.0), vec2(300.0, 350.0));
    assert_eq!((w.st.page(), w.st.tool, w.st.p().items.len()), (Page::Shape, Tool::Select, 2));
    w.st.use_tool(Tool::Blur);
    s.settle(&mut w);
    s.drag(&mut w, vec2(400.0, 300.0), vec2(500.0, 350.0));
    let b = w.st.one().and_then(|i| i.bounds()).unwrap();
    assert!((b.w - 100. / 640.).abs() < 0.01 && (b.h - 50. / 360.).abs() < 0.01);
}
