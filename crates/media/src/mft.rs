//! Small helpers over Media Foundation's attributes, types, samples and encoder lists.
use crate::Gpu;
use rune_core::packet::Codec;
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG, E_NOINTERFACE};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoTaskMemFree, IAgileObject};
use windows::Win32::System::Variant::*;
use windows::core::{GUID, Interface, PWSTR, Result};

/// A Media Foundation object used from another thread than its maker's: they are all free-threaded, the bindings only do not say so.
#[derive(Clone)]
pub struct Free<T>(pub T);
unsafe impl<T> Send for Free<T> {}
unsafe impl<T> Sync for Free<T> {}
impl<T> std::ops::Deref for Free<T> { type Target = T; fn deref(&self) -> &T { &self.0 } }

/// Two 32-bit halves in one attribute (sizes and ratios).
pub fn pair(a: u32, b: u32) -> u64 { (a as u64) << 32 | b as u64 }
pub fn unpair(v: u64) -> (u32, u32) { ((v >> 32) as u32, v as u32) }

pub fn subtype(codec: Codec) -> GUID {
    match codec { Codec::H264 => MFVideoFormat_H264, Codec::Hevc => MFVideoFormat_HEVC, Codec::Av1 => MFVideoFormat_AV1, Codec::Aac => MFAudioFormat_AAC }
}
pub fn attributes(n: u32) -> Result<IMFAttributes> {
    let mut a = None;
    unsafe { MFCreateAttributes(&mut a, n)?; }
    a.ok_or_else(|| E_FAIL.into())
}
pub fn text(a: &IMFAttributes, key: &GUID) -> Option<String> {
    let (mut p, mut n) = (PWSTR::null(), 0);
    unsafe {
        a.GetAllocatedString(key, &mut p, &mut n).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as _));
        s
    }
}
pub fn blob(a: &IMFAttributes, key: &GUID) -> Option<Vec<u8>> {
    unsafe {
        let mut b = vec![0; a.GetBlobSize(key).ok()? as usize];
        a.GetBlob(key, &mut b, None).ok()?;
        Some(b)
    }
}

/// A video type with everything both sides of an encoder agree on: size, rate, square pixels, and how colours are stored.
pub fn video_type(subtype: &GUID, width: u32, height: u32, fps: (u32, u32), hdr: bool) -> Result<IMFMediaType> {
    unsafe {
        let t = MFCreateMediaType()?;
        t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
        t.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
        t.SetUINT64(&MF_MT_FRAME_RATE, pair(fps.0, fps.1))?;
        t.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
        t.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        let (primaries, transfer, matrix) = if hdr { (MFVideoPrimaries_BT2020.0, MFVideoTransFunc_2084.0, MFVideoTransferMatrix_BT2020_10.0) }
            else { (MFVideoPrimaries_BT709.0, MFVideoTransFunc_709.0, MFVideoTransferMatrix_BT709.0) };
        t.SetUINT32(&MF_MT_VIDEO_PRIMARIES, primaries as u32)?;
        t.SetUINT32(&MF_MT_TRANSFER_FUNCTION, transfer as u32)?;
        t.SetUINT32(&MF_MT_YUV_MATRIX, matrix as u32)?;
        t.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32)?;
        Ok(t)
    }
}

