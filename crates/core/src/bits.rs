//! Encoded pictures' own bits: NAL units and OBUs, the decoder records MP4 keeps (avcC, hvcC, av1C, AAC's config), and
//! what a sequence header says. Reads anything without panicking.
use crate::packet::Codec;

/// Most significant bit first; None past the end.
struct Bits<'a> { data: &'a [u8], at: usize }
impl Bits<'_> {
    fn get(&mut self, n: u32) -> Option<u32> {
        let mut v = 0u64;
        for _ in 0..n {
            let byte = *self.data.get(self.at / 8)?;
            v = v << 1 | (byte >> (7 - self.at % 8) & 1) as u64;
            self.at += 1;
        }
        Some(v as u32)
    }
    fn flag(&mut self) -> Option<bool> { Some(self.get(1)? == 1) }
    fn skip(&mut self, n: usize) -> Option<()> {
        self.at = self.at.checked_add(n)?;
        (self.at <= self.data.len() * 8).then_some(())
    }
    /// Exp-Golomb, and AV1's uvlc.
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while !self.flag()? { zeros += 1; if zeros > 31 { return None; } }
        Some(((1u64 << zeros) - 1 + self.get(zeros)? as u64) as u32)
    }
    fn se(&mut self) -> Option<i32> { let v = self.ue()?; Some(if v & 1 == 1 { v.div_ceil(2) as i32 } else { -((v / 2) as i32) }) }
}

/// What a sequence header says of the pictures.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sequence {
    pub width: u32,
    pub height: u32,
    /// 1 is 4:2:0.
    pub chroma: u8,
    pub depth: u8,
    /// The transfer function when the header names it (AV1 only here): 16 is PQ.
    pub transfer: u8,
}

/// The units of an Annex-B stream, without their start codes.
pub fn annexb(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut at = start_code(data, 0).map(|i| i + 3);
    std::iter::from_fn(move || {
        let from = at?;
        let next = start_code(data, from);
        at = next.map(|i| i + 3);
        let mut to = next.unwrap_or(data.len());
        while to > from && data[to - 1] == 0 { to -= 1; }
        Some(&data[from..to])
    }).filter(|n| !n.is_empty())
}
fn start_code(d: &[u8], mut i: usize) -> Option<usize> {
    while i + 2 < d.len() {
        match d[i + 2] {
            0 => i += 1,
            1 if d[i] == 0 && d[i + 1] == 0 => return Some(i),
            _ => i += 3,
        }
    }
    None
}
/// The units of a sample as MP4 keeps it (each behind its length in 4 bytes); stops at the first broken length.
pub fn lengths(mut data: &[u8]) -> impl Iterator<Item = &[u8]> {
    std::iter::from_fn(move || {
        let (len, rest) = data.split_first_chunk::<4>()?;
        let (unit, rest) = rest.split_at_checked(u32::from_be_bytes(*len) as usize)?;
        data = rest;
        Some(unit)
    }).filter(|n| !n.is_empty())
}
/// The stream starts with a start code (and is no length-prefixed sample).
pub fn is_annexb(d: &[u8]) -> bool { d.starts_with(&[0, 0, 1]) || d.starts_with(&[0, 0, 0, 1]) }

fn unit_kind(codec: Codec, unit: &[u8]) -> u8 { match codec { Codec::Hevc => unit[0] >> 1 & 63, _ => unit[0] & 31 } }
/// `is_annexb`, and not a stored sample: one whose first unit is 256 to 511 bytes long starts like a start code, but its lengths
/// lead to its very end.
fn in_annexb(data: &[u8]) -> bool {
    let stored = || { let mut rest = data; while let Some((n, r)) = rest.split_first_chunk::<4>() { match r.get(u32::from_be_bytes(*n) as usize..) { Some(r) => rest = r, None => return false } } rest.is_empty() };
    is_annexb(data) && !stored()
}
fn units(codec: Codec, data: &[u8]) -> Vec<(u8, &[u8])> {
    let with_kind = |n| (unit_kind(codec, n), n);
    if in_annexb(data) { annexb(data).map(with_kind).collect() } else { lengths(data).map(with_kind).collect() }
}

