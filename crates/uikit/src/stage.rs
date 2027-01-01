//! Pages without a window: drawn off-screen, clicked and typed into by a test, looked at as pictures.
use crate::geom::*;
use crate::gpu::{self, Gfx};
use crate::input::*;
use crate::layout::{Id, Sense};
use crate::theme::Theme;
use crate::ui::Ui;
use crate::window::{App, Waker};
use std::path::Path;
use windows::core::Result;

pub struct Stage { pub ui: Ui, gfx: Gfx, clock: f64 }
impl Stage {
    pub fn new(w: f32, h: f32, scale: f32, theme: Theme) -> Result<Stage> {
        rune_win::com(false);
        let waker = Waker::new();
        waker.set_clock(1.0);
        let mut ui = Ui::new(theme, waker)?;
        let d = gpu::device()?;
        let gfx = Gfx::new(&ui.f, d.clone())?;
        gfx.text_params(ui.fonts.params.as_ref());
        ui.d3d = Some(d);
        ui.size = vec2(w, h);
        ui.scale = scale;
        Ok(Stage { ui, gfx, clock: 1.0 })
    }
    /// One frame, `ms` after the last.
    pub fn frame(&mut self, app: &mut dyn App, ms: f64) {
        self.clock += ms / 1000.0;
        self.ui.waker.set_clock(self.clock);
        if self.ui.waker.taken() { app.woken(&mut self.ui); }
        self.ui.run(self.clock, &mut |ui| app.frame(ui));
        self.ui.cmds.clear();
        self.ui.files_out = None;
    }
    /// Frames until nothing moves and every picture has loaded (a second and a half of motion at most: a spinner never rests).
    pub fn settle(&mut self, app: &mut dyn App) {
        let t = std::time::Instant::now();
        let mut left = 90;
        while left > 0 {
            self.frame(app, 16.0);
            let busy = self.ui.thumbs.busy();
            if !busy { left -= 1; }
            if !self.ui.moving && !self.ui.again && !busy { break; }
            if t.elapsed().as_secs() > 20 { break; }
            if busy { std::thread::sleep(std::time::Duration::from_millis(5)); }
        }
    }
    pub fn moves(&self) -> bool { self.ui.moving }
    pub fn point(&mut self, app: &mut dyn App, p: Vec2) { self.ui.on_move(p); self.settle(app); }
    /// Moves the pointer without waiting for things to rest (inside a drag).
    pub fn ui_move(&mut self, app: &mut dyn App, p: Vec2) { self.ui.on_move(p); self.frame(app, 16.0); }
    pub fn press(&mut self, app: &mut dyn App) { self.ui.on_press(false); self.frame(app, 16.0); }
    pub fn release(&mut self, app: &mut dyn App) { self.ui.on_release(); self.settle(app); }
    pub fn click(&mut self, app: &mut dyn App, p: Vec2) { self.point(app, p); self.press(app); self.release(app); }
    /// A press that is not waited for: what it starts is still moving.
    pub fn tap(&mut self, app: &mut dyn App, p: Vec2) { self.point(app, p); self.ui.on_press(false); self.frame(app, 16.0); self.ui.on_release(); self.frame(app, 16.0); }
    pub fn right_click(&mut self, app: &mut dyn App, p: Vec2) { self.point(app, p); self.ui.on_press(true); self.settle(app); }
    pub fn drag(&mut self, app: &mut dyn App, a: Vec2, b: Vec2) {
        self.point(app, a);
        self.press(app);
        for i in 1..=8 { self.ui.on_move(a + (b - a) * (i as f32 / 8.0)); self.frame(app, 16.0); }
        self.release(app);
    }
    pub fn wheel(&mut self, app: &mut dyn App, notches: f32) { self.ui.on_wheel(vec2(0.0, notches)); self.settle(app); }
    pub fn key(&mut self, app: &mut dyn App, vk: u16, mods: Mods) { self.ui.mods = mods; self.ui.on_key(Key { vk, mods, repeat: false }); self.settle(app); self.ui.mods = Mods::NONE; }
    pub fn type_text(&mut self, app: &mut dyn App, s: &str) { self.ui.acts.text.push_str(s); self.ui.acts.any = true; self.settle(app); }
    /// Lets time pass (a tooltip, a toast).
    pub fn wait(&mut self, app: &mut dyn App, ms: f64) { self.frame(app, ms); self.settle(app); }
    /// Where the widget with these words (or this accessible name) stands; the last one written, if more have them.
    pub fn find(&self, words: &str) -> Option<Rect> {
        self.ui.prev.nodes.iter().rev().find(|n| n.name.as_deref() == Some(words) || n.text.as_ref().is_some_and(|t| t.0.s == words)).map(|n| n.rect)
    }
    pub fn rect_of(&self, id: Id) -> Option<Rect> { self.ui.place_of(id) }
    /// Everything that can be pressed and shows, by name.
    pub fn presses(&self) -> Vec<(Id, String, Rect)> {
        fn words(t: &crate::layout::Tree, i: u32) -> Option<String> {
            let n = &t.nodes[i as usize];
            n.name.as_deref().map(str::to_string).or_else(|| n.text.as_ref().map(|t| t.0.s.to_string())).or_else(|| t.kids(i).find_map(|k| words(t, k)))
        }
        let all = rect(0.0, 0.0, self.ui.size.x, self.ui.size.y);
        let t = &self.ui.prev;
        (0..t.nodes.len() as u32).filter_map(|i| {
            let n = &t.nodes[i as usize];
            let seen = n.rect.intersect(n.clip).intersect(all);
            (n.sense.any(Sense::CLICK) && !n.off && seen.w > 3.0 && seen.h > 3.0).then(|| (n.id, words(t, i).unwrap_or_default(), seen))
        }).collect()
    }
    /// Holds the button down a moment on everything that can be pressed, and on what shows only under the pointer. What is no longer
    /// there when it would come up has lost the press: those, by name. Nothing is let go, so nothing is done.
    pub fn lost_presses(&mut self, app: &mut dyn App) -> Vec<String> {
        let (mut done, mut lost) = (std::collections::HashSet::new(), vec![]);
        let mut left = self.presses();
        while let Some((id, name, seen)) = left.pop() {
            if !done.insert(id) { continue; }
            // Its middle, or where nothing of its own lies on it.
            let spots = [(0.5, 0.5), (0.12, 0.5), (0.88, 0.5), (0.5, 0.12), (0.5, 0.88), (0.06, 0.1)].map(|(x, y)| vec2(seen.x + seen.w * x, seen.y + seen.h * y));
            let Some(at) = spots.into_iter().find(|p| { self.point(app, *p); self.ui.hot.first() == Some(&id) }) else { continue };
            // What the pointer brought with it.
            left.extend(self.presses().into_iter().filter(|p| !done.contains(&p.0)));
            self.point(app, at);
            self.ui.on_press(false);
            for _ in 0..8 { self.frame(app, 16.0); }
            if self.ui.press.is_some_and(|p| p.id == id) && !self.ui.hit_chain(at).contains(&id) { lost.push(format!("{name:?} at {:.0},{:.0}", at.x, at.y)); }
            self.ui.on_cancel();
            self.settle(app);
        }
        lost
    }
    /// All that is written and where, in one number: whether a press did anything.
    pub fn outline(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.ui.prev.layers.len(), self.ui.toasts.len(), self.ui.cmds.len()).hash(&mut h);
        for n in &self.ui.prev.nodes { n.name.hash(&mut h); if let Some(t) = &n.text { t.0.s.hash(&mut h); t.1.0.hash(&mut h); } [n.rect.x, n.rect.y, n.rect.w, n.rect.h].map(|v| v.round() as i32).hash(&mut h); (n.ops.end - n.ops.start).hash(&mut h); }
        h.finish()
    }
    /// Which of these words do not fit where they stand: a page's quick check for a long language.
    pub fn cut_words(&self) -> Vec<String> {
        self.ui.prev.nodes.iter().filter(|n| n.laid.as_ref().is_some_and(|l| !l.one) && n.text.as_ref().is_some_and(|t| t.0.lines == 1)).filter_map(|n| n.text.as_ref().map(|t| t.0.s.to_string())).collect()
    }

    /// The last frame's pixels, BGRA. Wine smooths no edges, so there it is drawn three times as big and brought down.
    pub fn pixels(&mut self) -> Result<(u32, u32, Vec<u8>)> {
        let k = if gpu::under_wine() { 3 } else { 1 };
        let px = |v: f32| (v * self.ui.scale).round() as u32;
        let (w, h) = (px(self.ui.size.x), px(self.ui.size.y));
        let t = self.gfx.canvas(w * k, h * k)?;
        self.gfx.begin(&t, self.ui.scale * k as f32);
        crate::paint::draw(&mut self.ui, &mut self.gfx);
        self.gfx.end()?;
        let big = self.gfx.read(&t)?;
        if k == 1 { return Ok((w, h, big)); }
        let (k, row) = (k as usize, w as usize * k as usize * 4);
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize { for x in 0..w as usize { for c in 0..4 {
            let sum: u32 = (0..k * k).map(|i| big[(y * k + i / k) * row + (x * k + i % k) * 4 + c] as u32).sum();
            out.push((sum / (k * k) as u32) as u8);
        } } }
        Ok((w, h, out))
    }
    pub fn png(&mut self, path: impl AsRef<Path>) -> Result<()> { let (w, h, px) = self.pixels()?; crate::image::write_png(path.as_ref(), w, h, &px) }
}

