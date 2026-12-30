use super::{EPOCH, FileMeta, TICKS, bad, rescale};
use crate::bits;
use crate::packet::{Codec, Packet, SECOND, Ticks, TrackInfo, TrackKind};
use std::io::{self, Seek, SeekFrom, Write};
use std::sync::Arc;

/// The whole file's clock (each track has its own).
const MOVIE: u32 = 90_000;
/// Sound that comes before the first picture is kept this long at most.
const EARLY: Ticks = 10 * SECOND;

trait Put {
    fn u8(&mut self, v: u8);
    fn bytes(&mut self, v: &[u8]);
    fn u16(&mut self, v: u16) { self.bytes(&v.to_be_bytes()) }
    fn u32(&mut self, v: u32) { self.bytes(&v.to_be_bytes()) }
    fn u64(&mut self, v: u64) { self.bytes(&v.to_be_bytes()) }
}
impl Put for Vec<u8> {
    fn u8(&mut self, v: u8) { self.push(v) }
    fn bytes(&mut self, v: &[u8]) { self.extend_from_slice(v) }
}
/// A box: its size is filled in once its content is there.
fn put(v: &mut Vec<u8>, kind: &[u8; 4], content: impl FnOnce(&mut Vec<u8>)) {
    let at = v.len();
    v.u32(0);
    v.bytes(kind);
    content(v);
    let size = (v.len() - at) as u32;
    v[at..at + 4].copy_from_slice(&size.to_be_bytes());
}
fn full(v: &mut Vec<u8>, kind: &[u8; 4], version: u8, flags: u32, content: impl FnOnce(&mut Vec<u8>)) {
    put(v, kind, |v| { v.u32((version as u32) << 24 | flags); content(v) })
}
/// Numbers in 7-bit steps: the sample tables of hours stay a few megabytes.
fn varint(v: &mut Vec<u8>, mut n: u32) {
    while n > 127 { v.push(n as u8 | 128); n >>= 7; }
    v.push(n as u8);
}
fn varints(v: &[u8]) -> impl Iterator<Item = u32> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let (mut n, mut shift) = (0u32, 0);
        loop {
            let b = *v.get(at)?;
            at += 1;
            n |= (b as u32 & 127) << shift;
            if b < 128 { return Some(n); }
            shift += 7;
        }
    })
}

/// The file behind a small buffer; big packets go straight to it.
struct Out<W> { w: W, buf: Vec<u8>, pos: u64 }
impl<W: Write + Seek> Out<W> {
    const ROOM: usize = 128 << 10;
    fn put(&mut self, d: &[u8]) -> io::Result<()> {
        let big = d.len() >= Self::ROOM / 2;
        if big || self.buf.len() + d.len() > Self::ROOM { self.flush()?; }
        if big { self.w.write_all(d)?; } else { self.buf.extend_from_slice(d); }
        self.pos += d.len() as u64;
        Ok(())
    }
    fn flush(&mut self) -> io::Result<()> {
        let r = self.w.write_all(&self.buf);
        self.buf.clear();
        r
    }
    fn go(&mut self, pos: u64) -> io::Result<()> {
        self.flush()?;
        self.w.seek(SeekFrom::Start(pos))?;
        self.pos = pos;
        Ok(())
    }
}

struct Queued { dts: i64, offset: i32, length: u32, key: bool, data: Arc<[u8]> }