/// OBUs of an AV1 temporal unit: (type, the whole OBU, its payload).
pub fn obus(mut data: &[u8]) -> impl Iterator<Item = (u8, &[u8], &[u8])> {
    std::iter::from_fn(move || {
        let head = *data.first()?;
        let (kind, ext, sized) = (head >> 3 & 15, head >> 2 & 1, head >> 1 & 1);
        let mut at = 1 + ext as usize;
        let len = if sized == 1 {
            let (mut v, mut shift) = (0u64, 0);
            loop {
                let b = *data.get(at)?;
                at += 1;
                v |= ((b & 127) as u64) << shift;
                shift += 7;
                if b & 128 == 0 { break; }
                if shift > 28 { return None; }
            }
            v as usize
        } else { data.len().checked_sub(at)? };
        let end = at.checked_add(len).filter(|&e| e <= data.len())?;
        let (whole, rest) = data.split_at(end);
        data = rest;
        Some((kind, whole, &whole[at..]))
    })
}

/// An encoder's output as MP4 keeps it: units behind their lengths, or OBUs without temporal delimiters. Delimiters and
/// filler go; parameter sets stay (a decoder that starts here may want them).
pub fn to_sample(codec: Codec, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    to_sample_in(codec, data, &mut out);
    out
}
/// `to_sample` behind what is in `out` already: a caller with a picture sixty times a second keeps one buffer for all.
pub fn to_sample_in(codec: Codec, data: &[u8], out: &mut Vec<u8>) {
    match codec {
        Codec::Aac => out.extend_from_slice(data),
        Codec::Av1 => for (kind, whole, payload) in obus(data) {
            if matches!(kind, 2 | 15) { continue; }
            if whole[0] & 2 != 0 { out.extend_from_slice(whole); continue; }
            sized_obu(out, whole, payload);
        },
        Codec::H264 | Codec::Hevc => {
            let mut put = |unit: &[u8]| if !if codec == Codec::H264 { matches!(unit_kind(codec, unit), 9 | 12) } else { matches!(unit_kind(codec, unit), 35 | 38) } {
                out.extend_from_slice(&(unit.len() as u32).to_be_bytes());
                out.extend_from_slice(unit);
            };
            if in_annexb(data) { annexb(data).for_each(&mut put); } else { lengths(data).for_each(&mut put); }
        }
    }
}
fn sized_obu(out: &mut Vec<u8>, whole: &[u8], payload: &[u8]) {
    out.push(whole[0] | 2);
    if whole[0] & 4 != 0 { out.push(whole[1]); }
    let mut n = payload.len();
    loop {
        out.push((n & 127) as u8 | if n > 127 { 128 } else { 0 });
        n >>= 7;
        if n == 0 { break; }
    }
    out.extend_from_slice(payload);
}
/// A sample back as Annex B, for decoders that want it so; with the parameter sets of `config` first when `headers`.
pub fn to_annexb(codec: Codec, config: &[u8], sample: &[u8], headers: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(sample.len() + 256);
    if matches!(codec, Codec::Av1 | Codec::Aac) { out.extend_from_slice(sample); return out; }
    let mut put = |n: &[u8]| { out.extend_from_slice(&[0, 0, 0, 1]); out.extend_from_slice(n); };
    if headers { parameter_sets(codec, config).into_iter().for_each(&mut put); }
    lengths(sample).for_each(put);
    out
}
/// The parameter sets inside an avcC or hvcC record.
pub fn parameter_sets(codec: Codec, config: &[u8]) -> Vec<&[u8]> {
    fn take<'a>(c: &'a [u8], at: &mut usize, count: usize, out: &mut Vec<&'a [u8]>) -> Option<()> {
        for _ in 0..count {
            let len = u16::from_be_bytes([*c.get(*at)?, *c.get(*at + 1)?]) as usize;
            out.push(c.get(*at + 2..*at + 2 + len)?);
            *at += 2 + len;
        }
        Some(())
    }
    let mut out = vec![];
    let mut read = || -> Option<()> {
        if codec == Codec::H264 {
            let mut at = 6;
            take(config, &mut at, (config.get(5)? & 31) as usize, &mut out)?;
            at += 1;
            let count = *config.get(at - 1)?;
            take(config, &mut at, count as usize, &mut out)
        } else if codec == Codec::Hevc {
            let mut at = 23;
            for _ in 0..*config.get(22)? {
                let n = u16::from_be_bytes([*config.get(at + 1)?, *config.get(at + 2)?]) as usize;
                at += 3;
                take(config, &mut at, n, &mut out)?;
            }
            Some(())
        } else { None }
    };
    let _ = read();
    out
}

