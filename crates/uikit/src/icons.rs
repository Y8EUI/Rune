//! The icons: Phosphor's own (assets/icons.txt, filled outlines) and the ones it lacks, drawn here as centre lines
//! widened with its 16-unit round stroke. All in a square of 256.
use crate::svg::{self, Seg};
use std::collections::HashMap;
use std::sync::LazyLock;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::Result;
use windows_numerics::Vector2;

const EYE: &str = "M32,128 C64,72 104,56 128,56 C152,56 192,72 224,128 C192,184 152,200 128,200 C104,200 64,184 32,128 Z M160,128 A32,32 0 1 1 96,128 A32,32 0 1 1 160,128 Z";
const FLIP: &str = "M128,32 V224 M96,72 L32,184 H96 Z M160,72 L224,184 H160 Z";
macro_rules! locked { ($more:literal) => { concat!("M56,96 H200 A8,8 0 0 1 208,104 V208 A8,8 0 0 1 200,216 H56 A8,8 0 0 1 48,208 V104 A8,8 0 0 1 56,96 Z", $more) } }
/// Name, centre lines, degrees turned round the middle.
const DRAWN: &[(&str, &str, f32)] = &[
    ("eye", EYE, 0.0),
    ("lock", locked!(" M88,96 V72 A40,40 0 0 1 168,72 V96"), 0.0),
    ("lock-open", locked!(" M88,96 V72 A40,40 0 0 1 164,52"), 0.0),
    ("trophy", "M72,40 H184 V96 A56,56 0 0 1 72,96 Z M72,64 H40 V76 A32,32 0 0 0 72,108 M184,64 H216 V76 A32,32 0 0 1 184,108 M128,152 V184 M96,184 H160 M88,216 H168", 0.0),
    ("magnet", "M56,40 H104 V136 A24,24 0 0 0 152,136 V40 H200 V136 A72,72 0 0 1 56,136 Z M56,88 H104 M152,88 H200", 0.0),
    ("snowflake", "M128,32 V224 M45,80 L211,176 M45,176 L211,80 M104,48 L128,72 L152,48 M104,208 L128,184 L152,208", 0.0),
    ("flag", "M56,224 V40 M56,56 H208 L168,104 L208,152 H56", 0.0),
    ("flip-horizontal", FLIP, 0.0),
    ("flip-vertical", FLIP, 90.0),
    ("trim-start", "M152,40 V216 M104,72 H56 V184 H104 M208,128 H184", 0.0),
    ("trim-end", "M104,40 V216 M152,72 H200 V184 H152 M48,128 H72", 0.0),
    ("eyedropper", "M40,216 V192 L136,96 L160,120 L64,216 Z M112,72 L184,144 M148,108 L176,80 M220,56 A24,24 0 1 1 172,56 A24,24 0 1 1 220,56 Z", 0.0),
    ("dice-five", "M64,40 H192 A24,24 0 0 1 216,64 V192 A24,24 0 0 1 192,216 H64 A24,24 0 0 1 40,192 V64 A24,24 0 0 1 64,40 Z M92,92 A4,4 0 1 1 91.9,92 Z M164,92 A4,4 0 1 1 163.9,92 Z M128,128 A4,4 0 1 1 127.9,128 Z M92,164 A4,4 0 1 1 91.9,164 Z M164,164 A4,4 0 1 1 163.9,164 Z", 0.0),
    ("heart", "M128,224 C128,224 24,168 24,102 A54,54 0 0 1 78,48 C100.59,48 119.94,60.31 128,80 C136.06,60.31 155.41,48 178,48 A54,54 0 0 1 232,102 C232,168 128,224 128,224 Z", 0.0),
    ("house", "M40,216 V116 L128,40 L216,116 V216 H152 V160 H104 V216 Z", 0.0),
    ("question", "M224,128 A96,96 0 1 1 32,128 A96,96 0 1 1 224,128 Z M128,144 V136 C145.67,136 160,123.46 160,108 C160,92.54 145.67,80 128,80 C110.33,80 96,92.54 96,108 V112 M128,172 A4,4 0 1 1 127.9,172 Z", 0.0),
    ("info", "M224,128 A96,96 0 1 1 32,128 A96,96 0 1 1 224,128 Z M120,120 H128 V176 H136 M128,80 A4,4 0 1 1 127.9,80 Z", 0.0),
    ("file-text", "M152,32 H56 A8,8 0 0 0 48,40 V216 A8,8 0 0 0 56,224 H200 A8,8 0 0 0 208,216 V88 Z M152,32 V88 H208 M96,136 H160 M96,172 H160", 0.0),
    ("monitor", "M48,56 H208 A16,16 0 0 1 224,72 V168 A16,16 0 0 1 208,184 H48 A16,16 0 0 1 32,168 V72 A16,16 0 0 1 48,56 Z M32,152 H224", 0.0),
    ("push-pin", "M88,40 H168 M104,40 V112 L72,144 H184 L152,112 V40 M128,144 V224", 45.0),
    ("squares-four", "M48,48 H104 V104 H48 Z M152,48 H208 V104 H152 Z M48,152 H104 V208 H48 Z M152,152 H208 V208 H152 Z", 0.0),
    ("cloud", "M84,192 A36,36 0 0 1 72.9,121.7 A52,52 0 1 1 175.4,104.2 A44,44 0 1 1 180,192 Z", 0.0),
    ("hd", "M40,60 H216 A16,16 0 0 1 232,76 V180 A16,16 0 0 1 216,196 H40 A16,16 0 0 1 24,180 V76 A16,16 0 0 1 40,60 Z M72,100 V156 M112,100 V156 M72,128 H112 M148,100 V156 H158 A28,28 0 0 0 158,100 Z", 0.0),
    ("caret-up", "M48,160 L128,80 L208,160", 0.0),
    ("arrow-down", "M128,40 V216 M56,144 L128,216 L200,144", 0.0),
    ("dots-three", "M64,128 A4,4 0 1 1 63.9,128 Z M128,128 A4,4 0 1 1 127.9,128 Z M192,128 A4,4 0 1 1 191.9,128 Z", 0.0),
    ("link", "M112,80 L132,60 A45,45 0 0 1 196,124 L168,152 A45,45 0 0 1 108,156 M144,176 L124,196 A45,45 0 0 1 60,132 L88,104 A45,45 0 0 1 148,100", 0.0),
    ("list", "M40,64 H216 M40,128 H216 M40,192 H216", 0.0),
];
/// Icons that point: they turn round with a right-to-left layout.
const POINTING: &[&str] = &["arrow-left", "arrow-right", "caret-left", "caret-right", "sign-out", "arrow-up-right", "arrow-square-out", "share-fat"];

