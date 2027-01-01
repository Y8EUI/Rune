//! The editor's window: what the program that shows it gives and gets.
//! `state` is the edit and every command; the other parts draw it and call those.
pub mod captions;
mod dialog;
#[cfg(debug_assertions)]
pub mod demo;
pub mod draw;
pub mod export;
pub mod inspector;
mod keys;
mod lanes;
pub mod library;
pub mod names;
pub mod pictures;
mod shell;
mod simple;
pub mod state;
#[cfg(test)]
mod tests;
pub mod text_edit;
pub mod timeline;
mod transport;
pub mod viewer;
pub mod voice;

use rune_core::settings::Settings;
use rune_uikit::{Ui, Waker};
use std::path::{Path, PathBuf};

pub use shell::Editor;
pub use state::{Brush, Chosen, EditorState, Job, Memory, Mode, Page, Pick, Place, Tab, Tile, Tool};

/// What the editor asks of the program around it.
#[derive(Clone, Debug, PartialEq)]
pub enum Out { Close, Share(PathBuf), Saved(PathBuf), Play(PathBuf) }
pub struct Host { pub waker: Waker, pub settings: Settings, /** It goes on from the draft without asking: the edit itself was chosen. */ pub go_on: bool }

/// An open editor. It fills the window.
pub trait View {
    fn show(&mut self, ui: &mut Ui) -> Vec<Out>;
    /// The window is asked to close; false keeps it (work that is not saved: the next frames ask).
    fn closing(&mut self, _ui: &mut Ui) -> bool { true }
    /// Another thing lies over it, or not any more: it stops playing and takes no keys meanwhile.
    fn front(&mut self, _yes: bool) {}
}
/// Opens the editor on a clip; None: the file is not there.
pub fn open(clip: &Path, host: Host) -> Option<Box<dyn View>> { clip.is_file().then(|| Box::new(Editor::open(clip, host)) as _) }
