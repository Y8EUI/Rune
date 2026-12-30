use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use crate::aac::AacDecoder;
use crate::mft::{self, Free};
use crate::resample::{Resampler, SampleFormat};
use crate::source::{self, Read};
use rune_core::bits;
use rune_core::mp4::Demuxer;
use rune_core::packet::{Codec, SECOND, Ticks, TrackKind};
use windows::Win32::Media::MediaFoundation::*;
use windows::core::Result;

/// A file's sound as 48 kHz stereo f32.
pub struct AudioReader {
    from: From,
    duration: Ticks,
    resampler: Resampler,
    place: Place,
    ended: bool,
}
enum From {
    /// An MP4 with AAC-LC, clips above all. Read here, for Windows's reader gives the tracks of a file in an order of its own.
    Own { file: Demuxer<BufReader<File>>, track: usize, next: usize, decoder: AacDecoder },
    Windows { reader: Free<IMFSourceReader>, stream: u32 },
}
struct Place {
    /// The time the next sample given is to have (after opening and seeks).
    want: Option<Ticks>,
    /// Frames (at 48 kHz) to drop to get there.
    skip: usize,
}
impl Place {
    fn take(&mut self, bytes: &[u8], time: Ticks, resample: &mut Resampler, out: &mut Vec<f32>) {
        if let Some(want) = self.want.take() {
            let frames = ((time - want) as i128 * crate::RATE as i128 / SECOND as i128) as i64;
            // A track that starts later is silent until then (no longer than the file).
            if frames > 0 { out.resize(out.len() + (frames as usize).min(crate::RATE as usize * 3600) * 2, 0.0); } else { self.skip = -frames as usize; }
        }
        let at = out.len();
        resample.push(bytes, out);
        self.drop_from(at, out);
    }
    fn drop_from(&mut self, at: usize, out: &mut Vec<f32>) {
        let n = self.skip.min((out.len() - at) / 2);
        out.drain(at..at + n * 2);
        self.skip -= n;
    }
}
/// Decoders need a run-up: the first frames after a jump are not whole.
const RUN_UP: Ticks = SECOND / 10;

