//! An animated GIF: one palette for the whole clip (so colours hold), steady dithering, and only what changed in each picture. The
//! pictures come twice, one at a time: `Palette::count` them all, then `Writer::add` them all.
use std::io::{self, Write};

/// Counts colours at 5 bits a channel. After the first picture only the changed pixels count: what moves deserves the colours.
pub struct Palette { counts: Vec<u32>, last: Vec<u8> }
impl Default for Palette { fn default() -> Self { Palette { counts: vec![0; 1 << 15], last: vec![] } } }
fn bin(p: &[u8]) -> usize { (p[2] as usize >> 3) << 10 | (p[1] as usize >> 3) << 5 | p[0] as usize >> 3 }

impl Palette {
    /// A picture's pixels, BGRA.
    pub fn count(&mut self, bgra: &[u8]) {
        let same = self.last.len() == bgra.len();
        for (i, p) in bgra.chunks_exact(4).enumerate() {
            if !same || self.last[i * 4..i * 4 + 3] != p[..3] { let c = &mut self.counts[bin(p)]; *c = c.saturating_add(1); }
        }
        self.last.clear();
        self.last.extend_from_slice(bgra);
    }
    /// The 255 colours (red, green, blue) that serve best: the box with the most spread, weighed by its pixels, is cut in two again and again.
    pub fn colours(self) -> Vec<[u8; 3]> {
        let all: Vec<([u8; 3], u32)> = self.counts.iter().enumerate().filter(|c| *c.1 > 0).map(|(i, &n)| ([(i >> 10) as u8, (i >> 5 & 31) as u8, (i & 31) as u8], n)).collect();
        if all.is_empty() { return vec![[0; 3]]; }
        struct Part { colours: Vec<([u8; 3], u32)>, axis: usize, worth: f64 }
        fn part(colours: Vec<([u8; 3], u32)>) -> Part {
            let n: f64 = colours.iter().map(|c| c.1 as f64).sum();
            let spread = [0, 1, 2].map(|a| {
                let mean = colours.iter().map(|c| c.0[a] as f64 * c.1 as f64).sum::<f64>() / n;
                colours.iter().map(|c| (c.0[a] as f64 - mean).powi(2) * c.1 as f64).sum::<f64>()
            });
            let axis = if spread[1] >= spread[0] && spread[1] >= spread[2] { 1 } else if spread[0] >= spread[2] { 0 } else { 2 };
            Part { worth: if colours.len() > 1 { spread[axis] } else { 0.0 }, colours, axis }
        }
        let mut parts = vec![part(all)];
        while parts.len() < 255 {
            let Some((i, _)) = parts.iter().enumerate().filter(|p| p.1.worth > 0.0).max_by(|a, b| a.1.worth.total_cmp(&b.1.worth)) else { break };
            let mut p = parts.swap_remove(i);
            let axis = p.axis;
            p.colours.sort_unstable_by_key(|c| c.0[axis]);
            // At the mean: the two halves are then each as even as they can be.
            let n: f64 = p.colours.iter().map(|c| c.1 as f64).sum();
            let mean = p.colours.iter().map(|c| c.0[axis] as f64 * c.1 as f64).sum::<f64>() / n;
            let at = p.colours.partition_point(|c| c.0[axis] as f64 <= mean).clamp(1, p.colours.len() - 1);
            let rest = p.colours.split_off(at);
            parts.push(part(p.colours));
            parts.push(part(rest));
        }
        parts.iter().map(|p| {
            let n: f64 = p.colours.iter().map(|c| c.1 as f64).sum();
            [0, 1, 2].map(|a| { let m = p.colours.iter().map(|c| c.0[a] as f64 * c.1 as f64).sum::<f64>() / n; (m * 255.0 / 31.0).round() as u8 })
        }).collect()
    }
}

/// The last index of every picture means "as before".
const SAME: u8 = 255;
const NONE: u16 = u16::MAX;

pub struct Writer<W: Write> {
    out: W,
    width: usize,
    height: usize,
    colours: Vec<[u8; 3]>,
    /// The nearest colour at 6 bits a channel, found when first needed.
    near: Vec<u16>,
    shown: Vec<u8>,
    waiting: Option<Shot>,
    /// Hundredths of a second written so far.
    clock: u64,
    lzw: Lzw,
}
struct Shot { x: usize, y: usize, w: usize, h: usize, pixels: Vec<u8>, at: f64 }

