use super::{EPOCH, FileMeta, TICKS, bad, rescale};
use crate::bits;
use crate::packet::{Codec, Packet, Ticks, TrackInfo, TrackKind};
use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// No index is larger (a day of recording has one of about 100 MB).
const MAX_INDEX: u64 = 256 << 20;
const MAX_SAMPLES: usize = 1 << 24;
/// Samples an index may claim without a byte of its own for each.
const MAX_FREE_SAMPLES: usize = 1 << 20;
/// Boxes at the top of a file: days of fragments.
const MAX_BOXES: usize = 1 << 20;

/// Where one packet is; times on its track's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    pub offset: u64,
    pub dts: i64,
    pub size: u32,
    /// The time it is shown, after its dts.
    pub shown: i32,
    pub length: u32,
    pub key: bool,
}

#[derive(Default)]
struct Track {
    id: u32,
    info: Option<TrackInfo>,
    scale: u32,
    media: i64,
    /// Media time shown first, the time it is shown at, how long (0: to the end), on the file's clock.
    skip: i64,
    lead: i64,
    shown: i64,
    /// Its sample tables' places in the index, read when first asked for.
    tables: Tables,
    samples: OnceLock<Vec<Sample>>,
    parts: Vec<Sample>,
    next: i64,
    // A fragmented track's defaults: duration, size, flags.
    usual: (u32, u32, u32),
}
#[derive(Default)]
struct Tables { stts: Range<usize>, ctts: Range<usize>, stsc: Range<usize>, stsz: Range<usize>, stco: Range<usize>, wide: bool, stss: Option<Range<usize>> }

pub struct Demuxer<R: Read + Seek> {
    r: R,
    len: u64,
    index: Vec<u8>,
    scale: u32,
    tracks: Vec<Track>,
    infos: Vec<TrackInfo>,
    duration: Ticks,
    meta: FileMeta,
    /// Sound tracks in the file, of any format.
    sounds: usize,
    /// Where the index's content begins in the file, and where in the file the names of the edit lists' boxes are.
    base: u64,
    edits: Vec<u64>,
}

struct Head { kind: [u8; 4], body: u64, end: u64 }
/// The box at `at`, no longer than what holds it; None at the end or for what is no box.
fn head_at<R: Read + Seek>(r: &mut R, at: u64, end: u64) -> io::Result<Option<Head>> {
    if end.saturating_sub(at) < 8 { return Ok(None); }
    let mut h = [0; 16];
    r.seek(SeekFrom::Start(at))?;
    r.read_exact(&mut h[..8])?;
    let mut size = be32(&h, 0) as u64;
    let mut body = 8;
    if size == 1 {
        if end - at < 16 { return Ok(None); }
        r.read_exact(&mut h[8..])?;
        size = be64(&h, 8);
        body = 16;
    } else if size == 0 { size = end - at; }
    if size < body { return Ok(None); }
    // A cut-off file: its last box says more than there is.
    Ok(Some(Head { kind: h[4..8].try_into().unwrap(), body: at + body, end: at.saturating_add(size).min(end) }))
}
fn be32(d: &[u8], at: usize) -> u32 { d.get(at..at + 4).map_or(0, |b| u32::from_be_bytes(b.try_into().unwrap())) }
fn be64(d: &[u8], at: usize) -> u64 { d.get(at..at + 8).map_or(0, |b| u64::from_be_bytes(b.try_into().unwrap())) }
fn be16(d: &[u8], at: usize) -> u16 { d.get(at..at + 2).map_or(0, |b| u16::from_be_bytes(b.try_into().unwrap())) }

