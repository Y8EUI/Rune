//! The editor on made-up media, drawn off-screen as a picture (debug builds): `RUNE_DEMO_PICTURE` is the clip's picture, if set.
use super::state::EditorState;
use super::{Editor, View};
use crate::export::About;
use rune_core::edit::*;
use rune_core::packet::Codec;
use rune_core::settings::Settings;
use rune_media::Gpu;
use rune_uikit::{App, Ui, Waker};
use std::path::{Path, PathBuf};

pub struct Page(pub Editor);
impl App for Page { fn frame(&mut self, ui: &mut Ui) { self.0.show(ui); } }

/// A clip's picture: the one that is given, else a landscape at night.
fn picture(folder: &Path) -> PathBuf {
    if let Some(p) = std::env::var_os("RUNE_DEMO_PICTURE") { return p.into(); }
    let file = folder.join("rune-demo.png");
    let (w, h) = (1280u32, 720u32);
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h { for x in 0..w {
        let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
        let hill = |f: f32, a: f32, b: f32| v > b + a * (u * f).sin() + a * 0.5 * (u * f * 2.7 + 1.).cos();
        let sun = ((u - 0.68).powi(2) * 3.1 + (v - 0.42).powi(2)).sqrt();
        let c = if hill(9., 0.05, 0.82) { [38., 24., 34.] } else if hill(5., 0.07, 0.68) { [74., 44., 58.] } else if hill(3., 0.09, 0.56) { [122., 72., 78.] }
            else if sun < 0.075 { [255., 226., 178.] } else { let g = (0.35 / (sun + 0.15)).min(1.6); [46. + 120. * v + 50. * g, 44. + 40. * v + 34. * g, 92. - 10. * v + 8. * g] };
        px.extend([c[2] as u8, c[1] as u8, c[0] as u8, 255]);
    } }
    let _ = rune_media::save_png(&file, &rune_media::Image { width: w, height: h, pixels: px });
    file
}

fn text(p: &Project, a: f64, b: f64, words: &str, at: (f64, f64, f64, f64), style: TextStyle, color: &str, group: Option<Id>) -> Item {
    let _ = p;
    Item::new(a, b, What::Text(Text { text: words.into(), rect: Rect::new(at.0, at.1, at.2, at.3), color: color.into(), size: 0.075, style, font: "segoe".into(), group, ..Text::default() }))
}