struct Track {
    info: TrackInfo,
    scale: u32,
    /// The clock's time of the track's own zero, once it has a packet.
    origin: Option<Ticks>,
    /// Taken off every dts (an encoder whose first dts is after its pts).
    early: Ticks,
    /// The index at the front was written before this track's first packet: its fragments count from the picture's start.
    late: bool,
    last_dts: i64,
    /// Where the next sound packet belongs when nothing is missing.
    expected: i64,
    end: Ticks,
    queue: Vec<Queued>,
    // What is in the file.
    count: u32,
    first_dts: i64,
    tail: Option<(i64, u32)>,
    sizes: Vec<u8>,
    lengths: Vec<(u32, u32)>,
    offsets: Vec<u8>,
    run: (u32, i32),
    reordered: bool,
    negative: bool,
    keys: Vec<u32>,
    chunks: Vec<(u64, u32)>,
}
impl Track {
    fn is_video(&self) -> bool { matches!(self.info.kind, TrackKind::Video { .. }) }
    fn commit(&mut self, at: u64) {
        let first = self.count;
        let mut queue = std::mem::take(&mut self.queue);
        for q in queue.drain(..) {
            match self.tail {
                Some((dts, _)) => self.length((q.dts - dts) as u32),
                None => self.first_dts = q.dts,
            }
            self.tail = Some((q.dts, q.length));
            varint(&mut self.sizes, q.data.len() as u32);
            if self.run.1 != q.offset && self.run.0 > 0 { Self::close_run(&mut self.offsets, self.run); self.run.0 = 0; }
            self.run = (self.run.0 + 1, q.offset);
            self.reordered |= q.offset != 0;
            self.negative |= q.offset < 0;
            self.count += 1;
            if q.key { self.keys.push(self.count); }
        }
        self.chunks.push((at, self.count - first));
        self.queue = queue;
    }
    fn length(&mut self, n: u32) {
        match self.lengths.last_mut() { Some(l) if l.1 == n => l.0 += 1, _ => self.lengths.push((1, n)) }
    }
    fn close_run(v: &mut Vec<u8>, run: (u32, i32)) {
        varint(v, run.0);
        varint(v, ((run.1 << 1) ^ (run.1 >> 31)) as u32);
    }
    /// How long its samples are, on its own clock.
    fn media(&self) -> i64 { self.tail.map_or(0, |(dts, n)| dts + n as i64 - self.first_dts) }
}

/// Writes one file. Packets of any track in any order; each track's own in decoding order.
pub struct Muxer<W: Write + Seek> {
    out: Out<W>,
    tracks: Vec<Track>,
    meta: FileMeta,
    fragments: bool,
    sequence: u32,
    /// Where the media data's header goes, and where the last whole piece of the file ends.
    media_at: u64,
    good: u64,
    begun: bool,
    broken: bool,
    video: Option<usize>,
    /// The first picture's time; the time shown first; the time shown last.
    first: Option<Ticks>,
    from: Option<Ticks>,
    until: Option<Ticks>,
    waiting: Vec<Packet>,
    group: Option<Ticks>,
    queued: usize,
}

impl<W: Write + Seek> Muxer<W> {
    /// A recording: whole up to its last second whatever happens to this process.
    pub fn new(w: W, tracks: Vec<TrackInfo>, meta: FileMeta) -> io::Result<Self> { Self::start(w, tracks, meta, true) }
    /// One pass and an index at the end: a saved replay, an export.
    pub fn new_plain(w: W, tracks: Vec<TrackInfo>, meta: FileMeta) -> io::Result<Self> { Self::start(w, tracks, meta, false) }

    fn start(w: W, tracks: Vec<TrackInfo>, meta: FileMeta, fragments: bool) -> io::Result<Self> {
        if tracks.is_empty() || tracks.len() > 64 { return Err(io::Error::new(io::ErrorKind::InvalidInput, "a file has 1 to 64 tracks")); }
        let av1 = tracks.iter().any(|t| t.codec == Codec::Av1);
        let video = tracks.iter().position(|t| matches!(t.kind, TrackKind::Video { .. }));
        let tracks = tracks.into_iter().map(|info| Track {
            scale: match info.kind {
                TrackKind::Audio { rate, .. } => rate.max(1),
                // 90 kHz holds every whole frame rate's pictures exactly; 59.94 and its like bring their own clock.
                TrackKind::Video { fps: (n, d), .. } if d > 1 && n > 0 => n.saturating_mul(10_000u32.div_ceil(n)).clamp(1, TICKS),
                TrackKind::Video { .. } => 90_000,
            },
            info, origin: None, early: 0, late: false, last_dts: -1, expected: 0, end: 0, queue: vec![], count: 0, first_dts: 0, tail: None, sizes: vec![],
            lengths: vec![], offsets: vec![], run: (0, 0), reordered: false, negative: false, keys: vec![], chunks: vec![],
        }).collect();
        let mut m = Muxer {
            out: Out { w, buf: Vec::with_capacity(Out::<W>::ROOM), pos: 0 }, tracks, meta, fragments, sequence: 0, media_at: 0, good: 0, begun: false, broken: false,
            video, first: None, from: None, until: None, waiting: vec![], group: None, queued: 0,
        };
        let mut head = vec![];
        put(&mut head, b"ftyp", |v| {
            v.bytes(b"isom");
            v.u32(512);
            v.bytes(b"isomiso6iso2avc1mp41");
            if av1 { v.bytes(b"av01"); }
        });
        m.media_at = head.len() as u64;
        // Room for the media data's 64-bit header; until the end it is an empty box.
        head.u32(16);
        head.bytes(if fragments { b"free" } else { b"mdat" });
        head.u64(0);
        m.out.put(&head)?;
        if fragments { m.out.flush()?; }
        m.good = m.out.pos;
        Ok(m)
    }