/// The boxes inside a part of the index: each one's name and content.
fn boxes(d: &[u8], within: Range<usize>) -> impl Iterator<Item = ([u8; 4], Range<usize>)> {
    let (mut at, end) = (within.start, within.end.min(d.len()));
    std::iter::from_fn(move || {
        if end.saturating_sub(at) < 8 { return None; }
        let (mut size, mut body) = (be32(d, at) as u64, 8);
        if size == 1 && end - at >= 16 { size = be64(d, at + 8); body = 16; }
        if size == 0 { size = (end - at) as u64; }
        if size < body || size > (end - at) as u64 { return None; }
        let found = (d[at + 4..at + 8].try_into().unwrap(), at + body as usize..at + size as usize);
        at += size as usize;
        Some(found)
    })
}
fn find(d: &[u8], within: Range<usize>, path: &[&[u8; 4]]) -> Option<Range<usize>> {
    path.iter().try_fold(within, |r, kind| boxes(d, r).find(|b| b.0 == **kind).map(|b| b.1))
}
/// The part after a version and flags, with them.
fn versioned(d: &[u8], r: &Range<usize>) -> Option<(u8, u32, usize)> {
    if r.len() < 4 { return None; }
    let v = be32(d, r.start);
    Some(((v >> 24) as u8, v & 0xff_ffff, r.start + 4))
}
/// (clock, length, date) of an mvhd or mdhd.
fn header(d: &[u8], r: &Range<usize>) -> Option<(u32, i64, u64)> {
    let (version, _, at) = versioned(d, r)?;
    if version == 1 {
        if r.len() < 32 { return None; }
        Some((be32(d, at + 16), i64::try_from(be64(d, at + 20)).unwrap_or(0), be64(d, at)))
    } else {
        if r.len() < 20 { return None; }
        let length = be32(d, at + 12);
        Some((be32(d, at + 8), if length == u32::MAX { 0 } else { length as i64 }, be32(d, at) as u64))
    }
}

impl<R: Read + Seek> Demuxer<R> {
    /// Reads the index only; a fragmented file's pieces too, up to where it was cut off.
    pub fn open(mut r: R) -> io::Result<Self> {
        let len = r.seek(SeekFrom::End(0))?;
        let (mut at, mut index, mut base) = (0, None, 0);
        let mut pieces = vec![];
        for n in 0..MAX_BOXES {
            let Some(h) = head_at(&mut r, at, len)? else { break };
            if n == 0 && !h.kind.iter().all(|c| c.is_ascii_graphic() || *c == b' ') { return Err(bad("not an MP4 file")); }
            match &h.kind {
                b"moov" if index.is_none() => { index = Some(load(&mut r, &h)?); base = h.body; }
                b"moof" => pieces.push((at, h.body, h.end)),
                _ => {}
            }
            at = h.end;
        }
        let index = index.ok_or_else(|| bad("no index: not an MP4 file, or one never finished"))?;
        let mut d = Demuxer { r, len, index, scale: 0, tracks: vec![], infos: vec![], duration: 0, meta: FileMeta::default(), sounds: 0, base: 0, edits: vec![] };
        d.base = base;
        d.read_index();
        if d.scale == 0 { return Err(bad("an index without a clock")); }
        let mut room = MAX_SAMPLES;
        for (at, body, end) in pieces {
            let piece = load(&mut d.r, &Head { kind: *b"moof", body, end })?;
            if d.read_piece(at, &piece, &mut room).is_none() { break; }
        }
        for t in &mut d.tracks {
            if !t.parts.is_empty() {
                let mut all = std::mem::take(&mut t.parts);
                if t.tables.stsz.len() > 12 { let mut whole = t.build(&d.index, len); whole.append(&mut all); all = whole; }
                t.samples = OnceLock::from(all);
            }
        }
        d.settle();
        if d.tracks.is_empty() { return Err(bad("no track that can be read")); }
        Ok(d)
    }