/// Whether a sample starts anew: an IDR or random access picture, or an AV1 key frame.
pub fn is_key(codec: Codec, data: &[u8]) -> bool {
    match codec {
        Codec::Aac => true,
        Codec::H264 => units(codec, data).iter().any(|u| u.0 == 5),
        Codec::Hevc => units(codec, data).iter().any(|u| (16..=21).contains(&u.0)),
        // A frame (6) or its header (3): not an existing one shown again, and of the key type.
        Codec::Av1 => obus(data).find(|o| matches!(o.0, 3 | 6)).is_some_and(|o| o.2.first().is_some_and(|b| b >> 5 == 0)),
    }
}

/// The decoder record (what `TrackInfo::config` holds) from a sequence header or a key picture, in either form.
pub fn config(codec: Codec, data: &[u8]) -> Option<Vec<u8>> {
    match codec {
        Codec::Aac => None,
        Codec::H264 => avcc(data),
        Codec::Hevc => hvcc(data),
        Codec::Av1 => av1c(data),
    }
}
/// What a decoder record (or an encoder's own headers) says of its pictures.
pub fn sequence(codec: Codec, config: &[u8]) -> Option<Sequence> {
    let headers = |kind: u8| -> Option<&[u8]> {
        if is_annexb(config) { return units(codec, config).into_iter().find(|u| u.0 == kind).map(|u| u.1); }
        parameter_sets(codec, config).into_iter().find(|n| !n.is_empty() && kind == if codec == Codec::H264 { n[0] & 31 } else { n[0] >> 1 & 63 })
    };
    match codec {
        Codec::Aac => None,
        Codec::H264 => avc_sps(headers(7)?),
        Codec::Hevc => hevc_sps(headers(33)?).map(|h| h.0),
        Codec::Av1 => {
            let body = if config.first() == Some(&0x81) { config.get(4..)? } else { config };
            obus(body).find(|o| o.0 == 1).and_then(|o| av1_header(o.2)).map(|h| h.0)
        }
    }
}

/// Raw bytes of a unit without the 3s that keep start codes out of it.
fn unescape(n: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(n.len());
    let mut zeros = 0;
    for &b in n {
        if zeros >= 2 && b == 3 { zeros = 0; continue; }
        zeros = if b == 0 { zeros + 1 } else { 0 };
        out.push(b);
    }
    out
}