    /// Only this part of the packets' time is shown (an edit list hides the rest). Call before the first packet.
    pub fn show(&mut self, from: Ticks, until: Ticks) { (self.from, self.until) = (Some(from), Some(until)); }
    /// Known at the end only: when the user marked a moment, from the file's start.
    pub fn set_marks(&mut self, marks: Vec<Ticks>) { self.meta.marks = marks; }
    pub fn set_title(&mut self, title: String, game: String) { (self.meta.title, self.meta.game) = (title, game); }

    /// Bytes of the file so far, with what waits in memory.
    pub fn bytes(&self) -> u64 { self.out.pos + self.queued as u64 }
    /// How long the file plays so far.
    pub fn seconds(&self) -> f64 {
        let Some(zero) = self.from.or(self.first) else { return 0.0 };
        let end = match self.video { Some(v) => self.tracks[v].end, None => self.tracks.iter().map(|t| t.end).max().unwrap_or(0) };
        (end.min(self.until.unwrap_or(Ticks::MAX)) - zero).max(0) as f64 / SECOND as f64
    }

    pub fn write(&mut self, p: &Packet) -> io::Result<()> {
        if self.broken { return Err(io::Error::other("the file could not be written before")); }
        let t = p.track as usize;
        if t >= self.tracks.len() { return Err(io::Error::new(io::ErrorKind::InvalidInput, "no such track")); }
        if p.data.is_empty() { return Ok(()); }
        if self.first.is_none() {
            if self.video.is_some_and(|v| v != t || !p.key) {
                if !self.tracks[t].is_video() {
                    let old = self.waiting.iter().position(|w| p.pts - w.pts < EARLY).unwrap_or(self.waiting.len());
                    self.waiting.drain(..old);
                    self.waiting.push(p.clone());
                }
                return Ok(());
            }
            self.first = Some(p.pts);
            self.add(p)?;
            for w in std::mem::take(&mut self.waiting) { self.add(&w)?; }
            return Ok(());
        }
        self.add(p)
    }

