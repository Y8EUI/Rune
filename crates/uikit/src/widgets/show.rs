use crate::geom::*;
use crate::image::Pixels;
use crate::layout::*;
use crate::text::Text;
use crate::ui::{Response, ToastKind, Ui};

/// A thumbnail: read in the background, faded in, covering its place with round corners.
pub struct Thumb<'a> { key: Id, l: Lay, radius: f32, icon: &'a str, zoom: f32 }
impl<'a> Thumb<'a> {
    /// `key`: whatever tells this picture from others (its path and date).
    pub fn new(key: impl std::hash::Hash) -> Thumb<'a> { Thumb { key: Id::new(key), l: lay().wide().aspect(16.0 / 9.0), radius: 14.0, icon: "image", zoom: 1.0 } }
    pub fn lay(mut self, l: Lay) -> Self { self.l = l; self }
    pub fn radius(mut self, px: f32) -> Self { self.radius = px; self }
    /// Shown while there is no picture, or when it cannot be read.
    pub fn icon(mut self, name: &'a str) -> Self { self.icon = name; self }
    /// The picture bigger inside its frame (a hover).
    pub fn zoom(mut self, k: f32) -> Self { self.zoom = k; self }
    /// `load` runs on a background thread when the picture is not in memory; bring it down to about the size it shows at.
    #[track_caller]
    pub fn show(self, ui: &mut Ui, load: impl FnOnce() -> Option<Pixels> + Send + 'static) -> Response {
        let id = ui.id();
        let (i, failed) = ui.thumb(self.key, load);
        let k = ui.anim_from(id.with(self.key), if i.is_some() { 1.0 } else { 0.0 }, i.is_some() as u8 as f32, 200.0);
        let (back, ink) = (ui.theme.tile, ui.theme.on_video.fade(if failed { 0.35 } else { 0.18 }));
        ui.canvas_id(id, self.l.radius(self.radius), Sense::NONE, |p, _| {
            let r = p.rect();
            if k < 1.0 { p.fill(r, self.radius, back); let s = (r.h * 0.26).clamp(16.0, 40.0); p.icon(self.icon, Rect::around(r.center(), s, s), ink); }
            let Some(i) = &i else { return };
            if self.zoom <= 1.0 { p.covered(i, r, self.radius, k); return; }
            // Bigger means a smaller part of the picture.
            let s = Rect::of_size(i.size()).fit(r.w / r.h.max(1.0), false);
            let s = Rect::around(s.center(), s.w / self.zoom, s.h / self.zoom);
            p.image_part(i, s, r, self.radius, k);
        })
    }
}

/// The name in Cinzel's letters: 53 high, their feet at 0.
const NAME: [&str; 4] = [
    "M11.6 -51.7H21.7Q25 -51.7 27.9 -50.8Q30.8 -49.9 32.8 -48.2Q34.8 -46.4 36 -43.8Q37.2 -41.3 37.2 -37.8Q37.2 -34.4 35.7 -31.2Q34.1 -28 31.3 -25.9Q28.6 -23.8 24.8 -23.7Q26.4 -23.1 28.1 -21.4Q29.7 -19.7 30.9 -18.1Q30.9 -18 31.8 -16.7Q32.7 -15.4 34.1 -13.4Q35.5 -11.4 36.9 -9.5Q38.4 -7.6 39.5 -6.3Q41 -4.6 42.4 -3.4Q43.8 -2.1 45.5 -1.4Q47.2 -0.7 49.2 -0.7V0H44.1Q40.5 0 37.8 -0.9Q35.1 -1.8 33.1 -3.4Q31.1 -5 29.7 -6.9Q29.4 -7.4 28.5 -8.8Q27.5 -10.2 26.4 -12Q25.2 -13.8 24.1 -15.6Q23 -17.3 22.2 -18.6Q21.4 -19.9 21.2 -20.3Q19.9 -22.3 18.4 -23.7Q16.8 -25.2 15 -25.2V-26Q15.1 -26 16.1 -25.9Q17.1 -25.9 18.4 -26Q20.3 -26.1 22.5 -26.6Q24.7 -27.2 26.5 -28.9Q28.3 -30.6 29.2 -34Q29.4 -34.7 29.5 -35.8Q29.6 -36.9 29.5 -38.1Q29.5 -43.2 27 -46Q24.5 -48.9 20.5 -49Q18.8 -49.2 17 -49.1Q15.1 -49.1 13.8 -49.1Q12.5 -49.1 12.3 -49.1Q12.3 -49.2 12.1 -49.8Q12 -50.4 11.8 -51Q11.6 -51.7 11.6 -51.7ZM12.5 -51.7V0H5.7V-51.7ZM5.9 -5.4V0H0V-0.7Q0 -0.7 0.5 -0.7Q1 -0.7 1 -0.7Q2.9 -0.7 4.2 -2.1Q5.6 -3.5 5.7 -5.4ZM5.9 -46.3H5.7Q5.6 -48.2 4.2 -49.6Q2.9 -50.9 1 -50.9Q1 -50.9 0.5 -50.9Q0 -50.9 0 -50.9V-51.7H5.9ZM12.3 -5.4H12.5Q12.5 -3.5 14 -2.1Q15.4 -0.7 17.3 -0.7Q17.3 -0.7 17.8 -0.7Q18.2 -0.7 18.2 -0.7V0H12.3Z",
    "M73.3 -51.7V-19.2Q73.3 -13.9 75.2 -9.9Q77.1 -5.9 80.5 -3.7Q83.9 -1.6 88.5 -1.6Q93.3 -1.6 96.9 -3.6Q100.5 -5.7 102.4 -9.4Q104.4 -13.2 104.4 -18.2V-51.7H108.4V-18.4Q108.4 -12.5 106 -8.2Q103.5 -3.8 98.9 -1.4Q94.3 1 88.1 1Q81.3 1 76.5 -1.4Q71.6 -3.8 69 -8.1Q66.4 -12.5 66.4 -18.3V-51.7ZM66.7 -51.7V-47.2H66.4Q66.4 -48.9 65.3 -49.9Q64.1 -50.9 62.5 -50.9Q62.5 -50.9 61.9 -50.9Q61.3 -50.9 61.3 -50.9V-51.7ZM78.4 -51.7V-50.9Q78.4 -50.9 77.8 -50.9Q77.2 -50.9 77.2 -50.9Q75.6 -50.9 74.4 -49.9Q73.3 -48.9 73.3 -47.2H73.2V-51.7ZM104.6 -51.7V-47.2H104.4Q104.4 -48.9 103.2 -49.9Q102.1 -50.9 100.5 -50.9Q100.5 -50.9 99.9 -50.9Q99.3 -50.9 99.3 -50.9V-51.7ZM113.5 -51.7V-50.9Q113.5 -50.9 112.9 -50.9Q112.3 -50.9 112.3 -50.9Q110.7 -50.9 109.6 -49.9Q108.4 -48.9 108.4 -47.2H108.3V-51.7Z",
    "M136 -52.8 180.3 -7.3 181 1 136.7 -44.4ZM136.2 -5.2V0H130.1V-0.7Q130.1 -0.7 130.7 -0.7Q131.4 -0.7 131.5 -0.7Q133.3 -0.7 134.6 -2.1Q136 -3.4 136 -5.2ZM141.7 -5.2Q141.7 -3.4 143.1 -2.1Q144.4 -0.7 146.2 -0.7Q146.3 -0.7 147 -0.7Q147.6 -0.7 147.6 -0.7V0H141.5V-5.2ZM136 -52.8 141.7 -46.3 141.7 0H136V-43.6Q136 -47.5 135.6 -50.1Q135.2 -52.8 135.2 -52.8ZM180.9 -51.7V-8.4Q180.9 -5.9 181.1 -3.7Q181.3 -1.6 181.5 -0.3Q181.7 1 181.7 1H181L175.2 -5.5V-51.7ZM186.8 -51.7V-50.9Q186.8 -50.9 186.2 -50.9Q185.5 -50.9 185.5 -50.9Q183.7 -50.9 182.3 -49.6Q181 -48.3 180.9 -46.4H180.7V-51.7ZM169.3 -51.7H175.4V-46.4H175.2Q175.2 -48.3 173.9 -49.6Q172.6 -50.9 170.7 -50.9Q170.7 -50.9 170 -50.9Q169.3 -50.9 169.3 -50.9Z",
    "M216.7 -51.7V0H209.8V-51.7ZM236.4 -2.6 237 0H216.4V-2.6ZM233.4 -26.7V-24.2H216.4V-26.7ZM236.7 -51.7V-49.1H216.4V-51.7ZM241.2 -13 237.2 0H224.3L226.9 -2.6Q230.7 -2.6 233.3 -3.9Q235.9 -5.2 237.6 -7.5Q239.3 -9.9 240.5 -13ZM233.4 -24.4V-18.7H232.7V-19.7Q232.7 -21.6 231.4 -22.9Q230.2 -24.2 228.2 -24.2V-24.4ZM233.4 -32.2V-26.6H228.2V-26.7Q230.2 -26.8 231.4 -28.1Q232.7 -29.5 232.7 -31.3V-32.2ZM236.7 -49.3V-42.5H236V-43.7Q236 -46 234.5 -47.5Q233 -49.1 230.6 -49.2V-49.3ZM236.7 -53V-50.9L227.7 -51.7Q229.3 -51.7 231.2 -51.9Q233 -52.1 234.5 -52.4Q236.1 -52.7 236.7 -53ZM210 -5.4V0H204.1V-0.7Q204.1 -0.7 204.6 -0.7Q205.1 -0.7 205.1 -0.7Q207 -0.7 208.3 -2.1Q209.7 -3.5 209.8 -5.4ZM210 -46.3H209.8Q209.8 -48.2 208.4 -49.6Q207 -50.9 205.1 -50.9Q205.1 -50.9 204.6 -50.9Q204.2 -50.9 204.2 -50.9L204.1 -51.7H210Z",
];
const NAME_W: f32 = 241.2;

impl crate::Painter<'_> {
    /// The program's name, its feet at `at`; `zoom` 1: 53 high. A colour for each letter.
    pub fn name(&mut self, at: Vec2, zoom: f32, ink: impl Fn(usize) -> Color) {
        for (n, d) in NAME.iter().enumerate() { let c = ink(n); if c.0 >> 24 > 0 && let Some(l) = self.svg(d) { self.path(&l, at, zoom, c); } }
    }
}
/// How wide the name is at `zoom` 1.
pub const NAME_WIDTH: f32 = NAME_W;

