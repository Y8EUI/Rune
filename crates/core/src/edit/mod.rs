//! The editor's model: one value ([`Project`]) holds everything an edit changes. The preview and the export both read it,
//! every change makes a new one (undo keeps the old), and nothing here touches Windows.
//!
//! Two clocks: *source* seconds (the clip's own time, all its files laid end to end) for what is drawn, so a text stays on
//! its pictures when parts are cut; *edit* seconds (what the viewer sees) for added sounds and the playhead.
mod did;
mod draft;
pub mod dsp;
mod effects;
mod export;
mod geometry;
pub mod gif;
mod history;
mod item;
mod layout;
mod library;
mod looks;
mod pointer;
mod project;
mod ramp;
mod timeline;
mod tracks;

pub use did::*;
pub use draft::*;
pub use effects::*;
pub use export::*;
pub use geometry::*;
pub use history::*;
pub use item::*;
pub use layout::*;
pub use library::*;
pub use looks::*;
pub use pointer::*;
pub use project::*;
pub use ramp::*;
pub use timeline::*;
pub use tracks::*;

/// An item's or a track's name in its project; 0: none.
pub type Id = u64;

pub fn new_id() -> Id {
    use std::hash::{BuildHasher, Hasher, RandomState};
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut h = RandomState::new().build_hasher();
    h.write_u64(N.fetch_add(1, Ordering::Relaxed));
    // Kept under 2^53: every JSON reader gives it back whole.
    (h.finish() >> 11).max(1)
}

/// `v` within `lo..hi`; `lo` wins when they are the wrong way round, and a NaN becomes `lo` (`f64::clamp` panics on both).
pub fn lim(v: f64, lo: f64, hi: f64) -> f64 { v.min(hi).max(lo) }

/// 0..1, smooth at both ends.
pub fn smooth(u: f64) -> f64 { let u = lim(u, 0., 1.); u * u * (3. - 2. * u) }

#[cfg(test)]
mod tests;