    pub fn tracks(&self) -> &[TrackInfo] { &self.infos }
    pub fn duration(&self) -> Ticks { self.duration }
    pub fn meta(&self) -> &FileMeta { &self.meta }
    /// The picture's track.
    pub fn video(&self) -> Option<usize> { self.infos.iter().position(|t| matches!(t.kind, TrackKind::Video { .. })) }
    /// Where in the file the edit lists' names stand: with `free` there, a reader sees the tracks' own times.
    pub fn edits(&self) -> &[u64] { &self.edits }
    /// The sound tracks in the file's order, as indices of `tracks`; None when one of them is in a format not read here.
    pub fn sounds(&self) -> Option<Vec<usize>> {
        let all: Vec<usize> = (0..self.infos.len()).filter(|&i| matches!(self.infos[i].kind, TrackKind::Audio { .. })).collect();
        (all.len() == self.sounds).then_some(all)
    }
    /// A track's packets, in the order they are decoded.
    pub fn samples(&self, track: usize) -> &[Sample] {
        let t = &self.tracks[track];
        t.samples.get_or_init(|| t.build(&self.index, self.len))
    }
    fn ticks(&self, track: usize, media: i64) -> Ticks {
        let t = &self.tracks[track];
        rescale(media.saturating_sub(t.skip), t.scale, TICKS).saturating_add(rescale(t.lead, self.scale, TICKS))
    }
    /// When packet `i` is shown. Below 0: only needed to decode what follows (an edit list hides it).
    pub fn pts(&self, track: usize, i: usize) -> Ticks { let s = self.samples(track)[i]; self.ticks(track, s.dts.saturating_add(s.shown as i64)) }
    pub fn dts(&self, track: usize, i: usize) -> Ticks { self.ticks(track, self.samples(track)[i].dts) }
    pub fn end(&self, track: usize, i: usize) -> Ticks { let s = self.samples(track)[i]; self.ticks(track, s.dts.saturating_add(s.shown as i64 + s.length as i64)) }
    /// The part of the file's time a track covers.
    pub fn range(&self, track: usize) -> (Ticks, Ticks) {
        let t = &self.tracks[track];
        let from = rescale(t.lead, self.scale, TICKS);
        let to = if t.shown > 0 { from.saturating_add(rescale(t.shown, self.scale, TICKS)) } else {
            let n = self.samples(track).len();
            (n.saturating_sub(32)..n).map(|i| self.end(track, i)).max().unwrap_or(from)
        };
        (from, to.max(from))
    }
    /// The times the picture can be started from.
    pub fn keyframes(&self) -> Vec<Ticks> {
        let Some(v) = self.video() else { return vec![] };
        let mut k: Vec<Ticks> = self.samples(v).iter().filter(|s| s.key).map(|s| self.ticks(v, s.dts.saturating_add(s.shown as i64))).collect();
        k.sort_unstable();
        k
    }
    /// The packet to start decoding a track from to show time `t`.
    pub fn seek(&self, track: usize, t: Ticks) -> usize {
        let all = self.samples(track);
        // By dts first (it only grows), then back to a key packet shown at or before the time.
        let mut i = all.partition_point(|s| self.ticks(track, s.dts) <= t).min(all.len().saturating_sub(1));
        while i > 0 && !(all[i].key && self.pts(track, i) <= t) { i -= 1; }
        i
    }
    pub fn read(&mut self, track: usize, i: usize) -> io::Result<Packet> {
        let s = *self.tracks.get(track).ok_or_else(|| bad("no such track"))?.samples.get_or_init(|| self.tracks[track].build(&self.index, self.len))
            .get(i).ok_or_else(|| bad("no such packet"))?;
        // Every sample is inside the file, so its size is a real one.
        let mut data: Arc<[u8]> = std::iter::repeat_n(0, s.size as usize).collect();
        self.r.seek(SeekFrom::Start(s.offset))?;
        self.r.read_exact(Arc::get_mut(&mut data).expect("just made"))?;
        let (dts, pts) = (self.dts(track, i), self.pts(track, i));
        Ok(Packet { track: track as u16, pts, dts, duration: self.end(track, i).saturating_sub(pts), key: s.key, data })
    }
    pub fn into_inner(self) -> R { self.r }
    #[cfg(test)]
    pub fn size(&self) -> u64 { self.len }