/// An edit with one of everything.
pub fn project(folder: &Path, ar: bool) -> Project {
    let pic = picture(folder).to_string_lossy().into_owned();
    let tracks = ["Mix", "Game", "Discord", "Microphone"].map(String::from).to_vec();
    let mut p = Project::new(vec![Source { file: pic.clone(), seconds: 24., width: 1920, height: 1080, fps: 60., tracks, hdr: false, still: true }]);
    p = p.split_at(7.2).unwrap().split_at(15.).unwrap();
    p = p.with_parts(&[1], |k| k.speed = 2.);
    p = p.with_parts(&[2], |k| k.look = Some(Look::Dusk));
    p = p.with_transition(Some(1), Transition::Fade);
    let g = Some(new_id());
    let lines: [&str; 5] = if ar { ["غطني من التلة", "شفتوها كلكم؟", "لا أحد يتحرك", "بقيت عشر ثوان", "هذه نحتفظ بها"] } else { ["Cover the ridge", "Did you see it?", "Nobody move", "Ten seconds left", "Keep this one"] };
    for (i, l) in lines.iter().enumerate() { p = p.with(text(&p, 1. + 3.4 * i as f64, 3.6 + 3.4 * i as f64, l, (0.3, 0.8, 0.4, 0.09), TextStyle::Edge, "#FFD9A0", g)); }
    p = p.with(text(&p, 0., 9., if ar { "لحظة الموسم" } else { "Play of the season" }, (0.06, 0.08, 0.3, 0.12), TextStyle::Band, "#FFFFFF", None));
    let arrow = Item::new(2., 12., What::Shape(Shape { kind: ShapeKind::Arrow, from: Point { x: 0.42, y: 0.62 }, to: Point { x: 0.6, y: 0.46 }, color: "#FFB45C".into(), width: 0.01 }));
    p = p.with(arrow.with_key(Key { at: 1., prop: Prop::Opacity, a: 0., b: 0., ease: Ease::Smooth }).with_key(Key { at: 3., prop: Prop::Opacity, a: 1., b: 0., ease: Ease::Smooth }));
    p = p.with(Item::new(4., 16., What::Image(Image { file: pic.clone(), rect: Rect::new(0.76, 0.5, 0.1, 0.178), cut: Cut::default() })));
    p = p.with(Item::new(13., 21., What::Image(Image { file: pic, rect: Rect::new(0.62, 0.08, 0.3, 0.3), cut: Cut { mask: Mask::Rounded, ..Cut::default() } })));
    p = p.with(Item::new(0., 6., What::Blur(BlurBox { rect: Rect::new(0.68, 0.72, 0.24, 0.16) })));
    p = p.with(Item::new(6., 9., What::Effect(Effect { kind: EffectKind::Halo, strength: 0.6, speed: 1. })));
    let out = p.output();
    p = p.with(Item::new(0., out, What::Sound(Sound { file: "kairos:sound/riser".into(), file_seconds: 200., fade_in: 1.2, fade_out: 2.5, ..Sound::default() })));
    p = p.with(Item::new(5., 5.8, What::Sound(Sound { file: "kairos:sound/boom".into(), file_seconds: 1.4, kind: SoundKind::Kairos, ..Sound::default() })));
    p.markers = vec![3., 11.5];
    p
}

/// The editor on it, with no player: its picture is a still.
pub fn editor(folder: &Path, p: Project, waker: Waker) -> Editor {
    let gpu = Gpu::new(None).ok();
    let mut st = EditorState::new(&folder.join("Northwind 2026-11-28 22-41-07.mp4"), p, About { codec: Some(Codec::Av1), kbps: 24_000, ..About::default() }, Settings::default(), waker.clone(), None);
    st.pictures = super::pictures::Pictures::new(gpu, std::sync::Arc::new(move || waker.wake()));
    st.demo = true;
    st.waves.make_up();
    st.memory = super::Memory { drawer: true, about: true, ..Default::default() };
    Editor::on(st)
}
#[cfg(test)]
mod tests {
    use super::super::state::{Mode, Tab, Tile};
    use super::*;
    use rune_core::text::set_language;
    use rune_uikit::{Stage, Theme};

    /// Until everything made on other threads is there.
    fn rest(s: &mut Stage, p: &mut Page) {
        for _ in 0..200 {
            s.settle(p);
            std::thread::sleep(std::time::Duration::from_millis(30));
            s.frame(p, 16.);
            if !p.0.state().pictures.busy() { break; }
        }
        s.settle(p);
    }

