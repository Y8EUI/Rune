//! What a file is, for the edit: its length, size, rate and sound tracks.
use crate::export::About;
use rune_core::edit::{Pointer, Project, Source, resolve};
use rune_core::mp4::Demuxer;
use rune_core::packet::{SECOND, TrackKind};
use rune_media::{AudioReader, Gpu, VideoReader, load_image, track_count};
use std::path::Path;
use std::sync::Arc;
use windows::core::Result;

const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "webp", "bmp", "gif", "jxr"];
pub fn is_picture(file: &Path) -> bool { file.extension().is_some_and(|e| PICTURES.iter().any(|p| e.eq_ignore_ascii_case(p))) }

/// A video (or a picture, `still_seconds` long) as a source of the edit. An MP4 is read from its index alone; anything else is
/// opened by Windows, which `gpu` is for.
pub fn source(gpu: &Arc<Gpu>, file: &Path, still_seconds: f64) -> Result<(Source, About)> {
    let name = file.to_string_lossy().into_owned();
    if is_picture(file) {
        let i = load_image(file)?;
        return Ok((Source { file: name, seconds: still_seconds, width: i.width, height: i.height, still: true, ..Source::default() }, About::default()));
    }
    let known = mp4(file);
    // Ours is what its index says. Another program's may be turned, or hold sound its index names otherwise: Windows tells better.
    if let Some(k) = known.as_ref().filter(|k| !k.1.game.is_empty() || !k.1.title.is_empty()) { return Ok(k.clone()); }
    let info = VideoReader::open(gpu, file)?.info().clone();
    let (width, height) = if info.rotation % 180 == 90 { (info.height, info.width) } else { (info.width, info.height) };
    let seconds = info.duration as f64 / SECOND as f64;
    let kbps = std::fs::metadata(file).map_or(0., |m| m.len() as f64 / 125. / seconds.max(0.1));
    Ok((Source { file: name, seconds, width, height, fps: info.fps.0 as f64 / info.fps.1.max(1) as f64, tracks: vec![String::new(); track_count(file)], hdr: info.hdr, still: false }, About { kbps: kbps as u32, ..known.map_or_else(About::default, |k| k.1) }))
}
fn mp4(file: &Path) -> Option<(Source, About)> {
    let d = Demuxer::open(std::io::BufReader::new(std::fs::File::open(file).ok()?)).ok()?;
    let video = &d.tracks()[d.video()?];
    let TrackKind::Video { width, height, fps, hdr } = video.kind else { return None };
    let tracks: Vec<String> = d.tracks().iter().filter(|t| matches!(t.kind, TrackKind::Audio { .. })).map(|t| t.name.clone()).collect();
    let seconds = d.duration() as f64 / SECOND as f64;
    if seconds <= 0. || width == 0 || height == 0 { return None; }
    let about = About { codec: Some(video.codec), kbps: (std::fs::metadata(file).ok()?.len() as f64 / 125. / seconds) as u32, title: d.meta().title.clone(), game: d.meta().game.clone() };
    Some((Source { file: file.to_string_lossy().into_owned(), seconds, width, height, fps: fps.0 as f64 / fps.1.max(1) as f64, tracks, hdr, still: false }, about))
}

/// An edit of a clip as it is: its marks as markers, its pointer for a zoom that follows it. (A draft of it, if there is one, is
/// `core::edit::Drafts::load`; give that one the pointer, too.)
pub fn open(gpu: &Arc<Gpu>, clip: &Path) -> Result<(Project, About)> {
    let (s, about) = source(gpu, clip, 0.)?;
    let seconds = s.seconds;
    let mut p = Project::new(vec![s]);
    if seconds > 0. {
        p.pointer = Pointer::read(clip, seconds).map(Arc::new);
        if let Some(d) = std::fs::File::open(clip).ok().and_then(|f| Demuxer::open(std::io::BufReader::new(f)).ok()) {
            p.markers = d.meta().marks.iter().map(|m| *m as f64 / SECOND as f64).filter(|m| *m >= 0. && *m <= seconds).collect();
        }
    }
    Ok((p, about))
}
/// How long a sound (or a video's sound) is; what a project keeps for it will do.
pub fn sound_seconds(file: &str) -> Result<f64> { Ok(AudioReader::open(&resolve(file), 0)?.duration() as f64 / SECOND as f64) }
