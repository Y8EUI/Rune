//! The pages, one module each with `pub fn page() -> Box<dyn Page>`.
use crate::shell::{Page, PageId};

pub mod about;
pub mod accounts;
pub mod audio;
pub mod capture;
pub mod edits;
pub mod general;
pub mod hotkeys;
pub mod library;
pub mod parts;
pub mod quality;
pub mod replay;
pub mod smart_save;
pub mod status;
pub mod storage;

pub fn make(id: PageId) -> Box<dyn Page> {
    match id {
        PageId::Status => status::page(),
        PageId::Library => library::page(),
        PageId::Capture => capture::page(),
        PageId::Quality => quality::page(),
        PageId::Replay => replay::page(),
        PageId::Audio => audio::page(),
        PageId::Hotkeys => hotkeys::page(),
        PageId::SmartSave => smart_save::page(),
        PageId::Accounts => accounts::page(),
        PageId::Storage => storage::page(),
        PageId::General => general::page(),
        PageId::About => about::page(),
        PageId::Edits => edits::page(),
    }
}
