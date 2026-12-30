//! Encoded media as it goes from the encoders to the ring and the files.
use std::sync::Arc;

/// Time in 100 ns units (Media Foundation's and QPC-derived): one clock for every track.
pub type Ticks = i64;
pub const SECOND: Ticks = 10_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Codec { H264, Hevc, Av1, Aac }

/// What a file's track needs to be played.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrackInfo {
    pub codec: Codec,
    /// Shown by players and by Rune's own ("Microphone", "Discord"...).
    pub name: String,
    pub kind: TrackKind,
    pub bitrate: u32,
    /// The decoder configuration as MP4 stores it: the avcC, hvcC or av1C box's content, or AAC's AudioSpecificConfig.
    pub config: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum TrackKind {
    /// `fps` as numerator and denominator; `hdr`: BT.2020 PQ, 10 bit.
    Video { width: u32, height: u32, fps: (u32, u32), hdr: bool },
    Audio { rate: u32, channels: u16 },
}

/// One encoded picture (length-prefixed NAL units for H.264/HEVC, low-overhead OBUs for AV1) or AAC frame (no ADTS).
#[derive(Clone, Debug)]
pub struct Packet {
    /// Index in the session's list of tracks (0 is the picture).
    pub track: u16,
    pub pts: Ticks,
    pub dts: Ticks,
    pub duration: Ticks,
    pub key: bool,
    pub data: Arc<[u8]>,
}