static PHOSPHOR: LazyLock<HashMap<&'static str, (&'static str, &'static str)>> = LazyLock::new(|| {
    include_str!("../../../assets/icons.txt").lines().filter_map(|l| {
        let mut p = l.split('\t');
        Some((p.next()?, (p.next()?, p.next().unwrap_or(""))))
    }).collect()
});
pub fn names() -> Vec<&'static str> {
    let mut v: Vec<_> = PHOSPHOR.keys().copied().chain(DRAWN.iter().map(|d| d.0)).chain(["eye-slash"]).collect();
    v.sort_unstable();
    v.dedup();
    v
}
pub fn points(name: &str) -> bool { POINTING.contains(&name) }

#[derive(Clone)]
pub(crate) struct Glyph { pub shape: ID2D1PathGeometry1, pub back: Option<ID2D1PathGeometry1>, pub lines: bool, pub turn: f32 }

pub(crate) fn load(f: &ID2D1Factory1, name: &str) -> Option<Glyph> {
    if let Some((d, back)) = PHOSPHOR.get(name) {
        return Some(Glyph { shape: geometry(f, &svg::parse(d), true).ok()?, back: (!back.is_empty()).then(|| geometry(f, &svg::parse(back), true).ok()).flatten(), lines: false, turn: 0.0 });
    }
    let (d, turn) = match name {
        "eye-slash" => (format!("{EYE} M56,40 L200,216"), 0.0),
        _ => DRAWN.iter().find(|d| d.0 == name).map(|d| (d.1.to_string(), d.2))?,
    };
    Some(Glyph { shape: geometry(f, &svg::parse(&d), false).ok()?, back: None, lines: true, turn })
}

/// Any outline as a Direct2D geometry (`filled`: with the even-odd rule off, as SVG's default).
pub(crate) fn geometry(f: &ID2D1Factory1, segs: &[Seg], filled: bool) -> Result<ID2D1PathGeometry1> {
    let v = |p: crate::geom::Vec2| Vector2 { x: p.x, y: p.y };
    unsafe {
        let g = f.CreatePathGeometry()?;
        let s = g.Open()?;
        s.SetFillMode(D2D1_FILL_MODE_WINDING);
        let (mut open, mut start) = (false, crate::geom::Vec2::ZERO);
        let begin = if filled { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW };
        for seg in segs {
            match *seg {
                Seg::Move(p) => { if open { s.EndFigure(D2D1_FIGURE_END_OPEN); } start = p; open = false; continue; }
                Seg::Close => { if open { s.EndFigure(D2D1_FIGURE_END_CLOSED); } open = false; continue; }
                _ if !open => { s.BeginFigure(v(start), begin); open = true; }
                _ => {}
            }
            match *seg {
                Seg::Line(p) => s.AddLine(v(p)),
                Seg::Cubic(a, b, c) => s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: v(a), point2: v(b), point3: v(c) }),
                _ => {}
            }
        }
        if open { s.EndFigure(D2D1_FIGURE_END_OPEN); }
        s.Close()?;
        Ok(g)
    }
}
