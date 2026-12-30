//! Drawn under Wine without a window. With RUNE_TEST_OUT set the pictures are kept there (raw BGRA, "name-WxH.bgra") to be looked at.
use super::*;

struct Made { gpu: Arc<Gpu>, video: bool, kept: HashMap<(Lane, i64), Arc<super::Frame>> }
const W: u32 = 640;
const H: u32 = 360;
/// A test picture: a red disc on a grid of colours that tells left from right, with a bar that moves with time.
fn colour(x: f64, y: f64, t: f64, lane: Lane) -> [f64; 3] {
    let green = matches!(lane, Lane::Over(_));
    let d = ((x - 0.3) * 16. / 9.).hypot(y - 0.5);
    if d < 0.2 { return [0.9, 0.15, 0.1]; }
    if (x - (t / 10.).fract()).abs() < 0.01 { return [1.; 3]; }
    if green { return [0.05, 0.85, 0.1]; }
    if (x * 32.) as i32 % 4 == 0 && (y * 18.) as i32 % 4 == 0 { return [0.95, 0.95, 0.4]; }
    [0.15 + 0.5 * x, 0.25 + 0.3 * y, 0.6 - 0.4 * x]
}
impl Frames for Made {
    fn frame(&mut self, lane: Lane, _: &str, at: f64) -> Option<Arc<super::Frame>> {
        let key = (lane, (at * 60.).floor() as i64);
        if let Some(f) = self.kept.get(&key) { return Some(f.clone()); }
        let (w, h) = (W as usize, H as usize);
        let px = |x: usize, y: usize| colour((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64, at, lane);
        let texture = |format, w: u32, h: u32, pitch, data: &[u8]| -> Option<ID3D11Texture2D> {
            let desc = D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: format, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
            let init = D3D11_SUBRESOURCE_DATA { pSysMem: data.as_ptr() as _, SysMemPitch: pitch, SysMemSlicePitch: 0 };
            let mut t = None;
            unsafe { self.gpu.device.CreateTexture2D(&desc, Some(&init), Some(&mut t)).ok()?; }
            t
        };
        let f = if self.video {
            // Wine reads no NV12 in a shader: its two planes as two textures, which is what the views of one are.
            let luma = |c: [f64; 3]| 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
            let y: Vec<u8> = (0..w * h).map(|i| (16.5 + 219. * luma(px(i % w, i / w))) as u8).collect();
            let uv: Vec<u8> = (0..w * h / 4).flat_map(|i| { let c = px(i % (w / 2) * 2, i / (w / 2) * 2); let l = luma(c); [(128.5 + 224. * (c[2] - l) / 1.772) as u8, (128.5 + 224. * (c[0] - l) / 1.402) as u8] }).collect();
            let view = |t: ID3D11Texture2D| { let mut v = None; unsafe { self.gpu.device.CreateShaderResourceView(&t, None, Some(&mut v)).ok()?; } v };
            let (y, uv) = (view(texture(DXGI_FORMAT_R8_UNORM, W, H, W, &y)?)?, view(texture(DXGI_FORMAT_R8G8_UNORM, W / 2, H / 2, W, &uv)?)?);
            super::Frame { picture: y, colour: Some(uv), width: W, height: H, texture: (W, H), hdr: false, rotation: 0, at }
        } else {
            let data: Vec<u8> = (0..w * h).flat_map(|i| { let c = px(i % w, i / w).map(|v| (v * 255.) as u8); [c[2], c[1], c[0], 255] }).collect();
            super::Frame::new(&self.gpu, &texture(DXGI_FORMAT_B8G8R8A8_UNORM, W, H, W * 4, &data)?, (W, H), false, 0, at).ok()?
        };
        let f = Arc::new(f);
        self.kept.insert(key, f.clone());
        Some(f)
    }
}

struct Bench { c: Compositor, made: Made }
fn bench(video: bool) -> Option<Bench> {
    rune_win::com(true);
    let _ = rune_media::startup();
    let gpu = Gpu::new(None).inspect_err(|e| eprintln!("no Direct3D here: {e}")).ok()?;
    let c = Compositor::new(&gpu).inspect_err(|e| eprintln!("no compositor here: {e}")).ok()?;
    Some(Bench { c, made: Made { gpu, video, kept: HashMap::new() } })
}
impl Bench {
    fn shot(&mut self, name: &str, p: &Project, t: f64, size: (u32, u32)) -> Vec<u8> {
        let gpu = self.made.gpu.clone();
        let px = self.c.draw(p, t, size, &mut self.made).unwrap().pixels(&gpu).unwrap();
        if let Some(dir) = std::env::var_os("RUNE_TEST_OUT") { std::fs::write(std::path::Path::new(&dir).join(format!("{name}-{}x{}.bgra", size.0, size.1)), &px).unwrap(); }
        px
    }
}
pub fn at(px: &[u8], w: u32, x: f64, y: f64) -> [i32; 3] {
    let h = px.len() as u32 / 4 / w;
    let i = (((y * h as f64) as u32 * w + (x * w as f64) as u32) * 4) as usize;
    [px[i + 2] as i32, px[i + 1] as i32, px[i] as i32]
}
fn near(a: [i32; 3], b: [i32; 3], by: i32) -> bool { a.iter().zip(b).all(|(a, b)| (a - b).abs() <= by) }

fn clip() -> Project {
    Project::new(vec![rune_core::edit::Source { file: "clip.mp4".into(), seconds: 20., width: W, height: H, fps: 60., ..Default::default() }])
}
fn text(words: &str, style: TextStyle, font: &str, x: f64, y: f64, w: f64, size: f64) -> Item {
    Item::new(0., 20., What::Text(Text { text: words.into(), rect: Rect::new(x, y, w, size * 1.7), color: "#FFFFFF".into(), size, style, font: font.into(), come: Motion::None, go: Motion::None, group: None, words: None, source: None, ..Text::default() }))
}
const RED: [i32; 3] = [229, 38, 26];

/// Every shader is taken by the compiler (asked for one by one, so that a failure names its entry).
#[test]
fn shaders_compile() {
    rune_core::log::init("editor-test");
    let mut bad = vec![];
    for (e, p) in [("Quad", "vs_4_0")].into_iter().chain(Pass::ALL.map(|p| (p.name(), "ps_4_0"))) {
        // One alone, when Wine's compiler takes the whole process with it.
        if std::env::var("RUNE_SHADER").is_ok_and(|only| !only.is_empty() && only != e) { continue; }
        if let Err(x) = gpu::fresh(e, p) { bad.push(format!("{e}: {x}")); }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn pictures_of_an_edit() {
    for video in [false, true] {
        let Some(mut b) = bench(video) else { return };
        let n = |s: &str| format!("{s}{}", if video { "-nv12" } else { "" });
        let p = clip();
        let px = b.shot(&n("plain"), &p, 3., (W, H));
        assert!(near(at(&px, W, 0.3, 0.5), RED, 6), "{:?}", at(&px, W, 0.3, 0.5));
        let small = b.shot(&n("small"), &p, 3., (320, 180));
        assert!(near(at(&small, 320, 0.3, 0.5), RED, 6) && near(at(&small, 320, 0.8, 0.52), at(&px, W, 0.8, 0.52), 6));
        // Turned a quarter clockwise: the disc on the left comes to the top.
        let mut q = p.clone();
        q.turn = Turn::default().by(90);
        let px = b.shot(&n("turned"), &q, 3., (H, W));
        assert!(near(at(&px, H, 0.5, 0.3), RED, 6));
        q.turn = Turn { flip_h: true, ..Turn::default() };
        assert!(near(at(&b.shot(&n("mirrored"), &q, 3., (W, H)), W, 0.7, 0.5), RED, 6));
        // Zoomed on the disc: all red.
        let z = p.with_parts(&[0], |k| k.zoom = Some(zoom::fit(Rect::new(0.25, 0.45, 0.1, 0.1))));
        let px = b.shot(&n("zoomed"), &z, 5., (W, H));
        assert!([(0.1, 0.5), (0.9, 0.5), (0.5, 0.1)].iter().all(|(x, y)| near(at(&px, W, *x, *y), RED, 8)));
        // 9:16 with a blurred background, and a window of it.
        q = p.clone();
        q.frame = Some(Frame9::vertical(FrameKind::Blur));
        let px = b.shot(&n("vertical-blur"), &q, 3., (360, 640));
        assert!(near(at(&px, 360, 0.3, 0.5), RED, 8) && at(&px, 360, 0.5, 0.05).iter().sum::<i32>() > 60);
        q.frame = Some(Frame9 { position: 0.2, ..Frame9::vertical(FrameKind::Fill) });
        b.shot(&n("vertical-fill"), &q, 3., (360, 640));
    }
}

#[test]
fn looks_effects_and_crossings() {
    let Some(mut b) = bench(false) else { return };
    let p = clip();
    let mono = b.shot("mono", &p.with_look(Look::Mono), 3., (W, H));
    let c = at(&mono, W, 0.3, 0.5);
    assert!((c[0] - c[1]).abs() < 4 && (c[1] - c[2]).abs() < 4, "{c:?}");
    for l in Look::ALL { b.shot(&format!("look-{l:?}"), &p.with_look(l), 3., (320, 180)); }
    let mut hand = p.clone();
    hand.adjust = Adjust { brightness: 0.2, contrast: 0.3, temperature: 0.5, shadows: 0.6, sharpness: 0.8, ..Adjust::default() };
    b.shot("by-hand", &hand, 3., (W, H));
    for kind in EffectKind::ALL {
        let e = p.with(Item::new(2., 5., What::Effect(Effect { kind, strength: 1., speed: 1. })));
        for i in 0..3 { b.shot(&format!("effect-{kind:?}"), &e, 2.3 + i as f64 / 30., (W, H)); }
    }
    let flash = p.with(Item::new(2., 5., What::Effect(Effect { kind: EffectKind::Flash, strength: 2., speed: 1. })));
    assert!(at(&b.shot("flash", &flash, 2.02, (W, H)), W, 0.5, 0.9).iter().all(|v| *v > 250));
    let cut = p.split_at(5.).unwrap().split_at(12.).unwrap().without_parts(&[1], false).unwrap().with_parts(&[1], |k| k.look = Some(Look::Mono));
    for kind in [Transition::Fade, Transition::FadeBlack, Transition::Wipe, Transition::Slide] { b.shot(&format!("cross-{kind:?}"), &cut.with_transition(None, kind), 5.1, (W, H)); }
    // Halfway through black there is nothing.
    assert!(at(&b.shot("black", &cut.with_transition(None, Transition::FadeBlack), 5., (W, H)), W, 0.3, 0.5).iter().all(|v| *v < 12));
}

#[test]
fn what_lies_over_the_picture() {
    let Some(mut b) = bench(false) else { return };
    let mut p = clip();
    for (i, (style, font)) in [(TextStyle::Plain, "cairo"), (TextStyle::Box, "almarai"), (TextStyle::Shadow, "lalezar"), (TextStyle::Outline, "tajawal"), (TextStyle::Glow, "rakkas"), (TextStyle::Neon, "changa"), (TextStyle::Pill, "ruqaa"), (TextStyle::Words, "reemkufi")].into_iter().enumerate() {
        let mut t = text("لقطة العمر GG 100", style, font, 0.02 + 0.49 * (i % 2) as f64, 0.02 + 0.24 * (i / 2) as f64, 0.47, 0.1);
        if style == TextStyle::Neon && let What::Text(t) = &mut t.what { t.color = "#40E0FF".into(); }
        p = p.with(t);
    }
    b.shot("texts", &p, 8., (1280, 720));
    let mut typed = text("Typed letter by letter", TextStyle::Outline, "montserrat", 0.1, 0.4, 0.8, 0.12);
    if let What::Text(t) = &mut typed.what { t.come = Motion::Type; }
    b.shot("typed", &clip().with(typed), 0.4, (W, H));

    let layer = |what| Item::new(0., 20., what);
    let mut p = clip();
    let arrow = |kind, x: f64| layer(What::Shape(Shape { kind, from: Point { x, y: 0.1 }, to: Point { x: x + 0.2, y: 0.35 }, color: "#FFD400".into(), width: 0.012 }));
    p = p.with(arrow(ShapeKind::Arrow, 0.05)).with(arrow(ShapeKind::Ellipse, 0.4)).with(arrow(ShapeKind::Rectangle, 0.7));
    p = p.with(layer(What::Stroke(Stroke { strokes: vec![(0..40).map(|i| Point { x: 0.05 + i as f64 * 0.01, y: 0.8 + 0.08 * (i as f64 / 4.).sin() }).collect()], color: "#FF40A0".into(), width: 0.02 })));
    p = p.with(layer(What::Blur(BlurBox { rect: Rect::new(0.2, 0.35, 0.2, 0.3) })));
    // A green screen in a circle, turned; and one in a soft rounded box.
    let video = |rect, cut| What::Video(Video { file: "o.mp4".into(), from: 0., rect, cut, level: 1., muted: false, fade_in: 0., fade_out: 0., file_seconds: 0., has_sound: false });
    let mut v = layer(video(Rect::new(0.55, 0.45, 0.4, 0.5), Cut { key: Some(ColourKey::default()), ..Cut::default() }));
    v.rotation = 20.;
    p = p.with(v);
    let q = p.with(layer(video(Rect::new(0.1, 0.4, 0.3, 0.3), Cut { mask: Mask::Rounded, feather: 0.4, ..Cut::default() }))).with(layer(video(Rect::new(0.6, 0.05, 0.3, 0.3), Cut { mask: Mask::Circle, ..Cut::default() })));
    b.shot("layers", &q, 3., (1280, 720));
    let px = b.shot("keyed", &p, 3., (1280, 720));
    let under = b.shot("under", &clip(), 3., (1280, 720));
    assert!(near(at(&px, 1280, 0.85, 0.7), at(&under, 1280, 0.85, 0.7), 10), "the green is gone: {:?} {:?}", at(&px, 1280, 0.85, 0.7), at(&under, 1280, 0.85, 0.7));

    // A grey square under every blend, against the formulas.
    let Some(u) = Some(at(&under, 1280, 0.8, 0.8).map(|v| v as f64 / 255.)) else { return };
    for (blend, f) in [(Blend::Normal, (|_, o| o) as fn(f64, f64) -> f64), (Blend::Screen, |u, o| 1. - (1. - u) * (1. - o)), (Blend::Multiply, |u, o| u * o), (Blend::Add, |u, o| (u + o).min(1.)),
        (Blend::Overlay, |u, o| if u < 0.5 { 2. * u * o } else { 1. - 2. * (1. - u) * (1. - o) })] {
        let mut s = layer(What::Shape(Shape { kind: ShapeKind::Rectangle, from: Point { x: 0.75, y: 0.8 }, to: Point { x: 0.85, y: 0.8 }, color: "#808080".into(), width: 0.1 }));
        (s.blend, s.opacity) = (blend, 0.5);
        let c = at(&b.shot(&format!("blend-{blend:?}"), &clip().with(s), 3., (1280, 720)), 1280, 0.8, 0.8);
        // Added light is cut off after its opacity, not before.
        let want = u.map(|u| (if blend == Blend::Add { (u + 64. / 255.).min(1.) } else { u + (f(u, 128. / 255.) - u) * 0.5 } * 255.) as i32);
        assert!(near(c, want, 4), "{blend:?}: {c:?}, not {want:?}");
    }
}

#[test]
fn pictures_and_playing_gifs() {
    let Some(mut b) = bench(false) else { return };
    let layer = |file: String, x: f64| Item::new(0., 20., What::Image(Image { file, rect: Rect::new(x, 0.3, 0.2, 0.4), cut: Cut::default() }));
    let dir = rune_core::paths::local();
    let _ = std::fs::create_dir_all(&dir);
    let gif_file = dir.join("three.gif");
    let mut g = gif::Gif::new(vec![], 20, 20).unwrap();
    for c in [[0u8, 0, 255, 255], [0, 255, 0, 255], [255, 0, 0, 255]] { g.push(&c.repeat(400), 0.5).unwrap(); }
    std::fs::write(&gif_file, g.finish().unwrap()).unwrap();
    let p = clip().with(layer(rune_core::paths::asset("brand/x.png").to_string_lossy().into_owned(), 0.02)).with(layer(gif_file.to_string_lossy().into_owned(), 0.75));
    // Red, green, blue, half a second each, and round again; back in time too.
    for (t, want) in [(0.1, [248, 0, 0]), (0.6, [0, 248, 0]), (1.2, [0, 0, 248]), (1.6, [248, 0, 0]), (0.7, [0, 248, 0])] {
        let c = at(&b.shot("pictures", &p, t, (1280, 720)), 1280, 0.85, 0.5);
        assert!(near(c, want, 10), "at {t}: {c:?}");
    }
    let gone = clip().with(layer("kairos:sticker/../../x".into(), 0.1)).with(layer("C:\\nothing.png".into(), 0.4));
    b.shot("missing", &gone, 1., (W, H));
}