impl<W: Write> Writer<W> {
    pub fn new(mut out: W, width: u16, height: u16, colours: Vec<[u8; 3]>) -> io::Result<Writer<W>> {
        out.write_all(b"GIF89a")?;
        out.write_all(&width.to_le_bytes())?;
        out.write_all(&height.to_le_bytes())?;
        out.write_all(&[0xF7, 0, 0])?; // one table of 256 colours for all
        for i in 0..256 { out.write_all(colours.get(i).unwrap_or(&[0; 3]))?; }
        out.write_all(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\x00\x00\x00")?; // again and again
        let (width, height) = (width as usize, height as usize);
        Ok(Writer { out, width, height, colours, near: vec![NONE; 1 << 18], shown: vec![], waiting: None, clock: 0, lzw: Lzw::default() })
    }

    fn nearest(&mut self, r: i32, g: i32, b: i32) -> u8 {
        let (r, g, b) = (r.clamp(0, 255) as usize >> 2, g.clamp(0, 255) as usize >> 2, b.clamp(0, 255) as usize >> 2);
        let at = r << 12 | g << 6 | b;
        if self.near[at] == NONE {
            let (r, g, b) = ((r * 255 / 63) as i32, (g * 255 / 63) as i32, (b * 255 / 63) as i32);
            // The eye sees green best and blue least.
            let far = |c: &[u8; 3]| 3 * (c[0] as i32 - r).pow(2) + 6 * (c[1] as i32 - g).pow(2) + (c[2] as i32 - b).pow(2);
            self.near[at] = self.colours.iter().take(SAME as usize).enumerate().min_by_key(|c| far(c.1)).map_or(0, |c| c.0) as u16;
        }
        self.near[at] as u8
    }
    /// A picture (BGRA, the GIF's size), shown from `at` seconds until the next.
    pub fn add(&mut self, bgra: &[u8], at: f64) -> io::Result<()> {
        if bgra.len() < self.width * self.height * 4 { return Err(io::ErrorKind::InvalidInput.into()); }
        // A fixed 8x8 pattern: what does not move gets the same dots in every picture, so it costs nothing.
        const DOTS: [[i32; 8]; 8] = [[0, 32, 8, 40, 2, 34, 10, 42], [48, 16, 56, 24, 50, 18, 58, 26], [12, 44, 4, 36, 14, 46, 6, 38], [60, 28, 52, 20, 62, 30, 54, 22],
            [3, 35, 11, 43, 1, 33, 9, 41], [51, 19, 59, 27, 49, 17, 57, 25], [15, 47, 7, 39, 13, 45, 5, 37], [63, 31, 55, 23, 61, 29, 53, 21]];
        let (w, h) = (self.width, self.height);
        let first = self.shown.is_empty();
        let mut now = vec![0u8; w * h];
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
        for y in 0..h {
            for x in 0..w {
                let p = &bgra[(y * w + x) * 4..];
                let d = (DOTS[y & 7][x & 7] - 32) / 5;
                let i = self.nearest(p[2] as i32 + d, p[1] as i32 + d, p[0] as i32 + d);
                now[y * w + x] = i;
                if first || self.shown[y * w + x] != i { (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1)); }
            }
        }
        if x1 == 0 { return Ok(()); } // nothing moved: the last one stays longer
        let (bw, bh) = (x1 - x0, y1 - y0);
        let mut pixels = Vec::with_capacity(bw * bh);
        for y in y0..y1 {
            for x in x0..x1 { let i = y * w + x; pixels.push(if !first && self.shown[i] == now[i] { SAME } else { now[i] }); }
        }
        self.shown = now;
        self.flush(at)?;
        self.waiting = Some(Shot { x: x0, y: y0, w: bw, h: bh, pixels, at });
        Ok(())
    }
    /// Writes the waiting picture: its time is known now that the next one starts.
    fn flush(&mut self, until: f64) -> io::Result<()> {
        let Some(s) = self.waiting.take() else { return Ok(()) };
        if s.at <= 0.0 { self.clock = 0; }
        // Against the clock written so far, so rounding never adds up; under 2 players slow down.
        let delay = ((until * 100.0).round() as u64).saturating_sub(self.clock).clamp(2, 65_535);
        self.clock += delay;
        let d = (delay as u16).to_le_bytes();
        self.out.write_all(&[0x21, 0xF9, 4, 0b0000_0101, d[0], d[1], SAME, 0, 0x2C])?;
        for v in [s.x, s.y, s.w, s.h] { self.out.write_all(&(v as u16).to_le_bytes())?; }
        self.out.write_all(&[0, 8])?;
        self.lzw.write(&s.pixels, &mut self.out)
    }
    /// Ends the file, the last picture shown until `end` seconds.
    pub fn finish(mut self, end: f64) -> io::Result<W> {
        self.flush(end)?;
        self.out.write_all(&[0x3B])?;
        self.out.flush()?;
        Ok(self.out)
    }
}