    fn read_index(&mut self) {
        let d = std::mem::take(&mut self.index);
        let all = 0..d.len();
        if let Some((scale, length, date)) = find(&d, all.clone(), &[b"mvhd"]).and_then(|r| header(&d, &r)) {
            self.scale = scale;
            self.duration = rescale(length, scale, TICKS);
            self.meta.created_unix = if date > EPOCH as u64 { (date as i64).saturating_sub(EPOCH).max(0) } else { 0 };
        }
        for (_, r) in boxes(&d, all.clone()).filter(|b| b.0 == *b"trak").take(256) {
            // The name is the four bytes before the content (a longer header does not occur for so small a box).
            if let Some(e) = find(&d, r.clone(), &[b"edts"]) && e.start >= 4 && d[e.start - 4..e.start] == *b"edts" { self.edits.push(self.base + e.start as u64 - 4); }
            self.sounds += find(&d, r.clone(), &[b"mdia", b"hdlr"]).is_some_and(|h| d.get(h.start + 8..h.start + 12) == Some(b"soun")) as usize;
            if let Some(t) = Track::read(&d, r) { self.tracks.push(t); }
        }
        usual(&d, &mut self.tracks);
        if let Some(r) = find(&d, all, &[b"udta"]) { self.read_meta(&d, r); }
        self.index = d;
    }
    fn read_meta(&mut self, d: &[u8], udta: Range<usize>) {
        let text = |r: Range<usize>| find(d, r, &[b"data"]).filter(|r| r.len() >= 8).map(|r| words(&d[r.start + 8..r.end]));
        if let Some(meta) = find(d, udta.clone(), &[b"meta"]).filter(|r| r.len() > 4)
            && let Some(list) = find(d, meta.start + 4..meta.end, &[b"ilst"]) {
            for (kind, r) in boxes(d, list) {
                match &kind {
                    b"\xa9nam" => self.meta.title = text(r).unwrap_or_default(),
                    b"----" if find(d, r.clone(), &[b"name"]).is_some_and(|n| n.len() > 4 && &d[n.start + 4..n.end] == b"game") => self.meta.game = text(r).unwrap_or_default(),
                    _ => {}
                }
            }
        }
        if let Some(r) = find(d, udta, &[b"chpl"]) && let Some((version, _, mut at)) = versioned(d, &r) {
            at += if version == 1 { 4 } else { 0 };
            let n = d.get(at).copied().unwrap_or(0);
            at += 1;
            for _ in 0..n {
                if at + 9 > r.end { break; }
                self.meta.marks.push(i64::try_from(be64(d, at)).unwrap_or(0));
                at += 9 + d[at + 8] as usize;
            }
        }
    }

    /// One fragment; None: past the end of the file, nothing after it counts.
    fn read_piece(&mut self, start: u64, d: &[u8], room: &mut usize) -> Option<()> {
        // Without a base of its own a run's data starts where the one before ended, the first at the fragment.
        let mut after = start;
        for (_, traf) in boxes(d, 0..d.len()).filter(|b| b.0 == *b"traf") {
            let r = find(d, traf.clone(), &[b"tfhd"])?;
            let (_, flags, mut at) = versioned(d, &r)?;
            let id = be32(d, at);
            at += 4;
            let mut next = |wide: bool| { let v = if wide { be64(d, at) } else { be32(d, at) as u64 }; at += if wide { 8 } else { 4 }; v };
            let base = if flags & 1 != 0 { next(true) } else if flags & 0x2_0000 != 0 { start } else { after };
            if flags & 2 != 0 { next(false); }
            // A track that is not read still moves the data's place on.
            let mut unknown = Track::default();
            let t = self.tracks.iter_mut().find(|t| t.id == id).unwrap_or(&mut unknown);
            let mut usual = t.usual;
            if flags & 8 != 0 { usual.0 = next(false) as u32; }
            if flags & 0x10 != 0 { usual.1 = next(false) as u32; }
            if flags & 0x20 != 0 { usual.2 = next(false) as u32; }
            if let Some(r) = find(d, traf.clone(), &[b"tfdt"]) && let Some((version, _, at)) = versioned(d, &r) {
                t.next = i64::try_from(if version == 1 { be64(d, at) } else { be32(d, at) as u64 }).ok()?;
            }
            let mut place = base;
            for (_, r) in boxes(d, traf).filter(|b| b.0 == *b"trun") {
                let (version, flags, at) = versioned(d, &r)?;
                let count = be32(d, at) as usize;
                let mut at = at + 4;
                if flags & 1 != 0 { place = base.checked_add_signed(be32(d, at) as i32 as i64)?; at += 4; }
                let first = (flags & 4 != 0).then(|| { at += 4; be32(d, at - 4) });
                let each = 4 * (flags >> 8 & 15).count_ones() as usize;
                if each == 0 && count > MAX_FREE_SAMPLES || each > 0 && count > r.end.saturating_sub(at) / each || count > *room { return None; }
                *room -= count;
                for i in 0..count {
                    let mut field = |bit: u32, or: u32| if flags & bit != 0 { at += 4; be32(d, at - 4) } else { or };
                    let length = field(0x100, usual.0);
                    let size = field(0x200, usual.1);
                    let sample = field(0x400, if i == 0 { first.unwrap_or(usual.2) } else { usual.2 });
                    let shown = field(0x800, 0);
                    let shown = if version == 0 { shown.min(i32::MAX as u32) as i32 } else { shown as i32 };
                    if place.checked_add(size as u64)? > self.len { return None; }
                    if size > 0 && t.scale > 0 { t.parts.push(Sample { offset: place, dts: t.next, size, shown, length, key: sample & 0x1_0000 == 0 }); }
                    t.next = t.next.checked_add(length as i64)?;
                    place += size as u64;
                }
            }
            after = place;
        }
        Some(())
    }

