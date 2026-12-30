//! An animated GIF: 256 colours a picture (median cut), a steady ordered dither, and only what changed written.
use std::io::{self, Write};

pub struct Gif<W: Write> {
    w: W,
    width: usize,
    height: usize,
    /// The picture before as it was written (BGRA), to leave out what did not change.
    last: Vec<u32>,
    /// Hundredths of a second owed by rounding.
    owed: f64,
}

/// The order pixels are pushed up or down by, 4×4.
const DITHER: [i32; 16] = [0, 8, 2, 10, 12, 4, 14, 6, 3, 11, 1, 9, 15, 7, 13, 5];
/// The palette's last place: "as before".
const CLEAR: u8 = 255;

impl<W: Write> Gif<W> {
    pub fn new(mut w: W, width: u16, height: u16) -> io::Result<Gif<W>> {
        w.write_all(b"GIF89a")?;
        w.write_all(&width.to_le_bytes())?;
        w.write_all(&height.to_le_bytes())?;
        w.write_all(&[0x70, 0, 0])?;
        w.write_all(b"\x21\xFF\x0BNETSCAPE2.0\x03\x01\0\0\0")?; // for ever
        Ok(Gif { w, width: width as usize, height: height as usize, last: vec![], owed: 0. })
    }
    /// A picture (BGRA, `width * height * 4` bytes) shown for `seconds`.
    pub fn push(&mut self, bgra: &[u8], seconds: f64) -> io::Result<()> {
        let n = self.width * self.height;
        if bgra.len() < n * 4 || n == 0 { return Err(io::ErrorKind::InvalidInput.into()); }
        self.owed += seconds * 100.;
        let delay = self.owed.round().clamp(2., 65535.); // players slow anything faster down to a tenth
        self.owed -= delay;
        let pixels: Vec<u32> = bgra[..n * 4].chunks_exact(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], 255])).collect();
        // A pixel that hardly moved is left as it was.
        let same = |a: u32, b: u32| (0..3).all(|c| ((a >> (8 * c) & 255) as i32 - (b >> (8 * c) & 255) as i32).abs() <= 3);
        let first = self.last.is_empty();
        let changed: Vec<bool> = if first { vec![true; n] } else { pixels.iter().zip(&self.last).map(|(a, b)| !same(*a, *b)).collect() };
        let rows = |y: usize| changed[y * self.width..(y + 1) * self.width].iter().any(|c| *c);
        let top = (0..self.height).find(|y| rows(*y)).unwrap_or(0);
        let bottom = (0..self.height).rfind(|y| rows(*y)).unwrap_or(0);
        let (palette, colours) = palette(pixels.iter().zip(&changed).filter(|p| *p.1).map(|p| *p.0));
        // The dither moves pixels to colours nobody counted: each 15-bit colour met gets the nearest of the palette, once.
        let mut map = vec![CLEAR; 32768];
        let mut nearest = |c: usize| {
            if map[c] == CLEAR {
                let want: [i32; 3] = std::array::from_fn(|a| (c >> (10 - 5 * a) & 31) as i32 * 255 / 31);
                let far = |o: &[u8; 3]| (0..3).map(|a| { let d = o[a] as i32 - want[a]; d * d * [3, 6, 1][a] }).sum::<i32>();
                map[c] = colours.iter().enumerate().min_by_key(|(_, o)| far(o)).map_or(0, |x| x.0 as u8);
            }
            map[c]
        };
        let mut index = Vec::with_capacity((bottom - top + 1) * self.width);
        for y in top..=bottom { for x in 0..self.width {
            let i = y * self.width + x;
            if !changed[i] { index.push(CLEAR); continue; }
            let d = (DITHER[(y & 3) * 4 + (x & 3)] * 2 - 15) / 4;
            let c = |s: u32| (((pixels[i] >> s & 255) as i32 + d).clamp(0, 255) >> 3) as usize;
            index.push(nearest(c(16) << 10 | c(8) << 5 | c(0)));
        } }
        if first { self.last = pixels; } else { for i in 0..n { if changed[i] { self.last[i] = pixels[i]; } } }

        let w = &mut self.w;
        w.write_all(&[0x21, 0xF9, 4, 0b0000_0101])?; // left in place, one colour is clear
        w.write_all(&(delay as u16).to_le_bytes())?;
        w.write_all(&[CLEAR, 0, 0x2C, 0, 0])?;
        w.write_all(&(top as u16).to_le_bytes())?;
        w.write_all(&(self.width as u16).to_le_bytes())?;
        w.write_all(&((bottom - top + 1) as u16).to_le_bytes())?;
        w.write_all(&[0x87])?;
        w.write_all(&palette)?;
        lzw(&index, w)
    }
    pub fn finish(mut self) -> io::Result<W> { self.w.write_all(b";")?; self.w.flush()?; Ok(self.w) }
}

