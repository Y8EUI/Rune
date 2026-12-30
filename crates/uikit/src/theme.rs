//! The window's colours: our own, a night sky before sunrise, or a custom theme from one or two picked colours by Discord's profile rules.
use crate::geom::{Color, Fill, vec2};
use rune_core::settings::Appearance;

macro_rules! theme {
    ($($(#[$m:meta])* $f:ident),* $(,)?) => {
        #[derive(Clone, Debug, PartialEq)]
        pub struct Theme {
            $($(#[$m])* pub $f: Color,)*
            /// The window's second colour (a custom theme of two): a gradient down from `bg`.
            pub bg_end: Option<Color>,
            /// Dark words on a light window.
            pub light: bool,
            /// The window's ground is the sky (our own look only).
            pub sky: bool,
        }
    };
}
theme! {
    bg, nav_bg,
    /// Cards. A custom theme's is a see-through veil: over a video or another page use `flyout`.
    surface, card_hover,
    /// Menus, drop-downs, dialogs, tooltips: always solid.
    flyout, flyout_raised, flyout_stroke,
    /// A quiet button at rest, held; a choice card at rest, held; a ghost button and an icon button hovered.
    hover_fill, press_fill, choice_fill, choice_press, ghost_hover, icon_hover,
    focus_ring, on_stroke_strong,
    stroke, stroke_strong,
    /// The outline of a field or an outlined button: 3:1 against the cards.
    control_stroke,
    text, text2, idle,
    accent, accent_hover, accent_pressed, accent_soft, accent_chosen, on_accent,
    /// The accent as words or a thin mark on a card (reads 4.5:1).
    accent_text,
    success, success_soft, warning, warning_soft, danger, danger_soft,
    field, field_hover, number_field, item_chosen,
    /// Darker panels (the editor), boxes in the page's colour, the player's near black.
    panel, panel_solid, box_fill, timeline_card, timeline_chosen, hero, player, floating_bar,
    scrim, scrim_saving, scrim_share, scrim_deep, hero_fade, strip, strip_shade, tile, ring_disc, seek_tip,
    on_video, on_video_accent,
}

/// Night above, the first light at the lower edge.
const SKY: [(f32, Color); 6] = [(0.0, Color::rgb(0x0F1927)), (0.55, Color::rgb(0x172637)), (0.8, Color::rgb(0x253449)), (0.915, Color::rgb(0x473F58)), (0.975, Color::rgb(0x8A5C58)), (1.0, Color::rgb(0xBC8058))];

impl Default for Theme { fn default() -> Theme { Theme::own() } }

impl Theme {
    pub fn from(a: &Appearance) -> Theme {
        match (a.theme.eq_ignore_ascii_case("custom"), Color::parse(&a.first)) {
            (true, Some(first)) => Theme::custom(first, a.second.as_deref().and_then(Color::parse)),
            _ => Theme::own(),
        }
    }

    /// The program's own look.
    pub fn own() -> Theme {
        let c = |v: u32| Color(if v >> 24 == 0 { v | 0xFF00_0000 } else { v });
        Theme {
            bg: c(0x142231), nav_bg: c(0x14202F), surface: c(0x1C2B3C), card_hover: c(0x243649),
            flyout: c(0x1E2D3F), flyout_raised: c(0x27394D), flyout_stroke: c(0x3B4F64),
            hover_fill: c(0x14FFFFFF), press_fill: c(0x0FFFFFFF), choice_fill: c(0x0DFFFFFF), choice_press: c(0x0AFFFFFF),
            ghost_hover: c(0x26FFFFFF), icon_hover: c(0x1FFFFFFF), focus_ring: Color::WHITE, on_stroke_strong: Color::WHITE,
            stroke: c(0x2F4257), stroke_strong: c(0x4A6076), control_stroke: c(0x7189A0),
            text: c(0xEEF3F6), text2: c(0xB0C0CD), idle: c(0x93A6B6),
            accent: c(0xFFB45C), accent_hover: c(0xFFC47E), accent_pressed: c(0xE89F49), accent_soft: c(0x3A3738), accent_chosen: c(0x54483F),
            on_accent: c(0x23180B), accent_text: c(0xFFC079),
            success: c(0x5BD6A0), success_soft: c(0x1F3E42), warning: c(0xF4D35E), warning_soft: c(0x3A3F3E), danger: c(0xFF8A6E), danger_soft: c(0x462F37),
            field: c(0x111D2B), field_hover: c(0x162434), number_field: c(0x0E1824), item_chosen: c(0x2C3F54),
            panel: c(0x14202F), panel_solid: c(0x14202F), box_fill: c(0x111C2A), timeline_card: c(0x1A2839), timeline_chosen: c(0x3A4F66),
            hero: c(0x0F1927), player: c(0x070C13), floating_bar: c(0xE8101A28),
            scrim: c(0xB0090F18), scrim_saving: c(0xC0090F18), scrim_share: c(0xC8090F18), scrim_deep: c(0xD8090F18), hero_fade: c(0x99101A28),
            strip: c(0x101B29), strip_shade: c(0xC00E1824), tile: c(0x0E1824), ring_disc: c(0xEE111C2A), seek_tip: c(0xD0101A28),
            on_video: c(0xEEF3F6), on_video_accent: c(0xFFC079),
            bg_end: None, light: false, sky: true,
        }
    }

    /// One or two picked colours: they are the window under a 60 % overlay, cards are veils over it. A light first pick gives a light theme.
    pub fn custom(first: Color, second: Option<Color>) -> Theme {
        let k = Theme::own();
        let pick = first.0 & 0xFF_FFFF;
        let dark = discord::is_dark(pick);
        let bg = discord::overlaid(pick, dark);
        let bg_end = second.map(|s| discord::overlaid(s.0 & 0xFF_FFFF, dark));
        let button = discord::button(pick);
        let end = if dark { 0 } else { 0xFF_FFFF };
        let modal = Color::rgb(discord::modal(pick, second.map_or(pick, |s| s.0 & 0xFF_FFFF), dark));
        let by = |d: u32, l: u32| Color(if dark { d } else { l });
        let (surface, card_hover) = (by(0x2997979F, 0x3DFFFFFF), by(0x3397979F, 0x5CFFFFFF));
        let (stroke, text, text2) = (by(0x14FFFFFF, 0x14000000), by(0xF5FFFFFF, 0xF5000000), by(0xC2FFFFFF, 0xC2000000));
        let ink = text.0 & 0xFF_FFFF;
        let cards: Vec<u32> = [Some(bg), bg_end].into_iter().flatten().map(|b| over(surface.0, b)).collect();
        // The faintest alpha of the text colour that is 3:1 on the card over both ends.
        let alpha = (1..=255u32).find(|a| cards.iter().all(|&c| contrast(over(a << 24 | ink, c), c) >= 3.0)).unwrap_or(255);
        let control_stroke = Color(alpha << 24 | ink);
        let stroke_strong = Color((((stroke.0 >> 24) + alpha) as f64 / 2.0).round_ties_even() as u32) .0 << 24 | ink;
        let on_cards = |c: u32| cards.iter().all(|&s| contrast(c, s) >= 4.5);
        let status = |c: Color| if dark { c.0 & 0xFF_FFFF } else { walk(c.0 & 0xFF_FFFF, -1.0, on_cards) };
        let (success, warning, danger) = (status(k.success), status(k.warning), status(k.danger));
        let field = by(0x4D000000, 0x4DFFFFFF);
        let box_fill = by(0x14FFFFFF, 0x14000000);
        let lead = over(surface.0, bg);
        let mut soft = 0.13;
        if !dark {
            // A chosen chip must stand out from a resting box on a light card.
            let resting = over(box_fill.0, lead);
            while soft < 1.0 && contrast(mix(bg, button, soft), resting) < 1.2 { soft += 0.01; }
        }
        let subtext = over(text2.0, bg);
        let o = Color::rgb;
        Theme {
            bg: o(bg), nav_bg: surface, surface, card_hover, flyout: modal, flyout_raised: modal, flyout_stroke: stroke,
            hover_fill: by(0x0AFFFFFF, 0x14000000), press_fill: by(0x0FFFFFFF, 0x1F000000),
            choice_fill: by(0x0DFFFFFF, 0x0D000000), choice_press: by(0x0AFFFFFF, 0x0A000000),
            ghost_hover: by(0x26FFFFFF, 0x26000000), icon_hover: by(0x1FFFFFFF, 0x1F000000),
            focus_ring: by(0xFFFFFFFF, 0xFF000000), on_stroke_strong: text,
            stroke, stroke_strong: Color(stroke_strong), control_stroke, text, text2, idle: o(mix(subtext, bg, 0.15)),
            accent: o(button), accent_hover: o(mix(button, end, 0.1)), accent_pressed: o(mix(button, end, 0.2)),
            accent_soft: o(mix(bg, button, soft)), accent_chosen: o(mix(lead, button, 0.18)), on_accent: Color::WHITE,
            accent_text: o(walk(button, if dark { 1.0 } else { -1.0 }, on_cards)),
            success: o(success), success_soft: o(mix(bg, success, 0.15)), warning: o(warning), warning_soft: o(mix(bg, warning, 0.15)),
            danger: o(danger), danger_soft: o(mix(bg, danger, 0.15)),
            field, field_hover: by(0x40000000, 0x40FFFFFF), number_field: field, item_chosen: card_hover,
            panel: surface, panel_solid: modal, box_fill,
            timeline_card: o(over(if dark { surface.0 } else { 0x14000000 }, bg)), timeline_chosen: o(mix(over(stroke.0, bg), subtext, 0.1)),
            on_video_accent: o(walk(button, 1.0, |c| contrast(c, 0x171211) >= 4.5)),
            bg_end: bg_end.map(o), light: !dark, sky: false,
            ..k // the video area keeps our own near black: a clip's colours are judged on it
        }
    }

    /// The window's own fill: the sky, one colour, or two from top to bottom (the first held through the top fifth).
    pub fn window_fill(&self) -> Fill {
        if self.sky { return Fill::Stops { from: vec2(0.0, 0.0), to: vec2(0.0, 1.0), stops: &SKY }; }
        match self.bg_end { Some(b) => Fill::Linear { from: vec2(0.0, 0.0), to: vec2(0.0, 1.0), a: self.bg, b, hold: 0.2 }, None => self.bg.into() }
    }
}

pub(crate) fn mix(a: u32, b: u32, t: f64) -> u32 {
    let ch = |s: u32| { let (x, y) = ((a >> s & 255) as f64, (b >> s & 255) as f64); ((x + (y - x) * t).round_ties_even() as u32) << s };
    ch(16) | ch(8) | ch(0)
}
fn over(argb: u32, bg: u32) -> u32 { mix(bg, argb & 0xFF_FFFF, (argb >> 24) as f64 / 255.0) }
pub(crate) fn luminance(rgb: u32) -> f64 { discord::luminance([16, 8, 0].map(|s| (rgb >> s & 255) as f64)) }
pub(crate) fn contrast(a: u32, b: u32) -> f64 { let (a, b) = (luminance(a), luminance(b)); (a.max(b) + 0.05) / (a.min(b) + 0.05) }
/// Its lightness moved 0.01 at a time (OKLCH: hue and chroma stay) until it reads.
fn walk(colour: u32, sign: f64, reads: impl Fn(u32) -> bool) -> u32 {
    let (l, c, h) = oklch::from_rgb(colour);
    let (mut now, mut x) = (colour, l);
    while !reads(now) && (0.0..=1.0).contains(&x) { now = oklch::to_rgb(x, c, h); x += sign * 0.01; }
    now
}

/// OKLCH for sRGB: colours that keep the same lightness across hues.
pub mod oklch {
    fn lin(c: f64) -> f64 { if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } }
    fn gamma(c: f64) -> f64 { if c <= 0.0031308 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 } }
    pub fn from_rgb(rgb: u32) -> (f64, f64, f64) {
        let [r, g, b] = [16, 8, 0].map(|s| lin((rgb >> s & 255) as f64 / 255.0));
        let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).cbrt();
        let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).cbrt();
        let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).cbrt();
        let a = 1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s;
        let bb = 0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s;
        (0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s, a.hypot(bb), bb.atan2(a).to_degrees().rem_euclid(360.0))
    }
    /// Outside sRGB the chroma is lowered; lightness and hue stay.
    pub fn to_rgb(l: f64, c: f64, h: f64) -> u32 {
        let (rgb, inside) = attempt(l, c, h);
        if inside { return rgb; }
        let (mut lo, mut hi) = (0.0, c);
        for _ in 0..24 { let mid = (lo + hi) / 2.0; if attempt(l, mid, h).1 { lo = mid } else { hi = mid } }
        attempt(l, lo, h).0
    }
    fn attempt(big: f64, c: f64, h: f64) -> (u32, bool) {
        let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
        let l = (big + 0.3963377774 * a + 0.2158037573 * b).powi(3);
        let m = (big - 0.1055613458 * a - 0.0638541728 * b).powi(3);
        let s = (big - 0.0894841775 * a - 1.2914855480 * b).powi(3);
        let mut inside = true;
        let rgb = [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
            -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s].iter().fold(0, |rgb, &v| {
            inside &= (-0.0001..=1.0001).contains(&v);
            rgb << 8 | (gamma(v.clamp(0.0, 1.0)).clamp(0.0, 1.0) * 255.0).round_ties_even() as u32
        });
        (rgb, inside)
    }
}