    /// What needs the packets: frame rates, and the length of a file whose index does not say it.
    fn settle(&mut self) {
        self.tracks.retain(|t| t.info.is_some());
        for i in 0..self.tracks.len() {
            let t = &self.tracks[i];
            let mut info = t.info.clone().expect("kept");
            if let TrackKind::Video { fps, .. } = &mut info.kind { *fps = t.rate(&self.index); }
            self.infos.push(info);
        }
        if self.duration <= 0 { self.duration = (0..self.tracks.len()).map(|t| self.range(t).1).max().unwrap_or(0); }
    }
}

/// Each track's usual sample in the fragments to come.
fn usual(d: &[u8], tracks: &mut [Track]) {
    let Some(r) = find(d, 0..d.len(), &[b"mvex"]) else { return };
    for (_, r) in boxes(d, r).filter(|b| b.0 == *b"trex") {
        if let Some(t) = tracks.iter_mut().find(|t| t.id == be32(d, r.start + 4)) {
            t.usual = (be32(d, r.start + 12), be32(d, r.start + 16), be32(d, r.start + 20));
        }
    }
}

fn load<R: Read + Seek>(r: &mut R, h: &Head) -> io::Result<Vec<u8>> {
    // `end` is inside the file, so this never asks for more than there is to read.
    let size = h.end - h.body;
    if size > MAX_INDEX { return Err(bad("an index too large to be real")); }
    let mut d = vec![0; size as usize];
    r.seek(SeekFrom::Start(h.body))?;
    r.read_exact(&mut d)?;
    Ok(d)
}
fn words(d: &[u8]) -> String {
    let end = d.iter().position(|&b| b == 0).unwrap_or(d.len()).min(1024);
    String::from_utf8_lossy(&d[..end]).trim().to_string()
}

