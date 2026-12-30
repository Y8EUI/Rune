use std::collections::VecDeque;
use std::sync::OnceLock;
use crate::mft::{self, Free};
use rune_core::bits;
use rune_core::packet::{Codec, Packet, SECOND, Ticks, TrackInfo, TrackKind};
use windows::Win32::Foundation::E_INVALIDARG;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::core::Result;

/// Samples in one AAC frame.
const BLOCK: usize = 1024;
/// What a decoder gives out before the first sample that went into this Windows's encoder. An AAC-LC block is whole only with
/// the next one's overlap (1024 frames), and an encoder may look further ahead: measured once, on a click sent through both.
fn priming() -> i64 {
    static FRAMES: OnceLock<i64> = OnceLock::new();
    *FRAMES.get_or_init(|| match measure() {
        Ok(Some(n)) => { rune_core::info!("AAC: the encoder's delay is {n} frames"); n }
        other => { rune_core::warn!("AAC: the encoder's delay could not be measured ({other:?}): 1024 frames"); 1024 }
    })
}
fn measure() -> Result<Option<i64>> {
    const RATE: u32 = 48_000;
    const CLICK: i64 = 6 * BLOCK as i64 + 300;
    let (encoder, provides, size) = encoder(RATE, 2, 192)?;
    let sound: Vec<i16> = (0..16 * BLOCK as i64).flat_map(|i| { let v = ((-((i - CLICK) as f64 / 6.0).powi(2)).exp() * 24_000.0) as i16; [v, v] }).collect();
    let mut packets = vec![];
    let mut pull = || -> Result<()> { while let Some(s) = mft::output(&encoder, provides, size)? { packets.push(mft::with_bytes(&unsafe { s.ConvertToContiguousBuffer()? }, |b| b.to_vec())?); } Ok(()) };
    for (i, b) in sound.chunks_exact(BLOCK * 2).enumerate() {
        unsafe { encoder.ProcessInput(0, &timed(b, ticks((i * BLOCK) as i64, RATE), RATE)?, 0)?; }
        pull()?;
    }
    unsafe { encoder.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?; encoder.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?; }
    pull()?;
    Ok(loudest(&packets, &bits::aac_config(RATE, 2), RATE)?.map(|at| ((at - CLICK) as f64 / 64.0).round() as i64 * 64).filter(|n| (0..=4096).contains(n)))
}
/// Where the loudest frame of a stream is, by the times of the packets it comes out of.
fn loudest(packets: &[Vec<u8>], config: &[u8], rate: u32) -> Result<Option<i64>> {
    let mut decoder = AacDecoder::new(config, rate, 2)?;
    let (mut most, mut at) = (1000, None);
    let mut look = |pcm: &[u8], time: Ticks| {
        let start = (time as i128 * rate as i128 + SECOND as i128 / 2) / SECOND as i128;
        for (i, f) in pcm.chunks_exact(4).enumerate() {
            let v = i16::from_le_bytes([f[0], f[1]]) as i32;
            if v > most { (most, at) = (v, Some(start as i64 + i as i64)); }
        }
    };
    for (i, p) in packets.iter().enumerate() { decoder.push(p, ticks((i * BLOCK) as i64, rate), &mut look)?; }
    decoder.finish(&mut look)?;
    Ok(at)
}
/// AAC-LC through Windows's own decoder: 16-bit samples of the stream's own rate and channels.
pub struct AacDecoder { mft: Free<IMFTransform>, provides: bool, size: u32, rate: u32, channels: u32 }
impl AacDecoder {
    /// `config`: the stream's AudioSpecificConfig.
    pub fn new(config: &[u8], rate: u32, channels: u32) -> Result<AacDecoder> {
        unsafe {
            let mft: IMFTransform = CoCreateInstance(&CMSAACDecMFT, None, CLSCTX_INPROC_SERVER)?;
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels)?;
            t.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
            t.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
            // HEAACWAVEINFO behind its WAVEFORMATEX: raw frames, the profile, no more; then the stream's own config.
            t.SetBlob(&MF_MT_USER_DATA, &[&[0, 0, 0x29, 0, 0, 0, 0, 0, 0, 0, 0, 0], config].concat())?;
            mft.SetInputType(0, &t, 0)?;
            let pcm = (0..16).map_while(|i| mft.GetOutputAvailableType(0, i).ok())
                .find(|t| t.GetGUID(&MF_MT_SUBTYPE) == Ok(MFAudioFormat_PCM) && t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS) == Ok(channels)).ok_or(MF_E_INVALIDMEDIATYPE)?;
            mft.SetOutputType(0, &pcm, 0)?;
            let info = mft.GetOutputStreamInfo(0)?;
            Ok(AacDecoder { mft: Free(mft), provides: info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0, size: info.cbSize.max(1 << 16), rate, channels })
        }
    }
    /// One raw frame; `out` gets samples and their time.
    pub fn push(&mut self, frame: &[u8], time: Ticks, out: &mut dyn FnMut(&[u8], Ticks)) -> Result<()> {
        if frame.is_empty() { return Ok(()); }
        let s = mft::memory_sample(frame.len(), |b| b.copy_from_slice(frame))?;
        unsafe {
            s.SetSampleTime(time)?;
            s.SetSampleDuration(ticks(BLOCK as i64, self.rate))?;
            self.mft.ProcessInput(0, &s, 0)?;
        }
        self.pull(out)
    }
    /// What it still holds.
    pub fn finish(&mut self, out: &mut dyn FnMut(&[u8], Ticks)) -> Result<()> {
        unsafe { self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?; self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?; }
        self.pull(out)
    }
    /// Forgets what came before (before a jump).
    pub fn flush(&mut self) -> Result<()> { unsafe { self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0)?; self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0) } }
    fn pull(&mut self, out: &mut dyn FnMut(&[u8], Ticks)) -> Result<()> {
        while let Some(s) = mft::output(&self.mft, self.provides, self.size)? {
            unsafe {
                // It may choose another format on the way: that is not what was asked for.
                let t = self.mft.GetOutputCurrentType(0)?;
                if t.GetGUID(&MF_MT_SUBTYPE)? != MFAudioFormat_PCM || t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? != self.channels || t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)? != self.rate {
                    return Err(MF_E_INVALIDMEDIATYPE.into());
                }
                let time = s.GetSampleTime()?;
                mft::with_bytes(&s.ConvertToContiguousBuffer()?, |b| out(b, time))?;
            }
        }
        Ok(())
    }
}
/// Windows's encoder for these numbers, ready; whether it brings its own samples, and else the room they need.
fn encoder(rate: u32, channels: u16, kbps: u32) -> Result<(Free<IMFTransform>, bool, u32)> {
    unsafe {
        let mft: IMFTransform = CoCreateInstance(&AACMFTEncoder, None, CLSCTX_INPROC_SERVER)?;
        let sound = |subtype| -> Result<IMFMediaType> {
            let t = MFCreateMediaType()?;
            t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
            t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
            t.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
            t.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, rate)?;
            t.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, channels as u32)?;
            Ok(t)
        };
        let output = sound(&MFAudioFormat_AAC)?;
        output.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kbps * 125)?;
        // Raw frames, AAC-LC level 2.
        output.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?;
        output.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29)?;
        let input = sound(&MFAudioFormat_PCM)?;
        input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, channels as u32 * 2)?;
        input.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, rate * channels as u32 * 2)?;
        mft.SetInputType(0, &input, 0)?;
        mft.SetOutputType(0, &output, 0)?;
        let info = mft.GetOutputStreamInfo(0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
        mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        Ok((Free(mft), info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 != 0, info.cbSize.max(8192)))
    }
}
/// One block for the encoder.
fn timed(samples: &[i16], at: Ticks, rate: u32) -> Result<IMFSample> {
    let s = mft::memory_sample(samples.len() * 2, |b| for (o, v) in b.chunks_exact_mut(2).zip(samples) { o.copy_from_slice(&v.to_le_bytes()); })?;
    unsafe { s.SetSampleTime(at)?; s.SetSampleDuration(ticks(BLOCK as i64, rate))?; }
    Ok(s)
}

