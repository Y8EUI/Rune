//! Sharing: making the file a place takes (`prepare`), sending it (`phone`, `link`, `sites`, `files`), the cloud folders it may be in
//! (`cloud`), and Rune's own updates (`update`). See README.md.
pub mod cloud;
pub mod files;
mod gif;
pub mod job;
pub mod link;
pub mod phone;
pub mod prepare;
pub mod sites;
pub mod update;

pub use job::{Cancel, Job, ShareError};