    fn add(&mut self, p: &Packet) -> io::Result<()> {
        let first = self.first.unwrap_or(p.pts);
        let i = p.track as usize;
        let (is_main, begun, fragments) = (self.video == Some(i), self.begun, self.fragments);
        let t = &mut self.tracks[i];
        let video = t.is_video();
        let origin = match t.origin {
            Some(o) => o,
            None => {
                if video && !p.key || !video && p.pts + p.duration.max(1) <= first { return Ok(()); }
                Self::complete(&mut t.info, &p.data)?;
                let mut o = p.dts;
                if video { t.early = (p.dts - p.pts).max(0); o -= t.early; } else { o = p.pts; }
                if begun && fragments {
                    // The index at the front says nothing of this track: it counts from the time shown first.
                    let zero = self.from.unwrap_or(first);
                    if o < zero { return Ok(()); }
                    t.late = true;
                    o = zero;
                }
                *t.origin.insert(o)
            }
        };
        let scale = t.scale;
        let at = |time: Ticks| rescale(time.saturating_sub(origin), TICKS, scale);
        let (dts, pts, length);
        if video {
            dts = at(p.dts - t.early).max(t.last_dts + 1);
            pts = at(p.pts);
            length = rescale(p.duration, TICKS, scale).clamp(1, u32::MAX as i64);
        } else {
            length = match rescale(p.duration, TICKS, scale) { n if n > 0 => n.min(u32::MAX as i64), _ => 1024 };
            // Clock noise stays out of the sound; a real gap or a drift of 5 ms is followed.
            let time = at(p.pts);
            dts = if t.last_dts >= 0 && (time - t.expected).abs() <= scale as i64 / 200 { t.expected } else { time }.max(t.last_dts + 1);
            pts = dts;
            t.expected = dts + length;
        }
        if dts - t.last_dts > u32::MAX as i64 && t.last_dts >= 0 { return Err(bad("a gap no file can hold")); }
        t.last_dts = dts;
        t.end = t.end.max(p.pts + p.duration);
        if let Some(q) = t.queue.last_mut() { q.length = (dts - q.dts) as u32; }

        let begin = *self.group.get_or_insert(p.dts);
        let span = p.dts - begin;
        let full = if fragments {
            is_main && p.key && span >= SECOND / 2 || span >= 4 * SECOND || self.queued >= 16 << 20
        } else { span >= SECOND / 2 || self.queued >= 8 << 20 };
        if full {
            self.pour()?;
            self.group = Some(p.dts);
        }
        self.queued += p.data.len();
        self.tracks[i].queue.push(Queued {
            dts, offset: (pts - dts).clamp(i32::MIN as i64, i32::MAX as i64) as i32, length: length as u32, key: p.key || !video, data: p.data.clone(),
        });
        Ok(())
    }

    /// The decoder's record, and the size, from the first key picture when the encoder did not give them.
    fn complete(info: &mut TrackInfo, data: &[u8]) -> io::Result<()> {
        if info.config.is_empty() {
            info.config = match info.kind {
                TrackKind::Audio { rate, channels } => bits::aac_config(rate, channels),
                _ => bits::config(info.codec, data).ok_or_else(|| bad("the first picture has no headers"))?,
            };
        }
        if let TrackKind::Video { width, height, .. } = &mut info.kind && (*width == 0 || *height == 0)
            && let Some(s) = bits::sequence(info.codec, &info.config) { (*width, *height) = (s.width, s.height); }
        Ok(())
    }

    /// Writes what waits: a fragment, or a run of each track's packets.
    fn pour(&mut self) -> io::Result<()> {
        if self.queued == 0 { return Ok(()); }
        let r = self.pour_all();
        self.queued = 0;
        self.group = None;
        if r.is_err() {
            self.broken = true;
            self.tracks.iter_mut().for_each(|t| t.queue.clear());
        }
        r
    }
    fn pour_all(&mut self) -> io::Result<()> {
        if self.fragments {
            let mut head = vec![];
            if !self.begun {
                put(&mut head, b"moov", |v| {
                    self.movie_head(v, true);
                    for i in 0..self.tracks.len() { self.trak(v, i, true); }
                    self.udta(v);
                });
                self.begun = true;
            }
            self.moof(&mut head);
            self.out.put(&head)?;
        }
        let mut at = self.out.pos;
        for t in &self.tracks { for q in &t.queue { self.out.put(&q.data)?; } }
        self.out.flush()?;
        self.good = self.out.pos;
        for t in self.tracks.iter_mut().filter(|t| !t.queue.is_empty()) {
            let size: u64 = t.queue.iter().map(|q| q.data.len() as u64).sum();
            t.commit(at);
            at += size;
        }
        Ok(())
    }
    /// A fragment's index and its data's header; its samples follow, track by track.
    fn moof(&mut self, v: &mut Vec<u8>) {
        self.sequence += 1;
        let start = v.len();
        let mut offsets = vec![];
        put(v, b"moof", |v| {
            full(v, b"mfhd", 0, 0, |v| v.u32(self.sequence));
            for (i, t) in self.tracks.iter().enumerate().filter(|t| !t.1.queue.is_empty()) {
                let video = t.is_video();
                let usual = t.queue[0].length;
                let own_length = t.queue.iter().any(|q| q.length != usual);
                let moved = t.queue.iter().any(|q| q.offset != 0);
                put(v, b"traf", |v| {
                    full(v, b"tfhd", 0, 0x02_0028, |v| { v.u32(i as u32 + 1); v.u32(usual); v.u32(if video { 0x0101_0000 } else { 0x0200_0000 }); });
                    full(v, b"tfdt", 1, 0, |v| v.u64(t.queue[0].dts as u64));
                    let flags = 0x201 | if own_length { 0x100 } else { 0 } | if video { 0x400 } else { 0 } | if moved { 0x800 } else { 0 };
                    full(v, b"trun", 1, flags, |v| {
                        v.u32(t.queue.len() as u32);
                        offsets.push(v.len());
                        v.u32(0);
                        for q in &t.queue {
                            if own_length { v.u32(q.length); }
                            v.u32(q.data.len() as u32);
                            if video { v.u32(if q.key { 0x0200_0000 } else { 0x0101_0000 }); }
                            if moved { v.u32(q.offset as u32); }
                        }
                    });
                });
            }
        });
        let mut at = (v.len() - start + 8) as u32;
        for (place, t) in offsets.into_iter().zip(self.tracks.iter().filter(|t| !t.queue.is_empty())) {
            v[place..place + 4].copy_from_slice(&at.to_be_bytes());
            at += t.queue.iter().map(|q| q.data.len() as u32).sum::<u32>();
        }
        v.u32(self.queued as u32 + 8);
        v.bytes(b"mdat");
    }

