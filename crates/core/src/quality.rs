//! How a recording is encoded: size, quality and bitrate from the settings; and how large a replay gets.
use crate::packet::Codec;
use crate::settings::{OutputResolution, QualityPreset, VideoCodec};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The quality aimed at: 1 (best) to 63 for AV1, to 51 for the others.
    pub cq: u32,
    /// For encoders that take a bitrate and no quality.
    pub avg_kbps: u32,
    pub max_kbps: u32,
    pub keyint_sec: u32,
}

/// The presets are AV1's at 2560x1440, 60 pictures a second; other sizes, rates and codecs are measured against it.
pub fn plan(codec: VideoCodec, preset: QualityPreset, w: u32, h: u32, fps: u32, custom_cq: u32, custom_mbps: u32) -> Plan {
    let (cq, kbps) = match preset {
        QualityPreset::Ultra => (22, 60_000.0),
        QualityPreset::High => (26, 40_000.0),
        QualityPreset::Balanced => (30, 25_000.0),
        QualityPreset::Light => (34, 15_000.0),
        QualityPreset::Custom => (custom_cq, 0.0),
    };
    let max_kbps = if preset == QualityPreset::Custom { custom_mbps.saturating_mul(1000) } else {
        let size = (w as f64 * h as f64 * fps as f64 / (2560.0 * 1440.0 * 60.0)).powf(0.75);
        let codec = match codec { VideoCodec::Av1 => 1.0, VideoCodec::Hevc => 1.15, VideoCodec::H264 => 1.5 };
        (kbps * codec * size).round() as u32
    }.clamp(4_000, 300_000);
    let cq = if codec == VideoCodec::Av1 { cq.clamp(1, 63) } else { ((cq as f64 * 51.0 / 63.0).round() as u32).clamp(1, 51) };
    Plan { cq, avg_kbps: max_kbps * 7 / 10, max_kbps, keyint_sec: 1 }
}

const HEIGHTS: [(OutputResolution, u32); 4] = [(OutputResolution::P2160, 2160), (OutputResolution::P1440, 1440), (OutputResolution::P1080, 1080), (OutputResolution::P720, 720)];

/// The recording's size: the chosen height in the source's shape, both sides even, never larger than the source.
pub fn output_size(resolution: OutputResolution, src_w: u32, src_h: u32) -> (u32, u32) {
    let h = HEIGHTS.iter().find(|x| x.0 == resolution).map_or(src_h, |x| x.1);
    if h >= src_h { return (even(src_w), even(src_h)); }
    (even((src_w as f64 * h as f64 / src_h as f64).round() as u32), h)
}
fn even(n: u32) -> u32 { (n & !1).max(2) }
/// The choices for a screen: its own size, then the smaller ones.
pub fn resolutions(src_h: u32) -> Vec<OutputResolution> {
    std::iter::once(OutputResolution::Native).chain(HEIGHTS.iter().filter(|x| x.1 < src_h).map(|x| x.0)).collect()
}

impl crate::settings::Video {
    /// What is recorded of these settings: on the CPU H.264, at 1080p and 30 at most, so a game keeps running beside it.
    pub fn recorded(&self) -> crate::settings::Video {
        let mut v = self.clone();
        if v.on_cpu {
            (v.codec, v.hdr, v.fps) = (VideoCodec::H264, false, v.fps.min(30));
            if v.resolution != OutputResolution::P720 { v.resolution = OutputResolution::P1080; }
        }
        v
    }
}

/// The codecs in the order to try them on one card: the chosen one, then H.264 (it plays everywhere), HEVC, AV1.
pub fn order(wanted: VideoCodec) -> Vec<VideoCodec> {
    let mut v = vec![wanted];
    for c in [VideoCodec::H264, VideoCodec::Hevc, VideoCodec::Av1] { if !v.contains(&c) { v.push(c); } }
    v
}
impl From<VideoCodec> for Codec {
    fn from(c: VideoCodec) -> Codec { match c { VideoCodec::H264 => Codec::H264, VideoCodec::Hevc => Codec::Hevc, VideoCodec::Av1 => Codec::Av1 } }
}
impl Codec {
    pub fn label(self) -> &'static str { match self { Codec::H264 => "H.264", Codec::Hevc => "HEVC", Codec::Av1 => "AV1", Codec::Aac => "AAC" } }
}

