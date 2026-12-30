//! MP4 files: writing (`Muxer`), reading (`Demuxer`), cutting without encoding (`cut`), and a quick look (`probe`).
//!
//! A recording is a hybrid file: fragments while it runs, so a killed process leaves a file that plays up to its last
//! second; `finish` writes one normal index at the end and turns everything before it into plain media data.
mod demux;
mod mux;
#[cfg(test)]
mod tests;

pub use demux::{Demuxer, Probe, Sample, probe};
pub use mux::Muxer;

use crate::packet::{SECOND, Ticks};
use std::io::{self, Read, Seek, Write};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileMeta {
    pub title: String,
    pub game: String,
    /// Seconds since 1970; 0: not known.
    pub created_unix: i64,
    /// Marked moments from the file's start: chapters in players that know them.
    pub marks: Vec<Ticks>,
}

/// 1904 to 1970, MP4's own epoch.
const EPOCH: i64 = 2_082_844_800;

fn bad(what: &str) -> io::Error { io::Error::new(io::ErrorKind::InvalidData, what.to_string()) }

/// `n * to / from` rounded, for any clocks.
fn rescale(n: i64, from: u32, to: u32) -> i64 {
    let (n, from) = (n as i128 * to as i128, from.max(1) as i128);
    (n + from / 2).div_euclid(from).clamp(i64::MIN as i128, i64::MAX as i128) as i64
}
const TICKS: u32 = SECOND as u32;

/// Copies what is between `from` and `to` without encoding: from the key picture at or before `from`, which an edit list
/// hides up to `from`. Marks, names and the game's name come along.
pub fn cut<R: Read + Seek, W: Write + Seek>(input: R, output: W, from: Ticks, to: Ticks) -> io::Result<W> { cut_tracks(input, output, from, to, |_| true) }

/// `cut` with only the tracks `keep` picks (by their index in the file).
pub fn cut_tracks<R: Read + Seek, W: Write + Seek>(input: R, output: W, from: Ticks, to: Ticks, keep: impl Fn(usize) -> bool) -> io::Result<W> {
    let mut d = Demuxer::open(input)?;
    let kept: Vec<usize> = (0..d.tracks().len()).filter(|&t| keep(t)).collect();
    let to = to.min(d.duration());
    let from = from.max(0);
    if to <= from { return Err(io::Error::new(io::ErrorKind::InvalidInput, "nothing between the two ends")); }
    let mut meta = d.meta().clone();
    meta.marks = meta.marks.iter().filter(|m| (from..to).contains(m)).map(|m| m - from).collect();
    let mut m = Muxer::new_plain(output, kept.iter().map(|&t| d.tracks()[t].clone()).collect(), meta)?;
    m.show(from, to);

    let video = d.video().filter(|v| kept.contains(v));
    let start = match video {
        Some(v) => {
            let all = d.samples(v);
            // The one at or before `from`, by when it is shown; else the first there is.
            let key = |s: &&(usize, Ticks)| s.1 <= from;
            let keys: Vec<(usize, Ticks)> = (0..all.len()).filter(|&i| all[i].key).map(|i| (i, d.pts(v, i))).collect();
            *keys.iter().rev().find(key).or(keys.first()).ok_or_else(|| bad("no key picture"))?
        }
        None => (0, from),
    };
    // The next packet of each track, taken in the order they are decoded.
    let mut next: Vec<(usize, usize)> = kept.iter().map(|&t| {
        let n = d.samples(t).len();
        if Some(t) == video {
            let end = (start.0..n).rev().find(|&i| d.pts(t, i) < to).map_or(start.0, |i| i + 1);
            (start.0, end)
        } else {
            let first = (0..n).find(|&i| d.end(t, i) > start.1).unwrap_or(n);
            (first, (first..n).find(|&i| d.pts(t, i) >= to).unwrap_or(n))
        }
    }).collect();
    while let Some((t, _)) = next.iter().enumerate().filter(|(_, n)| n.0 < n.1).map(|(t, n)| (t, d.dts(kept[t], n.0))).min_by_key(|x| x.1) {
        let mut p = d.read(kept[t], next[t].0)?;
        p.track = t as u16;
        next[t].0 += 1;
        m.write(&p)?;
    }
    m.finish()
}
