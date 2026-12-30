use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use crate::{AacEncoder, CHANNELS, EncoderConfig, Gpu, How, Picture, RATE, VideoEncoder};
use rune_core::mp4::{FileMeta, Muxer};
use rune_core::packet::{Packet, SECOND, Ticks};
use windows::Win32::Foundation::{E_FAIL, E_INVALIDARG};
use windows::core::{Error, Result};

#[derive(Clone, Debug)]
pub struct ExportConfig {
    pub video: EncoderConfig,
    /// The sound tracks' names; 48 kHz stereo each.
    pub audio: Vec<String>,
    pub audio_kbps: u32,
    pub title: String,
    pub game: String,
}

#[derive(Default)]
struct Output { muxer: Option<Muxer<File>>, failed: Option<Error> }
impl Output {
    fn write(&mut self, p: &Packet) {
        if self.failed.is_some() { return; }
        if let Some(Err(e)) = self.muxer.as_mut().map(|m| m.write(p)) { self.failed = Some(e.into()); }
    }
}
type Shared = Arc<Mutex<Output>>;
fn lock(o: &Shared) -> MutexGuard<'_, Output> { o.lock().unwrap_or_else(|e| e.into_inner()) }

/// Pictures and sound into an MP4 file. Pushes wait for the encoder: nothing is skipped, and every place of the frame rate gets a picture.
pub struct FileExport {
    path: PathBuf,
    output: Shared,
    video: Option<VideoEncoder>,
    /// Each with the samples given so far.
    audio: Vec<(AacEncoder, u64)>,
    done: bool,
}
impl FileExport {
    /// Fails, like the encoder, when the size, frame rate, codec or rate cannot be had exactly.
    pub fn new(gpu: &Arc<Gpu>, path: &Path, config: &ExportConfig) -> Result<FileExport> {
        let output = Shared::default();
        let to = output.clone();
        let video = VideoEncoder::start_with(gpu, &config.video, How { leisure: true, ..Default::default() }, Box::new(move |p| lock(&to).write(&p)))?;
        video.fill_every_hole();
        let mut tracks = vec![video.track()];
        let mut audio = vec![];
        for (i, name) in config.audio.iter().enumerate() {
            let a = AacEncoder::new(RATE, CHANNELS, config.audio_kbps, i as u16 + 1)?;
            tracks.push(a.track(name));
            audio.push((a, 0));
        }
        let created = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let meta = FileMeta { title: config.title.clone(), game: config.game.clone(), created_unix: created, ..Default::default() };
        // The file last: an encoder that cannot start leaves none behind.
        let file = File::create(path)?;
        let e = FileExport { path: path.into(), output, video: Some(video), audio, done: false };
        lock(&e.output).muxer = Some(Muxer::new_plain(file, tracks, meta)?);
        Ok(e)
    }
    pub fn push_video(&mut self, picture: impl Into<Picture>, pts: Ticks) -> Result<()> {
        self.check()?;
        let Some(v) = &self.video else { return Err(E_FAIL.into()) };
        let picture = picture.into();
        loop {
            // The encoder itself says when it has stopped; until then its line only moves slowly.
            while !v.wait_room(Duration::from_secs(1))? {}
            if v.submit(picture.clone(), pts, 0)? { return Ok(()); }
        }
    }
    /// The track's next samples (48 kHz stereo), from 0 without holes.
    pub fn push_audio(&mut self, track: usize, samples: &[f32]) -> Result<()> {
        self.check()?;
        let (encoder, given) = self.audio.get_mut(track).ok_or(E_INVALIDARG)?;
        let pts = (*given as i128 * SECOND as i128 / RATE as i128) as i64;
        *given += (samples.len() / CHANNELS as usize) as u64;
        encoder.push(samples, pts, &mut |p| lock(&self.output).write(&p))
    }
    /// "NVIDIA NVENC".
    pub fn encoder(&self) -> String { self.video.as_ref().map(|v| v.name()).unwrap_or_default() }
    /// What the encoder does otherwise than asked (never the size, frame rate, codec or quality).
    pub fn notes(&self) -> Vec<String> { self.video.as_ref().map(|v| v.notes()).unwrap_or_default() }
    pub fn bytes(&self) -> u64 { lock(&self.output).muxer.as_ref().map_or(0, |m| m.bytes()) }
    /// Writes the end of the file. Dropping without it removes the unfinished file.
    pub fn finish(mut self) -> Result<()> {
        for (a, _) in &mut self.audio { a.finish(&mut |p| lock(&self.output).write(&p))?; }
        if let Some(v) = self.video.take() { v.finish()?; }
        self.check()?;
        let muxer = lock(&self.output).muxer.take().ok_or(E_FAIL)?;
        muxer.finish()?.sync_all()?;
        self.done = true;
        Ok(())
    }
    fn check(&self) -> Result<()> { match &lock(&self.output).failed { Some(e) => Err(e.clone()), None => Ok(()) } }
}
impl Drop for FileExport {
    fn drop(&mut self) {
        // The encoder first, then the file it writes to.
        self.video = None;
        if self.done { return; }
        lock(&self.output).muxer = None;
        let _ = std::fs::remove_file(&self.path);
    }
}