pub fn avc_sps(nal: &[u8]) -> Option<Sequence> {
    let raw = unescape(nal);
    let profile = *raw.get(1)?;
    let mut b = Bits { data: &raw, at: 32 };
    b.ue()?;
    let (mut chroma, mut depth, mut separate) = (1, 8, false);
    if matches!(profile, 100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135) {
        chroma = b.ue()?;
        if chroma == 3 { separate = b.flag()?; }
        depth = b.ue()?.min(8) + 8;
        b.ue()?;
        b.flag()?;
        if b.flag()? {
            for i in 0..if chroma == 3 { 12 } else { 8 } {
                if !b.flag()? { continue; }
                let (mut last, mut next) = (8i32, 8i32);
                for _ in 0..if i < 6 { 16 } else { 64 } {
                    if next != 0 { next = last.wrapping_add(b.se()?) & 255; }
                    if next != 0 { last = next; }
                }
            }
        }
    }
    b.ue()?;
    match b.ue()? {
        0 => { b.ue()?; }
        1 => {
            b.flag()?;
            (b.se()?, b.se()?);
            for _ in 0..b.ue()?.min(256) { b.se()?; }
        }
        _ => {}
    }
    b.ue()?;
    b.flag()?;
    let (w, h) = (b.ue()?.checked_add(1)?.checked_mul(16)?, b.ue()?.checked_add(1)?.checked_mul(16)?);
    let frames_only = b.flag()?;
    if !frames_only { b.flag()?; }
    b.flag()?;
    let h = if frames_only { h } else { h.checked_mul(2)? };
    let (mut cw, mut ch) = (0, 0);
    if b.flag()? {
        let (l, r, t, d) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        let array = if separate { 0 } else { chroma };
        let (ux, uy) = (if matches!(array, 1 | 2) { 2 } else { 1 }, if array == 1 { 2 } else { 1 } * if frames_only { 1 } else { 2 });
        (cw, ch) = (l.checked_add(r)?.checked_mul(ux)?, t.checked_add(d)?.checked_mul(uy)?);
    }
    Some(Sequence { width: w.checked_sub(cw)?, height: h.checked_sub(ch)?, chroma: chroma.min(3) as u8, depth: depth as u8, transfer: 2 })
}
fn avcc(data: &[u8]) -> Option<Vec<u8>> {
    let all = units(Codec::H264, data);
    let of = |k: u8| -> Vec<&[u8]> { distinct(all.iter().filter(|u| u.0 == k).map(|u| u.1)) };
    let (sps, pps) = (of(7), of(8));
    let first = *sps.first()?;
    if pps.is_empty() || first.len() < 4 { return None; }
    let mut c = vec![1, first[1], first[2], first[3], 0xff, 0xe0 | sps.len().min(31) as u8];
    let put = |c: &mut Vec<u8>, n: &[u8]| { c.extend_from_slice(&(n.len() as u16).to_be_bytes()); c.extend_from_slice(n); };
    sps.iter().take(31).for_each(|n| put(&mut c, n));
    c.push(pps.len().min(255) as u8);
    pps.iter().take(255).for_each(|n| put(&mut c, n));
    if matches!(first[1], 100 | 110 | 122 | 144 | 244) {
        let s = avc_sps(first)?;
        c.extend_from_slice(&[0xfc | s.chroma & 3, 0xf8 | (s.depth - 8) & 7, 0xf8 | (s.depth - 8) & 7, 0]);
    }
    Some(c)
}
fn distinct<'a>(units: impl Iterator<Item = &'a [u8]>) -> Vec<&'a [u8]> {
    let mut v: Vec<&[u8]> = vec![];
    for u in units { if !v.contains(&u) && u.len() <= u16::MAX as usize { v.push(u); } }
    v
}

/// The pictures, the 12 bytes of its general profile and level, and its layers and nesting as hvcC writes them.
fn hevc_sps(nal: &[u8]) -> Option<(Sequence, [u8; 12], u8)> {
    let raw = unescape(nal);
    let mut b = Bits { data: &raw, at: 20 };
    let sub = b.get(3)?;
    let nested = b.get(1)?;
    let general: [u8; 12] = raw.get(3..15)?.try_into().ok()?;
    b.skip(96)?;
    let present: Vec<(bool, bool)> = (0..sub).map(|_| Some((b.flag()?, b.flag()?))).collect::<Option<_>>()?;
    if sub > 0 { b.skip(2 * (8 - sub as usize))?; }
    for (profile, level) in present { b.skip(if profile { 88 } else { 0 } + if level { 8 } else { 0 })?; }
    b.ue()?;
    let chroma = b.ue()?;
    let separate = chroma == 3 && b.flag()?;
    let (mut w, mut h) = (b.ue()?, b.ue()?);
    if b.flag()? {
        let (l, r, t, d) = (b.ue()?, b.ue()?, b.ue()?, b.ue()?);
        let (ux, uy) = (if matches!(chroma, 1 | 2) && !separate { 2 } else { 1 }, if chroma == 1 { 2 } else { 1 });
        w = w.checked_sub(l.checked_add(r)?.checked_mul(ux)?)?;
        h = h.checked_sub(t.checked_add(d)?.checked_mul(uy)?)?;
    }
    let depth = b.ue()?.min(8) + 8;
    Some((Sequence { width: w, height: h, chroma: chroma.min(3) as u8, depth: depth as u8, transfer: 2 }, general, ((sub + 1) << 3 | nested << 2) as u8))
}
fn hvcc(data: &[u8]) -> Option<Vec<u8>> {
    let all = units(Codec::Hevc, data);
    let of = |k: u8| -> Vec<&[u8]> { distinct(all.iter().filter(|u| u.0 == k).map(|u| u.1)) };
    let sets = [(32u8, of(32)), (33, of(33)), (34, of(34))];
    if sets.iter().any(|s| s.1.is_empty()) { return None; }
    let (s, general, layers) = hevc_sps(sets[1].1[0])?;
    let mut c = vec![1];
    c.extend_from_slice(&general);
    c.extend_from_slice(&[0xf0, 0, 0xfc, 0xfc | s.chroma, 0xf8 | (s.depth - 8) & 7, 0xf8 | (s.depth - 8) & 7, 0, 0, layers | 3, sets.len() as u8]);
    for (kind, units) in &sets {
        c.push(0x80 | kind);
        c.extend_from_slice(&(units.len() as u16).to_be_bytes());
        for n in units { c.extend_from_slice(&(n.len() as u16).to_be_bytes()); c.extend_from_slice(n); }
    }
    Some(c)
}

