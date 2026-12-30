//! Where the pointer was while a clip was recorded, for a zoom that follows it. Kept in the clip's own file, in a box of
//! the original Kairos's making at its end that players skip.
use super::*;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

/// Where the pointer was while the clip was recorded: source seconds and shares of the stored picture, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pointer { pub points: Vec<(f64, f32, f32)> }
impl Pointer {
    const HALF: f64 = 0.5;
    /// Smoothed over a second, so the picture glides; none while it was hidden all around the moment.
    pub fn at(&self, t: f64) -> Option<Point> {
        let (mut x, mut y, mut n) = (0., 0., 0.);
        for i in -5..=5 {
            if let Some(p) = self.raw(t + i as f64 * Self::HALF / 5.) { x += p.x; y += p.y; n += 1.; }
        }
        (n > 0.).then(|| Point { x: x / n, y: y / n })
    }
    fn raw(&self, t: f64) -> Option<Point> {
        let p = |i: usize| self.points.get(i).map(|&(t, x, y)| (t, x as f64, y as f64));
        let next = self.points.partition_point(|p| p.0 <= t);
        let Some(a) = next.checked_sub(1).and_then(p) else {
            return p(0).filter(|a| a.0 - t <= Self::HALF).map(|a| Point { x: a.1, y: a.2 });
        };
        if let Some(b) = p(next) && b.0 - a.0 <= 2. * Self::HALF {
            let k = (t - a.0) / (b.0 - a.0).max(1e-9);
            return Some(Point { x: a.1 + (b.1 - a.1) * k, y: a.2 + (b.2 - a.2) * k });
        }
        (t - a.0 <= Self::HALF).then_some(Point { x: a.1, y: a.2 })
    }
}

const BOX: &[u8; 16] = b"KairosPointer v1";
const MAGIC: u32 = 0x5243_4B31;
/// Twenty minutes, ten times a second.
const MOST: usize = 12_000;

/// The file's boxes: name, where its content starts and where it ends. None: not whole boxes to the end.
fn boxes(f: &mut File) -> io::Result<Option<Vec<([u8; 4], u64, u64)>>> {
    let len = f.seek(SeekFrom::End(0))?;
    let (mut at, mut out) = (0, vec![]);
    while at < len {
        let mut h = [0u8; 16];
        f.seek(SeekFrom::Start(at))?;
        if len - at < 8 || out.len() > 100_000 { return Ok(None); }
        f.read_exact(&mut h[..8])?;
        let name = [h[4], h[5], h[6], h[7]];
        let (body, size) = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
            0 => return Ok(None), // open to the end: nothing may come after it
            1 if len - at >= 16 => { f.read_exact(&mut h[8..])?; (16, u64::from_be_bytes([h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]])) }
            n => (8, n as u64),
        };
        if size < body || size > len - at { return Ok(None); }
        out.push((name, at + body, at + size));
        at += size;
    }
    Ok(Some(out).filter(|b| b.first().is_some_and(|b| &b.0 == b"ftyp")))
}
fn ours(f: &mut File, all: &[([u8; 4], u64, u64)]) -> io::Result<Option<(u64, u64)>> {
    for (name, body, end) in all.iter().rev().filter(|b| &b.0 == b"uuid" && b.2 - b.1 >= 24) {
        let _ = name;
        let mut id = [0u8; 16];
        f.seek(SeekFrom::Start(*body))?;
        f.read_exact(&mut id)?;
        if &id == BOX { return Ok(Some((*body, *end))); }
    }
    Ok(None)
}

impl Pointer {
    /// The clip's pointer, `seconds` being how long it lasts; none: it has none, or it cannot be read.
    pub fn read(clip: &Path, seconds: f64) -> Option<Pointer> {
        let mut f = File::open(clip).ok()?;
        let all = boxes(&mut f).ok()??;
        let (body, end) = ours(&mut f, &all).ok()??;
        let mut data = vec![0; (end - body - 16).min(8 + 8 * MOST as u64) as usize];
        f.seek(SeekFrom::Start(body + 16)).ok()?;
        f.read_exact(&mut data).ok()?;
        let (head, points) = data.split_at_checked(8)?;
        if u32::from_le_bytes(head[..4].try_into().ok()?) != MAGIC { return None; }
        let count = u32::from_le_bytes(head[4..].try_into().ok()?) as usize;
        let share = |a, b| u16::from_le_bytes([a, b]) as f32 / 65535.;
        let mut points: Vec<_> = points.chunks_exact(8).take(count.min(MOST)).map(|p| (seconds - f32::from_le_bytes([p[0], p[1], p[2], p[3]]) as f64, share(p[4], p[5]), share(p[6], p[7])))
            .filter(|p| p.0.is_finite() && p.0 >= 0.).collect();
        points.sort_by(|a, b| a.0.total_cmp(&b.0));
        (!points.is_empty()).then_some(Pointer { points })
    }
    /// Puts it at the end of a finished MP4 file, in place of one that is there: seconds before the clip's end, and shares of
    /// its picture. False: the file does not end as it should, nothing was written.
    pub fn write(clip: &Path, before_end: &[(f64, f32, f32)]) -> io::Result<bool> {
        if before_end.is_empty() { return Ok(true); }
        let mut f = File::options().read(true).write(true).open(clip)?;
        let Some(all) = boxes(&mut f)? else { return Ok(false) };
        if let Some((body, end)) = ours(&mut f, &all)? {
            if all.last().is_some_and(|b| b.2 == end) { f.set_len(body - 8)?; }
            else { f.seek(SeekFrom::Start(body - 4))?; f.write_all(b"free")?; }
        }
        let points = &before_end[before_end.len().saturating_sub(MOST)..];
        let mut out = Vec::with_capacity(32 + points.len() * 8);
        out.extend((32 + points.len() as u32 * 8).to_be_bytes());
        out.extend(b"uuid");
        out.extend(BOX);
        out.extend(MAGIC.to_le_bytes());
        out.extend((points.len() as u32).to_le_bytes());
        for (t, x, y) in points {
            out.extend((*t as f32).to_le_bytes());
            for v in [x, y] { out.extend(((v.clamp(0., 1.) * 65535.).round() as u16).to_le_bytes()); }
        }
        f.seek(SeekFrom::End(0))?;
        f.write_all(&out)?;
        Ok(true)
    }
}
