//! Stand-ins for Windows's encoders in a development run (RUNE_FAKE=1): Wine has none. Everything around them is real.
//! Their packets hold numbers, not pictures.
use rune_core::packet::{Codec, Packet, Ticks, TrackInfo, TrackKind};
use rune_media::EncoderConfig;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// H.264 of 1600x1000 (any size is patched into the track's own numbers only).
struct State { n: u64, since_key: u32, out: Box<dyn FnMut(Packet) + Send>, seed: u64 }
pub struct Video { config: EncoderConfig, key: AtomicBool, state: Mutex<State> }
impl Video {
    pub fn new(config: &EncoderConfig, out: Box<dyn FnMut(Packet) + Send>) -> Video {
        Video { config: config.clone(), key: AtomicBool::new(true), state: Mutex::new(State { n: 0, since_key: 0, out, seed: 0x9E37_79B9_7F4A_7C15 }) }
    }
    pub fn track(c: &EncoderConfig) -> TrackInfo {
        // Baseline, level 4.2, whole macroblocks, no cropping.
        let mut w = Bits(vec![0x67, 66, 0xC0, 42], 0);
        for v in [0, 0, 0, 0, 1] { w.ue(v); }
        w.put(0, 1);
        w.ue(c.width.div_ceil(16) - 1);
        w.ue(c.height.div_ceil(16) - 1);
        w.put(0b11, 2);
        let (right, bottom) = (c.width.div_ceil(16) * 16 - c.width, c.height.div_ceil(16) * 16 - c.height);
        w.put((right + bottom > 0) as u32, 1);
        if right + bottom > 0 { for v in [0, right / 2, 0, bottom / 2] { w.ue(v); } }
        w.put(0b01, 2);
        let sps = w.0;
        let mut config = vec![1, 66, 0xC0, 42, 255, 225, 0, sps.len() as u8];
        config.extend(&sps);
        config.extend([1, 0, 4, 0x68, 0xCE, 0x3C, 0x80]);
        TrackInfo { codec: Codec::H264, name: String::new(), kind: TrackKind::Video { width: c.width, height: c.height, fps: c.fps, hdr: false }, bitrate: c.rate.max_kbps() * 1000, config }
    }
    pub fn submit(&self, pts: Ticks, duration: Ticks) -> bool {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let key = self.key.swap(false, Relaxed) || s.since_key >= self.config.gop_frames;
        s.since_key = if key { 1 } else { s.since_key + 1 };
        s.n += 1;
        let size = (self.config.rate.max_kbps() as usize * 125 * self.config.fps.1 as usize / self.config.fps.0.max(1) as usize * 97 / 100).max(16);
        let mut data = ((size - 4) as u32).to_be_bytes().to_vec();
        data.push(if key { 0x65 } else { 0x41 });
        while data.len() < size { s.seed ^= s.seed << 13; s.seed ^= s.seed >> 7; s.seed ^= s.seed << 17; let b = s.seed.to_le_bytes(); data.extend(&b[..b.len().min(size - data.len())]); }
        (s.out)(Packet { track: 0, pts, dts: pts, duration, key, data: data.into() });
        true
    }
    pub fn request_key(&self) { self.key.store(true, Relaxed); }
}
struct Bits(Vec<u8>, u32);
impl Bits {
    fn put(&mut self, v: u32, n: u32) { for i in (0..n).rev() { if self.1 == 0 { self.0.push(0); } let k = self.0.len() - 1; self.0[k] |= ((v >> i & 1) as u8) << (7 - self.1); self.1 = (self.1 + 1) % 8; } }
    fn ue(&mut self, v: u32) { let n = 32 - (v + 1).leading_zeros(); self.put(0, n - 1); self.put(v + 1, n); }
}

/// One packet of its samples' loudness for each 1024 frames.
pub struct Aac { index: u16 }
impl Aac {
    pub fn new(index: u16) -> Aac { Aac { index } }
    pub fn push(&mut self, sound: &[f32], pts: Ticks, out: &mut dyn FnMut(Packet)) {
        let peak = sound.iter().fold(0f32, |m, s| m.max(s.abs()));
        out(Packet { track: self.index, pts, dts: pts, duration: 1024 * 625 / 3, key: true, data: vec![(peak * 255.0) as u8; 300].into() });
    }
}

#[test]
fn the_made_up_track_says_its_size() {
    for size in [(1600, 1000), (1280, 720), (2560, 1440)] {
        let t = Video::track(&EncoderConfig { width: size.0, height: size.1, ..Default::default() });
        assert_eq!(rune_core::bits::sequence(Codec::H264, &t.config).map(|s| (s.width, s.height)), Some(size));
    }
}