const MB: u64 = 1 << 20;
/// Bytes of `seconds` at most, all sounds aside.
fn worst(max_kbps: u32, seconds: u32) -> u64 { (max_kbps as u64 * 1000 * seconds as u64 / 8).div_ceil(MB) }
/// A replay file's size: the worst case and a quarter more, in whole megabytes.
pub fn ring_bytes(max_kbps: u32, seconds: u32) -> u64 { (worst(max_kbps, seconds) * 5 / 4 + 64) * MB }
/// The same in RAM: at most a quarter of the PC's (512 MB at least) and half of what is free (64 MB at least). 0: unknown.
pub fn ring_bytes_in_ram(max_kbps: u32, seconds: u32, physical: u64, free: u64) -> u64 {
    let mut mb = ring_bytes(max_kbps, seconds) / MB;
    if physical > 0 { mb = mb.min((physical / 4 / MB).max(512)); }
    if free > 0 { mb = mb.min((free / 2 / MB).max(64)); }
    mb * MB
}

#[cfg(test)]
mod tests {
    use super::*;
    use OutputResolution::*;
    use QualityPreset::*;
    use VideoCodec::*;
    #[test]
    fn plans() {
        let p = plan(Av1, Ultra, 2560, 1440, 60, 22, 40);
        assert_eq!((p.cq, p.max_kbps, p.keyint_sec), (22, 60_000, 1));
        let p = plan(Hevc, Ultra, 2560, 1440, 60, 22, 40);
        assert_eq!((p.cq, p.max_kbps), (18, 69_000));
        let p = plan(H264, High, 1920, 1080, 60, 22, 40);
        assert_eq!((p.cq, p.max_kbps), (21, (60_000.0 * 0.5625f64.powf(0.75)).round() as u32));
        assert_eq!(plan(Av1, Custom, 1920, 1080, 60, 30, 25), Plan { cq: 30, avg_kbps: 17_500, max_kbps: 25_000, keyint_sec: 1 });
        assert_eq!(plan(Av1, Light, 1280, 720, 30, 22, 40).max_kbps, 4000);
        assert_eq!(plan(H264, Custom, 0, 0, 0, 999, u32::MAX).max_kbps, 300_000);
    }
    #[test]
    fn sizes() {
        assert_eq!(output_size(P1440, 3840, 2160), (2560, 1440));
        assert_eq!(output_size(P1440, 1920, 1080), (1920, 1080));
        assert_eq!(output_size(P1080, 3440, 1440), (2580, 1080));
        assert_eq!(output_size(Native, 1367, 769), (1366, 768));
        assert_eq!(resolutions(1440), [Native, P1080, P720]);
        let v = crate::settings::Video { on_cpu: true, codec: VideoCodec::Av1, hdr: true, fps: 144, resolution: OutputResolution::Native, ..Default::default() }.recorded();
        assert_eq!((v.codec, v.hdr, v.fps, output_size(v.resolution, 2560, 1440), output_size(v.resolution, 1280, 720)), (H264, false, 30, (1920, 1080), (1280, 720)));
        assert_eq!(order(Hevc), [Hevc, H264, Av1]);
    }
    #[test]
    fn replay_sizes() {
        assert_eq!(ring_bytes(60_000, 300) / MB, 2146 * 5 / 4 + 64);
        const GB: u64 = 1 << 30;
        assert_eq!(ring_bytes_in_ram(60_000, 300, 32 * GB, 0) / MB, 2746);
        assert_eq!(ring_bytes_in_ram(60_000, 300, 2 * GB, 0) / MB, 512);
        assert_eq!(ring_bytes_in_ram(60_000, 300, 32 * GB, 2 * GB) / MB, 1024);
        assert_eq!(ring_bytes_in_ram(60_000, 300, 32 * GB, GB / 16) / MB, 64);
    }
}
