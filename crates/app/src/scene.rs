//! Rune's own ground: the last light over the dunes. Shapes, no picture: nothing to read or to keep, and sharp at any size.
use rune_uikit::*;

/// What the numbers below are drawn on.
const WIDE: f32 = 1920.0;
const HIGH: f32 = 1200.0;
const SKY: [(f32, Color); 7] = [(0.0, Color::rgb(0x243850)), (0.14, Color::rgb(0x344B67)), (0.27, Color::rgb(0x54657F)), (0.33, Color::rgb(0x716E7A)), (0.4, Color::rgb(0x8E7775)), (0.47, Color::rgb(0xAA7F70)), (0.56, Color::rgb(0xC58A6C))];
/// Darker at the top for the bar, and at the foot for the buttons.
const SHADE: [(f32, Color); 6] = [(0.0, Color(0xE80F1927)), (0.09, Color(0xB80F1927)), (0.24, Color(0x000F1927)), (0.44, Color(0x000F1927)), (0.76, Color(0xD0101A28)), (1.0, Color(0xFF101A28))];
/// The dunes from the farthest: a colour, then where each begins, its top, where the next begins, and so on to the other edge.
const DUNES: [(Color, &[(f32, f32)]); 5] = [
    (Color::rgb(0xBA816C), &[(0.0, 521.0), (330.0, 463.0), (513.0, 519.0), (560.0, 517.0), (1055.0, 680.0), (1330.0, 660.0), (1600.0, 635.0), (1840.0, 548.0), (1920.0, 560.0)]),
    (Color::rgb(0x926462), &[(0.0, 658.0), (36.0, 655.0), (357.0, 806.0), (575.0, 719.0), (766.0, 756.0), (965.0, 662.0), (1175.0, 750.0), (1450.0, 650.0), (1582.0, 674.0), (1840.0, 550.0), (1920.0, 573.0)]),
    (Color::rgb(0x5A4558), &[(-90.0, 760.0), (-60.0, 755.0), (130.0, 838.0), (260.0, 822.0), (440.0, 880.0), (650.0, 806.0), (900.0, 860.0), (1285.0, 742.0), (1433.0, 789.0), (1612.0, 716.0), (1800.0, 806.0), (1890.0, 798.0), (1920.0, 800.0)]),
    (Color::rgb(0x282A40), &[(-30.0, 915.0), (200.0, 828.0), (386.0, 878.0), (460.0, 868.0), (660.0, 960.0), (900.0, 905.0), (1190.0, 985.0), (1350.0, 915.0), (1530.0, 945.0), (1810.0, 864.0), (1920.0, 872.0)]),
    (Color::rgb(0x0C1524), &[(-60.0, 1070.0), (110.0, 1030.0), (300.0, 1050.0), (470.0, 1010.0), (760.0, 1080.0), (1010.0, 1030.0), (1250.0, 1078.0), (1440.0, 1022.0), (1600.0, 1058.0), (1820.0, 1018.0), (1920.0, 1034.0)]),
];

/// A dune's outline: round over its tops, with an edge where one lies before the next.
fn outline(points: &[(f32, f32)]) -> String {
    let (x, y) = points[0];
    let mut d = format!("M{x},{y}");
    for (n, w) in points.windows(2).enumerate() {
        let ((ax, ay), (bx, by)) = (w[0], w[1]);
        let (dx, dy) = (bx - ax, by - ay);
        // Up to a top it flattens at its end, down from one at its beginning.
        let (c1, c2) = if n % 2 == 0 { ((ax + dx * 0.36, ay + dy * 0.62), (bx - dx * 0.42, by)) } else { ((ax + dx * 0.42, ay), (bx - dx * 0.36, by - dy * 0.32)) };
        d.push_str(&format!("C{},{} {},{} {bx},{by}", c1.0, c1.1, c2.0, c2.1));
    }
    d + &format!("V{HIGH}H{x}Z")
}
/// How the drawing lies in a window of this size: as big as it must be to fill it, its foot at the window's.
fn placed(size: Vec2) -> (Vec2, f32) {
    let k = (size.x / WIDE).max(size.y / HIGH);
    (vec2((size.x - WIDE * k) / 2.0, size.y - HIGH * k), k)
}

/// Drawn once for a window's size: what is recorded moves on this page thirty times a second.
pub fn draw(p: &mut Painter) { let r = p.rect(); p.kept(0xD0E5, r, dusk); }
fn dusk(p: &mut Painter) {
    let all = p.rect();
    let (o, k) = placed(p.size());
    let at = |x: f32, y: f32| o + vec2(x, y) * k;
    p.fill(rect(o.x, o.y, WIDE * k, HIGH * k), 0.0, Fill::Stops { from: vec2(0.0, 0.0), to: vec2(0.0, 1.0), stops: &SKY });
    let sun = at(1344.0, 528.0);
    p.circle(sun, 460.0 * k, Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: Color::rgb(0xFFD9A0).fade(0.74), b: Color(0x00FFD9A0) });
    p.circle(sun, 90.0 * k, Color::rgb(0xFFF0D2));
    for (n, (c, points)) in DUNES.iter().enumerate() {
        if let Some(g) = p.svg(&outline(points)) { p.path(&g, o, k, *c); }
        // The rider goes along the third.
        if n == 2 { rider(p, o, k); }
    }
    p.fill(all, 0.0, Fill::Stops { from: vec2(0.0, 0.0), to: vec2(0.0, 1.0), stops: &SHADE });
}
fn rider(p: &mut Painter, o: Vec2, k: f32) {
    let at = |x: f32, y: f32| o + vec2(x, y) * k;
    let c = Color::rgb(0x202433);
    p.circle(at(1702.0, 790.0), 210.0 * k, Fill::Radial { center: vec2(0.5, 0.5), radius: 0.5, a: Color::rgb(0xE8A06A).fade(0.3), b: Color(0x00E8A06A) });
    if let Some(g) = p.svg("M1697,757C1672,750 1650,756 1625,766") { p.path_stroke(&g, o, k, 4.0 * k, Color::rgb(0xE8A64E).fade(0.8)); }
    p.circle(at(1680.0, 825.0), 18.0 * k, c);
    p.circle(at(1732.0, 825.0), 18.0 * k, c);
    p.circle(at(1707.0, 744.0), 11.0 * k, c);
    if let Some(g) = p.svg("M1697,756L1712,756L1718,779L1733,790L1715,790L1722,806L1746,822L1668,826L1662,806L1686,796Z") { p.path(&g, o, k, c); }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_fills_every_window_and_the_dunes_reach_both_edges() {
        for size in [vec2(720.0, 520.0), vec2(1280.0, 800.0), vec2(2560.0, 1300.0), vec2(800.0, 1400.0)] {
            let (o, k) = placed(size);
            assert!(o.x <= 0.01 && o.y <= 0.01 && o.x + WIDE * k >= size.x - 0.01 && (o.y + HIGH * k - size.y).abs() < 0.01, "{size:?}");
        }
        for (_, d) in DUNES {
            assert!(d[0].0 <= 0.0 && d[d.len() - 1].0 >= WIDE && d.len() % 2 == 1);
            assert!(d.windows(2).all(|w| w[0].0 < w[1].0));
            assert!(d.iter().skip(1).step_by(2).zip(d.iter().step_by(2)).all(|(top, foot)| top.1 <= foot.1));
        }
    }
}