impl Track {
    fn read(d: &[u8], trak: Range<usize>) -> Option<Track> {
        let mut t = Track::default();
        let head = find(d, trak.clone(), &[b"tkhd"])?;
        t.id = be32(d, head.start + if d.get(head.start) == Some(&1) { 20 } else { 12 });
        let mdia = find(d, trak.clone(), &[b"mdia"])?;
        (t.scale, t.media, _) = header(d, &find(d, mdia.clone(), &[b"mdhd"])?)?;
        if t.scale == 0 { return None; }
        if let Some(r) = find(d, trak.clone(), &[b"edts", b"elst"]) && let Some((version, _, at)) = versioned(d, &r) {
            let step = if version == 1 { 20 } else { 12 };
            for i in 0..(be32(d, at) as usize).min(64) {
                let e = at + 4 + i * step;
                if e + step > r.end { break; }
                let (length, media) = if version == 1 { (be64(d, e) as i64, be64(d, e + 8) as i64) } else { (be32(d, e) as i64, be32(d, e + 4) as i32 as i64) };
                if media < 0 { t.lead = t.lead.saturating_add(length.max(0)); } else { (t.skip, t.shown) = (media, length.max(0)); break; }
            }
        }
        let stbl = find(d, mdia.clone(), &[b"minf", b"stbl"])?;
        for (kind, r) in boxes(d, stbl.clone()) {
            let s = &mut t.tables;
            match &kind {
                b"stts" => s.stts = r,
                b"ctts" => s.ctts = r,
                b"stsc" => s.stsc = r,
                b"stsz" => s.stsz = r,
                b"stss" => s.stss = Some(r),
                b"stco" | b"co64" => { s.wide = kind == *b"co64"; s.stco = r; }
                _ => {}
            }
        }
        t.info = find(d, stbl, &[b"stsd"]).filter(|r| r.len() > 8).and_then(|r| boxes(d, r.start + 8..r.end).find_map(|(kind, r)| entry(d, kind, r)));
        if let Some(info) = &mut t.info {
            let own = find(d, trak, &[b"udta", b"name"]).map(|r| words(&d[r])).filter(|n| !n.is_empty());
            let handler = find(d, mdia, &[b"hdlr"]).filter(|r| r.len() > 24).map(|r| {
                let n = &d[r.start + 24..r.end];
                // QuickTime counts its letters first.
                words(if n[0] as usize == n.len() - 1 { &n[1..] } else { n })
            }).filter(|n| !n.ends_with("Handler") && !n.starts_with("Core Media"));
            info.name = own.or(handler).unwrap_or_default();
        }
        Some(t)
    }

    /// The samples of a normal index.
    fn build(&self, d: &[u8], len: u64) -> Vec<Sample> {
        let s = &self.tables;
        let list = |r: &Range<usize>| (r.start + 8, if r.len() < 8 { 0 } else { be32(d, r.start + 4) as usize });
        let each = be32(d, s.stsz.start + 4);
        let (sizes, mut count) = (s.stsz.start + 12, if s.stsz.len() < 12 { 0 } else { be32(d, s.stsz.start + 8) as usize });
        count = if each == 0 { count.min((s.stsz.len().max(12) - 12) / 4) } else { count.min(MAX_FREE_SAMPLES) }.min(MAX_SAMPLES);
        let (chunks, width) = (list(&s.stco), if s.wide { 8 } else { 4 });
        let chunk_count = chunks.1.min(s.stco.len().saturating_sub(8) / width);
        let (map, maps) = (list(&s.stsc).0, list(&s.stsc).1.min(s.stsc.len().saturating_sub(8) / 12));
        let mut lengths = Runs::new(d, &s.stts);
        let mut shifts = Runs::new(d, &s.ctts);
        let signed = d.get(s.ctts.start) == Some(&1);
        let (keys, key_count) = s.stss.as_ref().map_or((0, 0), |r| (list(r).0, list(r).1.min(r.len().saturating_sub(8) / 4)));
        let mut all = Vec::with_capacity(count);
        let (mut m, mut k, mut dts, mut i) = (0, 0, 0i64, 0);
        for chunk in 0..chunk_count {
            while m + 1 < maps && be32(d, map + (m + 1) * 12) as usize <= chunk + 1 { m += 1; }
            if maps == 0 { break; }
            let at = chunks.0 + chunk * width;
            let mut offset = if s.wide { be64(d, at) } else { be32(d, at) as u64 };
            for _ in 0..be32(d, map + m * 12 + 4) {
                if i >= count { return all; }
                let size = if each > 0 { each } else { be32(d, sizes + i * 4) };
                let length = lengths.next().unwrap_or(0);
                let shown = shifts.next().unwrap_or(0);
                let shown = if signed { shown as i32 } else { shown.min(i32::MAX as u32) as i32 };
                i += 1;
                while k < key_count && (be32(d, keys + k * 4) as usize) < i { k += 1; }
                let key = s.stss.is_none() || k < key_count && be32(d, keys + k * 4) as usize == i;
                // What a cut-off file no longer has is left out.
                if size > 0 && offset.checked_add(size as u64).is_some_and(|e| e <= len) { all.push(Sample { offset, dts, size, shown, length, key }); }
                offset = offset.saturating_add(size as u64);
                dts = dts.saturating_add(length as i64);
            }
        }
        all
    }