    /// Writes the index. After an error the file is as good as it was: a recording still plays from its fragments.
    pub fn finish(mut self) -> io::Result<W> {
        let poured = if self.broken { Ok(()) } else { self.pour() };
        if self.tracks.iter().all(|t| t.count == 0) { return Err(poured.err().unwrap_or_else(|| bad("nothing was recorded"))); }
        for t in &mut self.tracks {
            if let Some((_, n)) = t.tail { t.length(n); }
            if t.run.0 > 0 { Track::close_run(&mut t.offsets, t.run); }
        }
        let end = self.good;
        if self.broken { self.out.buf.clear(); self.out.go(end)?; }
        // An empty box until it is whole: a crash here leaves the fragments' own index in charge.
        self.out.put(&[0, 0, 0, 8, b'f', b'r', b'e', b'e'])?;
        let mut part = vec![];
        self.movie_head(&mut part, false);
        self.out.put(&part)?;
        for i in 0..self.tracks.len() {
            part.clear();
            if self.tracks[i].count > 0 { self.trak(&mut part, i, false); }
            self.out.put(&part)?;
        }
        part.clear();
        self.udta(&mut part);
        self.out.put(&part)?;
        self.out.flush()?;
        let done = self.out.pos;
        let size = u32::try_from(done - end).map_err(|_| bad("the index is too large"))?;
        if self.broken {
            // What a failed write left after the index is no box: covered by an empty one.
            let left = self.out.w.seek(SeekFrom::End(0))?.saturating_sub(done);
            if left >= 16 {
                self.out.go(done)?;
                self.out.put(&[0, 0, 0, 1, b'f', b'r', b'e', b'e'])?;
                self.out.put(&left.to_be_bytes())?;
            } else if left >= 8 {
                self.out.go(done)?;
                self.out.put(&[0, 0, 0, left as u8, b'f', b'r', b'e', b'e'])?;
            }
        }
        self.out.go(end)?;
        self.out.put(&size.to_be_bytes())?;
        self.out.put(b"moov")?;
        self.out.go(self.media_at)?;
        self.out.put(&[0, 0, 0, 1, b'm', b'd', b'a', b't'])?;
        self.out.put(&(end - self.media_at).to_be_bytes())?;
        self.out.go(done)?;
        self.out.w.flush()?;
        Ok(self.out.w)
    }

    // The index.

