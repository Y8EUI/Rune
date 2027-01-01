//! What the panels beside the picture are built of: a group's head, a slider with its name and number, keys, colours, tiles.
use rune_core::edit::is_light;
use rune_core::text::t;
use rune_uikit::*;

/// The width of a name before its control.
const NAME: f32 = 80.0;
/// The colours offered first everywhere.
pub const PALETTE: [&str; 7] = ["#FFFFFF", "#FFB45C", "#FFD54A", "#FF5A5A", "#3DDC84", "#4FC3F7", "#111111"];

pub fn percent(v: f64) -> String { format!("{}%", (v * 100.).round()) }
pub fn signed(v: f64) -> String { let n = (v * 100.).round() as i32; if n > 0 { format!("+{n}") } else { n.to_string() } }
pub fn times(v: f64) -> String { let s = format!("{v:.2}"); format!("{}×", s.trim_end_matches('0').trim_end_matches('.')) }
/// A curve through many points: as lines, it needs no shape made for it.
pub fn curve(p: &mut Painter, points: &[Vec2], width: f32, c: Color) { for w in points.windows(2) { p.line(w[0], w[1], width, c); } }
pub fn seconds(v: f64) -> String { rune_core::text::tf("unit.seconds", &[&format!("{v:.1}")]) }

/// A group's name, with a small way back to how it was when `changed`. True: pressed.
#[track_caller]
pub fn head(ui: &mut Ui, title: &str, changed: bool) -> bool {
    let id = ui.id();
    ui.key(id, |ui| ui.row(lay().h(30.0).pads(0.0, 6.0, 0.0, 0.0), |ui| {
        ui.text_in(Text::new(title.to_uppercase()).size(11.0).semi().muted(), lay().grow());
        changed && small_icon(ui, "arrows-counter-clockwise", &t("editor.track.reset")).clicked
    }))
}
/// A quiet line of help.
#[track_caller]
pub fn hint(ui: &mut Ui, words: &str) { ui.text(Text::new(words).size(12.0).muted().wrap()); }

/// An icon button for a head or a row.
#[track_caller]
pub fn small_icon(ui: &mut Ui, icon: &str, name: &str) -> Response { ui.icon_toggle(icon, name, 26.0, false) }

/// A name before its control, all of them as wide.
#[track_caller]
pub fn named<R>(ui: &mut Ui, name: &str, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.key(name, |ui| ui.row(lay().min_h(30.0).gap(8.0), |ui| { label(ui, name); f(ui) }))
}
fn label(ui: &mut Ui, name: &str) {
    let long = ui.measure(Text::new(name).size(12.0)).x;
    // Two words go on two lines; one that is too long is written smaller.
    let size = if long > NAME && !name.contains(' ') { (12.0 * NAME / long).max(9.5) } else { 12.0 };
    let r = ui.text_in(Text::new(name).size(size).line_height(size + 3.0).lines(2).muted(), lay().w(NAME));
    if long > NAME { ui.tip(&r, name); }
}
/// A switch at the end of its name.
#[track_caller]
pub fn switch(ui: &mut Ui, name: &str, about: &str, on: &mut bool) -> Response {
    ui.key(name, |ui| ui.row(lay().min_h(32.0).gap(8.0), |ui| {
        let r = ui.text_in(Text::new(name).size(12.5).lines(2), lay().grow());
        if !about.is_empty() { ui.tip(&r, about); }
        ui.toggle(on)
    }))
}

