//! The little sounds after a save. Played from memory; the last one is kept while Windows plays it.
use std::path::Path;
use std::sync::Mutex;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
use windows::core::PCWSTR;

static PLAYING: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// A clip was saved: the user's own sound (its volume is theirs), else Rune's. How long it lasts, in milliseconds.
pub fn saved() -> u32 {
    let own = rune_core::paths::roaming().join("save-sound.wav");
    play(&own, None).or_else(|| play(&rune_core::paths::asset("sounds/save.wav"), Some(0.16))).unwrap_or(0)
}
pub fn shot() -> u32 { play(&rune_core::paths::asset("sounds/camera.wav"), Some(0.25)).unwrap_or(0) }
/// An achievement was unlocked.
pub fn trophy() { play(&rune_core::paths::asset("sounds/success.wav"), Some(0.3)); }

fn play(p: &Path, peak: Option<f32>) -> Option<u32> {
    let mut wav = std::fs::read(p).ok().filter(|w| w.len() < 8 << 20)?;
    let ms = prepare(&mut wav, peak)?;
    unsafe {
        let mut kept = PLAYING.lock().unwrap_or_else(|e| e.into_inner());
        // The one before is stopped before its memory goes.
        let _ = PlaySoundW(PCWSTR::null(), None, SND_ASYNC);
        *kept = wav;
        PlaySoundW(PCWSTR(kept.as_ptr() as _), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT).as_bool().then_some(ms)
    }
}
/// Its length; a 16-bit file is turned to that peak.
fn prepare(wav: &mut [u8], peak: Option<f32>) -> Option<u32> {
    if wav.len() < 44 || &wav[..4] != b"RIFF" || &wav[8..12] != b"WAVE" { return None; }
    let number = |w: &[u8], at: usize| w.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let (mut at, mut rate, mut bits) = (12, 0, 0);
    while let (Some(id), Some(size)) = (wav.get(at..at + 4).map(|b| [b[0], b[1], b[2], b[3]]), number(wav, at + 4)) {
        let body = at + 8;
        if &id == b"fmt " { rate = number(wav, body + 8)?; bits = *wav.get(body + 14)?; }
        if &id == b"data" {
            let end = body.saturating_add(size).min(wav.len());
            let data = &mut wav[body..end];
            if let (Some(to), 16) = (peak, bits) {
                let v = |b: &[u8]| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0;
                let most = data.chunks_exact(2).fold(0f32, |m, b| m.max(v(b).abs()));
                if most > 0.0 { for b in data.chunks_exact_mut(2) { let s = (v(b) * to / most * 32767.0) as i16; b.copy_from_slice(&s.to_le_bytes()); } }
            }
            return (rate > 0).then(|| (data.len() as u64 * 1000 / rate as u64) as u32);
        }
        at = body.checked_add(size)?.checked_add(size & 1)?;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wav_files_are_measured_and_turned_down() {
        let mut w = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0\x80\xBB\0\0\0\x77\x01\0\x02\0\x10\0data\x04\0\0\0\xFF\x7F\0\0".to_vec();
        w.resize(48, 0);
        assert_eq!(prepare(&mut w, Some(0.5)), Some(0));
        assert_eq!(i16::from_le_bytes([w[44], w[45]]), 16383);
        assert_eq!(prepare(&mut b"RIFF".to_vec(), None), None);
        for f in ["save", "camera"] { assert!(prepare(&mut std::fs::read(format!("{}/../../assets/sounds/{f}.wav", env!("CARGO_MANIFEST_DIR"))).expect("its sound"), None).is_some_and(|ms| ms < 2000)); }
    }
}