/// The pictures and av1C's second and third bytes.
fn av1_header(payload: &[u8]) -> Option<(Sequence, [u8; 2])> {
    let mut b = Bits { data: payload, at: 0 };
    let profile = b.get(3)?;
    b.flag()?;
    let reduced = b.flag()?;
    let (mut level, mut tier) = (0, 0);
    if reduced {
        level = b.get(5)?;
    } else {
        let mut delay = None;
        if b.flag()? {
            b.skip(64)?;
            if b.flag()? { b.ue()?; }
            if b.flag()? { delay = Some(b.get(5)? + 1); b.skip(42)?; }
        }
        let display = b.flag()?;
        for i in 0..=b.get(5)? {
            b.skip(12)?;
            let l = b.get(5)?;
            let t = if l > 7 { b.get(1)? } else { 0 };
            if i == 0 { (level, tier) = (l, t); }
            if let Some(n) = delay && b.flag()? { b.skip(2 * n as usize + 1)?; }
            if display && b.flag()? { b.skip(4)?; }
        }
    }
    let (wb, hb) = (b.get(4)? + 1, b.get(4)? + 1);
    let (w, h) = (b.get(wb)? + 1, b.get(hb)? + 1);
    if !reduced && b.flag()? { b.skip(7)?; }
    b.skip(3)?;
    if !reduced {
        b.skip(4)?;
        let order = b.flag()?;
        if order { b.skip(2)?; }
        let tools = if b.flag()? { 2 } else { b.get(1)? };
        if tools > 0 && !b.flag()? { b.skip(1)?; }
        if order { b.skip(3)?; }
    }
    b.skip(3)?;
    let high = b.get(1)?;
    let twelve = if profile == 2 && high == 1 { b.get(1)? } else { 0 };
    let mono = if profile == 1 { 0 } else { b.get(1)? };
    let (p, t, m) = if b.flag()? { (b.get(8)?, b.get(8)?, b.get(8)?) } else { (2, 2, 2) };
    let (mut x, mut y, mut place) = (1, 1, 0);
    if mono == 1 { b.skip(1)?; }
    else if (p, t, m) == (1, 13, 0) { (x, y) = (0, 0); }
    else {
        b.skip(1)?;
        match profile {
            0 => {}
            1 => (x, y) = (0, 0),
            _ if twelve == 1 => { x = b.get(1)?; y = if x == 1 { b.get(1)? } else { 0 }; }
            _ => y = 0,
        }
        if x == 1 && y == 1 { place = b.get(2)?; }
    }
    let depth = if twelve == 1 { 12 } else if high == 1 { 10 } else { 8 };
    let chroma = match (mono, x, y) { (1, ..) => 0, (_, 1, 1) => 1, (_, 1, _) => 2, _ => 3 };
    Some((Sequence { width: w, height: h, chroma, depth, transfer: t as u8 },
        [(profile << 5 | level) as u8, (tier << 7 | high << 6 | twelve << 5 | mono << 4 | x << 3 | y << 2 | place) as u8]))
}
fn av1c(data: &[u8]) -> Option<Vec<u8>> {
    let (_, whole, payload) = obus(data).find(|o| o.0 == 1)?;
    let (_, [a, b]) = av1_header(payload)?;
    let mut c = vec![0x81, a, b, 0];
    if whole[0] & 2 != 0 { c.extend_from_slice(whole) } else { sized_obu(&mut c, whole, payload) }
    Some(c)
}