/// Discord's profile-theme rules, with chroma-js 2.4.2's own rounding and clipping (the shades depend on both).
mod discord {
    type Rgb = [f64; 3];
    fn rgb(v: u32) -> Rgb { [16, 8, 0].map(|s| (v >> s & 255) as f64) }
    fn js_round(v: f64) -> f64 { (v + 0.5).floor() }
    fn pack(c: Rgb) -> u32 { (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32 }

    pub fn is_dark(first: u32) -> bool { let [r, g, b] = rgb(first); 0.299 * r + 0.587 * g + 0.114 * b < 127.5 }
    /// Under the 60 % overlay: black when dark, white when light.
    pub fn overlaid(pick: u32, dark: bool) -> u32 { pack(rgb(pick).map(|c| js_round(0.4 * c + if dark { 0.0 } else { 153.0 }))) }
    /// Moved in Lab lightness, 18 a step, until it is 7 to 10 times lighter or darker than white (100 steps at most).
    pub fn button(first: u32) -> u32 {
        let mut c = rgb(first);
        for _ in 0..100 {
            let now = 1.05 / (luminance(c) + 0.05);
            if (7.0..=10.0).contains(&now) { break; }
            // Nothing is brighter than white, so too little contrast darkens and too much brightens.
            c = darken(c, if now < 7.0 { 1.0 } else { -1.0 });
        }
        pack(c.map(js_round))
    }
    /// Behind a dialog: both picks mixed in Lab, HSL lightness held to 0..0.1 (dark) or 0.8..1 (light).
    pub fn modal(first: u32, second: u32, dark: bool) -> u32 {
        let (a, b) = (to_lab(rgb(first)), to_lab(rgb(second)));
        let (h, s, l) = to_hsl(from_lab([0, 1, 2].map(|i| a[i] + 0.5 * (b[i] - a[i]))));
        let l = (100.0 * l + 0.5).floor() / 100.0;
        pack(from_hsl(h, s, if dark { l.clamp(0.0, 0.1) } else { l.clamp(0.8, 1.0) }))
    }
    pub fn luminance(c: Rgb) -> f64 {
        let l = |c8: f64| { let c = c8 / 255.0; if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } };
        0.2126 * l(c[0]) + 0.7152 * l(c[1]) + 0.0722 * l(c[2])
    }
    const WHITE: Rgb = [0.95047, 1.0, 1.08883];
    fn to_lab(c: Rgb) -> Rgb {
        let [r, g, b] = c.map(|c8| { let c = c8 / 255.0; if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) } });
        let axis = |t: f64| if t > 0.008856452 { t.cbrt() } else { t / 0.12841855 + 0.137931034 };
        let x = axis((0.4124564 * r + 0.3575761 * g + 0.1804375 * b) / WHITE[0]);
        let y = axis(0.2126729 * r + 0.7151522 * g + 0.072175 * b);
        let z = axis((0.0193339 * r + 0.119192 * g + 0.9503041 * b) / WHITE[2]);
        [(116.0 * y - 16.0).max(0.0), 500.0 * (x - y), 200.0 * (y - z)]
    }
    fn from_lab(lab: Rgb) -> Rgb {
        let axis = |t: f64| if t > 0.206896552 { t * t * t } else { 0.12841855 * (t - 0.137931034) };
        let y = (lab[0] + 16.0) / 116.0;
        let (x, z) = (WHITE[0] * axis(y + lab[1] / 500.0), WHITE[2] * axis(y - lab[2] / 200.0));
        let y = axis(y);
        [3.2404542 * x - 1.5371385 * y - 0.4985314 * z, -0.969266 * x + 1.8760108 * y + 0.041556 * z, 0.0556434 * x - 0.2040259 * y + 1.0572252 * z]
            .map(|r| (255.0 * if r <= 0.00304 { 12.92 * r } else { 1.055 * r.powf(1.0 / 2.4) - 0.055 }).clamp(0.0, 255.0))
    }
    fn darken(c: Rgb, amount: f64) -> Rgb { let mut lab = to_lab(c); lab[0] -= 18.0 * amount; from_lab(lab) }
    fn to_hsl(c: Rgb) -> Rgb3 {
        let [r, g, b] = c.map(|v| v / 255.0);
        let (mn, mx) = (r.min(g).min(b), r.max(g).max(b));
        let l = (mx + mn) / 2.0;
        if mx == mn { return (0.0, 0.0, l); }
        let d = mx - mn;
        let s = if l < 0.5 { d / (mx + mn) } else { d / (2.0 - mx - mn) };
        let h = 60.0 * if r == mx { (g - b) / d } else if g == mx { 2.0 + (b - r) / d } else { 4.0 + (r - g) / d };
        (if h < 0.0 { h + 360.0 } else { h }, s, l)
    }
    type Rgb3 = (f64, f64, f64);
    fn from_hsl(h: f64, s: f64, l: f64) -> Rgb {
        if s == 0.0 { return [l * 255.0; 3]; }
        let t2 = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
        let t1 = 2.0 * l - t2;
        [1.0 / 3.0, 0.0, -1.0 / 3.0].map(|d| {
            let t = (h / 360.0 + d).rem_euclid(1.0);
            js_round(255.0 * if 6.0 * t < 1.0 { t1 + (t2 - t1) * 6.0 * t } else if 2.0 * t < 1.0 { t2 } else if 3.0 * t < 2.0 { t1 + (t2 - t1) * (2.0 / 3.0 - t) * 6.0 } else { t1 })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn custom_themes_read() {
        for (a, b) in [(0xF48BA4, None), (0x102040, Some(0x601030)), (0xFFFFFF, None), (0x000000, None), (0xF7D6DE, Some(0xD6E8F7)), (0x808080, None)] {
            let t = Theme::custom(Color::rgb(a), b.map(Color::rgb));
            for bg in [Some(t.bg), t.bg_end].into_iter().flatten() {
                let card = t.surface.over(bg);
                assert!(t.accent_text.contrast(card) >= 4.4, "{a:06X} accent words {}", t.accent_text.contrast(card));
                assert!(t.text.over(card).contrast(card) >= 6.0, "{a:06X} words {}", t.text.over(card).contrast(card));
                assert!(t.control_stroke.over(card).contrast(card) >= 2.9);
            }
            assert!(t.on_accent.contrast(t.accent) >= 4.5);
        }
        assert!(Theme::custom(Color::WHITE, None).light);
        assert!(!Theme::custom(Color::BLACK, None).light);
    }
    #[test]
    fn oklch_there_and_back() {
        for c in [0xF48BA4u32, 0x2ED47A, 0x102030, 0xFFB020] { let (l, ch, h) = oklch::from_rgb(c); assert_eq!(oklch::to_rgb(l, ch, h), c); }
    }
    #[test]
    fn appearance() {
        let mut a = Appearance::default();
        assert_eq!(Theme::from(&a), Theme::own());
        a.theme = "custom".into(); a.first = "junk".into();
        assert_eq!(Theme::from(&a), Theme::own());
    }
}