    /// Draws the window's pictures into `RUNE_TEST_OUT`; one of them alone with `RUNE_DEMO=<name>`.
    #[test]
    #[ignore = "makes pictures to look at"]
    fn ui_pictures() {
        let _ = rune_media::startup();
        let out = PathBuf::from(std::env::var_os("RUNE_TEST_OUT").unwrap_or_else(|| std::env::temp_dir().into()));
        let _ = std::fs::create_dir_all(&out);
        let only = std::env::var("RUNE_DEMO").unwrap_or_default();
        type Set = fn(&mut EditorState);
        let shots: &[(&str, &str, f32, f32, Set)] = &[
            ("simple", "ar", 1320., 742., |st| { st.playhead = 2.4; st.chosen.parts = vec![0]; }),
            ("simple", "en", 1320., 742., |st| { st.playhead = 2.4; }),
            ("sheet", "ar", 1320., 742., |st| { st.playhead = 4.4; st.choose_part(1, false); st.tile = Some(Tile::Speed); }),
            ("studio", "ar", 1560., 900., |st| { st.set_mode(Mode::Advanced); st.playhead = 4.6; let i = st.p().items[6].id; st.choose(i, false); }),
            ("studio", "en", 1560., 900., |st| { st.set_mode(Mode::Advanced); st.playhead = 2.4; st.timeline.open = true; st.memory.tab = Tab::Effects; }),
            ("studio-small", "en", 1100., 680., |st| { st.set_mode(Mode::Advanced); st.playhead = 9.; st.choose_part(1, false); }),
            ("vertical", "en", 1560., 900., |st| { st.set_mode(Mode::Advanced); st.playhead = 2.4; st.set_frame(Some(FrameKind::Fill)); st.viewer.safe = true; st.history.push(st.p().keep_last(100.)); }),
            ("zoom", "ar", 1320., 742., |st| { st.playhead = 2.4; super::super::simple::press(st, Tile::Zoom); st.change_parts("z", |k| k.zoom = Some(Rect::new(0.3, 0.3, 0.45, 0.45))); }),
            ("tracks", "ar", 1560., 900., |st| { st.set_mode(Mode::Advanced); st.playhead = 9.4; st.timeline.show_tracks(); st.choose_track(1, None); }),
            ("menu", "en", 1560., 900., |st| { st.set_mode(Mode::Advanced); st.playhead = 2.4; }),
            ("full", "en", 1320., 742., |st| { st.playhead = 4.6; st.full = true; }),
            ("studio", "de", 1280., 720., |st| { st.set_mode(Mode::Advanced); st.playhead = 2.4; let i = st.p().items[5].id; st.choose(i, false); }),
            ("simple", "ru", 1040., 620., |st| { st.playhead = 2.4; st.tile = Some(Tile::Sound); }),
            ("least", "de", 720., 520., |st| { st.playhead = 2.4; }),
            ("least-studio", "ar", 720., 520., |st| { st.set_mode(Mode::Advanced); st.playhead = 2.4; }),
            ("usual", "de", 1000., 740., |st| { st.playhead = 2.4; st.choose_part(0, false); }),
            ("usual-studio", "ru", 1000., 740., |st| { st.set_mode(Mode::Advanced); st.playhead = 2.4; st.ask_draft = true; }),
            ("export", "ar", 1320., 742., |st| super::super::export::open(st)),
            ("export", "en", 1560., 900., |st| { st.set_mode(Mode::Advanced); super::super::export::open(st); st.export.choice.quality = Quality::Custom; st.export.choice.max_mb = 20; }),
            ("progress", "ar", 1320., 742., |st| { super::super::export::open(st); st.export.shown = Some(0.64); }),
            ("keys", "en", 1320., 900., |st| st.show_keys = true),
            ("leave", "ar", 1320., 742., |st| { st.ask_draft = true; st.ask_leave = true; }),
        ];
        let theme = match std::env::var("RUNE_DEMO_THEME").as_deref() { Ok("light") => Theme::custom(rune_uikit::Color::rgb(0xF7D6DE), Some(rune_uikit::Color::rgb(0xD6E8F7))), Ok("two") => Theme::custom(rune_uikit::Color::rgb(0x102040), Some(rune_uikit::Color::rgb(0x601030))), _ => Theme::own() };
        for (name, lang, w, h, set) in shots {
            if !only.is_empty() && !only.split(',').any(|o| o == *name || o == format!("{name}-{lang}")) { continue; }
            set_language(lang);
            let mut s = Stage::new(*w, *h, 1.0, theme.clone()).unwrap();
            let mut p = Page(editor(&out, project(&out, *lang == "ar"), s.ui.waker()));
            set(p.0.state());
            s.ui.language_changed();
            rest(&mut s, &mut p);
            if *name == "menu" { let at = p.0.state().timeline.place(Err(1)).center(); s.right_click(&mut p, at); rest(&mut s, &mut p); }
            s.png(out.join(format!("{name}-{lang}.png"))).unwrap();
            eprintln!("{name}-{lang}: cut {:?}", s.cut_words());
        }
    }
}