impl Ui {
    /// The program's mark and name, `h` high: the sun just showing behind a ring, then its letters.
    #[track_caller]
    pub fn wordmark(&mut self, h: f32) -> Response {
        let id = self.id();
        let ink = self.theme.text;
        let r = self.canvas_id(id, lay().size((h * (1.34 + NAME_W / 88.0)).round(), h), Sense::NONE, |p, _| {
            p.sun(vec2(h * 0.5, h * 0.52), h * 0.36);
            let k = h / 88.0;
            p.name(vec2(h * 1.3, h * 0.52 + 26.5 * k), k, |_| ink);
        });
        self.name(id, "Rune", Role::Image);
        r
    }
    /// A card: `surface`, round, padded; a column inside.
    #[track_caller]
    pub fn card<R>(&mut self, f: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); let l = lay().bg(self.theme.surface).radius(22.0).pad_xy(20.0, 16.0); self.boxed(id, Kind::Col, l, Sense::NONE, f) }
    /// A card with a layout of its own over the usual look.
    #[track_caller]
    pub fn card_in<R>(&mut self, l: Lay, f: impl FnOnce(&mut Ui) -> R) -> R {
        let id = self.id();
        let l = Lay { bg: l.bg.or(Some(self.theme.surface.into())), radius: if l.radius > 0.0 { l.radius } else { 22.0 }, pad: if l.pad == [0.0; 4] { [20.0, 16.0, 20.0, 16.0] } else { l.pad }, ..l };
        self.boxed(id, Kind::Col, l, Sense::NONE, f)
    }
    /// One setting: its name and what it does at the start, its control at the end.
    #[track_caller]
    pub fn setting<R>(&mut self, title: &str, about: &str, control: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.setting_id(id, "", title, about, control) }
    /// The same with an icon first.
    #[track_caller]
    pub fn setting_icon<R>(&mut self, icon: &str, title: &str, about: &str, control: impl FnOnce(&mut Ui) -> R) -> R { let id = self.id(); self.setting_id(id, icon, title, about, control) }
    fn setting_id<R>(&mut self, id: Id, icon: &str, title: &str, about: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
        self.mark(id, title);
        self.boxed(id, Kind::Row, lay().min_h(56.0).pad_xy(0.0, 10.0).gap(20.0), Sense::NONE, |ui| {
            let c = ui.theme.text2;
            if !icon.is_empty() { ui.icon(icon, 20.0, c); }
            ui.col(lay().grow().gap(2.0).min_w(120.0), |ui| {
                ui.text(Text::new(title).size(14.0).medium().wrap());
                if !about.is_empty() { ui.text(Text::new(about).size(12.5).muted().wrap()); }
            });
            control(ui)
        })
    }
    /// A switch that is a whole setting: a press on its words turns it too.
    #[track_caller]
    pub fn setting_toggle(&mut self, title: &str, about: &str, on: &mut bool) -> Response {
        let id = self.id();
        let row = self.respond(id, Sense::CLICK);
        if row.clicked { *on = !*on; }
        let sw = id.with("switch");
        let mut r = Response::default();
        self.setting_id(id, "", title, about, |ui| { r = ui.toggle_id(sw, on); ui.name(sw, title, Role::Toggle); });
        let n = self.tree.nodes.iter_mut().rev().find(|n| n.id == id).expect("just added");
        (n.sense, n.cursor) = (Sense::CLICK, Some(Cursor::Hand));
        r.changed |= row.clicked;
        r
    }
    /// A quiet line.
    #[track_caller]
    pub fn divider(&mut self) { let id = self.id(); let c = self.theme.stroke; let l = if self.me().kind == Kind::Row { lay().w(1.0).tall() } else { lay().h(1.0).wide() }; self.node(id, Kind::Row, l.bg(c), Sense::NONE); }
    /// A group's name over its cards.
    #[track_caller]
    pub fn section(&mut self, title: &str) { let id = self.id(); self.text_id(id, Text::new(title).size(13.0).semi().muted(), lay().pads(6.0, 10.0, 6.0, 2.0)); }

    /// A small word in a pill. `ink`: its colour (the fill is a veil of it).
    #[track_caller]
    pub fn badge(&mut self, words: &str, ink: Color) { let id = self.id(); self.boxed(id, Kind::Row, lay().fit().h(22.0).pad_xy(9.0, 0.0).center().radius(11.0).bg(ink.fade(0.16)), Sense::NONE, |ui| { ui.text(Text::new(words).size(11.0).semi().color(ink)); }); }
    /// Words over a picture on a dark veil ("1:15").
    #[track_caller]
    pub fn chip(&mut self, icon: &str, words: &str, l: Lay) {
        let id = self.id();
        let (bg, ink) = (self.theme.seek_tip, self.theme.on_video);
        self.boxed(id, Kind::Row, Lay { w: Len::Fit, h: Len::Px(24.0), pad: [9.0, 0.0, 9.0, 0.0], gap: vec2(6.0, 0.0), radius: 12.0, bg: Some(bg.into()), align: Some(Align::Center), justify: Justify::Center, ..l }, Sense::NONE, |ui| {
            if !icon.is_empty() { ui.icon(icon, 15.0, ink); }
            if !words.is_empty() { ui.text(Text::new(words).size(12.0).medium().mono().ltr().color(ink)); }
        });
    }
    /// Words in a coloured box: something to know before going on.
    #[track_caller]
    pub fn notice(&mut self, kind: ToastKind, words: &str) {
        let id = self.id();
        let t = &self.theme;
        let (icon, ink) = match kind { ToastKind::Info => ("info", t.text2), ToastKind::Good => ("check", t.success), ToastKind::Warning => ("warning", t.warning), ToastKind::Bad => ("warning-circle", t.danger) };
        self.boxed(id, Kind::Row, lay().pad_xy(14.0, 10.0).gap(10.0).radius(16.0).bg(ink.fade(0.11)), Sense::NONE, |ui| { ui.icon(icon, 19.0, ink); ui.text_in(Text::new(words).wrap(), lay().grow()); });
    }
    /// Nothing here yet: an icon, a line, an explanation, and what to do (or an empty closure).
    #[track_caller]
    pub fn empty<R>(&mut self, icon: &str, title: &str, about: &str, action: impl FnOnce(&mut Ui) -> R) -> R {
        let id = self.id();
        let (ring, ink) = (self.theme.choice_fill, self.theme.text2);
        self.boxed(id, Kind::Col, lay().fill().center().gap(8.0).pad(24.0), Sense::NONE, |ui| {
            ui.canvas(lay().size(72.0, 72.0), Sense::NONE, |p, _| { let c = p.rect().center(); p.circle(c, 36.0, ring); p.icon_as(icon, Rect::around(c, 34.0, 34.0), ink, true); });
            ui.space(4.0);
            ui.text(Text::new(title).size(15.0).semi().center().wrap());
            if !about.is_empty() { ui.text_in(Text::new(about).muted().center().wrap(), lay().max_w(380.0)); }
            ui.space(6.0);
            action(ui)
        })
    }

    /// How far something is, 0 to 1.
    #[track_caller]
    pub fn progress(&mut self, k: f32) -> Response {
        let id = self.id();
        let k = self.anim(id, k.clamp(0.0, 1.0), 220.0);
        let (track, fill) = (self.theme.stroke_strong, self.theme.accent);
        self.canvas_id(id, lay().h(6.0).wide().min_w(40.0), Sense::NONE, |p, _| { let r = p.rect(); p.fill(r, 3.0, track); if k > 0.0 { let q = p.flip(rect(0.0, 0.0, (r.w * k).max(6.0), 6.0)); p.fill(q, 3.0, fill); } })
    }
    /// The same as a ring, its percent inside when it is big enough.
    #[track_caller]
    pub fn progress_ring(&mut self, k: f32, size: f32) -> Response {
        let id = self.id();
        let k = self.anim(id, k.clamp(0.0, 1.0), 220.0);
        let (track, fill) = (self.theme.stroke_strong, self.theme.accent);
        self.canvas_id(id, lay().size(size, size), Sense::NONE, |p, _| {
            let (c, w) = (p.rect().center(), (size * 0.1).clamp(2.0, 7.0));
            p.ring(c, size / 2.0, w, track);
            p.arc(c, size / 2.0 - w / 2.0, 0.0, k, w, fill);
            if size >= 40.0 { let r = p.rect(); p.text(r, Text::new(format!("{:.0}%", k * 100.0)).size(size * 0.24).semi().center().ltr()); }
        })
    }
    /// Something is going on, for as long as it is written. Only for short waits: it draws every frame.
    #[track_caller]
    pub fn spinner(&mut self, size: f32, c: Color) -> Response {
        let id = self.id();
        self.moving = true;
        let t = (self.now % 1000.0) as f32;
        self.canvas_id(id, lay().size(size, size), Sense::NONE, |p, _| {
            let w = (size * 0.12).max(1.8);
            let long = 0.3 + 0.18 * (t * 3.1).sin();
            p.ring(p.rect().center(), size / 2.0, w, c.fade(0.22));
            p.arc(p.rect().center(), size / 2.0 - w / 2.0, (t * 1.15).fract(), long, w, c);
        })
    }
    /// A sound's loudness and its recent peak, both 0 to 1 along the bar (map decibels yourself).
    #[track_caller]
    pub fn meter(&mut self, level: f32, peak: f32) -> Response {
        let id = self.id();
        let t = &self.theme;
        let (track, low, mid, high) = (t.stroke_strong.fade(0.7), t.success, t.warning, t.danger);
        self.canvas_id(id, lay().h(6.0).wide().min_w(40.0), Sense::NONE, |p, _| {
            // Short marks, lit up to the level: read at a glance, and only what changed moves.
            let s = p.size();
            let n = ((s.x + 2.0) / 6.0).floor().max(1.0);
            let step = (s.x + 2.0) / n;
            for i in 0..n as u32 {
                let k = (i as f32 + 0.5) / n;
                let c = if k > 0.92 { high } else if k > 0.75 { mid } else { low };
                let top = peak > 0.0 && (peak * n) as u32 == i;
                let q = p.flip(rect(i as f32 * step, 0.0, step - 2.0, s.y));
                p.fill(q, 1.5, if k <= level || top { c } else { track });
            }
        })
    }
    /// A number that matters with what it is over it ("CPU", "0.4%").
    #[track_caller]
    pub fn stat(&mut self, label: &str, value: &str) {
        let id = self.id();
        self.boxed(id, Kind::Col, lay().gap(2.0).align(Align::Start), Sense::NONE, |ui| { ui.text(Text::new(label).size(12.0).muted()); ui.text(Text::new(value).size(20.0).semi().ltr()); });
    }
}