/// A page as a picture, once nothing in it moves any more. `w`, `h` in DIPs.
pub fn render_png(app: &mut dyn App, w: f32, h: f32, scale: f32, theme: Theme, path: impl AsRef<Path>) -> Result<()> {
    let mut s = Stage::new(w, h, scale, theme)?;
    s.settle(app);
    s.png(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A page from a closure.
    struct Page<F>(F);
    impl<F: FnMut(&mut Ui) + 'static> App for Page<F> { fn frame(&mut self, ui: &mut Ui) { (self.0)(ui) } }
    fn stage(rtl: bool) -> Stage { let mut s = Stage::new(600.0, 400.0, 1.0, Theme::own()).unwrap(); s.ui.rtl = rtl; s }
    fn page<T: 'static>(v: T, f: impl Fn(&mut Ui, &mut T) + 'static) -> (Rc<RefCell<T>>, Page<impl FnMut(&mut Ui) + 'static>) {
        let v = Rc::new(RefCell::new(v));
        let w = v.clone();
        (v, Page(move |ui: &mut Ui| f(ui, &mut w.borrow_mut())))
    }

    #[test]
    fn a_click_is_answered_once() {
        let (n, mut p) = page(0, |ui, n| if ui.button("go").clicked { *n += 1; });
        let mut s = stage(false);
        s.settle(&mut p);
        let r = s.find("go").unwrap();
        s.click(&mut p, r.center());
        assert_eq!(*n.borrow(), 1);
        // Let go somewhere else: not a click.
        s.point(&mut p, r.center()); s.press(&mut p); s.point(&mut p, vec2(500.0, 300.0)); s.release(&mut p);
        assert_eq!(*n.borrow(), 1);
        s.key(&mut p, vk::TAB, Mods::NONE); s.key(&mut p, vk::RETURN, Mods::NONE);
        assert_eq!(*n.borrow(), 2);
    }
    #[test]
    fn a_slider_runs_from_the_start_in_both_directions() {
        for rtl in [false, true] {
            let (v, mut p) = page(0.5f32, |ui, v| { Slider::new(v, 0.0..=1.0).width(218.0).default(0.5).show(ui); });
            let mut s = stage(rtl);
            s.settle(&mut p);
            let far = if rtl { 600.0 - 209.0 } else { 209.0 };
            s.click(&mut p, vec2(far, 13.0));
            assert!((*v.borrow() - 1.0).abs() < 0.01, "{rtl} {}", v.borrow());
            s.key(&mut p, if rtl { vk::RIGHT } else { vk::LEFT }, Mods::NONE);
            assert!(*v.borrow() < 1.0);
            s.click(&mut p, vec2(300.0, 13.0)); s.click(&mut p, vec2(300.0, 13.0));
        }
    }
    #[test]
    fn typing_undo_and_limits() {
        let (v, mut p) = page(String::new(), |ui, v| { TextField::new(v).max(12).name("f").show(ui); });
        let mut s = stage(true);
        s.settle(&mut p);
        s.key(&mut p, vk::TAB, Mods::NONE);
        s.type_text(&mut p, "مقطع one");
        s.key(&mut p, vk::BACK, Mods::CTRL);
        assert_eq!(*v.borrow(), "مقطع ");
        s.key(&mut p, b'Z' as u16, Mods::CTRL);
        assert_eq!(*v.borrow(), "مقطع one");
        // The paragraph reads right to left, so the left arrow goes on.
        s.key(&mut p, vk::HOME, Mods::NONE); s.key(&mut p, vk::LEFT, Mods::NONE); s.type_text(&mut p, "-");
        assert_eq!(*v.borrow(), "م-قطع one");
        s.type_text(&mut p, "0123456789");
        assert_eq!(v.borrow().chars().count(), 12);
        s.key(&mut p, b'A' as u16, Mods::CTRL); s.type_text(&mut p, "a\nb\u{7}");
        assert_eq!(*v.borrow(), "ab");
    }
    /// The box a list or a menu opened from still has the focus: Enter is the lit line's all the same.
    #[test]
    fn enter_chooses_in_an_open_list_and_menu() {
        let items: Vec<(u32, String)> = (0..5).map(|i| (i, format!("item {i}"))).collect();
        let (v, mut p) = page(1u32, move |ui, v| { Dropdown::new(v, &items).width(200.0).show(ui); });
        let mut s = stage(false);
        s.settle(&mut p);
        let at = s.find("item 1").unwrap().center();
        s.click(&mut p, at);
        s.key(&mut p, vk::DOWN, Mods::NONE); s.key(&mut p, vk::RETURN, Mods::NONE);
        assert_eq!((*v.borrow(), s.ui.prev.layers.len()), (2, 1));
        let (v, mut p) = page((false, 0u32), |ui, v| {
            let r = ui.button("more");
            if r.clicked { v.0 = !v.0; }
            let mut hit = 0;
            ui.menu(&r, &mut v.0, crate::layout::Side::Below, |m| { if m.item("", "one") { hit = 1; } if m.item("", "two") { hit = 2; } });
            if hit > 0 { v.1 = hit; }
        });
        let mut s = stage(false);
        s.settle(&mut p);
        let at = s.find("more").unwrap().center();
        s.click(&mut p, at);
        s.key(&mut p, vk::DOWN, Mods::NONE); s.key(&mut p, vk::DOWN, Mods::NONE); s.key(&mut p, vk::RETURN, Mods::NONE);
        assert_eq!(*v.borrow(), (false, 2));
    }
    #[test]
    fn a_dropdown_opens_finds_and_closes() {
        let items: Vec<(u32, String)> = (0..500).map(|i| (i, format!("item {i}"))).collect();
        let (v, mut p) = page(3u32, move |ui, v| { Dropdown::new(v, &items).search().width(200.0).show(ui); });
        let mut s = stage(false);
        s.settle(&mut p);
        let at = s.find("item 3").unwrap().center();
        s.click(&mut p, at);
        assert_eq!(s.ui.prev.layers.len(), 2);
        s.key(&mut p, vk::ESCAPE, Mods::NONE);
        assert_eq!(s.ui.prev.layers.len(), 1, "Esc closes the list from its field");
        s.click(&mut p, at);
        s.type_text(&mut p, "499"); s.key(&mut p, vk::RETURN, Mods::NONE);
        assert_eq!(*v.borrow(), 499);
        assert_eq!(s.ui.prev.layers.len(), 1);
        s.click(&mut p, at); s.click(&mut p, vec2(550.0, 390.0));
        assert_eq!(s.ui.prev.layers.len(), 1, "a press beside it closes it");
        s.click(&mut p, at); s.click(&mut p, at);
        assert_eq!(s.ui.prev.layers.len(), 1, "its own button closes it");
    }
    #[test]
    fn a_dialog_keeps_the_keyboard_and_the_pointer() {
        let (v, mut p) = page((false, 0), |ui, v| {
            if ui.button("open").clicked { v.0 = true; }
            if ui.button("under").clicked { v.1 += 1; }
            let mut open = v.0;
            ui.modal(&mut open, ModalOptions::default(), |ui| { ui.button("in"); });
            v.0 = open;
        });
        let mut s = stage(false);
        s.settle(&mut p);
        let under = s.find("under").unwrap().center();
        let at = s.find("open").unwrap().center();
        s.click(&mut p, at);
        let inside = s.ui.stops_now();
        assert_eq!(inside, 1);
        s.click(&mut p, under);
        assert_eq!(*v.borrow(), (false, 0), "the press beside it closes it and reaches nothing");
        s.click(&mut p, under);
        assert_eq!(v.borrow().1, 1);
    }
    #[test]
    fn a_list_writes_only_what_shows() {
        let (v, mut p) = page(vec![], |ui, v: &mut Vec<usize>| { v.clear(); ui.scroll_id(Id::new("l"), lay().grow(), |ui| ui.rows(10_000, 30.0, 0.0, |ui, i| { v.push(i); ui.text(format!("row {i}")); })); });
        let mut s = stage(false);
        s.settle(&mut p);
        assert!(v.borrow().len() < 20 && v.borrow()[0] == 0);
        s.ui.scroll_top(Id::new("l"), 150_000.0, false); s.settle(&mut p);
        let (first, n) = (v.borrow()[0], v.borrow().len());
        assert!((4990..=5000).contains(&first) && n < 20, "{first} {n}");
        assert!(s.find("row 5005").is_some());
        s.ui.scroll_top(Id::new("l"), 9e9, false); s.settle(&mut p);
        assert_eq!(*v.borrow().last().unwrap(), 9999);
    }
    #[test]
    fn numbers_drag_and_take_arabic_digits() {
        let (v, mut p) = page(10i32, |ui, v| { NumberField::new(v, 0..=100).show(ui); });
        let mut s = stage(true);
        s.settle(&mut p);
        let c = vec2(600.0 - 42.0, 16.0);
        s.drag(&mut p, c, c + vec2(20.0, 0.0));
        assert_eq!(*v.borrow(), 30);
        s.click(&mut p, c); s.type_text(&mut p, "٤٢"); s.key(&mut p, vk::RETURN, Mods::NONE);
        assert_eq!(*v.borrow(), 42);
        s.click(&mut p, c); s.type_text(&mut p, "junk"); s.key(&mut p, vk::RETURN, Mods::NONE);
        assert_eq!(*v.borrow(), 42);
    }
    #[test]
    fn things_are_dragged_from_one_to_another() {
        let (v, mut p) = page(None, |ui, v: &mut Option<u8>| {
            let a = ui.sensed_row(lay().size(100.0, 40.0), Sense::DRAG, |_, _| {});
            ui.drag(&a, "seven", || 7u8);
            let b = ui.sensed_row(lay().size(100.0, 40.0), Sense::DROP, |_, _| {});
            if let Some(n) = ui.dropped::<u8>(&b) { *v = Some(n); }
        });
        let mut s = stage(false);
        s.settle(&mut p);
        s.drag(&mut p, vec2(50.0, 20.0), vec2(50.0, 200.0));
        assert_eq!(*v.borrow(), None);
        s.drag(&mut p, vec2(50.0, 20.0), vec2(50.0, 60.0));
        assert_eq!(*v.borrow(), Some(7));
        assert!(s.ui.drag.is_none());
    }
    #[test]
    fn a_hotkey_is_caught_with_its_modifiers() {
        let (v, mut p) = page("Alt+F8".to_string(), |ui, v| { HotkeyBox::new(v).no_pad().show(ui); });
        let mut s = stage(false);
        s.settle(&mut p);
        s.click(&mut p, vec2(60.0, 18.0));
        assert!(s.ui.win.keys_taken);
        s.key(&mut p, vk::MENU, Mods::ALT); s.key(&mut p, 0x78, Mods { ctrl: true, shift: false, alt: true });
        assert_eq!(*v.borrow(), "Ctrl+Alt+F9");
        assert!(!s.ui.win.keys_taken);
    }
    #[test]
    fn a_resting_page_asks_for_no_frame() {
        let (_, mut p) = page(true, |ui, on| { ui.primary("a"); ui.toggle(on); ui.scroll(lay().grow(), |ui| ui.space(2000.0)); });
        let mut s = stage(true);
        s.point(&mut p, vec2(550.0, 20.0));
        s.wait(&mut p, 2000.0); s.wait(&mut p, 2000.0);
        assert!(!s.ui.moving && !s.ui.again && s.ui.wake_in.is_none(), "{:?}", s.ui.wake_in);
        assert!(!s.ui.on_move(vec2(551.0, 21.0)), "a move inside one widget is no reason to draw");
    }
    #[test]
    fn a_canvas_sets_the_pointer() {
        let (_, mut p) = page((), |ui, _| {
            let r = ui.canvas(lay().size(100.0, 100.0), Sense::MOVE, |_, _| {});
            if r.hovered { ui.cursor(if r.local().x < 50.0 { Cursor::SizeX } else { Cursor::Cross }); }
        });
        let mut s = stage(false);
        for (x, c) in [(20.0, Cursor::SizeX), (80.0, Cursor::Cross), (300.0, Cursor::Arrow)] { s.point(&mut p, vec2(x, 20.0)); assert_eq!(s.ui.cursor_now(), c); }
    }
    #[test]
    fn draws_a_texture_of_its_device() {
        use windows::Win32::Graphics::Direct3D11::*;
        use windows::Win32::Graphics::Dxgi::Common::*;
        let (_, mut p) = page((), |ui, _| {
            let red = [0xFFFF0000u32; 64 * 64];
            let d = D3D11_TEXTURE2D_DESC { Width: 64, Height: 64, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() };
            let mut t = None;
            unsafe { ui.d3d().unwrap().CreateTexture2D(&d, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: red.as_ptr() as _, SysMemPitch: 256, SysMemSlicePitch: 0 }), Some(&mut t)).unwrap(); }
            let t = Texture { texture: t.unwrap(), slice: 0, serial: 1, hdr: false };
            ui.canvas(lay().size(100.0, 100.0), Sense::NONE, move |p, _| { let r = p.rect(); p.video(&t, None, r, 0.0); });
        });
        let mut s = stage(false);
        s.settle(&mut p);
        let (w, _, px) = s.pixels().unwrap();
        let at = (50 * w as usize + 50) * 4;
        assert_eq!(&px[at..at + 3], [0, 0, 255]);
    }
}