    /// Frames a second, from how long most pictures last.
    fn rate(&self, d: &[u8]) -> (u32, u32) {
        let usual = match self.samples.get() {
            Some(all) => {
                let mut seen: Vec<(u32, u32)> = vec![];
                for s in all.iter().take(2000) {
                    if let Some(x) = seen.iter_mut().find(|x| x.0 == s.length) { x.1 += 1; } else if seen.len() < 64 { seen.push((s.length, 1)); }
                }
                seen.iter().filter(|x| x.0 > 0).max_by_key(|x| x.1).map(|x| x.0)
            }
            None => {
                let r = &self.tables.stts;
                let n = (be32(d, r.start + 4) as usize).min(r.len().saturating_sub(8) / 8);
                (0..n).map(|i| (be32(d, r.start + 8 + i * 8), be32(d, r.start + 12 + i * 8))).filter(|x| x.1 > 0).max_by_key(|x| x.0).map(|x| x.1)
            }
        }.unwrap_or(0);
        if usual == 0 { return (0, 1); }
        let (mut a, mut b) = (self.scale, usual);
        while b != 0 { (a, b) = (b, a % b); }
        (self.scale / a, usual / a)
    }
}

/// A table of (how many, value) read one value at a time.
struct Runs<'a> { d: &'a [u8], at: usize, end: usize, left: u32, value: u32 }
impl<'a> Runs<'a> {
    fn new(d: &'a [u8], r: &Range<usize>) -> Self {
        let n = if r.len() < 8 { 0 } else { (be32(d, r.start + 4) as usize).min((r.len() - 8) / 8) };
        Runs { d, at: r.start + 8, end: r.start + 8 + n * 8, left: 0, value: 0 }
    }
    fn next(&mut self) -> Option<u32> {
        while self.left == 0 {
            if self.at >= self.end { return None; }
            (self.left, self.value) = (be32(self.d, self.at), be32(self.d, self.at + 4));
            self.at += 8;
        }
        self.left -= 1;
        Some(self.value)
    }
}

/// A track's codec, size and decoder record from its sample description.
fn entry(d: &[u8], kind: [u8; 4], r: Range<usize>) -> Option<TrackInfo> {
    let (codec, record) = match &kind {
        b"avc1" | b"avc3" => (Codec::H264, b"avcC"),
        b"hvc1" | b"hev1" => (Codec::Hevc, b"hvcC"),
        b"av01" => (Codec::Av1, b"av1C"),
        b"mp4a" => (Codec::Aac, b"esds"),
        _ => return None,
    };
    if codec != Codec::Aac {
        if r.len() < 78 { return None; }
        let inside = r.start + 78..r.end;
        let config = d[find(d, inside.clone(), &[record])?].to_vec();
        let colour = find(d, inside.clone(), &[b"colr"]).filter(|c| c.len() >= 10 && matches!(&d[c.start..c.start + 4], b"nclx" | b"nclc")).map(|c| be16(d, c.start + 6));
        let bitrate = find(d, inside, &[b"btrt"]).map_or(0, |b| be32(d, b.start + 8));
        let own = bits::sequence(codec, &config);
        let (mut width, mut height) = (be16(d, r.start + 24) as u32, be16(d, r.start + 26) as u32);
        if (width == 0 || height == 0) && let Some(s) = own { (width, height) = (s.width, s.height); }
        let hdr = colour.or(own.map(|s| s.transfer as u16)) == Some(16);
        return Some(TrackInfo { codec, name: String::new(), kind: TrackKind::Video { width, height, fps: (0, 1), hdr }, bitrate, config });
    }
    if r.len() < 28 { return None; }
    // QuickTime's longer descriptions, and its "wave" around the record.
    let extra = match be16(d, r.start + 8) { 1 => 16, 2 => 36, _ => 0 };
    let inside = r.start + 28 + extra..r.end;
    if inside.start > inside.end { return None; }
    let esds = find(d, inside.clone(), &[record]).or_else(|| find(d, inside, &[b"wave", record]))?;
    let (kind, bitrate, config) = descriptor(&d[esds.start..esds.end])?;
    if !matches!(kind, 0x40 | 0x66..=0x68) { return None; }
    let (mut channels, mut rate) = (be16(d, r.start + 16), be32(d, r.start + 24) >> 16);
    if let Some((hz, n)) = bits::aac_sequence(&config) { rate = hz; if n > 0 { channels = n; } }
    if rate == 0 { return None; }
    Some(TrackInfo { codec, name: String::new(), kind: TrackKind::Audio { rate, channels: channels.max(1) }, bitrate, config })
}
/// An esds box's kind of stream, average bitrate and decoder config.
fn descriptor(d: &[u8]) -> Option<(u8, u32, Vec<u8>)> {
    let mut at = 4;
    let mut found = (0, 0);
    loop {
        let tag = *d.get(at)?;
        at += 1;
        let mut n = 0usize;
        for _ in 0..4 { let b = *d.get(at)?; at += 1; n = n << 7 | (b & 127) as usize; if b & 128 == 0 { break; } }
        match tag {
            3 => { let f = *d.get(at + 2)?; at += 3 + if f & 128 != 0 { 2 } else { 0 } + if f & 32 != 0 { 2 } else { 0 }; if f & 64 != 0 { at += 1 + *d.get(at)? as usize; } }
            4 => { found = (*d.get(at)?, be32(d, at + 9)); at += 13; }
            5 => return Some((found.0, found.1, d.get(at..at + n)?.to_vec())),
            _ => at += n,
        }
    }
}