/// The encoders for `codec`, best first: the hardware ones of `gpu`'s own adapter, or the CPU's.
pub fn encoders(gpu: &Gpu, codec: Codec, software: bool) -> Vec<IMFActivate> {
    let output = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype(codec) };
    let (mut list, mut n) = (std::ptr::null_mut(), 0);
    let found = unsafe {
        if software {
            MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER, None, Some(&output), &mut list, &mut n)
        } else {
            attributes(1).and_then(|a| {
                let luid = [gpu.luid.LowPart.to_le_bytes(), gpu.luid.HighPart.to_le_bytes()].concat();
                a.SetBlob(&MFT_ENUM_ADAPTER_LUID, &luid)?;
                MFTEnum2(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, None, Some(&output), &a, &mut list, &mut n)
            })
        }
    };
    let mut all = unsafe { take_list(list, n) };
    if let Err(e) = &found { rune_core::warn!("encoder: the list for {codec:?} failed: {e}"); }
    if software { return all; }
    if all.is_empty() {
        // A driver that does not name its adapter: the whole PC's list, the card's own maker only.
        let (mut list, mut n) = (std::ptr::null_mut(), 0);
        all = unsafe {
            let _ = MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER, None, Some(&output), &mut list, &mut n);
            take_list(list, n)
        };
        all.retain(|a| vendor(a) == Some(gpu.vendor));
    }
    // Drivers name their maker ("VEN_10DE"): another card's encoder cannot read this one's textures.
    let rank = |a: &IMFActivate| match vendor(a) { Some(v) if v == gpu.vendor => 0, None => 1, Some(_) => 2 };
    all.retain(|a| rank(a) < 2);
    all.sort_by_key(rank);
    all
}
/// Every hardware encoder or decoder and every program one Windows knows for `codec`, by name: for the self-test's report.
pub fn known(codec: Codec, decoders: bool) -> Vec<String> {
    let kind = MFT_REGISTER_TYPE_INFO { guidMajorType: MFMediaType_Video, guidSubtype: subtype(codec) };
    let flags = MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_ASYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER;
    let (mut list, mut n) = (std::ptr::null_mut(), 0);
    let all = unsafe {
        let _ = if decoders { MFTEnumEx(MFT_CATEGORY_VIDEO_DECODER, flags, Some(&kind), None, &mut list, &mut n) } else { MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, flags, None, Some(&kind), &mut list, &mut n) };
        take_list(list, n)
    };
    all.iter().map(|a| text(a, &MFT_FRIENDLY_NAME_Attribute).unwrap_or_else(|| "nameless".into()) + &vendor(a).map(|v| format!(" ({v:04X})")).unwrap_or_default()).collect()
}
/// What Windows lacks to show a codec's pictures: HEVC and AV1 are extensions from its store, not on every PC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extension { pub codec: &'static str, /** Opens its page in the store. */ pub store: &'static str }
/// None: Windows can read it.
pub fn missing_extension(codec: Codec) -> Option<Extension> {
    let e = match codec {
        Codec::Hevc => Extension { codec: "HEVC", store: "ms-windows-store://pdp/?ProductId=9N4WGH0Z6VHQ" },
        Codec::Av1 => Extension { codec: "AV1", store: "ms-windows-store://pdp/?ProductId=9MVZQVXJBQ9V" },
        _ => return None,
    };
    known(codec, true).is_empty().then_some(e)
}
/// Takes over a list Media Foundation allocated.
pub unsafe fn take_list(list: *mut Option<IMFActivate>, n: u32) -> Vec<IMFActivate> {
    if list.is_null() { return vec![]; }
    unsafe {
        let all = (0..n as usize).filter_map(|i| std::ptr::read(list.add(i))).collect();
        CoTaskMemFree(Some(list as _));
        all
    }
}
pub fn vendor(a: &IMFAttributes) -> Option<u32> {
    let s = text(a, &MFT_ENUM_HARDWARE_VENDOR_ID_Attribute)?;
    let hex = s.to_ascii_uppercase();
    let hex = hex.split("VEN_").nth(1)?.get(..4)?;
    u32::from_str_radix(hex, 16).ok()
}
/// The encoder as people know it.
pub fn encoder_name(vendor: Option<u32>, friendly: &str, software: bool) -> String {
    match vendor {
        _ if software => "CPU".into(),
        Some(0x10DE) => "NVIDIA NVENC".into(),
        Some(0x1002 | 0x1022) => "AMD AMF".into(),
        Some(0x8086) => "Intel Quick Sync".into(),
        _ if friendly.is_empty() => "Media Foundation".into(),
        _ => friendly.into(),
    }
}

/// A whole number in a VARIANT (read here: Windows's own conversion would load another library for it).
pub fn number(v: &VARIANT) -> Option<u64> {
    unsafe {
        let n = &v.Anonymous.Anonymous.Anonymous;
        match v.vt() {
            VT_UI1 => Some(n.bVal as u64),
            VT_UI2 => Some(n.uiVal as u64),
            VT_UI4 | VT_UINT => Some(n.ulVal as u64),
            VT_I4 | VT_INT => u64::try_from(n.lVal).ok(),
            VT_UI8 => Some(n.ullVal),
            VT_I8 => u64::try_from(n.llVal).ok(),
            VT_BOOL => Some(n.boolVal.as_bool() as u64),
            _ => None,
        }
    }
}

/// An error's number, for a line in the log.
pub fn code(e: &windows::core::Error) -> String { format!("0x{:08X}", e.code().0) }
/// Says which call failed, and how.
pub fn told<T>(call: &str, r: Result<T>) -> Result<T> { r.inspect_err(|e| rune_core::info!("encoder: {call} failed: {e}")) }