/// A slider with its name and its number: double click brings the usual value back.
pub struct Slide<'a> { name: &'a str, from: f64, to: f64, usual: f64, zero: bool, show: &'a dyn Fn(f64) -> String, icon: &'a str }
impl<'a> Slide<'a> {
    pub fn new(name: &'a str, from: f64, to: f64, usual: f64) -> Slide<'a> { Slide { name, from, to, usual, zero: false, show: &percent, icon: "" } }
    /// The filled part starts at zero.
    pub fn both_ways(mut self) -> Self { self.zero = true; self.show = &signed; self }
    pub fn show_as(mut self, f: &'a dyn Fn(f64) -> String) -> Self { self.show = f; self }
    /// An icon in the name's place.
    pub fn icon(mut self, icon: &'a str) -> Self { self.icon = icon; self }
    /// `more`: at the row's end (keys, a mute).
    pub fn with(self, ui: &mut Ui, v: &mut f64, more: impl FnOnce(&mut Ui)) -> Response {
        ui.key(("slide", self.name), |ui| ui.row(lay().h(30.0).gap(6.0), |ui| {
            if self.icon.is_empty() { label(ui, self.name); } else {
                let c = ui.theme.text2;
                let r = ui.row(lay().w(24.0), |ui| ui.icon(self.icon, 17.0, c));
                ui.tip(&r, self.name);
            }
            let mut s = Slider::new(v, self.from..=self.to).default(self.usual).show_as(self.show).no_bubble();
            if self.zero { s = s.from_zero(); }
            let r = ui.row(lay().grow().min_w(60.0), |ui| s.show(ui));
            ui.text_in(Text::new((self.show)(*v)).size(11.0).mono().ltr().align(TextAlign::End), lay().w(40.0));
            more(ui);
            r
        }))
    }
    pub fn show(self, ui: &mut Ui, v: &mut f64) -> Response { self.with(ui, v, |_| {}) }
}
/// A speed on a slider: 0.25 to 4 with 1 in the middle.
pub fn speed_slide(ui: &mut Ui, name: &str, speed: &mut f64) -> Response {
    let mut k = speed.max(0.01).log2();
    let show = |k: f64| times(k.exp2());
    let r = Slide::new(name, -2., 2., 0.).show_as(&show).icon("gauge").show(ui, &mut k);
    if r.changed { *speed = (k.exp2() * 100.).round() / 100.; }
    r
}

/// What a press on a value's keys asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAct { None, Toggle, Back, Next }
/// A value's keys: the diamond (full: a key is at the playhead) and, once it has some, the way to the one before and the next.
pub fn keys(ui: &mut Ui, on: bool, before: bool, after: bool, has: bool) -> KeyAct {
    let mut act = KeyAct::None;
    // Times run from left to right in every language.
    ui.ltr(|ui| ui.row(lay().w(if has { 46.0 } else { 18.0 }).h(22.0), |ui| {
        let arrow = |ui: &mut Ui, icon: &str, there: bool, name: &str| {
            let (c, hover) = (ui.theme.text2, ui.theme.text);
            let r = ui.canvas(lay().size(14.0, 22.0), if there { Sense::CLICK } else { Sense::NONE }, |p, r| {
                let b = Rect::around(p.rect().center(), 11.0, 11.0);
                p.icon(icon, b, if !there { c.fade(0.3) } else if r.hovered { hover } else { c });
            });
            r.tip(ui, name).clicked
        };
        if has && arrow(ui, "caret-left", before, &t("editor.key.back")) { act = KeyAct::Back; }
        let (accent, quiet) = (ui.theme.accent_text, ui.theme.text2);
        let r = ui.canvas(lay().size(18.0, 22.0), Sense::CLICK, |p, r| {
            let c = p.rect().center();
            p.turn(45.0, c, |p| { let q = Rect::around(c, 7.5, 7.5); if on { p.fill(q, 1.5, accent) } else { p.stroke(q, 1.5, 1.4, if has || r.hovered { accent } else { quiet }) } });
        });
        if r.tip(ui, t("editor.key")).clicked { act = KeyAct::Toggle; }
        if has && arrow(ui, "caret-right", after, &t("editor.key.next")) { act = KeyAct::Next; }
    }));
    act
}

/// Colours in a row, any other one behind the last circle. Its answer: the colour, and whether the hand is off it.
#[track_caller]
pub fn colours(ui: &mut Ui, current: &str, recent: &[String]) -> Option<(String, bool)> {
    let id = ui.id();
    let mut picked = None;
    let mut open = *ui.state::<bool>(id);
    ui.key(id, |ui| ui.wrap(lay().gap(7.0).pads(0.0, 5.0, 0.0, 5.0), |ui| {
        for hex in PALETTE {
            let on = hex.eq_ignore_ascii_case(current);
            if swatch(ui, hex, on).clicked { picked = Some((hex.to_string(), true)); }
        }
        let other = !PALETTE.iter().any(|p| p.eq_ignore_ascii_case(current)) && !current.is_empty();
        let (ring, line) = (ui.theme.text, ui.theme.stroke_strong);
        let own = Color::parse(current);
        let r = ui.canvas(lay().size(22.0, 22.0).radius(11.0), Sense::CLICK | Sense::FOCUS, |p, r| {
            let b = p.rect();
            let c = b.center();
            let radius = if other { 7.0 } else if r.hovered { 11.0 } else { 10.0 };
            for i in 0..12 { p.arc(c, radius / 2.0, i as f32 / 12.0, 1.0 / 11.0, radius, Color::from_hsv(i as f32 * 30.0, 0.75, 0.95)); }
            if other && let Some(own) = own { p.circle(c, 7.0, own); p.stroke(b, 11.0, 2.0, ring); } else { p.stroke(b.shrink(if r.hovered { 0.0 } else { 1.0 }), 11.0, 1.0, line); }
        });
        ui.name(r.id, &t("editor.colour.custom"), Role::Button);
        ui.tip(&r, t("editor.colour.custom"));
        if r.clicked { open = !open; }
        ui.popup(&r, &mut open, PopupOptions { pad: 14.0, side: Side::Below, ..Default::default() }, |ui| {
            let mut c = own.unwrap_or(Color::WHITE);
            let late: Vec<Color> = recent.iter().filter_map(|c| Color::parse(c)).take(8).collect();
            let r = ColorPicker::new(&mut c).swatches(&late).show(ui);
            if r.changed || r.drag_ended { picked = Some((c.hex(), r.drag_ended)); }
        });
    }));
    *ui.state::<bool>(id) = open;
    picked
}
fn swatch(ui: &mut Ui, hex: &str, on: bool) -> Response {
    let c = Color::parse(hex).unwrap_or(Color::WHITE);
    let (ring, line) = (ui.theme.text, ui.theme.stroke_strong);
    let r = ui.canvas(lay().size(22.0, 22.0).radius(11.0), Sense::CLICK | Sense::FOCUS, |p, r| {
        let b = p.rect();
        p.fill(if on { b.shrink(4.0) } else if r.hovered { b } else { b.shrink(1.0) }, 11.0, c);
        if on { p.stroke(b, 11.0, 2.0, ring); } else { p.stroke(b.shrink(if r.hovered { 0.0 } else { 1.0 }), 11.0, 1.0, line); }
    });
    ui.name(r.id, hex, Role::Button);
    r
}
/// Black or white, whichever reads on the colour.
pub fn ink_on(c: Color) -> Color { if is_light([c.r(), c.g(), c.b()]) { Color::BLACK } else { Color::WHITE } }

/// Tiles to choose one of, `columns` in a row: an icon over a word (or the word alone).
#[track_caller]
pub fn choices<T: PartialEq + Copy>(ui: &mut Ui, columns: u32, now: Option<T>, items: &[(T, &str, String)]) -> Option<T> {
    let id = ui.id();
    let mut picked = None;
    ui.key(id, |ui| ui.grid(columns, lay().gap(6.0), |ui| for (i, (v, icon, words)) in items.iter().enumerate() {
        if ui.key(i, |ui| choice(ui, now == Some(*v), icon, words)).clicked { picked = Some(*v); }
    }));
    picked
}
pub fn choice(ui: &mut Ui, on: bool, icon: &str, words: &str) -> Response {
    let (fill, over, lit) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen);
    let (ink, quiet, accent) = (ui.theme.text, ui.theme.text2, ui.theme.accent_text);
    let id = ui.id();
    let h = ui.fade(id.with("h"), false);
    let r = ui.sensed_col(lay().h(if icon.is_empty() { 32.0 } else { 52.0 }).radius(10.0).center().gap(3.0).pad_xy(2.0, 0.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
        let k = ui.fade(r.id.with("over"), r.hovered).max(h);
        ui.under(|p| { let b = p.rect(); p.fill(b, 10.0, if on { lit } else { fill.mix(over, k) }); });
        if icon == "eraser" { eraser(ui, if on { accent } else { quiet }); } else if !icon.is_empty() { ui.icon(icon, 18.0, if on { accent } else { quiet }); }
        let size = if icon.is_empty() { 12.0 } else { 11.0 };
        let (long, room) = (ui.measure(Text::new(words).size(size).semi()).x, r.rect.w - 6.0);
        let size = if room > 20.0 && long > room { (size * room / long).max(9.0) } else { size };
        ui.text(Text::new(words).size(size).weight(if on { Weight::Semi } else { Weight::Regular }).color(if on { ink } else { quiet.mix(ink, k) }).center());
    });
    ui.name(r.id, words, Role::Choice);
    r
}

/// A button as wide as its place, for a grid of two.
#[track_caller]
pub fn wide_button(ui: &mut Ui, icon: &str, words: &str, on: bool) -> Response {
    let id = ui.id();
    ui.key(id, |ui| {
        let (fill, over, lit) = (ui.theme.choice_fill, ui.theme.ghost_hover, ui.theme.accent_chosen);
        let (ink, accent, quiet) = (ui.theme.text, ui.theme.accent_text, ui.theme.text2);
        let r = ui.sensed_row(lay().h(34.0).wide().radius(10.0).center().gap(7.0).pad_xy(8.0, 0.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
            let k = ui.fade(r.id.with("over"), r.hovered);
            ui.under(|p| { let b = p.rect(); p.fill(b, 10.0, if on { lit } else { fill.mix(over, k) }); });
            if !icon.is_empty() { ui.icon(icon, 16.0, if on { accent } else { quiet }); }
            let (long, room) = (ui.measure(Text::new(words).size(12.0).medium()).x, r.rect.w - if icon.is_empty() { 16.0 } else { 39.0 });
            ui.text(Text::new(words).size(if room > 20.0 && long > room { (12.0 * room / long).max(9.5) } else { 12.0 }).medium().color(ink));
        });
        ui.name(r.id, words, Role::Button);
        r
    })
}

/// The icon set has none: a slanted rubber over the line it leaves.
fn eraser(ui: &mut Ui, c: Color) {
    ui.canvas(lay().size(18.0, 18.0), Sense::NONE, |p, _| if let Some(g) = p.svg("M9.6,2.6 L15.4,8.4 L8.8,15 L5.4,15 L2.4,12 A1.6,1.6 0 0 1 2.4,9.8 Z M6.2,6 L12,11.8 M8.8,15 L15.6,15") { p.path_stroke(&g, Vec2::ZERO, 1.0, 1.25, c); });
}
