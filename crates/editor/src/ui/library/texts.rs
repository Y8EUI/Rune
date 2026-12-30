//! Texts: each style and each font as it looks on the picture.
use super::*;
use crate::render::Letters;
use crate::ui::inspector::parts;
use rune_core::edit::{Font, Rect, Text, TextAlign};
use rune_core::text::language;
use rune_uikit::{Image, Text as Words};

pub const STYLES: [(TextStyle, &str); 8] = [(TextStyle::Plain, "plain"), (TextStyle::Box, "box"), (TextStyle::Shadow, "shadow"), (TextStyle::Outline, "outline"), (TextStyle::Glow, "glow"), (TextStyle::Neon, "neon"),
    (TextStyle::Pill, "pill"), (TextStyle::Words, "words")];
/// Two letters to show a style with, in the window's language.
pub fn sample() -> &'static str { if language() == "ar" { "أب" } else { "Aa" } }

/// A text drawn by the edit's own hand on a see-through picture, made once on another thread. `lit`: its first word is being said.
pub fn text_picture(ui: &mut Ui, text: Text, lit: bool, w: f32, h: f32) -> Option<Image> {
    let k = ui.scale() * 1.5;
    let (pw, ph) = ((w * k).round().max(2.0) as u32, (h * k).round().max(2.0) as u32);
    let key = (&text.text, &text.font, &text.color, &text.second, text.style, (text.size * 1000.) as i32, text.align, lit, (pw, ph));
    let key = Name::new(("letters", key));
    ui.thumb(key.0, move || {
        thread_local! { static LETTERS: Option<Letters> = Letters::new().ok(); }
        LETTERS.with(|l| l.as_ref()?.picture(&text, lit, pw, ph).inspect_err(|e| rune_core::warn!("a text's sample: {e}")).ok()).map(|bgra| Pixels { w: pw, h: ph, bgra })
    }).0
}
/// A style's sample in a tile `w` by `h`.
pub fn style_picture(ui: &mut Ui, style: TextStyle, font: &str, color: &str, second: Option<&str>, w: f32, h: f32) -> Option<Image> {
    let words = if style == TextStyle::Words { format!("{0} {0}", sample()) } else { sample().to_string() };
    let (tall, wide) = (0.62, if style == TextStyle::Words { 0.86 } else { (1.5 * h / w).min(0.9) } as f64);
    let text = Text { text: words, rect: Rect::new((1. - wide) / 2., (1. - tall) / 2., wide, tall), size: if style == TextStyle::Words { 0.36 } else { 0.42 }, style, font: font.into(), color: color.into(), second: second.map(str::to_string), ..Text::default() };
    text_picture(ui, text, style == TextStyle::Words, w, h)
}
/// Words in a font at the start of a line `w` by `h`, in one colour.
pub fn font_picture(ui: &mut Ui, font: &Font, words: &str, color: Color, w: f32, h: f32) -> Option<Image> {
    let rtl = words.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}'));
    // The start of the window's own direction, whatever the words' is.
    let align = if rtl == ui.rtl() { TextAlign::Start } else { TextAlign::End };
    text_picture(ui, Text { text: words.into(), rect: Rect::new(0., 0., 1., 1.), size: 0.4, font: font.key.into(), color: color.hex(), align, ..Text::default() }, false, w, h)
}

pub fn pane(ui: &mut Ui, st: &mut EditorState) {
    ui.scroll(lay().grow().pads(0.0, 2.0, 0.0, 12.0).gap(8.0), |ui| {
        if parts::wide_button(ui, "plus", &t("editor.text.new"), false).clicked { text_edit::add(st, None); }
        parts::head(ui, &t("editor.style"), false);
        let font = st.memory.brush.text_font.clone();
        ui.grid(3, lay().gaps(8.0, 8.0), |ui| for (style, key) in STYLES {
            let name = t(&format!("editor.effect.{key}"));
            let tile_bg = ui.theme.tile;
            let r = ui.key(key, |ui| tile(ui, &name, 48.0, false, |ui, r| {
                let i = style_picture(ui, style, &font, "#FFFFFF", None, 72.0, 48.0);
                let h = ui.fade(r.id.with("zoom"), r.hovered);
                ui.canvas(lay().fill(), Sense::NONE, |p, _| { let b = p.rect(); p.fill(b, 0.0, tile_bg); if let Some(i) = &i { p.zoom(1.0 + 0.08 * h, b.center(), |p| p.image(i, b.fit(i.aspect(), false), 0.0, 1.0)); } });
            }));
            acts(ui, st, &r, &name, || Drag::Text(style));
        });
        parts::head(ui, &t("editor.font"), false);
        let ink = ui.theme.text;
        for f in fonts_for(language()) {
            let (fill, over) = (ui.theme.choice_fill, ui.theme.ghost_hover);
            let words = if language() == "ar" && !f.latin { "لقطة رائعة" } else { "Great play" };
            let r = ui.key(f.key, |ui| ui.sensed_row(lay().h(42.0).radius(12.0).pad_xy(12.0, 0.0).gap(8.0), Sense::CLICK | Sense::FOCUS, |ui, r| {
                let h = ui.fade(r.id.with("h"), r.hovered);
                ui.under(|p| { let b = p.rect(); p.fill(b, 12.0, fill.mix(over, h)); });
                let i = font_picture(ui, f, words, ink, 136.0, 38.0);
                ui.canvas(lay().size(136.0, 38.0), Sense::NONE, |p, _| if let Some(i) = &i { let b = p.rect(); p.image(i, b, 0.0, 1.0); });
                ui.text_in(Words::new(f.family).size(11.0).muted().ltr().align(rune_uikit::TextAlign::End), lay().grow());
            }));
            ui.name(r.id, f.family, Role::Button);
            if r.clicked { st.memory.brush.text_font = f.key.into(); text_edit::add(st, None); }
        }
    });
}