/// A file's length without its index: a few small reads, for a list of thousands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    pub seconds: f64,
    /// A recording whose program ended before it did (or that still runs).
    pub fragmented: bool,
}
/// None: no MP4, or one that cannot be read.
pub fn probe(path: &Path) -> Option<Probe> { probe_in(&mut std::fs::File::open(path).ok()?).ok().flatten() }
pub(super) fn probe_in<R: Read + Seek>(r: &mut R) -> io::Result<Option<Probe>> {
    let len = r.seek(SeekFrom::End(0))?;
    let (mut at, mut last, mut clocks, mut fragmented) = (0, None, Vec::<Track>::new(), false);
    let mut movie = None;
    for _ in 0..MAX_BOXES {
        let Some(h) = head_at(r, at, len)? else { break };
        match &h.kind {
            b"moov" if movie.is_none() => {
                let mut inside = h.body;
                while let Some(b) = head_at(r, inside, h.end)? {
                    match &b.kind {
                        b"mvhd" if b.end - b.body <= 4096 => { let d = load(r, &b)?; movie = header(&d, &(0..d.len())); }
                        b"mvex" => fragmented = true,
                        _ => {}
                    }
                    inside = b.end;
                }
                let Some((scale, length, _)) = movie else { return Ok(None) };
                if length > 0 && scale > 0 { return Ok(Some(Probe { seconds: length as f64 / scale as f64, fragmented })); }
                if !fragmented { return Ok(Some(Probe { seconds: 0.0, fragmented })); }
                // A fragmented file's index is small: its tracks' clocks.
                let d = load(r, &h)?;
                clocks = boxes(&d, 0..d.len()).filter(|b| b.0 == *b"trak").take(256).filter_map(|b| Track::read(&d, b.1)).collect();
                usual(&d, &mut clocks);
            }
            b"moof" => last = Some(Head { kind: h.kind, body: h.body, end: h.end }),
            _ => {}
        }
        at = h.end;
    }
    let Some((scale, ..)) = movie else { return Ok(None) };
    let mut seconds = 0f64;
    if let Some(h) = last {
        // The last fragment says when it starts and how long it is.
        let d = load(r, &h)?;
        let mut one = Demuxer { r, len: u64::MAX, index: vec![], scale, tracks: clocks, infos: vec![], duration: 0, meta: FileMeta::default(), sounds: 0, base: 0, edits: vec![] };
        let _ = one.read_piece(0, &d, &mut { MAX_FREE_SAMPLES });
        for t in &one.tracks { if !t.parts.is_empty() { seconds = seconds.max((t.next - t.skip) as f64 / t.scale as f64); } }
    }
    Ok(Some(Probe { seconds, fragmented }))
}