/// AAC-LC through Windows's own encoder, on the caller's thread.
pub struct AacEncoder {
    mft: Free<IMFTransform>,
    out_size: u32,
    provides: bool,
    rate: u32,
    channels: usize,
    kbps: u32,
    track: u16,
    /// Less than a block waits here.
    waiting: Vec<i16>,
    /// Time of the first sample since the start or the last jump, and frames taken since.
    base: Option<Ticks>,
    frames: i64,
    /// Times of the blocks inside the encoder.
    inside: VecDeque<Ticks>,
    /// Where the next block after them would be: the last packets hold the end of the one before.
    tail: Ticks,
    priming: Ticks,
    /// How far the callers' times run ahead of the samples, smoothed: a sound card's clock is not Windows's.
    ahead: f64,
}
impl AacEncoder {
    /// `rate` 44100 or 48000, `channels` 1 or 2; `kbps` goes to the nearest of 96, 128, 160 and 192.
    pub fn new(rate: u32, channels: u16, kbps: u32, track: u16) -> Result<AacEncoder> {
        if !matches!(rate, 44100 | 48000) || !matches!(channels, 1 | 2) { return Err(E_INVALIDARG.into()); }
        let kbps = nearest(kbps);
        let (mft, provides, out_size) = encoder(rate, channels, kbps)?;
        Ok(AacEncoder {
            mft, out_size, provides, rate, channels: channels as usize, kbps, track, priming: ticks(priming(), rate),
            waiting: Vec::with_capacity(BLOCK * channels as usize), base: None, frames: 0, inside: VecDeque::new(), tail: 0, ahead: 0.0,
        })
    }
    /// `pts` of the first sample. A hole is filled with silence and an overlap is cut, so the track keeps the clock; a
    /// slow drift is taken out a sample at a time, unheard.
    pub fn push(&mut self, samples: &[f32], pts: Ticks, out: &mut dyn FnMut(Packet)) -> Result<()> {
        let n = self.channels;
        let mut samples = &samples[..samples.len() / n * n];
        if samples.is_empty() { return Ok(()); }
        let base = *self.base.get_or_insert(pts);
        let off = (pts - base) as i128 * self.rate as i128 / SECOND as i128 - self.frames as i128;
        let off = off as i64;
        match plan(off, &mut self.ahead, self.rate) {
            Fix::None => {}
            Fix::Jump => {
                self.pad(out)?;
                (self.base, self.frames) = (Some(pts), 0);
            }
            Fix::Silence(frames) => {
                let mut left = frames as usize * n;
                let none = [0.0; BLOCK];
                while left > 0 { let part = left.min(none.len()); self.take(&none[..part], out)?; left -= part; }
            }
            Fix::Cut(frames) => samples = &samples[(frames as usize * n).min(samples.len())..],
            Fix::Twice => { let first = [samples[0], samples[n - 1]]; self.take(&first[..n], out)?; }
        }
        self.take(samples, out)
    }
    pub fn track(&self, name: &str) -> TrackInfo { described(name, self.rate, self.channels as u16, self.kbps) }
    /// The last packets; push may start anew after it.
    pub fn finish(&mut self, out: &mut dyn FnMut(Packet)) -> Result<()> {
        if self.base.is_none() { return Ok(()); }
        self.pad(out)?;
        unsafe {
            self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0)?;
            self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0)?;
        }
        self.pull(out)?;
        unsafe { self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?; }
        self.inside.clear();
        (self.base, self.frames, self.ahead) = (None, 0, 0.0);
        Ok(())
    }

    fn take(&mut self, samples: &[f32], out: &mut dyn FnMut(Packet)) -> Result<()> {
        self.frames += (samples.len() / self.channels) as i64;
        let block = BLOCK * self.channels;
        let mut left = samples;
        while !left.is_empty() {
            let (now, rest) = left.split_at(left.len().min(block - self.waiting.len()));
            self.waiting.extend(now.iter().map(|v| whole(*v)));
            left = rest;
            if self.waiting.len() == block { self.block(self.frames - (left.len() / self.channels) as i64, out)?; }
        }
        Ok(())
    }
    /// Fills the block begun with silence.
    fn pad(&mut self, out: &mut dyn FnMut(Packet)) -> Result<()> {
        if self.waiting.is_empty() { return Ok(()); }
        self.frames += (BLOCK - self.waiting.len() / self.channels) as i64;
        self.waiting.resize(BLOCK * self.channels, 0);
        self.block(self.frames, out)
    }
    /// The full block in `waiting`, that ends at frame `end`.
    fn block(&mut self, end: i64, out: &mut dyn FnMut(Packet)) -> Result<()> {
        let start = self.base.unwrap_or(0) + ticks(end - BLOCK as i64, self.rate);
        let sample = timed(&self.waiting, start, self.rate)?;
        unsafe { self.mft.ProcessInput(0, &sample, 0)?; }
        self.waiting.clear();
        self.inside.push_back(start);
        self.pull(out)
    }
    fn pull(&mut self, out: &mut dyn FnMut(Packet)) -> Result<()> {
        let length = ticks(BLOCK as i64, self.rate);
        while let Some(sample) = mft::output(&self.mft, self.provides, self.out_size)? {
            // The encoder's own times would do too, but drift by rounding; a block in is a frame out.
            let start = self.inside.pop_front().unwrap_or(self.tail);
            self.tail = start + length;
            let start = start - self.priming;
            let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
            let data = mft::with_bytes(&buffer, |b| b.to_vec())?;
            if data.is_empty() { continue; }
            out(Packet { track: self.track, pts: start, dts: start, duration: length, key: true, data: data.into() });
        }
        Ok(())
    }
}