const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
/// AAC-LC's AudioSpecificConfig.
pub fn aac_config(rate: u32, channels: u16) -> Vec<u8> {
    let channels = if channels == 8 { 7 } else { channels as u32 & 15 };
    match RATES.iter().position(|&r| r == rate) {
        Some(i) => ((2 << 11 | (i as u32) << 7 | channels << 3) as u16).to_be_bytes().to_vec(),
        None => (((2u64 << 35) | (15u64 << 31) | ((rate as u64 & 0xff_ffff) << 7) | (channels as u64) << 3) << 24).to_be_bytes()[..5].to_vec(),
    }
}
/// The rate and channels an AudioSpecificConfig says (HE-AAC's outer rate; 0 channels: it does not say).
pub fn aac_sequence(config: &[u8]) -> Option<(u32, u16)> {
    let mut b = Bits { data: config, at: 0 };
    let kind = |b: &mut Bits| Some(match b.get(5)? { 31 => 32 + b.get(6)?, k => k });
    let rate = |b: &mut Bits| match b.get(4)? { 15 => b.get(24), i => RATES.get(i as usize).copied() };
    let object = kind(&mut b)?;
    let mut hz = rate(&mut b)?;
    let channels = match b.get(4)? { 7 => 8, c => c as u16 };
    if matches!(object, 5 | 29) { hz = rate(&mut b)?; }
    Some((hz, if object == 29 { 2 } else { channels }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_are_found_and_repacked() {
        let s = [0, 0, 0, 1, 9, 16, 0, 0, 1, 0x67, 1, 0, 0, 3, 1, 0, 0, 0, 1, 0x65, 7, 7, 0, 0];
        let n: Vec<_> = annexb(&s).collect();
        assert_eq!(n, [&[9u8, 16][..], &[0x67, 1, 0, 0, 3, 1], &[0x65, 7, 7]]);
        let sample = to_sample(Codec::H264, &s);
        assert_eq!(sample, [0, 0, 0, 6, 0x67, 1, 0, 0, 3, 1, 0, 0, 0, 3, 0x65, 7, 7]);
        assert!(is_key(Codec::H264, &sample) && is_key(Codec::H264, &s));
        assert_eq!(to_annexb(Codec::H264, &[], &sample, false).len(), sample.len());
        assert_eq!(lengths(&[0, 0, 0, 9, 1]).count(), 0);
    }
    #[test]
    fn aac() {
        assert_eq!(aac_config(48000, 2), [0x11, 0x90]);
        assert_eq!(aac_sequence(&[0x11, 0x90]), Some((48000, 2)));
        assert_eq!(aac_sequence(&aac_config(50000, 1)), Some((50000, 1)));
        assert_eq!(aac_sequence(&[]), None);
    }
    #[test]
    fn nonsense_never_panics() {
        let mut x = 1u64;
        for len in 0..600 {
            let d: Vec<u8> = (0..len % 90).map(|_| { x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); (x >> 60) as u8 * if x >> 40 & 3 == 0 { 17 } else { 1 } }).collect();
            for c in [Codec::H264, Codec::Hevc, Codec::Av1, Codec::Aac] {
                let _ = (config(c, &d), sequence(c, &d), is_key(c, &d), to_sample(c, &d), parameter_sets(c, &d));
            }
            let _ = (avc_sps(&d), hevc_sps(&d), av1_header(&d), aac_sequence(&d));
        }
    }
}