/// GIF's own LZW for 8 bit pixels.
struct Lzw { keys: Vec<u32>, codes: Vec<u16>, block: Vec<u8>, bits: u32, count: u32 }
impl Default for Lzw { fn default() -> Self { Lzw { keys: vec![u32::MAX; 1 << 13], codes: vec![0; 1 << 13], block: Vec::with_capacity(256), bits: 0, count: 0 } } }
impl Lzw {
    const CLEAR: u16 = 256;
    fn put(&mut self, code: u16, size: u32, out: &mut impl Write) -> io::Result<()> {
        self.bits |= (code as u32) << self.count;
        self.count += size;
        while self.count >= 8 { self.byte(self.bits as u8, out)?; self.bits >>= 8; self.count -= 8; }
        Ok(())
    }
    fn byte(&mut self, b: u8, out: &mut impl Write) -> io::Result<()> {
        self.block.push(b);
        if self.block.len() == 255 { self.end(out)?; }
        Ok(())
    }
    fn end(&mut self, out: &mut impl Write) -> io::Result<()> {
        if self.block.is_empty() { return Ok(()); }
        out.write_all(&[self.block.len() as u8])?;
        out.write_all(&self.block)?;
        self.block.clear();
        Ok(())
    }
    fn write(&mut self, pixels: &[u8], out: &mut impl Write) -> io::Result<()> {
        self.keys.fill(u32::MAX);
        let (mut size, mut next) = (9, 258u16);
        self.put(Self::CLEAR, size, out)?;
        let mut all = pixels.iter();
        let mut code = *all.next().ok_or(io::ErrorKind::InvalidInput)? as u16;
        for &p in all {
            let key = (code as u32) << 8 | p as u32;
            let mut at = (key.wrapping_mul(0x9E37_79B1) >> 19) as usize;
            while self.keys[at] != key && self.keys[at] != u32::MAX { at = (at + 1) & 0x1FFF; }
            if self.keys[at] == key { code = self.codes[at]; continue; }
            self.put(code, size, out)?;
            if next < 4096 {
                if next == 1 << size { size += 1; }
                (self.keys[at], self.codes[at]) = (key, next);
                next += 1;
            } else {
                self.put(Self::CLEAR, size, out)?;
                self.keys.fill(u32::MAX);
                (size, next) = (9, 258);
            }
            code = p as u16;
        }
        self.put(code, size, out)?;
        // The reader adds a code for this one too, which may widen the end mark.
        if next == 1 << size && size < 12 { size += 1; }
        self.put(257, size, out)?;
        if self.count > 0 { self.byte(self.bits as u8, out)?; }
        (self.bits, self.count) = (0, 0);
        self.end(out)?;
        out.write_all(&[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A plain reader: each picture as RGB after it is drawn, and its delay.
    fn read(gif: &[u8]) -> (usize, usize, Vec<(Vec<[u8; 3]>, u16)>) {
        assert_eq!(&gif[..6], b"GIF89a");
        let n = |i: usize| u16::from_le_bytes([gif[i], gif[i + 1]]) as usize;
        let (w, h) = (n(6), n(8));
        let table: Vec<[u8; 3]> = gif[13..13 + 768].chunks(3).map(|c| [c[0], c[1], c[2]]).collect();
        let (mut at, mut screen, mut all, mut delay) = (13 + 768 + 19, vec![[0; 3]; w * h], vec![], 0);
        while gif[at] != 0x3B {
            if gif[at] == 0x21 { delay = n(at + 4) as u16; assert_eq!(gif[at + 6], SAME); at += 8; continue; }
            assert_eq!(gif[at], 0x2C);
            let (x, y, bw, bh) = (n(at + 1), n(at + 3), n(at + 5), n(at + 7));
            assert_eq!(gif[at + 10], 8);
            at += 11;
            let mut data = vec![];
            while gif[at] != 0 { data.extend(&gif[at + 1..at + 1 + gif[at] as usize]); at += 1 + gif[at] as usize; }
            at += 1;
            let pixels = unpack(&data);
            assert_eq!(pixels.len(), bw * bh);
            for (i, &p) in pixels.iter().enumerate() { if p != SAME { screen[(y + i / bw) * w + x + i % bw] = table[p as usize]; } }
            all.push((screen.clone(), delay));
        }
        (w, h, all)
    }
    fn unpack(data: &[u8]) -> Vec<u8> {
        let (mut out, mut table, mut size, mut last, mut bit) = (vec![], vec![], 9, None::<usize>, 0usize);
        loop {
            let mut code = 0;
            for i in 0..size { code |= (data[(bit + i) / 8] as usize >> ((bit + i) % 8) & 1) << i; }
            bit += size;
            match code {
                256 => { table = (0..258).map(|i| vec![i as u8]).collect::<Vec<_>>(); size = 9; last = None; }
                257 => return out,
                _ => {
                    let word = if code < table.len() { table[code].clone() } else { let mut w = table[last.unwrap()].clone(); w.push(w[0]); w };
                    if let Some(l) = last && table.len() < 4096 { let mut w = table[l].clone(); w.push(word[0]); table.push(w); }
                    if table.len() == 1 << size && size < 12 { size += 1; }
                    out.extend(&word);
                    last = Some(code);
                }
            }
        }
    }
    fn make(pictures: &[Vec<u8>], w: u16, h: u16) -> Vec<u8> {
        let mut p = Palette::default();
        for f in pictures { p.count(f); }
        let mut g = Writer::new(vec![], w, h, p.colours()).unwrap();
        for (i, f) in pictures.iter().enumerate() { g.add(f, i as f64 / 30.0).unwrap(); }
        g.finish(pictures.len() as f64 / 30.0).unwrap()
    }

    #[test]
    fn what_is_written_is_read_back() {
        // Noise over slopes: the dictionary fills and starts again many times.
        let (w, h) = (200usize, 120usize);
        let mut seed = 7u32;
        let pictures: Vec<Vec<u8>> = (0..6).map(|f| (0..w * h).flat_map(|i| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = if i % w > 100 { (seed >> 28) as u8 } else { 0 };
            [(i % w) as u8, (i / w * 2) as u8 ^ noise, if i / w < 10 { f * 30 } else { 90 }, 255]
        }).collect()).collect();
        let gif = make(&pictures, w as u16, h as u16);
        let (rw, rh, shots) = read(&gif);
        assert_eq!((rw, rh, shots.len()), (w, h, 6));
        assert_eq!(shots.iter().map(|s| s.1 as u32).sum::<u32>(), 20, "six thirtieths of a second");
        for (shot, from) in shots.iter().zip(&pictures) {
            let off: f64 = shot.0.iter().zip(from.chunks(4)).map(|(a, b)| (a[0] as f64 - b[2] as f64).abs() + (a[1] as f64 - b[1] as f64).abs() + (a[2] as f64 - b[0] as f64).abs()).sum::<f64>() / (w * h * 3) as f64;
            assert!(off < 9.0, "colours hold: {off}");
        }
    }
    #[test]
    fn stillness_costs_nothing() {
        let still = vec![vec![200u8; 64 * 64 * 4]; 30];
        let (_, _, shots) = read(&make(&still, 64, 64));
        assert_eq!((shots.len(), shots[0].1), (1, 100));
        assert_eq!(make(&[vec![0; 4]], 1, 1).last(), Some(&0x3B));
    }
    #[test]
    fn few_colours_stay_exact_enough() {
        let mut p = Palette::default();
        p.count(&[0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 255, 255]);
        let mut c = p.colours();
        c.sort();
        assert_eq!(c, [[0, 0, 0], [255, 0, 0], [255, 255, 255]]);
    }
}