    /// What a track shows: nothing for a while, then its media from here on, for so long (the file's clock).
    fn edit(&self, t: &Track) -> (i64, i64, i64) {
        let zero = self.from.or(self.first).unwrap_or(0);
        let origin = t.origin.unwrap_or(zero);
        let lead = rescale(origin - zero, TICKS, MOVIE) + if t.late { rescale(t.first_dts, t.scale, MOVIE) } else { 0 };
        let skip = if origin < zero { rescale(zero - origin, TICKS, t.scale) } else { 0 };
        let lead = lead.max(0);
        let mut length = rescale(t.end - zero, TICKS, MOVIE) - lead;
        if !t.is_video() { length = length.min(rescale(t.media() - skip, t.scale, MOVIE)); }
        if let Some(u) = self.until { length = length.min(rescale(u - zero, TICKS, MOVIE) - lead); }
        (lead, skip, length.max(0))
    }
    fn movie_head(&self, v: &mut Vec<u8>, init: bool) {
        let length = if init { 0 } else { self.tracks.iter().filter(|t| t.count > 0).map(|t| { let e = self.edit(t); e.0 + e.2 }).max().unwrap_or(0) };
        self.times(v, b"mvhd", 0, |v| v.u32(MOVIE), length, |v| {
            v.u32(0x1_0000);
            v.u16(0x100);
            v.bytes(&[0; 10]);
            matrix(v);
            v.bytes(&[0; 24]);
            v.u32(self.tracks.len() as u32 + 1);
        });
        if init {
            put(v, b"mvex", |v| for i in 0..self.tracks.len() {
                full(v, b"trex", 0, 0, |v| { v.u32(i as u32 + 1); v.u32(1); v.bytes(&[0; 12]); });
            });
        }
    }
    /// A header with the file's date, a number and a length, in 32 bits when they fit.
    fn times(&self, v: &mut Vec<u8>, kind: &[u8; 4], flags: u32, middle: impl FnOnce(&mut Vec<u8>), length: i64, rest: impl FnOnce(&mut Vec<u8>)) {
        let date = if self.meta.created_unix > 0 { self.meta.created_unix.saturating_add(EPOCH) as u64 } else { 0 };
        let wide = length > u32::MAX as i64 || date > u32::MAX as u64;
        full(v, kind, wide as u8, flags, |v| {
            let time = |v: &mut Vec<u8>, n: u64| if wide { v.u64(n) } else { v.u32(n as u32) };
            time(v, date);
            time(v, date);
            middle(v);
            time(v, length as u64);
            rest(v);
        });
    }
    fn trak(&self, v: &mut Vec<u8>, i: usize, init: bool) {
        let t = &self.tracks[i];
        let (lead, skip, length) = self.edit(t);
        let first_sound = self.tracks.iter().position(|t| !t.is_video() && (init || t.count > 0));
        put(v, b"trak", |v| {
            // Every track is part of the film; one of the sounds plays unless another is chosen.
            let on = t.is_video() || first_sound == Some(i);
            self.times(v, b"tkhd", if on { 3 } else { 2 }, |v| { v.u32(i as u32 + 1); v.u32(0); }, if init { 0 } else { lead + length }, |v| {
                v.bytes(&[0; 10]);
                v.u16(!t.is_video() as u16);
                v.u16(if t.is_video() { 0 } else { 0x100 });
                v.u16(0);
                matrix(v);
                let (w, h) = match t.info.kind { TrackKind::Video { width, height, .. } => (width, height), _ => (0, 0) };
                v.u32(w.min(65535) << 16);
                v.u32(h.min(65535) << 16);
            });
            if t.origin.is_some() && !(init && t.late) && (lead > 0 || skip > 0 || !init) {
                let wide = lead + length > u32::MAX as i64 || skip > i32::MAX as i64;
                put(v, b"edts", |v| full(v, b"elst", wide as u8, 0, |v| {
                    v.u32(1 + (lead > 0) as u32);
                    let mut entry = |length: i64, media: i64| {
                        if wide { v.u64(length as u64); v.u64(media as u64); } else { v.u32(length as u32); v.u32(media as u32); }
                        v.u32(0x1_0000);
                    };
                    if lead > 0 { entry(lead, -1); }
                    entry(if init { 0 } else { length }, skip);
                }));
            }
            put(v, b"mdia", |v| {
                self.times(v, b"mdhd", 0, |v| v.u32(t.scale), if init { 0 } else { t.media() }, |v| { v.u16(0x55c4); v.u16(0); });
                full(v, b"hdlr", 0, 0, |v| {
                    v.u32(0);
                    v.bytes(if t.is_video() { b"vide" } else { b"soun" });
                    v.bytes(&[0; 12]);
                    let usual = if t.is_video() { "VideoHandler" } else { "SoundHandler" };
                    v.bytes(if t.info.name.is_empty() { usual } else { &t.info.name }.as_bytes());
                    v.u8(0);
                });
                put(v, b"minf", |v| {
                    if t.is_video() { full(v, b"vmhd", 0, 1, |v| v.u64(0)) } else { full(v, b"smhd", 0, 0, |v| v.u32(0)) }
                    put(v, b"dinf", |v| full(v, b"dref", 0, 0, |v| { v.u32(1); full(v, b"url ", 0, 1, |_| {}); }));
                    put(v, b"stbl", |v| t.table(v, init));
                });
            });
            if !t.info.name.is_empty() { put(v, b"udta", |v| put(v, b"name", |v| v.bytes(t.info.name.as_bytes()))); }
        });
    }
    fn udta(&self, v: &mut Vec<u8>) {
        let m = &self.meta;
        put(v, b"udta", |v| {
            full(v, b"meta", 0, 0, |v| {
                full(v, b"hdlr", 0, 0, |v| { v.u32(0); v.bytes(b"mdirappl"); v.bytes(&[0; 9]); });
                put(v, b"ilst", |v| {
                    let mut text = |kind: &[u8; 4], s: &str| if !s.is_empty() { put(v, kind, |v| data(v, s)) };
                    text(b"\xa9nam", &m.title);
                    text(b"\xa9too", &format!("Rune {}", crate::info::VERSION));
                    if m.created_unix > 0 {
                        let (y, mo, d) = crate::log::civil(m.created_unix / 86400);
                        let s = m.created_unix % 86400;
                        text(b"\xa9day", &format!("{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}Z", s / 3600, s / 60 % 60, s % 60));
                    }
                    if !m.game.is_empty() {
                        put(v, b"----", |v| {
                            full(v, b"mean", 0, 0, |v| v.bytes(b"com.kairos"));
                            full(v, b"name", 0, 0, |v| v.bytes(b"game"));
                            data(v, &m.game);
                        });
                    }
                });
            });
            if !m.marks.is_empty() {
                full(v, b"chpl", 1, 0, |v| {
                    let n = m.marks.len().min(255);
                    v.u32(0);
                    v.u8(n as u8);
                    for (i, &at) in m.marks.iter().take(n).enumerate() {
                        let name = (i + 1).to_string();
                        v.u64(at.max(0) as u64);
                        v.u8(name.len() as u8);
                        v.bytes(name.as_bytes());
                    }
                });
            }
        });
    }
}