/// Encoder properties. Which exist differs by maker, so each is a wish; what was refused is kept for one log line.
pub struct Props { api: Option<ICodecAPI>, refused: Vec<Refused> }
struct Refused { name: &'static str, key: GUID, value: VARIANT, why: windows::core::Error }
impl Props {
    pub fn of(mft: &IMFTransform) -> Props { Props { api: mft.cast().ok(), refused: vec![] } }
    pub fn set(&mut self, name: &'static str, key: &GUID, value: impl Into<VARIANT>) -> bool {
        let value = value.into();
        self.refused.retain(|r| r.name != name);
        let done = match &self.api { Some(a) => unsafe { a.SetValue(key, &value) }, None => Err(E_NOINTERFACE.into()) };
        done.map_err(|why| self.refused.push(Refused { name, key: *key, value, why })).is_ok()
    }
    /// Asks once more for what was refused: some encoders know a property only once their types are set.
    pub fn again(&mut self) { for r in std::mem::take(&mut self.refused) { self.set(r.name, &r.key, r.value); } }
    pub fn takes(&self, name: &str) -> bool { self.api.is_some() && self.refused.iter().all(|r| r.name != name) }
    /// "GOPSize (0x80004001)": what it does not take.
    pub fn refused(&self) -> Vec<String> { self.refused.iter().map(|r| format!("{} ({})", r.name, code(&r.why))).collect() }
    /// What a property is now, when the encoder says.
    pub fn get(&self, key: &GUID) -> Option<u32> { unsafe { self.api.as_ref()?.GetValue(key).ok() }.and_then(|v| number(&v)).map(|v| v.min(u32::MAX as u64) as u32) }
    /// The highest value a property takes, when the encoder says.
    pub fn highest(&self, key: &GUID) -> Option<u64> {
        let (mut low, mut high, mut step) = (VARIANT::default(), VARIANT::default(), VARIANT::default());
        unsafe { self.api.as_ref()?.GetParameterRange(key, &mut low, &mut high, &mut step).ok()?; }
        // A QP may come as three packed into one number, all the same.
        number(&high).map(|v| if v > u32::MAX as u64 { v & 0xFFFF } else { v }).filter(|&v| v > 0)
    }
}

/// Lives in a sample: what it holds is let go when the last reader of the sample is done.
#[windows::core::implement(IAgileObject)]
pub struct Hold(#[allow(dead_code)] pub crate::Picture);
impl windows::Win32::System::Com::IAgileObject_Impl for Hold_Impl {}
/// Where a sample keeps its `Hold`.
pub const HELD: GUID = GUID::from_u128(0x6b2f7d0e_3c51_4b7e_9d0a_51c4a1f0e7b3);

/// A buffer's bytes while they are locked.
pub fn with_bytes<R>(buffer: &IMFMediaBuffer, f: impl FnOnce(&[u8]) -> R) -> Result<R> {
    let (mut p, mut n) = (std::ptr::null_mut(), 0);
    unsafe {
        buffer.Lock(&mut p, None, Some(&mut n))?;
        let r = f(if p.is_null() { &[] } else { std::slice::from_raw_parts(p, n as usize) });
        buffer.Unlock()?;
        Ok(r)
    }
}
/// A new sample with `size` bytes that `fill` writes.
pub fn memory_sample(size: usize, fill: impl FnOnce(&mut [u8])) -> Result<IMFSample> {
    unsafe {
        let size32 = u32::try_from(size).map_err(|_| E_INVALIDARG)?;
        let buffer = MFCreateMemoryBuffer(size32)?;
        let mut p = std::ptr::null_mut();
        buffer.Lock(&mut p, None, None)?;
        fill(std::slice::from_raw_parts_mut(p, size));
        buffer.Unlock()?;
        buffer.SetCurrentLength(size32)?;
        let s = MFCreateSample()?;
        s.AddBuffer(&buffer)?;
        Ok(s)
    }
}
/// One ProcessOutput as it is. `size`: room to give when the transform brings no samples of its own.
pub fn output_once(mft: &IMFTransform, provides: bool, size: u32) -> Result<Option<IMFSample>> {
    let own = if provides { None } else {
        let s = unsafe { MFCreateSample()? };
        unsafe { s.AddBuffer(&MFCreateMemoryBuffer(size.max(1))?)?; }
        Some(s)
    };
    let mut out = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(own), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }];
    let mut status = 0;
    let done = unsafe { mft.ProcessOutput(0, &mut out, &mut status) };
    let [out] = out;
    let sample = std::mem::ManuallyDrop::into_inner(out.pSample);
    drop(std::mem::ManuallyDrop::into_inner(out.pEvents));
    match done {
        Ok(()) => Ok(sample),
        Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
        Err(e) => Err(e),
    }
}
/// The output type became more exact (sequence header, level): takes what the transform offers now.
pub fn accept_change(mft: &IMFTransform) -> Result<()> { unsafe { mft.SetOutputType(0, &mft.GetOutputAvailableType(0, 0)?, 0) } }
/// The next output of a synchronous transform. None: it wants more input.
pub fn output(mft: &IMFTransform, provides: bool, size: u32) -> Result<Option<IMFSample>> {
    for _ in 0..4 {
        match output_once(mft, provides, size) {
            Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => accept_change(mft)?,
            r => return r,
        }
    }
    Err(MF_E_TRANSFORM_STREAM_CHANGE.into())
}
