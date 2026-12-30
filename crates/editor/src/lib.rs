//! The editor: `render` (one compositor for the preview and the saved file), `sound`, `playback`, `export`, and its window in `ui`.
//! What an edit is lives in `rune_core::edit`.
mod decode;
pub mod export;
pub mod files;
pub mod playback;
pub mod render;
pub mod sound;
pub mod still;
pub mod ui;