/// At most 255 colours that stand for these pixels: as the file's 768 bytes, and one by one.
fn palette(pixels: impl Iterator<Item = u32>) -> (Vec<u8>, Vec<[u8; 3]>) {
    let mut count = vec![0u32; 32768];
    for p in pixels { count[((p >> 19 & 31) << 10 | (p >> 11 & 31) << 5 | (p >> 3 & 31)) as usize] += 1; }
    let part = |c: usize, axis: usize| c >> (10 - 5 * axis) & 31;
    let used: Vec<usize> = (0..32768).filter(|c| count[*c] > 0).collect();
    let mut out = vec![];
    // Boxes of colours, the widest-and-busiest cut in two at its middle pixel until there are enough.
    let mut boxes = vec![used];
    let spread = |b: &[usize]| (0..3).map(|a| { let v = b.iter().map(|c| part(*c, a)); (v.clone().max().unwrap_or(0) - v.min().unwrap_or(0), a) }).max().unwrap_or((0, 0));
    let mut scores: Vec<f64> = vec![f64::INFINITY];
    while boxes.len() < 255 {
        let Some((n, score)) = scores.iter().copied().enumerate().max_by(|a, b| a.1.total_cmp(&b.1)) else { break };
        if score <= 0. { break; }
        let (wide, axis) = spread(&boxes[n]);
        if wide == 0 { scores[n] = 0.; continue; }
        let mut b = std::mem::take(&mut boxes[n]);
        b.sort_by_key(|c| part(*c, axis));
        let half = b.iter().map(|c| count[*c] as u64).sum::<u64>() / 2;
        let mut seen = 0;
        let cut = b.iter().position(|c| { seen += count[*c] as u64; seen >= half }).unwrap_or(0).clamp(0, b.len() - 2) + 1;
        let second = b.split_off(cut);
        for (place, b) in [(n, b), (boxes.len(), second)] {
            let score = (spread(&b).0 as f64).powi(2) * (b.iter().map(|c| count[*c] as f64).sum::<f64>()).sqrt();
            if place == n { boxes[n] = b; scores[n] = score; } else { boxes.push(b); scores.push(score); }
        }
    }
    for b in boxes.iter().filter(|b| !b.is_empty()) {
        let all = b.iter().map(|c| count[*c] as u64).sum::<u64>().max(1);
        let mean = |a| (b.iter().map(|c| part(*c, a) as u64 * count[*c] as u64).sum::<u64>() * 255 / 31 / all) as u8;
        out.push([mean(0), mean(1), mean(2)]);
    }
    if out.is_empty() { out.push([0; 3]); }
    let mut bytes: Vec<u8> = out.iter().flatten().copied().collect();
    bytes.resize(768, 0);
    (bytes, out)
}

fn lzw(index: &[u8], w: &mut impl Write) -> io::Result<()> {
    const CLEAR_CODE: u32 = 256;
    let mut out: Vec<u8> = Vec::with_capacity(index.len() / 2);
    let (mut bits, mut n) = (0u32, 0);
    let mut put = |code: u32, size: u32, out: &mut Vec<u8>| { bits |= code << n; n += size; while n >= 8 { out.push(bits as u8); bits >>= 8; n -= 8; } };
    // (prefix, byte) → code, in a table a hash finds; 0: free.
    let mut table = vec![(0u32, 0u16); 1 << 14];
    let (mut size, mut next) = (9, 258u32);
    put(CLEAR_CODE, size, &mut out);
    let mut prefix = index[0] as u32;
    for &b in &index[1..] {
        let key = (prefix << 8 | b as u32) + 1;
        let mut h = (key.wrapping_mul(0x9E3779B1) >> 18) as usize;
        while table[h].0 != 0 && table[h].0 != key { h = (h + 1) & 0x3FFF; }
        if table[h].0 == key { prefix = table[h].1 as u32; continue; }
        put(prefix, size, &mut out);
        table[h] = (key, next as u16);
        if next == 1 << size { size += 1; }
        next += 1;
        if next == 4096 {
            put(CLEAR_CODE, size.min(12), &mut out);
            table.fill((0, 0));
            (size, next) = (9, 258);
        }
        prefix = b as u32;
    }
    put(prefix, size, &mut out);
    put(257, size, &mut out);
    put(0, 7, &mut out);
    w.write_all(&[8])?;
    for block in out.chunks(255) { w.write_all(&[block.len() as u8])?; w.write_all(block)?; }
    w.write_all(&[0])
}

/// How long each picture of a GIF shows, in seconds, read from its blocks alone (no picture is decoded).
pub fn delays(d: &[u8]) -> Vec<f64> {
    let mut out = vec![];
    let mut walk = || -> Option<()> {
        if !d.starts_with(b"GIF8") { return None; }
        let table = |flags: u8| if flags & 0x80 != 0 { 3usize << ((flags & 7) + 1) } else { 0 };
        let mut at = 13 + table(*d.get(10)?);
        let mut delay = 0.1;
        let skip = |mut at: usize| -> Option<usize> { loop { let n = *d.get(at)? as usize; at += n + 1; if n == 0 { return Some(at); } } };
        loop {
            match *d.get(at)? {
                0x21 => {
                    if *d.get(at + 1)? == 0xF9 {
                        let hundredths = u16::from_le_bytes([*d.get(at + 4)?, *d.get(at + 5)?]);
                        delay = if hundredths < 2 { 0.1 } else { hundredths as f64 / 100. }; // as every browser has it
                    }
                    at = skip(at + 2)?;
                }
                0x2C => {
                    out.push(delay);
                    at = skip(at + 11 + table(*d.get(at + 9)?))?;
                }
                _ => return Some(()),
            }
        }
    };
    let _ = walk(); // cut short: what there was
    out
}
