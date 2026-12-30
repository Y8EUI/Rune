//! Direct3D 11 and Media Foundation: encode, decode, convert, mix down, play and read pictures.
use std::sync::Mutex;
use windows::Win32::Media::MediaFoundation::{MF_VERSION, MFSTARTUP_LITE, MFShutdown, MFStartup};
use windows::core::Result;

mod aac;
mod audio_reader;
mod convert;
mod encoder;
mod export;
mod gpu;
pub mod images;
mod mft;
mod nvenc;
mod play;
mod pool;
mod probe;
mod reader;
mod resample;
pub mod selftest;
mod source;
mod thumbs;

pub use aac::{AacEncoder, track as aac_track};
pub use audio_reader::{AudioReader, track_count};
pub use convert::{Colour, Converter, Overlay};
pub use encoder::{Backend, EncoderConfig, How, RateMode, TrackHandle, VideoEncoder, encoders};
pub use export::{ExportConfig, FileExport};
pub use gpu::Gpu;
pub use mft::{Extension, missing_extension};
pub use images::{Image, load_image, save_jpeg, save_png};
pub use nvenc::driver_too_old;
pub use play::AudioOut;
pub use pool::{Picture, PoolTexture, TexturePool};
pub use reader::{Frame, ReadOptions, VideoInfo, VideoReader};
pub use resample::{Resampler, SampleFormat};
pub use thumbs::{Thumbnailer, thumbnail};

/// The inside sound format: 48 kHz, two channels, f32 interleaved.
pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;

static STARTED: Mutex<u32> = Mutex::new(0);

/// Starts Media Foundation; counted, each success needs one `shutdown`.
pub fn startup() -> Result<()> {
    let mut n = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    if *n == 0 { unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE)?; } }
    *n += 1;
    Ok(())
}
pub fn shutdown() {
    let mut n = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    if *n == 0 { return; }
    *n -= 1;
    if *n == 0 { unsafe { let _ = MFShutdown(); } }
}