#[cfg(test)]
impl Muxer<io::Cursor<Vec<u8>>> {
    /// The file as a killed process leaves it.
    pub fn out_bytes(&self) -> Vec<u8> { self.out.w.get_ref().clone() }
}
fn data(v: &mut Vec<u8>, s: &str) { put(v, b"data", |v| { v.u32(1); v.u32(0); v.bytes(s.as_bytes()); }) }
fn matrix(v: &mut Vec<u8>) { for n in [0x1_0000, 0, 0, 0, 0x1_0000, 0, 0, 0, 0x4000_0000] { v.u32(n); } }

impl Track {
    fn table(&self, v: &mut Vec<u8>, init: bool) {
        full(v, b"stsd", 0, 0, |v| { v.u32(1); self.entry(v); });
        if init || self.count == 0 {
            full(v, b"stts", 0, 0, |v| v.u32(0));
            full(v, b"stsc", 0, 0, |v| v.u32(0));
            full(v, b"stsz", 0, 0, |v| v.u64(0));
            full(v, b"stco", 0, 0, |v| v.u32(0));
            return;
        }
        full(v, b"stts", 0, 0, |v| {
            v.u32(self.lengths.len() as u32);
            for l in &self.lengths { v.u32(l.0); v.u32(l.1); }
        });
        if self.reordered {
            full(v, b"ctts", self.negative as u8, 0, |v| {
                let at = v.len();
                v.u32(0);
                let mut numbers = varints(&self.offsets);
                while let (Some(n), Some(z)) = (numbers.next(), numbers.next()) { v.u32(n); v.u32((z >> 1) ^ (z & 1).wrapping_neg()); }
                let n = ((v.len() - at - 4) / 8) as u32;
                v[at..at + 4].copy_from_slice(&n.to_be_bytes());
            });
        }
        if self.is_video() && self.keys.len() < self.count as usize {
            full(v, b"stss", 0, 0, |v| { v.u32(self.keys.len() as u32); self.keys.iter().for_each(|&k| v.u32(k)); });
        }
        full(v, b"stsc", 0, 0, |v| {
            let at = v.len();
            v.u32(0);
            let mut last = 0;
            for (i, c) in self.chunks.iter().enumerate() {
                if c.1 != last { v.u32(i as u32 + 1); v.u32(c.1); v.u32(1); last = c.1; }
            }
            let n = ((v.len() - at - 4) / 12) as u32;
            v[at..at + 4].copy_from_slice(&n.to_be_bytes());
        });
        full(v, b"stsz", 0, 0, |v| { v.u32(0); v.u32(self.count); varints(&self.sizes).for_each(|n| v.u32(n)); });
        let wide = self.chunks.last().is_some_and(|c| c.0 > u32::MAX as u64);
        full(v, if wide { b"co64" } else { b"stco" }, 0, 0, |v| {
            v.u32(self.chunks.len() as u32);
            for c in &self.chunks { if wide { v.u64(c.0) } else { v.u32(c.0 as u32) } }
        });
    }
    /// What a decoder and a screen need of the samples.
    fn entry(&self, v: &mut Vec<u8>) {
        let info = &self.info;
        let (kind, record) = match info.codec { Codec::H264 => (b"avc1", b"avcC"), Codec::Hevc => (b"hvc1", b"hvcC"), Codec::Av1 => (b"av01", b"av1C"), Codec::Aac => (b"mp4a", b"esds") };
        put(v, kind, |v| {
            v.bytes(&[0, 0, 0, 0, 0, 0, 0, 1]);
            match info.kind {
                TrackKind::Video { width, height, hdr, .. } => {
                    v.bytes(&[0; 16]);
                    v.u16(width.min(65535) as u16);
                    v.u16(height.min(65535) as u16);
                    v.u32(0x48_0000);
                    v.u32(0x48_0000);
                    v.u32(0);
                    v.u16(1);
                    v.bytes(&[0; 32]);
                    v.u16(0x18);
                    v.u16(0xffff);
                    put(v, record, |v| v.bytes(&info.config));
                    put(v, b"colr", |v| {
                        v.bytes(b"nclx");
                        for n in if hdr { [9, 16, 9] } else { [1, 1, 1] } { v.u16(n); }
                        v.u8(0);
                    });
                    put(v, b"pasp", |v| { v.u32(1); v.u32(1); });
                }
                TrackKind::Audio { rate, channels } => {
                    v.u64(0);
                    v.u16(channels);
                    v.u16(16);
                    v.u32(0);
                    v.u32(if rate < 65536 { rate << 16 } else { 0 });
                    full(v, record, 0, 0, |v| {
                        let n = info.config.len() as u32;
                        let tag = |v: &mut Vec<u8>, kind: u8, n: u32| { v.u8(kind); v.bytes(&[(n >> 21) as u8 | 128, (n >> 14) as u8 | 128, (n >> 7) as u8 | 128, n as u8 & 127]); };
                        tag(v, 3, 3 + 5 + 13 + 5 + n + 5 + 1);
                        v.bytes(&[0, 0, 0]);
                        tag(v, 4, 13 + 5 + n);
                        v.bytes(&[0x40, 0x15, 0, 0, 0]);
                        v.u32(info.bitrate);
                        v.u32(info.bitrate);
                        tag(v, 5, n);
                        v.bytes(&info.config);
                        tag(v, 6, 1);
                        v.u8(2);
                    });
                }
            }
        });
    }
}
