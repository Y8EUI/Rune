//! Single finished pictures of an edit: the looks' and effects' little previews, a cover, a picture edit's own file.
use crate::decode::Decoders;
use crate::render::Compositor;
use rune_core::edit::Project;
use rune_media::{Gpu, Image, save_jpeg, save_png};
use std::path::Path;
use std::sync::Arc;
use windows::core::Result;

/// Keeps its decoders between pictures: many of one moment (every look on it) cost one decoded frame. Slow for a window's
/// thread: use it on another.
pub struct Stills { c: Compositor, frames: Decoders }
impl Stills {
    pub fn new(gpu: &Arc<Gpu>) -> Result<Stills> { Ok(Stills { c: Compositor::new(gpu)?, frames: Decoders::new(gpu, true) }) }
    /// The edit at `at` edit seconds, `size` pixels big.
    pub fn draw(&mut self, p: &Project, at: f64, size: (u32, u32)) -> Result<Image> {
        let gpu = self.c.gpu().clone();
        self.frames.begin(None);
        let pixels = self.c.draw(p, at + 0.1 / p.fps(), size, &mut self.frames)?.pixels(&gpu)?;
        Ok(Image { width: size.0, height: size.1, pixels })
    }
    /// The same at the edit's own size into a file: a JPEG by its name, else a PNG.
    pub fn save(&mut self, p: &Project, at: f64, file: &Path) -> Result<()> {
        let image = self.draw(p, at, p.size())?;
        if file.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg")) { save_jpeg(file, &image, 92) } else { save_png(file, &image) }
    }
}