impl AudioReader {
    /// `track`: the n-th sound track, from 0.
    pub fn open(path: &Path, track: usize) -> Result<AudioReader> {
        if let Some(own) = Self::own(path, track) { return Ok(own); }
        let r = source::open(path, &mft::attributes(1)?)?;
        let stream = streams(&r).nth(track).ok_or(MF_E_INVALIDSTREAMNUMBER)?;
        unsafe {
            r.SetStreamSelection(stream, true)?;
            let ask = |subtype| {
                let t = MFCreateMediaType()?;
                t.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                t.SetGUID(&MF_MT_SUBTYPE, subtype)?;
                r.SetCurrentMediaType(stream, None, &t)
            };
            ask(&MFAudioFormat_Float).or_else(|_| ask(&MFAudioFormat_PCM))?;
        }
        Ok(AudioReader { resampler: resampler(&r, stream)?, duration: source::duration(&r), from: From::Windows { reader: Free(r), stream }, place: Place { want: Some(0), skip: 0 }, ended: false })
    }
    fn own(path: &Path, track: usize) -> Option<AudioReader> {
        let file = Demuxer::open(BufReader::with_capacity(1 << 16, File::open(path).ok()?)).ok()?;
        let track = *file.sounds()?.get(track)?;
        let info = &file.tracks()[track];
        let TrackKind::Audio { rate, channels } = info.kind else { return None };
        // Plain AAC-LC only: more than these two bytes may say HE-AAC, whose rate is another.
        if info.codec != Codec::Aac || info.config.len() != 2 || info.config[0] >> 3 != 2 || !(32_000..=48_000).contains(&rate) || !matches!(channels, 1 | 2)
            || bits::aac_sequence(&info.config) != Some((rate, channels)) { return None; }
        let decoder = AacDecoder::new(&info.config, rate, channels as u32).ok()?;
        let resampler = Resampler::new(SampleFormat::I16, rate, channels);
        Some(AudioReader { duration: file.duration(), from: From::Own { file, track, next: 0, decoder }, resampler, place: Place { want: Some(0), skip: 0 }, ended: false })
    }
    pub fn duration(&self) -> Ticks { self.duration }
    /// The next sample read is the one at `t`.
    pub fn seek(&mut self, t: Ticks) -> Result<()> {
        let t = t.max(0);
        match &mut self.from {
            From::Own { file, track, next, decoder } => { decoder.flush()?; *next = file.seek(*track, t - RUN_UP); }
            From::Windows { reader, .. } => source::go_to(reader, t - RUN_UP)?,
        }
        self.resampler.reset();
        (self.place, self.ended) = (Place { want: Some(t), skip: 0 }, false);
        Ok(())
    }
    /// Adds the next piece to `out` (some 20 ms); false at the end.
    pub fn read(&mut self, out: &mut Vec<f32>) -> Result<bool> {
        let start = out.len();
        let AudioReader { from, resampler: resample, place, ended, .. } = self;
        while out.len() == start {
            if *ended { return Ok(false); }
            match from {
                From::Own { file, track, next, decoder } => {
                    if *next < file.samples(*track).len() {
                        // A damaged frame is a gap of its own length; a file cut off ends there.
                        match file.read(*track, *next) {
                            Ok(p) => if let Err(e) = decoder.push(&p.data, p.pts, &mut |b, t| place.take(b, t, resample, out)) {
                                if *next == 0 { return Err(e); }
                                decoder.flush()?;
                            },
                            Err(_) => *ended = true,
                        }
                        *next += 1;
                    } else {
                        decoder.finish(&mut |b, t| place.take(b, t, resample, out))?;
                        *ended = true;
                    }
                }
                From::Windows { reader, stream } => {
                    let mut changed = false;
                    let read = source::read(reader, *stream, &mut changed)?;
                    if changed { resample.flush(out); *resample = resampler(reader, *stream)?; }
                    match read {
                        Read::Sample(sample, time) => {
                            let buffer = unsafe { sample.ConvertToContiguousBuffer()? };
                            mft::with_bytes(&buffer, |b| place.take(b, time, resample, out))?;
                        }
                        Read::Nothing => {}
                        Read::End => *ended = true,
                    }
                }
            }
            if *ended { let at = out.len(); resample.flush(out); place.drop_from(at, out); }
        }
        Ok(true)
    }
}
fn resampler(r: &IMFSourceReader, stream: u32) -> Result<Resampler> {
    unsafe {
        let t = r.GetCurrentMediaType(stream)?;
        let bits = t.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(16);
        let format = match (t.GetGUID(&MF_MT_SUBTYPE)? == MFAudioFormat_Float, bits) {
            (true, 64) => SampleFormat::F64,
            (true, _) => SampleFormat::F32,
            (_, 8) => SampleFormat::U8,
            (_, 24) => SampleFormat::I24,
            (_, 32) => SampleFormat::I32,
            _ => SampleFormat::I16,
        };
        let (rate, channels) = (t.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?, t.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?);
        if !(1000..=768_000).contains(&rate) || !(1..=64).contains(&channels) { return Err(MF_E_INVALIDMEDIATYPE.into()); }
        Ok(Resampler::new(format, rate, channels as u16))
    }
}
/// The stream numbers of a file's sound tracks.
fn streams(r: &IMFSourceReader) -> impl Iterator<Item = u32> + '_ {
    (0..64).map_while(move |i| match unsafe { r.GetNativeMediaType(i, 0) } {
        Ok(t) => Some((i, unsafe { t.GetGUID(&MF_MT_MAJOR_TYPE) }.is_ok_and(|m| m == MFMediaType_Audio))),
        Err(e) if e.code() == MF_E_INVALIDSTREAMNUMBER => None,
        Err(_) => Some((i, false)),
    }).filter(|s| s.1).map(|s| s.0)
}
pub fn track_count(path: &Path) -> usize {
    let own = File::open(path).ok().and_then(|f| Demuxer::open(BufReader::new(f)).ok()).and_then(|d| d.sounds());
    if let Some(all) = own { return all.len(); }
    mft::attributes(1).and_then(|a| source::open(path, &a)).map_or(0, |r| streams(&r).count())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// RUNE_TEST_CLIP: a clip with several sound tracks, where Windows's decoder is.
    #[test]
    #[ignore = "needs Windows's AAC decoder and a clip"]
    fn reads_every_track_of_a_clip() {
        rune_win::com(true);
        crate::startup().unwrap();
        let clip = std::path::PathBuf::from(std::env::var("RUNE_TEST_CLIP").unwrap());
        for t in 0..track_count(&clip) {
            let mut r = AudioReader::open(&clip, t).unwrap();
            let mut all = vec![];
            while r.read(&mut all).unwrap() {}
            let level = (all.iter().map(|v| (v * v) as f64).sum::<f64>() / all.len().max(1) as f64).sqrt();
            println!("track {t}: own {}, {:.3} s of {:.3}, level {level:.4}", matches!(r.from, From::Own { .. }), all.len() as f64 / 96_000.0, r.duration() as f64 / SECOND as f64);
        }
    }
}