/// The nearest bitrate Windows's encoder has.
fn nearest(kbps: u32) -> u32 { [96u32, 128, 160, 192].into_iter().min_by_key(|k| k.abs_diff(kbps)).unwrap_or(160) }
fn described(name: &str, rate: u32, channels: u16, kbps: u32) -> TrackInfo { TrackInfo { codec: Codec::Aac, name: name.into(), kind: TrackKind::Audio { rate, channels }, bitrate: kbps * 1000, config: bits::aac_config(rate, channels) } }
/// What the track of an encoder for this program's own sound (48 kHz, two channels) will be, before there is one.
pub fn track(name: &str, kbps: u32) -> TrackInfo { described(name, crate::RATE, crate::CHANNELS, nearest(kbps)) }
/// A sample as the encoder takes it, rounded as `f32::round` does (half away from nothing), which without SSE 4.1 is a call for each.
#[inline]
fn whole(v: f32) -> i16 {
    const HALF: f32 = 0.499_999_97;
    let v = (v * 32767.0).clamp(-32768.0, 32767.0);
    (v + HALF.copysign(v)) as i32 as i16
}

fn ticks(frames: i64, rate: u32) -> Ticks { (frames as i128 * SECOND as i128 / rate as i128) as i64 }

#[derive(Debug, PartialEq)]
enum Fix { None, Jump, Silence(i64), Cut(i64), Twice }
/// What to do about samples that come `off` frames after (or before) their place.
fn plan(off: i64, ahead: &mut f64, rate: u32) -> Fix {
    let ms = rate as i64 / 1000;
    if off.abs() > 40 * ms {
        *ahead = 0.0;
        // A minute's hole is no hole but a new start.
        return if off.abs() > 60_000 * ms { Fix::Jump } else if off > 0 { Fix::Silence(off) } else { Fix::Cut(-off) };
    }
    *ahead += (off as f64 - *ahead) / 32.0;
    let slack = (5 * ms) as f64;
    if *ahead > slack { Fix::Twice } else if *ahead < -slack { Fix::Cut(1) } else { Fix::None }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_to_the_clock() {
        let mut a = 0.0;
        assert_eq!(plan(0, &mut a, 48000), Fix::None);
        assert_eq!(plan(4800, &mut a, 48000), Fix::Silence(4800));
        assert_eq!(plan(-4800, &mut a, 48000), Fix::Cut(4800));
        assert_eq!(plan(48000 * 100, &mut a, 48000), Fix::Jump);
        // One late packet is nothing; a steady 6 ms is taken back sample by sample.
        assert_eq!(plan(1000, &mut a, 48000), Fix::None);
        assert!((0..400).any(|_| plan(300, &mut a, 48000) == Fix::Twice));
        assert!((0..400).any(|_| plan(-300, &mut a, 48000) == Fix::Cut(1)));
        assert_eq!((ticks(48000, 48000), ticks(1024, 48000)), (SECOND, 213_333));
    }
    /// Every step of the encoder's, its halves and what lies just beside them.
    #[test]
    fn samples_are_rounded_as_ever() {
        let old = |v: f32| (v * 32767.0).round().clamp(-32768.0, 32767.0) as i16;
        for n in -66_000i32..66_000 {
            let v = n as f32 / 2.0 / 32767.0;
            for v in [v, f32::from_bits(v.to_bits() + 1), f32::from_bits(v.to_bits().saturating_sub(1))] { assert_eq!(whole(v), old(v), "{v}"); }
        }
        for v in [0.0, -0.0, 1.0, -1.0, 7.5, -7.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 1e-40] { assert_eq!(whole(v), old(v), "{v}"); }
    }
    #[test]
    fn a_track_is_known_before_its_encoder() {
        let t = track("Mix", 170);
        assert_eq!((t.name.as_str(), t.bitrate, t.kind, t.config), ("Mix", 160_000, TrackKind::Audio { rate: 48_000, channels: 2 }, bits::aac_config(48_000, 2)));
    }
    #[test]
    fn encodes_where_windows_can() {
        rune_win::com(true);
        crate::startup().unwrap();
        let Ok(mut e) = AacEncoder::new(48000, 2, 170, 1) else { return println!("no AAC encoder here") };
        let mut got = vec![];
        for i in 0..100 { e.push(&vec![0.1; 960], i * 100_000, &mut |p| got.push(p)).unwrap(); }
        e.finish(&mut |p| got.push(p)).unwrap();
        assert!(got.len() >= 47 && got.windows(2).all(|w| w[0].pts < w[1].pts) && e.track("x").bitrate == 160_000);
    }
}
