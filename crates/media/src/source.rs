//! What every reader of files shares: Media Foundation's source reader, opened by path, and exact seeking over it.
use std::ffi::c_void;
use std::fs::File;
use std::io::BufReader;
use std::os::windows::fs::FileExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use crate::mft::{self, Free, unpair};
use rune_core::mp4::Demuxer;
use rune_core::packet::{SECOND, Ticks};
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;
use windows::core::{GUID, HRESULT, Interface, PCWSTR, Ref, Result, implement, w};

pub const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// A reader with no stream chosen.
pub fn open(path: &Path, attributes: &IMFAttributes) -> Result<IMFSourceReader> {
    let wide = rune_win::wide(path);
    unsafe {
        // As a file, not an address: '#' and '%' in a name mean nothing here.
        let r = MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE, PCWSTR(wide.as_ptr())).and_then(|f| MFCreateSourceReaderFromByteStream(&f, attributes))
            .or_else(|_| MFCreateSourceReaderFromURL(PCWSTR(wide.as_ptr()), attributes))?;
        r.SetStreamSelection(ALL, false)?;
        Ok(r)
    }
}
/// A file as it is, but for its edit lists: Windows follows them from a file's start and forgets them after a jump, so an MP4
/// is read without them, and their work is done here (`Times`).
#[implement(IStream)]
struct Plain { file: File, len: u64, at: AtomicU64, edits: Vec<u64> }
impl ISequentialStream_Impl for Plain_Impl {
    fn Read(&self, to: *mut c_void, size: u32, done: *mut u32) -> HRESULT {
        if to.is_null() { return STG_E_INVALIDPOINTER; }
        let at = self.at.load(Relaxed);
        // SAFETY: the caller gives room for `size` bytes.
        let to = unsafe { std::slice::from_raw_parts_mut(to as *mut u8, size as usize) };
        let mut n = 0;
        while n < to.len() {
            match self.file.seek_read(&mut to[n..], at + n as u64) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return STG_E_READFAULT,
            }
        }
        for &e in &self.edits {
            for (i, b) in b"free".iter().enumerate() {
                if let Some(i) = (e + i as u64).checked_sub(at).filter(|&i| i < n as u64) { to[i as usize] = *b; }
            }
        }
        self.at.store(at + n as u64, Relaxed);
        if !done.is_null() { unsafe { *done = n as u32; } }
        if n < to.len() { S_FALSE } else { S_OK }
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT { STG_E_ACCESSDENIED }
}
impl IStream_Impl for Plain_Impl {
    fn Seek(&self, by: i64, from: STREAM_SEEK, at: *mut u64) -> Result<()> {
        let from = match from { STREAM_SEEK_SET => 0, STREAM_SEEK_CUR => self.at.load(Relaxed), STREAM_SEEK_END => self.len, _ => return Err(STG_E_INVALIDFUNCTION.into()) };
        let to = from.checked_add_signed(by).ok_or(STG_E_INVALIDFUNCTION)?;
        self.at.store(to, Relaxed);
        if !at.is_null() { unsafe { *at = to; } }
        Ok(())
    }
    fn Stat(&self, to: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if to.is_null() { return Err(STG_E_INVALIDPOINTER.into()); }
        unsafe { to.write(STATSTG { r#type: STGTY_STREAM.0 as u32, cbSize: self.len, ..Default::default() }); }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> { Err(STG_E_ACCESSDENIED.into()) }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> { Err(E_NOTIMPL.into()) }
    fn Commit(&self, _: &STGC) -> Result<()> { Ok(()) }
    fn Revert(&self) -> Result<()> { Err(STG_E_REVERTED.into()) }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> { Err(STG_E_INVALIDFUNCTION.into()) }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> { Err(STG_E_INVALIDFUNCTION.into()) }
    fn Clone(&self) -> Result<IStream> {
        Ok(Plain { file: self.file.try_clone().map_err(|_| E_FAIL)?, len: self.len, at: AtomicU64::new(self.at.load(Relaxed)), edits: self.edits.clone() }.into())
    }
}
/// When a file's pictures are shown, by its own index.
struct Times {
    /// The first picture's time (below 0: an edit list hides it) and the end of the last.
    first: Ticks,
    end: Ticks,
    keys: Vec<Ticks>,
    /// From the reader's times to these: learnt from the first picture, before any jump.
    shift: Option<Ticks>,
    said: bool,
}
impl Times {
    fn true_time(&mut self, time: Ticks, jumped: bool) -> Ticks {
        let shift = *self.shift.get_or_insert(self.first - time);
        let pts = time + shift;
        if !jumped { return pts; }
        // The first picture after a jump is a key picture.
        let near = |t: Ticks| { let i = self.keys.partition_point(|&k| k < t); self.keys[i.saturating_sub(1)..(i + 1).min(self.keys.len())].iter().map(|k| (k - t).abs()).min() };
        if near(pts).is_some_and(|d| d > SECOND / 500) && !std::mem::replace(&mut self.said, true) {
            rune_core::warn!("a jump landed on {pts}, where no key picture is (the reader says {time}, shift {shift})");
        }
        pts
    }
}
fn plain(path: &Path, attributes: &IMFAttributes) -> Option<(IMFSourceReader, Times, Ticks)> {
    let file = File::open(path).ok()?;
    let d = Demuxer::open(BufReader::new(file.try_clone().ok()?)).ok()?;
    let v = d.video()?;
    let first = (0..d.samples(v).len()).take(64).map(|i| d.pts(v, i)).min()?;
    let times = Times { first, end: d.range(v).1, keys: d.keyframes(), shift: None, said: false };
    let len = file.metadata().ok()?.len();
    let stream: IStream = Plain { file, len, at: AtomicU64::new(0), edits: d.edits().to_vec() }.into();
    let reader = unsafe {
        MFCreateMFByteStreamOnStream(&stream).and_then(|b| {
            b.cast::<IMFAttributes>()?.SetString(&MF_BYTESTREAM_CONTENT_TYPE, w!("video/mp4"))?;
            let r = MFCreateSourceReaderFromByteStream(&b, attributes)?;
            r.SetStreamSelection(ALL, false)?;
            Ok(r)
        })
    }.inspect_err(|e| rune_core::info!("an MP4 is read by Windows's own means: {e}")).ok()?;
    Some((reader, times, d.duration()))
}
pub fn duration(r: &IMFSourceReader) -> Ticks {
    unsafe { r.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION) }.ok().and_then(|v| u64::try_from(&v).ok()).map_or(0, |v| v.min(i64::MAX as u64) as i64)
}
pub fn go_to(r: &IMFSourceReader, t: Ticks) -> Result<()> { unsafe { r.SetCurrentPosition(&GUID::zeroed(), &t.max(0).into()) } }

/// One ReadSample.
pub enum Read { Sample(IMFSample, Ticks), Nothing, End }
/// `changed` is set when the stream's type is another from here on.
pub fn read(r: &IMFSourceReader, stream: u32, changed: &mut bool) -> Result<Read> {
    let (mut flags, mut time, mut sample) = (0, 0, None);
    unsafe { r.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?; }
    let has = |f: MF_SOURCE_READER_FLAG| flags & f.0 as u32 != 0;
    if has(MF_SOURCE_READERF_ERROR) { return Err(MF_E_INVALID_STREAM_DATA.into()); }
    if has(MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) { *changed = true; }
    Ok(match sample { Some(s) => Read::Sample(s, time), None if has(MF_SOURCE_READERF_ENDOFSTREAM) => Read::End, None => Read::Nothing })
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout { Nv12, P010, Bgrx }
/// The pictures of a file as the decoder gives them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub layout: Layout,
    /// The decoder's picture, padding included.
    pub coded: (u32, u32),
    /// What of it is shown, from the top left.
    pub shown: (u32, u32),
    pub stride: i32,
}

pub struct Picture { pub sample: Free<IMFSample>, pub pts: Ticks, pub duration: Ticks }
impl Clone for Picture { fn clone(&self) -> Self { Picture { sample: self.sample.clone(), ..*self } } }

/// A file's pictures one after another, with exact seeks.
pub struct Pictures {
    reader: Free<IMFSourceReader>,
    pub shape: Shape,
    pub fps: (u32, u32),
    pub rotation: u32,
    pub hdr: bool,
    pub duration: Ticks,
    /// Read already, given next.
    ready: Option<Picture>,
    /// Pictures before this one are only decoded.
    want: Option<Ticks>,
    /// Time of the last picture decoded; None after a jump.
    last: Option<Ticks>,
    times: Option<Times>,
    jumped: bool,
}
/// Times in files are rounded; a request this little early still means the picture.
const ROUNDING: Ticks = 2000;

impl Pictures {
    /// `common`: attributes for the reader. Asks for the decoder's own format first, then for one converted by Media Foundation.
    pub fn open(path: &Path, common: impl Fn() -> Result<IMFAttributes>, convert: (&GUID, Layout)) -> Result<Pictures> {
        let first = Self::with(path, &common()?, &[Layout::Nv12, Layout::P010]);
        match first {
            Err(e) if e.code() != MF_E_UNSUPPORTED_BYTESTREAM_TYPE => {
                let a = common()?;
                unsafe { a.SetUINT32(convert.0, 1)?; }
                Self::with(path, &a, &[convert.1])
            }
            r => r,
        }
    }
    fn with(path: &Path, attributes: &IMFAttributes, layouts: &[Layout]) -> Result<Pictures> {
        if let Some((r, times, length)) = plain(path, attributes) {
            match Self::of(r, Some(times), length, layouts) { Err(e) if e.code() == MF_E_UNSUPPORTED_BYTESTREAM_TYPE => {} r => return r }
        }
        let r = open(path, attributes)?;
        let length = duration(&r);
        Self::of(r, None, length, layouts)
    }
    fn of(r: IMFSourceReader, times: Option<Times>, duration: Ticks, layouts: &[Layout]) -> Result<Pictures> {
        unsafe {
            r.SetStreamSelection(VIDEO, true)?;
            let native = r.GetNativeMediaType(VIDEO, 0)?;
            let ten = matches!(native.GetUINT32(&MF_MT_VIDEO_PROFILE).ok().map(|p| (native.GetGUID(&MF_MT_SUBTYPE).unwrap_or_default(), p as i32)),
                Some((s, p)) if (s == MFVideoFormat_HEVC && p == eAVEncH265VProfile_Main_420_10.0) || (s == MFVideoFormat_AV1 && p == eAVEncAV1VProfile_Main_420_10.0));
            let transfer = |t: &IMFMediaType| t.GetUINT32(&MF_MT_TRANSFER_FUNCTION).unwrap_or(0) as i32;
            let mut hdr = transfer(&native) == MFVideoTransFunc_2084.0;
            let mut order = layouts.to_vec();
            if ten || hdr { order.reverse(); }
            let mut last = MF_E_INVALIDMEDIATYPE.into();
            let mut set = false;
            for l in order {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                t.SetGUID(&MF_MT_SUBTYPE, match l { Layout::Nv12 => &MFVideoFormat_NV12, Layout::P010 => &MFVideoFormat_P010, Layout::Bgrx => &MFVideoFormat_RGB32 })?;
                match r.SetCurrentMediaType(VIDEO, None, &t) { Ok(()) => { set = true; break; } Err(e) => last = e }
            }
            if !set { return Err(last); }
            roomy(&r);
            let shape = shape(&r)?;
            let current = r.GetCurrentMediaType(VIDEO)?;
            hdr |= transfer(&current) == MFVideoTransFunc_2084.0;
            let fps = [&current, &native].iter().find_map(|t| t.GetUINT64(&MF_MT_FRAME_RATE).ok().map(unpair).filter(|f| f.0 > 0 && f.1 > 0)).unwrap_or((30, 1));
            let rotation = native.GetUINT32(&MF_MT_VIDEO_ROTATION).unwrap_or(0) % 360 / 90 * 90;
            Ok(Pictures { duration, reader: Free(r), times, jumped: false, shape, fps, rotation, hdr: hdr && shape.layout == Layout::P010, ready: None,
                // What an edit list hides before the start is decoded, not shown.
                want: Some(0), last: None })
        }
    }
    /// The next picture `next` gives is the one shown at `t`.
    pub fn seek(&mut self, t: Ticks) -> Result<()> {
        let t = t.max(0);
        // A little ahead: decoding on is faster than starting at a key picture again.
        let near = self.last.is_some_and(|l| l <= t && t - l < SECOND);
        let held = self.ready.as_ref().is_some_and(|r| r.pts > t + ROUNDING);
        if !near || held { self.jump(t)?; }
        self.want = Some(t);
        Ok(())
    }
    /// Reads the first picture now; `next` gives it.
    pub fn first(&mut self) -> Result<()> { if self.ready.is_none() { self.ready = self.decode()?; } Ok(()) }
    fn jump(&mut self, t: Ticks) -> Result<()> {
        // The first picture says how the reader counts.
        if self.times.as_ref().is_some_and(|t| t.shift.is_none()) { self.decode()?; }
        (self.ready, self.last, self.jumped) = (None, None, true);
        // By the reader's count a trimmed clip is longer than it says, and it refuses to go behind the end it says: from a
        // little before there, `next` decodes on to the picture wanted.
        let most = (duration(&self.reader) - SECOND / 10).max(0);
        let to = t - self.times.as_ref().and_then(|t| t.shift).unwrap_or(0);
        let to = if self.times.is_some() && most > 0 { to.min(most) } else { to };
        go_to(&self.reader, to).or_else(|e| if e.code() == MF_E_INVALID_POSITION && to > 0 { go_to(&self.reader, (to - 2 * SECOND).max(0)) } else { Err(e) })
    }
    /// The key picture at or before `t`.
    pub fn near(&mut self, t: Ticks) -> Result<Option<Picture>> {
        self.jump(t)?;
        self.want = None;
        self.decode()
    }
    pub fn next(&mut self) -> Result<Option<Picture>> {
        let Some(want) = self.want.take() else { return match self.ready.take() { Some(p) => Ok(Some(p)), None => self.decode() }; };
        let mut before: Option<Picture> = None;
        let mut back = SECOND;
        loop {
            let Some(p) = (match self.ready.take() { Some(p) => Some(p), None => self.decode()? }) else { return Ok(before); };
            if p.pts > want + ROUNDING {
                if let Some(b) = before { self.ready = Some(p); return Ok(Some(b)); }
                // The file went to a key picture after `want`: from further back, or it is the first there is.
                if want == 0 || back > 16 * SECOND { return Ok(Some(p)); }
                self.jump(want - back)?;
                back *= 4;
                continue;
            }
            if p.pts + p.duration > want + ROUNDING { return Ok(Some(p)); }
            before = Some(p);
        }
    }
    fn decode(&mut self) -> Result<Option<Picture>> {
        loop {
            let mut changed = false;
            let read = read(&self.reader, VIDEO, &mut changed)?;
            if changed { self.shape = shape(&self.reader)?; }
            match read {
                Read::Sample(sample, pts) => {
                    let usual = SECOND * self.fps.1 as i64 / self.fps.0 as i64;
                    let duration = unsafe { sample.GetSampleDuration() }.ok().filter(|&d| d > 0).unwrap_or(usual);
                    let jumped = std::mem::take(&mut self.jumped);
                    let pts = match &mut self.times { Some(t) => t.true_time(pts, jumped), None => pts };
                    // What an edit list hides behind the end.
                    if self.times.as_ref().is_some_and(|t| pts + ROUNDING >= t.end) { self.last = None; return Ok(None); }
                    self.last = Some(pts);
                    return Ok(Some(Picture { sample: Free(sample), pts, duration }));
                }
                Read::Nothing => {}
                Read::End => { self.last = None; return Ok(None); }
            }
        }
    }
}

/// Asks the decoder for textures enough that some pictures can be kept: one that has given all of its own away stands still.
fn roomy(r: &IMFSourceReader) {
    use windows::core::Interface;
    let Ok(x) = r.cast::<IMFSourceReaderEx>() else { return };
    for i in 0..4 {
        let (mut kind, mut t) = (GUID::zeroed(), None);
        if unsafe { x.GetTransformForStream(VIDEO, i, Some(&mut kind), &mut t) }.is_err() { return; }
        if let Some(t) = t && kind == MFT_CATEGORY_VIDEO_DECODER && let Ok(a) = unsafe { t.GetOutputStreamAttributes(0) } {
            unsafe { let _ = a.SetUINT32(&MF_SA_MINIMUM_OUTPUT_SAMPLE_COUNT, crate::reader::KEPT as u32); }
        }
    }
}

fn shape(r: &IMFSourceReader) -> Result<Shape> {
    unsafe {
        let t = r.GetCurrentMediaType(VIDEO)?;
        let s = t.GetGUID(&MF_MT_SUBTYPE)?;
        let layout = if s == MFVideoFormat_P010 { Layout::P010 } else if s == MFVideoFormat_NV12 { Layout::Nv12 } else { Layout::Bgrx };
        let coded = unpair(t.GetUINT64(&MF_MT_FRAME_SIZE)?);
        if coded.0 == 0 || coded.1 == 0 || coded.0 > 16384 || coded.1 > 16384 { return Err(MF_E_INVALIDMEDIATYPE.into()); }
        // MFVideoArea: two offsets of four bytes, then the size.
        let area = mft::blob(&t, &MF_MT_MINIMUM_DISPLAY_APERTURE).and_then(|b| {
            let n = |at: usize| Some(i32::from_le_bytes(*b.get(at..at + 4)?.first_chunk()?));
            Some((n(8)?, n(12)?))
        });
        let shown = match area { Some((w, h)) if w > 0 && h > 0 && w as u32 <= coded.0 && h as u32 <= coded.1 => (w as u32, h as u32), _ => coded };
        let usual = coded.0 as i32 * match layout { Layout::Nv12 => 1, Layout::P010 => 2, Layout::Bgrx => 4 };
        let stride = t.GetUINT32(&MF_MT_DEFAULT_STRIDE).map_or(usual, |s| s as i32);
        Ok(Shape { layout, coded, shown, stride: if stride == 0 { usual } else { stride } })
    }
}

/// A decoded picture's memory: its bytes from the first byte in memory, the distance between rows, and whether the last row is first.
pub fn with_picture<R>(sample: &IMFSample, shape: &Shape, f: impl FnOnce(&[u8], usize, bool) -> R) -> Result<R> {
    use windows::core::Interface;
    let rows = shape.coded.1 as usize * if shape.layout == Layout::Bgrx { 2 } else { 3 } / 2;
    let bad = || windows::core::Error::from(MF_E_INVALID_STREAM_DATA);
    unsafe {
        let buffer = if sample.GetBufferCount()? == 1 { sample.GetBufferByIndex(0)? } else { sample.ConvertToContiguousBuffer()? };
        if let Ok(b) = buffer.cast::<IMF2DBuffer2>() {
            let (mut first, mut pitch, mut start, mut len) = (std::ptr::null_mut(), 0, std::ptr::null_mut(), 0);
            if b.Lock2DSize(MF2DBuffer_LockFlags_Read, &mut first, &mut pitch, &mut start, &mut len).is_ok() {
                let stride = pitch.unsigned_abs() as usize;
                // Top row first: rows run down from `first`; upside down: `first` is the top, the last in memory.
                let from = if pitch >= 0 { first } else { start };
                let room = (len as usize).saturating_sub(from.offset_from(start).max(0) as usize);
                let ok = !from.is_null() && stride > 0 && room >= stride * (rows - 1);
                let r = ok.then(|| f(std::slice::from_raw_parts(from, room.min(stride * rows)), stride, pitch < 0));
                b.Unlock2D()?;
                return r.ok_or_else(bad);
            }
        }
        let stride = shape.stride.unsigned_abs() as usize;
        mft::with_bytes(&buffer, |b| (stride > 0 && b.len() >= stride * (rows - 1)).then(|| f(&b[..b.len().min(stride * rows)], stride, shape.stride < 0)))?.ok_or_else(bad)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_plain_file_hides_only_its_edit_lists() {
        rune_win::com(true);
        crate::startup().unwrap();
        let path = std::env::temp_dir().join(format!("rune-plain-{}.bin", std::process::id()));
        let bytes: Vec<u8> = (0..200_000u32).map(|i| (i * 7 % 251) as u8).collect();
        std::fs::write(&path, &bytes).unwrap();
        // One of them lies across two reads.
        let edits = vec![10, 4094, 150_000];
        let mut want = bytes.clone();
        for &e in &edits { want[e as usize..e as usize + 4].copy_from_slice(b"free"); }
        let stream: IStream = Plain { file: File::open(&path).unwrap(), len: bytes.len() as u64, at: AtomicU64::new(0), edits }.into();
        unsafe {
            let b = MFCreateMFByteStreamOnStream(&stream).unwrap();
            assert_eq!(b.GetLength().unwrap(), bytes.len() as u64);
            for at in [0u64, 100_001] {
                b.SetCurrentPosition(at).unwrap();
                let mut all = vec![];
                loop {
                    let mut part = [0u8; 4096];
                    let mut n = 0;
                    b.Read(&mut part, &mut n).unwrap();
                    if n == 0 { break; }
                    all.extend_from_slice(&part[..n as usize]);
                }
                assert!(all == want[at as usize..]);
            }
        }
        let _ = std::fs::remove_file(path);
    }
}
